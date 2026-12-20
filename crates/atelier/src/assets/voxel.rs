//! Expand one character into a portable pass, without opening a document store.
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

#[derive(clap::Args)]
pub(super) struct Options {
    /// Character JSON with a model, directions and named animations.
    input: PathBuf,
    /// Fresh .json file to use with apply, pack or build.
    #[arg(long)]
    out: PathBuf,
    /// Print a machine-readable summary.
    #[arg(long)]
    pub json: bool,
}

pub(super) fn run(opts: Options) -> Result<(String, Value), String> {
    if super::extension(&opts.out) != "json" {
        return Err("--out must name a new .json pass".into());
    }
    let source = serde_json::from_str(&super::read_text(&opts.input)?)
        .map_err(|e| format!("invalid character: {e}"))?;
    let pass = atelier_core::character_pass(&source)?;
    let mut bytes = serde_json::to_vec(&pass).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if bytes.len() as u64 > crate::call::MAX_EDIT_PASS_BYTES {
        return Err("expanded pass exceeds the 1 MiB limit for atelier apply. Split the actions or run atelier pack or build directly on the character source".into());
    }
    let path = &opts.out;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut output = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    output.write_all(&bytes).map_err(|e| e.to_string())?;
    output
        .persist_noclobber(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((
        format!("Generated {}", path.display()),
        json!({"ok":true,"path":path}),
    ))
}
