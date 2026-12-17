//! Inverse-graphics coarse-to-fine `A-DSL` decompiler and corrupt-and-repair
//! trajectory generator for `Atelier-VL` dataset bootstrapping.
//!
//! 1. **Coarse-to-Fine Decompiler**: turns an existing [`Document`], layered
//!    frame tensor (e.g. from `.aseprite`), or flat PNG spritesheet into a
//!    compact, structured `A-DSL` program (locked OKLab-sorted palette,
//!    frame-span run-length deduplication `F0..k`, maximal solid `rect`
//!    primitives, and tight `<= 16×16` residual `paint_grid` patches) that
//!    reconstructs every layer and frame **100% pixel-identically**.
//! 2. **Corrupt-and-Repair Engine**: deterministically injects canonical pixel-art
//!    defects (`orphan_specks`, `pillow_shading`, `seam_pop`, `off_palette`),
//!    pairs the corrupted program with its exact analyzer diagnostic JSON, and
//!    emits a verified 1–2 op surgical repair patch.

use std::collections::HashMap;

use atelier_core::document::{Document, MAX_PALETTE_COLORS, TagDirection};
use atelier_core::raster;
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::control::{DocumentId, ToolName};
use crate::craft::critique_image;
use crate::dsl::{entries_to_dsl, parse_program};
use crate::journal::JournalEntry;
use crate::rlvr::{MemorySession, RewardBreakdown, RewardConfig, evaluate_entries};

const GLYPH_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const RESIDUAL_TILE_MAX: u32 = 16;
const MIN_RECT_AREA: u32 = 12;

/// Canonical flaw types for surgical corrupt-and-repair training pairs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorruptFlaw {
    OrphanSpecks,
    PillowShading,
    SeamPop,
    OffPalette,
}

impl std::str::FromStr for CorruptFlaw {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "orphan_specks" | "orphans" => Ok(Self::OrphanSpecks),
            "pillow_shading" | "pillow" => Ok(Self::PillowShading),
            "seam_pop" | "seam" => Ok(Self::SeamPop),
            "off_palette" | "palette" => Ok(Self::OffPalette),
            other => Err(format!(
                "unknown flaw '{other}' — expected orphan_specks | pillow_shading | seam_pop | off_palette"
            )),
        }
    }
}

/// Verified `(corrupted, diagnostic, surgical_repair)` training trajectory.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CorruptRepairSample {
    pub flaw: CorruptFlaw,
    pub target_layer: usize,
    pub target_frame: usize,
    pub diagnostic: Value,
    pub corrupted_dsl: String,
    pub repair_patch_dsl: String,
    pub repaired_dsl: String,
    pub corrupted_reward: RewardBreakdown,
    pub repaired_reward: RewardBreakdown,
}

#[derive(Deserialize)]
struct LayeredManifest {
    name: String,
    width: u32,
    height: u32,
    layers: Vec<ManifestLayer>,
    durations_ms: Vec<u32>,
    #[serde(default)]
    tags: Vec<ManifestTag>,
}

#[derive(Deserialize)]
struct ManifestLayer {
    name: String,
    #[serde(default = "default_opacity")]
    opacity: u8,
    #[serde(default = "default_blend")]
    blend: String,
    #[serde(default = "default_visible")]
    visible: bool,
    frames: Vec<String>,
}

#[derive(Deserialize)]
struct ManifestTag {
    name: String,
    from: usize,
    to: usize,
    #[serde(default)]
    direction: TagDirection,
}

fn default_opacity() -> u8 {
    255
}
fn default_blend() -> String {
    "normal".into()
}
fn default_visible() -> bool {
    true
}

/// Decompile a JSON manifest pointing to per-layer/per-frame PNGs (e.g.
/// unpacked from `.aseprite`) into canonical `A-DSL`.
pub fn decompile_layered_manifest(
    manifest_path: &std::path::Path,
    raw_json: &str,
) -> Result<String, String> {
    let base_dir = manifest_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let manifest: LayeredManifest =
        serde_json::from_str(raw_json).map_err(|e| format!("invalid manifest JSON: {e}"))?;
    let mut layer_specs = Vec::with_capacity(manifest.layers.len());
    let mut layer_cels = Vec::with_capacity(manifest.layers.len());
    for layer in manifest.layers {
        let mut cels = Vec::with_capacity(layer.frames.len());
        for frame_rel in &layer.frames {
            let fpath = base_dir.join(frame_rel);
            let img = crate::open_bounded(&fpath)
                .map_err(|e| format!("cannot open {}: {e}", fpath.display()))?;
            cels.push(img);
        }
        layer_specs.push((layer.name, layer.opacity, layer.blend, layer.visible));
        layer_cels.push(cels);
    }
    let tags: Vec<(String, usize, usize, TagDirection)> = manifest
        .tags
        .into_iter()
        .map(|t| (t.name, t.from, t.to, t.direction))
        .collect();
    let entries = decompile_layered_frames(
        &manifest.name,
        manifest.width,
        manifest.height,
        &layer_specs,
        &layer_cels,
        &manifest.durations_ms,
        &tags,
    )?;
    entries_to_dsl(&entries, false)
}

/// Slice a horizontal or grid spritesheet into frames and decompile into
/// pixel-exact [`JournalEntry`] steps.
pub fn decompile_spritesheet(
    name: &str,
    sheet: &RgbaImage,
    tile_w: Option<u32>,
    tile_h: Option<u32>,
    duration_ms: u32,
) -> Result<Vec<JournalEntry>, String> {
    let (sw, sh) = (sheet.width(), sheet.height());
    if sw == 0 || sh == 0 {
        return Err("spritesheet has zero width or height".into());
    }
    let tw = tile_w.unwrap_or_else(|| {
        // Common horizontal strip heuristic: when `sw > sh` and `sw % sh == 0`, assume square `sh × sh` frames.
        if sw > sh && sw.is_multiple_of(sh) {
            sh
        } else {
            sw
        }
    });
    let th = tile_h.unwrap_or(sh);
    if tw == 0 || th == 0 || !sw.is_multiple_of(tw) || !sh.is_multiple_of(th) {
        return Err(format!(
            "spritesheet {sw}x{sh} is not evenly divisible by tile {tw}x{th}"
        ));
    }
    let cols = sw / tw;
    let rows = sh / th;
    let total_frames = (cols as usize) * (rows as usize);
    if total_frames > 256 {
        return Err(format!(
            "spritesheet slices into {total_frames} frames (limit 256)"
        ));
    }
    let mut frames = Vec::with_capacity(total_frames);
    for ry in 0..rows {
        for cx in 0..cols {
            let sub = image::imageops::crop_imm(sheet, cx * tw, ry * th, tw, th).to_image();
            frames.push(sub);
        }
    }
    let durations = vec![duration_ms.max(10); frames.len()];
    decompile_layered_frames(
        name,
        tw,
        th,
        &[("sprite".to_owned(), 255, "normal".to_owned(), true)],
        &[frames],
        &durations,
        &[],
    )
}

/// Decompile an in-memory [`Document`] into canonical `A-DSL`.
pub fn decompile_document_to_dsl(doc: &Document, include_id: bool) -> Result<String, String> {
    let entries = decompile_document(doc)?;
    entries_to_dsl(&entries, include_id)
}

/// Decompile an in-memory [`Document`] into structured, pixel-exact [`JournalEntry`] steps.
pub fn decompile_document(doc: &Document) -> Result<Vec<JournalEntry>, String> {
    let meta = doc.meta();
    let num_layers = meta.layers.len();
    let num_frames = meta.frames.len();
    let layer_specs: Vec<(String, u8, String, bool)> = meta
        .layers
        .iter()
        .map(|l| {
            (
                l.name.clone(),
                l.opacity,
                l.blend.as_str().to_owned(),
                l.visible,
            )
        })
        .collect();
    let mut layer_cels: Vec<Vec<RgbaImage>> = Vec::with_capacity(num_layers);
    for l in 0..num_layers {
        let mut f_imgs = Vec::with_capacity(num_frames);
        for f in 0..num_frames {
            f_imgs.push(doc.cel_full(l, f));
        }
        layer_cels.push(f_imgs);
    }
    let durations: Vec<u32> = meta.frames.iter().map(|f| f.duration_ms).collect();
    let tags: Vec<(String, usize, usize, TagDirection)> = meta
        .tags
        .iter()
        .map(|t| (t.name.clone(), t.from, t.to, t.direction))
        .collect();
    let mut entries = decompile_layered_frames(
        &meta.name,
        meta.w,
        meta.h,
        &layer_specs,
        &layer_cels,
        &durations,
        &tags,
    )?;
    let id = entries[0].args["doc_id"].clone();
    for (frame, f) in meta.frames.iter().enumerate() {
        if let Some(game) = &f.game {
            entries.push(mk_entry(
                ToolName::DocFrame,
                json!({"doc_id":id,"op":"game","frame":frame,"game":game}),
            ));
        }
    }
    Ok(entries)
}

/// Decompile arbitrary layered RGBA frame stacks (`layer_cels[layer][frame]`)
/// into coarse-to-fine [`JournalEntry`] steps.
pub fn decompile_layered_frames(
    name: &str,
    width: u32,
    height: u32,
    layers: &[(String, u8, String, bool)],
    layer_cels: &[Vec<RgbaImage>],
    durations_ms: &[u32],
    tags: &[(String, usize, usize, TagDirection)],
) -> Result<Vec<JournalEntry>, String> {
    if layers.is_empty() || layer_cels.len() != layers.len() {
        return Err(
            "decompile_layered_frames requires matching non-empty layers and cel stacks".into(),
        );
    }
    let num_frames = durations_ms.len();
    if num_frames == 0 || layer_cels.iter().any(|stack| stack.len() != num_frames) {
        return Err("every layer stack must match durations_ms.len() (>= 1)".into());
    }

    let doc_id = DocumentId::new_v4().as_str().to_owned();
    let mut entries: Vec<JournalEntry> = Vec::new();

    // 1. `doc_new`
    entries.push(mk_entry(
        ToolName::DocNew,
        json!({
            "doc_id": doc_id,
            "name": if name.trim().is_empty() { "sprite" } else { name },
            "width": width,
            "height": height,
        }),
    ));

    // 2. Collect distinct opaque colours across all cels; lock palette when <= 64 colours.
    let mut freq: HashMap<[u8; 4], u64> = HashMap::new();
    for stack in layer_cels {
        for img in stack {
            for px in img.pixels() {
                if px.0[3] > 0 {
                    *freq.entry(px.0).or_insert(0) += 1;
                }
            }
        }
    }
    let mut palette_map: HashMap<[u8; 4], usize> = HashMap::new();
    if !freq.is_empty() && freq.len() <= GLYPH_ALPHABET.len().min(MAX_PALETTE_COLORS) {
        let mut colors: Vec<[u8; 4]> = freq.keys().copied().collect();
        colors.sort_by(|a, b| {
            let la = raster::srgb_to_oklab(*a).0;
            let lb = raster::srgb_to_oklab(*b).0;
            la.partial_cmp(&lb)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.cmp(b))
        });
        let color_vals: Vec<Value> = colors.iter().map(|c| encode_color_spec(*c, None)).collect();
        for (i, c) in colors.iter().enumerate() {
            palette_map.insert(*c, i);
        }
        entries.push(mk_entry(
            ToolName::DocPalette,
            json!({
                "doc_id": doc_id,
                "op": "set",
                "colors": color_vals,
            }),
        ));
    }

    // 3. Configure layers (`Layer 0` exists from `doc_new`).
    let (l0_name, l0_op, l0_blend, l0_vis) = &layers[0];
    if l0_name != "Layer 1" {
        entries.push(mk_entry(
            ToolName::DocLayer,
            json!({"doc_id": doc_id, "op": "rename", "index": 0, "name": l0_name}),
        ));
    }
    if *l0_op != 255 || l0_blend != "normal" || !*l0_vis {
        entries.push(mk_entry(
            ToolName::DocLayer,
            json!({
                "doc_id": doc_id,
                "op": "set",
                "index": 0,
                "opacity": l0_op,
                "blend": l0_blend,
                "visible": l0_vis,
            }),
        ));
    }
    for (li, (lname, lop, lblend, lvis)) in layers.iter().enumerate().skip(1) {
        let mut obj = json!({"doc_id": doc_id, "op": "add", "name": lname});
        if *lop != 255 {
            obj["opacity"] = json!(lop);
        }
        if lblend != "normal" {
            obj["blend"] = json!(lblend);
        }
        entries.push(mk_entry(ToolName::DocLayer, obj));
        if !*lvis {
            entries.push(mk_entry(
                ToolName::DocLayer,
                json!({"doc_id": doc_id, "op": "set", "index": li, "visible": false}),
            ));
        }
    }

    // 4. Configure timeline frames & durations.
    let f0_ms = durations_ms[0];
    if f0_ms != atelier_core::document::DEFAULT_FRAME_MS {
        entries.push(mk_entry(
            ToolName::DocFrame,
            json!({"doc_id": doc_id, "op": "duration", "frame": 0, "duration_ms": f0_ms}),
        ));
    }
    if num_frames > 1 {
        let base_ms = durations_ms[1];
        entries.push(mk_entry(
            ToolName::DocFrame,
            json!({
                "doc_id": doc_id,
                "op": "add",
                "count": num_frames - 1,
                "duration_ms": base_ms,
            }),
        ));
        for (fi, &ms) in durations_ms.iter().enumerate().skip(1) {
            if ms != base_ms {
                entries.push(mk_entry(
                    ToolName::DocFrame,
                    json!({"doc_id": doc_id, "op": "duration", "frame": fi, "duration_ms": ms}),
                ));
            }
        }
    }

    // 5. Coarse-to-fine per-layer cel decomposition with temporal span merging (`F_start..F_end`).
    let pal_ref = (!palette_map.is_empty()).then_some(&palette_map);
    for (layer_idx, stack) in layer_cels.iter().enumerate() {
        let mut f = 0usize;
        while f < num_frames {
            let img = &stack[f];
            let mut f_end = f;
            while f_end + 1 < num_frames && stack[f_end + 1] == *img {
                f_end += 1;
            }
            if img.pixels().any(|p| p.0[3] > 0) {
                let frame_to = (f_end > f).then_some(f_end);
                decompose_cel_into_ops(&doc_id, layer_idx, f, frame_to, img, pal_ref, &mut entries);
            }
            f = f_end + 1;
        }
    }

    // 6. Animation tags.
    for (tname, from, to, dir) in tags {
        let mut obj = json!({
            "doc_id": doc_id,
            "name": tname,
            "from": from,
            "to": to,
        });
        if *dir != TagDirection::Forward {
            obj["direction"] = json!(dir.as_str());
        }
        entries.push(mk_entry(ToolName::DocAddTag, obj));
    }

    Ok(entries)
}

/// Decompose one unique cel image into maximal solid `rect` primitives plus
/// tight `<= 16×16` residual `paint_grid` patches.
fn decompose_cel_into_ops(
    doc_id: &str,
    layer: usize,
    frame: usize,
    frame_to: Option<usize>,
    img: &RgbaImage,
    palette_map: Option<&HashMap<[u8; 4], usize>>,
    out: &mut Vec<JournalEntry>,
) {
    let (w, h) = (img.width(), img.height());
    let mut covered = vec![false; (w * h) as usize];
    let idx = |x: u32, y: u32| (y * w + x) as usize;

    // Pass 1: Extract maximal solid-colour opaque rectangles (`area >= MIN_RECT_AREA`).
    loop {
        let mut best: Option<(u32, u32, u32, u32, [u8; 4], u32)> = None;
        for y0 in 0..h {
            for x0 in 0..w {
                if covered[idx(x0, y0)] {
                    continue;
                }
                let c = img.get_pixel(x0, y0).0;
                if c[3] != 255 {
                    continue;
                }
                let mut max_x1 = x0;
                while max_x1 + 1 < w
                    && !covered[idx(max_x1 + 1, y0)]
                    && img.get_pixel(max_x1 + 1, y0).0 == c
                {
                    max_x1 += 1;
                }
                let mut cur_x1 = max_x1;
                for y1 in y0..h {
                    if y1 > y0 {
                        if covered[idx(x0, y1)] || img.get_pixel(x0, y1).0 != c {
                            break;
                        }
                        let mut row_x1 = x0;
                        while row_x1 < cur_x1
                            && !covered[idx(row_x1 + 1, y1)]
                            && img.get_pixel(row_x1 + 1, y1).0 == c
                        {
                            row_x1 += 1;
                        }
                        cur_x1 = row_x1;
                    }
                    let area = (cur_x1 - x0 + 1) * (y1 - y0 + 1);
                    if area >= MIN_RECT_AREA
                        && best.is_none_or(|(_, _, _, _, _, best_area)| area > best_area)
                    {
                        best = Some((x0, y0, cur_x1, y1, c, area));
                    }
                }
            }
        }

        let Some((x0, y0, x1, y1, color, _)) = best else {
            break;
        };
        for y in y0..=y1 {
            for x in x0..=x1 {
                covered[idx(x, y)] = true;
            }
        }
        let mut args = json!({
            "doc_id": doc_id,
            "layer": layer,
            "frame": frame,
            "op": "rect",
            "x0": x0,
            "y0": y0,
            "x1": x1,
            "y1": y1,
            "color": encode_color_spec(color, palette_map),
            "fill": true,
        });
        if let Some(ft) = frame_to {
            args["frame_to"] = json!(ft);
        }
        out.push(mk_entry(ToolName::DocDraw, args));
    }

    // Pass 2: Emit tight `<= 16×16` residual `paint_grid` patches for remaining uncovered pixels.
    let tiles_x = w.div_ceil(RESIDUAL_TILE_MAX);
    let tiles_y = h.div_ceil(RESIDUAL_TILE_MAX);
    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            let rx0 = tx * RESIDUAL_TILE_MAX;
            let ry0 = ty * RESIDUAL_TILE_MAX;
            let rx1 = ((tx + 1) * RESIDUAL_TILE_MAX).min(w) - 1;
            let ry1 = ((ty + 1) * RESIDUAL_TILE_MAX).min(h) - 1;

            // Compute tight bounding box of uncovered opaque pixels inside this tile.
            let (mut bx0, mut by0, mut bx1, mut by1) = (u32::MAX, u32::MAX, 0u32, 0u32);
            let mut has_uncovered = false;
            for y in ry0..=ry1 {
                for x in rx0..=rx1 {
                    if !covered[idx(x, y)] && img.get_pixel(x, y).0[3] > 0 {
                        has_uncovered = true;
                        bx0 = bx0.min(x);
                        by0 = by0.min(y);
                        bx1 = bx1.max(x);
                        by1 = by1.max(y);
                    }
                }
            }
            if !has_uncovered {
                continue;
            }

            emit_residual_grid_chunk(
                doc_id,
                layer,
                frame,
                frame_to,
                img,
                &covered,
                (bx0, by0, bx1, by1),
                palette_map,
                out,
            );
        }
    }
}

fn emit_residual_grid_chunk(
    doc_id: &str,
    layer: usize,
    frame: usize,
    frame_to: Option<usize>,
    img: &RgbaImage,
    covered: &[bool],
    bounds: (u32, u32, u32, u32),
    palette_map: Option<&HashMap<[u8; 4], usize>>,
    out: &mut Vec<JournalEntry>,
) {
    let (bx0, by0, bx1, by1) = bounds;
    let w = img.width();
    let mut color_to_glyph: HashMap<[u8; 4], char> = HashMap::new();
    let mut legend = Map::new();
    let mut rows: Vec<Value> = Vec::with_capacity((by1 - by0 + 1) as usize);

    // A 16x16 patch has at most 256 pixels; if > 62 distinct colours occur in one
    // unquantized 16x16 tile, split rows in smaller slices so legend never overflows 62 glyphs.
    for y in by0..=by1 {
        let mut row = String::with_capacity((bx1 - bx0 + 1) as usize);
        for x in bx0..=bx1 {
            if covered[(y * w + x) as usize] {
                row.push('.');
                continue;
            }
            let c = img.get_pixel(x, y).0;
            if c[3] == 0 {
                row.push('.');
                continue;
            }
            if !color_to_glyph.contains_key(&c) && color_to_glyph.len() >= GLYPH_ALPHABET.len() {
                // Flush rows accumulated so far and reset legend for remaining rows.
                if !rows.is_empty() {
                    let emitted_h = rows.len() as u32;
                    let start_y = y - emitted_h;
                    push_grid_entry(
                        doc_id,
                        layer,
                        frame,
                        frame_to,
                        bx0,
                        start_y,
                        std::mem::take(&mut legend),
                        std::mem::take(&mut rows),
                        out,
                    );
                    color_to_glyph.clear();
                }
            }
            let glyph = *color_to_glyph.entry(c).or_insert_with(|| {
                let g = GLYPH_ALPHABET[legend.len()] as char;
                legend.insert(g.to_string(), encode_color_spec(c, palette_map));
                g
            });
            row.push(glyph);
        }
        rows.push(Value::String(row));
    }

    if !rows.is_empty() && !legend.is_empty() {
        let start_y = by1 + 1 - rows.len() as u32;
        push_grid_entry(
            doc_id, layer, frame, frame_to, bx0, start_y, legend, rows, out,
        );
    }
}

fn push_grid_entry(
    doc_id: &str,
    layer: usize,
    frame: usize,
    frame_to: Option<usize>,
    x: u32,
    y: u32,
    legend: Map<String, Value>,
    rows: Vec<Value>,
    out: &mut Vec<JournalEntry>,
) {
    let mut args = json!({
        "doc_id": doc_id,
        "layer": layer,
        "frame": frame,
        "x": x,
        "y": y,
        "legend": legend,
        "rows": rows,
    });
    if let Some(ft) = frame_to {
        args["frame_to"] = json!(ft);
    }
    out.push(mk_entry(ToolName::DocPaintGrid, args));
}

fn encode_color_spec(c: [u8; 4], palette_map: Option<&HashMap<[u8; 4], usize>>) -> Value {
    if let Some(map) = palette_map
        && let Some(&idx) = map.get(&c)
    {
        return json!(idx);
    }
    if c[3] == 255 {
        json!(crate::hex_rgb(&c))
    } else {
        json!(crate::hex_rgba(&c))
    }
}

fn mk_entry(tool: ToolName, value: Value) -> JournalEntry {
    let Value::Object(map) = value else {
        unreachable!()
    };
    JournalEntry::new(tool, map)
}

// ---------------------------------------------------------------------------
// Corrupt-and-Repair Trajectory Engine
// ---------------------------------------------------------------------------

/// Inject a synthetic pixel-art flaw into a clean `A-DSL` or `.recipe` program,
/// capture the analyzer diagnostic that flags it, and produce a verified 1–2 op
/// surgical repair patch.
pub fn generate_corrupt_and_repair(
    clean_source: &str,
    flaw: CorruptFlaw,
    seed: u64,
) -> Result<CorruptRepairSample, String> {
    let clean_entries = parse_program(clean_source, None)?;
    let session = MemorySession::execute_entries(&clean_entries)?;
    let doc = session.document();
    let doc_id = session.doc_id().to_owned();
    let meta = doc.meta();
    let (w, h) = (meta.w as i32, meta.h as i32);
    let num_frames = meta.frames.len();

    // Pick the layer with the largest opaque pixel count on frame 0 as primary subject.
    let mut best_layer = 0usize;
    let mut best_area = 0usize;
    for l in 0..meta.layers.len() {
        let cel = doc.cel_full(l, 0);
        let area = cel.pixels().filter(|p| p.0[3] > 0).count();
        if area > best_area {
            best_area = area;
            best_layer = l;
        }
    }

    let mut corrupted_entries = clean_entries.clone();
    let mut repair_ops: Vec<JournalEntry> = Vec::new();
    let target_frame: usize;

    match flaw {
        CorruptFlaw::OrphanSpecks => {
            target_frame = 0;
            let flat = doc.flatten(0);
            let mut speck_pts: Vec<[i32; 2]> = Vec::new();
            // Find up to 3 transparent coordinates whose 8-neighbourhood is completely empty.
            for attempt in 0..(w * h) as u64 {
                let hval = raster::hash2(attempt as i32, seed as i32, 0x51EC_u64);
                let x = (hval % w as u32) as i32;
                let y = ((hval / w.max(1) as u32) % h as u32) as i32;
                let isolated = (-1..=1).all(|dy| {
                    (-1..=1).all(|dx| {
                        let (nx, ny) = (x + dx, y + dy);
                        nx < 0
                            || ny < 0
                            || nx >= w
                            || ny >= h
                            || flat.get_pixel(nx as u32, ny as u32).0[3] == 0
                    })
                }) && speck_pts
                    .iter()
                    .all(|p| (p[0] - x).abs() > 2 || (p[1] - y).abs() > 2);
                if isolated {
                    speck_pts.push([x, y]);
                    if speck_pts.len() >= 3 {
                        break;
                    }
                }
            }
            if speck_pts.is_empty() {
                return Err("canvas has no empty background space to inject orphan specks".into());
            }
            let color = if !meta.palette.is_empty() {
                json!(meta.palette.len() - 1)
            } else {
                json!("#ffffff")
            };
            corrupted_entries.push(mk_entry(
                ToolName::DocDraw,
                json!({
                    "doc_id": doc_id,
                    "layer": best_layer,
                    "frame": 0,
                    "op": "pencil",
                    "points": speck_pts,
                    "color": color,
                }),
            ));
            repair_ops.push(mk_entry(
                ToolName::DocDraw,
                json!({
                    "doc_id": doc_id,
                    "layer": best_layer,
                    "frame": 0,
                    "op": "pencil",
                    "points": speck_pts,
                    "color": color,
                    "erase": true,
                }),
            ));
        }
        CorruptFlaw::OffPalette => {
            target_frame = 0;
            if meta.palette.is_empty() {
                return Err(
                    "off_palette corruption requires a document with a locked palette".into(),
                );
            }
            let cel = doc.cel_full(best_layer, 0);
            let Some((px, py, orig)) = cel
                .enumerate_pixels()
                .find(|(_, _, p)| p.0[3] == 255)
                .map(|(x, y, p)| (x as i32, y as i32, p.0))
            else {
                return Err("document has no opaque pixels to corrupt".into());
            };
            // Pick a drift RGB guaranteed not to appear in `meta.palette`.
            let mut drift = [orig[0] ^ 0x25, orig[1] ^ 0x19, orig[2] ^ 0x33, 255];
            while meta.palette.contains(&drift) {
                drift[0] = drift[0].wrapping_add(17);
            }
            let drift_hex = crate::hex_rgb(&drift);
            corrupted_entries.push(mk_entry(
                ToolName::DocDraw,
                json!({
                    "doc_id": doc_id,
                    "layer": best_layer,
                    "frame": 0,
                    "op": "pencil",
                    "points": [[px, py]],
                    "color": drift_hex,
                }),
            ));
            repair_ops.push(mk_entry(
                ToolName::DocPalette,
                json!({
                    "doc_id": doc_id,
                    "op": "snap",
                    "layer": best_layer,
                    "frame": 0,
                }),
            ));
        }
        CorruptFlaw::SeamPop => {
            if num_frames < 3 {
                return Err("seam_pop corruption requires at least 3 animation frames".into());
            }
            target_frame = num_frames - 1;
            let dx: i32 = if seed.is_multiple_of(2) { 4 } else { -4 };
            corrupted_entries.push(mk_entry(
                ToolName::DocFx,
                json!({
                    "doc_id": doc_id,
                    "layer": best_layer,
                    "frame": target_frame,
                    "op": "shift",
                    "dx": dx,
                    "dy": 0,
                    "wrap": true,
                }),
            ));
            repair_ops.push(mk_entry(
                ToolName::DocFx,
                json!({
                    "doc_id": doc_id,
                    "layer": best_layer,
                    "frame": target_frame,
                    "op": "shift",
                    "dx": -dx,
                    "dy": 0,
                    "wrap": true,
                }),
            ));
        }
        CorruptFlaw::PillowShading => {
            target_frame = 0;
            // Build a 4-tone dark->light ramp from the palette (or greyscale fallback).
            let ramp_vals: Vec<Value> = if meta.palette.len() >= 3 {
                let mut idx_luma: Vec<(usize, f32)> = meta
                    .palette
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (i, raster::srgb_to_oklab(*c).0))
                    .collect();
                idx_luma.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
                idx_luma
                    .into_iter()
                    .take(4)
                    .map(|(i, _)| json!(i))
                    .collect()
            } else {
                vec![
                    json!("#1a1c2c"),
                    json!("#566c86"),
                    json!("#94b0c2"),
                    json!("#f4f4f4"),
                ]
            };
            // `form="auto"` shades purely by interior silhouette distance (brightest at centre,
            // darkest at rim with zero directional light source) — classic pillow-shading!
            corrupted_entries.push(mk_entry(
                ToolName::DocFx,
                json!({
                    "doc_id": doc_id,
                    "layer": best_layer,
                    "frame": 0,
                    "op": "form",
                    "form": "auto",
                    "ramp": ramp_vals,
                }),
            ));
            // Surgical repair: restore directional top-left form lighting on that cel.
            repair_ops.push(mk_entry(
                ToolName::DocFx,
                json!({
                    "doc_id": doc_id,
                    "layer": best_layer,
                    "frame": 0,
                    "op": "form",
                    "form": "sphere",
                    "light_dir": "top-left",
                    "ramp": ramp_vals,
                }),
            ));
        }
    }

    let mut repaired_entries = corrupted_entries.clone();
    repaired_entries.extend(repair_ops.iter().cloned());

    let cfg = RewardConfig {
        expected_width: Some(meta.w),
        expected_height: Some(meta.h),
        expected_frames: Some(num_frames),
        require_locked_palette: !meta.palette.is_empty(),
        ..RewardConfig::default()
    };

    let corrupted_session = MemorySession::execute_entries(&corrupted_entries)?;
    let corrupted_doc = corrupted_session.document();
    let diagnostic = build_flaw_diagnostic(corrupted_doc, flaw, target_frame);
    let corrupted_reward = evaluate_entries(&corrupted_entries, &cfg, None);
    let repaired_reward = evaluate_entries(&repaired_entries, &cfg, None);

    let corrupted_dsl = entries_to_dsl(&corrupted_entries, true)?;
    let repaired_dsl = entries_to_dsl(&repaired_entries, true)?;
    // Extract just the appended surgical patch lines from `repaired_dsl`:
    let corrupted_line_count = corrupted_dsl.lines().count();
    let repair_patch_dsl = repaired_dsl
        .lines()
        .skip(corrupted_line_count)
        .collect::<Vec<_>>()
        .join("\n");

    Ok(CorruptRepairSample {
        flaw,
        target_layer: best_layer,
        target_frame,
        diagnostic,
        corrupted_dsl,
        repair_patch_dsl,
        repaired_dsl,
        corrupted_reward,
        repaired_reward,
    })
}

fn build_flaw_diagnostic(doc: &Document, flaw: CorruptFlaw, frame: usize) -> Value {
    let flat = doc.flatten(frame);
    match flaw {
        CorruptFlaw::OrphanSpecks | CorruptFlaw::PillowShading | CorruptFlaw::OffPalette => {
            critique_image("corrupt", frame, &flat, &doc.meta().palette)
        }
        CorruptFlaw::SeamPop => {
            let n = doc.meta().frames.len();
            let last = doc.flatten(n - 1);
            let first = doc.flatten(0);
            let wrap_changed = last
                .pixels()
                .zip(first.pixels())
                .filter(|(a, b)| a != b)
                .count();
            json!({
                "mode": "seam",
                "frames": [n - 1, 0],
                "wrap_changed_pixels": wrap_changed,
                "verdict": "warn",
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompiler_reconstructs_multi_layer_animated_document_100_percent_pixel_identically() {
        let src_dsl = r#"
new 24 24 knight
pal set #181425 #4a5568 #a0aec0 #e53e3e #fbd38d
layer rename index=0 name=bg
layer add name=hero
frame add count=3 duration_ms=90
draw L0 F0..3 rect @box 0,18..23,23 color=1 +fill
draw L1 F0 rect @box 8,8..15,17 color=2 +fill
draw L1 F0 pencil @pts 10,10;13,10 color=4
draw L1 F1 rect @box 8,7..15,16 color=2 +fill
draw L1 F1 pencil @pts 10,9;13,9 color=4
draw L1 F2 rect @box 8,8..15,17 color=2 +fill
draw L1 F2 pencil @pts 10,10;13,10 color=3
draw L1 F3 rect @box 8,9..15,18 color=2 +fill
tag 0..3 idle
"#;
        let orig_doc = MemorySession::execute_program(src_dsl)
            .unwrap()
            .into_document();
        let decompiled_dsl = decompile_document_to_dsl(&orig_doc, false).unwrap();
        // Verify coarse-to-fine decomposition emitted both structural `rect` and residual `grid` + ranged `F0..3`:
        assert!(
            decompiled_dsl.contains("draw L0 F0..3 rect"),
            "{decompiled_dsl}"
        );
        assert!(decompiled_dsl.contains("grid L1"), "{decompiled_dsl}");
        assert!(decompiled_dsl.contains("tag 0..3 idle"), "{decompiled_dsl}");

        let rebuilt_doc = MemorySession::execute_program(&decompiled_dsl)
            .unwrap()
            .into_document();
        assert_eq!(
            orig_doc.meta().layers.len(),
            rebuilt_doc.meta().layers.len()
        );
        assert_eq!(
            orig_doc.meta().frames.len(),
            rebuilt_doc.meta().frames.len()
        );
        for f in 0..4 {
            for l in 0..2 {
                assert_eq!(
                    orig_doc.cel_full(l, f),
                    rebuilt_doc.cel_full(l, f),
                    "cel L{l} F{f} mismatch"
                );
            }
            assert_eq!(orig_doc.flatten(f), rebuilt_doc.flatten(f));
        }
    }

    #[test]
    fn corrupt_and_repair_engine_generates_verified_surgical_fixes_for_all_four_flaws() {
        let clean_dsl = r#"
new 32 32 sphere_loop
pal set #181425 #5a3921 #b86f50 #faa307 #ffffff
frame add count=5
draw L0 F0..5 ellipse @oval 16,16,7,7 color=2 +fill
fx L0 F0..5 form form=sphere light_dir=top-left ramp=[0,1,2,3,4]
fx L0 F1 shift dx=1 dy=0
fx L0 F2 shift dx=2 dy=0
fx L0 F3 shift dx=2 dy=0
fx L0 F4 shift dx=1 dy=0
"#;
        for flaw in [
            CorruptFlaw::OrphanSpecks,
            CorruptFlaw::OffPalette,
            CorruptFlaw::SeamPop,
            CorruptFlaw::PillowShading,
        ] {
            let sample = generate_corrupt_and_repair(clean_dsl, flaw, 42)
                .unwrap_or_else(|e| panic!("{flaw:?} failed: {e}"));
            assert!(!sample.repair_patch_dsl.is_empty(), "{flaw:?} empty patch");
            assert!(
                sample.repaired_reward.total_reward > sample.corrupted_reward.total_reward,
                "{flaw:?} repair did not improve reward: before={:?}, after={:?}",
                sample.corrupted_reward,
                sample.repaired_reward
            );
        }
    }
}
