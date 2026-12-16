use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use atelier_core::document::{Document, ImportOptions, Imported, MAX_IMPORT_BYTES};
use atelier_studio::{Studio, import_recipe};
use serde_json::{Value, json};

use super::extension;

#[derive(clap::Args)]
pub(super) struct Options {
    /// An Aseprite document, PNG image or animation.
    file: PathBuf,
    /// Document name (defaults to the source file stem).
    #[arg(long)]
    name: Option<String>,
    /// Width of each cell in a static PNG grid.
    #[arg(long, requires = "tile_h", conflicts_with = "auto", value_parser = clap::value_parser!(u32).range(1..))]
    tile_w: Option<u32>,
    /// Height of each cell in a static PNG grid.
    #[arg(long, requires = "tile_w", value_parser = clap::value_parser!(u32).range(1..))]
    tile_h: Option<u32>,
    /// Infer a regular grid from transparent gutters or a square-cell strip.
    #[arg(long)]
    auto: bool,
    /// Milliseconds per static PNG tile (default 100).
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    duration_ms: Option<u32>,
    /// Make exact RGB matches transparent, e.g. '#ff00ff'.
    #[arg(long, value_parser = parse_rgb)]
    transparent: Option<[u8; 3]>,
    /// Write a spaced contact sheet to a new PNG without creating a document.
    #[arg(long)]
    preview: Option<PathBuf>,
    /// Override the local document store.
    #[arg(long)]
    home: Option<PathBuf>,
    /// Print a machine-readable summary.
    #[arg(long)]
    pub json: bool,
}

pub(super) fn parse_rgb(s: &str) -> Result<[u8; 3], String> {
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("use a six-digit RGB color".into());
    }
    let bytes = u32::from_str_radix(hex, 16)
        .map_err(|e| e.to_string())?
        .to_be_bytes();
    Ok([bytes[1], bytes[2], bytes[3]])
}

fn decode(file: &Path, name: Option<&str>, opts: &ImportOptions) -> Result<Imported, String> {
    let src = File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let meta = src.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_IMPORT_BYTES as u64 {
        return Err("expected a regular file up to 64 MiB".into());
    }
    let mut bytes = Vec::new();
    src.take(MAX_IMPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let name = name
        .or_else(|| file.file_stem()?.to_str())
        .unwrap_or("imported");
    if name.trim().is_empty() {
        return Err("empty document name".into());
    }
    Imported::decode(name, &extension(file), &bytes, opts)
}

pub(super) fn read_sprite(path: &Path) -> Result<Document, String> {
    let input = decode(path, None, &ImportOptions::default())?;
    for warn in input.warnings {
        eprintln!("{}: {warn}", path.display());
    }
    Ok(input.document)
}

fn preview(input: &Imported, path: &Path) -> Result<(), String> {
    if extension(path) != "png" {
        return Err("--preview needs a .png path".into());
    }
    let doc = &input.document;
    let meta = doc.meta();
    let count = meta.frames.len() as u32;
    let cols = input
        .grid
        .map_or_else(|| count.isqrt().max(1), |grid| grid[0]);
    let rows = count.div_ceil(cols);
    let (w, h) = atelier_core::raster::checked_rgba_dimensions(
        "preview",
        u64::from(cols * (meta.w + 1) + 1),
        u64::from(rows * (meta.h + 1) + 1),
    )?;
    let mut sheet = image::RgbaImage::from_pixel(w, h, image::Rgba([100, 100, 100, 255]));
    for i in 0..count {
        image::imageops::replace(
            &mut sheet,
            &doc.flatten(i as usize),
            i64::from(i % cols * (meta.w + 1) + 1),
            i64::from(i / cols * (meta.h + 1) + 1),
        );
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    sheet
        .write_to(tmp.as_file_mut(), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    tmp.persist_noclobber(path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    Ok(())
}

pub(super) fn run(opts: Options) -> Result<(String, Value), String> {
    let input = decode(
        &opts.file,
        opts.name.as_deref(),
        &ImportOptions {
            tile: opts.tile_w.zip(opts.tile_h),
            auto: opts.auto,
            duration_ms: opts.duration_ms,
            transparent: opts.transparent,
        },
    )?;
    let meta = input.document.meta();
    let mut summary = json!({"ok":true,"name":meta.name,"width":meta.w,"height":meta.h,
        "frames":meta.frames.len(),"layers":meta.layers.len(),"palette":meta.palette.len(),
        "warnings":input.warnings,"source_format":extension(&opts.file)});
    if let Some([columns, rows]) = input.grid {
        summary["grid"] = json!({"columns":columns,"rows":rows});
    }
    let mut message = if let Some(path) = opts.preview {
        preview(&input, &path)?;
        summary["preview"] = json!(path);
        format!("Preview {}", path.display())
    } else {
        let journal = import_recipe(&input)?;
        let studio = opts.home.map(Studio::with_home).unwrap_or_else(Studio::new);
        let id = crate::replay::restore(&journal, &studio)?;
        summary["doc_id"] = json!(id);
        summary["journal_steps"] = json!(journal.entries.len());
        format!("Imported {} · {id}", meta.name)
    };
    message.push_str(&format!(
        " · {}×{} · {} · {}",
        meta.w,
        meta.h,
        super::quantity(meta.frames.len(), "frame"),
        super::quantity(meta.layers.len(), "layer")
    ));
    for warning in &input.warnings {
        message.push_str(&format!("\nWarning: {warning}"));
    }
    Ok((message, summary))
}
