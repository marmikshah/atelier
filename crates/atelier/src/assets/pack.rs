use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use atelier_core::atlas::{Atlas, Layout};
use atelier_core::document::{Document, MAX_DOCUMENT_CELS};
use atelier_core::raster::MAX_OUTPUT_PIXELS;
use serde_json::{Value, json};

use super::{Render, check_name, extension, path_string, publish::Outputs, read_text};

#[derive(clap::Args)]
pub(super) struct Options {
    /// Recipes, A-DSL files, JSON passes, images or flat directories of sprites.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Filename stem, e.g. game/assets/world for world.json and world-0.png.
    #[arg(long)]
    out: PathBuf,
    /// Maximum width and height of each page in pixels.
    #[arg(long, default_value_t = 2048)]
    max_size: u32,
    /// Transparent padding on each side of each sprite.
    #[arg(long, default_value_t = 0)]
    padding: u32,
    /// Repeat edge pixels this far inside the padding.
    #[arg(long, default_value_t = 0)]
    extrude: u32,
    /// Remove transparent margins. The index retains the original offsets.
    #[arg(long)]
    trim: bool,
    /// Share rectangles for identical frame pixels.
    #[arg(long, alias = "dedup")]
    deduplicate: bool,
    /// Round each page dimension up to a power of two within the limit.
    #[arg(long)]
    power_of_two: bool,
    /// Print a machine-readable summary.
    #[arg(long)]
    pub json: bool,
}

fn inputs(
    paths: &[PathBuf],
    previous: &BTreeSet<PathBuf>,
) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut sources = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut add = |path: PathBuf| -> Result<(), String> {
        let name =
            path_string(Path::new(path.file_stem().ok_or("expected a sprite file")?))?.to_owned();
        if !names.insert(name.to_lowercase()) {
            return Err(format!(
                "duplicate sprite name '{name}', use unique file stems"
            ));
        }
        if names.len() > MAX_DOCUMENT_CELS {
            return Err("too many sprite files".into());
        }
        sources.insert(name, path);
        Ok(())
    };
    for input in paths {
        if input.is_dir() {
            for entry in fs::read_dir(input).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let path = entry.path();
                // JSON must be explicit. An atlas index isn't an editing pass.
                if entry.file_type().map_err(|e| e.to_string())?.is_file()
                    && matches!(
                        extension(&path).as_str(),
                        "recipe" | "adsl" | "png" | "gif" | "apng" | "aseprite" | "ase"
                    )
                    && !previous.contains(&path.canonicalize().map_err(|e| e.to_string())?)
                {
                    add(path)?;
                }
            }
        } else {
            if previous.contains(
                &input
                    .canonicalize()
                    .map_err(|e| format!("{}: {e}", input.display()))?,
            ) {
                return Err(format!(
                    "{} is a previous output of this atlas",
                    input.display()
                ));
            }
            add(input.clone())?;
        }
    }
    if sources.is_empty() {
        return Err("no sprite files found".into());
    }
    Ok(sources)
}

async fn read_document(path: &Path) -> Result<Document, String> {
    match extension(path).as_str() {
        "recipe" | "adsl" | "json" => Render::new(path, &read_text(path)?).await?.document(),
        _ => super::import::read_sprite(path),
    }
}

pub(super) async fn run(opts: Options) -> Result<(String, Value), String> {
    let stem = path_string(Path::new(
        opts.out.file_name().ok_or("--out needs a filename stem")?,
    ))?;
    check_name(stem)?;
    let dir = opts
        .out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut atlas = Atlas::new(Layout {
        max_size: opts.max_size,
        padding: opts.padding,
        extrude: opts.extrude,
        trim: opts.trim,
        deduplicate: opts.deduplicate,
        power_of_two: opts.power_of_two,
    })?;
    let mut outputs = Outputs::open(dir, &format!("pack-{stem}"))?;
    let sources = inputs(&opts.inputs, &outputs.owned_paths()?)?;
    let mut sprites = BTreeMap::new();
    let mut frame_count = 0;
    let mut pixels = 0;
    let mut input_paths = BTreeSet::new();
    for (name, path) in sources {
        input_paths.insert(
            path.canonicalize()
                .map_err(|e| format!("{}: {e}", path.display()))?,
        );
        let doc = read_document(&path)
            .await
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let meta = doc.meta();
        frame_count += meta.frames.len();
        pixels += u64::from(meta.w) * u64::from(meta.h) * meta.frames.len() as u64;
        if frame_count > MAX_DOCUMENT_CELS || pixels > MAX_OUTPUT_PIXELS {
            return Err(format!(
                "atlas input exceeds frame or pixel budget at {name}"
            ));
        }
        let mut frames = Vec::new();
        for (i, frame) in meta.frames.iter().enumerate() {
            let p = atlas
                .insert(doc.flatten(i))
                .map_err(|e| format!("{name} frame {i}: {e}"))?;
            frames.push(json!({"page":p.page,"rect":p.rect,"offset":p.offset,"duration_ms":frame.duration_ms}));
        }
        sprites.insert(
            name,
            json!({"source_size":[meta.w,meta.h],"frames":frames,"tags":meta.tags}),
        );
    }
    let mut pages = Vec::new();
    let mut files = Vec::new();
    let mut output_pixels = 0;
    for (i, page) in atlas.render_pages().enumerate() {
        output_pixels += u64::from(page.width()) * u64::from(page.height());
        if output_pixels > MAX_OUTPUT_PIXELS {
            return Err("atlas pages exceed output pixel budget".into());
        }
        let file = format!("{stem}-{i}.png");
        page.save(outputs.stage().join(&file))
            .map_err(|e| e.to_string())?;
        pages.push(json!({"file":file,"width":page.width(),"height":page.height()}));
        files.push(file);
    }
    let index = format!("{stem}.json");
    let data = json!({"version":1,"pages":pages,"sprites":sprites});
    fs::write(
        outputs.stage().join(&index),
        serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    files.push(index.clone());
    for file in &files {
        if dir
            .join(file)
            .canonicalize()
            .is_ok_and(|path| input_paths.contains(&path))
        {
            return Err(format!(
                "output {file} is also an input. Choose a separate destination"
            ));
        }
    }
    outputs.add(stem, String::new(), files)?;
    outputs.finish()?;
    let file = dir.join(index);
    Ok((
        format!(
            "Packed {} · {} · {} · {}",
            super::quantity(sprites.len(), "sprite"),
            super::quantity(frame_count, "frame"),
            super::quantity(pages.len(), "page"),
            file.display()
        ),
        json!({"ok":true,"index":file,"sprites":sprites.len(),"frames":frame_count,"pages":pages}),
    ))
}
