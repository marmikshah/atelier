//! `atelier replay <file.recipe>` — rebuild through a recorded list of tool
//! calls, in process.
//!
//! The same typed handlers used by MCP apply each step in order inside one
//! private generation. The document and its complete journal become visible
//! together when every step succeeds.
//!
//! Output convention: the per-step log goes to stdout (scriptable, the recipe's
//! visible result), while status/diagnostics go to stderr (header, errors, the
//! final "N step(s) ok" tally) so they don't pollute piped stdout.
//!
//! `--show` replays the same way but publishes nothing: it prints each step
//! with its layer name and the pixels it changed, for a person to read.

mod debug;

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use atelier_mcp::server::{self, ReplaySession};
use atelier_studio::{
    JournalEntry, MAX_EXPORT_SCALE, MAX_JOURNAL_BYTES, ParsedJournal, StoreTransaction, Studio,
    ToolName, parse_journal,
};
use rmcp::model::CallToolResult;

/// One-line usage banner, shared by the `--help` path and the arg-error paths.
const USAGE: &str = "usage: atelier replay <file.recipe | file.adsl | doc-id> [--debug | --step N|last [--frame F] [--image-out FILE.png] | --show [--color auto|always|never] | --export FILE.gif [--scale N]] [--verbose | --json] [--home DIR]";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

impl ColorChoice {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "auto" => Some(Self::Auto),
            "always" => Some(Self::Always),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    fn use_ansi(self) -> bool {
        use std::io::IsTerminal;
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        }
    }
}

#[derive(Clone, Copy)]
struct GifExport<'a> {
    path: &'a str,
    scale: Option<u32>,
}

/// Read the recipe to replay: either a file, or the journal of a document in
/// the store.
///
/// A path wins over an id, so a file named like a document still replays as the
/// file the user pointed at.
///
/// For a document ID, source and destination use the same selected store.
/// Pass a journal file to replay into a different store with `--home`.
pub(crate) fn read_source(path: &Path, label: &str) -> Result<String, String> {
    let file =
        std::fs::File::open(path).map_err(|error| format!("cannot read {label}: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("cannot inspect {label}: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("cannot read {label}: source is not a regular file"));
    }
    let length = metadata.len();
    if length > MAX_JOURNAL_BYTES {
        return Err(format!(
            "cannot read {label}: source is {length} bytes, over the {MAX_JOURNAL_BYTES}-byte replay limit"
        ));
    }
    let capacity = usize::try_from(length.min(MAX_JOURNAL_BYTES)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    file.take(MAX_JOURNAL_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read {label}: {error}"))?;
    if bytes.len() as u64 > MAX_JOURNAL_BYTES {
        return Err(format!(
            "cannot read {label}: source grew beyond the {MAX_JOURNAL_BYTES}-byte replay limit while it was read"
        ));
    }
    String::from_utf8(bytes).map_err(|error| format!("cannot read {label}: not UTF-8: {error}"))
}

/// Resolve the recipe text: a readable file wins, otherwise the path is a
/// document id whose own journal is the source. `home` must be the same store
/// the replay writes into, or a bare id would be read from one store and
/// rebuilt in another.
pub(crate) fn resolve_source(path: &str, home: Option<&Path>) -> Result<String, String> {
    let as_file = Path::new(path);
    if as_file.is_file() {
        return read_source(as_file, path);
    }
    let root = match home {
        Some(dir) => PathBuf::from(dir),
        None => crate::service::default_home(),
    };
    let studio = Studio::with_home(root.clone());
    let _lock = studio.lock_store_shared()?;
    let resolved_id = studio
        .expand_id_prefix(path)?
        .unwrap_or_else(|| path.to_string());
    let doc = root.join("documents").join(&resolved_id);
    if !doc.is_dir() {
        return Err(format!(
            "no file or document '{path}' (looked in {})",
            root.join("documents").display()
        ));
    }
    let journal = doc.join(atelier_studio::JOURNAL_FILE);
    if !journal.is_file() {
        return Err(format!(
            "document '{resolved_id}' has no journal — no replay source is available"
        ));
    }
    read_source(&journal, &format!("{resolved_id}'s journal"))
}

/// Entry point for the `replay` subcommand. Returns a process exit code.
/// `args` is everything after `replay` on the command line.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|arg| {
        matches!(
            arg.split('=').next(),
            Some("--debug" | "--step" | "--frame" | "--image-out")
        )
    }) {
        return debug::run(args);
    }
    let mut path: Option<&str> = None;
    let mut home = None;
    let mut show = false;
    let mut verbose = false;
    let mut as_json = false;
    let mut color = ColorChoice::Auto;
    let mut export_path = None;
    let mut scale = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--home" => {
                if let Err(error) = crate::args::take_home(args, &mut i, &mut home) {
                    eprintln!("replay: {error}");
                    return 2;
                }
                i += 1;
            }
            "--json" | "--verbose" => {
                if as_json || verbose {
                    eprintln!("replay: choose --verbose or --json once");
                    return 2;
                }
                as_json = args[i] == "--json";
                verbose = !as_json;
                i += 1;
            }
            "--export" => {
                let Some(file) = args.get(i + 1).filter(|file| {
                    export_path.is_none()
                        && !file.starts_with('-')
                        && Path::new(file)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
                }) else {
                    eprintln!("replay: --export needs one GIF output path");
                    return 2;
                };
                export_path = Some(file.as_str());
                i += 2;
            }
            "--scale" => {
                let Some(value) = args
                    .get(i + 1)
                    .and_then(|arg| arg.parse::<u32>().ok())
                    .filter(|value| scale.is_none() && (1..=MAX_EXPORT_SCALE).contains(value))
                else {
                    eprintln!("replay: --scale needs one integer from 1 to {MAX_EXPORT_SCALE}");
                    return 2;
                };
                scale = Some(value);
                i += 2;
            }
            "--show" => {
                show = true;
                i += 1;
            }
            "--color" => {
                let Some(value) = args.get(i + 1).and_then(|v| ColorChoice::parse(v)) else {
                    eprintln!("replay: --color needs one of auto, always, or never");
                    return 2;
                };
                color = value;
                i += 2;
            }
            flag if flag.starts_with("--color=") => {
                let Some(value) = ColorChoice::parse(&flag["--color=".len()..]) else {
                    eprintln!("replay: --color needs one of auto, always, or never");
                    return 2;
                };
                color = value;
                i += 1;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                println!("  --scale N    GIF scale from 1 to {MAX_EXPORT_SCALE} (default 4)");
                return 0;
            }
            other if other.starts_with('-') => {
                eprintln!("replay: unknown flag {other}");
                return 2;
            }
            other => {
                if path.is_some() {
                    eprintln!("replay: unexpected extra argument {other}");
                    return 2;
                }
                path = Some(other);
                i += 1;
            }
        }
    }

    let Some(path) = path else {
        eprintln!("{USAGE}");
        return 2;
    };

    if scale.is_some() && export_path.is_none() {
        eprintln!("replay: --scale requires --export");
        return 2;
    }
    if show && (verbose || as_json) {
        eprintln!("replay: --show already selects annotated output");
        return 2;
    }
    if show && export_path.is_some() {
        eprintln!("replay: choose --show or --export");
        return 2;
    }
    if let Some(out) = export_path
        && let (Ok(source), Ok(destination)) =
            (std::fs::canonicalize(path), std::fs::canonicalize(out))
        && source == destination
    {
        eprintln!("replay: choose an output path separate from the input recipe");
        return 2;
    }
    // A bare document id replays that document's own journal — the whole point
    // of journaling by default is that you never had to keep a recipe file.
    let src = match resolve_source(path, home.as_deref()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("replay: {e}");
            return 2;
        }
    };
    let recipe = match parse_source(&src) {
        Ok(recipe) => recipe,
        Err(e) => {
            eprintln!("replay: {e}");
            return 2;
        }
    };

    if recipe.entries.is_empty() {
        eprintln!("replay: recipe has no complete steps");
        return 2;
    }
    if recipe.torn_tail {
        eprintln!("replay: ignored an incomplete final journal line");
    }
    let export = export_path.map(|path| GifExport { path, scale });
    match drive_with_color(
        recipe,
        home.as_deref(),
        show,
        color.use_ansi(),
        export,
        verbose,
        as_json,
    ) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("replay: {e}");
            1
        }
    }
}

/// Build the in-process tool server and run every step in order.
#[cfg(test)]
fn drive(
    recipe: ParsedJournal,
    home: Option<&Path>,
    show: bool,
    export: Option<GifExport<'_>>,
) -> Result<(), String> {
    drive_with_color(recipe, home, show, true, export, false, false)
}

fn drive_with_color(
    recipe: ParsedJournal,
    home: Option<&Path>,
    show: bool,
    ansi: bool,
    export: Option<GifExport<'_>>,
    verbose: bool,
    as_json: bool,
) -> Result<(), String> {
    if show {
        return show_session(&recipe, ansi);
    }
    // `--home` roots an isolated store for the run; otherwise the ambient
    // ATELIER_HOME (or the default) is where the rebuild lands.
    let studio = match home {
        Some(dir) => Studio::with_home(dir.into()),
        None => Studio::new(),
    };
    let id = publish(&recipe, &studio, export, verbose)?;
    if as_json {
        println!(
            "{}",
            json!({"doc_id":id,"steps":recipe.entries.len(),"export":export.map(|e|e.path)})
        );
    } else {
        eprintln!("Replayed {} steps · {id}", recipe.entries.len());
        if let Some(file) = export {
            eprintln!("Exported {}", file.path);
        }
    }
    Ok(())
}

/// `--show`: replay in a private generation that is never published, printing
/// each call with the pixels it changed.
fn show_session(recipe: &ParsedJournal, ansi: bool) -> Result<(), String> {
    let temporary = tempfile::Builder::new()
        .prefix("atelier-replay-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let studio = Studio::with_home(temporary.path().to_owned());
    let transaction = studio.begin_transaction(None)?;
    match run_session(&recipe.entries, &transaction, Some(ansi), false, |_, _| {
        Ok(())
    }) {
        // The reader closed the pager or pipe: stop without complaint.
        Err(error) if error == OUTPUT_CLOSED => return Ok(()),
        other => other?,
    };
    eprintln!(
        "replay: showed {} step(s); nothing was saved",
        recipe.entries.len()
    );
    Ok(())
}

pub(crate) fn parse_source(src: &str) -> Result<ParsedJournal, String> {
    if atelier_studio::dsl::is_dsl_source(src) {
        Ok(ParsedJournal {
            entries: atelier_studio::dsl::parse_dsl(src, None)?,
            torn_tail: false,
        })
    } else {
        parse_journal(src)
    }
}

/// Replay into one private generation, then publish the completed document.
///
/// The outer store lock protects transaction cleanup and the final publication
/// from other processes, including export of the newly minted document.
pub(crate) fn restore(recipe: &ParsedJournal, studio: &Studio) -> Result<String, String> {
    publish(recipe, studio, None, false)
}

#[cfg(test)]
fn run_atomic_session(
    recipe: &ParsedJournal,
    studio: &Studio,
    export: Option<GifExport<'_>>,
) -> Result<String, String> {
    publish(recipe, studio, export, false)
}

fn publish(
    recipe: &ParsedJournal,
    studio: &Studio,
    export: Option<GifExport<'_>>,
    verbose: bool,
) -> Result<String, String> {
    let _store_lock = studio.lock_store_exclusive()?;
    studio.cleanup_stale_transactions()?;
    let transaction = studio.begin_transaction(None)?;
    let minted = run_session(&recipe.entries, &transaction, None, verbose, |_, _| Ok(()))
        .map_err(|error| format!("{error}; no replayed document was published"))?;

    let commit = transaction
        .commit(&minted)
        .map_err(|error| format!("{error}; no replayed document was published"))?;
    match commit {
        atelier_studio::CommitOutcome::Durable => {}
        atelier_studio::CommitOutcome::DurabilityUncertain { warning } => {
            eprintln!("replay: warning: {warning}");
        }
    }

    if let Some(GifExport { path, scale }) = export {
        studio
            .doc_export(
                &minted,
                atelier_studio::ExportOp::Anim,
                path,
                scale,
                None,
                Some(atelier_studio::AnimationFormat::Gif),
                None,
                None,
            )
            .map_err(|error| {
                format!("document {minted} was saved, GIF export to '{path}' failed: {error}")
            })?;
    }
    Ok(minted)
}

/// Apply each step in recipe order against an
/// isolated store. Returns the newly minted document id for publication.
///
/// Recorded document ids never reach the server verbatim: `doc_new` always
/// mints a fresh opaque id, so every later target is rewritten to the id this
/// run actually received.
fn run_session(
    entries: &[JournalEntry],
    stage: &StoreTransaction,
    show_ansi: Option<bool>,
    verbose: bool,
    mut observe: impl FnMut(usize, &mut ReplaySession<'_>) -> Result<(), String>,
) -> Result<String, String> {
    if verbose {
        eprintln!("== replaying journal");
    }

    let mut session = ReplaySession::new(stage);
    let mut identity: Option<(String, String)> = None;
    for (idx, step) in entries.iter().enumerate() {
        let mut args = step.args.clone();
        let recorded = if step.tool == ToolName::DocNew {
            match take_recorded_id(&mut args) {
                Ok(recorded) => Some(recorded),
                Err(error) => {
                    print_step(idx, step, &format!("ERROR {error}"));
                    return Err(format!("step {} ({}) failed: {error}", idx + 1, step.tool));
                }
            }
        } else {
            if let Err(error) = remap_ids(&mut args, identity.as_ref()) {
                print_step(idx, step, &format!("ERROR {error}"));
                return Err(format!("step {} ({}) failed: {error}", idx + 1, step.tool));
            }
            None
        };
        let result = match session.apply(step.tool, args) {
            Ok(result) => result,
            // Protocol error (malformed args) — recipe parsing already rejects
            // unknown tools. A recipe is a narrative, so the first failed step
            // ends the run.
            Err(e) => {
                if verbose {
                    print_step(idx, step, &format!("ERROR {e}"));
                }
                return Err(format!("step {} ({}) failed: {e}", idx + 1, step.tool));
            }
        };
        // atelier tools surface their own errors as a {"error": ...} text
        // payload with isError set; treat that as a failed step too.
        let is_error = server::is_error_result(&result);
        if let Some(ansi) = show_ansi
            && !is_error
        {
            if !emit(&shown_step_colored(&session, idx, step, &result, ansi)) {
                return Err(OUTPUT_CLOSED.into());
            }
        } else if verbose {
            print_step(idx, step, &summarize(&result));
        }
        if is_error {
            let detail = server::result_json(&result)
                .and_then(|payload| payload["error"].as_str().map(str::to_owned))
                .unwrap_or_else(|| summarize(&result));
            return Err(format!("step {} ({}) failed: {detail}", idx + 1, step.tool));
        }

        // Map recorded id → minted id so every later step follows this run's
        // document, not whatever the recorded id happens to name in the store.
        if let Some(recorded) = recorded {
            let Some(minted) = minted_id(&result) else {
                return Err(format!(
                    "step {} (doc_new) returned no document id — cannot remap later steps",
                    idx + 1
                ));
            };
            if recorded != minted && verbose {
                eprintln!("replay: '{recorded}' rebuilds as '{minted}'");
            }
            identity = Some((recorded, minted));
        }
        observe(idx + 1, &mut session)?;
    }

    session.finish()
}

/// Remove the concrete id stamped into the recorded `doc_new` arguments. The
/// replayed call mints a new id; later targets are remapped to it.
fn take_recorded_id(args: &mut Map<String, Value>) -> Result<String, String> {
    match args.remove("doc_id") {
        Some(Value::String(id)) if !id.is_empty() => Ok(id),
        Some(_) => Err("doc_new doc_id must be a non-empty string".into()),
        None => Err(
            "journal doc_new is missing required args.doc_id — a recipe starts with the doc_new call that stamps its document id"
                .into(),
        ),
    }
}

/// Rewrite targets through the single recorded-to-minted document identity.
/// Covers each id-bearing field on the tool surface: `doc_id` everywhere,
/// plus doc_palette's `set_doc`.
fn remap_ids(
    args: &mut Map<String, Value>,
    identity: Option<&(String, String)>,
) -> Result<(), String> {
    for key in ["doc_id", "set_doc"] {
        let Some(recorded) = args.get(key).and_then(Value::as_str) else {
            continue;
        };
        if let Some((_, minted)) = identity.filter(|(source, _)| source == recorded) {
            args.insert(key.into(), json!(minted));
        } else {
            return Err(format!(
                "recorded document id '{recorded}' in `{key}` has no doc_new mapping"
            ));
        }
    }
    Ok(())
}

/// Pull the minted id out of a `doc_new` result.
fn minted_id(result: &CallToolResult) -> Option<String> {
    server::result_json(result)?
        .get("doc_id")
        .and_then(Value::as_str)
        .map(str::to_string)
}

#[cfg(test)]
fn shown_step(
    session: &ReplaySession<'_>,
    idx: usize,
    step: &JournalEntry,
    result: &CallToolResult,
) -> String {
    shown_step_colored(session, idx, step, result, true)
}

/// One step for `--show`: what was called, on which layer by name, and the
/// frame's pixels inside the area the call changed.
fn shown_step_colored(
    session: &ReplaySession<'_>,
    idx: usize,
    step: &JournalEntry,
    result: &CallToolResult,
    ansi: bool,
) -> String {
    let tool = step.tool.as_str();
    let mut out = format!(
        "[{}] {}",
        idx + 1,
        tool.strip_prefix("doc_").unwrap_or(tool)
    );
    for key in ["op", "name"] {
        if let Some(word) = step.args.get(key).and_then(Value::as_str) {
            out.push_str(&format!(" {word}"));
        }
    }
    if let Some(layer) = step.args.get("layer").and_then(Value::as_u64) {
        match session.layer_name(layer as usize) {
            Some(name) => out.push_str(&format!(" · layer {layer} \"{name}\"")),
            None => out.push_str(&format!(" · layer {layer}")),
        }
    }
    let frame = step.args.get("frame").and_then(Value::as_u64);
    if let Some(frame) = frame {
        out.push_str(&format!(" · frame {frame}"));
    }
    let bbox = server::result_json(result).and_then(|report| {
        let bbox = report.get("change_bbox")?.as_array()?;
        let edge = |index: usize| i32::try_from(bbox.get(index)?.as_i64()?).ok();
        Some([edge(0)?, edge(1)?, edge(2)?, edge(3)?])
    });
    let Some([x0, y0, x1, y1]) = bbox else {
        out.push('\n');
        return out;
    };
    let (width, height) = (x1 - x0 + 1, y1 - y0 + 1);
    out.push_str(&format!(" · {width}×{height} at {x0},{y0}\n"));
    let dump = session
        .hex_region(frame.unwrap_or(0) as usize, (x0, y0, x1, y1))
        .ok();
    match dump.as_ref().and_then(|dump| dump["rows"].as_array()) {
        Some(rows) => {
            for row in rows {
                out.push_str("  ");
                let text = row.as_str().unwrap_or("");
                out.push_str(&if ansi {
                    paint_row(text)
                } else {
                    paint_row_plain(text)
                });
                out.push('\n');
            }
        }
        None => out.push_str("  (area too large to draw)\n"),
    }
    out
}

fn paint_row_plain(row: &str) -> String {
    let mut out = String::new();
    for token in row.split(' ') {
        if token.starts_with('#') && token.len() >= 7 {
            out.push_str("██");
        } else {
            out.push_str("··");
        }
    }
    out
}

/// One row of `#rrggbb(aa)` / `.` tokens as terminal true-colour cells, two
/// columns per pixel so pixels come out roughly square.
fn paint_row(row: &str) -> String {
    let mut out = String::new();
    for token in row.split(' ') {
        let channel = |at: usize| {
            token
                .get(at..at + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
        };
        match (channel(1), channel(3), channel(5)) {
            (Some(r), Some(g), Some(b)) => out.push_str(&format!("\x1b[48;2;{r};{g};{b}m  ")),
            _ => out.push_str("\x1b[0;2m··"),
        }
    }
    out.push_str("\x1b[0m");
    out
}

const OUTPUT_CLOSED: &str = "output closed";

/// Write to stdout, reporting a closed pipe instead of panicking on it.
fn emit(text: &str) -> bool {
    use std::io::Write;
    std::io::stdout().write_all(text.as_bytes()).is_ok()
}

/// One-line per-step report: `[N] tool — summary`. Goes to stdout. A closed
/// pipe does not stop the replay; the document is still rebuilt.
fn print_step(idx: usize, step: &JournalEntry, summary: &str) {
    emit(&format!("[{}] {} — {summary}\n", idx + 1, step.tool));
}

/// Condense a tool result into a single readable line. atelier returns its
/// JSON payload in a text content block — but image-first results (doc_look,
/// diff overlays) put the PNG block before it, so take the first TEXT block
/// rather than dumping base64; fall back to a debug dump of the shape.
fn summarize(result: &CallToolResult) -> String {
    let line = match result.content.iter().find_map(|c| c.as_text()) {
        Some(t) => t.text.clone(),
        None => format!("{result:?}"),
    };
    // Keep the log scannable.
    const MAX: usize = 200;
    if line.chars().count() > MAX {
        let truncated: String = line.chars().take(MAX).collect();
        format!("{truncated}…")
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atelier_mcp::server::Atelier;
    use rmcp::model::ContentBlock as Content;

    const ID: &str = "550e8400-e29b-41d4-a716-446655440000";
    const RECORDED_ID: &str = "123e4567-e89b-42d3-a456-426614174000";
    const MISSING_ID: &str = "f47ac10b-58cc-4372-a567-0e02b2c3d479";

    fn text_result(text: &str) -> CallToolResult {
        CallToolResult::success(vec![Content::text(text)])
    }

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn recorded_identity_is_required_and_removed_before_dispatch() {
        let mut args = object(json!({
            "name": "Hero",
            "doc_id": ID
        }));
        assert_eq!(take_recorded_id(&mut args).unwrap(), ID);
        assert_eq!(args, object(json!({"name": "Hero"})));

        let mut unstamped = object(json!({"name": "Hero"}));
        assert!(take_recorded_id(&mut unstamped).is_err());
    }

    #[test]
    fn remap_rewrites_every_id_bearing_field() {
        let identity = (RECORDED_ID.to_string(), ID.to_string());
        let mut args = object(json!({
            "doc_id": RECORDED_ID,
            "set_doc": RECORDED_ID,
            "name": "hero"
        }));
        remap_ids(&mut args, Some(&identity)).unwrap();
        assert_eq!(
            args,
            object(json!({
                "doc_id": ID,
                "set_doc": ID,
                "name": "hero"
            }))
        );
        let mut unresolved = object(json!({"doc_id": MISSING_ID}));
        assert!(remap_ids(&mut unresolved, Some(&identity)).is_err());
    }

    #[test]
    fn minted_id_reads_the_new_payload() {
        let result = text_result(&format!("{{\"doc_id\":\"{ID}\",\"width\":8}}"));
        assert_eq!(minted_id(&result).as_deref(), Some(ID));
        let empty = CallToolResult::success(vec![]);
        assert_eq!(minted_id(&empty), None);
    }

    #[test]
    fn summarize_pulls_text_content() {
        let result = text_result("{\"doc_id\":\"x\",\"w\":8}");
        assert_eq!(summarize(&result), "{\"doc_id\":\"x\",\"w\":8}");
    }

    #[test]
    fn summarize_skips_leading_image_blocks() {
        // img_result puts the PNG first and the JSON report second — the log
        // line must be the report, never truncated base64.
        let result = CallToolResult::success(vec![
            Content::image("iVBORw0KGgo".to_string(), "image/png".to_string()),
            Content::text("{\"path\":\"p.png\"}"),
        ]);
        assert_eq!(summarize(&result), "{\"path\":\"p.png\"}");
    }

    #[test]
    fn summarize_truncates_long_lines() {
        let long = "a".repeat(500);
        let result = text_result(&long);
        let s = summarize(&result);
        assert!(s.ends_with('…'));
        assert!(s.chars().count() <= 201);
    }

    #[test]
    fn source_size_is_rejected_from_metadata_before_reading() {
        let path = std::env::temp_dir().join(format!(
            "atelier-replay-oversize-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_JOURNAL_BYTES + 1).unwrap();

        let error = read_source(&path, "oversize recipe").unwrap_err();
        assert!(
            error.contains(&format!("{}-byte replay limit", MAX_JOURNAL_BYTES)),
            "{error}"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn show_names_the_layer_draws_the_change_and_saves_nothing() {
        let home =
            std::env::temp_dir().join(format!("atelier-replay-show-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let recipe = parse_journal(&format!(
            "{{\"name\":\"doc_new\",\"arguments\":{{\"doc_id\":\"{RECORDED_ID}\",\"name\":\"shown\",\"width\":4,\"height\":4}}}}\n\
             {{\"name\":\"doc_layer\",\"arguments\":{{\"doc_id\":\"{RECORDED_ID}\",\"op\":\"add\",\"name\":\"ink\"}}}}\n\
             {{\"name\":\"doc_paint_grid\",\"arguments\":{{\"doc_id\":\"{RECORDED_ID}\",\"layer\":1,\"frame\":0,\"x\":1,\"y\":2,\"legend\":{{\"K\":\"#102030\"}},\"rows\":[\"K.K\"]}}}}\n"
        ))
        .unwrap();
        let studio = Studio::with_home(home.clone());
        let transaction = studio.begin_transaction(None).unwrap();
        let mut staged = server::ReplaySession::new(&transaction);
        let mut minted = String::new();
        let mut shown = String::new();
        for (idx, step) in recipe.entries.iter().enumerate() {
            let mut args = step.args.clone();
            if idx == 0 {
                args.remove("doc_id");
            } else {
                args.insert("doc_id".into(), json!(minted));
            }
            let result = staged.apply(step.tool, args).unwrap();
            if idx == 0 {
                minted = minted_id(&result).unwrap();
            }
            shown.push_str(&shown_step(&staged, idx, step, &result));
        }
        let ink = "\x1b[48;2;16;32;48m  ";
        assert_eq!(
            shown,
            format!(
                "[1] new shown\n[2] layer add ink\n\
                 [3] paint_grid · layer 1 \"ink\" · frame 0 · 3×1 at 1,2\n  \
                 {ink}\x1b[0;2m··{ink}\x1b[0m\n"
            )
        );
        assert_eq!(
            paint_row("#10203080 ."),
            format!("{ink}\x1b[0;2m··\x1b[0m"),
            "a translucent pixel shows its colour"
        );
        drop(transaction);
        drive(recipe, Some(&home), true, None).unwrap();
        assert_eq!(Studio::with_home(home.clone()).list_docs()["count"], 0);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn explicit_home_uses_the_same_documents_layout_as_atelier_home() {
        let home =
            std::env::temp_dir().join(format!("atelier-replay-home-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let recipe = parse_journal(&format!(
            "{{\"name\":\"doc_new\",\"arguments\":{{\"doc_id\":\"{RECORDED_ID}\",\"name\":\"home-layout\",\"width\":4,\"height\":4}}}}\n"
        ))
        .unwrap();

        drive(recipe, Some(&home), false, None).unwrap();

        let studio = Studio::with_home(home.clone());
        assert_eq!(studio.list_docs()["count"], 1);
        assert!(home.join("documents").is_dir());
        assert!(
            std::fs::read_dir(&home)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.path().is_dir())
                .all(|entry| entry.file_name() == "documents"),
            "--home must not place document ids directly below the home"
        );

        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn consecutive_strokes_share_pixels_then_flush_before_other_tools_and_commit() {
        let home = tempfile::tempdir().unwrap();
        let studio = Studio::with_home(home.path().to_owned());
        let stage = studio.begin_transaction(None).unwrap();
        let mut session = server::ReplaySession::new(&stage);
        let new = session
            .apply(
                ToolName::DocNew,
                object(json!({"name":"ink","width":2,"height":1})),
            )
            .unwrap();
        let id = minted_id(&new).unwrap();
        let pixel = |studio: &Studio, frame| {
            studio
                .doc_dump_region(
                    &id,
                    frame,
                    None,
                    Some((0, 0, 0, 0)),
                    atelier_studio::DumpMode::Hex,
                )
                .unwrap()["rows"][0]
                .clone()
        };
        let draw =
            object(json!({"doc_id":id,"layer":0,"frame":0,"op":"fill_cel","color":"#123456"}));
        let fx = object(
            json!({"doc_id":id,"layer":0,"frame":0,"op":"replace_color","from":"#123456","to":"#abcdef","expected_revision":2}),
        );
        session.apply(ToolName::DocDraw, draw).unwrap();
        let ack = server::result_json(&session.apply(ToolName::DocFx, fx).unwrap()).unwrap();
        assert_eq!(ack["pixels_changed"], 2);
        assert_eq!(ack["change_bbox"], json!([0, 0, 1, 0]));
        assert_eq!(ack["revision"], 3);
        assert_eq!(session.layer_name(0).as_deref(), Some("Layer 1"));
        assert_eq!(
            session.hex_region(0, (0, 0, 0, 0)).unwrap()["rows"][0],
            "#abcdef"
        );
        assert_eq!(
            pixel(stage.studio(), 0),
            ".",
            "strokes rewrote the staging files"
        );

        let copy = object(json!({"doc_id":id,"op":"add","copy_from":0}));
        session.apply(ToolName::DocFrame, copy).unwrap();
        assert_eq!(pixel(stage.studio(), 1), "#abcdef");
        let clear = object(json!({"doc_id":id,"layer":0,"frame":0,"op":"clear_cel"}));
        session.apply(ToolName::DocDraw, clear).unwrap();
        let target = session.finish().unwrap();
        stage.commit(&target).unwrap();
        assert_eq!(pixel(&studio, 0), ".");
        assert_eq!(pixel(&studio, 1), "#abcdef");
        assert_eq!(studio.document_revision(&id).unwrap(), 5);
        assert_eq!(studio.journal(&id).unwrap().len(), 5);
    }

    #[test]
    fn replay_guards_observe_prior_mutations_and_read_steps_stay_out_of_the_journal() {
        let dir =
            std::env::temp_dir().join(format!("atelier-replay-guards-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let studio = Studio::with_docs_dir(dir.clone());
        let source = [
            json!({"name": "doc_new", "arguments": {"name": "guarded", "width": 2, "height": 2, "doc_id": RECORDED_ID}}),
            json!({"name": "doc_font", "arguments": {"op": "get", "doc_id": RECORDED_ID}}),
            json!({"name": "doc_layer", "arguments": {"op": "add", "name": "ink", "doc_id": RECORDED_ID, "expected_revision": 1}}),
        ].map(|step| format!("{step}\n")).concat();
        let recipe = parse_journal(&source).unwrap();
        let id = run_atomic_session(&recipe, &studio, None).unwrap();
        assert_eq!(studio.document_revision(&id).unwrap(), 2);
        let journal = studio.journal(&id).unwrap();
        assert_eq!(journal.len(), 2);
        assert_eq!(journal[1].tool, ToolName::DocLayer);
        assert!(!journal[1].args.contains_key("expected_revision"));
        let mut stale = recipe;
        stale.entries[2]
            .args
            .insert("expected_revision".into(), json!(0));
        let error = run_atomic_session(&stale, &studio, None).unwrap_err();
        assert!(error.contains("current revision is 1"), "{error}");
        assert_eq!(studio.list_docs()["count"], 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_recipe_publishes_none_of_its_steps() {
        let dir = std::env::temp_dir().join(format!(
            "atelier-replay-atomic-failure-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let studio = Studio::with_docs_dir(dir.clone());
        let source = [
            json!({"name":"doc_new","arguments":{"doc_id":RECORDED_ID,"name":"rolled-back","width":4,"height":4}}),
            json!({"name":"doc_draw","arguments":{"doc_id":RECORDED_ID,"layer":0,"frame":0,"op":"fill_cel","color":"#ff00aa"}}),
            json!({"name":"doc_draw","arguments":{"doc_id":RECORDED_ID,"layer":0,"frame":0,"op":"not_a_real_operation"}}),
        ].map(|step| format!("{step}\n")).concat();
        let recipe = parse_journal(&source).unwrap();

        let error = run_atomic_session(&recipe, &studio, None).unwrap_err();

        assert!(error.contains("step 3 (doc_draw) failed"), "{error}");
        assert!(
            error.contains("no replayed document was published"),
            "{error}"
        );
        assert_eq!(studio.list_docs()["count"], 0);
        let transaction_root = dir.join(".transactions");
        assert!(
            !transaction_root.exists()
                || std::fs::read_dir(&transaction_root)
                    .unwrap()
                    .next()
                    .is_none(),
            "failed replay must not leave a staged generation"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    /// The exact-pixel gate replay has always claimed but never enforced:
    /// a document rebuilt from its own journal must render byte-identical
    /// to the original. Bytes, not just structure — a deterministic encoder
    /// makes byte equality exactly pixel equality.
    #[tokio::test]
    async fn replayed_document_renders_pixel_identical_to_the_original() {
        async fn dispatch_ok(atelier: &Atelier, tool: &str, args: Value) -> Value {
            let name = tool.parse::<ToolName>().unwrap();
            let r = atelier
                .dispatch(name, args, "test")
                .await
                .expect("dispatch");
            assert!(
                !server::is_error_result(&r),
                "{tool} failed: {:?}",
                server::result_json(&r)
            );
            server::result_json(&r).unwrap()
        }

        let tag = format!("atelier-test-replay-px-{}", std::process::id());
        let (dir_a, dir_b) = (
            std::env::temp_dir().join(format!("{tag}-a")),
            std::env::temp_dir().join(format!("{tag}-b")),
        );
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);

        // Build a document through dispatch, so every mutation lands in its
        // journal — palette set, index-legend grid paint, and ranged edits.
        let studio_a = Studio::with_docs_dir(dir_a.clone());
        let atelier_a = Atelier::with_studio(studio_a.clone());
        let created = dispatch_ok(
            &atelier_a,
            "doc_new",
            json!({"name": "px", "width": 8, "height": 8}),
        )
        .await;
        let doc_id = created["doc_id"].as_str().unwrap();
        dispatch_ok(
            &atelier_a,
            "doc_frame",
            json!({"doc_id": doc_id, "op": "add", "count": 2}),
        )
        .await;
        dispatch_ok(
            &atelier_a,
            "doc_palette",
            json!({"op": "set", "doc_id": doc_id, "colors": [[10, 20, 30], [200, 30, 30], [30, 30, 200]]}),
        )
        .await;
        let revision_before_range = studio_a.document_revision(doc_id).unwrap();
        let journal_before_range = studio_a.journal(doc_id).unwrap().len();
        let ranged = dispatch_ok(
            &atelier_a,
            "doc_draw",
            json!({"doc_id": doc_id, "layer": 0, "frame": 0, "frame_to": 2,
                   "op": "pencil", "points": [[0, 0]], "color": [200, 30, 30]}),
        )
        .await;
        assert_eq!(ranged["frames_targeted"], 3);
        assert_eq!(ranged["revision"], revision_before_range + 1);
        let journal_after_range = studio_a.journal(doc_id).unwrap();
        assert_eq!(journal_after_range.len(), journal_before_range + 1);
        assert_eq!(journal_after_range.last().unwrap().tool, ToolName::DocDraw);
        assert_eq!(journal_after_range.last().unwrap().args["frame_to"], 2);
        assert_eq!(
            studio_a.document_revision(doc_id).unwrap(),
            revision_before_range + 1,
            "one ranged call increments the document revision once"
        );
        dispatch_ok(
            &atelier_a,
            "doc_fx",
            json!({"doc_id": doc_id, "layer": 0, "frame": 0, "frame_to": 2,
                   "op": "shift", "dx": 1, "dy": 0}),
        )
        .await;
        dispatch_ok(
            &atelier_a,
            "doc_paint_grid",
            json!({"doc_id": doc_id, "layer": 0, "frame": 0, "x": 1, "y": 1,
                   "legend": {"a": 0, "b": 1}, "rows": ["aba", "bab", "aba"]}),
        )
        .await;
        dispatch_ok(
            &atelier_a,
            "doc_draw",
            json!({"doc_id": doc_id, "layer": 0, "frame": 0, "op": "rect",
                   "x0": 5, "y0": 5, "x1": 7, "y1": 7, "color": [30, 30, 200], "fill": true}),
        )
        .await;
        let render = |studio: &Studio, id: &str, frame: usize| {
            studio
                .look(
                    id,
                    frame,
                    &atelier_studio::LookOptions {
                        scale: Some(4),
                        ..Default::default()
                    },
                )
                .unwrap()
                .0
        };
        let original: Vec<Vec<u8>> = (0..=2)
            .map(|frame| render(&studio_a, doc_id, frame))
            .collect();

        // Replay the journal into a fresh store and export the rebuild.
        let journal =
            std::fs::read_to_string(dir_a.join(doc_id).join(atelier_studio::JOURNAL_FILE)).unwrap();
        let recipe = parse_journal(&journal).unwrap();
        assert!(recipe.entries.len() >= 7, "the journal drives the rebuild");
        let studio_b = Studio::with_docs_dir(dir_b.clone());
        let committed_id = run_atomic_session(&recipe, &studio_b, None).unwrap();
        let replayed_docs = studio_b.list_docs();
        let replay_id = replayed_docs["documents"][0]["doc_id"].as_str().unwrap();
        assert_eq!(committed_id, replay_id);
        let rebuilt =
            std::fs::read_to_string(dir_b.join(replay_id).join(atelier_studio::JOURNAL_FILE))
                .unwrap();
        assert_eq!(rebuilt, journal.replace(doc_id, replay_id));
        assert_eq!(
            studio_b.document_revision(replay_id).unwrap(),
            recipe.entries.len() as u64,
            "the outer atomic publication must preserve inner step revisions without adding one"
        );
        let replayed: Vec<Vec<u8>> = (0..=2)
            .map(|frame| render(&studio_b, replay_id, frame))
            .collect();

        assert_eq!(
            original, replayed,
            "a journaled rebuild must export pixel-identical pixels"
        );
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }
}
