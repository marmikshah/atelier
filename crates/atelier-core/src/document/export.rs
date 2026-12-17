//! Engine-ready exports: spritesheet (+JSON sidecars), GIF and APNG.

use std::path::Path;

use image::{Rgba, RgbaImage};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::raster;

use super::{Document, publication::ExportStage};

/// PNG channel layout. RGB exports require a fully opaque rendered sheet.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PngColorMode {
    #[default]
    Rgba,
    Rgb,
}

impl PngColorMode {
    const fn pixel_format(self) -> &'static str {
        match self {
            Self::Rgba => "RGBA8888",
            Self::Rgb => "RGB888",
        }
    }
}

fn save_sheet_png(sheet: &RgbaImage, out: &Path, color_mode: PngColorMode) -> Result<(), String> {
    // Validate before opening the output so a failed RGB export cannot replace
    // a previously exported asset or leave a partial PNG behind.
    let rgb = if color_mode == PngColorMode::Rgb {
        if let Some((x, y, pixel)) = sheet.enumerate_pixels().find(|(_, _, p)| p.0[3] != 255) {
            return Err(format!(
                "RGB PNG export requires fully opaque pixels; pixel ({x}, {y}) has alpha {}",
                pixel.0[3]
            ));
        }
        Some(
            sheet
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| p[..3].iter().copied())
                .collect::<Vec<u8>>(),
        )
    } else {
        None
    };
    let file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let mut encoder =
        png::Encoder::new(std::io::BufWriter::new(file), sheet.width(), sheet.height());
    encoder.set_color(match color_mode {
        PngColorMode::Rgba => png::ColorType::Rgba,
        PngColorMode::Rgb => png::ColorType::Rgb,
    });
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(rgb.as_deref().unwrap_or(sheet.as_raw()))
        .map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())
}

fn publish_sheet_bytes(
    sheet: &RgbaImage,
    out: &Path,
    sidecar_ext: &str,
    color_mode: PngColorMode,
    sidecar_bytes: &[u8],
) -> Result<(), String> {
    if out
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(sidecar_ext))
    {
        return Err(format!(
            "sheet output collides with its .{sidecar_ext} sidecar"
        ));
    }
    let stage = ExportStage::new(out)
        .map_err(|error| format!("cannot stage '{}': {error}", out.display()))?;
    save_sheet_png(sheet, &stage.path("sheet.png"), color_mode)?;
    std::fs::write(stage.path("sheet.json"), sidecar_bytes).map_err(|error| error.to_string())?;
    stage
        .publish_sheet(out, &out.with_extension(sidecar_ext))
        .map_err(|error| format!("cannot publish '{}': {error}", out.display()))
}

fn publish_sheet(
    sheet: &RgbaImage,
    out: &Path,
    color_mode: PngColorMode,
    metadata: &Value,
) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(metadata).map_err(|error| error.to_string())?;
    publish_sheet_bytes(sheet, out, "json", color_mode, &bytes)
}

impl Document {
    /// Render the horizontal spritesheet image (every frame side by side,
    /// nearest-neighbour scaled). Returns `(sheet, frame_w, frame_h)`, or an
    /// error if the strip's dimensions overflow `u32` — a many-frames × high
    /// scale sheet can otherwise wrap to a garbage-sized buffer.
    pub(super) fn sheet_image(&self, scale: u32) -> Result<(RgbaImage, u32, u32), String> {
        let n = self.meta.frames.len() as u64;
        let scale = scale.max(1) as u64;
        let frame_w = self.meta.w as u64 * scale;
        let frame_h = self.meta.h as u64 * scale;
        let strip_w = frame_w
            .checked_mul(n)
            .ok_or_else(|| format!("spritesheet width overflows: {n} frames × {frame_w}px"))?;
        let (strip_w, fh) = raster::checked_rgba_dimensions("spritesheet", strip_w, frame_h)?;
        let fw = u32::try_from(frame_w).map_err(|_| "spritesheet frame width overflows")?;
        let mut sheet = RgbaImage::from_pixel(strip_w, fh, Rgba([0, 0, 0, 0]));
        for f in 0..self.meta.frames.len() {
            let mut img = self.flatten(f);
            if scale > 1 {
                img = image::imageops::resize(&img, fw, fh, image::imageops::FilterType::Nearest);
            }
            image::imageops::replace(&mut sheet, &img, (f as u32 * fw) as i64, 0);
        }
        Ok((sheet, fw, fh))
    }

    /// Export a PNG sheet with native metadata, optionally requiring RGB.
    pub fn export_sheet_with_color_mode(
        &self,
        out: &Path,
        scale: u32,
        color_mode: PngColorMode,
    ) -> Result<Value, String> {
        let n = self.meta.frames.len();
        let (sheet, fw, fh) = self.sheet_image(scale)?;
        let frames: Vec<Value> = self
            .meta
            .frames
            .iter()
            .enumerate()
            .map(|(i, fr)| {
                let mut value = json!(fr);
                if fr.game.is_some() {
                    value["game_scale"] = json!(scale);
                }
                value["rect"] = json!([i as u32 * fw, 0, fw, fh]);
                value
            })
            .collect();
        let tags: Vec<Value> = self
            .meta
            .tags
            .iter()
            .map(|t| json!({"name": t.name, "from": t.from, "to": t.to, "direction": t.direction}))
            .collect();
        let meta = json!({
            "path": out.to_string_lossy(), "frame_w": fw, "frame_h": fh,
            "count": n, "frames": frames, "tags": tags, "palette": self.meta.palette,
            "color_mode": color_mode, "format": color_mode.pixel_format(),
        });
        publish_sheet(&sheet, out, color_mode, &meta)?;
        Ok(meta)
    }

    /// Export a PNG sheet with the standard hash sprite-JSON sidecar used by
    /// game engines, optionally requiring RGB channels.
    pub fn export_sheet_std_with_color_mode(
        &self,
        out: &Path,
        scale: u32,
        color_mode: PngColorMode,
    ) -> Result<Value, String> {
        let (sheet, fw, fh) = self.sheet_image(scale)?;
        let stem = out
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| self.meta.name.clone());
        let image_name = out
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("{stem}.png"));
        let mut frames = serde_json::Map::new();
        for (i, fr) in self.meta.frames.iter().enumerate() {
            let mut value = json!({
                "frame": {"x": i as u32 * fw, "y": 0, "w": fw, "h": fh},
                "rotated": false,
                "trimmed": false,
                "spriteSourceSize": {"x": 0, "y": 0, "w": fw, "h": fh},
                "sourceSize": {"w": fw, "h": fh},
                "duration": fr.duration_ms,
            });
            if let Some(game) = &fr.game {
                value["game"] = json!(game);
                value["game_scale"] = json!(scale);
            }
            frames.insert(format!("{stem} {i}"), value);
        }
        let frame_tags: Vec<Value> = self
            .meta
            .tags
            .iter()
            .map(|t| json!({"name": t.name, "from": t.from, "to": t.to, "direction": t.direction}))
            .collect();
        let meta = json!({
            "frames": frames,
            "meta": {
                "app": "atelier",
                "version": env!("CARGO_PKG_VERSION"),
                "image": image_name,
                "format": color_mode.pixel_format(),
                "size": {"w": sheet.width(), "h": sheet.height()},
                "scale": "1",
                "frameTags": frame_tags,
            },
        });
        publish_sheet(&sheet, out, color_mode, &meta)?;
        Ok(json!({
            "path": out.to_string_lossy(),
            "meta_path": out.with_extension("json").to_string_lossy(),
            "meta_format": "standard",
            "count": self.meta.frames.len(),
            "frame_w": fw,
            "frame_h": fh,
            "color_mode": color_mode,
        }))
    }

    /// Export an animated GIF. Plays `tag`'s sequence (honouring direction) or
    /// the whole timeline when `tag` is None. Returns the number of frames
    /// actually emitted (a pingpong tag emits more than its source range).
    pub fn export_gif(&self, out: &Path, scale: u32, tag: Option<&str>) -> Result<usize, String> {
        use image::codecs::gif::{GifEncoder, Repeat};
        use image::{Delay, Frame};
        let seq = self.play_sequence(tag)?;
        let scale = scale.max(1) as u64;
        let (frame_w, frame_h) = raster::checked_rgba_dimensions(
            "GIF frame",
            self.meta.w as u64 * scale,
            self.meta.h as u64 * scale,
        )?;
        // Build ONE palette across every frame and snap each frame to it before
        // encoding. The image crate quantizes each frame independently, so on
        // multi-colour art it picks a different 256-subset per frame — the
        // source of GIF inter-frame flicker. A shared palette (the locked one,
        // else a median-cut over all frames) makes the colours identical
        // frame-to-frame, so motion is the only thing that changes.
        let global: Vec<[u8; 4]> = if !self.meta.palette.is_empty() {
            self.meta.palette.clone()
        } else {
            // Count per distinct colour (BTreeMap = sorted, so the weighted
            // cut sees a deterministic order) instead of a per-pixel Vec —
            // same cut, far less memory on large frames.
            let mut counts: std::collections::BTreeMap<[u8; 3], u64> =
                std::collections::BTreeMap::new();
            for &f in &seq {
                for p in self.flatten(f).pixels() {
                    if p.0[3] > 0 {
                        *counts.entry([p.0[0], p.0[1], p.0[2]]).or_insert(0) += 1;
                    }
                }
            }
            if counts.is_empty() {
                Vec::new()
            } else {
                let pairs: Vec<([u8; 3], u64)> = counts.into_iter().collect();
                raster::median_cut_weighted(&pairs, 256, &[])
            }
        };
        let mut lab = raster::PaletteLab::new(&global);
        let stage = ExportStage::new(out).map_err(|error| error.to_string())?;
        let staged = stage.path("animation.gif");
        let file = std::fs::File::create_new(&staged).map_err(|error| error.to_string())?;
        let mut writer = std::io::BufWriter::new(file);
        let mut enc = GifEncoder::new(&mut writer);
        enc.set_repeat(Repeat::Infinite)
            .map_err(|e| e.to_string())?;
        for &f in &seq {
            let mut img = self.flatten(f);
            if !global.is_empty() {
                for p in img.pixels_mut() {
                    if p.0[3] > 0
                        && let Some(i) = lab.nearest(p.0)
                    {
                        let c = lab.color(i);
                        *p = Rgba([c[0], c[1], c[2], p.0[3]]);
                    }
                }
            }
            if scale > 1 {
                img = image::imageops::resize(
                    &img,
                    frame_w,
                    frame_h,
                    image::imageops::FilterType::Nearest,
                );
            }
            // GIF frame delay is u16 centiseconds — cap at the format's ceiling
            // (~655s) instead of truncating into a wrapped, faster frame.
            let ms = self.meta.frames[f].duration_ms.min(655_350);
            let delay = Delay::from_numer_denom_ms(ms, 1);
            enc.encode_frame(Frame::from_parts(img, 0, 0, delay))
                .map_err(|e| e.to_string())?;
        }
        drop(enc); // Finish the GIF trailer before flushing and publishing the file.
        std::io::Write::flush(&mut writer).map_err(|error| error.to_string())?;
        drop(writer);
        stage
            .publish_file(&staged, out)
            .map_err(|error| error.to_string())?;
        Ok(seq.len())
    }

    /// Export an animated PNG (APNG) — the lossless, full-alpha sibling of
    /// `export_gif` (GIF is 256 colours with 1-bit alpha). Plays `tag`'s sequence
    /// (honouring direction) or the whole timeline when `tag` is None;
    /// nearest-neighbour `scale`; per-frame delay is `duration_ms` (in 1/1000s, or
    /// 1/100s for delays beyond 65s). Returns the number of frames emitted (a
    /// pingpong tag emits more than its range).
    pub fn export_apng(&self, out: &Path, scale: u32, tag: Option<&str>) -> Result<usize, String> {
        let seq = self.play_sequence(tag)?;
        if seq.is_empty() {
            return Err("nothing to export: document has no frames".into());
        }
        let sc = scale.max(1) as u64;
        let (w, h) = raster::checked_rgba_dimensions(
            "APNG frame",
            self.meta.w as u64 * sc,
            self.meta.h as u64 * sc,
        )?;
        let frame_count = u32::try_from(seq.len())
            .map_err(|_| format!("APNG has too many frames: {}", seq.len()))?;
        let stage = ExportStage::new(out).map_err(|e| e.to_string())?;
        let staged = stage.path("animation.png");
        let file = std::fs::File::create_new(&staged).map_err(|e| e.to_string())?;
        let mut output = std::io::BufWriter::new(file);
        let mut enc = png::Encoder::new(&mut output, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_animated(frame_count, 0)
            .map_err(|e| e.to_string())?;
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        for &f in &seq {
            let mut img = self.flatten(f);
            if sc > 1 {
                img = image::imageops::resize(&img, w, h, image::imageops::FilterType::Nearest);
            }
            // PNG frame delay is a u16/u16 rational; pick a denominator that fits:
            // ms/1000 while it fits in u16, else centiseconds/100 (capped at u16).
            let ms = self.meta.frames[f].duration_ms;
            let (num, den) = if ms <= u16::MAX as u32 {
                (ms as u16, 1000)
            } else {
                ((ms / 10).min(u16::MAX as u32) as u16, 100)
            };
            writer
                .set_frame_delay(num, den)
                .map_err(|e| e.to_string())?;
            writer
                .write_image_data(img.as_raw())
                .map_err(|e| e.to_string())?;
        }
        writer.finish().map_err(|e| e.to_string())?;
        std::io::Write::flush(&mut output).map_err(|e| e.to_string())?;
        drop(output);
        stage
            .publish_file(&staged, out)
            .map_err(|e| e.to_string())?;
        Ok(seq.len())
    }

    /// Export a PNG spritesheet paired with a Godot 4 `SpriteFrames` (`.tres`)
    /// resource sidecar (`AtlasTexture` regions, per-frame relative durations,
    /// and every animation `tag` ready to drop into an `AnimatedSprite2D`).
    pub fn export_sheet_godot_with_color_mode(
        &self,
        out: &Path,
        scale: u32,
        color_mode: PngColorMode,
    ) -> Result<Value, String> {
        let (sheet, fw, fh) = self.sheet_image(scale)?;
        let stem = out
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| self.meta.name.clone());
        let image_name = out
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("{stem}.png"));
        let n = self.meta.frames.len();
        let load_steps = 1 + n;

        let mut tres = String::with_capacity(512 + n * 160);
        tres.push_str(&format!(
            "[gd_resource type=\"SpriteFrames\" load_steps={load_steps} format=3]\n\n"
        ));
        tres.push_str(&format!(
            "[ext_resource type=\"Texture2D\" path=\"{}\" id=\"1_sheet\"]\n\n",
            escape_gd_str(&image_name)
        ));
        for i in 0..n {
            let x = i as u32 * fw;
            tres.push_str(&format!(
                "[sub_resource type=\"AtlasTexture\" id=\"AtlasTexture_{i}\"]\n\
                 atlas = ExtResource(\"1_sheet\")\n\
                 region = Rect2({x}, 0, {fw}, {fh})\n\n"
            ));
        }

        let mut anim_specs: Vec<(String, Vec<usize>)> = Vec::new();
        let mut has_default = false;
        for tag in &self.meta.tags {
            if tag.name == "default" {
                has_default = true;
            }
            anim_specs.push((tag.name.clone(), self.play_sequence(Some(&tag.name))?));
        }
        if !has_default {
            anim_specs.insert(0, ("default".to_owned(), (0..n).collect()));
        }

        tres.push_str("[resource]\nanimations = [");
        for (ai, (aname, seq)) in anim_specs.iter().enumerate() {
            if ai > 0 {
                tres.push_str(", ");
            }
            let base_ms = seq
                .first()
                .map(|&f| self.meta.frames[f].duration_ms.max(1))
                .unwrap_or(100);
            let fps = (1000.0 / f64::from(base_ms) * 100.0).round() / 100.0;
            tres.push_str("{\n\"frames\": [");
            for (fi, &frame_idx) in seq.iter().enumerate() {
                if fi > 0 {
                    tres.push_str(", ");
                }
                let dur_ms = self.meta.frames[frame_idx].duration_ms.max(1);
                let rel_dur = (f64::from(dur_ms) / f64::from(base_ms) * 100.0).round() / 100.0;
                tres.push_str(&format!(
                    "{{\n\"duration\": {rel_dur:.2},\n\"texture\": SubResource(\"AtlasTexture_{frame_idx}\")\n}}"
                ));
            }
            tres.push_str(&format!(
                "],\n\"loop\": true,\n\"name\": &\"{}\",\n\"speed\": {fps:.2}\n}}",
                escape_gd_str(aname)
            ));
        }
        tres.push_str("]\n");

        publish_sheet_bytes(&sheet, out, "tres", color_mode, tres.as_bytes())?;
        Ok(json!({
            "path": out.to_string_lossy(),
            "meta_path": out.with_extension("tres").to_string_lossy(),
            "meta_format": "godot",
            "animations": anim_specs.len(),
            "count": n,
            "frame_w": fw,
            "frame_h": fh,
            "color_mode": color_mode,
        }))
    }

    /// Export a spec-compliant 32-bit RGBA `.ase` / `.aseprite` binary file
    /// preserving all layers (visibility, opacity, blend mode, names), locked
    /// palette swatches, per-frame durations, animation tags, and automatically
    /// deduplicated Linked Cels (`cel_type = 1`) for repeated/static cels.
    pub fn export_aseprite(&self, out: &Path) -> Result<Value, String> {
        let w = u16::try_from(self.meta.w)
            .map_err(|_| format!("canvas width {} exceeds .aseprite u16 limit", self.meta.w))?;
        let h = u16::try_from(self.meta.h)
            .map_err(|_| format!("canvas height {} exceeds .aseprite u16 limit", self.meta.h))?;
        let num_frames = u16::try_from(self.meta.frames.len()).map_err(|_| {
            format!(
                "frame count {} exceeds .aseprite u16 limit",
                self.meta.frames.len()
            )
        })?;
        if num_frames == 0 {
            return Err("nothing to export: document has no frames".into());
        }

        let mut frames_buf: Vec<u8> = Vec::new();
        let mut emitted_cels = 0usize;
        let mut linked_cels = 0usize;

        // Per layer: previously emitted non-empty tight cels `(frame_idx, tx, ty, tw, th, raw_rgba)`
        // so identical cels across frames emit native Aseprite Linked Cels (`cel_type = 1`).
        type SavedCel = (u16, i16, i16, u16, u16, Vec<u8>);
        let mut history: Vec<Vec<SavedCel>> = vec![Vec::new(); self.meta.layers.len()];

        for (fi, frame_meta) in self.meta.frames.iter().enumerate() {
            let mut chunks: Vec<Vec<u8>> = Vec::new();

            if fi == 0 {
                // 1. sRGB Color Profile Chunk (0x2007)
                let mut cp = Vec::with_capacity(14);
                cp.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (sRGB)
                cp.extend_from_slice(&0u16.to_le_bytes()); // flags
                cp.extend_from_slice(&0u32.to_le_bytes()); // fixed gamma
                cp.extend_from_slice(&[0u8; 8]); // reserved
                chunks.push(pack_ase_chunk(0x2007, &cp));

                // 2. Palette Chunk (0x2019) + legacy 0x0004 packet when palette is locked
                if !self.meta.palette.is_empty() {
                    let count = self.meta.palette.len().min(256);
                    let mut pal = Vec::with_capacity(20 + count * 6);
                    pal.extend_from_slice(&(count as u32).to_le_bytes());
                    pal.extend_from_slice(&0u32.to_le_bytes());
                    pal.extend_from_slice(&((count - 1) as u32).to_le_bytes());
                    pal.extend_from_slice(&[0u8; 8]);
                    for c in self.meta.palette.iter().take(count) {
                        pal.extend_from_slice(&0u16.to_le_bytes()); // entry flags
                        pal.extend_from_slice(c); // R, G, B, A
                    }
                    chunks.push(pack_ase_chunk(0x2019, &pal));

                    let mut old_pal = Vec::with_capacity(4 + count * 3);
                    old_pal.extend_from_slice(&1u16.to_le_bytes()); // 1 packet
                    old_pal.push(0); // skip 0
                    old_pal.push(if count == 256 { 0 } else { count as u8 });
                    for c in self.meta.palette.iter().take(count) {
                        old_pal.extend_from_slice(&[c[0], c[1], c[2]]);
                    }
                    chunks.push(pack_ase_chunk(0x0004, &old_pal));
                }

                // 3. Layer Chunks (0x2004)
                for layer in &self.meta.layers {
                    let flags: u16 = if layer.visible { 1 | 2 } else { 2 };
                    let blend_id = ase_blend_mode(layer.blend);
                    let mut lc = Vec::with_capacity(18 + layer.name.len());
                    lc.extend_from_slice(&flags.to_le_bytes());
                    lc.extend_from_slice(&0u16.to_le_bytes()); // normal image layer
                    lc.extend_from_slice(&0u16.to_le_bytes()); // child level 0
                    lc.extend_from_slice(&0u16.to_le_bytes()); // default w
                    lc.extend_from_slice(&0u16.to_le_bytes()); // default h
                    lc.extend_from_slice(&blend_id.to_le_bytes());
                    lc.push(layer.opacity);
                    lc.extend_from_slice(&[0u8; 3]); // reserved
                    push_ase_string(&layer.name, &mut lc);
                    chunks.push(pack_ase_chunk(0x2004, &lc));
                }

                // 4. Tags Chunk (0x2018)
                if !self.meta.tags.is_empty() {
                    let tcount = u16::try_from(self.meta.tags.len())
                        .map_err(|_| "too many tags for .aseprite export")?;
                    let mut tc = Vec::with_capacity(10 + self.meta.tags.len() * 24);
                    tc.extend_from_slice(&tcount.to_le_bytes());
                    tc.extend_from_slice(&[0u8; 8]);
                    for tag in &self.meta.tags {
                        let from = u16::try_from(tag.from).unwrap_or(u16::MAX);
                        let to = u16::try_from(tag.to).unwrap_or(u16::MAX);
                        let dir: u8 = match tag.direction {
                            super::TagDirection::Forward => 0,
                            super::TagDirection::Reverse => 1,
                            super::TagDirection::Pingpong => 2,
                        };
                        tc.extend_from_slice(&from.to_le_bytes());
                        tc.extend_from_slice(&to.to_le_bytes());
                        tc.push(dir);
                        tc.extend_from_slice(&0u16.to_le_bytes()); // repeat = infinite
                        tc.extend_from_slice(&[0u8; 6]); // reserved
                        tc.extend_from_slice(&[0x64, 0x95, 0xED]); // tag badge RGB
                        tc.push(0); // extra byte
                        push_ase_string(&tag.name, &mut tc);
                    }
                    chunks.push(pack_ase_chunk(0x2018, &tc));
                }
            }

            // 5. Cel Chunks (0x2005)
            for (li, layer_history) in history.iter_mut().enumerate() {
                let Some((tx, ty, tw, th, raw)) = tight_opaque_cel_crop(&self.cel_full(li, fi))
                else {
                    continue;
                };
                emitted_cels += 1;

                if let Some((ref_frame, _, _, _, _, _)) =
                    layer_history.iter().find(|(_, px, py, pw, ph, praw)| {
                        *px == tx && *py == ty && *pw == tw && *ph == th && *praw == raw
                    })
                {
                    // Linked Cel (`cel_type = 1`)
                    linked_cels += 1;
                    let mut cc = Vec::with_capacity(18);
                    cc.extend_from_slice(&(li as u16).to_le_bytes());
                    cc.extend_from_slice(&tx.to_le_bytes());
                    cc.extend_from_slice(&ty.to_le_bytes());
                    cc.push(255); // cel opacity
                    cc.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (Linked)
                    cc.extend_from_slice(&0i16.to_le_bytes()); // z-index
                    cc.extend_from_slice(&[0u8; 5]);
                    cc.extend_from_slice(&ref_frame.to_le_bytes());
                    chunks.push(pack_ase_chunk(0x2005, &cc));
                } else {
                    // Compressed Image Cel (`cel_type = 2`, RFC 1950 zlib stream)
                    let zdata = zlib_store_compress(&raw);
                    let mut cc = Vec::with_capacity(20 + zdata.len());
                    cc.extend_from_slice(&(li as u16).to_le_bytes());
                    cc.extend_from_slice(&tx.to_le_bytes());
                    cc.extend_from_slice(&ty.to_le_bytes());
                    cc.push(255); // cel opacity
                    cc.extend_from_slice(&2u16.to_le_bytes()); // type = 2 (Compressed Image)
                    cc.extend_from_slice(&0i16.to_le_bytes()); // z-index
                    cc.extend_from_slice(&[0u8; 5]);
                    cc.extend_from_slice(&tw.to_le_bytes());
                    cc.extend_from_slice(&th.to_le_bytes());
                    cc.extend_from_slice(&zdata);
                    chunks.push(pack_ase_chunk(0x2005, &cc));
                    layer_history.push((fi as u16, tx, ty, tw, th, raw));
                }
            }

            let chunk_bytes: usize = chunks.iter().map(Vec::len).sum();
            let frame_size =
                u32::try_from(16 + chunk_bytes).map_err(|_| ".aseprite frame exceeds 4 GiB")?;
            let chunk_count = u32::try_from(chunks.len()).unwrap_or(u32::MAX);
            let old_chunks = u16::try_from(chunks.len()).unwrap_or(0xFFFF);
            let dur_ms = u16::try_from(frame_meta.duration_ms.clamp(1, u32::from(u16::MAX)))
                .unwrap_or(u16::MAX);

            frames_buf.extend_from_slice(&frame_size.to_le_bytes());
            frames_buf.extend_from_slice(&0xF1FAu16.to_le_bytes());
            frames_buf.extend_from_slice(&old_chunks.to_le_bytes());
            frames_buf.extend_from_slice(&dur_ms.to_le_bytes());
            frames_buf.extend_from_slice(&[0u8; 2]);
            frames_buf.extend_from_slice(&chunk_count.to_le_bytes());
            for ch in chunks {
                frames_buf.extend_from_slice(&ch);
            }
        }

        let total_size =
            u32::try_from(128 + frames_buf.len()).map_err(|_| ".aseprite file exceeds 4 GiB")?;
        let first_speed =
            u16::try_from(self.meta.frames[0].duration_ms.min(u32::from(u16::MAX))).unwrap_or(100);

        let mut file_buf = Vec::with_capacity(128 + frames_buf.len());
        let mut header = [0u8; 128];
        header[0..4].copy_from_slice(&total_size.to_le_bytes());
        header[4..6].copy_from_slice(&0xA5E0u16.to_le_bytes());
        header[6..8].copy_from_slice(&num_frames.to_le_bytes());
        header[8..10].copy_from_slice(&w.to_le_bytes());
        header[10..12].copy_from_slice(&h.to_le_bytes());
        header[12..14].copy_from_slice(&32u16.to_le_bytes()); // 32-bit RGBA
        header[14..18].copy_from_slice(&1u32.to_le_bytes()); // layer opacity valid
        header[18..20].copy_from_slice(&first_speed.to_le_bytes());
        header[32..34].copy_from_slice(&(self.meta.palette.len().min(256) as u16).to_le_bytes());
        header[34] = 1; // pixel width 1
        header[35] = 1; // pixel height 1
        file_buf.extend_from_slice(&header);
        file_buf.extend_from_slice(&frames_buf);

        super::publication::write_export_bytes(out, &file_buf)
            .map_err(|e| format!("cannot write '{}': {e}", out.display()))?;

        Ok(json!({
            "path": out.to_string_lossy(),
            "format": "aseprite",
            "w": self.meta.w,
            "h": self.meta.h,
            "layers": self.meta.layers.len(),
            "frames": self.meta.frames.len(),
            "cels": emitted_cels,
            "linked_cels": linked_cels,
            "tags": self.meta.tags.len(),
            "palette_colors": self.meta.palette.len(),
            "bytes": file_buf.len(),
        }))
    }
}

fn escape_gd_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

fn pack_ase_chunk(chunk_type: u16, payload: &[u8]) -> Vec<u8> {
    let size = (6 + payload.len()) as u32;
    let mut out = Vec::with_capacity(6 + payload.len());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&chunk_type.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn push_ase_string(s: &str, out: &mut Vec<u8>) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(usize::from(u16::MAX));
    out.extend_from_slice(&(len as u16).to_le_bytes());
    out.extend_from_slice(&bytes[..len]);
}

fn ase_blend_mode(blend: raster::Blend) -> u16 {
    match blend {
        raster::Blend::Normal => 0,
        raster::Blend::Multiply => 1,
        raster::Blend::Screen => 2,
        raster::Blend::Overlay => 3,
        raster::Blend::Darken => 4,
        raster::Blend::Lighten => 5,
        raster::Blend::ColorDodge => 6,
        raster::Blend::ColorBurn => 7,
        raster::Blend::HardLight => 8,
        raster::Blend::SoftLight => 9,
        raster::Blend::Difference => 10,
        raster::Blend::Exclusion => 11,
        raster::Blend::Add => 16,
        raster::Blend::Subtract => 17,
    }
}

fn tight_opaque_cel_crop(img: &RgbaImage) -> Option<(i16, i16, u16, u16, Vec<u8>)> {
    let (mut min_x, mut min_y) = (u32::MAX, u32::MAX);
    let (mut max_x, mut max_y) = (0u32, 0u32);
    let mut any = false;
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] > 0 {
            any = true;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    if !any {
        return None;
    }
    let tw = (max_x - min_x + 1) as u16;
    let th = (max_y - min_y + 1) as u16;
    let mut raw = Vec::with_capacity(usize::from(tw) * usize::from(th) * 4);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            raw.extend_from_slice(&img.get_pixel(x, y).0);
        }
    }
    Some((min_x as i16, min_y as i16, tw, th, raw))
}

/// Encode `data` as a valid RFC 1950 `zlib` stream using RFC 1951 stored DEFLATE
/// blocks + Adler-32 trailer (zero external dependencies, universally readable
/// by Aseprite, LibreSprite, `flate2`, and Python `zlib.decompress`).
fn zlib_store_compress(data: &[u8]) -> Vec<u8> {
    let chunks = data.len().div_ceil(65_535).max(1);
    let mut out = Vec::with_capacity(2 + chunks * 5 + data.len() + 4);
    // CMF = 0x78 (DEFLATE, 32K window), FLG = 0x01 ((0x78 * 256 + 0x01) % 31 == 0)
    out.extend_from_slice(&[0x78, 0x01]);
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    } else {
        let mut offset = 0;
        while offset < data.len() {
            let end = (offset + 65_535).min(data.len());
            let slice = &data[offset..end];
            let is_final = end == data.len();
            out.push(u8::from(is_final)); // BFINAL | BTYPE=00
            let len = slice.len() as u16;
            let nlen = !len;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&nlen.to_le_bytes());
            out.extend_from_slice(slice);
            offset = end;
        }
    }
    // Adler-32 checksum in big-endian (network) byte order per RFC 1950
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for chunk in data.chunks(5552) {
        for &b in chunk {
            s1 += u32::from(b);
            s2 += s1;
        }
        s1 %= 65_521;
        s2 %= 65_521;
    }
    let adler = (s2 << 16) | s1;
    out.extend_from_slice(&adler.to_be_bytes());
    out
}
