//! Damage detection and explicit replacement of unreadable saved documents.

use std::fs;

use atelier_core::document::Document;
use serde_json::{Value, json};

use crate::state::{StateKind, validate_state};
use crate::{CommitOutcome, DocumentId, DocumentReadError, Studio, ToolName};

impl Studio {
    /// Why a saved document cannot be used, or `None` when it is healthy or
    /// missing. Read-only: tool calls use this to explain a failure without
    /// touching the saved data. Directory links are refused.
    pub fn document_damage(&self, id: &str) -> Result<Option<DocumentReadError>, String> {
        if !Self::valid_id(id) {
            return Err(format!("invalid document id '{id}'"));
        }
        let dir = self.doc_dir(id);
        match fs::symlink_metadata(&dir) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("cannot inspect document '{id}': {error}")),
            Ok(metadata) if !metadata.file_type().is_dir() => {
                return Err(format!("document '{id}' must be a real directory"));
            }
            Ok(_) => {}
        }
        Ok(validate_state(&dir, id, StateKind::Main).err())
    }

    /// Replace an unreadable document with a fresh generation, discarding its
    /// saved pixels and journal. Only the explicit `library reset` command
    /// calls this; tool calls never do. Healthy documents and missing IDs are
    /// untouched and report `None`.
    pub fn reset_document(
        &self,
        id: &str,
        discard_unsupported: bool,
    ) -> Result<Option<Value>, String> {
        let _lock = self.lock_store_exclusive()?;
        let Some(reason) = self.document_damage(id)? else {
            return Ok(None);
        };
        if matches!(reason, DocumentReadError::UnsupportedFormat(_)) && !discard_unsupported {
            return Err(format!(
                "{reason}. Pass --discard-unsupported to blank this document."
            ));
        }
        let dir = self.doc_dir(id);

        // Valid current metadata remains authoritative for the named canvas.
        // Unreadable or unsupported metadata has no shape to infer or migrate.
        let (name, width, height) = Document::load_metadata(&dir)
            .map(|meta| (meta.name, meta.w, meta.h))
            .unwrap_or_else(|_| ("Recovered document".into(), 32, 32));
        self.cleanup_stale_transactions()?;
        // With no usable successor, a fresh UUID invalidates all outstanding guards.
        let next = crate::store::read_revision(&dir.join(crate::REVISION_FILE))
            .ok()
            .and_then(|revision| revision.checked_add(1))
            .filter(|&revision| revision < u64::MAX);
        let new_id = next.is_none().then(DocumentId::new_v4);
        let target = new_id.as_ref().map_or(id, |new_id| new_id.as_str());
        let (transaction, _) = self.begin_import_transaction(target, target == id)?;
        // Prepare the old identity's retirement before publishing its successor.
        let retirement = if target != id {
            Some(self.begin_import_transaction(id, true)?.0)
        } else {
            None
        };
        let staged = transaction.studio();
        let staged_dir = staged.doc_dir(target);
        fs::create_dir(&staged_dir).map_err(|error| error.to_string())?;
        Document::new(&name, width, height).save(&staged_dir)?;
        let revision = next.unwrap_or(0);
        staged.set_document_revision(target, revision)?;
        staged.journal_append(
            target,
            ToolName::DocNew,
            &json!({
                "doc_id": target, "name": name, "width": width, "height": height,
            }),
        )?;
        let outcome = transaction.commit(target)?;
        let mut report = json!({
            "doc_id": target,
            "revision": revision,
            "reason": reason.to_string(),
            "message": "unreadable saved data was replaced with a fresh document",
        });
        if let Some(retirement) = retirement {
            report["previous_doc_id"] = json!(id);
            if matches!(outcome, CommitOutcome::Durable) {
                match retirement.commit(id) {
                    Ok(CommitOutcome::Durable) => {}
                    Ok(CommitOutcome::DurabilityUncertain { warning }) => {
                        report["commit_warning"] = json!(warning)
                    }
                    Err(error) => {
                        report["commit_warning"] = json!(format!(
                            "recovered as {target}, but could not retire {id}: {error}"
                        ))
                    }
                }
            }
        }
        if let CommitOutcome::DurabilityUncertain { warning } = outcome {
            report["commit_warning"] = json!(warning);
        }
        Ok(Some(report))
    }
}
