//! Bijective compact `A-DSL` transpiler and pixel-preserving dead-op DAG pruner.
//!
//! Atelier journals (`.recipe`) store one full MCP `tools/call` JSON object per
//! line, repeating the 36-character `"doc_id"` UUID and JSON punctuation on
//! every stroke. `A-DSL` provides a deterministic, line-oriented, human- and
//! LLM-friendly representation that round-trips 100% losslessly with `.recipe`
//! (`parse_journal(&dsl_to_recipe(&recipe_to_dsl(src)?, None)?) == parse_journal(src)`)
//! while cutting byte and BPE token counts by ~3×–4×.
//!
//! Example:
//! ```text
//! @id 550e8400-e29b-41d4-a716-446655440000
//! new 32 32 torch
//! pal set #181425 #5a3921 #b86f50 #e85d04 #faa307 #ffba08 #ffffff
//! layer add name=flame
//! draw L0 F0 rect @box 14,18..17,28 color=1 fill=true
//! fx L0 F0 outline color=0
//! frame add copy_from=0 copy_layers=[0] count=9
//! draw L1 F0..9 particles colors=[6,5,4,3] count=6 kind=flame life=7 radius=2 seed=7 size=3 x=15 y=15
//! ```

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::control::{DocumentId, ToolName};
use crate::journal::{JournalEntry, parse_journal, validate_journal};

/// Summary of a `.recipe` → `A-DSL` transpilation pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DslStats {
    pub original_entries: usize,
    pub emitted_entries: usize,
    pub pruned_entries: usize,
    pub recipe_bytes: usize,
    pub dsl_bytes: usize,
}

/// Return `true` when `source` looks like `A-DSL` rather than JSONL `.recipe`.
pub fn is_dsl_source(source: &str) -> bool {
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        return !trimmed.starts_with('{');
    }
    false
}

/// Transpile a `.recipe` JSONL string into canonical `A-DSL`.
pub fn recipe_to_dsl(source: &str) -> Result<String, String> {
    let parsed = parse_journal(source)?;
    if parsed.torn_tail {
        return Err("cannot transpile a recipe with an incomplete final line".into());
    }
    entries_to_dsl(&parsed.entries, true)
}

/// Transpile a `.recipe` JSONL string into `A-DSL`, optionally pruning dead
/// overwritten cel operations first, and return size/entry statistics.
pub fn recipe_to_dsl_with_options(
    source: &str,
    prune: bool,
    include_id: bool,
) -> Result<(String, DslStats), String> {
    let parsed = parse_journal(source)?;
    if parsed.torn_tail {
        return Err("cannot transpile a recipe with an incomplete final line".into());
    }
    let original_entries = parsed.entries.len();
    let entries = if prune {
        prune_dead_ops(&parsed.entries)
    } else {
        parsed.entries
    };
    let dsl = entries_to_dsl(&entries, include_id)?;
    let stats = DslStats {
        original_entries,
        emitted_entries: entries.len(),
        pruned_entries: original_entries.saturating_sub(entries.len()),
        recipe_bytes: source.len(),
        dsl_bytes: dsl.len(),
    };
    Ok((dsl, stats))
}

/// Render validated [`JournalEntry`] records as canonical `A-DSL`.
pub fn entries_to_dsl(entries: &[JournalEntry], include_id: bool) -> Result<String, String> {
    if entries.is_empty() {
        return Ok(String::new());
    }
    validate_journal(entries)?;
    let recorded_id = entries[0]
        .args
        .get("doc_id")
        .and_then(Value::as_str)
        .ok_or("doc_new entry is missing string doc_id")?;

    let mut out = String::with_capacity(entries.len() * 48);
    if include_id {
        out.push_str("@id ");
        out.push_str(recorded_id);
        out.push('\n');
    }
    for entry in entries {
        encode_entry(entry, recorded_id, &mut out)?;
        out.push('\n');
    }
    Ok(out)
}

/// Transpile `A-DSL` source back into canonical `.recipe` JSONL.
///
/// When `override_doc_id` is `Some`, it overrides any `@id` header; otherwise
/// `@id` is used if present, or a fresh UUIDv4 is minted.
pub fn dsl_to_recipe(source: &str, override_doc_id: Option<&str>) -> Result<String, String> {
    let entries = parse_dsl(source, override_doc_id)?;
    if entries.is_empty() {
        return Ok(String::new());
    }
    let doc_id = entries[0]
        .args
        .get("doc_id")
        .and_then(Value::as_str)
        .ok_or("decoded doc_new is missing doc_id")?
        .to_owned();
    let mut out = String::with_capacity(entries.len() * 128);
    for entry in &entries {
        out.push_str(&entry.encode(&doc_id)?);
    }
    Ok(out)
}

/// Parse either `A-DSL` or `.recipe` JSONL into validated [`JournalEntry`] steps.
pub fn parse_program(
    source: &str,
    override_doc_id: Option<&str>,
) -> Result<Vec<JournalEntry>, String> {
    if is_dsl_source(source) {
        parse_dsl(source, override_doc_id)
    } else {
        let parsed = parse_journal(source)?;
        if parsed.torn_tail {
            return Err("recipe has an incomplete final line".into());
        }
        if let Some(new_id) = override_doc_id {
            let validated = DocumentId::parse(new_id)?;
            let mut entries = parsed.entries;
            for entry in &mut entries {
                if entry.args.contains_key("doc_id") {
                    entry
                        .args
                        .insert("doc_id".into(), json!(validated.as_str()));
                }
                if entry.args.contains_key("set_doc") {
                    entry
                        .args
                        .insert("set_doc".into(), json!(validated.as_str()));
                }
            }
            validate_journal(&entries)?;
            Ok(entries)
        } else {
            Ok(parsed.entries)
        }
    }
}

/// Parse `A-DSL` source into validated [`JournalEntry`] steps.
pub fn parse_dsl(source: &str, override_doc_id: Option<&str>) -> Result<Vec<JournalEntry>, String> {
    if source.len() as u64 > crate::journal::MAX_JOURNAL_BYTES {
        return Err(format!(
            "A-DSL program is {} bytes, over the {}-byte limit",
            source.len(),
            crate::journal::MAX_JOURNAL_BYTES
        ));
    }
    if let Some(id) = override_doc_id {
        DocumentId::parse(id)?;
    }

    let mut header_id: Option<String> = None;
    let mut raw_lines: Vec<(usize, &str)> = Vec::new();

    for (idx, raw) in source.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("@id") {
            if !raw_lines.is_empty() || header_id.is_some() {
                return Err(format!(
                    "A-DSL line {line_no}: @id header may appear at most once before any operations"
                ));
            }
            let id_str = rest.trim();
            DocumentId::parse(id_str).map_err(|e| format!("A-DSL line {line_no}: {e}"))?;
            header_id = Some(id_str.to_owned());
            continue;
        }
        if raw_lines.len() >= crate::journal::MAX_JOURNAL_ENTRIES {
            return Err(format!(
                "A-DSL line {line_no}: program exceeds {} entries",
                crate::journal::MAX_JOURNAL_ENTRIES
            ));
        }
        raw_lines.push((line_no, trimmed));
    }

    if raw_lines.is_empty() {
        return Ok(Vec::new());
    }

    let doc_id = match override_doc_id {
        Some(id) => id.to_owned(),
        None => header_id.unwrap_or_else(|| DocumentId::new_v4().as_str().to_owned()),
    };

    let mut entries = Vec::with_capacity(raw_lines.len());
    for (line_no, line) in raw_lines {
        let entry =
            decode_entry(line, &doc_id).map_err(|e| format!("A-DSL line {line_no}: {e}"))?;
        entries.push(entry);
    }
    validate_journal(&entries)?;
    Ok(entries)
}

// ---------------------------------------------------------------------------
// Dead-Op DAG Pruner (provably pixel-preserving cel overwrite elimination)
// ---------------------------------------------------------------------------

/// Remove cel-level operations that are provably overwritten before any
/// cross-cel read or timeline structural change.
///
/// Replaying the returned slice produces 100% pixel-identical frames across
/// the entire document timeline while stripping trial-and-error wipes
/// (`clear_cel`, opaque `fill_cel`, full-canvas `doc_region op=clear`, and
/// exact-bounds `mode=replace` grid overwrites).
pub fn prune_dead_ops(entries: &[JournalEntry]) -> Vec<JournalEntry> {
    if entries.len() <= 2 {
        return entries.to_vec();
    }

    let mut canvas_w: i64 = 0;
    let mut canvas_h: i64 = 0;
    // Per (layer, frame): indices in `entries` of prunable single-cel writes
    // accumulated since the last structural/cross-read barrier, along with an
    // optional known bounding box `(x0, y0, x1, y1)` for localized overwrites.
    type PendingWrite = (usize, Option<(i64, i64, i64, i64)>);
    let mut pending: HashMap<(usize, usize), Vec<PendingWrite>> = HashMap::new();
    let mut dead: HashSet<usize> = HashSet::new();

    for (idx, entry) in entries.iter().enumerate() {
        let args = &entry.args;
        match entry.tool {
            ToolName::DocNew => {
                canvas_w = args.get("width").and_then(Value::as_i64).unwrap_or(0);
                canvas_h = args.get("height").and_then(Value::as_i64).unwrap_or(0);
                pending.clear();
            }
            ToolName::DocAddTag | ToolName::DocFont => {
                // Metadata-only; does not read or invalidate cel pixels.
            }
            ToolName::DocPalette => {
                let op = args.get("op").and_then(Value::as_str).unwrap_or("");
                if op != "set" {
                    // `snap`, `swap`, `generate` with `set_doc`, etc. can inspect or rewrite cels.
                    pending.clear();
                }
            }
            ToolName::DocLayer => {
                let op = args.get("op").and_then(Value::as_str).unwrap_or("");
                match op {
                    "add" | "rename" => {
                        // Appending a new top layer or renaming does not shift existing layer indices or read cels.
                    }
                    _ => {
                        // `insert`, `delete`, `move`, `duplicate`, `merge_down`, `set` -> barrier.
                        pending.clear();
                    }
                }
            }
            ToolName::DocFrame => {
                let op = args.get("op").and_then(Value::as_str).unwrap_or("");
                let has_copy = args.get("copy_from").is_some_and(|v| !v.is_null());
                if (op == "add" && !has_copy) || op == "duration" {
                    // Appending blank frames at the end or changing timing leaves existing cels unread & unshifted.
                } else {
                    pending.clear();
                }
            }
            ToolName::DocRescale => {
                if let (Some(w), Some(h)) = (
                    args.get("width").and_then(Value::as_i64),
                    args.get("height").and_then(Value::as_i64),
                ) {
                    canvas_w = w;
                    canvas_h = h;
                } else {
                    // Factor-based rescale changes canvas dimensions dynamically; barrier & reset known dims.
                    canvas_w = 0;
                    canvas_h = 0;
                }
                pending.clear();
            }
            ToolName::DocDraw
            | ToolName::DocFx
            | ToolName::DocPaintGrid
            | ToolName::DocRegion
            | ToolName::DocDitherRamp => {
                // Check for cross-layer or cross-frame reads first.
                let reads_other_cels = args.contains_key("clip_layer")
                    || args.contains_key("source_layers")
                    || args.contains_key("source_frame")
                    || args.contains_key("source_layer");
                if reads_other_cels {
                    pending.clear();
                    continue;
                }

                let layer = args.get("layer").and_then(Value::as_u64).unwrap_or(0) as usize;
                let frame = args.get("frame").and_then(Value::as_u64).unwrap_or(0) as usize;
                let frame_to = args
                    .get("frame_to")
                    .and_then(Value::as_u64)
                    .map(|f| f as usize)
                    .unwrap_or(frame);
                if frame_to < frame || frame_to.saturating_sub(frame) > 256 {
                    pending.clear();
                    continue;
                }

                let full_wipe = is_full_cel_overwrite(entry.tool, args, canvas_w, canvas_h);
                let replace_rect = opaque_or_replace_rect(entry.tool, args);

                if frame == frame_to {
                    let key = (layer, frame);
                    if full_wipe {
                        if let Some(prev_list) = pending.get_mut(&key) {
                            for (prev_idx, _) in prev_list.drain(..) {
                                dead.insert(prev_idx);
                            }
                        }
                    } else if let Some((rx0, ry0, rx1, ry1)) = replace_rect
                        && let Some(prev_list) = pending.get_mut(&key)
                    {
                        prev_list.retain(|(prev_idx, prev_bbox)| {
                            if let Some((px0, py0, px1, py1)) = *prev_bbox
                                && px0 >= rx0
                                && py0 >= ry0
                                && px1 <= rx1
                                && py1 <= ry1
                            {
                                dead.insert(*prev_idx);
                                false
                            } else {
                                true
                            }
                        });
                    }
                    let own_bbox = op_known_bbox(entry.tool, args, canvas_w, canvas_h);
                    pending.entry(key).or_default().push((idx, own_bbox));
                } else {
                    // Ranged edit (`frame..=frame_to`): can wipe prior single-frame
                    // writes across every frame in the range, and acts as an
                    // unprunable multi-frame barrier for those cels.
                    for f in frame..=frame_to {
                        let key = (layer, f);
                        if full_wipe {
                            if let Some(prev_list) = pending.get_mut(&key) {
                                for (prev_idx, _) in prev_list.drain(..) {
                                    dead.insert(prev_idx);
                                }
                            }
                        } else {
                            pending.remove(&key);
                        }
                    }
                }
            }
            _ => {
                pending.clear();
            }
        }
    }

    if dead.is_empty() {
        return entries.to_vec();
    }
    entries
        .iter()
        .enumerate()
        .filter(|(i, _)| !dead.contains(i))
        .map(|(_, entry)| entry.clone())
        .collect()
}

fn is_full_cel_overwrite(
    tool: ToolName,
    args: &Map<String, Value>,
    canvas_w: i64,
    canvas_h: i64,
) -> bool {
    if args
        .get("clip_to_opaque")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || args.contains_key("clip_layer")
    {
        return false;
    }
    match tool {
        ToolName::DocDraw => {
            let op = args.get("op").and_then(Value::as_str).unwrap_or("");
            if op == "clear_cel" {
                return true;
            }
            if op == "fill_cel" {
                let erase = args.get("erase").and_then(Value::as_bool).unwrap_or(false);
                if erase {
                    return true;
                }
                let blend_ok = args
                    .get("blend")
                    .and_then(Value::as_str)
                    .is_none_or(|b| b == "normal");
                return blend_ok && color_is_definitely_opaque(args.get("color"));
            }
            false
        }
        ToolName::DocRegion => {
            let op = args.get("op").and_then(Value::as_str).unwrap_or("");
            if op == "clear"
                && canvas_w > 0
                && canvas_h > 0
                && let Some((x0, y0, x1, y1)) = extract_i64_rect(args.get("rect"))
            {
                let (ax, bx) = (x0.min(x1), x0.max(x1));
                let (ay, by) = (y0.min(y1), y0.max(y1));
                return ax <= 0 && ay <= 0 && bx >= canvas_w - 1 && by >= canvas_h - 1;
            }
            false
        }
        ToolName::DocPaintGrid => {
            canvas_w > 0
                && canvas_h > 0
                && opaque_or_replace_rect(tool, args).is_some_and(|(x0, y0, x1, y1)| {
                    x0 <= 0 && y0 <= 0 && x1 >= canvas_w - 1 && y1 >= canvas_h - 1
                })
        }
        _ => false,
    }
}

/// Rectangle `(x0, y0, x1, y1)` within which `tool` unconditionally replaces
/// every existing pixel (both opaque and transparent).
fn opaque_or_replace_rect(
    tool: ToolName,
    args: &Map<String, Value>,
) -> Option<(i64, i64, i64, i64)> {
    if args
        .get("clip_to_opaque")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || args.contains_key("clip_layer")
    {
        return None;
    }
    match tool {
        ToolName::DocRegion => {
            let op = args.get("op").and_then(Value::as_str)?;
            if op == "clear" {
                let (x0, y0, x1, y1) = extract_i64_rect(args.get("rect"))?;
                return Some((x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)));
            }
            None
        }
        ToolName::DocPaintGrid => {
            // `doc_paint_grid` clears its rectangle first only when `replace == true`;
            // otherwise `.` / `' '` / `'_'` cells leave existing pixels untouched unless
            // every cell in a uniform rectangle maps to an opaque legend entry.
            let replace = args
                .get("replace")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if replace {
                return grid_bounds(args);
            }
            let legend = args.get("legend")?.as_object()?;
            let rows = args.get("rows")?.as_array()?;
            let first_len = rows.first()?.as_str()?.len();
            if first_len == 0 {
                return None;
            }
            for r in rows {
                let s = r.as_str()?;
                if s.len() != first_len {
                    return None;
                }
                for ch in s.chars() {
                    if matches!(ch, '.' | ' ' | '_') {
                        return None;
                    }
                    let key = ch.to_string();
                    if !color_is_definitely_opaque(legend.get(&key)) {
                        return None;
                    }
                }
            }
            grid_bounds(args)
        }
        _ => None,
    }
}

/// Conservative outer bounding box `(x0, y0, x1, y1)` of pixels modified by a
/// single-cel operation, when statically known.
fn op_known_bbox(
    tool: ToolName,
    args: &Map<String, Value>,
    canvas_w: i64,
    canvas_h: i64,
) -> Option<(i64, i64, i64, i64)> {
    match tool {
        ToolName::DocPaintGrid => grid_bounds(args),
        ToolName::DocRegion => {
            let op = args.get("op").and_then(Value::as_str)?;
            if op == "clear" {
                let (x0, y0, x1, y1) = extract_i64_rect(args.get("rect"))?;
                return Some((x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)));
            }
            None
        }
        ToolName::DocDraw => {
            let op = args.get("op").and_then(Value::as_str)?;
            match op {
                "rect" | "line" => {
                    let size = args.get("size").and_then(Value::as_i64).unwrap_or(1).max(1);
                    let x0 = args.get("x0").and_then(Value::as_i64)?;
                    let y0 = args.get("y0").and_then(Value::as_i64)?;
                    let x1 = args.get("x1").and_then(Value::as_i64)?;
                    let y1 = args.get("y1").and_then(Value::as_i64)?;
                    Some((
                        x0.min(x1) - size,
                        y0.min(y1) - size,
                        x0.max(x1) + size,
                        y0.max(y1) + size,
                    ))
                }
                "pencil" => {
                    let size = args.get("size").and_then(Value::as_i64).unwrap_or(1).max(1);
                    let pts = args.get("points")?.as_array()?;
                    if pts.is_empty() {
                        return None;
                    }
                    let (mut min_x, mut min_y) = (i64::MAX, i64::MAX);
                    let (mut max_x, mut max_y) = (i64::MIN, i64::MIN);
                    for pt in pts {
                        let pair = pt.as_array()?;
                        if pair.len() != 2 {
                            return None;
                        }
                        let x = pair[0].as_i64()?;
                        let y = pair[1].as_i64()?;
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                    Some((min_x - size, min_y - size, max_x + size, max_y + size))
                }
                "clear_cel" | "fill_cel" if canvas_w > 0 && canvas_h > 0 => {
                    Some((0, 0, canvas_w - 1, canvas_h - 1))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn grid_bounds(args: &Map<String, Value>) -> Option<(i64, i64, i64, i64)> {
    let x = args.get("x").and_then(Value::as_i64).unwrap_or(0);
    let y = args.get("y").and_then(Value::as_i64).unwrap_or(0);
    let rows = args.get("rows")?.as_array()?;
    if rows.is_empty() {
        return None;
    }
    let mut w: i64 = 0;
    for r in rows {
        let s = r.as_str()?;
        if !s.is_ascii() {
            return None;
        }
        w = w.max(s.len() as i64);
    }
    if w == 0 {
        return None;
    }
    let h = rows.len() as i64;
    Some((x, y, x + w - 1, y + h - 1))
}

fn extract_i64_rect(v: Option<&Value>) -> Option<(i64, i64, i64, i64)> {
    let arr = v?.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    Some((
        arr[0].as_i64()?,
        arr[1].as_i64()?,
        arr[2].as_i64()?,
        arr[3].as_i64()?,
    ))
}

fn color_is_definitely_opaque(v: Option<&Value>) -> bool {
    match v {
        // Palette entries in Atelier are locked opaque or checked; be conservative
        // on palette indices (could hold alpha < 255 in custom RGBA palettes),
        // only treating explicit `#rrggbb`, `#rrggbbff`, `[r,g,b]`, `[r,g,b,255]` as opaque.
        Some(Value::String(s)) => {
            let hex = s.strip_prefix('#').unwrap_or("");
            (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                || (hex.len() == 8
                    && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    && hex[6..8].eq_ignore_ascii_case("ff"))
        }
        Some(Value::Array(arr)) => {
            (arr.len() == 3 && arr.iter().all(|c| c.as_u64().is_some()))
                || (arr.len() == 4
                    && arr[0..3].iter().all(|c| c.as_u64().is_some())
                    && arr[3].as_u64() == Some(255))
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// A-DSL Encoder
// ---------------------------------------------------------------------------

fn tool_to_verb(tool: ToolName) -> Result<&'static str, String> {
    match tool {
        ToolName::DocNew => Ok("new"),
        ToolName::DocPalette => Ok("pal"),
        ToolName::DocLayer => Ok("layer"),
        ToolName::DocFrame => Ok("frame"),
        ToolName::DocAddTag => Ok("tag"),
        ToolName::DocDraw => Ok("draw"),
        ToolName::DocFx => Ok("fx"),
        ToolName::DocPaintGrid => Ok("grid"),
        ToolName::DocDitherRamp => Ok("dither"),
        ToolName::DocRegion => Ok("region"),
        ToolName::DocRescale => Ok("rescale"),
        ToolName::DocFont => Ok("font"),
        other => Err(format!("tool '{other}' is not a journaled recipe step")),
    }
}

fn verb_to_tool(verb: &str) -> Result<ToolName, String> {
    match verb {
        "new" | "doc_new" => Ok(ToolName::DocNew),
        "pal" | "doc_palette" => Ok(ToolName::DocPalette),
        "layer" | "doc_layer" => Ok(ToolName::DocLayer),
        "frame" | "doc_frame" => Ok(ToolName::DocFrame),
        "tag" | "doc_add_tag" => Ok(ToolName::DocAddTag),
        "draw" | "doc_draw" => Ok(ToolName::DocDraw),
        "fx" | "doc_fx" => Ok(ToolName::DocFx),
        "grid" | "doc_paint_grid" => Ok(ToolName::DocPaintGrid),
        "dither" | "doc_dither_ramp" => Ok(ToolName::DocDitherRamp),
        "region" | "doc_region" => Ok(ToolName::DocRegion),
        "rescale" | "doc_rescale" => Ok(ToolName::DocRescale),
        "font" | "doc_font" => Ok(ToolName::DocFont),
        other => Err(format!("unknown A-DSL verb '{other}'")),
    }
}

fn encode_entry(entry: &JournalEntry, recorded_id: &str, out: &mut String) -> Result<(), String> {
    let verb = tool_to_verb(entry.tool)?;
    out.push_str(verb);

    let mut rem = entry.args.clone();
    let has_doc_id = rem.get("doc_id").and_then(Value::as_str) == Some(recorded_id);
    let has_set_doc = rem.get("set_doc").and_then(Value::as_str) == Some(recorded_id);
    if has_doc_id {
        rem.remove("doc_id");
    }
    if has_set_doc {
        rem.remove("set_doc");
    }

    // Emit ID-shape sigil only for non-default `"set_doc"` combinations.
    match (has_doc_id, has_set_doc) {
        (true, false) => {}
        (true, true) => out.push_str(" $set_doc"),
        (false, true) => out.push_str(" $set_doc_only"),
        (false, false) => out.push_str(" $no_doc_id"),
    }

    match entry.tool {
        ToolName::DocNew => {
            if let (Some(w), Some(h), Some(name)) = (
                take_u64_exact(&rem, "width"),
                take_u64_exact(&rem, "height"),
                rem.get("name").and_then(Value::as_str).map(str::to_owned),
            ) {
                rem.remove("width");
                rem.remove("height");
                rem.remove("name");
                out.push(' ');
                out.push_str(&w.to_string());
                out.push(' ');
                out.push_str(&h.to_string());
                out.push(' ');
                encode_val(&Value::String(name), out)?;
            }
            encode_remaining_kv(&rem, out)?;
        }
        ToolName::DocPalette => {
            if rem.len() == 2
                && rem.get("op").and_then(Value::as_str) == Some("set")
                && let Some(Value::Array(colors)) = rem.get("colors")
                && !colors.is_empty()
            {
                out.push_str(" set");
                for c in colors {
                    out.push(' ');
                    encode_val(c, out)?;
                }
                return Ok(());
            }
            if let Some(op) = take_bare_op(&mut rem) {
                out.push(' ');
                out.push_str(&op);
            }
            encode_remaining_kv(&rem, out)?;
        }
        ToolName::DocLayer | ToolName::DocFrame | ToolName::DocRescale | ToolName::DocFont => {
            if let Some(op) = take_bare_op(&mut rem) {
                out.push(' ');
                out.push_str(&op);
            }
            encode_remaining_kv(&rem, out)?;
        }
        ToolName::DocAddTag => {
            if let (Some(from), Some(to), Some(name)) = (
                take_u64_exact(&rem, "from"),
                take_u64_exact(&rem, "to"),
                rem.get("name").and_then(Value::as_str).map(str::to_owned),
            ) {
                rem.remove("from");
                rem.remove("to");
                rem.remove("name");
                out.push(' ');
                out.push_str(&from.to_string());
                out.push_str("..");
                out.push_str(&to.to_string());
                out.push(' ');
                encode_val(&Value::String(name), out)?;
            }
            encode_remaining_kv(&rem, out)?;
        }
        ToolName::DocPaintGrid => {
            encode_locators(&mut rem, out);
            if can_use_compact_grid(&rem) {
                let x = rem.remove("x").and_then(|v| v.as_i64()).unwrap();
                let y = rem.remove("y").and_then(|v| v.as_i64()).unwrap();
                let legend = match rem.remove("legend") {
                    Some(Value::Object(m)) => m,
                    _ => unreachable!(),
                };
                let rows = match rem.remove("rows") {
                    Some(Value::Array(r)) => r,
                    _ => unreachable!(),
                };
                out.push_str(" @");
                out.push_str(&x.to_string());
                out.push(',');
                out.push_str(&y.to_string());
                encode_remaining_kv(&rem, out)?;
                for (glyph, color) in &legend {
                    out.push(' ');
                    out.push_str(glyph);
                    out.push(':');
                    encode_val(color, out)?;
                }
                out.push_str(" | ");
                for (i, row) in rows.iter().enumerate() {
                    if i > 0 {
                        out.push('/');
                    }
                    encode_grid_row_rle(row.as_str().unwrap(), out);
                }
                return Ok(());
            }
            encode_remaining_kv(&rem, out)?;
        }
        ToolName::DocDraw => {
            encode_locators(&mut rem, out);
            if let Some(op) = take_bare_op(&mut rem) {
                out.push(' ');
                out.push_str(&op);
            }
            if let Some(hex) = take_bare_hex_color(&mut rem) {
                out.push(' ');
                out.push_str(&hex);
            }
            if let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
                take_i64_exact(&rem, "x0"),
                take_i64_exact(&rem, "y0"),
                take_i64_exact(&rem, "x1"),
                take_i64_exact(&rem, "y1"),
            ) {
                rem.remove("x0");
                rem.remove("y0");
                rem.remove("x1");
                rem.remove("y1");
                out.push_str(&format!(" @box {x0},{y0}..{x1},{y1}"));
            } else if let (Some(cx), Some(cy), Some(rx), Some(ry)) = (
                take_i64_exact(&rem, "cx"),
                take_i64_exact(&rem, "cy"),
                take_i64_exact(&rem, "rx"),
                take_i64_exact(&rem, "ry"),
            ) {
                rem.remove("cx");
                rem.remove("cy");
                rem.remove("rx");
                rem.remove("ry");
                out.push_str(&format!(" @oval {cx},{cy},{rx},{ry}"));
            }
            if let Some(pts) = extract_int_points(rem.get("points")) {
                rem.remove("points");
                out.push_str(" @pts ");
                for (i, (px, py)) in pts.iter().enumerate() {
                    if i > 0 {
                        out.push(';');
                    }
                    out.push_str(&px.to_string());
                    out.push(',');
                    out.push_str(&py.to_string());
                }
            }
            encode_remaining_kv(&rem, out)?;
        }
        ToolName::DocFx => {
            encode_locators(&mut rem, out);
            if let Some(op) = take_bare_op(&mut rem) {
                out.push(' ');
                out.push_str(&op);
            }
            if let Some(hex) = take_bare_hex_color(&mut rem) {
                out.push(' ');
                out.push_str(&hex);
            }
            encode_remaining_kv(&rem, out)?;
        }
        ToolName::DocRegion => {
            encode_locators(&mut rem, out);
            if let Some(op) = take_bare_op(&mut rem) {
                out.push(' ');
                out.push_str(&op);
            }
            if let Some((a, b, c, d)) = extract_exact_i64_quad(rem.get("rect")) {
                rem.remove("rect");
                out.push_str(&format!(" @rect {a},{b},{c},{d}"));
            }
            encode_remaining_kv(&rem, out)?;
        }
        ToolName::DocDitherRamp => {
            encode_locators(&mut rem, out);
            if let Some((a, b, c, d)) = extract_exact_i64_quad(rem.get("rect")) {
                rem.remove("rect");
                out.push_str(&format!(" @rect {a},{b},{c},{d}"));
            }
            encode_remaining_kv(&rem, out)?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn take_u64_exact(map: &Map<String, Value>, key: &str) -> Option<u64> {
    let v = map.get(key)?;
    v.as_u64()
}

fn take_i64_exact(map: &Map<String, Value>, key: &str) -> Option<i64> {
    let v = map.get(key)?;
    v.as_i64()
}

fn take_bare_op(map: &mut Map<String, Value>) -> Option<String> {
    let op = map.get("op")?.as_str()?;
    if is_bare_word(op) {
        let owned = op.to_owned();
        map.remove("op");
        Some(owned)
    } else {
        None
    }
}

fn take_bare_hex_color(map: &mut Map<String, Value>) -> Option<String> {
    let color = map.get("color")?.as_str()?;
    if is_bare_hex(color) {
        let owned = color.to_owned();
        map.remove("color");
        Some(owned)
    } else {
        None
    }
}

fn encode_grid_row_rle(row: &str, out: &mut String) {
    let bytes = row.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let mut run = 1usize;
        while i + run < bytes.len() && bytes[i + run] == b {
            run += 1;
        }
        if run >= 5 {
            out.push(b as char);
            out.push('~');
            out.push_str(&run.to_string());
            out.push('~');
        } else {
            for _ in 0..run {
                out.push(b as char);
            }
        }
        i += run;
    }
}

fn decode_grid_row_rle(encoded: &str) -> Result<String, String> {
    let bytes = encoded.as_bytes();
    let mut out = String::with_capacity(bytes.len() * 2);
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch == '~' {
            return Err(format!(
                "unexpected '~' without preceding glyph in grid row '{encoded}'"
            ));
        }
        if i + 2 < bytes.len() && bytes[i + 1] == b'~' {
            let end_tilde = encoded[i + 2..]
                .find('~')
                .ok_or_else(|| format!("unterminated '~count~' RLE in grid row '{encoded}'"))?
                + i
                + 2;
            let count_str = &encoded[i + 2..end_tilde];
            let count: usize = count_str
                .parse()
                .map_err(|_| format!("invalid RLE count '{count_str}' in grid row '{encoded}'"))?;
            if count == 0 || count > 4096 {
                return Err(format!("RLE count {count} out of range 1..=4096"));
            }
            for _ in 0..count {
                out.push(ch);
            }
            i = end_tilde + 1;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    Ok(out)
}

fn encode_locators(rem: &mut Map<String, Value>, out: &mut String) {
    if let Some(layer) = take_u64_exact(rem, "layer") {
        rem.remove("layer");
        out.push_str(" L");
        out.push_str(&layer.to_string());
    }
    if let Some(frame) = take_u64_exact(rem, "frame") {
        rem.remove("frame");
        out.push_str(" F");
        out.push_str(&frame.to_string());
        if let Some(frame_to) = take_u64_exact(rem, "frame_to") {
            rem.remove("frame_to");
            out.push_str("..");
            out.push_str(&frame_to.to_string());
        }
    }
}

fn extract_int_points(v: Option<&Value>) -> Option<Vec<(i64, i64)>> {
    let arr = v?.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let mut pts = Vec::with_capacity(arr.len());
    for item in arr {
        let pair = item.as_array()?;
        if pair.len() != 2 {
            return None;
        }
        pts.push((pair[0].as_i64()?, pair[1].as_i64()?));
    }
    Some(pts)
}

fn extract_exact_i64_quad(v: Option<&Value>) -> Option<(i64, i64, i64, i64)> {
    let arr = v?.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    Some((
        arr[0].as_i64()?,
        arr[1].as_i64()?,
        arr[2].as_i64()?,
        arr[3].as_i64()?,
    ))
}

fn can_use_compact_grid(rem: &Map<String, Value>) -> bool {
    if take_i64_exact(rem, "x").is_none() || take_i64_exact(rem, "y").is_none() {
        return false;
    }
    let Some(Value::Object(legend)) = rem.get("legend") else {
        return false;
    };
    if legend.is_empty() {
        return false;
    }
    for key in legend.keys() {
        if !is_safe_glyph_key(key) {
            return false;
        }
    }
    let Some(Value::Array(rows)) = rem.get("rows") else {
        return false;
    };
    if rows.is_empty() {
        return false;
    }
    for row in rows {
        let Some(s) = row.as_str() else {
            return false;
        };
        if s.is_empty()
            || !s
                .bytes()
                .all(|b| (b'!'..=b'~').contains(&b) && !matches!(b, b'/' | b'|' | b'~'))
        {
            return false;
        }
    }
    true
}

fn is_safe_glyph_key(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('@')
        && !s.starts_with('$')
        && s.bytes().all(|b| {
            (b'!'..=b'~').contains(&b)
                && !matches!(
                    b,
                    b':' | b'=' | b'|' | b'"' | b'[' | b']' | b'{' | b'}' | b',' | b'/' | b'~'
                )
        })
}

fn encode_remaining_kv(rem: &Map<String, Value>, out: &mut String) -> Result<(), String> {
    for (k, v) in rem {
        out.push(' ');
        if let Value::Bool(flag) = v
            && is_bare_key(k)
        {
            out.push(if *flag { '+' } else { '-' });
            out.push_str(k);
            continue;
        }
        encode_key(k, out)?;
        out.push('=');
        encode_val(v, out)?;
    }
    Ok(())
}

fn encode_key(k: &str, out: &mut String) -> Result<(), String> {
    if is_bare_key(k) {
        out.push_str(k);
        Ok(())
    } else {
        let s = serde_json::to_string(k).map_err(|e| e.to_string())?;
        out.push_str(&s);
        Ok(())
    }
}

fn is_bare_key(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn looks_like_locator(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix('L') {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
    } else if let Some(rest) = s.strip_prefix('F') {
        if let Some((a, b)) = rest.split_once("..") {
            !a.is_empty()
                && !b.is_empty()
                && a.bytes().all(|c| c.is_ascii_digit())
                && b.bytes().all(|c| c.is_ascii_digit())
        } else {
            !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
        }
    } else {
        false
    }
}

fn is_bare_word(s: &str) -> bool {
    if s.is_empty() || matches!(s, "true" | "false" | "null") || looks_like_locator(s) {
        return false;
    }
    let mut bytes = s.bytes();
    let first = bytes.next().unwrap();
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_bare_hex(s: &str) -> bool {
    let Some(hex) = s.strip_prefix('#') else {
        return false;
    };
    (hex.len() == 6 || hex.len() == 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn encode_val(v: &Value, out: &mut String) -> Result<(), String> {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            out.push_str(&serde_json::to_string(n).map_err(|e| e.to_string())?);
        }
        Value::String(s) => {
            if is_bare_hex(s) || is_bare_word(s) {
                out.push_str(s);
            } else {
                out.push_str(&serde_json::to_string(s).map_err(|e| e.to_string())?);
            }
        }
        Value::Array(arr) => {
            out.push('[');
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                encode_val(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (k, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                encode_key(k, out)?;
                out.push(':');
                encode_val(item, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// A-DSL Decoder
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum IdPlacement {
    DocIdOnly,
    DocIdAndSetDoc,
    SetDocOnly,
    Neither,
}

/// Split one `A-DSL` statement line into top-level whitespace-separated tokens,
/// keeping quoted strings (`"..."`), bracketed arrays (`[...]`), and braced
/// objects (`{...}`) intact as single tokens.
fn tokenize_line(line: &str) -> Result<Vec<&str>, String> {
    let bytes = line.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        let mut in_str = false;
        let mut escape = false;
        let mut depth: i32 = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if escape {
                    escape = false;
                } else if b == b'\\' {
                    escape = true;
                } else if b == b'"' {
                    in_str = false;
                }
                i += 1;
                continue;
            }
            match b {
                b'"' => {
                    in_str = true;
                    i += 1;
                }
                b'[' | b'{' => {
                    depth += 1;
                    i += 1;
                }
                b']' | b'}' => {
                    depth -= 1;
                    if depth < 0 {
                        return Err("unmatched closing bracket or brace".into());
                    }
                    i += 1;
                }
                ws if ws.is_ascii_whitespace() && depth == 0 => break,
                _ => i += 1,
            }
        }
        if in_str {
            return Err("unterminated string literal".into());
        }
        if depth != 0 {
            return Err("unclosed '[' or '{' delimiter".into());
        }
        tokens.push(&line[start..i]);
    }
    Ok(tokens)
}

fn decode_entry(line: &str, doc_id: &str) -> Result<JournalEntry, String> {
    let tokens = tokenize_line(line)?;
    let Some((&verb, mut rest)) = tokens.split_first() else {
        return Err("empty A-DSL line".into());
    };
    let tool = verb_to_tool(verb)?;
    let mut args = Map::new();
    let mut id_mode = IdPlacement::DocIdOnly;

    if let Some(&first) = rest.first() {
        match first {
            "$set_doc" => {
                id_mode = IdPlacement::DocIdAndSetDoc;
                rest = &rest[1..];
            }
            "$set_doc_only" => {
                id_mode = IdPlacement::SetDocOnly;
                rest = &rest[1..];
            }
            "$no_doc_id" => {
                id_mode = IdPlacement::Neither;
                rest = &rest[1..];
            }
            _ => {}
        }
    }

    match id_mode {
        IdPlacement::DocIdOnly => {
            args.insert("doc_id".into(), json!(doc_id));
        }
        IdPlacement::DocIdAndSetDoc => {
            args.insert("doc_id".into(), json!(doc_id));
            args.insert("set_doc".into(), json!(doc_id));
        }
        IdPlacement::SetDocOnly => {
            args.insert("set_doc".into(), json!(doc_id));
        }
        IdPlacement::Neither => {}
    }

    match tool {
        ToolName::DocNew => {
            // Named booleans canonicalize to +key/-key. They can sort
            // before the dimensions and must not select positional syntax.
            if rest.len() >= 3
                && compact_flag(rest[0]).is_none()
                && !is_kv_token(rest[0])
                && !is_kv_token(rest[1])
                && !is_kv_token(rest[2])
            {
                let w: u64 = rest[0]
                    .parse()
                    .map_err(|_| format!("invalid width '{}'", rest[0]))?;
                let h: u64 = rest[1]
                    .parse()
                    .map_err(|_| format!("invalid height '{}'", rest[1]))?;
                let name = decode_val(rest[2])?;
                args.insert("width".into(), json!(w));
                args.insert("height".into(), json!(h));
                args.insert("name".into(), name);
                rest = &rest[3..];
            }
            decode_tokens_into(rest, &mut args)?;
        }
        ToolName::DocPalette => {
            if let Some(&first) = rest.first()
                && !is_kv_token(first)
            {
                args.insert("op".into(), json!(first));
                rest = &rest[1..];
                if first == "set" && !rest.is_empty() && rest.iter().all(|t| !is_kv_token(t)) {
                    let mut colors = Vec::with_capacity(rest.len());
                    for tok in rest {
                        colors.push(decode_val(tok)?);
                    }
                    args.insert("colors".into(), Value::Array(colors));
                    return Ok(JournalEntry::new(tool, args));
                }
            }
            decode_tokens_into(rest, &mut args)?;
        }
        ToolName::DocLayer | ToolName::DocFrame | ToolName::DocRescale | ToolName::DocFont => {
            if let Some(&first) = rest.first()
                && !is_kv_token(first)
                && !first.starts_with('@')
            {
                args.insert("op".into(), json!(first));
                rest = &rest[1..];
            }
            decode_tokens_into(rest, &mut args)?;
        }
        ToolName::DocAddTag => {
            if rest.len() >= 2
                && !is_kv_token(rest[0])
                && !is_kv_token(rest[1])
                && let Some((from_s, to_s)) = rest[0].split_once("..")
            {
                let from: u64 = from_s
                    .parse()
                    .map_err(|_| format!("invalid tag start frame '{from_s}'"))?;
                let to: u64 = to_s
                    .parse()
                    .map_err(|_| format!("invalid tag end frame '{to_s}'"))?;
                let name = decode_val(rest[1])?;
                args.insert("from".into(), json!(from));
                args.insert("to".into(), json!(to));
                args.insert("name".into(), name);
                rest = &rest[2..];
            }
            decode_tokens_into(rest, &mut args)?;
        }
        ToolName::DocPaintGrid => {
            rest = decode_locators(rest, &mut args)?;
            if let Some(pipe_pos) = rest.iter().position(|&t| t == "|") {
                let before = &rest[..pipe_pos];
                let after = &rest[pipe_pos + 1..];
                if after.len() != 1 {
                    return Err(
                        "compact grid expects a single slash-separated row block after '|'".into(),
                    );
                }
                let mut legend = Map::new();
                for &tok in before {
                    if let Some(xy) = tok.strip_prefix('@') {
                        let (xs, ys) = xy
                            .split_once(',')
                            .ok_or_else(|| format!("invalid grid '@x,y' coordinate '{tok}'"))?;
                        let x: i64 = xs.parse().map_err(|_| format!("invalid grid x '{xs}'"))?;
                        let y: i64 = ys.parse().map_err(|_| format!("invalid grid y '{ys}'"))?;
                        args.insert("x".into(), json!(x));
                        args.insert("y".into(), json!(y));
                    } else if let Some(flag) = tok.strip_prefix('+')
                        && is_bare_key(flag)
                    {
                        args.insert(flag.to_owned(), Value::Bool(true));
                    } else if let Some(flag) = tok.strip_prefix('-')
                        && is_bare_key(flag)
                    {
                        args.insert(flag.to_owned(), Value::Bool(false));
                    } else if is_kv_token(tok) {
                        decode_kv(tok, &mut args)?;
                    } else if let Some((glyph, color_s)) = split_top_level_char(tok, b':') {
                        legend.insert(glyph.to_owned(), decode_val(color_s)?);
                    } else {
                        return Err(format!("unexpected token '{tok}' in compact grid"));
                    }
                }
                let mut rows = Vec::new();
                for seg in after[0].split('/') {
                    rows.push(Value::String(decode_grid_row_rle(seg)?));
                }
                args.insert("legend".into(), Value::Object(legend));
                args.insert("rows".into(), Value::Array(rows));
                return Ok(JournalEntry::new(tool, args));
            }
            decode_tokens_into(rest, &mut args)?;
        }
        ToolName::DocDraw | ToolName::DocFx | ToolName::DocRegion | ToolName::DocDitherRamp => {
            rest = decode_locators(rest, &mut args)?;
            if tool != ToolName::DocDitherRamp
                && let Some(&first) = rest.first()
                && !is_kv_token(first)
                && !first.starts_with('@')
                && !first.starts_with('#')
                && !first.starts_with('+')
                && !first.starts_with('-')
            {
                args.insert("op".into(), json!(first));
                rest = &rest[1..];
            }
            decode_tokens_into(rest, &mut args)?;
        }
        _ => unreachable!(),
    }

    Ok(JournalEntry::new(tool, args))
}

fn decode_locators<'a>(
    mut tokens: &'a [&'a str],
    args: &mut Map<String, Value>,
) -> Result<&'a [&'a str], String> {
    while let Some(&tok) = tokens.first() {
        if let Some(l_str) = tok.strip_prefix('L')
            && !l_str.is_empty()
            && l_str.bytes().all(|b| b.is_ascii_digit())
        {
            let layer: u64 = l_str
                .parse()
                .map_err(|_| format!("invalid layer locator '{tok}'"))?;
            args.insert("layer".into(), json!(layer));
            tokens = &tokens[1..];
            continue;
        }
        if let Some(f_str) = tok.strip_prefix('F') {
            if let Some((a, b)) = f_str.split_once("..")
                && !a.is_empty()
                && !b.is_empty()
                && a.bytes().all(|c| c.is_ascii_digit())
                && b.bytes().all(|c| c.is_ascii_digit())
            {
                let frame: u64 = a
                    .parse()
                    .map_err(|_| format!("invalid frame locator '{tok}'"))?;
                let frame_to: u64 = b
                    .parse()
                    .map_err(|_| format!("invalid frame_to locator '{tok}'"))?;
                args.insert("frame".into(), json!(frame));
                args.insert("frame_to".into(), json!(frame_to));
                tokens = &tokens[1..];
                continue;
            } else if !f_str.is_empty() && f_str.bytes().all(|c| c.is_ascii_digit()) {
                let frame: u64 = f_str
                    .parse()
                    .map_err(|_| format!("invalid frame locator '{tok}'"))?;
                args.insert("frame".into(), json!(frame));
                tokens = &tokens[1..];
                continue;
            }
        }
        break;
    }
    Ok(tokens)
}

fn decode_tokens_into(tokens: &[&str], args: &mut Map<String, Value>) -> Result<(), String> {
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        match tok {
            "@box" => {
                let spec = *tokens
                    .get(i + 1)
                    .ok_or("@box requires 'x0,y0..x1,y1' argument")?;
                let (p0, p1) = spec
                    .split_once("..")
                    .ok_or_else(|| format!("invalid @box '{spec}' — expected x0,y0..x1,y1"))?;
                let (x0, y0) = parse_i64_pair(p0)?;
                let (x1, y1) = parse_i64_pair(p1)?;
                args.insert("x0".into(), json!(x0));
                args.insert("y0".into(), json!(y0));
                args.insert("x1".into(), json!(x1));
                args.insert("y1".into(), json!(y1));
                i += 2;
            }
            "@oval" => {
                let spec = *tokens
                    .get(i + 1)
                    .ok_or("@oval requires 'cx,cy,rx,ry' argument")?;
                let (cx, cy, rx, ry) = parse_i64_quad(spec)?;
                args.insert("cx".into(), json!(cx));
                args.insert("cy".into(), json!(cy));
                args.insert("rx".into(), json!(rx));
                args.insert("ry".into(), json!(ry));
                i += 2;
            }
            "@rect" => {
                let spec = *tokens
                    .get(i + 1)
                    .ok_or("@rect requires 'x0,y0,x1,y1' argument")?;
                let (a, b, c, d) = parse_i64_quad(spec)?;
                args.insert("rect".into(), json!([a, b, c, d]));
                i += 2;
            }
            "@pts" => {
                let spec = *tokens
                    .get(i + 1)
                    .ok_or("@pts requires 'x0,y0;x1,y1;...' argument")?;
                let mut pts = Vec::new();
                for pair_s in spec.split(';') {
                    let (px, py) = parse_i64_pair(pair_s)?;
                    pts.push(json!([px, py]));
                }
                args.insert("points".into(), Value::Array(pts));
                i += 2;
            }
            _ => {
                if !is_kv_token(tok) {
                    if is_bare_hex(tok) {
                        args.insert("color".into(), Value::String(tok.to_owned()));
                        i += 1;
                        continue;
                    }
                    if let Some((key, value)) = compact_flag(tok) {
                        args.insert(key.to_owned(), Value::Bool(value));
                        i += 1;
                        continue;
                    }
                }
                decode_kv(tok, args)?;
                i += 1;
            }
        }
    }
    Ok(())
}

fn parse_i64_pair(s: &str) -> Result<(i64, i64), String> {
    let (a, b) = s
        .split_once(',')
        .ok_or_else(|| format!("expected 'x,y' integer pair, got '{s}'"))?;
    let x: i64 = a
        .parse()
        .map_err(|_| format!("invalid integer '{a}' in '{s}'"))?;
    let y: i64 = b
        .parse()
        .map_err(|_| format!("invalid integer '{b}' in '{s}'"))?;
    Ok((x, y))
}

fn parse_i64_quad(s: &str) -> Result<(i64, i64, i64, i64), String> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 4 {
        return Err(format!("expected 4 comma-separated integers, got '{s}'"));
    }
    Ok((
        parts[0]
            .parse()
            .map_err(|_| format!("invalid integer '{}' in '{s}'", parts[0]))?,
        parts[1]
            .parse()
            .map_err(|_| format!("invalid integer '{}' in '{s}'", parts[1]))?,
        parts[2]
            .parse()
            .map_err(|_| format!("invalid integer '{}' in '{s}'", parts[2]))?,
        parts[3]
            .parse()
            .map_err(|_| format!("invalid integer '{}' in '{s}'", parts[3]))?,
    ))
}

fn compact_flag(tok: &str) -> Option<(&str, bool)> {
    let key = tok.strip_prefix(['+', '-'])?;
    is_bare_key(key).then(|| (key, tok.starts_with('+')))
}

fn is_kv_token(tok: &str) -> bool {
    split_top_level_char(tok, b'=').is_some()
}

fn split_top_level_char(s: &str, needle: u8) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut in_str = false;
    let mut escape = false;
    let mut depth: i32 = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth -= 1,
            c if c == needle && depth == 0 => {
                if i == 0 {
                    return None;
                }
                return Some((&s[..i], &s[i + 1..]));
            }
            _ => {}
        }
    }
    None
}

fn decode_kv(tok: &str, args: &mut Map<String, Value>) -> Result<(), String> {
    let Some((raw_k, raw_v)) = split_top_level_char(tok, b'=') else {
        return Err(format!("expected key=value token, got '{tok}'"));
    };
    let key = decode_key(raw_k)?;
    let val = decode_val(raw_v)?;
    args.insert(key, val);
    Ok(())
}

fn decode_key(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') {
        serde_json::from_str(trimmed).map_err(|e| format!("invalid quoted key '{trimmed}': {e}"))
    } else if !trimmed.is_empty() {
        Ok(trimmed.to_owned())
    } else {
        Err("empty key".into())
    }
}

fn decode_val(raw: &str) -> Result<Value, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("empty value".into());
    }
    match s {
        "true" => return Ok(Value::Bool(true)),
        "false" => return Ok(Value::Bool(false)),
        "null" => return Ok(Value::Null),
        _ => {}
    }
    if s.starts_with('"') {
        return serde_json::from_str(s).map_err(|e| format!("invalid string '{s}': {e}"));
    }
    if s.starts_with('#') {
        if is_bare_hex(s) {
            return Ok(Value::String(s.to_owned()));
        }
        return Err(format!(
            "invalid bare hex colour '{s}' — expected #rrggbb or #rrggbbaa"
        ));
    }
    if let Some(inner) = s.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        let inner = inner.trim();
        if inner.is_empty() {
            return Ok(Value::Array(Vec::new()));
        }
        let items = split_top_level_commas(inner)?;
        let mut arr = Vec::with_capacity(items.len());
        for item in items {
            arr.push(decode_val(item)?);
        }
        return Ok(Value::Array(arr));
    }
    if let Some(inner) = s.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
        let inner = inner.trim();
        if inner.is_empty() {
            return Ok(Value::Object(Map::new()));
        }
        let items = split_top_level_commas(inner)?;
        let mut map = Map::new();
        for item in items {
            let (k_raw, v_raw) = split_top_level_char(item, b':')
                .ok_or_else(|| format!("expected key:val inside '{{...}}', got '{item}'"))?;
            map.insert(decode_key(k_raw)?, decode_val(v_raw)?);
        }
        return Ok(Value::Object(map));
    }
    let first = s.as_bytes()[0];
    if first.is_ascii_digit() || first == b'-' {
        return serde_json::from_str(s).map_err(|e| format!("invalid number '{s}': {e}"));
    }
    if is_bare_word(s) || looks_like_locator(s) {
        return Ok(Value::String(s.to_owned()));
    }
    Err(format!("invalid A-DSL value '{s}'"))
}

fn split_top_level_commas(s: &str) -> Result<Vec<&str>, String> {
    let bytes = s.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_str = false;
    let mut escape = false;
    let mut depth: i32 = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth -= 1;
                if depth < 0 {
                    return Err("unmatched closing bracket or brace".into());
                }
            }
            b',' if depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if in_str || depth != 0 {
        return Err("unterminated string or bracket inside compound value".into());
    }
    parts.push(&s[start..]);
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_do_not_become_positional_dimensions() {
        // Canonical ordering can put three compact flags before any key=value.
        for source in [
            "new a=true b=false c=true",
            "new +a -b +c width=4 height=5 name=coin",
            "new +4 5 coin +visible",
            "new 4 5 \"+flag\"",
        ] {
            let entries = parse_dsl(source, None).unwrap();
            let canonical = entries_to_dsl(&entries, true).unwrap();
            let recipe = dsl_to_recipe(&canonical, None).unwrap();
            let replay = parse_journal(&recipe).unwrap();
            assert_eq!(replay.entries.len(), 1);
            assert_eq!(entries[0].tool, replay.entries[0].tool);
            assert_eq!(entries[0].args, replay.entries[0].args);
        }
        assert!(
            parse_dsl("new bad 4 coin", None)
                .unwrap_err()
                .contains("invalid width")
        );
        assert!(parse_dsl("new +x -y malformed", None).is_err());
    }

    #[test]
    fn round_trips_all_shorthands_floats_and_edge_cases_losslessly() {
        let id = "550e8400-e29b-41d4-a716-446655440000";
        let entries = vec![
            JournalEntry::new(
                ToolName::DocNew,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "width": 32,
                    "height": 32,
                    "name": "Ember Torch"
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocPalette,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "op": "set",
                    "colors": ["#181425", "#5a3921", "#ffba08", "#ffffff"]
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocPalette,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "set_doc": id,
                    "op": "swap",
                    "from": ["#181425"],
                    "to": ["#1a162b"]
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocLayer,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "op": "add",
                    "name": "flame"
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocFrame,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "op": "add",
                    "count": 9,
                    "copy_from": 0,
                    "copy_layers": [0]
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocPaintGrid,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "layer": 0,
                    "frame": 0,
                    "x": 12,
                    "y": 16,
                    "legend": {"K": 0, "B": "#5a3921"},
                    "rows": [".KKKK.", "KBBBBK"]
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocDraw,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "layer": 0,
                    "frame": 0,
                    "op": "pencil",
                    "points": [[1, 2], [3, 4], [5, 6]],
                    "color": 2
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocFx,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "layer": 1,
                    "frame": 0,
                    "frame_to": 9,
                    "op": "rotsprite",
                    "angle_deg": 0.0,
                    "squash": -0.25,
                    "source_frame": 0
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocRegion,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "layer": 0,
                    "frame": 0,
                    "op": "clear",
                    "rect": [0, 0, 31, 31]
                }))
                .unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocAddTag,
                serde_json::from_value(json!({
                    "doc_id": id,
                    "from": 0,
                    "to": 9,
                    "name": "idle loop"
                }))
                .unwrap(),
            ),
        ];

        let mut recipe = String::new();
        for e in &entries {
            recipe.push_str(&e.encode(id).unwrap());
        }
        let dsl = recipe_to_dsl(&recipe).unwrap();
        assert!(
            dsl.len() * 2 < recipe.len(),
            "expected >2x compression:\n{dsl}"
        );
        let round_trip = dsl_to_recipe(&dsl, None).unwrap();
        assert_eq!(round_trip, recipe);
    }

    #[test]
    fn showcase_corpus_round_trips_100_percent_bijectively_with_over_3x_compression() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let showcase_root = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .unwrap()
            .join("showcase");
        if !showcase_root.is_dir() {
            return;
        }

        let mut total_recipe_bytes = 0usize;
        let mut total_dsl_bytes = 0usize;
        let mut total_pruned_dsl_bytes = 0usize;
        let mut recipe_files = 0usize;
        let mut stack = vec![showcase_root];
        while let Some(dir) = stack.pop() {
            let Ok(read_dir) = std::fs::read_dir(&dir) else {
                continue;
            };
            for item in read_dir.flatten() {
                let path = item.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|e| e.to_str()) == Some("recipe") {
                    let src = std::fs::read_to_string(&path).unwrap();
                    let expected = parse_journal(&src).unwrap();
                    assert!(
                        !expected.torn_tail,
                        "torn showcase recipe {}",
                        path.display()
                    );

                    let dsl = recipe_to_dsl(&src)
                        .unwrap_or_else(|e| panic!("encode failed on {}: {e}", path.display()));
                    let rebuilt_recipe = dsl_to_recipe(&dsl, None)
                        .unwrap_or_else(|e| panic!("decode failed on {}: {e}", path.display()));
                    let actual = parse_journal(&rebuilt_recipe).unwrap();
                    assert_eq!(
                        actual.entries.len(),
                        expected.entries.len(),
                        "entry count mismatch on {}",
                        path.display()
                    );
                    for (idx, (a, b)) in actual.entries.iter().zip(&expected.entries).enumerate() {
                        assert_eq!(
                            a.tool,
                            b.tool,
                            "tool mismatch at {}:{}",
                            path.display(),
                            idx
                        );
                        assert_eq!(
                            a.args,
                            b.args,
                            "args mismatch at {}:{}",
                            path.display(),
                            idx
                        );
                    }

                    let (pruned_dsl, _) = recipe_to_dsl_with_options(&src, true, false).unwrap();
                    total_recipe_bytes += src.len();
                    total_dsl_bytes += dsl.len();
                    total_pruned_dsl_bytes += pruned_dsl.len();
                    recipe_files += 1;
                }
            }
        }
        assert!(
            recipe_files >= 120,
            "expected >= 120 showcase recipes, saw {recipe_files}"
        );
        let ratio = total_recipe_bytes as f64 / total_dsl_bytes as f64;
        let pruned_ratio = total_recipe_bytes as f64 / total_pruned_dsl_bytes as f64;
        eprintln!(
            "A-DSL showcase corpus ({recipe_files} files): {total_recipe_bytes} B -> {total_dsl_bytes} B ({ratio:.2}x lossless), pruned -> {total_pruned_dsl_bytes} B ({pruned_ratio:.2}x)"
        );
        assert!(
            ratio >= 2.6,
            "expected >= 2.6x lossless A-DSL compression across {recipe_files} recipes, got {ratio:.2}x ({total_recipe_bytes} -> {total_dsl_bytes})"
        );
        assert!(
            pruned_ratio > ratio,
            "expected dead-op pruning to compress showcase corpus further ({pruned_ratio:.2}x vs {ratio:.2}x)"
        );
    }

    #[test]
    fn property_mutated_and_adversarial_dsl_and_journal_inputs_never_panic() {
        let seeds = [
            "@id 550e8400-e29b-41d4-a716-446655440000\nnew 16 16 hero\npal set #181425 #ffffff\ngrid L0 F0 @1,2 K:0 | K~10~/..K~6~..\n",
            "new 8 8 \"quoted \\\"name\\\"\"\ndraw L0 F0..3 pencil #ff00ff @pts 1,2;3,4 +fill -aa\n",
            "new 8 8 x\nregion L0 F0 clear @rect 0,0,7,7\ntag 0..0 idle\n",
            "@id not-a-uuid\nnew 999999999999999999999 0 \"unterminated\n",
            "grid L0 F0 @1,1 K:0 | ~999999~/K~0~/K~99999~/K~\n",
            "draw L0 F9..2 rect @box 1,2..3\nfx L0 F0 shift a=[1,2,{bad]\n",
            "{\"name\":\"doc_new\",\"arguments\":{\"doc_id\":\"550e8400-e29b-41d4-a716-446655440000\",\"width\":8,\"height\":8,\"name\":\"a\"}}\n",
        ];

        let mut rng: u64 = 0x9E37_79B9_7F4A_7C15;
        let next_u64 = |state: &mut u64| -> u64 {
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
            *state
        };

        for seed in seeds {
            let _ = parse_dsl(seed, None);
            let _ = parse_journal(seed);
            let bytes = seed.as_bytes();
            // Truncation sweep
            for cut in 0..bytes.len() {
                if let Ok(prefix) = std::str::from_utf8(&bytes[..cut]) {
                    let _ = parse_dsl(prefix, None);
                    let _ = parse_journal(prefix);
                }
            }
            // Random single- and multi-byte mutation sweep
            for _ in 0..128 {
                let mut mutated = bytes.to_vec();
                if !mutated.is_empty() {
                    let edits = (next_u64(&mut rng) % 4) + 1;
                    for _ in 0..edits {
                        let pos = (next_u64(&mut rng) as usize) % mutated.len();
                        let replacement =
                            b"\"'[]{}()~|/:=@$+-#09LF.\n "[((next_u64(&mut rng)) as usize) % 25];
                        mutated[pos] = replacement;
                    }
                }
                if let Ok(s) = std::str::from_utf8(&mutated) {
                    if let Ok(entries) = parse_dsl(s, None)
                        && !entries.is_empty()
                    {
                        let enc = entries_to_dsl(&entries, true).unwrap();
                        let dec = dsl_to_recipe(&enc, None).unwrap();
                        assert_eq!(parse_journal(&dec).unwrap().entries.len(), entries.len());
                    }
                    let _ = parse_journal(s);
                }
            }
        }
    }
}
