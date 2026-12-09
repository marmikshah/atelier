//! `atelier init` — stamp a directory-local store at `./.atelier/documents`.
//! Calls made from this directory then keep art and recipes here instead of in
//! the global store.
//! Idempotent; opting out is deleting the directory.

use std::path::{Path, PathBuf};

/// Create `<dir>/.atelier/documents`, returning the store root and whether it
/// already existed.
fn init_in(dir: &Path) -> std::io::Result<(PathBuf, bool)> {
    let root = dir.join(".atelier");
    let existed = root.is_dir();
    std::fs::create_dir_all(root.join("documents"))?;
    Ok((root, existed))
}

const USAGE: &str = "usage: atelier init\n\
Stamp ./.atelier/documents so calls in this directory keep art and recipes locally.";

/// Entry point for `atelier init`. Returns a process exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return 0;
    }
    if !args.is_empty() {
        eprintln!("atelier init: takes no arguments — it stamps ./.atelier here");
        return 2;
    }
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("atelier init: cannot read the current directory: {e}");
            return 1;
        }
    };
    match init_in(&cwd) {
        Ok((root, existed)) => {
            if existed {
                println!("already a local store: {}", root.display());
            } else {
                println!("local store created: {}", root.display());
            }
            println!("atelier calls from here now keep their art and recipes in ./.atelier");
            if std::env::var_os("ATELIER_HOME").is_some() {
                eprintln!("note: ATELIER_HOME is set and overrides this store");
            }
            0
        }
        Err(e) => {
            eprintln!(
                "atelier init: cannot create {}: {e}",
                cwd.join(".atelier").display()
            );
            1
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn init_creates_documents_idempotently() {
        let dir = std::env::temp_dir().join(format!("atelier-init-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (root, existed) = super::init_in(&dir).unwrap();
        assert!(!existed, "a fresh directory is not a store yet");
        assert!(root.join("documents").is_dir());
        let (_, existed) = super::init_in(&dir).unwrap();
        assert!(existed, "a second init sees the store");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_rejects_arguments() {
        assert_eq!(super::run(&["x".to_string()]), 2);
    }
}
