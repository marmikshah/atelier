//! Publish an export from a temporary directory on the destination filesystem.

use std::fs::{self, File, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Replace a preview only after its complete encoded contents reach the staged file.
pub fn write_export_bytes(output: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    // Keep a caller's symlink in place. Stage beside its target so a link
    // across filesystems still gets an atomic replacement.
    let output = preview_destination(output)?;
    let stage = ExportStage::new(&output)?;
    let staged = stage.path("preview");
    let mut file = File::create(&staged)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    stage.publish_file(&staged, &output)
}

fn preview_destination(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_owned();
    // Inspect symlink_metadata before read_link so regular files return cleanly
    // on Windows (where read_link on a non-reparse-point returns os error 4390)
    // while dangling symlinks whose target has yet to be created still resolve.
    for _ in 0..=40 {
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.file_type().is_symlink() => return Ok(path),
            Ok(_) => {
                let target = fs::read_link(&path)?;
                path = path.with_file_name(target);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(
        "too many symbolic links in preview destination",
    ))
}

pub(super) struct ExportStage {
    directory: PathBuf,
    parent: PathBuf,
    keep_backup: bool,
}

impl ExportStage {
    pub(super) fn new(output: &Path) -> io::Result<Self> {
        let parent = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let directory = parent.join(format!(".atelier-export-{}", uuid::Uuid::new_v4()));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory)?;
        Ok(Self {
            directory,
            parent: parent.to_owned(),
            keep_backup: false,
        })
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }

    pub(super) fn publish_file(&self, staged: &Path, output: &Path) -> io::Result<()> {
        prepare_destination(output, staged)?;
        fs::rename(staged, output)
    }

    pub(super) fn publish_sheet(mut self, png: &Path, json: &Path) -> io::Result<()> {
        // Lock the destination directory on Unix, or a temp-dir lockfile keyed
        // by the canonical parent directory on platforms (such as Windows) where
        // opening a directory as a file returns ACCESS_DENIED and destination
        // directories must stay free of stray lockfiles.
        #[cfg(unix)]
        let _parent_lock = {
            let parent = File::open(&self.parent)?;
            parent.lock()?;
            parent
        };
        #[cfg(not(unix))]
        let _parent_lock = {
            use std::collections::hash_map::DefaultHasher;
            use std::hash::{Hash, Hasher};

            let canonical_parent =
                fs::canonicalize(&self.parent).unwrap_or_else(|_| self.parent.clone());
            let mut hasher = DefaultHasher::new();
            canonical_parent.hash(&mut hasher);
            let lock_path =
                std::env::temp_dir().join(format!("atelier-export-{:016x}.lock", hasher.finish()));
            let lock_file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(lock_path)?;
            lock_file.lock()?;
            lock_file
        };
        let new_png = self.path("sheet.png");
        let new_json = self.path("sheet.json");
        let old_png = prepare_destination(png, &new_png)?;
        let old_json = prepare_destination(json, &new_json)?;
        #[cfg(not(any(unix, windows)))]
        let _ = &old_json;
        #[cfg(unix)]
        if let (Some(a), Some(b)) = (&old_png, &old_json) {
            use std::os::unix::fs::MetadataExt;
            if (a.dev(), a.ino()) == (b.dev(), b.ino()) {
                return Err(io::Error::other(
                    "sheet and JSON sidecar name the same file",
                ));
            }
        }
        #[cfg(windows)]
        if old_png.is_some() && old_json.is_some() && windows_same_file(png, json)? {
            return Err(io::Error::other(
                "sheet and JSON sidecar name the same file",
            ));
        }
        let backup = self.path("previous.png");
        if old_png.is_some() {
            // Keep the published PNG visible while saving a rollback copy.
            fs::hard_link(png, &backup).or_else(|_| fs::copy(png, &backup).map(|_| ()))?;
        }
        fs::rename(new_png, png)?;
        if let Err(error) = fs::rename(new_json, json) {
            let rollback = if old_png.is_some() {
                fs::rename(&backup, png)
            } else {
                fs::remove_file(png)
            };
            if let Err(rollback) = rollback {
                self.keep_backup = true;
                return Err(io::Error::other(format!(
                    "cannot publish {}: {error}. Cannot roll back {}: {rollback}. Staging files retained at {}",
                    json.display(),
                    png.display(),
                    self.directory.display()
                )));
            }
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(windows)]
fn windows_same_file(a: &Path, b: &Path) -> io::Result<bool> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ: u32 = 0x1;
    const ERROR_SHARING_VIOLATION: i32 = 32;

    // All NTFS hard links, symlinks, and case/8.3 aliases to the same file
    // share one kernel File Control Block (FCB). Holding `a` open with
    // `FILE_SHARE_READ` only (omitting `FILE_SHARE_WRITE`) causes opening `b`
    // for `write(true)` — which just succeeded in `prepare_destination` — to
    // fail with `ERROR_SHARING_VIOLATION` iff `a` and `b` resolve to the same FCB.
    let _guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(a)?;
    match File::options().write(true).open(b) {
        Ok(_) => Ok(false),
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(true),
        Err(error) => Err(error),
    }
}

impl Drop for ExportStage {
    fn drop(&mut self) {
        if !self.keep_backup {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }
}

fn prepare_destination(path: &Path, staged: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {
            File::options().write(true).open(path)?;
            fs::set_permissions(staged, meta.permissions())?;
            Ok(Some(meta))
        }
        Ok(_) => Err(io::Error::other(format!(
            "export destination '{}' must be a regular file",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_second_rename_restores_existing_png_and_removes_new_png() {
        let dir =
            std::env::temp_dir().join(format!("atelier-sheet-rollback-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let png = dir.join("sprite.png");
        let json = dir.join("sprite.json");
        for previous in [false, true] {
            if previous {
                fs::write(&png, "previous PNG").unwrap();
                fs::write(&json, "previous JSON").unwrap();
            }
            let stage = ExportStage::new(&png).unwrap();
            fs::write(stage.path("sheet.png"), "new PNG").unwrap();
            // Force the second rename (`sheet.json` -> `sprite.json`) to fail
            // after `sheet.png` has already replaced `sprite.png`:
            // - On Unix, a directory cannot replace a regular file (`ENOTDIR`).
            // - On Windows (`MoveFileExW` allows a directory to replace a file),
            //   pin `sprite.json` with `FILE_SHARE_READ | FILE_SHARE_WRITE`
            //   (omitting `FILE_SHARE_DELETE`) so `prepare_destination` succeeds
            //   and `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING)` fails.
            #[cfg(not(windows))]
            if previous {
                fs::create_dir(stage.path("sheet.json")).unwrap();
            }
            #[cfg(windows)]
            let _json_pin = if previous {
                use std::os::windows::fs::OpenOptionsExt;
                fs::write(stage.path("sheet.json"), "new JSON").unwrap();
                Some(
                    fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0x1 | 0x2)
                        .open(&json)
                        .unwrap(),
                )
            } else {
                None
            };
            assert!(stage.publish_sheet(&png, &json).is_err());
            #[cfg(windows)]
            drop(_json_pin);
            if previous {
                assert_eq!(fs::read(&png).unwrap(), b"previous PNG");
                assert_eq!(fs::read(&json).unwrap(), b"previous JSON");
            } else {
                assert!(!png.exists());
                assert!(!json.exists());
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
