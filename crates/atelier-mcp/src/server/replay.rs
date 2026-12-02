//! Execute a single recipe inside the caller's unpublished store transaction.

use std::io::Write;

use atelier_studio::{
    JOURNAL_FILE, JournalEntry, MAX_JOURNAL_BYTES, MAX_JOURNAL_ENTRIES, StoreTransaction,
};
use serde_json::{Map, Value, json};

use super::{
    Atelier, CallToolResult, ToolName, attach_result_field, is_error_result, is_journaled,
    journal_args, journal_target, log_call, revision_conflict, take_expected_revision,
};

pub struct ReplaySession<'a> {
    stage: &'a StoreTransaction,
    atelier: Atelier,
    target: Option<String>,
    revision: u64,
    journal: String,
}

impl<'a> ReplaySession<'a> {
    pub fn new(stage: &'a StoreTransaction) -> Self {
        Self {
            stage,
            atelier: Atelier::with_studio(stage.studio().clone()),
            target: None,
            revision: 0,
            journal: String::new(),
        }
    }

    pub fn reader(&self) -> &Atelier {
        &self.atelier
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
        let mut result = self
            .atelier
            .invoke(tool, args.clone())
            .map_err(|error| error.to_string())?;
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
    pub fn finish(self) -> Result<String, String> {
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
