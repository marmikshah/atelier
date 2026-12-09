//! Execute a single recipe inside the caller's unpublished store transaction.

use std::io::Write;

use atelier_studio::{
    DrawingEdits, DumpMode, JOURNAL_FILE, JournalEntry, MAX_JOURNAL_BYTES, MAX_JOURNAL_ENTRIES,
    StoreTransaction,
};
use serde_json::{Map, Value, json};

use super::params::{CelOperation, DocPaintGrid, DrawOpName, FxOpName};
use super::{
    Atelier, CallToolResult, ToolName, attach_result_field, is_error_result, is_journaled,
    journal_args, journal_target, log_call, res, revision_conflict, take_expected_revision,
    tool_params,
};

pub struct ReplaySession<'a> {
    stage: &'a StoreTransaction,
    atelier: Atelier,
    drawing: Option<DrawingEdits<'a>>,
    target: Option<String>,
    revision: u64,
    journal: String,
}

impl<'a> ReplaySession<'a> {
    pub fn new(stage: &'a StoreTransaction) -> Self {
        Self {
            stage,
            atelier: Atelier::with_studio(stage.studio().clone()),
            drawing: None,
            target: None,
            revision: 0,
            journal: String::new(),
        }
    }

    fn flush_drawing(&mut self) -> Result<(), String> {
        if let Some(edits) = self.drawing.take() {
            edits.save()?;
        }
        Ok(())
    }

    /// Read the current stroke for the annotated replay without serializing its pixels.
    pub fn layer_name(&self, layer: usize) -> Option<String> {
        if let Some(edits) = &self.drawing {
            return edits.layer_name(layer).map(str::to_owned);
        }
        let info = self.stage.studio().doc_info(self.target.as_deref()?).ok()?;
        info["layers"].get(layer)?["name"]
            .as_str()
            .map(str::to_owned)
    }

    pub fn hex_region(&self, frame: usize, region: (i32, i32, i32, i32)) -> Result<Value, String> {
        if let Some(edits) = &self.drawing {
            return edits.hex_region(frame, region);
        }
        let target = self.target.as_deref().ok_or("no replayed document")?;
        self.stage
            .studio()
            .doc_dump_region(target, frame, None, Some(region), DumpMode::Hex)
    }

    fn draw<Op: serde::de::DeserializeOwned + AsRef<str>>(
        &mut self,
        tool: ToolName,
        args: Value,
    ) -> Result<CallToolResult, String> {
        let operation: CelOperation<Op> = tool_params(tool, args).map_err(|e| e.to_string())?;
        // apply() has already checked the target against this recipe's one minted ID.
        let edits = match &mut self.drawing {
            Some(edits) => edits,
            slot @ None => slot.insert(self.stage.drawing_edits(&operation.doc_id)?),
        };
        Ok(res(edits.apply(
            operation.layer,
            operation.frame,
            operation.frame_to,
            operation.op.as_ref(),
            operation.params,
        )))
    }

    fn paint_grid(&mut self, args: Value) -> Result<CallToolResult, String> {
        let p: DocPaintGrid =
            tool_params(ToolName::DocPaintGrid, args).map_err(|e| e.to_string())?;
        let edits = match &mut self.drawing {
            Some(edits) => edits,
            slot @ None => slot.insert(self.stage.drawing_edits(&p.doc_id)?),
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

    /// Apply a call to the one document this session creates. The CLI drops the
    /// enclosing transaction on any error, including a handler error result.
    pub fn apply(
        &mut self,
        tool: ToolName,
        args: Map<String, Value>,
    ) -> Result<CallToolResult, String> {
        if !tool.is_recipe_step() || (tool == ToolName::DocNew) != self.target.is_none() {
            return Err(format!("unexpected {tool} in a single-document replay"));
        }
        for key in ["doc_id", "set_doc"] {
            if let Some(target) = args.get(key)
                && (self.target.is_none() || target.as_str() != self.target.as_deref())
            {
                return Err(format!("{tool} targets another document"));
            }
        }
        let mut args = Value::Object(args);
        let expected =
            take_expected_revision(tool, &mut args).map_err(|error| error.to_string())?;
        if let (Some(expected), Some(target)) = (expected, &self.target)
            && expected != self.revision
        {
            return Ok(revision_conflict(target, expected, self.revision));
        }
        let started = std::time::Instant::now();
        let mut result = match tool {
            ToolName::DocDraw => self.draw::<DrawOpName>(tool, args.clone())?,
            ToolName::DocFx => self.draw::<FxOpName>(tool, args.clone())?,
            ToolName::DocPaintGrid => self.paint_grid(args.clone())?,
            _ => {
                self.flush_drawing()?;
                self.atelier
                    .invoke(tool, args.clone())
                    .map_err(|e| e.to_string())?
            }
        };
        log_call(tool, &args, "replay", &result, started.elapsed());
        if is_error_result(&result) {
            return Ok(result);
        }
        if is_journaled(tool, &args) {
            let target =
                journal_target(tool, &args, &result).ok_or("recipe step has no document target")?;
            let Value::Object(fields) = journal_args(tool, args, Some(&target)) else {
                return Err("recipe arguments must be an object".into());
            };
            let line = JournalEntry::new(tool, fields).encode(&target)?;
            if self.revision >= MAX_JOURNAL_ENTRIES as u64
                || (self.journal.len() + line.len()) as u64 > MAX_JOURNAL_BYTES
            {
                return Err("rebuilt journal exceeds the replay limit".into());
            }
            self.journal.push_str(&line);
            self.revision += 1;
            if tool == ToolName::DocNew {
                self.target = Some(target);
            }
        }
        result = attach_result_field(result, "revision", json!(self.revision));
        Ok(result)
    }

    /// Write provenance and revision once. The enclosing commit syncs the whole tree.
    pub fn finish(mut self) -> Result<String, String> {
        self.flush_drawing()?;
        let target = self
            .target
            .ok_or("recipe completed without creating a document")?;
        let studio = self.stage.studio();
        let path = studio.documents_dir().join(&target).join(JOURNAL_FILE);
        std::fs::File::create_new(&path)
            .and_then(|mut file| file.write_all(self.journal.as_bytes()))
            .map_err(|error| {
                format!("cannot write replay journal '{}': {error}", path.display())
            })?;
        studio.set_document_revision(&target, self.revision)?;
        Ok(target)
    }
}
