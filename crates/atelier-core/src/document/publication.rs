//! Publish an export from a temporary directory on the destination filesystem.

use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};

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
        // A shared lock name would itself be an export artifact. Lock the
        // destination directory while cooperating exporters replace the pair.
        let parent = File::open(&self.parent)?;
        parent.lock()?;
        let new_png = self.path("sheet.png");
        let new_json = self.path("sheet.json");
        let old_png = prepare_destination(png, &new_png)?;
        let old_json = prepare_destination(json, &new_json)?;
        #[cfg(unix)]
        if let (Some(a), Some(b)) = (&old_png, &old_json) {
            use std::os::unix::fs::MetadataExt;
            if (a.dev(), a.ino()) == (b.dev(), b.ino()) {
                return Err(io::Error::other(
                    "sheet and JSON sidecar name the same file",
                ));
            }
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
            // A directory cannot replace a regular JSON file. When the
            // destination is new, a missing staged JSON fails the rename.
            if previous {
                fs::create_dir(stage.path("sheet.json")).unwrap();
            }
            assert!(stage.publish_sheet(&png, &json).is_err());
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
