//! Tool parameter structs (`Deserialize` + `JsonSchema`) advertised by the
//! `#[tool]` router in `server`.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use atelier_core::document::{
    DitherAxis, DitherPattern, FontMeta, OpSide, PngColorMode, TagDirection, draw_ops, fx_ops,
    operation_schema,
};
use atelier_core::raster::{Blend, SaturationCurve};
use atelier_studio::{
    AlphaMode, AnimAuditMode, AnimationFormat, CheckpointAction, CompareMode, DiffRender,
    DocumentId, DumpMode, ExportOp, FontOp, FrameOp, LayerOp, LookBackground, LookMode, PaletteOp,
    PaletteScheme, ReferenceOp, RegionOp, RescaleMethod, RescaleOp, SeamAxis, SheetMeta,
};

/// One colour as sent: `[r,g,b(,a)]` or `"#rrggbb(aa)"`. Checked when used, so
/// a bad colour is reported as the tool's own error.
#[derive(Deserialize)]
#[serde(transparent)]
pub(crate) struct Colour(pub(crate) Value);

impl JsonSchema for Colour {
    fn schema_name() -> Cow<'static, str> {
        "Colour".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        schemars::json_schema!({
            "type": ["array", "string", "integer"],
            "items": {"type": "integer"}
        })
    }
}

// --- library params --------------------------------------------------------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocNew {
    pub(crate) name: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocRef {
    pub(crate) doc_id: DocumentId,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListDocs {
    /// Keep documents whose opaque id starts with this.
    pub(crate) prefix: Option<String>,
    /// Keep documents whose opaque id or display name contains this substring.
    pub(crate) contains: Option<String>,
    /// Exclusive opaque id returned as `next_cursor` by the previous page.
    pub(crate) cursor: Option<DocumentId>,
    /// Page size (default 50, maximum 100).
    #[schemars(range(min = 1, max = 100))]
    pub(crate) limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ToolHelp {
    pub name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DocApply {
    pub doc_id: Option<DocumentId>,
    #[schemars(length(min = 1, max = 256))]
    pub ops: Vec<Edit>,
    #[serde(default)]
    pub preview: bool,
    /// Return the staged result and discard it before publication.
    #[serde(default)]
    pub dry_run: bool,
    /// Return a pixel grid and optional checks with the edit.
    pub inspect: Option<PassInspection>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PassInspection {
    pub frame: usize,
    pub layer: Option<usize>,
    pub region: Option<[i32; 4]>,
    pub compare: Option<usize>,
    #[serde(default)]
    pub palette: bool,
    pub audit: Option<AnimAuditMode>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub(super) struct Edit {
    pub name: String,
    pub arguments: serde_json::Map<String, Value>,
    pub repeat: Option<Repeat>,
}

const fn default_curve_freq() -> u16 {
    1
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(super) enum MotionCurveKind {
    SineLoop,
    CosineLoop,
    ParabolaBounce,
    TriangleLoop,
    SpringRecoil,
}

impl MotionCurveKind {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::SineLoop => "sine_loop",
            Self::CosineLoop => "cosine_loop",
            Self::ParabolaBounce => "parabola_bounce",
            Self::TriangleLoop => "triangle_loop",
            Self::SpringRecoil => "spring_recoil",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub(super) struct MotionCurve {
    pub kind: MotionCurveKind,
    pub amplitude: f64,
    #[serde(default)]
    pub phase: f64,
    #[serde(default = "default_curve_freq")]
    #[schemars(range(min = 1, max = 64))]
    pub freq: u16,
    #[serde(default)]
    #[schemars(range(max = 4))]
    pub decimals: u8,
}

#[cfg(feature = "motion")]
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub(super) struct MotionTrack {
    /// Sorted [iteration, absolute integer] pairs. The last key loops to the first.
    #[schemars(length(min = 1, max = 256))]
    pub keys: Vec<[i32; 2]>,
    /// Three consecutive key indices in time: launch, midpoint apex, equal-height landing.
    pub gravity: Option<[u16; 3]>,
    /// Let the output lag or overshoot its targets.
    pub spring: Option<atelier_core::keyframes::Spring>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub(super) struct Repeat {
    #[schemars(range(min = 1, max = 256))]
    pub count: u16,
    #[serde(default)]
    pub step: std::collections::BTreeMap<String, i64>,
    #[serde(default)]
    pub values: std::collections::BTreeMap<String, Vec<Value>>,
    #[serde(default)]
    pub curves: std::collections::BTreeMap<String, MotionCurve>,
    #[cfg(feature = "motion")]
    #[serde(default)]
    pub motion: std::collections::BTreeMap<String, MotionTrack>,
}

// --- document params -------------------------------------------------------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocAddTag {
    pub(crate) doc_id: DocumentId,
    pub(crate) name: String,
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) direction: Option<TagDirection>,
}

// --- drawing params --------------------------------------------------------

macro_rules! op_name {
    ($name:ident, $valid:path, $label:literal) => {
        pub(crate) struct $name(String);

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                if $valid().contains(&value.as_str()) {
                    Ok(Self(value))
                } else {
                    Err(serde::de::Error::custom(format!(
                        "unknown {} op '{}' — expected one of: {}",
                        $label,
                        value,
                        $valid().join(" | ")
                    )))
                }
            }
        }
    };
}

op_name!(DrawOpName, draw_ops, "draw");
op_name!(FxOpName, fx_ops, "fx");

#[derive(Deserialize)]
pub(crate) struct CelOperation<Op> {
    pub(crate) doc_id: DocumentId,
    pub(crate) layer: usize,
    pub(crate) frame: usize,
    pub(crate) frame_to: Option<usize>,
    pub(crate) op: Op,
    /// The op's own params, flattened alongside (e.g. for "rect": x0, y0, x1, y1,
    /// color, fill). Registry-backed ops also accept `opacity`, `blend_mode`,
    /// and `erase`.
    #[serde(flatten)]
    pub(crate) params: serde_json::Map<String, serde_json::Value>,
}

pub(crate) type DocDraw = CelOperation<DrawOpName>;
pub(crate) type DocFx = CelOperation<FxOpName>;

fn single_op_tool_schema(generator: &mut SchemaGenerator, side: OpSide) -> Schema {
    let mut schema = operation_schema(side);
    let object = schema
        .as_object_mut()
        .expect("the core operation schema is an object");
    let properties = object
        .get_mut("properties")
        .and_then(Value::as_object_mut)
        .expect("the core operation schema has properties");
    properties.insert(
        "doc_id".into(),
        <DocumentId as JsonSchema>::json_schema(generator).to_value(),
    );
    properties.insert(
        "layer".into(),
        serde_json::json!({"type": "integer", "minimum": 0}),
    );
    properties.insert(
        "frame".into(),
        serde_json::json!({"type": "integer", "minimum": 0}),
    );
    properties.insert(
        "frame_to".into(),
        serde_json::json!({"type": "integer", "minimum": 0}),
    );
    object.insert(
        "required".into(),
        serde_json::json!(["doc_id", "layer", "frame", "op"]),
    );
    schema
}

impl JsonSchema for DocDraw {
    fn schema_name() -> Cow<'static, str> {
        "DocDraw".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        single_op_tool_schema(generator, OpSide::Draw)
    }
}

impl JsonSchema for DocFx {
    fn schema_name() -> Cow<'static, str> {
        "DocFx".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        single_op_tool_schema(generator, OpSide::Fx)
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocExport {
    pub(crate) doc_id: DocumentId,
    /// sheet | anim | font | aseprite.
    pub(crate) op: ExportOp,
    pub(crate) out_path: String,
    /// `sheet`/`anim`: upscale 1..=16 (default 4).
    pub(crate) scale: Option<u32>,
    /// `sheet`: sidecar dialect ("atelier", "standard", or "godot" `.tres`).
    pub(crate) meta: Option<SheetMeta>,
    /// `sheet`: rgba (default) or rgb (requires opaque pixels).
    pub(crate) color_mode: Option<PngColorMode>,
    /// `anim`: gif or apng.
    pub(crate) format: Option<AnimationFormat>,
    /// `anim`: optional animation tag.
    pub(crate) tag: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocFont {
    pub(crate) doc_id: DocumentId,
    /// get | set | clear.
    pub(crate) op: FontOp,
    /// `set`: complete editable glyph mappings and metrics.
    pub(crate) font: Option<FontMeta>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocLayer {
    pub(crate) doc_id: DocumentId,
    /// add (new layer on top) | set (visibility/opacity/blend of layer `index`) |
    /// move | insert | delete | rename | duplicate | merge_down.
    pub(crate) op: LayerOp,
    /// Target layer index (the layer for `set`/`move`/`delete`/…).
    pub(crate) index: Option<usize>,
    /// Destination index for `move`.
    pub(crate) to_index: Option<usize>,
    /// Layer name for `add`/`insert`/`rename`.
    pub(crate) name: Option<String>,
    /// Visibility for `set`.
    pub(crate) visible: Option<bool>,
    pub(crate) opacity: Option<u8>,
    pub(crate) blend: Option<Blend>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocFrame {
    pub(crate) doc_id: DocumentId,
    /// add (append) | duration (set frame timing) | delete | insert | duplicate |
    /// move | game (replace metadata).
    pub(crate) op: FrameOp,
    /// Use with op=game. An empty object removes all game data from the frame.
    pub(crate) game: Option<atelier_core::document::FrameGame>,
    /// Target frame index (for duration/delete/insert/duplicate/move).
    pub(crate) frame: Option<usize>,
    /// For `add`: duplicate this frame's cels into the new frame.
    pub(crate) copy_from: Option<usize>,
    #[schemars(length(max = 64))]
    pub(crate) copy_layers: Option<Vec<usize>>,
    /// For add/duration: consecutive frame count (default 1, max 256).
    #[schemars(range(min = 1, max = 256))]
    pub(crate) count: Option<usize>,
    /// Destination index for `move`.
    pub(crate) to_index: Option<usize>,
    /// Frame duration in ms (for add/insert/duration; default 100).
    pub(crate) duration_ms: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocRegion {
    pub(crate) doc_id: DocumentId,
    /// clear | move.
    pub(crate) op: RegionOp,
    pub(crate) layer: usize,
    pub(crate) frame: usize,
    /// Inclusive source rectangle [x0,y0,x1,y1].
    pub(crate) rect: [i32; 4],
    /// For move, destination offset [dx,dy].
    pub(crate) offset: Option<[i32; 2]>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocRescale {
    pub(crate) doc_id: DocumentId,
    /// up | down.
    pub(crate) op: RescaleOp,
    /// Whole-number factor for both sides; `down` needs both to divide evenly.
    #[schemars(range(min = 2, max = 16))]
    pub(crate) factor: u32,
    /// up: nearest (default) | epx (smooth diagonals; factor 2, 4, 8, 16).
    /// down: majority (default) | nearest | average (blends new colours).
    pub(crate) method: Option<RescaleMethod>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocRefOp {
    pub(crate) doc_id: DocumentId,
    /// set | analyze | compare | diff.
    pub(crate) op: ReferenceOp,
    pub(crate) path: Option<String>,
    pub(crate) frame: Option<usize>,
    pub(crate) target_w: Option<u32>,
    #[schemars(range(min = 2, max = 256))]
    pub(crate) colors: Option<usize>,
    pub(crate) mode: Option<CompareMode>,
    pub(crate) cells: Option<u32>,
    pub(crate) top: Option<usize>,
}

// --- canvas reader params --------------------------------------------------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocDumpRegion {
    pub(crate) doc_id: DocumentId,
    pub(crate) frame: Option<usize>,
    /// Dump this layer's cel; omit to dump the flattened composite.
    pub(crate) layer: Option<usize>,
    /// [x0,y0,x1,y1] document pixels (inclusive). Omit = whole canvas. Area capped at 4096 px.
    pub(crate) region: Option<[i32; 4]>,
    /// "symbol" (A..Z a..z 0..9 per colour, `.`=transparent) or "hex".
    pub(crate) mode: Option<DumpMode>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocSilhouette {
    pub(crate) doc_id: DocumentId,
    pub(crate) frame: Option<usize>,
    pub(crate) layer: Option<usize>,
    /// Minimum alpha counted as opaque (default 1).
    pub(crate) alpha_threshold: Option<u8>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocComponents {
    pub(crate) doc_id: DocumentId,
    pub(crate) frame: Option<usize>,
    pub(crate) layer: Option<usize>,
    /// Pixel adjacency: 4 or 8 (default 8).
    #[schemars(schema_with = "connectivity_schema")]
    pub(crate) connectivity: Option<u8>,
    /// Only components of this exact [r,g,b(,a)] or "#rrggbb(aa)"; omit = any opaque pixel.
    pub(crate) color: Option<Colour>,
    /// Components smaller than this are dropped from the list (default 1).
    #[schemars(range(min = 1))]
    pub(crate) min_area: Option<u32>,
}

fn connectivity_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({"type": "integer", "enum": [4, 8]})
}

// --- animation & tiling feedback params ------------------------------------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocFrameDiff {
    pub(crate) doc_id: DocumentId,
    pub(crate) frame_a: usize,
    pub(crate) frame_b: usize,
    /// Diff this layer's cel; omit for the flattened composite.
    pub(crate) layer: Option<usize>,
    /// [x0,y0,x1,y1] document pixels; omit = whole canvas.
    pub(crate) region: Option<[i32; 4]>,
    /// Add a text grid (`.`unchanged `+`added `-`removed `~`recolored); area capped 4096 px.
    pub(crate) grid: Option<bool>,
    /// "none" or "overlay" (frame_b dimmed with changed pixels flagged).
    pub(crate) render: Option<DiffRender>,
    pub(crate) out_path: Option<String>,
    pub(crate) scale: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocSeamReport {
    pub(crate) doc_id: DocumentId,
    pub(crate) frame: Option<usize>,
    /// Test this layer's cel; omit for the flattened composite.
    pub(crate) layer: Option<usize>,
    /// "both", "horizontal" (left↔right) or "vertical" (top↔bottom).
    pub(crate) axis: Option<SeamAxis>,
    /// Max per-channel delta still counted as a matching edge (default 0).
    pub(crate) threshold: Option<i32>,
    /// Render a PNG with mismatched edge pixels highlighted red; returns its path.
    pub(crate) out_path: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocAnimAudit {
    pub(crate) doc_id: DocumentId,
    /// Audit this tag's loop; omit to audit the whole timeline.
    pub(crate) tag: Option<String>,
    /// Use this layer's cel; omit for the flattened composite.
    pub(crate) layer: Option<usize>,
    /// "seam" (loop wrap diff), "spacing" (per-frame motion evenness),
    /// "arc" (trajectory shape) or "timing" (per-frame durations).
    pub(crate) mode: AnimAuditMode,
    /// [x0,y0,x1,y1] clips spacing/arc to one part (e.g. a swinging arm) so
    /// its motion is measurable over a static body.
    pub(crate) region: Option<[i32; 4]>,
}

// --- analysis and rendering params -----------------------------------------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocLook {
    pub(crate) doc_id: DocumentId,
    pub(crate) frame: Option<usize>,
    pub(crate) scale: Option<u32>,
    pub(crate) region: Option<[i32; 4]>,
    pub(crate) mode: Option<LookMode>,
    pub(crate) bands: Option<u32>,
    pub(crate) grid: Option<bool>,
    pub(crate) coords: Option<bool>,
    pub(crate) onion: Option<bool>,
    pub(crate) max_size: Option<u32>,
    pub(crate) tile: Option<u32>,
    pub(crate) out_path: Option<String>,
    /// checker | dark | white (omit to keep alpha).
    pub(crate) bg: Option<LookBackground>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocCheckpoint {
    pub(crate) doc_id: DocumentId,
    /// save | list | restore | prune.
    pub(crate) action: CheckpointAction,
    /// Optional save label. The studio enforces a 4096-byte UTF-8 limit.
    #[schemars(length(max = 4096))]
    pub(crate) label: Option<String>,
    pub(crate) checkpoint_id: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocCritique {
    pub(crate) doc_id: DocumentId,
    pub(crate) frame: Option<usize>,
    pub(crate) layer: Option<usize>,
    pub(crate) region: Option<[i32; 4]>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocDitherRamp {
    pub(crate) doc_id: DocumentId,
    pub(crate) layer: usize,
    pub(crate) frame: usize,
    /// The ramp to dither across (>= 2 colours), each [r,g,b(,a)] or "#rrggbb(aa)".
    #[schemars(length(min = 2, max = 256))]
    pub(crate) ramp: Vec<Colour>,
    pub(crate) region: Option<[i32; 4]>,
    /// h | v | radial.
    pub(crate) axis: Option<DitherAxis>,
    /// bayer2 | bayer4 | bayer8 | checker | ign.
    pub(crate) pattern: Option<DitherPattern>,
    pub(crate) only_existing: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocContactSheet {
    pub(crate) doc_id: DocumentId,
    pub(crate) scale: Option<u32>,
    pub(crate) cols: Option<usize>,
    /// Ghost each cell's PREVIOUS frame under it at 35% alpha — per-pair
    /// onion skinning, the closest a still image gets to showing motion.
    pub(crate) onion: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocPalette {
    /// generate (default) | set | snap | swap | report.
    pub(crate) op: Option<PaletteOp>,
    pub(crate) base: Option<Colour>,
    pub(crate) scheme: Option<PaletteScheme>,
    #[schemars(range(min = 1, max = 256))]
    pub(crate) count: Option<usize>,
    pub(crate) value_lo: Option<f32>,
    pub(crate) value_hi: Option<f32>,
    pub(crate) hue_shift: Option<f32>,
    pub(crate) sat_curve: Option<SaturationCurve>,
    pub(crate) anchor_midtone: Option<bool>,
    pub(crate) set_doc: Option<DocumentId>,
    pub(crate) doc_id: Option<DocumentId>,
    pub(crate) layer: Option<usize>,
    pub(crate) frame: Option<usize>,
    pub(crate) region: Option<[i32; 4]>,
    #[schemars(length(max = 256))]
    pub(crate) colors: Option<Vec<Colour>>,
    #[schemars(length(min = 1, max = 256))]
    pub(crate) from: Option<Vec<Colour>>,
    #[schemars(length(min = 1, max = 256))]
    pub(crate) to: Option<Vec<Colour>>,
    pub(crate) dupe_threshold: Option<i32>,
    #[schemars(length(min = 1, max = 256))]
    pub(crate) palette: Option<Vec<Colour>>,
    pub(crate) alpha: Option<AlphaMode>,
    pub(crate) cutoff: Option<u8>,
    pub(crate) bg: Option<Colour>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocPaintGrid {
    pub(crate) doc_id: DocumentId,
    pub(crate) layer: usize,
    pub(crate) frame: usize,
    /// Inclusive last frame; the same grid is painted on each.
    pub(crate) frame_to: Option<usize>,
    /// Top-left of the grid (default 0,0). Crop rows to the painted pixels.
    pub(crate) x: Option<i32>,
    pub(crate) y: Option<i32>,
    /// Single-character keys -> [r,g,b(,a)] or "#rrggbb" colour OR an integer
    /// palette index (palette-true by construction). '.' and ' ' are reserved.
    pub(crate) legend: serde_json::Map<String, Value>,
    /// One string per pixel row, e.g. ["..kk..", ".koook."].
    pub(crate) rows: Vec<String>,
    /// true: '.' and ' ' clear inside the grid's rectangle. Default false.
    pub(crate) replace: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_tool_params_reject_removed_or_misspelled_fields() {
        let id = "550e8400-e29b-41d4-a716-446655440000";
        assert!(
            serde_json::from_value::<DocNew>(serde_json::json!({
                "name": "x",
                "width": 8,
                "height": 8,
                "doc_id": "old"
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<DocPalette>(serde_json::json!({
                "op": "set",
                "doc_id": id,
                "colors": [[0, 0, 0]],
                "ids": ["old"]
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<DocExport>(serde_json::json!({
                "doc_id": id,
                "op": "sheet",
                "out_path": "x.png",
                "params": {}
            }))
            .is_err()
        );
    }

    #[test]
    fn closed_control_values_and_document_ids_are_typed() {
        let id = "550e8400-e29b-41d4-a716-446655440000";
        assert!(
            serde_json::from_value::<DocLayer>(serde_json::json!({
                "doc_id": id,
                "op": "add",
                "blend": "multiply"
            }))
            .is_ok()
        );
        for bad in [
            serde_json::json!({"doc_id": id, "op": "append"}),
            serde_json::json!({"doc_id": id, "op": "add", "blend": "source-over"}),
            serde_json::json!({"doc_id": "hero", "op": "add"}),
        ] {
            assert!(
                serde_json::from_value::<DocLayer>(bad).is_err(),
                "accepted a non-contract control value"
            );
        }
        let draw = serde_json::from_value::<DocDraw>(serde_json::json!({
            "doc_id": id,
            "layer": 0,
            "frame": 0,
            "frame_to": 2,
            "op": "rect",
            "x0": 0
        }))
        .unwrap();
        assert_eq!(draw.frame_to, Some(2));
        assert!(!draw.params.contains_key("frame_to"));
        assert!(
            serde_json::from_value::<DocDraw>(serde_json::json!({
                "doc_id": id,
                "layer": 0,
                "frame": 0,
                "op": "box_iso"
            }))
            .is_err(),
            "accepted a removed draw op"
        );
        assert!(
            serde_json::from_value::<DocFx>(serde_json::json!({
                "doc_id": id,
                "layer": 0,
                "frame": 0,
                "op": "glow"
            }))
            .is_err(),
            "accepted the removed glow operation through doc_fx"
        );
        // Undocumented aliases are not compatibility APIs.
        for alias in ["grayscale", "saturation"] {
            assert!(
                serde_json::from_value::<DocLook>(serde_json::json!({
                    "doc_id": id,
                    "mode": alias
                }))
                .is_err()
            );
        }
        // A region is exactly four coordinates in both deserialization and schema.
        assert!(
            serde_json::from_value::<DocLook>(serde_json::json!({
                "doc_id": id,
                "region": [0, 0, 1]
            }))
            .is_err()
        );
    }

    #[test]
    fn schemas_advertise_closed_values_instead_of_free_strings() {
        let layer = schemars::schema_for!(DocLayer);
        let layer = layer.as_value();
        assert_eq!(
            layer["properties"]["op"]["enum"],
            serde_json::json!([
                "add",
                "set",
                "move",
                "insert",
                "delete",
                "rename",
                "duplicate",
                "merge_down"
            ])
        );
        assert_eq!(layer["properties"]["doc_id"]["type"], "string");
        assert_eq!(layer["properties"]["doc_id"]["type"], "string");
        assert!(layer["$defs"].get("DocumentId").is_none());

        let draw = schemars::schema_for!(DocDraw);
        let draw = draw.as_value();
        assert_eq!(draw["additionalProperties"], false);
        assert_eq!(draw["properties"]["doc_id"]["type"], "string");
        assert_eq!(draw["properties"]["doc_id"]["type"], "string");
        assert_eq!(draw["properties"]["frame_to"]["minimum"], 0);
        assert!(
            !draw["required"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!("frame_to"))
        );
        assert_eq!(parameter_schema(draw, "color")["$ref"], "#/$defs/c");
        assert_eq!(parameter_schema(draw, "opacity")["maximum"], 255);
        for op in draw_ops() {
            assert!(
                op_branch(draw, op).is_some(),
                "missing draw schema for {op}"
            );
        }
        let rect = op_branch(draw, "rect").unwrap();
        assert_eq!(
            rect["required"],
            serde_json::json!(["x0", "y0", "x1", "y1", "color"])
        );
        assert_eq!(draw["properties"]["octaves"]["minimum"], 1);
        assert_eq!(
            draw["properties"]["octaves"]["maximum"],
            atelier_core::document::MAX_NOISE_OCTAVES
        );

        let fx = schemars::schema_for!(DocFx);
        let fx = fx.as_value();
        assert_eq!(fx["properties"]["frame_to"]["minimum"], 0);
        for op in fx_ops() {
            assert!(op_branch(fx, op).is_some(), "missing fx schema for {op}");
        }
        assert_eq!(fx["properties"]["max_colors"]["minimum"], 1);
        assert_eq!(
            fx["properties"]["max_colors"]["maximum"],
            atelier_core::document::MAX_QUANTIZE_COLORS
        );

        let checkpoint = schemars::schema_for!(DocCheckpoint);
        let checkpoint = checkpoint.as_value();
        assert_eq!(checkpoint["properties"]["label"]["maxLength"], 4096);

        let frame = schemars::schema_for!(DocFrame);
        let frame = frame.as_value();
        assert_eq!(frame["properties"]["count"]["minimum"], 1);
        assert_eq!(frame["properties"]["count"]["maximum"], 256);
    }

    fn op_branch<'a>(schema: &'a Value, op: &str) -> Option<&'a Value> {
        schema["oneOf"].as_array()?.iter().find(|branch| {
            let selector = &branch["properties"]["op"];
            selector["const"].as_str() == Some(op)
                || selector["enum"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name.as_str() == Some(op)))
        })
    }

    fn parameter_schema<'a>(schema: &'a Value, key: &str) -> &'a Value {
        schema["properties"]
            .get(key)
            .unwrap_or_else(|| panic!("schema is missing typed parameter {key}"))
    }
}
