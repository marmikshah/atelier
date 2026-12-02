//! Remove store-owned files during an explicit document uninstall.

use std::{fs, io, path::Path};

use atelier_core::document::Document;

use crate::{JOURNAL_FILE, REVISION_FILE, Studio, archive::is_checkpoint_id};

fn prune(dir: &Path) -> io::Result<()> {
    match fs::remove_dir(dir) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        result => result,
    }
}

fn file_type(path: &Path) -> io::Result<Option<fs::FileType>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta.file_type())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_dir(path: &Path) -> io::Result<bool> {
    Ok(file_type(path)?.is_some_and(|kind| kind.is_dir()))
}

fn remove_file(path: &Path) -> io::Result<()> {
    if file_type(path)?.is_some_and(|kind| kind.is_file()) {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Only validated metadata establishes ownership. Unrecognized directories and
/// symlinks are left in place, including inside a recognized document.
fn remove_state(dir: &Path, checkpoint: bool) -> io::Result<bool> {
    let Ok(meta) = Document::load_metadata(dir) else {
        return Ok(false);
    };
    let cels = dir.join("cels");
    if is_dir(&cels)? {
        for cel in &meta.cels {
            remove_file(&dir.join(&cel.file))?;
        }
        prune(&cels)?;
    }
    if let Some(reference) = &meta.reference {
        remove_file(&dir.join(reference))?;
    }
    if checkpoint {
        remove_file(&dir.join("label.txt"))?;
    } else {
        let checkpoints = dir.join(".checkpoints");
        if is_dir(&checkpoints)? {
            for entry in fs::read_dir(&checkpoints)? {
                let entry = entry?;
                if entry.file_type()?.is_dir()
                    && entry.file_name().to_str().is_some_and(is_checkpoint_id)
                {
                    remove_state(&entry.path(), true)?;
                }
            }
            prune(&checkpoints)?;
        }
        remove_file(&dir.join(REVISION_FILE))?;
    }
    remove_file(&dir.join(JOURNAL_FILE))?;
    remove_file(&dir.join("doc.json"))?;
    prune(dir)?;
    Ok(true)
}

fn remove_documents_in(dir: &Path) -> io::Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry.file_name().to_str().is_some_and(Studio::valid_id)
            && remove_state(&entry.path(), false)?
        {
            count += 1;
        }
    }
    Ok(count)
}

impl Studio {
    /// Remove recognized Atelier documents and prune empty store directories.
    /// An unrelated home, a linked store or document, and unrecognized files
    /// are preserved. No directories are created.
    pub fn remove_owned_documents(home: &Path) -> Result<usize, String> {
        let clean = || -> io::Result<usize> {
            let docs_dir = home.join("documents");
            if !is_dir(home)? || !is_dir(&docs_dir)? {
                return Ok(0);
            }
            let studio = Studio { docs_dir };
            let lock_path = studio.docs_dir.join(".store.lock");
            if file_type(&lock_path)?.is_some_and(|kind| !kind.is_file()) {
                return Err(io::Error::other("unrecognized store lock"));
            }
            let _lock = studio.lock_store_exclusive().map_err(io::Error::other)?;
            let count = remove_documents_in(&studio.docs_dir)?;
            let transactions = studio.docs_dir.join(".transactions");
            if is_dir(&transactions)? {
                for entry in fs::read_dir(&transactions)? {
                    let entry = entry?;
                    if entry.file_type()?.is_dir()
                        && entry.file_name().to_str().is_some_and(Studio::valid_id)
                    {
                        remove_documents_in(&entry.path())?;
                        prune(&entry.path())?;
                    }
                }
                prune(&transactions)?;
            }
            if fs::metadata(&lock_path)?.len() == 0 {
                fs::remove_file(lock_path)?;
            }
            prune(&studio.docs_dir)?;
            // A relative ATELIER_HOME of "." (or a filesystem root) names
            // the surrounding directory itself. Only prune named store folders.
            if home.file_name().is_some() {
                prune(home)?;
            }
            Ok(count)
        };
        clean()
            .map_err(|error| format!("cannot clean documents under '{}': {error}", home.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CheckpointAction, ToolName};
    use serde_json::json;

    #[test]
    fn mixed_home_removes_only_managed_files_including_checkpoints() {
        let home = std::env::temp_dir().join(format!("atelier-clean-{}", uuid::Uuid::new_v4()));
        let studio = Studio::with_home(home.clone());
        let result = studio.doc_new("hero", 2, 2).unwrap();
        let id = result["doc_id"].as_str().unwrap();
        let doc = studio.doc_dir(id);
        studio
            .journal_append(
                id,
                ToolName::DocNew,
                &json!({"doc_id": id, "name": "hero", "width": 2, "height": 2}),
            )
            .unwrap();
        let mut pixels = Document::load(&doc).unwrap();
        pixels.fill_cel(0, 0, [1, 2, 3, 255]).unwrap();
        pixels.save(&doc).unwrap();
        studio
            .checkpoint(id, CheckpointAction::Save, Some("first"), None)
            .unwrap();
        let checkpoint = doc.join(".checkpoints/cp1");
        let foreign = studio.docs_dir.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&foreign).unwrap();
        let unrelated = [
            home.join("notes.txt"),
            studio.docs_dir.join("invoice.pdf"),
            doc.join("notes"),
            doc.join("cels/extra.png"),
            checkpoint.join("notes"),
            foreign.join("doc.json"),
        ];
        for path in &unrelated {
            fs::write(path, "keep").unwrap();
        }
        assert_eq!(Studio::remove_owned_documents(&home).unwrap(), 1);
        assert_eq!(Studio::remove_owned_documents(&home).unwrap(), 0);
        for path in unrelated {
            assert_eq!(fs::read(path).unwrap(), b"keep");
        }
        for path in [
            doc.join("doc.json"),
            doc.join(JOURNAL_FILE),
            doc.join(REVISION_FILE),
            doc.join("cels/L0_F0.png"),
            checkpoint.join("doc.json"),
            checkpoint.join("label.txt"),
            checkpoint.join("cels"),
        ] {
            assert!(!path.exists(), "{}", path.display());
        }
        fs::remove_dir_all(home).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn linked_store_and_cel_directories_leave_targets_intact() {
        use std::os::unix::fs::symlink;
        let area =
            std::env::temp_dir().join(format!("atelier-clean-links-{}", uuid::Uuid::new_v4()));
        let home = area.join("actual");
        let studio = Studio::with_home(home.clone());
        let created = studio.doc_new("linked", 1, 1).unwrap();
        let doc = studio.doc_dir(created["doc_id"].as_str().unwrap());
        let linked_home = area.join("linked");
        symlink(&home, &linked_home).unwrap();
        assert_eq!(Studio::remove_owned_documents(&linked_home).unwrap(), 0);
        let other_home = area.join("other");
        fs::create_dir(&other_home).unwrap();
        symlink(&studio.docs_dir, other_home.join("documents")).unwrap();
        assert_eq!(Studio::remove_owned_documents(&other_home).unwrap(), 0);
        let mut pixels = Document::load(&doc).unwrap();
        pixels.fill_cel(0, 0, [1, 1, 1, 255]).unwrap();
        pixels.save(&doc).unwrap();
        let external = area.join("external");
        fs::rename(doc.join("cels"), &external).unwrap();
        symlink(&external, doc.join("cels")).unwrap();
        assert_eq!(Studio::remove_owned_documents(&home).unwrap(), 1);
        assert!(external.join("L0_F0.png").is_file());
        assert!(doc.join("cels").is_symlink());
        fs::remove_dir_all(area).unwrap();
    }
}
