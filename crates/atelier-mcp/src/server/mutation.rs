//! Transactional tool dispatch, optimistic revision guards and recipe recording.

use super::{
    Atelier, attach_commit_warning, attach_result_field, call_op, is_error_result, res,
    result_json, supports_expected_revision,
};
use atelier_studio::ToolName;
use rmcp::{ErrorData, model::CallToolResult};
use serde_json::{Value, json};

impl Atelier {
    pub(super) fn invoke_store_call(
        &self,
        tool: ToolName,
        args: &Value,
        journaled: bool,
        store_mutation: bool,
        expected_revision: Option<u64>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut result = if store_mutation {
            self.invoke_transaction(tool, args.clone(), journaled, expected_revision)?
        } else {
            self.invoke(tool, args.clone())?
        };
        if !store_mutation
            && !is_error_result(&result)
            && let Some(target) = result_document_target(tool, args, &result)
        {
            result = match self.studio().document_revision(&target) {
                Ok(revision) => attach_result_field(result, "revision", json!(revision)),
                Err(error) => res(Err(error)),
            };
        }
        Ok(result)
    }

    /// Execute a store mutation on a private document generation. Nothing is
    /// made visible until both the handler and its recipe append have
    /// succeeded; dropping the transaction rolls back application and
    /// protocol failures as well as journal failures.
    pub(super) fn invoke_transaction(
        &self,
        tool: ToolName,
        args: Value,
        journaled: bool,
        expected_revision: Option<u64>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Err(error) = self.studio().cleanup_stale_transactions() {
            return Ok(res(Err(error)));
        }

        let initial_target = mutation_target(tool, &args).map_err(|error| {
            ErrorData::invalid_params(format!("bad params for tool '{tool}': {error}"), None)
        })?;
        let current_revision = match initial_target.as_deref() {
            Some(target) => match self.studio().document_revision(target) {
                Ok(revision) => revision,
                Err(error) => return Ok(res(Err(error))),
            },
            None => 0,
        };
        if let (Some(expected), Some(target)) = (expected_revision, initial_target.as_deref())
            && expected != current_revision
        {
            return Ok(revision_conflict(target, expected, current_revision));
        }
        let transaction = match self.studio().begin_transaction(initial_target.as_deref()) {
            Ok(transaction) => transaction,
            Err(error) => return Ok(res(Err(error))),
        };
        let staged = self.with_dispatch_studio(transaction.studio().clone());
        let mut result = staged.invoke(tool, args.clone())?;
        if is_error_result(&result) {
            return Ok(result);
        }

        let target = if initial_target.is_some() {
            initial_target
        } else {
            result_document_target(tool, &args, &result)
        };
        let Some(target) = target else {
            return Ok(res(Err(format!(
                "successful {} mutation did not identify a document",
                tool.as_str()
            ))));
        };

        let dry_run = tool == ToolName::DocApply && args["dry_run"] == true;
        let existing = args.get("doc_id").is_some_and(|v| !v.is_null());
        let next_revision = if tool == ToolName::DeleteDoc {
            None
        } else {
            let edits = if tool == ToolName::DocApply {
                result
                    .structured_content
                    .as_ref()
                    .and_then(|report| report["applied"].as_u64())
                    .ok_or_else(|| ErrorData::internal_error("missing applied edit count", None))?
            } else {
                1
            };
            let Some(revision) = current_revision.checked_add(edits) else {
                return Ok(res(Err(format!(
                    "document revision overflow for {target}; no mutation was applied"
                ))));
            };
            Some(revision)
        };
        if journaled {
            let recorded = journal_args(tool, args, Some(&target));
            if let Err(error) = transaction
                .studio()
                .journal_append(&target, tool, &recorded)
            {
                return Ok(res(Err(error)));
            }
        }
        if let Some(revision) = next_revision
            && let Err(error) = transaction
                .studio()
                .set_document_revision(&target, revision)
        {
            return Ok(res(Err(error)));
        }
        // Previews exercise even the staged journal and revision writes. Returning
        // here drops the unpublished generation on success, error or cancellation.
        if dry_run {
            let changes = (|| {
                use atelier_core::document::Document;
                let base = existing
                    .then(|| Document::load(&self.studio().documents_dir().join(&target)))
                    .transpose()?;
                let proposed = Document::load(&transaction.studio().documents_dir().join(&target))?;
                Ok::<_, String>(proposed.changed_frames(base.as_ref()))
            })();
            let affected = match changes {
                Ok(frames) => frames,
                Err(error) => return Ok(res(Err(error))),
            };
            let mut report = result_json(&result).unwrap_or_default();
            if !existing && let Some(object) = report.as_object_mut() {
                object.remove("doc_id");
            }
            report["base_revision"] = json!(existing.then_some(current_revision));
            report["affected_frames"] = json!(affected);
            return Ok(super::replace_result_json(result, report));
        }
        let commit_warning = match transaction.commit(&target) {
            Ok(atelier_studio::CommitOutcome::Durable) => None,
            Ok(atelier_studio::CommitOutcome::DurabilityUncertain { warning }) => {
                tracing::warn!(
                    tool = tool.as_str(),
                    doc = %target,
                    warning = %warning,
                    "mutation committed with uncertain durability; do not retry automatically"
                );
                Some(warning)
            }
            Err(error) => return Ok(res(Err(error))),
        };
        result = match next_revision {
            Some(revision) => attach_result_field(result, "revision", json!(revision)),
            None => attach_result_field(result, "deleted_revision", json!(current_revision)),
        };
        if let Some(warning) = commit_warning {
            result = attach_commit_warning(result, &warning);
        }
        Ok(result)
    }
}

/// Whether a call changes files in the document store. Kept separate from
/// journaling: checkpoints and reference setup mutate working state but are
/// session context, not deterministic recipe steps.
pub(super) fn is_store_mutation(tool: ToolName, args: &Value) -> bool {
    if tool.is_read_only() {
        return false;
    }
    let op = call_op(args);
    !matches!(
        (tool, op),
        (ToolName::DocRef, Some("analyze" | "compare" | "diff"))
            | (ToolName::DocFont, Some("get"))
            | (ToolName::DocPalette, Some("report"))
            | (ToolName::DocCheckpoint, Some("list"))
    ) && !matches!(
        (tool, op),
        (ToolName::DocPalette, None | Some("generate"))
            if args.get("set_doc").and_then(Value::as_str).is_none()
    )
}

/// Remove the dispatch-owned optimistic guard before the strict typed handler
/// sees its arguments. Keeping it out of the parameter structs avoids twelve
/// duplicate schema descriptions and ensures it never reaches draw/FX's
/// flattened operation validator.
pub(super) fn take_expected_revision(
    tool: ToolName,
    args: &mut Value,
) -> Result<Option<u64>, ErrorData> {
    if !supports_expected_revision(tool) {
        return Ok(None);
    }
    let Some(value) = args
        .as_object_mut()
        .and_then(|fields| fields.remove("expected_revision"))
    else {
        return Ok(None);
    };
    let revision = value.as_u64().ok_or_else(|| {
        ErrorData::invalid_params("expected_revision must be an unsigned 64-bit integer", None)
    })?;
    if tool == ToolName::DocApply && args.get("doc_id").is_none_or(Value::is_null) {
        return Err(ErrorData::invalid_params(
            "expected_revision requires an existing doc_id",
            None,
        ));
    }
    if !is_store_mutation(tool, args) {
        return Err(ErrorData::invalid_params(
            format!("expected_revision is only valid when '{tool}' performs a document mutation"),
            None,
        ));
    }
    Ok(Some(revision))
}

pub(super) fn revision_conflict(id: &str, expected: u64, actual: u64) -> CallToolResult {
    CallToolResult::structured_error(json!({
        "error": format!(
            "document changed since revision {expected}; current revision is {actual}"
        ),
        "code": "revision_conflict",
        "doc_id": id,
        "expected_revision": expected,
        "actual_revision": actual,
    }))
}

/// Palette generation writes its result to `set_doc`. Other edits take `doc_id`.
pub(super) fn target_argument(tool: ToolName, args: &Value) -> &'static str {
    if tool == ToolName::DocPalette && matches!(call_op(args), None | Some("generate")) {
        "set_doc"
    } else {
        "doc_id"
    }
}

/// Resolve the document generation represented by a successful result. This is
/// intentionally broader than `journal_target`: exports and reads are not
/// recipe steps, but their reports still need a revision so callers can safely
/// cache them and guard the next write.
fn result_document_target(tool: ToolName, args: &Value, result: &CallToolResult) -> Option<String> {
    match tool {
        ToolName::ListDocs | ToolName::ToolHelp => None,
        ToolName::DocNew | ToolName::DocApply => result_json(result)?
            .get("doc_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => args
            .get(target_argument(tool, args))
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

/// Resolve the document generation to stage before a mutating handler runs.
/// `doc_new` deliberately has no target yet; palette generation uses
/// `set_doc` instead of the usual `doc_id`.
pub(super) fn mutation_target(tool: ToolName, args: &Value) -> Result<Option<String>, String> {
    if tool == ToolName::DocNew {
        return Ok(None);
    }
    let raw = args.get(target_argument(tool, args));
    let Some(Value::String(id)) = raw else {
        // Leave missing and wrong-typed values to the normal typed
        // deserializer so callers retain the established invalid_params
        // diagnostics. The empty staging store still makes that path safe.
        return Ok(None);
    };
    if !atelier_studio::DocumentId::is_valid(id) {
        return Err(format!(
            "invalid document id '{id}' — expected a canonical lowercase UUIDv4"
        ));
    }
    Ok(Some(id.clone()))
}

/// True when a successful mutation is one deterministic step in rebuilding the
/// document. A checkpoint restore replaces the journal with its snapshot;
/// recording save/restore/prune would make checkpoint ids part of the recipe.
/// Reference files are external working context, so no `doc_ref` op is
/// journaled. [`ToolName`] is closed, so every new tool must make its replay
/// policy explicit before it can be dispatched.
pub(super) fn is_journaled(tool: ToolName, args: &Value) -> bool {
    tool.is_recipe_step() && is_store_mutation(tool, args)
}

/// The document a call belongs to. `doc_new` returns it in the result (the id
/// is minted there, not passed in); everything else carries `doc_id`.
pub(super) fn journal_target(
    tool: ToolName,
    args: &Value,
    result: &CallToolResult,
) -> Option<String> {
    if tool == ToolName::DocExport {
        // Replaying an export would write to the original author's path.
        return None;
    }
    result_document_target(tool, args, result)
}

/// `doc_new`'s minted id exists only in its result. Stamping it into the
/// recorded args lets replay remap later steps when a rerun mints a new id.
pub(super) fn journal_args(tool: ToolName, mut args: Value, target: Option<&str>) -> Value {
    if let Some(obj) = args.as_object_mut() {
        // A replay recipe describes deterministic document operations, not the
        // caller's transient concurrency observation.
        obj.remove("expected_revision");
    }
    if tool == ToolName::DocNew
        && let (Some(id), Some(obj)) = (target, args.as_object_mut())
    {
        obj.insert("doc_id".into(), json!(id));
    }
    args
}
