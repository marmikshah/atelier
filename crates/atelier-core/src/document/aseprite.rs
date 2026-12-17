//! Decode Aseprite layers, tags and cel data within the document budgets.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use flate2::{Decompress, FlushDecompress, Status};
use image::{Rgba, RgbaImage};

use crate::raster;

use super::{
    CelMeta, DOCUMENT_SCHEMA, DocMeta, Document, FrameMeta, Imported, LayerMeta,
    MAX_DOCUMENT_CEL_PIXELS, MAX_DOCUMENT_CELS, MAX_DOCUMENT_DIMENSION, MAX_DOCUMENT_FRAMES,
    MAX_DOCUMENT_LAYERS, MAX_DOCUMENT_NAME_BYTES, MAX_DOCUMENT_TAGS, MAX_IMPORT_BYTES,
    MAX_PALETTE_COLORS, TagDirection, TagMeta, cel_file, check_name_size,
};

type Crop = (u16, u16, Arc<[u8]>);

impl Imported {
    /// Decode RGBA, grayscale and indexed Aseprite files. Keep raw indices
    /// until display time so linked cels follow per-frame palette changes.
    pub fn aseprite(name: &str, bytes: &[u8]) -> Result<Self, String> {
        let mut warnings = std::collections::BTreeSet::new();
        let doc_name = sanitize_name(if name.trim().is_empty() {
            "imported"
        } else {
            name.trim()
        });
        check_name_size("document name", &doc_name)?;

        if bytes.len() < 128 {
            return Err(format!(
                "invalid .aseprite file: expected at least 128 header bytes, got {}",
                bytes.len()
            ));
        }
        if bytes.len() > MAX_IMPORT_BYTES {
            return Err(format!(
                ".aseprite file is {} bytes; limit is {MAX_IMPORT_BYTES} bytes",
                bytes.len()
            ));
        }

        if read_u32_le(bytes, 0)? as usize != bytes.len() {
            return Err("file length differs from .aseprite header".into());
        }
        let magic = read_u16_le(bytes, 4)?;
        if magic != 0xA5E0 {
            return Err(format!(
                "invalid .aseprite header magic 0x{magic:04X} (expected 0xA5E0)"
            ));
        }
        let num_frames = usize::from(read_u16_le(bytes, 6)?);
        let width = u32::from(read_u16_le(bytes, 8)?);
        let height = u32::from(read_u16_le(bytes, 10)?);
        let color_depth = read_u16_le(bytes, 12)?;
        let header_flags = read_u32_le(bytes, 14)?;
        let default_speed_ms = u32::from(read_u16_le(bytes, 18)?).max(10);
        let transparent_index = bytes[28];

        if num_frames == 0 || num_frames > MAX_DOCUMENT_FRAMES {
            return Err(format!(
                ".aseprite frame count {num_frames} is outside 1..={MAX_DOCUMENT_FRAMES}"
            ));
        }
        if width == 0
            || height == 0
            || width > MAX_DOCUMENT_DIMENSION
            || height > MAX_DOCUMENT_DIMENSION
        {
            return Err(format!(
                ".aseprite dimensions {width}x{height} exceed 1..={MAX_DOCUMENT_DIMENSION}"
            ));
        }
        let bpp: usize = match color_depth {
            32 => 4,
            16 => 2,
            8 => 1,
            other => {
                return Err(format!(
                    "unsupported .aseprite color depth {other} (expected 8, 16, or 32)"
                ));
            }
        };
        let layer_opacity_valid = (header_flags & 1) != 0;

        let mut palette: Vec<[u8; 4]> = Vec::new();
        let mut saw_new_palette = false;
        let mut layers: Vec<LayerMeta> = Vec::new();
        // Maps raw Aseprite layer index -> `(Option<doc_layer_index>, is_background_layer)`.
        let mut ase_layer_slots: Vec<(Option<usize>, bool)> = Vec::new();
        // Stack of `(child_level, visible)` for propagating hidden group folders.
        let mut group_vis_stack: Vec<(u16, bool)> = Vec::new();

        let mut frames: Vec<FrameMeta> = Vec::with_capacity(num_frames);
        let mut tags: Vec<TagMeta> = Vec::new();

        let mut crop_history: HashMap<(usize, usize), Crop> = HashMap::new();
        let mut cels: HashMap<(usize, usize), (i32, i32, RgbaImage)> = HashMap::new();
        let mut decoded_pixel_budget: u64 = 0;

        let canvas_pixels = u64::from(width) * u64::from(height);
        let mut pos = 128usize;

        for fi in 0..num_frames {
            if pos + 16 > bytes.len() {
                return Err(format!(
                    "truncated .aseprite frame {fi} header at byte {pos}"
                ));
            }
            let frame_bytes = read_u32_le(bytes, pos)? as usize;
            let frame_magic = read_u16_le(bytes, pos + 4)?;
            if frame_magic != 0xF1FA {
                return Err(format!(
                    "invalid .aseprite frame {fi} magic 0x{frame_magic:04X} (expected 0xF1FA)"
                ));
            }
            if frame_bytes < 16 || pos.saturating_add(frame_bytes) > bytes.len() {
                return Err(format!(
                    "invalid .aseprite frame {fi} byte size {frame_bytes} at offset {pos}"
                ));
            }
            let old_chunks = read_u16_le(bytes, pos + 6)?;
            let raw_duration = u32::from(read_u16_le(bytes, pos + 8)?);
            let new_chunks = read_u32_le(bytes, pos + 12)?;
            let chunk_count = if new_chunks == 0 {
                usize::from(old_chunks)
            } else {
                new_chunks as usize
            };
            let duration_ms = if raw_duration == 0 {
                default_speed_ms
            } else {
                raw_duration
            };
            frames.push(FrameMeta {
                duration_ms,
                game: None,
            });

            let frame_end = pos + frame_bytes;
            let max_possible_chunks = (frame_end - (pos + 16)) / 6;
            if chunk_count > max_possible_chunks {
                return Err(format!(
                    ".aseprite frame {fi} claims {chunk_count} chunks in {} bytes",
                    frame_end - (pos + 16)
                ));
            }

            // Defer cel decoding within each frame until after palette/layer chunks
            // in the same frame (frame 0 frequently places 0x2004/0x2019 alongside 0x2005).
            let mut deferred_cels: Vec<&[u8]> = Vec::new();
            let mut cpos = pos + 16;

            for ci in 0..chunk_count {
                if cpos + 6 > frame_end {
                    return Err(format!(
                        "truncated .aseprite chunk {ci} in frame {fi} at byte {cpos}"
                    ));
                }
                let csize = read_u32_le(bytes, cpos)? as usize;
                let ctype = read_u16_le(bytes, cpos + 4)?;
                if csize < 6 || cpos.saturating_add(csize) > frame_end {
                    return Err(format!(
                        "invalid .aseprite chunk 0x{ctype:04X} size {csize} in frame {fi}"
                    ));
                }
                let payload = &bytes[cpos + 6..cpos + csize];
                cpos += csize;

                match ctype {
                    0x2019 => {
                        if fi > 0 {
                            warnings.insert("The document palette is the last Aseprite palette. Earlier frames keep their rendered colors.");
                        }
                        parse_palette_2019(payload, &mut palette)?;
                        saw_new_palette = true;
                    }
                    0x0004 | 0x0011 if !saw_new_palette => {
                        parse_old_palette(payload, ctype == 0x0011, &mut palette)?;
                    }
                    0x2004 => {
                        parse_layer_2004(
                            payload,
                            layer_opacity_valid,
                            &mut group_vis_stack,
                            &mut layers,
                            &mut ase_layer_slots,
                            &mut warnings,
                        )?;
                    }
                    0x2018 => {
                        parse_tags_2018(payload, num_frames, &mut tags, &mut warnings)?;
                    }
                    0x2005 => {
                        if deferred_cels.len() >= MAX_DOCUMENT_LAYERS {
                            return Err("too many cels in one frame".into());
                        }
                        deferred_cels.push(payload);
                    }
                    0x0004 | 0x0011 => {}
                    0x2007 if payload.len() >= 2 && read_u16_le(payload, 0)? <= 1 => {}
                    _ => {
                        warnings.insert("Unsupported Aseprite metadata was skipped (e.g. slices, profiles or user data).");
                    }
                }
            }

            if cpos != frame_end {
                return Err(format!("unaccounted data in frame {fi}"));
            }
            if layers.is_empty() {
                return Err("no supported image layers".into());
            }
            for payload in deferred_cels {
                if payload.len() < 16 {
                    return Err("truncated .aseprite cel chunk (need >= 16 bytes)".into());
                }
                let raw_layer = usize::from(read_u16_le(payload, 0)?);
                let cel_x = read_i16_le(payload, 2)?;
                let cel_y = read_i16_le(payload, 4)?;
                let cel_opacity = payload[6];
                let cel_type = read_u16_le(payload, 7)?;

                let &(Some(doc_layer), is_bg) = ase_layer_slots
                    .get(raw_layer)
                    .ok_or("invalid .aseprite cel layer")?
                else {
                    warnings.insert("Non-image cels were skipped.");
                    continue;
                };
                if read_i16_le(payload, 9)? != 0 {
                    warnings.insert("Per-cel Z order is unsupported. Layer order was used.");
                }
                if crop_history.contains_key(&(doc_layer, fi)) {
                    return Err("duplicate cel in the same layer and frame".into());
                }
                if crop_history.len() >= MAX_DOCUMENT_CELS {
                    return Err("too many Aseprite cels".into());
                }
                let (cw, ch, raw) = match cel_type {
                    0 | 2 => read_crop(payload, cel_type == 2, bpp, &mut decoded_pixel_budget)?,
                    1 => {
                        let linked = usize::from(read_u16_le(payload, 16)?);
                        if linked >= fi {
                            return Err(format!("invalid linked cel at frame {fi}"));
                        }
                        crop_history
                            .get(&(doc_layer, linked))
                            .cloned()
                            .ok_or("missing linked cel")?
                    }
                    _ => return Err(format!("unsupported cel type {cel_type}")),
                };
                charge_pixel_budget(&mut decoded_pixel_budget, canvas_pixels)?;
                let rgba =
                    expand_pixels_to_rgba(&raw, color_depth, &palette, transparent_index, is_bg)?;
                crop_history.insert((doc_layer, fi), (cw, ch, raw));
                if cel_x < 0
                    || cel_y < 0
                    || i32::from(cel_x) + i32::from(cw) > width as i32
                    || i32::from(cel_y) + i32::from(ch) > height as i32
                {
                    warnings.insert("Off-canvas cel pixels were clipped.");
                }
                if let Some(img) =
                    blit_crop_onto_canvas(width, height, cel_x, cel_y, cw, ch, &rgba, cel_opacity)
                {
                    cels.insert((doc_layer, fi), (0, 0, img));
                }
            }
            pos = frame_end;
        }

        if pos != bytes.len() {
            return Err("unexpected trailing Aseprite data".into());
        }
        let mut cel_metas: Vec<CelMeta> = cels
            .keys()
            .map(|&(layer, frame)| CelMeta {
                layer,
                frame,
                x: 0,
                y: 0,
                file: cel_file(layer, frame),
            })
            .collect();
        cel_metas.sort_by_key(|c| (c.layer, c.frame));
        let dirty: HashSet<(usize, usize)> = cels.keys().copied().collect();

        let meta = DocMeta {
            schema: DOCUMENT_SCHEMA,
            name: doc_name,
            w: width,
            h: height,
            palette,
            layers,
            frames,
            tags,
            cels: cel_metas,
            reference: None,
            font: None,
        };
        meta.validate()?;

        Ok(Self {
            grid: None,
            document: Document { meta, cels, dirty },
            warnings,
        })
    }
}

fn read_crop(
    payload: &[u8],
    compressed: bool,
    bpp: usize,
    budget: &mut u64,
) -> Result<Crop, String> {
    let w = read_u16_le(payload, 16)?;
    let h = read_u16_le(payload, 18)?;
    validate_cel_dims(w, h)?;
    let count = usize::from(w) * usize::from(h);
    charge_pixel_budget(budget, count as u64)?;
    let data = &payload[20..];
    let size = count * bpp;
    let raw = if compressed {
        let mut pixels = vec![0; size + 1];
        let mut decoder = Decompress::new(true);
        let status = decoder
            .decompress(data, &mut pixels, FlushDecompress::Finish)
            .map_err(|e| format!("corrupt cel data: {e}"))?;
        if status != Status::StreamEnd
            || decoder.total_out() != size as u64
            || decoder.total_in() != data.len() as u64
        {
            return Err("invalid compressed cel length".into());
        }
        pixels.pop();
        Arc::from(pixels)
    } else {
        if data.len() != size {
            return Err("invalid raw cel length".into());
        }
        Arc::from(data)
    };
    Ok((w, h, raw))
}

fn sanitize_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= MAX_DOCUMENT_NAME_BYTES {
        return trimmed.to_owned();
    }
    let mut end = MAX_DOCUMENT_NAME_BYTES;
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].to_owned()
}

fn read_u16_le(buf: &[u8], offset: usize) -> Result<u16, String> {
    let slice = buf
        .get(offset..offset + 2)
        .ok_or_else(|| format!("unexpected EOF reading u16 at offset {offset}"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_i16_le(buf: &[u8], offset: usize) -> Result<i16, String> {
    let slice = buf
        .get(offset..offset + 2)
        .ok_or_else(|| format!("unexpected EOF reading i16 at offset {offset}"))?;
    Ok(i16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], offset: usize) -> Result<u32, String> {
    let slice = buf
        .get(offset..offset + 4)
        .ok_or_else(|| format!("unexpected EOF reading u32 at offset {offset}"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_ase_string(buf: &[u8], offset: usize) -> Result<(String, usize), String> {
    let len = usize::from(read_u16_le(buf, offset)?);
    let start = offset + 2;
    let end = start
        .checked_add(len)
        .filter(|&e| e <= buf.len())
        .ok_or_else(|| format!("truncated .aseprite string of length {len} at offset {offset}"))?;
    Ok((
        sanitize_name(&String::from_utf8_lossy(&buf[start..end])),
        end,
    ))
}

fn validate_cel_dims(w: u16, h: u16) -> Result<(), String> {
    if w == 0
        || h == 0
        || u32::from(w) > MAX_DOCUMENT_DIMENSION
        || u32::from(h) > MAX_DOCUMENT_DIMENSION
    {
        return Err(format!(
            "invalid .aseprite cel dimensions {w}x{h} (limit 1..={MAX_DOCUMENT_DIMENSION})"
        ));
    }
    Ok(())
}

fn charge_pixel_budget(used: &mut u64, add: u64) -> Result<(), String> {
    *used = used
        .checked_add(add)
        .ok_or("aggregate .aseprite pixel budget overflow")?;
    if *used > MAX_DOCUMENT_CEL_PIXELS {
        return Err(format!(
            ".aseprite exceeds decoded pixel budget ({used} > {MAX_DOCUMENT_CEL_PIXELS})"
        ));
    }
    Ok(())
}

fn parse_palette_2019(payload: &[u8], palette: &mut Vec<[u8; 4]>) -> Result<(), String> {
    if payload.len() < 20 {
        return Err("truncated .aseprite 0x2019 palette chunk".into());
    }
    let new_size = read_u32_le(payload, 0)? as usize;
    let first = read_u32_le(payload, 4)? as usize;
    let last = read_u32_le(payload, 8)? as usize;
    if last < first || last >= new_size || new_size > MAX_PALETTE_COLORS {
        return Err("invalid or unsupported palette size".into());
    }
    palette.resize(new_size, [0, 0, 0, 255]);
    let mut off = 20usize;
    for idx in first..=last {
        if off + 6 > payload.len() {
            return Err("truncated .aseprite 0x2019 palette entry".into());
        }
        let flags = read_u16_le(payload, off)?;
        let rgba = [
            payload[off + 2],
            payload[off + 3],
            payload[off + 4],
            payload[off + 5],
        ];
        off += 6;
        if (flags & 1) != 0 {
            let (_, next) = read_ase_string(payload, off)?;
            off = next;
        }
        if idx < MAX_PALETTE_COLORS {
            if palette.len() <= idx {
                palette.resize(idx + 1, [0, 0, 0, 255]);
            }
            palette[idx] = rgba;
        }
    }
    Ok(())
}

fn parse_old_palette(
    payload: &[u8],
    scale_6bit: bool,
    palette: &mut Vec<[u8; 4]>,
) -> Result<(), String> {
    if payload.len() < 2 {
        return Err("truncated legacy .aseprite palette chunk".into());
    }
    let packets = usize::from(read_u16_le(payload, 0)?);
    let mut off = 2usize;
    let mut idx = 0usize;
    for _ in 0..packets {
        if off + 2 > payload.len() {
            return Err("truncated legacy .aseprite palette packet".into());
        }
        let skip = usize::from(payload[off]);
        let count_raw = usize::from(payload[off + 1]);
        let count = if count_raw == 0 { 256 } else { count_raw };
        off += 2;
        idx = idx.saturating_add(skip);
        let bytes_needed = count * 3;
        if off + bytes_needed > payload.len() {
            return Err("truncated legacy .aseprite palette RGB entries".into());
        }
        for c in 0..count {
            let mut r = payload[off + c * 3];
            let mut g = payload[off + c * 3 + 1];
            let mut b = payload[off + c * 3 + 2];
            if scale_6bit {
                r = ((u16::from(r).min(63) * 255 + 31) / 63) as u8;
                g = ((u16::from(g).min(63) * 255 + 31) / 63) as u8;
                b = ((u16::from(b).min(63) * 255 + 31) / 63) as u8;
            }
            let slot = idx + c;
            if slot < MAX_PALETTE_COLORS {
                if palette.len() <= slot {
                    palette.resize(slot + 1, [0, 0, 0, 255]);
                }
                palette[slot] = [r, g, b, 255];
            }
        }
        off += bytes_needed;
        idx = idx.saturating_add(count);
    }
    Ok(())
}

fn parse_layer_2004(
    payload: &[u8],
    layer_opacity_valid: bool,
    group_vis_stack: &mut Vec<(u16, bool)>,
    layers: &mut Vec<LayerMeta>,
    ase_layer_slots: &mut Vec<(Option<usize>, bool)>,
    warnings: &mut std::collections::BTreeSet<&'static str>,
) -> Result<(), String> {
    if ase_layer_slots.len() >= MAX_DOCUMENT_LAYERS {
        return Err("too many Aseprite layers and groups".into());
    }
    if payload.len() < 18 {
        return Err("truncated .aseprite 0x2004 layer chunk".into());
    }
    let flags = read_u16_le(payload, 0)?;
    let layer_type = read_u16_le(payload, 2)?;
    let child_level = read_u16_le(payload, 4)?;
    let blend_raw = read_u16_le(payload, 10)?;
    let raw_opacity = payload[12];
    let (raw_name, _) = read_ase_string(payload, 16)?;

    while group_vis_stack
        .last()
        .is_some_and(|&(lvl, _)| lvl >= child_level)
    {
        group_vis_stack.pop();
    }
    let parent_visible = group_vis_stack.last().is_none_or(|&(_, vis)| vis);
    let self_visible = (flags & 1) != 0 && parent_visible;
    let is_background = (flags & 8) != 0;

    if layer_type == 1 {
        warnings.insert("Layer groups were flattened. Group opacity and blending may differ.");
        group_vis_stack.push((child_level, self_visible));
        ase_layer_slots.push((None, false));
        return Ok(());
    }
    if layer_type != 0 {
        warnings.insert("Tilemap or unsupported layer types were skipped.");
        ase_layer_slots.push((None, false));
        return Ok(());
    }
    if !matches!(blend_raw, 0..=11 | 16 | 17) {
        warnings.insert("Unsupported blend modes were converted to normal.");
    }
    if layers.len() >= MAX_DOCUMENT_LAYERS {
        return Err(format!(
            ".aseprite has more than {MAX_DOCUMENT_LAYERS} image layers"
        ));
    }

    let doc_idx = layers.len();
    let name = if raw_name.is_empty() {
        format!("Layer {}", doc_idx + 1)
    } else {
        raw_name
    };
    layers.push(LayerMeta {
        name,
        opacity: if layer_opacity_valid {
            raw_opacity
        } else {
            255
        },
        visible: self_visible,
        blend: blend_from_ase_id(blend_raw),
    });
    ase_layer_slots.push((Some(doc_idx), is_background));
    Ok(())
}

fn parse_tags_2018(
    payload: &[u8],
    num_frames: usize,
    tags: &mut Vec<TagMeta>,
    warnings: &mut std::collections::BTreeSet<&'static str>,
) -> Result<(), String> {
    if payload.len() < 10 {
        return Err("truncated .aseprite 0x2018 tags chunk".into());
    }
    let count = usize::from(read_u16_le(payload, 0)?);
    if tags.len().saturating_add(count) > MAX_DOCUMENT_TAGS {
        return Err(format!(
            ".aseprite exceeds {MAX_DOCUMENT_TAGS} animation tags"
        ));
    }
    let mut off = 10usize;
    for _ in 0..count {
        if off + 19 > payload.len() {
            return Err("truncated .aseprite tag entry".into());
        }
        let from_raw = usize::from(read_u16_le(payload, off)?);
        let to_raw = usize::from(read_u16_le(payload, off + 2)?);
        let dir_byte = payload[off + 4];
        if dir_byte > 2 || read_u16_le(payload, off + 5)? != 0 {
            warnings.insert("Reverse ping-pong and finite repeat counts are approximated.");
        }
        let (raw_name, next) = read_ase_string(payload, off + 17)?;
        off = next;

        if to_raw >= num_frames || from_raw > to_raw {
            return Err("invalid Aseprite tag range".into());
        }
        let (from, to) = (from_raw, to_raw);
        let direction = match dir_byte {
            1 => TagDirection::Reverse,
            2 | 3 => TagDirection::Pingpong,
            _ => TagDirection::Forward,
        };
        tags.push(TagMeta {
            name: if raw_name.is_empty() {
                format!("tag_{}", tags.len())
            } else {
                raw_name
            },
            from,
            to,
            direction,
        });
    }
    Ok(())
}

fn blend_from_ase_id(id: u16) -> raster::Blend {
    match id {
        1 => raster::Blend::Multiply,
        2 => raster::Blend::Screen,
        3 => raster::Blend::Overlay,
        4 => raster::Blend::Darken,
        5 => raster::Blend::Lighten,
        6 => raster::Blend::ColorDodge,
        7 => raster::Blend::ColorBurn,
        8 => raster::Blend::HardLight,
        9 => raster::Blend::SoftLight,
        10 => raster::Blend::Difference,
        11 => raster::Blend::Exclusion,
        16 => raster::Blend::Add,
        17 => raster::Blend::Subtract,
        _ => raster::Blend::Normal,
    }
}

fn expand_pixels_to_rgba(
    raw: &[u8],
    color_depth: u16,
    palette: &[[u8; 4]],
    transparent_index: u8,
    is_background: bool,
) -> Result<Vec<u8>, String> {
    Ok(match color_depth {
        32 => raw.to_vec(),
        16 => {
            let mut out = Vec::with_capacity(raw.len() * 2);
            for &[v, a] in raw.as_chunks::<2>().0 {
                out.extend_from_slice(&[v, v, v, a]);
            }
            out
        }
        8 => {
            let mut out = Vec::with_capacity(raw.len() * 4);
            for &idx in raw {
                if !is_background && idx == transparent_index {
                    out.extend_from_slice(&[0, 0, 0, 0]);
                } else if let Some(color) = palette.get(usize::from(idx)) {
                    out.extend_from_slice(color);
                } else {
                    return Err(format!("undefined palette color {idx}"));
                }
            }
            out
        }
        _ => return Err("invalid color depth".into()),
    })
}

#[allow(clippy::too_many_arguments)]
fn blit_crop_onto_canvas(
    canvas_w: u32,
    canvas_h: u32,
    cel_x: i16,
    cel_y: i16,
    crop_w: u16,
    crop_h: u16,
    rgba: &[u8],
    cel_opacity: u8,
) -> Option<RgbaImage> {
    if cel_opacity == 0 {
        return None;
    }
    let mut img = RgbaImage::new(canvas_w, canvas_h);
    let mut any_opaque = false;
    let cw = i32::from(crop_w);
    let ch = i32::from(crop_h);
    let ox = i32::from(cel_x);
    let oy = i32::from(cel_y);
    let max_x = canvas_w as i32;
    let max_y = canvas_h as i32;

    for sy in 0..ch {
        let dy = oy + sy;
        if dy < 0 || dy >= max_y {
            continue;
        }
        for sx in 0..cw {
            let dx = ox + sx;
            if dx < 0 || dx >= max_x {
                continue;
            }
            let off = ((sy as usize) * (cw as usize) + (sx as usize)) * 4;
            let a_raw = rgba[off + 3];
            if a_raw == 0 {
                continue;
            }
            let a = if cel_opacity == 255 {
                a_raw
            } else {
                ((u16::from(a_raw) * u16::from(cel_opacity) + 127) / 255) as u8
            };
            if a > 0 {
                any_opaque = true;
                img.put_pixel(
                    dx as u32,
                    dy as u32,
                    Rgba([rgba[off], rgba[off + 1], rgba[off + 2], a]),
                );
            }
        }
    }
    any_opaque.then_some(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-built fixture, independent of the encoder. Frame 1 links to the
    // single indexed pixel in frame 0, moves it and changes the palette.
    fn linked() -> Vec<u8> {
        fn chunk(kind: u16, body: Vec<u8>) -> Vec<u8> {
            let mut out = ((6 + body.len()) as u32).to_le_bytes().to_vec();
            out.extend(kind.to_le_bytes());
            out.extend(body);
            out
        }
        let mut out = vec![0; 128];
        for (offset, word) in [(4, 0xa5e0u16), (6, 2), (8, 3), (10, 1), (12, 8), (14, 1)] {
            out[offset..offset + 2].copy_from_slice(&word.to_le_bytes());
        }
        for i in 0..2u8 {
            let mut chunks = Vec::new();
            if i == 0 {
                let mut layer = vec![0; 16];
                layer[0] = 1;
                layer[12] = 255;
                layer.extend([3, 0, b'i', b'n', b'k']);
                chunks.push(chunk(0x2004, layer));
            }
            let mut cel = vec![0; 16];
            cel[2] = i * 2;
            cel[6] = 255;
            cel[7] = i;
            if i == 0 {
                cel.extend([1, 0, 1, 0, 1]);
            } else {
                cel.extend([0, 0]);
            }
            chunks.push(chunk(0x2005, cel));
            let mut palette = vec![0; 20];
            palette[0] = 2;
            palette[4] = 1;
            palette[8] = 1;
            palette.extend([0, 0, 10 + i, 20, 30, 255]);
            chunks.push(chunk(0x2019, palette));
            let mut frame = vec![0; 16];
            frame[4..6].copy_from_slice(&0xf1fau16.to_le_bytes());
            frame[6] = chunks.len() as u8;
            frame[8] = 60 + i;
            frame.extend(chunks.into_iter().flatten());
            let size = frame.len() as u32;
            frame[0..4].copy_from_slice(&size.to_le_bytes());
            out.extend(frame);
        }
        let size = out.len() as u32;
        out[0..4].copy_from_slice(&size.to_le_bytes());
        out
    }

    #[test]
    fn linked_cels_follow_position_and_palette_at_display_time() {
        let input = Imported::aseprite("link", &linked()).unwrap();
        let doc = input.document;
        assert_eq!(doc.meta().layers[0].name, "ink");
        assert_eq!(doc.meta().frames[1].duration_ms, 61);
        assert_eq!(doc.flatten(0).get_pixel(0, 0).0, [10, 20, 30, 255]);
        assert_eq!(doc.flatten(1).get_pixel(0, 0).0, [0; 4]);
        assert_eq!(doc.flatten(1).get_pixel(2, 0).0, [11, 20, 30, 255]);
        assert!(!input.warnings.is_empty());
    }

    #[test]
    fn truncated_or_oversized_files_are_rejected() {
        let bytes = linked();
        for end in 4..bytes.len() {
            let mut prefix = bytes[..end].to_vec();
            prefix[..4].copy_from_slice(&(end as u32).to_le_bytes());
            assert!(Imported::aseprite("bad", &prefix).is_err());
        }
        let mut bad = bytes;
        bad[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        assert!(Imported::aseprite("bad", &bad).is_err());
    }
}
