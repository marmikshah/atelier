//! Ordered edits on the private Studio supplied by the normal mutation dispatcher.

use atelier_studio::{JournalEntry, ToolName};
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use super::params::{DocApply, Edit};
use super::{
    Atelier, img_result, is_error_result, is_journaled, journal_args, journal_target, res,
    result_json, target_argument,
};

const MAX_EDITS: usize = 256;
const MAX_EXPANDED_ARG_BYTES: usize = 8 * 1024 * 1024;

fn failed(index: usize, iteration: u16, error: String) -> CallToolResult {
    CallToolResult::structured_error(json!({
        "code": "batch_failed", "op_index": index, "iteration": iteration, "error": error,
    }))
}

impl Edit {
    fn arguments_at(&self, iteration: u16) -> Result<Map<String, Value>, String> {
        let mut args = self.arguments.clone();
        if let Some(repeat) = &self.repeat {
            for (field, delta) in &repeat.step {
                let base = args
                    .get(field)
                    .and_then(Value::as_i64)
                    .ok_or_else(|| format!("repeat.step requires an integer argument '{field}'"))?;
                let value = i128::from(base) + i128::from(iteration) * i128::from(*delta);
                let value =
                    i64::try_from(value).map_err(|_| format!("repeat overflows '{field}'"))?;
                args.insert(field.clone(), json!(value));
            }
        }
        Ok(args)
    }
}

impl Atelier {
    pub(super) fn apply_edits(&self, pass: DocApply) -> CallToolResult {
        if pass.ops.is_empty() {
            return res(Err("doc_apply needs at least one edit".into()));
        }
        let mut target = pass.doc_id.map(|id| id.to_string());
        let mut entries = Vec::new();
        let mut bytes = 0_usize;
        for (index, op) in pass.ops.into_iter().enumerate() {
            let count = op.repeat.as_ref().map_or(1, |repeat| repeat.count);
            if count == 0 || entries.len() + usize::from(count) > MAX_EDITS {
                return failed(
                    index,
                    0,
                    format!("a pass must contain 1 to {MAX_EDITS} expanded edits"),
                );
            }
            let size = serde_json::to_vec(&op.arguments)
                .expect("JSON values are serializable")
                .len();
            bytes = bytes.saturating_add(size.saturating_mul(usize::from(count)));
            if bytes > MAX_EXPANDED_ARG_BYTES {
                return failed(index, 0, "expanded edit arguments exceed 8 MiB".into());
            }
            let tool = match op.name.parse::<ToolName>() {
                Ok(tool) if tool.is_recipe_step() => tool,
                Ok(_) => return failed(index, 0, format!("'{}' is not a recipe edit", op.name)),
                Err(error) => return failed(index, 0, error),
            };
            for field in ["doc_id", "set_doc", "expected_revision"] {
                if op.arguments.contains_key(field) {
                    return failed(index, 0, format!("'{field}' is not allowed inside an edit"));
                }
            }
            for iteration in 0..count {
                let args = match op.arguments_at(iteration) {
                    Ok(args) => args,
                    Err(error) => return failed(index, iteration, error),
                };
                match self.apply_edit(tool, args, &mut target) {
                    Ok(entry) => entries.push(entry),
                    Err(error) => return failed(index, iteration, error),
                }
            }
        }
        let Some(id) = target else {
            return res(Err("pass has no document".into()));
        };
        let applied = entries.len();
        if let Err(error) = self.studio().journal_append_entries(&id, entries) {
            return res(Err(error));
        }
        let report = json!({"doc_id": id, "applied": applied});
        if pass.preview {
            img_result(
                self.studio()
                    .contact_sheet(&id, 4, 8, false)
                    .map(|(png, _)| (png, report)),
            )
        } else {
            res(Ok(report))
        }
    }

    fn apply_edit(
        &self,
        tool: ToolName,
        args: Map<String, Value>,
        target: &mut Option<String>,
    ) -> Result<JournalEntry, String> {
        let mut args = Value::Object(args);
        match (tool, target.as_deref()) {
            (ToolName::DocNew, Some(_)) => {
                return Err("doc_new must be the first edit of a new document".into());
            }
            (ToolName::DocNew, None) => {}
            (_, None) => return Err("supply doc_id or begin the pass with doc_new".into()),
            (_, Some(id)) => {
                let field = target_argument(tool, &args);
                args[field] = json!(id);
            }
        }
        if !is_journaled(tool, &args) {
            return Err(format!("'{tool}' operation is not a recipe edit"));
        }
        let result = self
            .invoke(tool, args.clone())
            .map_err(|error| error.message.into_owned())?;
        if is_error_result(&result) {
            let report = result_json(&result).unwrap_or_default();
            return Err(report["error"]
                .as_str()
                .unwrap_or("edit failed")
                .to_string());
        }
        if tool == ToolName::DocNew {
            *target =
                Some(journal_target(tool, &args, &result).ok_or("doc_new did not return its id")?);
        }
        let Value::Object(fields) = journal_args(tool, args, target.as_deref()) else {
            unreachable!("edit arguments are an object")
        };
        Ok(JournalEntry::new(tool, fields))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_reports_overflow_at_the_iteration_that_crosses_the_integer_limit() {
        let op: Edit = serde_json::from_value(json!({
            "name":"doc_paint_grid", "arguments":{"x":i64::MAX-1},
            "repeat":{"count":3,"step":{"x":1}}
        }))
        .unwrap();
        assert_eq!(op.arguments_at(1).unwrap()["x"], i64::MAX);
        assert!(op.arguments_at(2).unwrap_err().contains("overflows 'x'"));
    }
}
