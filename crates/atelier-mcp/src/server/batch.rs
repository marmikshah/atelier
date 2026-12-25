//! Ordered edits on the private Studio supplied by the normal mutation dispatcher.

use atelier_studio::{DrawingEdits, JournalEntry, Studio, ToolName};
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use super::params::{CelOperation, DocApply, DocPaintGrid, DrawOpName, Edit, FxOpName};
use super::{
    Atelier, img_result, is_error_result, is_journaled, journal_args, journal_target, res,
    result_json, target_argument, tool_params,
};

const MAX_EDITS: usize = 256;
const MAX_EXPANDED_ARG_BYTES: usize = 8 * 1024 * 1024;
const RESERVED_ARGUMENTS: [&str; 3] = ["doc_id", "set_doc", "expected_revision"];

fn failed(index: usize, iteration: u16, error: String) -> CallToolResult {
    CallToolResult::structured_error(json!({
        "code": "batch_failed", "op_index": index, "iteration": iteration, "error": error,
    }))
}

impl super::params::PassInspection {
    fn read(&self, studio: &Studio, id: &str) -> Result<Value, String> {
        let area = super::region(self.region);
        let mut out = json!({"frame":self.frame, "grid":studio.doc_dump_region(id,self.frame,self.layer,area,atelier_studio::DumpMode::Symbol)?});
        if let Some(other) = self.compare {
            out["diff"] = studio
                .doc_frame_diff(
                    id,
                    other,
                    self.frame,
                    self.layer,
                    area,
                    false,
                    atelier_studio::DiffRender::None,
                    None,
                    1,
                )?
                .1;
        }
        if self.palette {
            let palette = studio.doc_palette_report(id, Some(self.frame), self.layer, area, 0)?;
            out["palette"] = json!({"distinct_colors_at_least":palette["distinct_colors_at_least"],"off_palette_count":palette["off_palette_count"],"exact":palette["off_palette_count_exact"]});
        }
        if let Some(mode) = self.audit {
            out["audit"] = studio.doc_anim_audit(id, None, self.layer, mode, area)?;
        }
        Ok(out)
    }
}

impl Edit {
    // Sample once per track. The normal repeat and journal paths then see
    // only concrete values, so exported recipes need no motion support.
    #[cfg(feature = "motion")]
    fn expand_motion(&mut self, bytes: &mut usize) -> Result<(), String> {
        let Some(repeat) = &mut self.repeat else {
            return Ok(());
        };
        for (field, track) in std::mem::take(&mut repeat.motion) {
            if RESERVED_ARGUMENTS.contains(&field.as_str()) {
                return Err(format!("'{field}' is not allowed inside an edit"));
            }
            if repeat.step.contains_key(&field)
                || repeat.values.contains_key(&field)
                || repeat.curves.contains_key(&field)
            {
                return Err(format!(
                    "repeat.motion['{field}'] cannot also use step, values or curves"
                ));
            }
            if self.arguments.get(&field).is_some_and(|v| !v.is_i64()) {
                return Err(format!(
                    "repeat.motion requires an integer argument '{field}'"
                ));
            }
            let samples = atelier_core::keyframes::sample(
                repeat.count,
                &track.keys,
                track.gravity,
                track.spring,
            )
            .map_err(|e| format!("repeat.motion['{field}']: {e}"))?;
            // Bound the generated values and repeated field name, even when
            // the caller supplied no base argument for this track.
            let key_len = serde_json::to_vec(&field).expect("JSON string").len();
            let value_len = serde_json::to_vec(&samples).expect("integer samples").len();
            *bytes = bytes
                .saturating_add((key_len + 1).saturating_mul(samples.len()))
                .saturating_add(value_len);
            if *bytes > MAX_EXPANDED_ARG_BYTES {
                return Err("expanded edit arguments exceed 8 MiB".into());
            }
            repeat
                .values
                .insert(field, samples.into_iter().map(Value::from).collect());
        }
        Ok(())
    }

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
            for (field, list) in &repeat.values {
                if list.len() != usize::from(repeat.count) {
                    return Err(format!(
                        "repeat.values['{field}'] has {} item(s), expected count={}",
                        list.len(),
                        repeat.count
                    ));
                }
                args.insert(field.clone(), list[usize::from(iteration)].clone());
            }
            for (field, curve) in &repeat.curves {
                if !curve.amplitude.is_finite() || !curve.phase.is_finite() {
                    return Err(format!(
                        "repeat.curves['{field}'] amplitude and phase must be finite numbers"
                    ));
                }
                if !(1..=64).contains(&curve.freq) {
                    return Err(format!(
                        "repeat.curves['{field}'] freq must be 1..=64, got {}",
                        curve.freq
                    ));
                }
                if curve.decimals > 4 {
                    return Err(format!(
                        "repeat.curves['{field}'] decimals must be 0..=4, got {}",
                        curve.decimals
                    ));
                }
                let (base, base_is_float) = match args.get(field) {
                    None => (0.0, false),
                    Some(v) => {
                        let num = v.as_f64().ok_or_else(|| {
                            format!("repeat.curves requires a numeric base argument '{field}'")
                        })?;
                        (num, !v.is_i64() && !v.is_u64())
                    }
                };
                let delta = atelier_core::document::eval_motion_curve(
                    curve.kind.as_str(),
                    iteration,
                    repeat.count,
                    curve.amplitude,
                    curve.phase,
                    curve.freq,
                )?;
                let raw = base + delta;
                if curve.decimals == 0 && !base_is_float {
                    let rounded = raw.round();
                    if !(i64::MIN as f64..=i64::MAX as f64).contains(&rounded) {
                        return Err(format!("repeat.curves overflows '{field}'"));
                    }
                    args.insert(field.clone(), json!(rounded as i64));
                } else {
                    let places = i32::from(curve.decimals.max(2));
                    let scale = 10_f64.powi(places);
                    let rounded = (raw * scale).round() / scale;
                    args.insert(field.clone(), json!(rounded));
                }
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
        let studio = self.studio();
        let mut drawing: Option<DrawingEdits<'_>> = None;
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
            for field in RESERVED_ARGUMENTS {
                if op.arguments.contains_key(field) {
                    return failed(index, 0, format!("'{field}' is not allowed inside an edit"));
                }
            }
            #[cfg(feature = "motion")]
            let mut op = op;
            #[cfg(feature = "motion")]
            if let Err(error) = op.expand_motion(&mut bytes) {
                return failed(index, 0, error);
            }
            for iteration in 0..count {
                let args = match op.arguments_at(iteration) {
                    Ok(args) => args,
                    Err(error) => return failed(index, iteration, error),
                };
                match self.apply_edit(studio, &mut drawing, tool, args, &mut target) {
                    Ok(entry) => entries.push(entry),
                    Err(error) => return failed(index, iteration, error),
                }
            }
        }
        if let Some(edits) = drawing.take()
            && let Err(error) = edits.save()
        {
            return res(Err(error));
        }
        let Some(id) = target else {
            return res(Err("pass has no document".into()));
        };
        let applied = entries.len();
        if let Err(error) = studio.journal_append_entries(&id, entries) {
            return res(Err(error));
        }
        let mut report = json!({"doc_id": id, "applied": applied});
        if pass.dry_run {
            report["committed"] = json!(false);
        }
        if let Some(check) = pass.inspect {
            match check.read(studio, &id) {
                Ok(value) => report["inspection"] = value,
                Err(e) => return res(Err(format!("inspect: {e}"))),
            }
        }
        if pass.preview {
            img_result(
                studio
                    .contact_sheet(&id, 4, 8, false)
                    .map(|(png, _)| (png, report)),
            )
        } else {
            res(Ok(report))
        }
    }

    // Both passes and replays operate on private generations. Flush before
    // invoking any tool that reads the document back from disk.
    pub(super) fn buffered_edit<'a>(
        &self,
        studio: &'a Studio,
        drawing: &mut Option<DrawingEdits<'a>>,
        tool: ToolName,
        args: Value,
    ) -> Result<CallToolResult, String> {
        match tool {
            ToolName::DocDraw => {
                Self::apply_in_memory_draw::<DrawOpName>(studio, drawing, tool, args)
            }
            ToolName::DocFx => Self::apply_in_memory_draw::<FxOpName>(studio, drawing, tool, args),
            ToolName::DocPaintGrid => Self::apply_in_memory_grid(studio, drawing, args),
            _ => {
                if let Some(edits) = drawing.take() {
                    edits.save()?;
                }
                self.invoke(tool, args)
                    .map_err(|error| error.message.into_owned())
            }
        }
    }

    fn apply_edit<'a>(
        &self,
        studio: &'a Studio,
        drawing: &mut Option<DrawingEdits<'a>>,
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
        let result = self.buffered_edit(studio, drawing, tool, args.clone())?;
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

    fn apply_in_memory_draw<'a, Op: serde::de::DeserializeOwned + AsRef<str>>(
        studio: &'a Studio,
        drawing: &mut Option<DrawingEdits<'a>>,
        tool: ToolName,
        args: Value,
    ) -> Result<CallToolResult, String> {
        let p: CelOperation<Op> = tool_params(tool, args).map_err(|e| e.message.into_owned())?;
        let op = p.op.as_ref();
        // DrawOpName / FxOpName already checked the operation on deserialize.
        let edits = match drawing {
            Some(edits) => edits,
            slot @ None => slot.insert(studio.drawing_edits(&p.doc_id)?),
        };
        Ok(res(edits.apply(p.layer, p.frame, p.frame_to, op, p.params)))
    }

    fn apply_in_memory_grid<'a>(
        studio: &'a Studio,
        drawing: &mut Option<DrawingEdits<'a>>,
        args: Value,
    ) -> Result<CallToolResult, String> {
        let p: DocPaintGrid =
            tool_params(ToolName::DocPaintGrid, args).map_err(|e| e.message.into_owned())?;
        let edits = match drawing {
            Some(edits) => edits,
            slot @ None => slot.insert(studio.drawing_edits(&p.doc_id)?),
        };
        Ok(res(edits.paint_grid(
            p.layer,
            p.frame,
            p.frame_to,
            p.x.unwrap_or(0),
            p.y.unwrap_or(0),
            p.legend,
            p.rows,
            p.replace.unwrap_or(false),
        )))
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
