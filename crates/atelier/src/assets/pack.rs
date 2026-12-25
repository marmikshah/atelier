use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use atelier_core::atlas::{Atlas, Layout};
use atelier_core::document::{Document, MAX_DOCUMENT_CELS};
use atelier_core::raster::MAX_OUTPUT_PIXELS;
use serde_json::{Value, json};

use super::{check_name, extension, path_string, publish::Outputs, read_document};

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
    let mut writer = Writer::new(Layout {
        max_size: opts.max_size,
        padding: opts.padding,
        extrude: opts.extrude,
        trim: opts.trim,
        deduplicate: opts.deduplicate,
        power_of_two: opts.power_of_two,
    })?;
    let mut outputs = Outputs::open(dir, &format!("pack-{stem}"))?;
    let sources = inputs(&opts.inputs, &outputs.owned_paths()?)?;
    let mut input_paths = BTreeSet::new();
    for (name, path) in sources {
        input_paths.insert(
            path.canonicalize()
                .map_err(|e| format!("{}: {e}", path.display()))?,
        );
        let doc = read_document(&path)
            .await
            .map_err(|e| format!("{}: {e}", path.display()))?;
        writer.insert(&name, &doc)?;
    }
    let Packed {
        files,
        pages,
        frame_count,
        sprite_count,
    } = writer.write(outputs.stage(), stem)?;
    let index = format!("{stem}.json");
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
            super::quantity(sprite_count, "sprite"),
            super::quantity(frame_count, "frame"),
            super::quantity(pages.len(), "page"),
            file.display()
        ),
        json!({"ok":true,"index":file,"sprites":sprite_count,"frames":frame_count,"pages":pages}),
    ))
}

// Both "pack" and project builds publish this exact atlas format. Callers keep
// ownership of the output transaction until every requested artifact succeeds.
pub(super) struct Writer {
    atlas: Atlas,
    pixels: u64,
    frame_count: usize,
    sprites: BTreeMap<String, Value>,
}

pub(super) struct Packed {
    pub files: Vec<String>,
    pub pages: Vec<Value>,
    pub frame_count: usize,
    pub sprite_count: usize,
}

impl Writer {
    pub(super) fn new(layout: Layout) -> Result<Self, String> {
        Ok(Self {
            atlas: Atlas::new(layout)?,
            pixels: 0,
            frame_count: 0,
            sprites: BTreeMap::new(),
        })
    }
    pub(super) fn insert(&mut self, name: &str, doc: &Document) -> Result<(), String> {
        let meta = doc.meta();
        self.frame_count += meta.frames.len();
        self.pixels += u64::from(meta.w) * u64::from(meta.h) * meta.frames.len() as u64;
        if self.frame_count > MAX_DOCUMENT_CELS || self.pixels > MAX_OUTPUT_PIXELS {
            return Err(format!(
                "atlas input exceeds frame or pixel budget at {name}"
            ));
        }
        let mut frames = Vec::new();
        for (i, frame) in meta.frames.iter().enumerate() {
            let p = self
                .atlas
                .insert(doc.flatten(i))
                .map_err(|e| format!("{name} frame {i}: {e}"))?;
            let mut value = json!(frame);
            // Source frames can be instantaneous. Atlas players need a positive hold.
            value["duration_ms"] = json!(frame.duration_ms.max(1));
            value["page"] = json!(p.page);
            value["rect"] = json!(p.rect);
            value["offset"] = json!(p.offset);
            frames.push(value);
        }
        self.sprites.insert(
            name.to_owned(),
            json!({"source_size":[meta.w,meta.h],"frames":frames,"tags":meta.tags}),
        );

        Ok(())
    }

    pub(super) fn write(self, stage: &Path, stem: &str) -> Result<Packed, String> {
        let mut pages = Vec::new();

        let mut files = Vec::new();
        let mut output_pixels = 0;
        for (i, page) in self.atlas.render_pages().enumerate() {
            output_pixels += u64::from(page.width()) * u64::from(page.height());
            if output_pixels > MAX_OUTPUT_PIXELS {
                return Err("atlas pages exceed output pixel budget".into());
            }
            let file = format!("{stem}-{i}.png");
            page.save(stage.join(&file)).map_err(|e| e.to_string())?;
            pages.push(json!({"file":file,"width":page.width(),"height":page.height()}));
            files.push(file);
        }
        let index = format!("{stem}.json");
        let data = json!({"version":1,"pages":pages,"sprites":self.sprites});
        fs::write(
            stage.join(&index),
            serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        files.push(index.clone());

        Ok(Packed {
            files,
            pages,
            frame_count: self.frame_count,
            sprite_count: self.sprites.len(),
        })
    }
}
