//! File-based asset workflows. Build and pack never open the user's library.
use std::path::Path;

use atelier_core::document::Document;
use atelier_mcp::server::{self, Atelier};
use atelier_studio::{Studio, ToolName};
use clap::Parser;
use serde_json::{Value, json};

mod build;
mod diff;
mod import;
mod pack;
mod publish;
mod tiles;
#[cfg(feature = "voxel")]
mod voxel;

#[derive(Parser)]
#[command(name = "atelier", disable_help_subcommand = true)]
enum Command {
    /// Generate an editable directional sprite pass from a voxel character.
    #[cfg(feature = "voxel")]
    Voxel(voxel::Options),
    /// Rebuild game assets from a versioned atelier.toml.
    Build(build::Options),
    /// Validate exports, palettes and atlas membership without publishing.
    Check(build::check::Options),
    /// Compare two renders at native resolution.
    Diff(diff::Options),
    /// Pack selected sprites into size-limited texture pages and a JSON index.
    Pack(pack::Options),
    /// Generate connected terrain variants, a Tiled map and level preview.
    Tiles(tiles::Options),
    /// Create an editable, replayable document from existing artwork.
    Import(import::Options),
}

pub(super) async fn run(args: &[String]) -> i32 {
    let command = match Command::try_parse_from(args) {
        Ok(cmd) => cmd,
        Err(e) => {
            let _ = e.print();
            return e.exit_code();
        }
    };
    let (name, as_json, result) = match command {
        #[cfg(feature = "voxel")]
        Command::Voxel(opts) => ("voxel", opts.json, voxel::run(opts)),
        Command::Check(opts) => return build::check::run(opts).await,
        Command::Build(opts) => return build::run(opts).await,
        Command::Diff(opts) => return diff::run(opts).await,
        Command::Tiles(opts) => ("tiles", opts.json, tiles::run(opts).await),
        Command::Pack(opts) => ("pack", opts.json, pack::run(opts).await),
        Command::Import(opts) => ("import", opts.json, import::run(opts)),
    };
    report(name, as_json, result)
}

fn report(command: &str, as_json: bool, result: Result<(String, Value), String>) -> i32 {
    match result {
        Ok((message, data)) => {
            if as_json {
                println!("{data}");
            } else {
                println!("{message}");
            }
            0
        }
        Err(error) => {
            if as_json {
                println!("{}", json!({"ok":false,"error":error}));
            }
            eprintln!("{command}: {error}");
            1
        }
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The temporary directory must outlive both the replay and all its exports.
struct Render {
    _home: tempfile::TempDir,
    studio: Studio,
    id: String,
}

impl Render {
    async fn new(source: &Path, text: &str) -> Result<Self, String> {
        let home = tempfile::tempdir().map_err(|e| e.to_string())?;
        let studio = Studio::with_home(home.path().to_path_buf());
        let id = if extension(source) == "json" {
            let pass: Value =
                serde_json::from_str(text).map_err(|e| format!("invalid editing pass: {e}"))?;
            #[cfg(feature = "voxel")]
            let pass = if pass["op"] == "voxel_character" {
                atelier_core::character_pass(&pass)?
            } else {
                pass
            };
            let result = Atelier::with_studio(studio.clone())
                .dispatch(ToolName::DocApply, pass, "cli")
                .await
                .map_err(|e| e.to_string())?;
            let report = server::result_json(&result).unwrap_or_default();
            report["doc_id"]
                .as_str()
                .ok_or_else(|| format!("editing pass failed: {report}"))?
                .to_owned()
        } else {
            let recipe = crate::replay::parse_source(text)?;
            if recipe.torn_tail {
                return Err("incomplete last recipe line".into());
            }
            atelier_studio::validate_journal(&recipe.entries)?;
            crate::replay::restore(&recipe, &studio)?
        };
        Ok(Self {
            _home: home,
            studio,
            id,
        })
    }

    fn document(&self) -> Result<Document, String> {
        Document::load(&self.studio.documents_dir().join(&self.id))
    }
}

async fn read_document(path: &Path) -> Result<Document, String> {
    match extension(path).as_str() {
        "recipe" | "adsl" | "json" => Render::new(path, &read_text(path)?).await?.document(),
        _ => import::read_sprite(path),
    }
}

/// Keep generated filenames portable and disallow directory or extension injection.
fn check_name(name: &str) -> Result<(), String> {
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            base.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
    {
        return Err(format!("reserved output name '{name}'"));
    }
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('.')
        || name.ends_with('.')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "_-.".contains(c))
    {
        return Err(format!(
            "invalid output name '{name}' (use letters, numbers, '.', '_' or '-')"
        ));
    }
    Ok(())
}

fn path_string(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("path is not UTF-8: {}", path.display()))
}

fn read_text(path: &Path) -> Result<String, String> {
    crate::replay::read_source(path, &path.display().to_string())
}

fn quantity(count: usize, noun: &str) -> String {
    let suffix = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{suffix}")
}
