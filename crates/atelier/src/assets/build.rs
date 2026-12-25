pub(super) mod check;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use atelier_studio::{AnimationFormat, ExportOp, MAX_EXPORT_SCALE, SheetMeta};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Render, check_name, extension, pack, path_string, publish::Outputs, publish::page_suffix,
    read_text, report,
};

#[derive(clap::Args)]
pub(super) struct Options {
    /// Project file. Sources and output paths are relative to this file.
    #[arg(long, default_value = "atelier.toml")]
    manifest_path: PathBuf,
    /// Rebuild after saves, keeping the last successful output on error.
    #[arg(long)]
    watch: bool,
    /// Render every asset from scratch, bypassing the incremental cache.
    #[arg(long)]
    release: bool,
    /// Print one JSON report per build.
    #[arg(long)]
    json: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    project: Project,
    assets: Vec<Asset>,
    #[serde(default)]
    atlases: Vec<AtlasSpec>,
    #[serde(default)]
    palettes: BTreeMap<String, Palette>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    output: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    name: String,
    source: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<Part>,
    export: Vec<Format>,
    #[serde(default = "native")]
    scale: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    palette: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    source: PathBuf,
    #[serde(default)]
    offset: [i32; 2],
    socket: Option<String>,
    tag: Option<String>,
}

struct Sources {
    base: String,
    parts: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AtlasSpec {
    name: String,
    assets: Vec<String>,
    #[serde(default = "default_size")]
    max_size: u32,
    #[serde(default)]
    padding: u32,
    #[serde(default)]
    extrude: u32,
    #[serde(default)]
    trim: bool,
    #[serde(default)]
    deduplicate: bool,
    #[serde(default)]
    power_of_two: bool,
}

fn default_size() -> u32 {
    2048
}

impl AtlasSpec {
    fn writer(&self) -> Result<pack::Writer, String> {
        pack::Writer::new(atelier_core::atlas::Layout {
            max_size: self.max_size,
            padding: self.padding,
            extrude: self.extrude,
            trim: self.trim,
            deduplicate: self.deduplicate,
            power_of_two: self.power_of_two,
        })
    }
}

#[derive(Deserialize)]
#[serde(try_from = "BTreeMap<String,String>")]
struct Palette(BTreeMap<[u8; 3], [u8; 3]>);

impl TryFrom<BTreeMap<String, String>> for Palette {
    type Error = String;
    fn try_from(raw: BTreeMap<String, String>) -> Result<Self, String> {
        if raw.is_empty() || raw.len() > atelier_core::document::MAX_PALETTE_COLORS {
            return Err(format!(
                "expected 1 to {} palette substitutions",
                atelier_core::document::MAX_PALETTE_COLORS
            ));
        }
        let color = |value: &str| {
            if !value.starts_with('#') {
                return Err(format!("expected #rrggbb, got '{value}'"));
            }
            super::import::parse_rgb(value).map_err(|_| format!("expected #rrggbb, got '{value}'"))
        };
        let mut entries = BTreeMap::new();
        for (from, to) in raw {
            if entries.insert(color(&from)?, color(&to)?).is_some() {
                return Err(format!("duplicate palette source '{from}'"));
            }
        }
        Ok(Self(entries))
    }
}

fn native() -> u32 {
    1
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    Gif,
    Apng,
    Png,
    Aseprite,
    Godot,
    #[serde(alias = "sheet")]
    Spritesheet,
    Font,
}

impl Format {
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Gif => &["gif"],
            Self::Apng => &["apng"],
            Self::Png => &["png"],
            Self::Aseprite => &["aseprite"],
            Self::Godot => &["png", "tres"],
            Self::Spritesheet => &["png", "json"],
            Self::Font => &["ttf"],
        }
    }

    fn export(self, render: &Render, destination: &Path, scale: u32) -> Result<(), String> {
        let (op, meta, anim, scale) = match self {
            Self::Gif => (
                ExportOp::Anim,
                None,
                Some(AnimationFormat::Gif),
                Some(scale),
            ),
            Self::Apng => (
                ExportOp::Anim,
                None,
                Some(AnimationFormat::Apng),
                Some(scale),
            ),
            Self::Godot => (ExportOp::Sheet, Some(SheetMeta::Godot), None, Some(scale)),
            Self::Spritesheet => (
                ExportOp::Sheet,
                Some(SheetMeta::Standard),
                None,
                Some(scale),
            ),
            Self::Aseprite => (ExportOp::Aseprite, None, None, None),
            Self::Font => (ExportOp::Font, None, None, None),
            Self::Png => {
                let image = render.document()?.flatten(0);
                let resized = if scale == 1 {
                    image
                } else {
                    let (w, h) = atelier_core::raster::checked_rgba_dimensions(
                        "PNG",
                        u64::from(image.width() * scale),
                        u64::from(image.height() * scale),
                    )?;
                    image::imageops::resize(&image, w, h, image::imageops::FilterType::Nearest)
                };
                return resized.save(destination).map_err(|e| e.to_string());
            }
        };
        render.studio.doc_export(
            &render.id,
            op,
            path_string(destination)?,
            scale,
            meta,
            anim,
            None,
            None,
        )?;
        Ok(())
    }
}

impl Asset {
    fn files(&self) -> Vec<String> {
        self.export
            .iter()
            .flat_map(|f| f.extensions())
            .map(|ext| format!("{}.{ext}", self.name))
            .collect()
    }

    fn paths(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.source.as_path()).chain(self.parts.iter().map(|p| p.source.as_path()))
    }

    fn read(&self, root: &Path) -> Result<Sources, String> {
        let base = read_text(&root.join(&self.source))?;
        let mut bytes = base.len() as u64;
        let mut parts = Vec::new();
        for p in &self.parts {
            let source = read_text(&root.join(&p.source))?;
            bytes += source.len() as u64;
            if bytes > atelier_studio::MAX_JOURNAL_BYTES {
                return Err("combined component sources exceed the recipe size limit".into());
            }
            parts.push(source);
        }
        Ok(Sources { base, parts })
    }

    fn fingerprint(&self, text: &Sources, palette: Option<&Palette>) -> Result<String, String> {
        let mut hash = blake3::Hasher::new();
        // Bump the cache revision for rendering changes between package releases.
        hash.update(concat!("atelier-render-v2/", env!("CARGO_PKG_VERSION")).as_bytes());
        // A standard build must still reject a source pass using repeat.motion.
        if atelier_mcp::MOTION_ENABLED {
            hash.update(b"/motion-v1");
        }
        hash.update(&serde_json::to_vec(self).map_err(|e| e.to_string())?);
        if let Some(map) = palette {
            hash.update(b"palette-v1");
            hash.update(&(map.0.len() as u64).to_le_bytes());
            for (from, to) in &map.0 {
                hash.update(from);
                hash.update(to);
            }
        }
        for part in &text.parts {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
        hash.update(text.base.as_bytes());
        Ok(hash.finalize().to_hex().to_string())
    }
    async fn render(&self, text: &Sources, palette: Option<&Palette>) -> Result<Render, String> {
        let rendered = Render::new(&self.source, &text.base).await?;
        if palette.is_some() || !self.parts.is_empty() {
            let mut doc = rendered.document()?;
            for (part, source) in self.parts.iter().zip(&text.parts) {
                let rendered_part = Render::new(&part.source, source)
                    .await
                    .map_err(|e| format!("{}: {e}", part.source.display()))?;
                doc.attach_part(
                    &rendered_part.document()?,
                    part.tag.as_deref(),
                    part.socket.as_deref(),
                    part.offset,
                )
                .map_err(|e| format!("{}: {e}", part.source.display()))?;
            }
            if let Some(map) = palette {
                doc.recolor_rgb(&map.0);
            }
            doc.save(&rendered.studio.documents_dir().join(&rendered.id))?;
        }
        Ok(rendered)
    }
    fn export_files(&self, rendered: &Render, stage: &Path) -> Result<(), String> {
        for f in &self.export {
            let path = stage.join(format!("{}.{}", self.name, f.extensions()[0]));
            f.export(rendered, &path, self.scale)?;
        }
        Ok(())
    }
    async fn build(
        &self,
        root: &Path,
        outputs: &mut Outputs,
        force: bool,
        palette: Option<&Palette>,
    ) -> Result<(bool, String), String> {
        let text = self.read(root)?;
        let fingerprint = self.fingerprint(&text, palette)?;
        let files = self.files();
        if !force && outputs.reuse(&self.name, &fingerprint, &files)? {
            return Ok((false, fingerprint));
        }
        let rendered = self.render(&text, palette).await?;
        self.export_files(&rendered, outputs.stage())?;
        outputs.add(&self.name, fingerprint.clone(), files)?;
        Ok((true, fingerprint))
    }
}

/// Reject links even in intermediate components and even when the final path
/// doesn't exist. A checkout cannot redirect outputs into another directory.
fn relative(root: &Path, path: &Path) -> Result<(), String> {
    let mut current = root.to_owned();
    if !path.components().any(|c| matches!(c, Component::Normal(_))) {
        return Err("empty project path".into());
    }
    for part in path.components() {
        if part == Component::CurDir {
            continue;
        }
        let Component::Normal(name) = part else {
            return Err(format!(
                "expected a relative project path: {}",
                path.display()
            ));
        };
        current.push(name);
        let name = path_string(Path::new(name))?;
        if name.eq_ignore_ascii_case(".atelier")
            || name.eq_ignore_ascii_case(".git")
            || name.contains(['\\', ':'])
            || name.ends_with(['.', ' '])
        {
            return Err(format!("reserved path: {}", path.display()));
        }
        match current.symlink_metadata() {
            Ok(m) if m.is_symlink() => {
                return Err(format!("symlink in project path: {}", current.display()));
            }
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(format!("{}: {e}", current.display())),
        }
    }
    Ok(())
}

impl Manifest {
    fn load(root: &Path, file: &Path) -> Result<Self, String> {
        let text = read_text(file)?;
        let mut manifest: Self =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        if manifest.version != 1 {
            return Err(format!(
                "unsupported manifest version {}, expected 1",
                manifest.version
            ));
        }
        if manifest.assets.is_empty() {
            return Err("expected at least one [[assets]] entry".into());
        }
        let output = &manifest.project.output;
        relative(root, output)?;
        let normalized = |p: &Path| {
            p.components()
                .filter(|c| *c != Component::CurDir)
                .map(|c| c.as_os_str().to_ascii_lowercase())
                .collect::<PathBuf>()
        };
        let output_prefix = normalized(output);
        let mut names = BTreeSet::new();
        let mut paths = BTreeSet::new();
        let mut palettes = BTreeSet::new();
        for name in manifest.palettes.keys() {
            check_name(name)?;
            if !palettes.insert(name.to_lowercase()) {
                return Err(format!("duplicate palette '{name}'"));
            }
        }
        for a in &manifest.assets {
            if let Some(name) = &a.palette
                && !manifest.palettes.contains_key(name)
            {
                return Err(format!("{}: unknown palette '{name}'", a.name));
            }
            check_name(&a.name)?;
            if a.parts.len() >= atelier_core::document::MAX_DOCUMENT_LAYERS {
                return Err(format!("{}: too many components", a.name));
            }
            for path in a.paths() {
                relative(root, path)?;
                if normalized(path).starts_with(&output_prefix)
                    || !matches!(extension(path).as_str(), "recipe" | "adsl" | "json")
                {
                    return Err(format!(
                        "{}: use a .recipe, .adsl or JSON pass outside the output directory",
                        a.name
                    ));
                }
            }
            if a.export.is_empty() || !(1..=MAX_EXPORT_SCALE).contains(&a.scale) {
                return Err(format!(
                    "{}: provide exports and a scale between 1 and {MAX_EXPORT_SCALE}",
                    a.name
                ));
            }
            if !names.insert(a.name.to_lowercase()) {
                return Err(format!("duplicate asset '{}'", a.name));
            }
            for file in a.files() {
                check_name(&file)?;
                if !paths.insert(file.to_lowercase()) {
                    return Err(format!("output collision: {file}"));
                }
            }
        }
        let declared: BTreeSet<_> = manifest.assets.iter().map(|a| a.name.as_str()).collect();
        for atlas in &mut manifest.atlases {
            check_name(&atlas.name)?;
            check_name(&format!("{}-4095.png", atlas.name))?;
            atlas.writer()?;
            let key = atlas.name.to_lowercase();
            if !names.insert(key.clone())
                || paths
                    .iter()
                    .any(|p| p.strip_prefix(&key).is_some_and(page_suffix))
            {
                return Err(format!("atlas name or page collision: {}", atlas.name));
            }
            atlas.assets.sort();
            if atlas.assets.is_empty() || atlas.assets.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(format!("{}: list one or more distinct assets", atlas.name));
            }
            for member in &atlas.assets {
                if !declared.contains(member.as_str()) {
                    return Err(format!("{}: unknown asset '{member}'", atlas.name));
                }
            }
        }
        Ok(manifest)
    }

    fn palette(&self, asset: &Asset) -> Option<&Palette> {
        asset
            .palette
            .as_ref()
            .and_then(|name| self.palettes.get(name))
    }

    async fn pack(
        &self,
        root: &Path,
        outputs: &mut Outputs,
        atlas: &AtlasSpec,
        members: &BTreeMap<&str, (&Asset, String)>,
        force: bool,
    ) -> Result<bool, String> {
        let mut hash = blake3::Hasher::new();
        hash.update(b"project-atlas-v1");
        hash.update(&serde_json::to_vec(atlas).map_err(|e| e.to_string())?);
        for name in &atlas.assets {
            hash.update(members[name.as_str()].1.as_bytes());
        }
        let fingerprint = hash.finalize().to_hex().to_string();
        if !force && outputs.reuse_atlas(&atlas.name, &fingerprint)? {
            return Ok(false);
        }
        let mut writer = atlas.writer()?;
        // Keep only one live document and one atlas in memory. Rechecking
        // fingerprints prevents mixed generations when a source changes mid-build.
        for name in &atlas.assets {
            let (asset, expected) = &members[name.as_str()];
            let text = asset.read(root)?;
            let palette = self.palette(asset);
            if &asset.fingerprint(&text, palette)? != expected {
                return Err(format!(
                    "source changed during build: {}",
                    asset.source.display()
                ));
            }
            let render = asset.render(&text, palette).await?;
            writer.insert(name, &render.document()?)?;
        }
        let packed = writer.write(outputs.stage(), &atlas.name)?;
        outputs.add(&atlas.name, fingerprint, packed.files)?;
        Ok(true)
    }

    async fn build(&self, root: &Path, force: bool) -> Result<(String, Value), String> {
        let mut outputs = Outputs::open(&root.join(&self.project.output), "build")?;
        let mut built = Vec::new();
        let mut skipped = Vec::new();
        let mut members = BTreeMap::new();
        for asset in &self.assets {
            let (changed, fingerprint) = asset
                .build(root, &mut outputs, force, self.palette(asset))
                .await
                .map_err(|e| format!("{} ({}): {e}", asset.name, asset.source.display()))?;
            members.insert(asset.name.as_str(), (asset, fingerprint));
            if changed {
                built.push(&asset.name);
            } else {
                skipped.push(&asset.name);
            }
        }
        for atlas in &self.atlases {
            if self
                .pack(root, &mut outputs, atlas, &members, force)
                .await
                .map_err(|e| format!("atlas {}: {e}", atlas.name))?
            {
                built.push(&atlas.name);
            } else {
                skipped.push(&atlas.name);
            }
        }
        outputs.finish()?;
        Ok((
            format!(
                "Built {} · cached {} · {}",
                built.len(),
                skipped.len(),
                self.project.output.display()
            ),
            json!({"ok":true,"built":built,"skipped":skipped,"output":self.project.output}),
        ))
    }
}

// Poll metadata only. Reading and hashing every sprite on each tick would
// make an idle watcher as expensive as repeatedly running a cached build.
fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let metadata = path.symlink_metadata().ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

pub(super) async fn run(opts: Options) -> i32 {
    let file = &opts.manifest_path;
    let root = file.parent().unwrap_or(Path::new("."));
    let mut paths = vec![file.clone()];
    let mut last = Vec::new();
    let mut candidate = Vec::new();
    loop {
        let now: Vec<_> = paths.iter().map(|path| stamp(path)).collect();
        if last.is_empty() || (now != last && now == candidate) {
            // Take the snapshot before building. A save during a long render
            // will still be observed on the next tick.
            last = now;
            let result = match Manifest::load(root, file) {
                Ok(manifest) => {
                    if opts.watch {
                        paths.truncate(1);
                        paths.extend(
                            manifest
                                .assets
                                .iter()
                                .flat_map(Asset::paths)
                                .map(|p| root.join(p)),
                        );
                        last.truncate(1);
                        last.extend(paths[1..].iter().map(|path| stamp(path)));
                    }
                    manifest.build(root, opts.release).await
                }
                Err(e) => Err(e),
            };
            let code = report("build", opts.json, result);
            if !opts.watch {
                return code;
            }
            candidate.clear();
        } else {
            candidate = now;
        }
        tokio::select! {
            _ = tokio::signal::ctrl_c() => return 0,
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
    }
}
