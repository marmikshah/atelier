//! atelier MCP server (rmcp). Exposes the headless document editor as MCP
//! tools over stdio or Streamable HTTP. Tools return JSON text content; studio
//! errors keep the {"error": ...} payload AND set `is_error` so MCP harnesses
//! flag the failure instead of treating it as a success.

use base64::Engine as _;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResponse, CallToolResult, ContentBlock as Content, GetPromptRequestParams,
    GetPromptResponse, Implementation, ListPromptsResult, ListResourceTemplatesResult,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
    ReadResourceResponse, RequestMetaObject, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};

use atelier_studio::{AlphaMode, Studio, ToolName};

mod batch;
mod catalog;
mod http_paths;
mod mutation;
use http_paths::HttpPathRoots;
use mutation::{
    is_journaled, is_store_mutation, journal_args, journal_target, mutation_target,
    revision_conflict, take_expected_revision, target_argument,
};
mod params;
mod reference;
mod replay;
mod transport;

pub use reference::{tools_markdown, tools_text};
pub use replay::ReplaySession;
pub use transport::{run, run_http, run_http_with_compact_tools, run_with_compact_tools};

use params::*;

/// Encoded PNG bytes accepted for an inline MCP image. Base64 expands this by
/// another third, so keep the pre-encoding cap deliberately conservative.
const MAX_INLINE_PNG_BYTES: usize = 8 * 1024 * 1024;

/// Wraps a studio result as a tool result: Ok becomes a JSON text part; errors
/// carry a machine-readable {"error": ...} payload and set `is_error` so every
/// caller gets the same failure.
fn res(r: Result<Value, String>) -> CallToolResult {
    match r {
        Ok(v) => CallToolResult::structured(v),
        Err(e) => CallToolResult::structured_error(json!({"error": e})),
    }
}

/// Wrap an image-producing studio result as MCP content: an inline PNG (so the
/// agent SEES the pixels in the same turn — no separate file read) plus a JSON
/// text part with the measured stats. Errors come back as a `{"error": ...}`
/// text part with `is_error` set, matching `res`.
fn img_result(r: Result<(Vec<u8>, Value), String>) -> CallToolResult {
    match r {
        Ok((png, mut report)) if png.len() > MAX_INLINE_PNG_BYTES => {
            if report.get("path").and_then(Value::as_str).is_some() {
                if let Value::Object(fields) = &mut report {
                    fields.insert(
                        "inline_image_omitted".into(),
                        json!({
                            "bytes": png.len(),
                            "limit": MAX_INLINE_PNG_BYTES,
                            "reason": "saved image exceeds the MCP inline-image limit",
                        }),
                    );
                }
                res(Ok(report))
            } else {
                CallToolResult::structured_error(json!({
                    "error": format!(
                        "inline PNG is {} bytes; limit is {} bytes. Reduce the render size, use a tool out_path where available, or use `atelier call --image-out PATH`",
                        png.len(),
                        MAX_INLINE_PNG_BYTES,
                    ),
                    "inline_bytes": png.len(),
                    "max_inline_bytes": MAX_INLINE_PNG_BYTES,
                }))
            }
        }
        Ok((png, report)) => {
            let mut result = CallToolResult::structured(report);
            result.content.insert(
                0,
                Content::image(
                    base64::engine::general_purpose::STANDARD.encode(&png),
                    "image/png",
                ),
            );
            result
        }
        Err(e) => CallToolResult::structured_error(json!({"error": e})),
    }
}

/// Like `img_result`, but the PNG is optional: tools whose preview is
/// conditional (diff overlays, seam overlays) degrade to a plain text result.
fn opt_img_result(r: Result<(Option<Vec<u8>>, Value), String>) -> CallToolResult {
    match r {
        Ok((Some(png), report)) => img_result(Ok((png, report))),
        Ok((None, report)) => res(Ok(report)),
        Err(e) => res(Err(e)),
    }
}

/// Preserve a successful handler result while making a post-commit durability
/// warning visible to both structured MCP clients and text-compatible clients.
/// The mutation is already visible at this point, so this must stay a success:
/// treating it as a failure would invite a duplicate retry.
fn attach_commit_warning(result: CallToolResult, warning: &str) -> CallToolResult {
    let detail = json!({
        "committed": true,
        "durability": "uncertain",
        "retry": false,
        "message": warning,
    });
    attach_result_field(result, "commit_warning", detail)
}

/// Add one field to the JSON result while keeping structured MCP clients and
/// text-compatible clients byte-for-byte aligned. Image blocks, when present,
/// remain untouched.
fn attach_result_field(result: CallToolResult, key: &str, value: Value) -> CallToolResult {
    let mut payload = result_json(&result).unwrap_or_else(|| json!({"ok": true}));
    match &mut payload {
        Value::Object(report) => {
            report.insert(key.into(), value);
        }
        _ => {
            let original = std::mem::replace(&mut payload, json!({}));
            let mut report = serde_json::Map::new();
            report.insert("result".into(), original);
            report.insert(key.into(), value);
            payload = Value::Object(report);
        }
    }
    replace_result_json(result, payload)
}

fn replace_result_json(mut result: CallToolResult, payload: Value) -> CallToolResult {
    let encoded = payload.to_string();
    result.structured_content = Some(payload);
    if let Some(text) = result.content.iter_mut().find_map(|content| match content {
        Content::Text(text) => Some(text),
        _ => None,
    }) {
        text.text = encoded;
    } else {
        result.content.push(Content::text(encoded));
    }
    result
}

/// Existing-document tools on which an optimistic write guard is meaningful.
/// Hubs remain in this list even though some of their operations are reads; the
/// dispatch classifier accepts the guard only when that concrete call mutates.
const fn supports_expected_revision(tool: ToolName) -> bool {
    matches!(
        tool,
        ToolName::DeleteDoc
            | ToolName::DocApply
            | ToolName::DocAddTag
            | ToolName::DocCheckpoint
            | ToolName::DocDitherRamp
            | ToolName::DocDraw
            | ToolName::DocFont
            | ToolName::DocFrame
            | ToolName::DocFx
            | ToolName::DocLayer
            | ToolName::DocPaintGrid
            | ToolName::DocPalette
            | ToolName::DocRef
            | ToolName::DocRegion
            | ToolName::DocRescale
    )
}

/// A list of colours -> a palette of RGBA swatches.
fn palette_list(v: &[Colour]) -> Result<Vec<[u8; 4]>, String> {
    v.iter().map(rgba).collect()
}

/// Resolve a list of colours or palette indices against a stored document's palette.
fn palette_list_in_doc(
    studio: &Studio,
    doc_id: &str,
    v: &[Colour],
) -> Result<Vec<[u8; 4]>, String> {
    if v.iter().any(|c| c.0.is_u64() || c.0.is_i64()) {
        let pal = studio.document_palette(doc_id)?;
        v.iter()
            .map(|c| atelier_core::document::color_or_index(&c.0, &pal))
            .collect()
    } else {
        palette_list(v)
    }
}

/// Resolve one colour or integer palette index against a stored document's palette.
fn rgba_in_doc(studio: &Studio, doc_id: &str, colour: &Colour) -> Result<[u8; 4], String> {
    if colour.0.is_u64() || colour.0.is_i64() {
        let pal = studio.document_palette(doc_id)?;
        atelier_core::document::color_or_index(&colour.0, &pal)
    } else {
        rgba(colour)
    }
}

/// `[r,g,b]`, `[r,g,b,a]`, or `"#rrggbb(aa)"` -> RGBA, STRICT: the same shape
/// the operation validator enforces for draw/FX. The typed tool paths used to
/// truncate via `as u8` (300 → 44, -1 → 255) into a wrong-but-plausible colour
/// the agent then painted with.
fn rgba(colour: &Colour) -> Result<[u8; 4], String> {
    atelier_core::document::color_array(&colour.0).ok_or_else(|| {
        format!(
            "colour must be [r,g,b] or [r,g,b,a] with 0..=255 values, or \"#rrggbb\", got {}",
            colour.0
        )
    })
}

/// Parse the `doc_palette op=snap` / FX alpha policy string into an `AlphaSnap`.
/// The one place the mode strings are known — an unknown mode errors here
/// instead of silently mapping to Preserve.
fn alpha_snap(
    mode: AlphaMode,
    cutoff: Option<u8>,
    bg: Option<&Colour>,
) -> Result<atelier_core::document::AlphaSnap, String> {
    use atelier_core::document::AlphaSnap;
    match mode {
        AlphaMode::Preserve => Ok(AlphaSnap::Preserve),
        AlphaMode::Opaque => Ok(AlphaSnap::Opaque(cutoff.unwrap_or(128))),
        AlphaMode::Flatten => Ok(AlphaSnap::Flatten(match bg {
            Some(b) => rgba(b)?,
            None => [0, 0, 0, 255],
        })),
    }
}

/// Fixed-size JSON region -> the tuple used by the document APIs.
fn region(value: Option<[i32; 4]>) -> Option<(i32, i32, i32, i32)> {
    value.map(|[x0, y0, x1, y1]| (x0, y0, x1, y1))
}

/// Unwrap a parse result inside a tool method, or return it as the tool error.
macro_rules! try_res {
    ($e:expr_2021) => {
        match $e {
            Ok(v) => v,
            Err(e) => return res(Err(e)),
        }
    };
}

/// The JSON report a tool answered with. Scans for the first TEXT part rather
/// than taking `content[0]`: the image-returning tools put the PNG first and the
/// stats after it. Public so the binary's CLI/replay paths read results the
/// same way the server does.
pub fn result_json(result: &rmcp::model::CallToolResult) -> Option<Value> {
    result.structured_content.clone().or_else(|| {
        result
            .content
            .iter()
            .filter_map(|c| c.as_text())
            .find_map(|t| serde_json::from_str::<Value>(&t.text).ok())
    })
}

/// Remove schemars' Rust-type `format` annotations (`uint32`, `int64`,
/// `float`, …) everywhere in a schema. They carry no JSON Schema meaning —
/// the real constraints (`type`, `minimum`) are stated alongside — and
/// Ajv-based clients log a warning per occurrence. Standard formats
/// (`date-time`, `uri`, …) are kept.
fn strip_nonstandard_formats(schema: &mut Value) {
    match schema {
        Value::Object(obj) => {
            let drop = obj.get("format").and_then(Value::as_str).is_some_and(|f| {
                matches!(
                    f,
                    "uint8"
                        | "uint16"
                        | "uint32"
                        | "uint64"
                        | "uint128"
                        | "uint"
                        | "int8"
                        | "int16"
                        | "int32"
                        | "int64"
                        | "int128"
                        | "int"
                        | "float"
                        | "double"
                )
            });
            if drop {
                obj.remove("format");
            }
            for v in obj.values_mut() {
                strip_nonstandard_formats(v);
            }
        }
        Value::Array(items) => {
            for v in items {
                strip_nonstandard_formats(v);
            }
        }
        _ => {}
    }
}

/// Keep nested metadata typed. Summarize units and conventions once in the
/// tool description to keep the discovery payload within the context budget.
fn compact_metadata_schema(schema: &mut Value) {
    match schema {
        Value::Object(fields) => {
            fields.remove("description");
            for value in fields.values_mut() {
                compact_metadata_schema(value);
            }
        }
        Value::Array(items) => {
            for value in items {
                compact_metadata_schema(value);
            }
        }
        _ => {}
    }
}

/// Conservative MCP hints for clients that show approval UI. Hubs with both
/// read and write operations advertise the more permissive behavior; hints
/// never replace Atelier's own validation or authorization.
fn tool_annotations(tool: ToolName) -> ToolAnnotations {
    let read_only = matches!(
        tool,
        ToolName::ToolHelp
            | ToolName::ListDocs
            | ToolName::DocInfo
            | ToolName::DocDumpRegion
            | ToolName::DocSilhouette
            | ToolName::DocComponents
            | ToolName::DocAnimAudit
            | ToolName::DocCritique
            | ToolName::DocContactSheet
    );
    let open_world = matches!(
        tool,
        ToolName::DocLook
            | ToolName::DocFrameDiff
            | ToolName::DocSeamReport
            | ToolName::DocRef
            | ToolName::DocExport
    );
    // Only operations that permanently discard documents/checkpoints or
    // overwrite external export files are advertised as destructive. Visual
    // inspection (`doc_look`, `doc_frame_diff`, `doc_seam_report`) and
    // journaled store edits stay `destructive = false` so approval-gated MCP
    // clients do not prompt the user on every visual check or stroke.
    let destructive = matches!(
        tool,
        ToolName::DeleteDoc | ToolName::DocCheckpoint | ToolName::DocExport
    );
    let idempotent = read_only
        || matches!(
            tool,
            ToolName::DeleteDoc
                | ToolName::DocLook
                | ToolName::DocFrameDiff
                | ToolName::DocSeamReport
                | ToolName::DocExport
        );
    ToolAnnotations::new()
        .read_only(read_only)
        .destructive(destructive)
        .idempotent(idempotent)
        .open_world(open_world)
}

/// True when a result is a failure — either flagged `is_error` or carrying a
/// `{"error": ...}` text payload. Public so CLI/replay exit codes and fail-fast
/// agree with the server's journaling decision.
pub fn is_error_result(result: &rmcp::model::CallToolResult) -> bool {
    if result.is_error == Some(true) {
        return true;
    }
    result
        .content
        .first()
        .and_then(|c| c.as_text())
        .and_then(|t| serde_json::from_str::<Value>(&t.text).ok())
        .is_some_and(|v| v.get("error").is_some())
}

/// Hub-operation discriminator. Editing hubs use `op`; checkpoints use
/// `action`.
fn call_op(args: &Value) -> Option<&str> {
    args.get("op")
        .or_else(|| args.get("action"))
        .and_then(Value::as_str)
}

/// One log line per completed tool call: name, `op` variant, target document,
/// duration, and — for application errors (`{"error": ...}` payloads, which are
/// `Ok` at the protocol level and otherwise invisible) — the error text at
/// `warn`. This is the observability for the whole tool surface; keep it on
/// the single dispatch path so no tool can dodge it.
fn log_call(
    tool: ToolName,
    args: &Value,
    caller: &str,
    result: &rmcp::model::CallToolResult,
    elapsed: std::time::Duration,
) {
    let op = call_op(args).unwrap_or("-");
    let doc = journal_target(tool, args, result)
        .or_else(|| {
            args.get("doc_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "-".into());
    let ms = elapsed.as_millis();
    match result_json(result).and_then(|v| {
        v.get("error").map(|e| {
            e.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| e.to_string())
        })
    }) {
        Some(error) => {
            tracing::warn!(tool = tool.as_str(), %op, %doc, %caller, ms, %error, "tool error")
        }
        None if is_error_result(result) => {
            // is_error without a JSON error payload: surface what text there is.
            let text = result
                .content
                .first()
                .and_then(|c| c.as_text())
                .map(|t| t.text.clone())
                .unwrap_or_default();
            tracing::warn!(tool = tool.as_str(), %op, %doc, %caller, ms, error = %text, "tool error");
        }
        None => tracing::info!(tool = tool.as_str(), %op, %doc, %caller, ms, "ok"),
    }
}

// The tool surface, split by domain. Declared after the helpers above so the
// `try_res!` macro is in scope inside them.
mod tools_doc;
mod tools_draw;
mod tools_export;
mod tools_read;

// --- server ----------------------------------------------------------------

/// Optional per-call log label. It never supplies tool arguments or changes
/// execution; document, layer, and frame targets live only in the JSON call.
pub const SESSION_META_KEY: &str = "io.github.marmikshah.atelier/session";

/// Limit simultaneous CPU/disk-heavy editor calls independently of the
/// transport's request-body limit. Mutations remain serial; this primarily
/// bounds concurrent read renders and analyses on the blocking pool.
const MAX_BLOCKING_TOOL_CALLS: usize = 16;

#[derive(Clone)]
pub struct Atelier {
    /// A cheap path handle, not editor state. Documents are opened from disk
    /// for each operation; the async write-order lock and advisory store lock
    /// provide the actual concurrency guarantees.
    studio: Studio,
    compact_tools: bool,
    /// Held across dispatch + journal for every mutating call (an async lock,
    /// because it spans the dispatcher's await). Without it two concurrent
    /// sessions could execute A→B and journal B→A, and the recipe would
    /// silently rebuild different art.
    write_order: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// Shared by every transport clone so synchronous editor work cannot fill
    /// Tokio's much larger default blocking-thread allowance.
    work_permits: std::sync::Arc<tokio::sync::Semaphore>,
    /// Present only on the Streamable HTTP service. Its presence is the
    /// transport boundary for external path policy; direct dispatch remains
    /// unrestricted for CLI/replay and stdio callers.
    http_paths: Option<std::sync::Arc<HttpPathRoots>>,
}

impl Atelier {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_studio(Studio::new())
    }

    pub fn with_studio(studio: Studio) -> Self {
        Self {
            studio,
            compact_tools: false,
            write_order: std::sync::Arc::new(tokio::sync::Mutex::new(())),
            work_permits: std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_BLOCKING_TOOL_CALLS)),
            http_paths: None,
        }
    }

    /// Advertise the small authoring surface. All tools remain available by name.
    pub fn with_compact_tools(mut self, compact: bool) -> Self {
        self.compact_tools = compact;
        self
    }

    /// Rebind the shared handler path to a transaction's isolated store while
    /// retaining process-wide write ordering and the
    /// transport policy attached to this server.
    fn with_dispatch_studio(&self, studio: Studio) -> Self {
        Self {
            studio,
            ..self.clone()
        }
    }

    fn with_http_paths(
        mut self,
        import: Option<std::path::PathBuf>,
        export: Option<std::path::PathBuf>,
    ) -> Self {
        self.http_paths = Some(std::sync::Arc::new(HttpPathRoots::new(import, export)));
        self
    }

    /// The whole tool surface: the per-domain routers (`tools_doc`, `tools_draw`,
    /// `tools_read`, `tools_export`) merged into one. An associated fn, not a
    /// method — the registry builds without a `Studio` on disk behind it.
    fn tool_router() -> ToolRouter<Self> {
        Self::doc_router() + Self::draw_router() + Self::read_router() + Self::export_router()
    }

    fn advertised_tools(&self) -> Vec<Tool> {
        Self::definitions()
            .iter()
            .filter(|tool| {
                !self.compact_tools
                    || matches!(
                        tool.name.parse::<ToolName>(),
                        Ok(ToolName::ToolHelp
                            | ToolName::ListDocs
                            | ToolName::DocApply
                            | ToolName::DocInfo
                            | ToolName::DocLook
                            | ToolName::DocContactSheet
                            | ToolName::DocExport)
                    )
            })
            .cloned()
            .collect()
    }

    // Discovery is independent of the store. Ordinary CLI edits and offline
    // replays do not use schemas, and long-lived servers prepare them once.
    fn definitions() -> &'static [Tool] {
        static DEFINITIONS: std::sync::LazyLock<Vec<Tool>> = std::sync::LazyLock::new(|| {
            Atelier::tool_router()
                .list_all()
                .into_iter()
                .map(Atelier::scrub_tool_schema)
                .collect()
        });
        &DEFINITIONS
    }

    /// All public definitions, in the order returned by MCP discovery.
    pub fn registry_tools() -> Vec<Tool> {
        Self::definitions().to_vec()
    }

    /// The same definition used by discovery, CLI schema lookup and tool_help.
    pub fn tool_definition(name: &str) -> Option<&'static Tool> {
        Self::definitions().iter().find(|tool| tool.name == name)
    }

    fn scrub_tool_schema(mut t: rmcp::model::Tool) -> rmcp::model::Tool {
        let mut schema = Value::Object((*t.input_schema).clone());
        strip_nonstandard_formats(&mut schema);
        // MCP defaults to 2020-12. Omit that repeated declaration;
        // keep any explicitly different dialect intact.
        // https://modelcontextprotocol.io/specification/2025-11-25/basic#schema-dialect
        if schema.get("$schema").and_then(Value::as_str)
            == Some("https://json-schema.org/draft/2020-12/schema")
        {
            schema.as_object_mut().unwrap().remove("$schema");
        }
        if t.name == "doc_font" || t.name == "doc_frame" {
            compact_metadata_schema(&mut schema);
        }
        // Preserve both discovery budgets with the extra typed tracks.
        // Describe pass and export options once instead of per property.
        #[cfg(feature = "motion")]
        if matches!(t.name.as_ref(), "doc_apply" | "doc_export") {
            compact_metadata_schema(&mut schema);
            t.description = Some(if t.name == "doc_apply" {
                "Apply up to 256 edits atomically. Start with doc_new or supply doc_id. Use dry_run to discard, preview for a sheet, inspect for checks. repeat.motion uses [iteration,absolute value] keys, optional gravity [launch,apex,landing] and spring lag."
            } else {
                "Export PNG sheet with meta sidecar (RGBA default, rgb needs opacity), GIF/APNG anim (optional tag), layered .aseprite or TrueType pixel font. Sheet/anim scale 1–16, default 4."
            }.into());
        }
        if let Ok(tool) = t.name.parse::<ToolName>()
            && supports_expected_revision(tool)
            && let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut)
        {
            // Keep this deliberately description-free: the same compact
            // property appears on many schemas. Server instructions explain it once.
            properties.insert(
                "expected_revision".into(),
                json!({"type": "integer", "minimum": 0}),
            );
        }
        if let Value::Object(obj) = schema {
            t.input_schema = std::sync::Arc::new(obj);
        }
        if let Ok(tool) = t.name.parse::<ToolName>() {
            t.annotations = Some(tool_annotations(tool));
        }
        t
    }

    /// The document-store handle. `Studio` contains only the store path; there
    /// is no process-local selection, clipboard, or active-document state.
    fn studio(&self) -> &Studio {
        &self.studio
    }

    /// Dispatch live MCP requests and CLI tool calls. Offline replay uses the
    /// same typed handlers within one private transaction.
    /// Logging, journaling, and write ordering live here so
    /// no caller can dodge them; transport-specific work (caller identity from
    /// HTTP headers) belongs to the transport above this.
    ///
    /// Speaks the rmcp result type because the MCP transport needs it natively;
    /// CLI callers read the text part (`result_json`) and the error flag
    /// (`is_error_result`).
    pub async fn dispatch(
        &self,
        tool: ToolName,
        mut args: Value,
        caller: &str,
    ) -> Result<CallToolResult, ErrorData> {
        // Schema discovery reads the immutable router and can run while a pass owns the store.
        if tool == ToolName::ToolHelp {
            let started = std::time::Instant::now();
            let result = self.invoke(tool, args)?;
            log_call(tool, &Value::Null, caller, &result, started.elapsed());
            return Ok(result);
        }
        let expected_revision = take_expected_revision(tool, &mut args)?;
        // For mutations, hold the order lock from before the dispatch until
        // after the journal write, so journal order can never diverge from
        // execution order under concurrent sessions. Reads skip it.
        let journaled = is_journaled(tool, &args);
        let store_mutation = is_store_mutation(tool, &args);
        let write_order = self.write_order.clone();
        let order = if store_mutation {
            Some(write_order.lock_owned().await)
        } else {
            None
        };
        let work = self
            .work_permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| ErrorData::internal_error("tool worker pool closed", None))?;
        let worker = self.clone();
        let caller = caller.to_owned();
        tokio::task::spawn_blocking(move || {
            // Cancellation of the HTTP/request future cannot cancel a running
            // blocking task. Keep both guards inside that task so a dropped
            // request never lets a later mutation overtake unfinished work.
            let _order = order;
            let _work = work;
            worker.dispatch_blocking(
                tool,
                args,
                &caller,
                journaled,
                store_mutation,
                expected_revision,
            )
        })
        .await
        .map_err(|error| {
            ErrorData::internal_error(format!("tool worker failed unexpectedly: {error}"), None)
        })?
    }

    /// Run synchronous image and filesystem work away from Tokio's async
    /// workers. Tool handlers are deliberately synchronous: async belongs to
    /// the transport and ordering shell, while the editor core performs
    /// bounded CPU and disk work on the blocking pool.
    fn dispatch_blocking(
        &self,
        tool: ToolName,
        args: Value,
        caller: &str,
        journaled: bool,
        store_mutation: bool,
        expected_revision: Option<u64>,
    ) -> Result<CallToolResult, ErrorData> {
        // The async order lock coordinates sessions in this server; the file
        // lock also coordinates separate CLI and daemon processes. The caller
        // keeps the order guard through this complete blocking operation, so
        // pixels and provenance still commit in one order.
        let _store_lock = {
            let studio = self.studio();
            if store_mutation {
                studio.lock_store_exclusive()
            } else {
                studio.lock_store_shared()
            }
        }
        .map_err(|error| ErrorData::internal_error(error, None))?;

        let started = std::time::Instant::now();
        // Short ids are expanded once, under the store lock, so the handler
        // and the journal only ever see full ids.
        let mut args = args;
        if let Err(error) = self.expand_short_ids(&mut args) {
            let result = res(Err(error));
            log_call(tool, &args, caller, &result, started.elapsed());
            return Ok(result);
        }
        let mut result =
            self.invoke_store_call(tool, &args, journaled, store_mutation, expected_revision)?;
        if is_error_result(&result)
            && let Some(target) = mutation_target(tool, &args)
                .map_err(|error| ErrorData::invalid_params(error, None))?
        {
            // Damaged or unsupported saved data is reported, never replaced:
            // the check is read-only and runs under the lock already held.
            if let Ok(Some(reason)) = self.studio().document_damage(&target) {
                // A version mismatch is intact work: never point it at reset.
                result = res(Err(
                    if matches!(
                        reason,
                        atelier_studio::DocumentReadError::UnsupportedFormat(_)
                    ) {
                        format!(
                            "document '{target}' was saved in a format this build does not read \
                         and was left unchanged: {reason}. Open it with the Atelier version \
                         that wrote it."
                        )
                    } else {
                        format!(
                            "document '{target}' is damaged and was left unchanged: {reason}. \
                         Inspect it with `atelier library verify`; \
                         `atelier library reset {target}` replaces it with a blank document."
                        )
                    },
                ));
            }
        }
        log_call(tool, &args, caller, &result, started.elapsed());
        Ok(result)
    }

    /// Replace a unique document-id prefix in `doc_id` or `set_doc` with the
    /// full id. Full ids and malformed values pass through untouched.
    fn expand_short_ids(&self, args: &mut Value) -> Result<(), String> {
        let Some(object) = args.as_object_mut() else {
            return Ok(());
        };
        for key in ["doc_id", "set_doc"] {
            if let Some(Value::String(given)) = object.get(key)
                && let Some(full) = self.studio().expand_id_prefix(given)?
            {
                object.insert(key.into(), json!(full));
            }
        }
        Ok(())
    }

    /// Invoke one tool by name: deserialize the args into that tool's own
    /// param struct and run the same handler the MCP router used to reach.
    /// The router is now only the schema registry (it advertises the surface);
    /// this match is the dispatch — one path for every transport. The
    /// count-pin and dispatch-coverage tests keep the two in lockstep.
    fn invoke(&self, tool: ToolName, args: Value) -> Result<CallToolResult, ErrorData> {
        /// Deserialize `args` into the tool's param struct and call its
        /// handler, mirroring rmcp's extractor: a param mismatch is a
        /// protocol-level invalid_params, never a tool result.
        macro_rules! call {
            ($ty:ty, $handler:ident) => {{
                let p = tool_params::<$ty>(tool, args)?;
                self.$handler(Parameters(p))
            }};
        }
        Ok(match tool {
            ToolName::DocApply => call!(DocApply, doc_apply),
            ToolName::ToolHelp => call!(ToolHelp, tool_help),
            ToolName::DocNew => call!(DocNew, doc_new),
            ToolName::ListDocs => call!(ListDocs, list_docs),
            ToolName::DocInfo => call!(DocRef, doc_info),
            ToolName::DeleteDoc => call!(DocRef, delete_doc),
            ToolName::DocLayer => call!(DocLayer, doc_layer),
            ToolName::DocFrame => call!(DocFrame, doc_frame),
            ToolName::DocAddTag => call!(DocAddTag, doc_add_tag),
            ToolName::DocCheckpoint => call!(DocCheckpoint, doc_checkpoint),
            ToolName::DocPalette => call!(DocPalette, doc_palette),
            ToolName::DocDraw => call!(DocDraw, doc_draw),
            ToolName::DocFx => call!(DocFx, doc_fx),
            ToolName::DocRegion => call!(DocRegion, doc_region),
            ToolName::DocRescale => call!(DocRescale, doc_rescale),
            ToolName::DocPaintGrid => call!(DocPaintGrid, doc_paint_grid),
            ToolName::DocDitherRamp => call!(DocDitherRamp, doc_dither_ramp),
            ToolName::DocLook => call!(DocLook, doc_look),
            ToolName::DocDumpRegion => call!(DocDumpRegion, doc_dump_region),
            ToolName::DocSilhouette => call!(DocSilhouette, doc_silhouette),
            ToolName::DocComponents => call!(DocComponents, doc_components),
            ToolName::DocFrameDiff => call!(DocFrameDiff, doc_frame_diff),
            ToolName::DocSeamReport => call!(DocSeamReport, doc_seam_report),
            ToolName::DocAnimAudit => call!(DocAnimAudit, doc_anim_audit),
            ToolName::DocCritique => call!(DocCritique, doc_critique),
            ToolName::DocContactSheet => call!(DocContactSheet, doc_contact_sheet),
            ToolName::DocRef => call!(DocRefOp, doc_ref),
            ToolName::DocExport => call!(DocExport, doc_export),
            ToolName::DocFont => call!(DocFont, doc_font),
        })
    }
}

fn tool_params<T: serde::de::DeserializeOwned>(
    tool: ToolName,
    args: Value,
) -> Result<T, ErrorData> {
    serde_json::from_value(args).map_err(|error| {
        ErrorData::invalid_params(format!("bad params for tool '{tool}': {error}"), None)
    })
}

fn caller_from_meta(
    meta: &RequestMetaObject,
    fallback_caller: String,
) -> Result<String, ErrorData> {
    let Some(raw) = meta.get(SESSION_META_KEY) else {
        return Ok(fallback_caller);
    };
    let session = raw.as_str().ok_or_else(|| {
        ErrorData::invalid_params(
            format!("MCP _meta['{SESSION_META_KEY}'] must be a string"),
            None,
        )
    })?;
    if session.is_empty() || session.len() > 128 || session.chars().any(char::is_control) {
        return Err(ErrorData::invalid_params(
            "atelier session must be 1..=128 bytes with no control characters",
            None,
        ));
    }
    Ok(session.to_string())
}

impl ServerHandler for Atelier {
    fn get_tool(&self, name: &str) -> Option<Tool> {
        Self::tool_definition(name).cloned()
    }

    /// Clients can opt into the authoring surface and request other schemas on demand.
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.advertised_tools()))
    }

    /// Transport glue: snapshot name/args (args default to `{}` to match a
    /// recipe step's shape), work out who is calling — the one
    /// transport-specific concern — then hand off to [`Atelier::dispatch`],
    /// the shared path for live calls.
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let tool = request
            .name
            .parse::<ToolName>()
            .map_err(|error| ErrorData::invalid_params(error, None))?;
        let mut args = request
            .arguments
            .clone()
            .map(Value::Object)
            .unwrap_or_else(|| json!({}));
        if let Some(paths) = &self.http_paths {
            paths.rewrite(tool, &mut args)?;
        }
        // Fallback caller identity for the log line: configured HTTP header,
        // then TCP peer, then `-` for stdio. A per-call `session` in the
        // namespaced MCP metadata overrides it and survives HTTP reconnects.
        let caller = {
            let parts = context.extensions.get::<axum::http::request::Parts>();
            parts
                .and_then(|p| p.headers.get("x-atelier-caller"))
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
                .map(str::to_string)
                .or_else(|| {
                    parts
                        .and_then(|p| {
                            p.extensions
                                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                        })
                        .map(|ci| ci.0.to_string())
                })
                .unwrap_or_else(|| "-".into())
        };
        // rmcp moves protocol `_meta` out of the params and into the request
        // context before invoking the handler.
        let caller = caller_from_meta(&context.meta, caller)?;
        self.dispatch(tool, args, &caller).await.map(Into::into)
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(self.list_prompts_catalog())
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        self.get_prompt_catalog(request)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        self.list_resources_catalog().await
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(self.list_resource_templates_catalog())
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        self.read_resource_catalog(request).await
    }

    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_prompts()
            .enable_resources()
            .build();
        info.server_info = Implementation::new("atelier", env!("CARGO_PKG_VERSION"))
            .with_title("Atelier")
            .with_description("Offline, headless pixel-art editor exposed through a CLI and MCP.")
            .with_website_url(env!("CARGO_PKG_HOMEPAGE"));
        info.instructions = Some(if self.compact_tools {
            "Compact discovery is active. Use tool_help with {} to list names or with name for one schema. \
             Submit edits in doc_apply as ops of {name, arguments}. Omit doc_id, set_doc and expected_revision \
             inside edits. Start a new document with doc_new as the first edit. For later passes, supply \
             doc_id and optionally expected_revision at the top. Repeat an edit with count and integer step \
             increments. Set preview for a contact sheet and inspect with a frame for a pixel grid, optional compare frame, palette check and audit.".into()
        } else {
            format!(
                "Atelier is a stateless, offline pixel-art editor. Keep the doc_id returned \
             by doc_new and pass it explicitly on every later document call; its first 8 \
             or more characters are enough while they are unique. Each doc_draw \
             or doc_fx call applies exactly one operation; use doc_paint_grid for dense pixel \
             rows and doc_look to inspect the result. MCP \
             _meta may carry a log label at \"io.github.marmikshah.atelier/session\", but \
             never tool defaults. Calls are journaled with concrete arguments, so stdio, \
             HTTP, CLI, and replay stay equivalent. Save a \
             doc_checkpoint before destructive edits. Successful document calls return a \
             revision; pass it as expected_revision on a later mutation to reject stale writes. \
             For an editing pass, call doc_apply with ops. Omit doc_id and start with doc_new \
             to create a document. Use repeat for integer increments and preview for one contact sheet. Use inspect with a frame to return its grid and optional compare frame, palette check and audit. \
             All {} tools are advertised.",
                ToolName::ALL.len()
            )
        });
        info
    }
}

#[cfg(test)]
mod tests;
