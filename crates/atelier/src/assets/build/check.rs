//! Validate actual exports in a private staging directory. Never publish them.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::json;

use super::{Asset, Manifest, Outputs, read_text};
use crate::assets::import::parse_rgb;

#[derive(clap::Args)]
pub(crate) struct Options {
    /// Validate the project at this path.
    #[arg(long, default_value = "atelier.toml")]
    manifest_path: PathBuf,
    /// Maximum side in pixels of each exported image and atlas page.
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    max_size: Option<u32>,
    /// Maximum number of distinct visible RGB colours per sprite across frames.
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..=16777216))]
    max_colors: Option<u32>,
    /// Comma-separated list of allowed visible RGB values after substitutions.
    #[arg(long,value_delimiter=',',value_parser=parse_rgb)]
    palette: Vec<[u8; 3]>,
    /// Fail on warnings such as assets omitted from every project atlas.
    #[arg(long)]
    strict: bool,
    /// Emit a versioned report.
    #[arg(long)]
    json: bool,
}

#[derive(Default)]
struct Report {
    errors: Vec<String>,
    warnings: Vec<String>,
}

impl Report {
    fn textures(&mut self, directory: &Path, limit: u32) -> Result<(), String> {
        let mut files = std::fs::read_dir(directory)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        files.sort_by_key(|f| f.file_name());
        for f in files {
            if !matches!(
                crate::assets::extension(&f.path()).as_str(),
                "png" | "gif" | "apng"
            ) {
                continue;
            }
            let (w, h) = image::ImageReader::open(f.path())
                .map_err(|e| e.to_string())?
                .with_guessed_format()
                .map_err(|e| e.to_string())?
                .into_dimensions()
                .map_err(|e| e.to_string())?;
            if w > limit || h > limit {
                self.errors.push(format!(
                    "{}: {w}×{h} exceeds {limit}px",
                    f.file_name().to_string_lossy()
                ));
            }
        }
        Ok(())
    }

    fn colors(
        &mut self,
        asset: &Asset,
        doc: &atelier_core::document::Document,
        opts: &Options,
    ) -> Result<(), String> {
        if opts.palette.is_empty() && opts.max_colors.is_none() {
            return Ok(());
        }
        let meta = doc.meta();
        if u64::from(meta.w) * u64::from(meta.h) * meta.frames.len() as u64
            > atelier_core::raster::MAX_OUTPUT_PIXELS
        {
            return Err("colour scan exceeds output pixel budget".into());
        }
        let allowed: BTreeSet<_> = opts.palette.iter().copied().collect();
        // A bit per RGB triplet bounds storage even for high-colour animations.
        let mut seen = vec![0u64; 1 << 18];
        let mut count = 0;
        let mut first = None;
        for i in 0..meta.frames.len() {
            for p in doc.flatten(i).pixels() {
                let [r, g, b, a] = p.0;
                if a == 0 {
                    continue;
                }
                let color = u32::from_be_bytes([0, r, g, b]) as usize;
                let word = &mut seen[color >> 6];
                let bit = 1u64 << (color & 63);
                if *word & bit != 0 {
                    continue;
                }
                *word |= bit;
                count += 1;
                if !allowed.is_empty() && first.is_none() && !allowed.contains(&[r, g, b]) {
                    first = Some(format!(
                        "{}: #{r:02x}{g:02x}{b:02x} outside palette at frame {i}",
                        asset.name
                    ));
                }
            }
        }
        if let Some(e) = first {
            self.errors.push(e);
        }
        if let Some(limit) = opts.max_colors
            && count > limit
        {
            self.errors.push(format!(
                "{}: {count} colours exceeds limit {limit}",
                asset.name
            ));
        }
        Ok(())
    }

    async fn check(&mut self, opts: &Options) -> Result<(), String> {
        let file = &opts.manifest_path;
        let root = file.parent().unwrap_or(Path::new("."));
        let project = Manifest::load(root, file)?;
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut outputs = Outputs::open(temp.path(), "build")?;
        let mut members = BTreeMap::new();
        let used: BTreeSet<_> = project
            .atlases
            .iter()
            .flat_map(|a| a.assets.iter())
            .collect();
        for name in project.palettes.keys() {
            if !project
                .assets
                .iter()
                .any(|a| a.palette.as_ref() == Some(name))
            {
                self.warnings.push(format!("unused palette '{name}'"));
            }
        }
        for asset in &project.assets {
            if !project.atlases.is_empty() && !used.contains(&asset.name) {
                self.warnings
                    .push(format!("{}: absent from every atlas", asset.name));
            }
            let checked = async {
                let text = read_text(&root.join(&asset.source))?;
                let palette = project.palette(asset);
                let render = asset.render(&text, palette).await?;
                self.colors(asset, &render.document()?, opts)?;
                asset.export_files(&render, outputs.stage())?;
                asset.fingerprint(&text, palette)
            }
            .await;
            match checked {
                Ok(hash) => {
                    members.insert(asset.name.as_str(), (asset, hash));
                }
                Err(e) => {
                    self.errors
                        .push(format!("{} ({}): {e}", asset.name, asset.source.display()))
                }
            }
        }
        for atlas in &project.atlases {
            if atlas
                .assets
                .iter()
                .all(|n| members.contains_key(n.as_str()))
                && let Err(e) = project
                    .pack(root, &mut outputs, atlas, &members, true)
                    .await
            {
                self.errors.push(format!("{}: {e}", atlas.name));
            }
        }
        if let Some(limit) = opts.max_size {
            self.textures(outputs.stage(), limit)?;
        }
        Ok(())
    }
}

pub(crate) async fn run(opts: Options) -> i32 {
    let mut report = Report::default();
    if let Err(e) = report.check(&opts).await {
        report.errors.push(e);
    }
    let ok = report.errors.is_empty() && (!opts.strict || report.warnings.is_empty());
    if opts.json {
        println!(
            "{}",
            json!({"version":1,"ok":ok,"strict":opts.strict,"errors":report.errors,"warnings":report.warnings})
        );
    } else {
        for e in &report.errors {
            eprintln!("error: {e}");
        }
        for w in &report.warnings {
            eprintln!("warning: {w}");
        }
        println!(
            "Check {} · {} errors · {} warnings",
            if ok { "passed" } else { "failed" },
            report.errors.len(),
            report.warnings.len()
        );
    }
    i32::from(!ok)
}
