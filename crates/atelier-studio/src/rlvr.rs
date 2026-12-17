//! Zero-disk in-memory execution (`MemorySession`) and Verifiable Rust Rewards
//! (`RewardBreakdown`) for `Atelier-VL` SFT verification and GRPO/RLVR rollouts.
//!
//! Executing a 10-frame animated sprite in memory bypasses filesystem staging,
//! PNG cel encode/decode, and `fsync` barriers entirely, allowing CPU workers
//! to evaluate and score rollouts in `< 2 ms` per trajectory.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use atelier_core::document::{
    AlphaSnap, DitherAxis, DitherPattern, Document, FontMeta, FrameAction, Rescale, TagDirection,
    color_array, color_or_index, draw_ops, fx_ops, seam_axis_img,
};
use atelier_core::raster::{self, Blend, SaturationCurve};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::control::{
    AlphaMode, DocumentId, FontOp, FrameOp, LayerOp, PaletteOp, PaletteScheme, RegionOp,
    RescaleMethod, RescaleOp, ToolName,
};
use crate::craft::critique_image;
use crate::dsl::{entries_to_dsl, parse_program, prune_dead_ops};
use crate::journal::JournalEntry;

/// Task constraints and scoring weights for one verifiable RLVR evaluation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RewardConfig {
    pub expected_width: Option<u32>,
    pub expected_height: Option<u32>,
    pub expected_frames: Option<usize>,
    pub require_locked_palette: bool,
    pub check_tile_seam: bool,
    pub min_fill_ratio: f64,
    pub max_fill_ratio: f64,
}

impl Default for RewardConfig {
    fn default() -> Self {
        Self {
            expected_width: None,
            expected_height: None,
            expected_frames: None,
            require_locked_palette: false,
            check_tile_seam: false,
            min_fill_ratio: 0.015,
            max_fill_ratio: 0.96,
        }
    }
}

/// Complete 5-component verifiable reward report for one `A-DSL` / `.recipe` rollout.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RewardBreakdown {
    pub valid: bool,
    pub error: Option<String>,
    /// Final multiplicatively-gated reward in `[0.0, 1.0]`.
    pub total_reward: f64,
    /// Hard constraint gate (`[0.0, 1.0]`): execution validity, 0% off-palette, canvas bounds, fill sanity.
    pub r_exec: f64,
    /// Visual craft score (`[0.0, 1.0]`): value contrast, non-soup grouping, 0 pillow-shading, coherent light, low jaggies/orphans.
    pub r_craft: f64,
    /// Structural anti-collapse score (`[0.0, 1.0]`): multi-layer usage, motion isolation, token compression, zero wipe-thrashing.
    pub r_struct: f64,
    /// Temporal & physics score (`[0.0, 1.0]`): active motion, loop seam continuity (`wrap_vs_typical`), and mass conservation (`volume_cv`).
    pub r_anim: f64,
    /// Optional mathematical inverse-graphics similarity (`[0.0, 1.0]`): `0.55 * IoU + 0.45 * OKLab fidelity`.
    pub r_sem: Option<f64>,
    pub metrics: RewardMetrics,
    pub elapsed_us: u64,
}

/// Diagnostic telemetry backing a [`RewardBreakdown`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RewardMetrics {
    pub width: u32,
    pub height: u32,
    pub layers: usize,
    pub active_layers: usize,
    pub frames: usize,
    pub palette_colors: usize,
    pub total_entries: usize,
    pub pruned_dead_entries: usize,
    pub dsl_bytes: usize,
    pub dsl_token_estimate: usize,
    pub opaque_pixels_total: u64,
    pub off_palette_pixels: u64,
    pub fill_ratio_frame0: f64,
    pub pillow_forms: u64,
    pub typical_step_changed: u32,
    pub wrap_vs_typical: Option<f64>,
    pub volume_cv: f64,
    pub silhouette_iou: Option<f64>,
    pub mean_oklab_delta: Option<f64>,
}

/// Pure in-memory document runner executing `.recipe` or `A-DSL` programs
/// without touching the filesystem.
pub struct MemorySession {
    doc_id: String,
    doc: Document,
    steps_executed: usize,
}

impl MemorySession {
    /// Parse and execute an `A-DSL` or `.recipe` program completely in RAM.
    pub fn execute_program(source: &str) -> Result<Self, String> {
        let entries = parse_program(source, None)?;
        Self::execute_entries(&entries)
    }

    /// Execute validated [`JournalEntry`] steps completely in RAM.
    pub fn execute_entries(entries: &[JournalEntry]) -> Result<Self, String> {
        let Some(first) = entries.first() else {
            return Err("program is empty — expected doc_new / new first".into());
        };
        if first.tool != ToolName::DocNew {
            return Err(format!(
                "program must start with doc_new, got '{}'",
                first.tool
            ));
        }
        let doc_id = first
            .args
            .get("doc_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| DocumentId::new_v4().as_str().to_owned());
        let name = req_str(&first.args, "name")?;
        if name.trim().is_empty() || name.len() > atelier_core::document::MAX_DOCUMENT_NAME_BYTES {
            return Err("invalid document name".into());
        }
        let width = req_u32(&first.args, "width")?;
        let height = req_u32(&first.args, "height")?;
        if !(1..=crate::MAX_CANVAS).contains(&width) || !(1..=crate::MAX_CANVAS).contains(&height) {
            return Err(format!(
                "canvas {width}x{height} out of 1..={} bounds",
                crate::MAX_CANVAS
            ));
        }
        let doc = Document::new(name, width, height);

        let mut session = Self {
            doc_id,
            doc,
            steps_executed: 1,
        };
        for entry in entries.iter().skip(1) {
            session.apply_entry(entry)?;
        }
        Ok(session)
    }

    pub fn doc_id(&self) -> &str {
        &self.doc_id
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn into_document(self) -> Document {
        self.doc
    }

    pub fn steps_executed(&self) -> usize {
        self.steps_executed
    }

    /// Apply one non-`doc_new` [`JournalEntry`] to the in-memory [`Document`].
    pub fn apply_entry(&mut self, entry: &JournalEntry) -> Result<(), String> {
        let a = &entry.args;
        match entry.tool {
            ToolName::DocNew => return Err("cannot apply a second doc_new to MemorySession".into()),
            ToolName::DocPalette => self.apply_palette(a)?,
            ToolName::DocLayer => self.apply_layer(a)?,
            ToolName::DocFrame => self.apply_frame(a)?,
            ToolName::DocAddTag => {
                let name = req_str(a, "name")?;
                let from = req_usize(a, "from")?;
                let to = req_usize(a, "to")?;
                let direction: TagDirection = opt_deser(a, "direction")?.unwrap_or_default();
                self.doc.add_tag(name, from, to, direction)?;
            }
            ToolName::DocDraw => {
                let op = req_str(a, "op")?;
                if !draw_ops().contains(&op) {
                    return Err(format!("doc_draw: '{op}' is not a draw op"));
                }
                self.apply_cel_op(a, op)?;
            }
            ToolName::DocFx => {
                let op = req_str(a, "op")?;
                if !fx_ops().contains(&op) {
                    return Err(format!("doc_fx: '{op}' is not an fx op"));
                }
                self.apply_cel_op(a, op)?;
            }
            ToolName::DocPaintGrid => self.apply_paint_grid(a)?,
            ToolName::DocDitherRamp => self.apply_dither_ramp(a)?,
            ToolName::DocRegion => self.apply_region(a)?,
            ToolName::DocRescale => self.apply_rescale(a)?,
            ToolName::DocFont => {
                let op: FontOp = req_deser(a, "op")?;
                let font: Option<FontMeta> = opt_deser(a, "font")?;
                if op != FontOp::Set && font.is_some() {
                    return Err("doc_font accepts `font` only with op=set".into());
                }
                match op {
                    FontOp::Get => {}
                    FontOp::Set => {
                        self.doc
                            .set_font(Some(font.ok_or("doc_font op=set needs `font`")?))?;
                    }
                    FontOp::Clear => self.doc.set_font(None)?,
                }
            }
            other => {
                return Err(format!(
                    "MemorySession only executes recipe tools, got '{other}'"
                ));
            }
        }
        self.steps_executed += 1;
        Ok(())
    }

    fn apply_palette(&mut self, a: &Map<String, Value>) -> Result<(), String> {
        let op: PaletteOp = opt_deser(a, "op")?.unwrap_or_default();
        match op {
            PaletteOp::Set => {
                let colors_val = a.get("colors").ok_or("doc_palette op=set needs `colors`")?;
                let colors = parse_color_list(colors_val, None)?;
                self.doc.set_palette(colors)?;
            }
            PaletteOp::Swap => {
                let from_v = a
                    .get("from")
                    .ok_or("doc_palette op=swap needs `from` and `to`")?;
                let to_v = a
                    .get("to")
                    .ok_or("doc_palette op=swap needs `from` and `to`")?;
                let pal = &self.doc.meta().palette;
                let from = parse_color_list(from_v, Some(pal))?;
                let to = parse_color_list(to_v, Some(pal))?;
                if from.is_empty() || from.len() != to.len() {
                    return Err("from/to must be non-empty and the same length".into());
                }
                let pairs: Vec<([u8; 4], [u8; 4])> = from.into_iter().zip(to).collect();
                let layer = opt_usize(a, "layer")?;
                let frame = opt_usize(a, "frame")?;
                self.doc.palette_swap(&pairs, layer, frame)?;
            }
            PaletteOp::Snap => {
                let pal = match a.get("palette") {
                    Some(v) if !v.is_null() => parse_color_list(v, None)?,
                    _ => self.doc.meta().palette.clone(),
                };
                if pal.is_empty() {
                    return Err("no palette to snap to".into());
                }
                let alpha_mode: AlphaMode = opt_deser(a, "alpha")?.unwrap_or_default();
                let cutoff = opt_u8(a, "cutoff")?.unwrap_or(128).max(1);
                let alpha = match alpha_mode {
                    AlphaMode::Preserve => AlphaSnap::Preserve,
                    AlphaMode::Opaque => AlphaSnap::Opaque(cutoff),
                    AlphaMode::Flatten => {
                        let bg_val = a
                            .get("bg")
                            .ok_or("alpha=\"flatten\" requires a background colour `bg`")?;
                        let bg = parse_rgba(bg_val)?;
                        AlphaSnap::Flatten(bg)
                    }
                };
                let layer = opt_usize(a, "layer")?;
                let frame = opt_usize(a, "frame")?;
                self.doc.snap_to_palette(&pal, layer, frame, alpha)?;
            }
            PaletteOp::Generate => {
                let base_v = a
                    .get("base")
                    .ok_or("doc_palette op=generate needs `base`")?;
                let base = parse_rgba(base_v)?;
                let scheme: PaletteScheme = opt_deser(a, "scheme")?.unwrap_or_default();
                let count = opt_usize(a, "count")?.unwrap_or(5);
                let min_c = if scheme == PaletteScheme::Mono { 1 } else { 2 };
                if !(min_c..=256).contains(&count) {
                    return Err(format!("palette count {count} out of range"));
                }
                let offsets: &[f32] = match scheme {
                    PaletteScheme::Mono => &[0.0],
                    PaletteScheme::Complementary => &[0.0, 180.0],
                    PaletteScheme::Triadic => &[0.0, 120.0, 240.0],
                    PaletteScheme::Analogous => &[0.0, 30.0, -30.0],
                    PaletteScheme::Split => &[0.0, 150.0, 210.0],
                    PaletteScheme::Tetradic => &[0.0, 90.0, 180.0, 270.0],
                };
                let (lb, cb, hb) = raster::oklab_to_oklch(raster::srgb_to_oklab(base));
                let lo = opt_f32(a, "value_lo")?.unwrap_or((lb - 0.32).max(0.04));
                let hi = opt_f32(a, "value_hi")?.unwrap_or((lb + 0.32).min(0.97));
                let hue_shift = opt_f32(a, "hue_shift")?.unwrap_or(20.0);
                let sat_curve: SaturationCurve = opt_deser(a, "sat_curve")?.unwrap_or_default();
                let anchor_mid = opt_bool(a, "anchor_midtone")?.unwrap_or(false);
                let mut flat = Vec::new();
                for off in offsets {
                    let rgb = raster::oklab_to_srgb(raster::oklch_to_oklab((lb, cb, hb + off)));
                    flat.extend(raster::make_ramp_oklch(
                        [rgb[0], rgb[1], rgb[2], 255],
                        count,
                        lo,
                        hi,
                        hue_shift,
                        sat_curve,
                        anchor_mid,
                    ));
                }
                if a.get("set_doc").and_then(Value::as_str).is_some() {
                    self.doc.set_palette(flat)?;
                }
            }
            PaletteOp::Report => {}
        }
        Ok(())
    }

    fn apply_layer(&mut self, a: &Map<String, Value>) -> Result<(), String> {
        let op: LayerOp = req_deser(a, "op")?;
        let index = opt_usize(a, "index")?;
        let to_index = opt_usize(a, "to_index")?;
        let name = a.get("name").and_then(Value::as_str).map(str::to_owned);
        let visible = opt_bool(a, "visible")?;
        let opacity = opt_u8(a, "opacity")?;
        let blend: Option<Blend> = opt_deser(a, "blend")?;
        match op {
            LayerOp::Add => {
                self.doc
                    .add_layer(name, opacity.unwrap_or(255), blend.unwrap_or_default());
            }
            LayerOp::Set => {
                let idx = index.ok_or("op 'set' needs an explicit index")?;
                self.doc.set_layer(idx, visible, opacity, blend)?;
            }
            LayerOp::Move => {
                let idx = index.ok_or("op 'move' needs an explicit index")?;
                self.doc
                    .move_layer(idx, to_index.ok_or("move needs to_index")?)?;
            }
            LayerOp::Insert => {
                let idx = index.ok_or("op 'insert' needs an explicit index")?;
                self.doc
                    .insert_layer(idx, name, opacity.unwrap_or(255), blend.unwrap_or_default());
            }
            LayerOp::Delete => {
                let idx = index.ok_or("op 'delete' needs an explicit index")?;
                self.doc.delete_layer(idx)?;
            }
            LayerOp::Rename => {
                let idx = index.ok_or("op 'rename' needs an explicit index")?;
                self.doc
                    .rename_layer(idx, name.ok_or("rename needs name")?)?;
            }
            LayerOp::Duplicate => {
                let idx = index.ok_or("op 'duplicate' needs an explicit index")?;
                self.doc.duplicate_layer(idx)?;
            }
            LayerOp::MergeDown => {
                let idx = index.ok_or("op 'merge_down' needs an explicit index")?;
                self.doc.merge_down(idx)?;
            }
        }
        Ok(())
    }

    fn apply_frame(&mut self, a: &Map<String, Value>) -> Result<(), String> {
        let op: FrameOp = req_deser(a, "op")?;
        if (op != FrameOp::Game && a.get("game").is_some_and(|v| !v.is_null()))
            || (op == FrameOp::Game
                && [
                    "count",
                    "copy_layers",
                    "copy_from",
                    "duration_ms",
                    "to_index",
                ]
                .iter()
                .any(|k| a.get(*k).is_some_and(|v| !v.is_null())))
        {
            return Err("game requires op 'game' and a single frame index".into());
        }
        let frame = opt_usize(a, "frame")?;
        let copy_from = opt_usize(a, "copy_from")?;
        let copy_layers: Option<Vec<usize>> = opt_deser(a, "copy_layers")?;
        let to_index = opt_usize(a, "to_index")?;
        let duration_ms = opt_u32(a, "duration_ms")?;
        let count = opt_usize(a, "count")?.unwrap_or(1);
        if !(1..=crate::MAX_FRAME_COUNT).contains(&count) {
            return Err(format!("frame count {count} out of range"));
        }
        if copy_layers.is_some() && !matches!(op, FrameOp::Add | FrameOp::Duplicate) {
            return Err(format!(
                "copy_layers is only supported on 'add' and 'duplicate', not '{op}'"
            ));
        }
        match op {
            FrameOp::Add => {
                if let Some(src) = copy_from
                    && src >= self.doc.meta().frames.len()
                {
                    return Err(format!("copy_from {src} out of range"));
                }
                self.doc.add_frames_filtered(
                    duration_ms.unwrap_or(atelier_core::document::DEFAULT_FRAME_MS),
                    copy_from,
                    copy_layers.as_deref(),
                    count,
                )?;
            }
            FrameOp::Game => self.doc.set_frame_game(
                frame.ok_or("game requires a frame index")?,
                req_deser(a, "game")?,
            )?,
            FrameOp::Duration => {
                let start = frame.ok_or("op 'duration' needs an explicit index")?;
                let end = start
                    .checked_add(count - 1)
                    .ok_or("duration frame range overflowed")?;
                if end >= self.doc.meta().frames.len() {
                    return Err(format!("duration frame range {start}..={end} out of range"));
                }
                let ms = duration_ms.unwrap_or(atelier_core::document::DEFAULT_FRAME_MS);
                for f in start..=end {
                    self.doc.set_frame_duration(f, ms)?;
                }
            }
            FrameOp::Delete => {
                let idx = frame.ok_or("op 'delete' needs an explicit index")?;
                self.doc.frame_ops_filtered(
                    FrameAction::Delete,
                    idx,
                    to_index,
                    duration_ms,
                    None,
                )?;
            }
            FrameOp::Insert => {
                let idx = frame.ok_or("op 'insert' needs an explicit index")?;
                self.doc.frame_ops_filtered(
                    FrameAction::Insert,
                    idx,
                    to_index,
                    duration_ms,
                    None,
                )?;
            }
            FrameOp::Duplicate => {
                let idx = frame.ok_or("op 'duplicate' needs an explicit index")?;
                self.doc.frame_ops_filtered(
                    FrameAction::Duplicate,
                    idx,
                    to_index,
                    duration_ms,
                    copy_layers.as_deref(),
                )?;
            }
            FrameOp::Move => {
                let idx = frame.ok_or("op 'move' needs an explicit index")?;
                self.doc
                    .frame_ops_filtered(FrameAction::Move, idx, to_index, duration_ms, None)?;
            }
        }
        Ok(())
    }

    fn apply_cel_op(&mut self, a: &Map<String, Value>, op: &str) -> Result<(), String> {
        let layer = opt_usize(a, "layer")?.unwrap_or(0);
        let frame = opt_usize(a, "frame")?.unwrap_or(0);
        let frame_to = opt_usize(a, "frame_to")?;
        let mut params = a.clone();
        params.remove("doc_id");
        params.remove("layer");
        params.remove("frame");
        params.remove("frame_to");
        params.insert("op".into(), json!(op));
        let op_val = Value::Object(params);
        match frame_to {
            None => self.doc.apply_op(layer, frame, &op_val),
            Some(end) => {
                crate::Studio::checked_edit_frame_range(&self.doc, layer, frame, end)?;
                for current in frame..=end {
                    self.doc.apply_op(layer, current, &op_val)?;
                }
                Ok(())
            }
        }
    }

    fn apply_paint_grid(&mut self, a: &Map<String, Value>) -> Result<(), String> {
        let layer = opt_usize(a, "layer")?.unwrap_or(0);
        let frame = opt_usize(a, "frame")?.unwrap_or(0);
        let frame_to = opt_usize(a, "frame_to")?;
        let x = opt_i32(a, "x")?.unwrap_or(0);
        let y = opt_i32(a, "y")?.unwrap_or(0);
        let replace = opt_bool(a, "replace")?.unwrap_or(false);
        let legend_obj = a
            .get("legend")
            .and_then(Value::as_object)
            .ok_or("doc_paint_grid needs `legend` object")?;
        let rows_arr = a
            .get("rows")
            .and_then(Value::as_array)
            .ok_or("doc_paint_grid needs `rows` array")?;
        let mut rows = Vec::with_capacity(rows_arr.len());
        for r in rows_arr {
            rows.push(
                r.as_str()
                    .ok_or("doc_paint_grid row must be a string")?
                    .to_owned(),
            );
        }
        let mut map: HashMap<char, [u8; 4]> = HashMap::new();
        for (k, v) in legend_obj {
            let mut chs = k.chars();
            let ch = chs.next().ok_or("empty legend key")?;
            if chs.next().is_some() {
                return Err(format!("legend key '{k}' must be a single character"));
            }
            let color = match v.as_u64() {
                Some(idx) => {
                    let pal = &self.doc.meta().palette;
                    *pal.get(idx as usize)
                        .ok_or_else(|| format!("legend '{k}': palette index {idx} out of range"))?
                }
                None => parse_rgba(v)?,
            };
            map.insert(ch, color);
        }
        match frame_to {
            None => {
                self.doc
                    .paint_grid(layer, frame, x, y, &map, &rows, replace)?;
            }
            Some(end) => {
                crate::Studio::checked_edit_frame_range(&self.doc, layer, frame, end)?;
                for current in frame..=end {
                    self.doc
                        .paint_grid(layer, current, x, y, &map, &rows, replace)?;
                }
            }
        }
        Ok(())
    }

    fn apply_dither_ramp(&mut self, a: &Map<String, Value>) -> Result<(), String> {
        let layer = opt_usize(a, "layer")?.unwrap_or(0);
        let frame = opt_usize(a, "frame")?.unwrap_or(0);
        let region = opt_rect_tuple(a, "region")?;
        let ramp_v = a.get("ramp").ok_or("doc_dither_ramp needs `ramp`")?;
        let ramp = parse_color_list(ramp_v, Some(&self.doc.meta().palette))?;
        let axis: DitherAxis = opt_deser(a, "axis")?.unwrap_or_default();
        let pattern: DitherPattern = opt_deser(a, "pattern")?.unwrap_or_default();
        let only_existing = opt_bool(a, "only_existing")?.unwrap_or(true);
        self.doc
            .dither_ramp(layer, frame, region, &ramp, axis, pattern, only_existing)?;
        Ok(())
    }

    fn apply_region(&mut self, a: &Map<String, Value>) -> Result<(), String> {
        let op: RegionOp = req_deser(a, "op")?;
        let layer = opt_usize(a, "layer")?.unwrap_or(0);
        let frame = opt_usize(a, "frame")?.unwrap_or(0);
        let rect: [i32; 4] = req_deser(a, "rect")?;
        match op {
            RegionOp::Clear => {
                self.doc
                    .clear_region(layer, frame, rect[0], rect[1], rect[2], rect[3])?;
            }
            RegionOp::Move => {
                let offset: [i32; 2] = req_deser(a, "offset")?;
                self.doc.move_region(
                    layer, frame, rect[0], rect[1], rect[2], rect[3], offset[0], offset[1],
                )?;
            }
        }
        Ok(())
    }

    fn apply_rescale(&mut self, a: &Map<String, Value>) -> Result<(), String> {
        let op: RescaleOp = req_deser(a, "op")?;
        let factor = req_u32(a, "factor")?;
        let method: Option<RescaleMethod> = opt_deser(a, "method")?;
        let mode = match (op, method) {
            (RescaleOp::Up, None | Some(RescaleMethod::Nearest)) => Rescale::UpNearest,
            (RescaleOp::Up, Some(RescaleMethod::Epx)) => Rescale::UpEpx,
            (RescaleOp::Down, None | Some(RescaleMethod::Majority)) => Rescale::DownMajority,
            (RescaleOp::Down, Some(RescaleMethod::Nearest)) => Rescale::DownNearest,
            (RescaleOp::Down, Some(RescaleMethod::Average)) => Rescale::DownAverage,
            (RescaleOp::Up, Some(other)) => {
                return Err(format!("method '{other}' only scales down"));
            }
            (RescaleOp::Down, Some(other)) => {
                return Err(format!("method '{other}' only scales up"));
            }
        };
        self.doc.rescale(mode, factor)
    }
}

// ---------------------------------------------------------------------------
// Verifiable RLVR Reward Engine
// ---------------------------------------------------------------------------

/// Execute and score an `A-DSL` or `.recipe` program in memory (`< 2 ms` typical).
pub fn evaluate_program(
    source: &str,
    config: &RewardConfig,
    reference: Option<&RgbaImage>,
) -> RewardBreakdown {
    let start = Instant::now();
    let entries = match parse_program(source, None) {
        Ok(e) => e,
        Err(err) => return failed_reward(err, start.elapsed().as_micros() as u64),
    };
    evaluate_entries_timed(&entries, config, reference, start)
}

/// Execute and score pre-parsed [`JournalEntry`] steps in memory.
pub fn evaluate_entries(
    entries: &[JournalEntry],
    config: &RewardConfig,
    reference: Option<&RgbaImage>,
) -> RewardBreakdown {
    evaluate_entries_timed(entries, config, reference, Instant::now())
}

fn evaluate_entries_timed(
    entries: &[JournalEntry],
    config: &RewardConfig,
    reference: Option<&RgbaImage>,
    start: Instant,
) -> RewardBreakdown {
    let session = match MemorySession::execute_entries(entries) {
        Ok(s) => s,
        Err(err) => return failed_reward(err, start.elapsed().as_micros() as u64),
    };
    score_document(session.document(), entries, config, reference, start)
}

/// Score an already-rendered [`Document`] alongside the [`JournalEntry`] trace
/// that constructed it.
pub fn score_document(
    doc: &Document,
    entries: &[JournalEntry],
    config: &RewardConfig,
    reference: Option<&RgbaImage>,
    start: Instant,
) -> RewardBreakdown {
    let meta = doc.meta();
    let (w, h) = (meta.w, meta.h);
    let num_frames = meta.frames.len().max(1);
    let num_layers = meta.layers.len();
    let canvas_area = (u64::from(w) * u64::from(h)).max(1);

    let pruned = prune_dead_ops(entries);
    let pruned_dead = entries.len().saturating_sub(pruned.len());
    let dsl_bytes = entries_to_dsl(entries, false)
        .map(|s| s.len())
        .unwrap_or(entries.len() * 40);
    let dsl_tokens = (dsl_bytes / 4).max(1);

    let flattened: Vec<RgbaImage> = (0..num_frames).map(|f| doc.flatten(f)).collect();
    let pal_set: HashSet<[u8; 4]> = meta.palette.iter().copied().collect();
    let has_palette = !pal_set.is_empty();

    let mut opaque_total = 0u64;
    let mut off_palette = 0u64;
    let mut frame_areas: Vec<f64> = Vec::with_capacity(num_frames);

    for img in &flattened {
        let mut frame_opaque = 0u64;
        for px in img.pixels() {
            if px.0[3] > 0 {
                frame_opaque += 1;
                if has_palette && !pal_set.contains(&px.0) {
                    off_palette += 1;
                }
            }
        }
        opaque_total += frame_opaque;
        frame_areas.push(frame_opaque as f64);
    }

    let fill_ratio_f0 = frame_areas.first().copied().unwrap_or(0.0) / canvas_area as f64;

    // 1. Hard Constraint Gate (`r_exec`):
    let mut r_exec = 1.0_f64;
    if opaque_total == 0 {
        r_exec = 0.0;
    }
    if let Some(ew) = config.expected_width
        && w != ew
    {
        r_exec = 0.0;
    }
    if let Some(eh) = config.expected_height
        && h != eh
    {
        r_exec = 0.0;
    }
    if let Some(ef) = config.expected_frames
        && num_frames != ef
    {
        r_exec = 0.0;
    }
    if config.require_locked_palette && !has_palette {
        r_exec *= 0.25;
    }
    if has_palette && opaque_total > 0 && off_palette > 0 {
        let off_ratio = off_palette as f64 / opaque_total as f64;
        r_exec *= (1.0 - off_ratio * 25.0).max(0.0);
    }
    if fill_ratio_f0 < config.min_fill_ratio {
        r_exec *= (fill_ratio_f0 / config.min_fill_ratio.max(1e-6)).clamp(0.0, 1.0);
    } else if fill_ratio_f0 > config.max_fill_ratio {
        let excess =
            (fill_ratio_f0 - config.max_fill_ratio) / (1.0 - config.max_fill_ratio).max(1e-6);
        r_exec *= (1.0 - excess).clamp(0.0, 1.0);
    }

    // 2. Visual Craft Reward (`r_craft`):
    let sample_indices: Vec<usize> = if num_frames > 1 {
        vec![0, num_frames / 2]
    } else {
        vec![0]
    };
    let mut craft_sum = 0.0_f64;
    let mut pillow_forms_max = 0u64;
    for &fi in &sample_indices {
        let crit = critique_image("mem", fi, &flattened[fi], &meta.palette);
        let checks = &crit["checks"];
        let contrast = checks["contrast"]["value"].as_f64().unwrap_or(0.0);
        let contrast_s = (contrast / 0.25).clamp(0.0, 1.0);
        let masses_s = if checks["value_masses"]["verdict"].as_str() == Some("warn") {
            0.35
        } else {
            1.0
        };
        let pf = checks["pillow_shading"]["forms"].as_u64().unwrap_or(0);
        pillow_forms_max = pillow_forms_max.max(pf);
        let pillow_s = if pf == 0 {
            1.0
        } else {
            (1.0 - 0.5 * pf as f64).max(0.0)
        };
        let light_s = if checks["form_lighting"]["verdict"].as_str() == Some("warn") {
            0.4
        } else {
            1.0
        };
        let f_opaque = frame_areas[fi].max(1.0);
        let jaggies = checks["jaggies"]["count"].as_u64().unwrap_or(0) as f64;
        let orphans = checks["orphans"]["count"].as_u64().unwrap_or(0) as f64;
        let edge_clean_s =
            (1.0 - (jaggies / (f_opaque * 0.20)).min(0.6) - (orphans * 0.08).min(0.4))
                .clamp(0.0, 1.0);

        let mut frame_craft = 0.25 * contrast_s
            + 0.20 * masses_s
            + 0.25 * pillow_s
            + 0.15 * light_s
            + 0.15 * edge_clean_s;
        if config.check_tile_seam {
            let (hm, _, _) = seam_axis_img(&flattened[fi], true, 12);
            let (vm, _, _) = seam_axis_img(&flattened[fi], false, 12);
            let edge_len = (w + h).max(1) as f64;
            let seam_clean = (1.0 - ((hm + vm) as f64 / edge_len) * 2.0).clamp(0.0, 1.0);
            frame_craft = 0.75 * frame_craft + 0.25 * seam_clean;
        }
        craft_sum += frame_craft;
    }
    let r_craft = round4(craft_sum / sample_indices.len() as f64);

    // 3. Structural Anti-Collapse Reward (`r_struct`):
    let mut active_layers = 0usize;
    let mut static_active_layers = 0usize;
    let mut moving_active_layers = 0usize;
    for l in 0..num_layers {
        let mut layer_has_pixels = false;
        let mut layer_changed = false;
        let first_cel = doc.cel_full(l, 0);
        if first_cel.pixels().any(|p| p.0[3] > 0) {
            layer_has_pixels = true;
        }
        for f in 1..num_frames {
            let cel = doc.cel_full(l, f);
            if !layer_has_pixels && cel.pixels().any(|p| p.0[3] > 0) {
                layer_has_pixels = true;
            }
            if !layer_changed && cel != first_cel {
                layer_changed = true;
            }
        }
        if layer_has_pixels {
            active_layers += 1;
            if layer_changed {
                moving_active_layers += 1;
            } else {
                static_active_layers += 1;
            }
        }
    }

    let layer_score = match (num_frames > 1, active_layers) {
        (_, 0) => 0.0,
        (false, 1) => 0.75,
        (true, 1) => 0.40,
        (_, _) => 1.0,
    };
    let isolation_score =
        if num_frames <= 1 || (moving_active_layers > 0 && static_active_layers > 0) {
            1.0
        } else if moving_active_layers > 0 {
            0.70
        } else {
            0.15
        };
    let px_per_token = opaque_total as f64 / dsl_tokens as f64;
    let compression_score = (px_per_token / 1.5).clamp(0.1, 1.0);
    let dead_ratio = if entries.is_empty() {
        0.0
    } else {
        pruned_dead as f64 / entries.len() as f64
    };
    let no_thrash_score = (1.0 - dead_ratio * 1.5).clamp(0.0, 1.0);
    let r_struct = round4(
        0.35 * layer_score
            + 0.25 * isolation_score
            + 0.25 * compression_score
            + 0.15 * no_thrash_score,
    );

    // 4. Temporal & Loop Continuity Reward (`r_anim`):
    let (r_anim, typical_step, wrap_ratio, vol_cv) = if num_frames <= 1 {
        (1.0, 0u32, None, 0.0)
    } else {
        let mut steps: Vec<u32> = Vec::with_capacity(num_frames - 1);
        for pair in flattened.windows(2) {
            let diff = pair[0]
                .pixels()
                .zip(pair[1].pixels())
                .filter(|(a, b)| a != b)
                .count() as u32;
            steps.push(diff);
        }
        steps.sort_unstable();
        let typical = steps.get(steps.len() / 2).copied().unwrap_or(0);
        let wrap_changed = flattened[num_frames - 1]
            .pixels()
            .zip(flattened[0].pixels())
            .filter(|(a, b)| a != b)
            .count() as u32;
        let wrap_vs = (typical > 0).then(|| round4(wrap_changed as f64 / typical as f64));

        let mean_area = frame_areas.iter().sum::<f64>() / frame_areas.len() as f64;
        let cv = if mean_area < 1e-6 {
            1.0
        } else {
            let var = frame_areas
                .iter()
                .map(|a| (a - mean_area).powi(2))
                .sum::<f64>()
                / frame_areas.len() as f64;
            var.sqrt() / mean_area
        };

        let motion_alive = if typical == 0 { 0.05 } else { 1.0 };
        let seam_s = match wrap_vs {
            None => 0.05,
            Some(r) if r <= 1.45 => 1.0,
            Some(r) => (1.0 - (r - 1.45) / 1.55).clamp(0.1, 1.0),
        };
        let mass_s = if cv <= 0.18 {
            1.0
        } else {
            (1.0 - (cv - 0.18) / 0.50).clamp(0.1, 1.0)
        };
        let score = round4(motion_alive * (0.55 * seam_s + 0.45 * mass_s));
        (score, typical, wrap_vs, round4(cv))
    };

    // 5. Optional Reference / Inverse-Graphics Fidelity (`r_sem`):
    let (r_sem, iou_opt, delta_opt) = match reference {
        None => (None, None, None),
        Some(ref_img) => {
            let target = if (ref_img.width(), ref_img.height()) == (w, h) {
                std::borrow::Cow::Borrowed(ref_img)
            } else {
                std::borrow::Cow::Owned(image::imageops::resize(
                    ref_img,
                    w,
                    h,
                    image::imageops::FilterType::Nearest,
                ))
            };
            let (mut inter, mut union) = (0u64, 0u64);
            let (mut delta_sum, mut both_opaque) = (0.0_f64, 0u64);
            for (pa, pb) in flattened[0].pixels().zip(target.pixels()) {
                let (ao, bo) = (pa.0[3] >= 128, pb.0[3] >= 128);
                if ao && bo {
                    inter += 1;
                    delta_sum += f64::from(raster::oklab_delta(pa.0, pb.0));
                    both_opaque += 1;
                }
                if ao || bo {
                    union += 1;
                }
            }
            let iou = if union == 0 {
                0.0
            } else {
                inter as f64 / union as f64
            };
            let mean_de = if both_opaque == 0 {
                1.0
            } else {
                delta_sum / both_opaque as f64
            };
            let color_sim = (1.0 - (mean_de / 0.20).clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let sem = round4(0.55 * iou + 0.45 * color_sim);
            (Some(sem), Some(round4(iou)), Some(round4(mean_de)))
        }
    };

    let r_exec = round4(r_exec);
    let inner = match (r_sem, num_frames > 1) {
        (Some(sem), true) => 0.20 * r_craft + 0.25 * r_struct + 0.15 * r_anim + 0.40 * sem,
        (Some(sem), false) => 0.30 * r_craft + 0.25 * r_struct + 0.45 * sem,
        (None, true) => 0.35 * r_craft + 0.35 * r_struct + 0.30 * r_anim,
        (None, false) => 0.55 * r_craft + 0.45 * r_struct,
    };
    let total_reward = round4((r_exec * inner).clamp(0.0, 1.0));

    RewardBreakdown {
        valid: true,
        error: None,
        total_reward,
        r_exec,
        r_craft,
        r_struct,
        r_anim,
        r_sem,
        metrics: RewardMetrics {
            width: w,
            height: h,
            layers: num_layers,
            active_layers,
            frames: num_frames,
            palette_colors: meta.palette.len(),
            total_entries: entries.len(),
            pruned_dead_entries: pruned_dead,
            dsl_bytes,
            dsl_token_estimate: dsl_tokens,
            opaque_pixels_total: opaque_total,
            off_palette_pixels: off_palette,
            fill_ratio_frame0: round4(fill_ratio_f0),
            pillow_forms: pillow_forms_max,
            typical_step_changed: typical_step,
            wrap_vs_typical: wrap_ratio,
            volume_cv: vol_cv,
            silhouette_iou: iou_opt,
            mean_oklab_delta: delta_opt,
        },
        elapsed_us: start.elapsed().as_micros() as u64,
    }
}

fn failed_reward(err: String, elapsed_us: u64) -> RewardBreakdown {
    RewardBreakdown {
        valid: false,
        error: Some(err),
        total_reward: 0.0,
        r_exec: 0.0,
        r_craft: 0.0,
        r_struct: 0.0,
        r_anim: 0.0,
        r_sem: None,
        metrics: RewardMetrics::default(),
        elapsed_us,
    }
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

// ---------------------------------------------------------------------------
// JSON argument extraction helpers
// ---------------------------------------------------------------------------

fn parse_rgba(v: &Value) -> Result<[u8; 4], String> {
    color_array(v).ok_or_else(|| "expected colour '#rrggbb' or [r,g,b(,a)]".to_string())
}

fn parse_color_list(v: &Value, palette: Option<&[[u8; 4]]>) -> Result<Vec<[u8; 4]>, String> {
    let arr = v
        .as_array()
        .ok_or("colour list must be a JSON array of colours")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let c = match palette {
            Some(pal) => color_or_index(item, pal)?,
            None => parse_rgba(item)?,
        };
        out.push(c);
    }
    Ok(out)
}

fn req_str<'a>(a: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    a.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string parameter '{key}'"))
}

fn req_u32(a: &Map<String, Value>, key: &str) -> Result<u32, String> {
    let v = a
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing unsigned integer '{key}'"))?;
    u32::try_from(v).map_err(|_| format!("parameter '{key}'={v} overflows u32"))
}

fn req_usize(a: &Map<String, Value>, key: &str) -> Result<usize, String> {
    let v = a
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing unsigned integer '{key}'"))?;
    usize::try_from(v).map_err(|_| format!("parameter '{key}'={v} overflows usize"))
}

fn opt_usize(a: &Map<String, Value>, key: &str) -> Result<Option<usize>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| format!("parameter '{key}' must be a non-negative integer"))?;
            Ok(Some(usize::try_from(n).map_err(|_| {
                format!("parameter '{key}' overflows usize")
            })?))
        }
    }
}

fn opt_u32(a: &Map<String, Value>, key: &str) -> Result<Option<u32>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| format!("parameter '{key}' must be a non-negative integer"))?;
            Ok(Some(
                u32::try_from(n).map_err(|_| format!("parameter '{key}' overflows u32"))?,
            ))
        }
    }
}

fn opt_u8(a: &Map<String, Value>, key: &str) -> Result<Option<u8>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| format!("parameter '{key}' must be 0..=255"))?;
            Ok(Some(u8::try_from(n).map_err(|_| {
                format!("parameter '{key}'={n} must be 0..=255")
            })?))
        }
    }
}

fn opt_i32(a: &Map<String, Value>, key: &str) -> Result<Option<i32>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v
                .as_i64()
                .ok_or_else(|| format!("parameter '{key}' must be an integer"))?;
            Ok(Some(i32::try_from(n).map_err(|_| {
                format!("parameter '{key}'={n} overflows i32")
            })?))
        }
    }
}

fn opt_f32(a: &Map<String, Value>, key: &str) -> Result<Option<f32>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(|f| Some(f as f32))
            .ok_or_else(|| format!("parameter '{key}' must be a number")),
    }
}

fn opt_bool(a: &Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("parameter '{key}' must be a boolean")),
    }
}

fn opt_rect_tuple(
    a: &Map<String, Value>,
    key: &str,
) -> Result<Option<(i32, i32, i32, i32)>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let q: [i32; 4] =
                serde_json::from_value(v.clone()).map_err(|e| format!("invalid '{key}': {e}"))?;
            Ok(Some((q[0], q[1], q[2], q[3])))
        }
    }
}

fn req_deser<T: for<'de> Deserialize<'de>>(a: &Map<String, Value>, key: &str) -> Result<T, String> {
    let v = a
        .get(key)
        .ok_or_else(|| format!("missing required parameter '{key}'"))?;
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid '{key}': {e}"))
}

fn opt_deser<T: for<'de> Deserialize<'de>>(
    a: &Map<String, Value>,
    key: &str,
) -> Result<Option<T>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone())
            .map(Some)
            .map_err(|e| format!("invalid '{key}': {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::parse_journal;

    #[test]
    fn memory_session_and_dead_op_pruner_are_100_percent_pixel_identical_on_showcase_recipes() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let runs_dir = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .unwrap()
            .join("showcase/runs");
        if !runs_dir.is_dir() {
            return;
        }

        let mut checked = 0usize;
        let mut total_pruned = 0usize;
        let mut model_dirs: Vec<_> = std::fs::read_dir(&runs_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        model_dirs.sort();

        // Test across 15 diverse real showcase runs (multiple models & tasks)
        for model_dir in model_dirs.into_iter().take(3) {
            let mut recipes: Vec<_> = std::fs::read_dir(&model_dir)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("recipe"))
                .collect();
            recipes.sort();
            for path in recipes.into_iter().take(5) {
                let src = std::fs::read_to_string(&path).unwrap();
                let parsed = parse_journal(&src).unwrap();
                let pruned = prune_dead_ops(&parsed.entries);
                total_pruned += parsed.entries.len() - pruned.len();

                let orig_doc = MemorySession::execute_entries(&parsed.entries)
                    .unwrap_or_else(|e| panic!("MemorySession failed on {}: {e}", path.display()))
                    .into_document();
                let pruned_doc = MemorySession::execute_entries(&pruned)
                    .unwrap_or_else(|e| {
                        panic!("Pruned MemorySession failed on {}: {e}", path.display())
                    })
                    .into_document();

                assert_eq!(orig_doc.meta().frames.len(), pruned_doc.meta().frames.len());
                for f in 0..orig_doc.meta().frames.len() {
                    assert_eq!(
                        orig_doc.flatten(f),
                        pruned_doc.flatten(f),
                        "pruned DAG diverged at frame {f} in {}",
                        path.display()
                    );
                }
                checked += 1;
            }
        }
        assert!(checked >= 15);
        assert!(
            total_pruned > 0,
            "expected showcase runs to contain dead overwritten ops"
        );
    }

    #[test]
    fn rlvr_rewards_rank_structured_multi_layer_loops_above_collapsed_off_palette_or_static_cheats()
    {
        let cfg = RewardConfig {
            expected_width: Some(32),
            expected_height: Some(32),
            expected_frames: Some(10),
            require_locked_palette: true,
            ..RewardConfig::default()
        };

        // 1. Clean multi-layer looping torch with directional form lighting & periodic particles:
        let good_dsl = r#"
new 32 32 torch
pal set #181425 #5a3921 #b86f50 #e85d04 #faa307 #ffba08 #ffffff
layer add name=flame
draw L0 F0 rect @box 13,17..18,28 color=1 +fill
fx L0 F0 form form=cylinder-v light_dir=top-left ramp=[0,1,2]
fx L0 F0 outline color=0
frame add copy_from=0 copy_layers=[0] count=9
draw L1 F0..9 particles colors=[6,5,4,3] count=6 kind=flame life=7 radius=2 seed=7 size=3 x=15 y=15
"#;
        let good = evaluate_program(good_dsl, &cfg, None);
        assert!(good.valid, "{good:?}");
        assert_eq!(good.r_exec, 1.0);
        assert_eq!(good.metrics.off_palette_pixels, 0);

        // 2. Static duplicate-frame cheat (0 motion across 10 frames):
        let static_cheat = r#"
new 32 32 cheat
pal set #181425 #5a3921 #ffba08
draw L0 F0 rect @box 10,10..20,20 color=2 +fill
frame add copy_from=0 count=9
"#;
        let cheat = evaluate_program(static_cheat, &cfg, None);
        assert!(
            cheat.r_anim < 0.2,
            "static cheat should get near-zero r_anim: {cheat:?}"
        );
        assert!(good.total_reward > cheat.total_reward + 0.25);

        // 3. Off-palette violation:
        let off_pal = r#"
new 32 32 drift
pal set #181425 #ffffff
draw L0 F0 rect #ff00ff @box 8,8..24,24 +fill
frame add copy_from=0 count=9
"#;
        let bad_pal = evaluate_program(off_pal, &cfg, None);
        assert_eq!(bad_pal.r_exec, 0.0);
        assert_eq!(bad_pal.total_reward, 0.0);

        // 4. Inverse-graphics exact reference match gets `r_sem == 1.0`:
        let session = MemorySession::execute_program(good_dsl).unwrap();
        let ref_f0 = session.document().flatten(0);
        let with_ref = evaluate_program(good_dsl, &cfg, Some(&ref_f0));
        assert_eq!(with_ref.r_sem, Some(1.0));
        assert_eq!(with_ref.metrics.silhouette_iou, Some(1.0));
        assert_eq!(with_ref.metrics.mean_oklab_delta, Some(0.0));
    }
}
