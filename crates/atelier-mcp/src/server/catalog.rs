//! MCP Prompts and MCP Resources exposed by [`super::Atelier`].
//!
//! Prompts expose the bundled pixel-art skills as parameterised workflow
//! templates. Resources expose those same skills as `text/markdown`, plus
//! read-only live inspection of stored documents (`info`, `recipe`, and
//! `preview.png`) under `atelier://`.

use base64::Engine as _;
use rmcp::ErrorData;
use rmcp::model::{
    GetPromptRequestParams, GetPromptResponse, GetPromptResult, ListPromptsResult,
    ListResourceTemplatesResult, ListResourcesResult, Prompt, PromptArgument, PromptMessage,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, ResourceTemplate, Role,
};
use serde_json::{Value, json};

use atelier_studio::LookOptions;

use crate::skills::{self, Skill};

use super::{Atelier, MAX_INLINE_PNG_BYTES};

/// Maximum per-document resources expanded eagerly in `resources/list`.
/// Larger stores remain fully addressable through `atelier://documents` and the
/// `atelier://documents/{doc_id}/*` URI templates.
const MAX_LISTED_DOCUMENT_RESOURCES: usize = 32;

impl Atelier {
    pub(super) fn list_prompts_catalog(&self) -> ListPromptsResult {
        let items = skills::ALL
            .iter()
            .map(|skill| {
                Prompt::new(
                    skill.name,
                    Some(skill.description),
                    Some(vec![
                        PromptArgument::new("brief")
                            .with_title("Brief")
                            .with_description(
                                "Subject, canvas dimensions, palette, glyph set, or review criteria.",
                            )
                            .with_required(false),
                        PromptArgument::new("doc_id")
                            .with_title("Document ID")
                            .with_description(
                                "Existing document UUID (or unique 8+ char prefix) to inspect or continue editing.",
                            )
                            .with_required(false),
                    ]),
                )
                .with_title(skill.title)
            })
            .collect();
        ListPromptsResult::with_all_items(items)
    }

    pub(super) fn get_prompt_catalog(
        &self,
        request: GetPromptRequestParams,
    ) -> Result<GetPromptResponse, ErrorData> {
        let Some(skill) = Skill::by_name_or_short(&request.name) else {
            let known = skills::ALL
                .iter()
                .map(|s| s.name)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(ErrorData::invalid_params(
                format!(
                    "unknown prompt '{}' — expected one of: {known}",
                    request.name
                ),
                None,
            ));
        };
        let mut context_lines = Vec::new();
        if let Some(args) = &request.arguments {
            for (key, label) in [("doc_id", "Target document"), ("brief", "Brief")] {
                if let Some(value) = args.get(key) {
                    let text = value.as_str().ok_or_else(|| {
                        ErrorData::invalid_params(
                            format!("prompt argument '{key}' must be a string"),
                            None,
                        )
                    })?;
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        context_lines.push(format!("- {label}: {trimmed}"));
                    }
                }
            }
        }
        let body = if context_lines.is_empty() {
            skill.body.trim().to_owned()
        } else {
            format!(
                "## Session context\n\n{}\n\n{}",
                context_lines.join("\n"),
                skill.body.trim()
            )
        };
        Ok(
            GetPromptResult::new(vec![PromptMessage::new_text(Role::User, body)])
                .with_description(skill.description)
                .into(),
        )
    }

    pub(super) fn list_resource_templates_catalog(&self) -> ListResourceTemplatesResult {
        let (last, others) = skills::ALL.split_last().expect("bundled skills");
        let selectors = others
            .iter()
            .map(|skill| skill.short)
            .collect::<Vec<_>>()
            .join("`, `");
        ListResourceTemplatesResult::with_all_items(vec![
            ResourceTemplate::new("atelier://skills/{skill}", "atelier-skill")
                .with_title("Atelier Workflow Skill")
                .with_description(format!(
                    "Bundled pixel-art workflow guide (`{selectors}`, or `{}`).",
                    last.short
                ))
                .with_mime_type("text/markdown"),
            ResourceTemplate::new("atelier://documents/{doc_id}/info", "document-info")
                .with_title("Document Structure & Metadata")
                .with_description(
                    "Canvas dimensions, layers, frames, tags, palette, and font metadata for `doc_id` (UUID or 8+ char prefix).",
                )
                .with_mime_type("application/json"),
            ResourceTemplate::new("atelier://documents/{doc_id}/recipe", "document-recipe")
                .with_title("Document Recipe Journal")
                .with_description(
                    "Replayable JSON Lines edit journal (`doc.recipe`) for `doc_id` (UUID or 8+ char prefix).",
                )
                .with_mime_type("application/x-ndjson"),
            ResourceTemplate::new(
                "atelier://documents/{doc_id}/preview.png",
                "document-preview",
            )
            .with_title("Document Frame-0 PNG Preview")
            .with_description(
                "Rendered 4x nearest-neighbour PNG preview of frame 0 for `doc_id` (UUID or 8+ char prefix).",
            )
            .with_mime_type("image/png"),
        ])
    }

    pub(super) async fn list_resources_catalog(&self) -> Result<ListResourcesResult, ErrorData> {
        let mut items: Vec<Resource> = skills::ALL
            .iter()
            .map(|skill| {
                let md = skill.skill_md();
                Resource::new(format!("atelier://skills/{}", skill.short), skill.name)
                    .with_title(skill.title)
                    .with_description(skill.description)
                    .with_mime_type("text/markdown")
                    .with_size(md.len() as u64)
            })
            .collect();
        items.push(
            Resource::new("atelier://documents", "documents")
                .with_title("Atelier Document Store")
                .with_description("Summary listing of pixel-art documents in the active store.")
                .with_mime_type("application/json"),
        );

        if self.studio().documents_dir().is_dir() {
            let work = self
                .work_permits
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| ErrorData::internal_error("tool worker pool closed", None))?;
            let studio = self.studio().clone();
            let doc_items =
                tokio::task::spawn_blocking(move || -> Result<Vec<Resource>, String> {
                    let _work = work;
                    let _lock = studio.lock_store_shared()?;
                    let listed =
                        studio.list_docs_page(None, None, None, MAX_LISTED_DOCUMENT_RESOURCES)?;
                    let mut out = Vec::new();
                    if let Some(docs) = listed.get("documents").and_then(Value::as_array) {
                        for doc in docs {
                            let Some(id) = doc.get("doc_id").and_then(Value::as_str) else {
                                continue;
                            };
                            if doc.get("error").is_some() {
                                continue;
                            }
                            let label = doc.get("name").and_then(Value::as_str).unwrap_or(id);
                            let short = &id[..id.len().min(8)];
                            out.push(
                                Resource::new(
                                    format!("atelier://documents/{id}/info"),
                                    format!("{label} ({short}) info"),
                                )
                                .with_title(format!("{label} — Structure"))
                                .with_mime_type("application/json"),
                            );
                            out.push(
                                Resource::new(
                                    format!("atelier://documents/{id}/recipe"),
                                    format!("{label} ({short}) recipe"),
                                )
                                .with_title(format!("{label} — Recipe"))
                                .with_mime_type("application/x-ndjson"),
                            );
                            out.push(
                                Resource::new(
                                    format!("atelier://documents/{id}/preview.png"),
                                    format!("{label} ({short}) preview"),
                                )
                                .with_title(format!("{label} — Preview"))
                                .with_mime_type("image/png"),
                            );
                        }
                    }
                    Ok(out)
                })
                .await
                .map_err(|error| {
                    ErrorData::internal_error(format!("resource worker failed: {error}"), None)
                })?
                .map_err(|error| ErrorData::internal_error(error, None))?;
            items.extend(doc_items);
        }

        Ok(ListResourcesResult::with_all_items(items))
    }

    pub(super) async fn read_resource_catalog(
        &self,
        request: ReadResourceRequestParams,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let uri = request.uri;
        let not_found = |detail: String, uri: &str| {
            ErrorData::resource_not_found(detail, Some(json!({ "uri": uri })))
        };

        let Some(rest) = uri.strip_prefix("atelier://") else {
            return Err(not_found(
                format!("unsupported resource URI scheme in '{uri}' (expected atelier://)"),
                &uri,
            ));
        };

        if let Some(skill_key) = rest.strip_prefix("skills/") {
            let Some(skill) = Skill::by_name_or_short(skill_key) else {
                return Err(not_found(
                    format!("unknown skill resource '{skill_key}'"),
                    &uri,
                ));
            };
            let contents =
                ResourceContents::text(skill.skill_md(), uri).with_mime_type("text/markdown");
            return Ok(ReadResourceResult::new(vec![contents]).into());
        }

        if rest == "documents" || rest == "documents/" {
            if !self.studio().documents_dir().is_dir() {
                let empty = serde_json::to_string_pretty(&json!({
                    "count": 0,
                    "documents": [],
                    "has_more": false,
                    "total": 0,
                }))
                .unwrap_or_default();
                let contents =
                    ResourceContents::text(empty, uri).with_mime_type("application/json");
                return Ok(ReadResourceResult::new(vec![contents]).into());
            }
            let work = self
                .work_permits
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| ErrorData::internal_error("tool worker pool closed", None))?;
            let studio = self.studio().clone();
            let text = tokio::task::spawn_blocking(move || -> Result<String, String> {
                let _work = work;
                let _lock = studio.lock_store_shared()?;
                serde_json::to_string_pretty(&studio.list_docs()).map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| ErrorData::internal_error(format!("resource worker failed: {e}"), None))?
            .map_err(|e| ErrorData::internal_error(e, None))?;
            let contents = ResourceContents::text(text, uri).with_mime_type("application/json");
            return Ok(ReadResourceResult::new(vec![contents]).into());
        }

        if let Some(doc_rest) = rest.strip_prefix("documents/") {
            let Some((raw_id, kind)) = doc_rest.split_once('/') else {
                return Err(not_found(
                    format!(
                        "invalid document resource '{uri}' (expected /info, /recipe, or /preview.png)"
                    ),
                    &uri,
                ));
            };
            if raw_id.is_empty() || !matches!(kind, "info" | "recipe" | "preview.png") {
                return Err(not_found(
                    format!(
                        "unknown document resource '{uri}' (expected /info, /recipe, or /preview.png)"
                    ),
                    &uri,
                ));
            }
            if !self.studio().documents_dir().is_dir() {
                return Err(not_found(format!("no document '{raw_id}'"), &uri));
            }
            let work = self
                .work_permits
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| ErrorData::internal_error("tool worker pool closed", None))?;
            let studio = self.studio().clone();
            let raw_id = raw_id.to_owned();
            let kind = kind.to_owned();
            let uri_clone = uri.clone();
            let contents =
                tokio::task::spawn_blocking(move || -> Result<ResourceContents, String> {
                    let _work = work;
                    let _lock = studio.lock_store_shared()?;
                    let full_id = studio.expand_id_prefix(&raw_id)?.unwrap_or(raw_id);
                    match kind.as_str() {
                        "info" => {
                            let mut info = studio.doc_info(&full_id)?;
                            info["revision"] = json!(studio.document_revision(&full_id)?);
                            let body =
                                serde_json::to_string_pretty(&info).map_err(|e| e.to_string())?;
                            Ok(ResourceContents::text(body, uri_clone)
                                .with_mime_type("application/json"))
                        }
                        "recipe" => {
                            let entries = studio.journal(&full_id)?;
                            let mut lines = String::new();
                            for entry in &entries {
                                lines.push_str(&entry.encode(&full_id)?);
                            }
                            Ok(ResourceContents::text(lines, uri_clone)
                                .with_mime_type("application/x-ndjson"))
                        }
                        "preview.png" => {
                            let (png, _) = studio.look(
                                &full_id,
                                0,
                                &LookOptions {
                                    scale: Some(4),
                                    ..Default::default()
                                },
                            )?;
                            if png.len() > MAX_INLINE_PNG_BYTES {
                                return Err(format!(
                                    "preview PNG is {} bytes, over the {}-byte resource cap",
                                    png.len(),
                                    MAX_INLINE_PNG_BYTES
                                ));
                            }
                            let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
                            Ok(ResourceContents::blob(b64, uri_clone).with_mime_type("image/png"))
                        }
                        _ => unreachable!(),
                    }
                })
                .await
                .map_err(|e| {
                    ErrorData::internal_error(format!("resource worker failed: {e}"), None)
                })?
                .map_err(|detail| not_found(detail, &uri))?;
            return Ok(ReadResourceResult::new(vec![contents]).into());
        }

        Err(not_found(format!("unknown resource URI '{uri}'"), &uri))
    }
}
