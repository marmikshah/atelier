//! Validation shared by recovery, portable archives and checkpoint restoration.

use crate::{JOURNAL_FILE, REVISION_FILE, store};
use atelier_core::document::{Document, DocumentReadError};
use std::{collections::HashSet, fs, path::Path};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateKind {
    Main,
    Checkpoint,
}

pub(crate) fn validate_state(
    dir: &Path,
    id: &str,
    kind: StateKind,
) -> Result<Document, DocumentReadError> {
    let document = Document::load_checked(dir)?;
    if kind == StateKind::Main {
        store::read_revision(&dir.join(REVISION_FILE))?;
    } else {
        // Snapshot restoration copies all managed files. Reject leftovers that
        // would otherwise be installed alongside the declared document state.
        let expected: HashSet<_> = document
            .meta()
            .cels
            .iter()
            .map(|cel| Path::new(&cel.file))
            .collect();
        match fs::read_dir(dir.join("cels")) {
            Ok(entries) => {
                for entry in entries {
                    let name = entry.map_err(|e| e.to_string())?.file_name();
                    let cel = Path::new("cels").join(name);
                    if !expected.contains(cel.as_path()) {
                        return Err(format!(
                            "snapshot cel {} is not referenced by doc.json",
                            cel.display()
                        )
                        .into());
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && expected.is_empty() => {}
            Err(e) => return Err(e.to_string().into()),
        }
        if document.meta().reference.is_none()
            && dir
                .join("reference.png")
                .try_exists()
                .map_err(|e| e.to_string())?
        {
            return Err("snapshot reference.png is not referenced by doc.json"
                .to_string()
                .into());
        }
    }
    store::parse_journal_file(id, &dir.join(JOURNAL_FILE))?.require_editable()?;
    if let Some(name) = &document.meta().reference {
        crate::integrity::verify_stored_image(&dir.join(name), false)?;
    }
    Ok(document)
}
