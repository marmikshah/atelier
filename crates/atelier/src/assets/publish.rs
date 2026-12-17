//! A build owns only the files it has published. Stage a whole run on the
//! destination volume and restore previous files on any publication error.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::check_name;

const MAX_STATE: u64 = 8 * 1024 * 1024;

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    version: u32,
    items: BTreeMap<String, Item>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    fingerprint: String,
    files: BTreeMap<String, String>,
}

pub(super) fn page_suffix(suffix: &str) -> bool {
    suffix
        .strip_prefix('-')
        .and_then(|s| s.strip_suffix(".png"))
        .is_some_and(|n| {
            !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u32>().is_ok()
        })
}

fn regular(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(format!("expected a regular file at {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn digest(path: &Path) -> Result<String, String> {
    let mut hasher = blake3::Hasher::new();
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::io::copy(&mut file, &mut hasher).map_err(|e| e.to_string())?;
    Ok(hasher.finalize().to_hex().to_string())
}

pub(super) struct Outputs {
    dir: PathBuf,
    _lock: File,
    stage: tempfile::TempDir,
    state: String,
    old: Inventory,
    new: Inventory,
    publish: BTreeSet<String>,
}

impl Outputs {
    pub fn open(dir: &Path, owner: &str) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let lock_path = dir.join(".atelier-output.lock");
        regular(&lock_path)?;
        // A Windows lock requires read or write access on the handle.
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .map_err(|e| format!("cannot open output lock: {e}"))?;
        lock.try_lock()
            .map_err(|e| format!("cannot lock output {}: {e}", dir.display()))?;
        let state = format!(".atelier-{owner}.json");
        let path = dir.join(&state);
        let old = if regular(&path)? {
            let file = File::open(&path).map_err(|e| e.to_string())?;
            if file.metadata().map_err(|e| e.to_string())?.len() > MAX_STATE {
                return Err("output inventory too large".into());
            }
            let info: Inventory = serde_json::from_reader(file.take(MAX_STATE))
                .map_err(|e| format!("invalid output inventory {}: {e}", path.display()))?;
            if info.version != 1 {
                return Err("unknown output inventory version".into());
            }
            // Treat the on-disk inventory as untrusted. An obsolete file
            // may only be retired if this command could have generated it.
            for (key, item) in &info.items {
                check_name(key)?;
                for (name, digest) in &item.files {
                    check_name(name)?;
                    let suffix = name.strip_prefix(key).unwrap_or_default();
                    let atlas = page_suffix(suffix) || suffix == ".json";
                    let valid = if owner == "build" {
                        atlas
                            || matches!(
                                suffix,
                                ".gif" | ".apng" | ".aseprite" | ".png" | ".tres" | ".ttf"
                            )
                    } else if owner.strip_prefix("tiles-") == Some(key.as_str()) {
                        matches!(suffix, ".png" | "-base.png" | "-preview.png" | ".tmj")
                    } else {
                        owner.strip_prefix("pack-") == Some(key.as_str()) && atlas
                    };
                    if !valid || blake3::Hash::from_hex(digest).is_err() {
                        return Err(format!("invalid output record for {name}"));
                    }
                }
            }
            info
        } else {
            Inventory::default()
        };
        let stage = tempfile::Builder::new()
            .prefix(".atelier-stage-")
            .tempdir_in(dir)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            dir: dir.to_owned(),
            _lock: lock,
            stage,
            state,
            old,
            new: Inventory {
                version: 1,
                ..Default::default()
            },
            publish: BTreeSet::new(),
        })
    }

    pub fn owned_paths(&self) -> Result<BTreeSet<PathBuf>, String> {
        let mut result = BTreeSet::new();
        for file in self.old.items.values().flat_map(|item| item.files.keys()) {
            let path = self.dir.join(file);
            if regular(&path)? {
                result.insert(path.canonicalize().map_err(|e| e.to_string())?);
            }
        }
        Ok(result)
    }

    pub fn stage(&self) -> &Path {
        self.stage.path()
    }

    // Page count is known only after packing. Reconstruct the complete,
    // contiguous set and verify hashes just as for individual exports.
    pub fn reuse_atlas(&mut self, key: &str, fingerprint: &str) -> Result<bool, String> {
        let Some(item) = self.old.items.get(key) else {
            return Ok(false);
        };
        if item.files.len() < 2 || item.fingerprint != fingerprint {
            return Ok(false);
        }
        let mut files = vec![format!("{key}.json")];
        files.extend((0..item.files.len() - 1).map(|i| format!("{key}-{i}.png")));
        self.reuse(key, fingerprint, &files)
    }

    pub fn reuse(
        &mut self,
        key: &str,
        fingerprint: &str,
        files: &[String],
    ) -> Result<bool, String> {
        let Some(old) = self.old.items.get(key) else {
            return Ok(false);
        };
        if old.fingerprint != fingerprint || old.files.len() != files.len() {
            return Ok(false);
        }
        for name in files {
            let path = self.dir.join(name);
            if !regular(&path)? || old.files.get(name) != Some(&digest(&path)?) {
                return Ok(false);
            }
        }
        self.new.items.insert(key.to_owned(), old.clone());
        Ok(true)
    }

    pub fn add(
        &mut self,
        key: &str,
        fingerprint: String,
        names: Vec<String>,
    ) -> Result<(), String> {
        let mut files = BTreeMap::new();
        for name in names {
            check_name(&name)?;
            let hash = digest(&self.stage().join(&name))?;
            if !self.publish.insert(name.clone()) {
                return Err(format!("duplicate output {name}"));
            }
            files.insert(name, hash);
        }
        self.new
            .items
            .insert(key.to_owned(), Item { fingerprint, files });
        Ok(())
    }

    pub fn finish(self) -> Result<(), String> {
        let previous: BTreeMap<_, _> = self
            .old
            .items
            .values()
            .flat_map(|item| item.files.iter())
            .collect();
        let current: BTreeSet<_> = self
            .new
            .items
            .values()
            .flat_map(|item| item.files.keys())
            .collect();
        let mut backup = BTreeSet::new();
        for name in &self.publish {
            let path = self.dir.join(name);
            if regular(&path)? {
                if !previous.contains_key(name) {
                    return Err(format!(
                        "refusing to replace unrelated file {}",
                        path.display()
                    ));
                }
                backup.insert(name.clone());
            }
        }
        // Retire obsolete generated pages only if their contents still match.
        for (name, hash) in previous {
            let path = self.dir.join(name);
            if !current.contains(name) && regular(&path)? && digest(&path)? == *hash {
                backup.insert(name.clone());
            }
        }
        if self.publish.is_empty() && backup.is_empty() && self.new == self.old {
            return Ok(());
        }
        let bytes = serde_json::to_vec_pretty(&self.new).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_STATE {
            return Err("output inventory too large".into());
        }
        let stage = self.stage.path();
        fs::write(stage.join(&self.state), bytes).map_err(|e| e.to_string())?;
        if regular(&self.dir.join(&self.state))? {
            backup.insert(self.state.clone());
        }
        let saved = stage.join("previous");
        fs::create_dir(&saved).map_err(|e| e.to_string())?;
        // Check link support before moving a single live file. Some portable
        // volumes lack hard links, which we also depend on during rollback.
        fs::hard_link(stage.join(&self.state), stage.join("link-test"))
            .map_err(|e| format!("output volume must support hard links: {e}"))?;
        let mut moved = Vec::new();
        let mut installed = Vec::new();
        let result = (|| -> std::io::Result<()> {
            for name in &backup {
                fs::rename(self.dir.join(name), saved.join(name))?;
                moved.push(name);
            }
            // A concurrent, unrelated file must never be silently replaced.
            for name in self.publish.iter().chain([&self.state]) {
                fs::hard_link(stage.join(name), self.dir.join(name))?;
                installed.push(name);
            }
            Ok(())
        })();
        if let Err(e) = result {
            let mut failed = false;
            for name in installed {
                failed |= fs::remove_file(self.dir.join(name)).is_err();
            }
            for name in moved {
                failed |= fs::hard_link(saved.join(name), self.dir.join(name)).is_err();
            }
            if failed {
                let path = self.stage.keep();
                return Err(format!(
                    "publication failed ({e}), recover previous files in {}",
                    path.display()
                ));
            }
            return Err(format!("publication failed: {e}. Previous files restored"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_and_packers_serialize_writes_to_the_same_directory() {
        let dir = tempfile::tempdir().unwrap();
        let building = Outputs::open(dir.path(), "build").unwrap();
        assert!(Outputs::open(dir.path(), "pack-ui").is_err());
        drop(building);
        assert!(Outputs::open(dir.path(), "pack-ui").is_ok());
    }

    #[test]
    fn a_failure_after_installing_one_output_restores_the_set_and_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let prepare = |body: &str| {
            let mut outputs = Outputs::open(dir, "build").unwrap();
            let files = vec!["demo.gif".to_string(), "demo.png".to_string()];
            for f in &files {
                fs::write(outputs.stage().join(f), body).unwrap();
            }
            outputs.add("demo", body.to_owned(), files).unwrap();
            outputs
        };
        prepare("old").finish().unwrap();
        let state = fs::read(dir.join(".atelier-build.json")).unwrap();
        let run = prepare("new");
        fs::remove_file(run.stage().join("demo.png")).unwrap();
        assert!(run.finish().is_err());
        assert_eq!(fs::read(dir.join(".atelier-build.json")).unwrap(), state);
        for f in ["demo.gif", "demo.png"] {
            assert_eq!(fs::read(dir.join(f)).unwrap(), b"old");
        }
    }
}
