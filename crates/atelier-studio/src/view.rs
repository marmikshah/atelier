//! The see-tools: `look` (the agent's primary eye — a flattened frame or an
//! analysis view of it, with measured stats) and `contact_sheet` (the
//! animator's flip-test). Image-returning methods hand back raw PNG bytes; the
//! server wraps them as inline MCP image content so the pixels arrive in the
//! same turn.

use image::{Rgba, RgbaImage};
use serde_json::{Value, json};

use super::analysis::MAX_TRACKED_DISTINCT_COLORS;
use super::craft::{MID_MAX, SHADOW_MAX, crop_region};
use super::{LookBackground, LookMode, Studio, encode_png, scale_nn};
use atelier_core::document::ValueView;
use atelier_core::raster;

/// Alpha-composite one pixel onto `img` (source-over) — for overlays that must
/// not erase the art underneath.
fn blend_put(img: &mut RgbaImage, x: i32, y: i32, c: [u8; 4]) {
    if x < 0 || y < 0 || x as u32 >= img.width() || y as u32 >= img.height() {
        return;
    }
    let d = img.get_pixel(x as u32, y as u32).0;
    // `composite_px` already applies the source pixel's alpha. The opacity
    // multiplier is an independent effect-level control, so using `c[3]` for
    // both squared translucent alpha (128 became roughly 64).
    let out = raster::composite_px(d, c, 1.0, raster::Blend::Normal);
    img.put_pixel(x as u32, y as u32, Rgba(out));
}

/// Draw a string with the built-in 3×5 glyph font onto a standalone image
/// (mirror of `Document::text`, but for previews/overlays). Returns the x pen
/// after the last glyph.
fn draw_label(img: &mut RgbaImage, x: i32, y: i32, text: &str, color: [u8; 4]) -> i32 {
    let advance = raster::GLYPH_W + 1;
    let mut pen = x;
    for ch in text.chars() {
        let bits = raster::glyph(ch);
        for gy in 0..raster::GLYPH_H {
            for gx in 0..raster::GLYPH_W {
                let bit = gy * raster::GLYPH_W + (raster::GLYPH_W - 1 - gx);
                if (bits >> bit) & 1 == 1 {
                    blend_put(img, pen + gx, y + gy, color);
                }
            }
        }
        pen += advance;
    }
    pen
}

/// Overlay a pixel-cell grid and coordinate ruler on a scaled preview. `ox,oy`
/// is the native origin of the (possibly cropped) view; `scale` the upscale
/// factor; `step` the native-pixel grid spacing.
fn overlay_grid(img: &mut RgbaImage, ox: i32, oy: i32, scale: u32, step: i32, coords: bool) {
    let step = step.max(1);
    let s = scale as i32;
    let (w, h) = (img.width() as i32, img.height() as i32);
    let line = [255, 0, 255, 70]; // magenta, faint — survives over any art
    // Vertical lines at every `step`-th native column boundary.
    let mut nx = ox - ox.rem_euclid(step);
    while (nx - ox) * s <= w {
        let sx = (nx - ox) * s;
        if sx >= 0 && sx < w {
            for y in 0..h {
                blend_put(img, sx, y, line);
            }
            if coords && nx % (step * 2) == 0 {
                draw_label(img, sx + 1, 0, &nx.to_string(), [255, 255, 0, 220]);
            }
        }
        nx += step;
    }
    let mut ny = oy - oy.rem_euclid(step);
    while (ny - oy) * s <= h {
        let sy = (ny - oy) * s;
        if sy >= 0 && sy < h {
            for x in 0..w {
                blend_put(img, x, sy, line);
            }
            if coords && ny % (step * 2) == 0 {
                draw_label(img, 0, sy + 1, &ny.to_string(), [255, 255, 0, 220]);
            }
        }
        ny += step;
    }
}

/// Value-mass + colour stats over the opaque pixels of a native image — the
/// numbers that go beside the inline preview so every look is also measured.
fn look_stats(img: &RgbaImage, bands: Option<u32>) -> Value {
    let (mut min, mut max, mut sum, mut n) = (255u8, 0u8, 0u64, 0u64);
    let (mut shadow, mut mid, mut light) = (0u64, 0u64, 0u64);
    let mut distinct = std::collections::HashSet::new();
    let mut distinct_truncated = false;
    // Optional per-band value coverage (the structure read for `bands`/`notan`,
    // the posterised views).
    let nb = bands.map(|b| b.max(2) as usize);
    let mut band_counts = nb.map(|b| vec![0u64; b]);
    for p in img.pixels() {
        if p.0[3] == 0 {
            continue;
        }
        let v = raster::luma(p.0);
        min = min.min(v);
        max = max.max(v);
        sum += v as u64;
        n += 1;
        if v < SHADOW_MAX {
            shadow += 1;
        } else if v < MID_MAX {
            mid += 1;
        } else {
            light += 1;
        }
        if let (Some(b), Some(counts)) = (nb, band_counts.as_mut()) {
            counts[(v as usize * b / 256).min(b - 1)] += 1;
        }
        let color = [p.0[0], p.0[1], p.0[2], p.0[3]];
        if distinct.len() < MAX_TRACKED_DISTINCT_COLORS {
            distinct.insert(color);
        } else if !distinct.contains(&color) {
            distinct_truncated = true;
        }
    }
    if n == 0 {
        return json!({
            "opaque_pixels": 0,
            "distinct_colors_at_least": 0,
            "distinct_colors_exact": true,
            "distinct_colors_truncated": false,
            "analysis_color_limit": MAX_TRACKED_DISTINCT_COLORS,
            "note": "empty — nothing opaque in view",
        });
    }
    let pct = |c: u64| (c as f64 / n as f64 * 1000.0).round() / 10.0;
    let distinct_colors = distinct.len() + usize::from(distinct_truncated);
    let mut out = json!({
        "opaque_pixels": n,
        "distinct_colors_at_least": distinct_colors,
        "distinct_colors_exact": !distinct_truncated,
        "distinct_colors_truncated": distinct_truncated,
        "analysis_color_limit": MAX_TRACKED_DISTINCT_COLORS,
        "value": {
            "min": min, "max": max,
            "mean": (sum as f64 / n as f64).round() as u32,
            "contrast": ((max - min) as f64 / 255.0 * 1000.0).round() / 1000.0,
        },
        // Value massing: a healthy read groups the canvas into a few clear
        // masses, not a soup. Even thirds is the soup-warning signal.
        "masses_pct": {"shadow": pct(shadow), "mid": pct(mid), "light": pct(light)},
    });
    if let Some(counts) = band_counts {
        out["band_pcts"] = json!(counts.iter().map(|c| pct(*c)).collect::<Vec<f64>>());
    }
    out
}

/// Repeat an image N×N — the seamlessness eyeball test for `doc_look` `tile`.
/// `look` clamps the caller's N to MAX_TILE before this: the output buffer is
/// (w·n)×(h·n), and an unclamped N was a memory-exhaustion abort.
pub(crate) const MAX_TILE: u32 = 16;

fn tile_image(img: &RgbaImage, n: u32) -> Result<RgbaImage, String> {
    let (w, h) = (img.width(), img.height());
    let (out_w, out_h) =
        raster::checked_rgba_dimensions("tiled preview", w as u64 * n as u64, h as u64 * n as u64)?;
    let mut out = RgbaImage::new(out_w, out_h);
    for ty in 0..n {
        for tx in 0..n {
            image::imageops::replace(&mut out, img, (tx * w) as i64, (ty * h) as i64);
        }
    }
    Ok(out)
}

/// Options for [`Studio::look`] — every knob has a sane default, so callers
/// name only what they change instead of threading twelve positionals.
#[derive(Clone, Default)]
pub struct LookOptions {
    /// Upscale factor; None = adaptive (~384px longest side).
    pub scale: Option<u32>,
    /// Crop region `[x0,y0,x1,y1]` in document pixels.
    pub region: Option<(i32, i32, i32, i32)>,
    /// render | value | bands | sat | hue | notan.
    pub mode: LookMode,
    /// Band count for bands mode (0 = default 4).
    pub bands: u32,
    /// Burn a pixel ruler into the upscale.
    pub grid: bool,
    /// Label the ruler with coordinates.
    pub coords: bool,
    /// Ghost neighbouring frames.
    pub onion: bool,
    /// Thumbnail bound for the longest side.
    pub max_size: Option<u32>,
    /// Repeat the result N×N (seam check).
    pub tile: Option<u32>,
    /// Also write the PNG here.
    pub out_path: Option<String>,
    /// Matte transparency for viewing: checker | dark | white. None keeps the
    /// alpha channel (most viewers show it on white, which hides light pixels).
    pub bg: Option<LookBackground>,
}

/// Composite `img` over an opaque backdrop: `checker` (two-tone transparency
/// grid, cells sized to read at the applied scale), `dark`, or `white`.
fn matte(img: &RgbaImage, bg: LookBackground, scale: u32) -> RgbaImage {
    let cell = (scale.max(1) * 4).max(4);
    let color_at = |x: u32, y: u32| -> [u8; 4] {
        match bg {
            LookBackground::Checker => {
                if ((x / cell) + (y / cell)).is_multiple_of(2) {
                    [58, 62, 76, 255]
                } else {
                    [40, 43, 54, 255]
                }
            }
            LookBackground::Dark => [24, 26, 32, 255],
            LookBackground::White => [255, 255, 255, 255],
        }
    };
    let mut out = RgbaImage::new(img.width(), img.height());
    for (x, y, p) in img.enumerate_pixels() {
        let b = color_at(x, y);
        let a = p.0[3] as u32;
        let blend = |s: u8, d: u8| ((s as u32 * a + d as u32 * (255 - a)) / 255) as u8;
        out.put_pixel(
            x,
            y,
            image::Rgba([
                blend(p.0[0], b[0]),
                blend(p.0[1], b[1]),
                blend(p.0[2], b[2]),
                255,
            ]),
        );
    }
    out
}

impl Studio {
    /// Flatten a bounded live preview. The caller holds the shared store lock.
    pub fn preview_frames(&self, id: &str) -> Result<Vec<Vec<u8>>, String> {
        let info = self.doc_info(id)?;
        let count = info["frames"].as_array().ok_or("missing timeline")?.len();
        let area = info["w"].as_u64().unwrap_or_default() * info["h"].as_u64().unwrap_or_default();
        if count > 256 || area.saturating_mul(count as u64) > 4_194_304 {
            return Err("live preview supports up to 256 frames and 4M pixels in total. Use preview without --watch to inspect the first frame.".into());
        }
        let (_, doc) = self.open(id)?;
        (0..count)
            .map(|f| encode_png(&doc.analysis_image(None, f)?))
            .collect()
    }

    // -- doc_look: the single SEE call -------------------------------------

    /// Flatten a frame (or an analysis-space view of it) to inline PNG bytes
    /// plus measured stats — the agent's primary eye. `mode`: `render` |
    /// `value` | `bands` | `sat` | `hue` | `notan`. `grid`/`coords` burn a
    /// pixel ruler into the upscale. Returns `(png_bytes, stats)`.
    pub fn look(
        &self,
        id: &str,
        frame: usize,
        opts: &LookOptions,
    ) -> Result<(Vec<u8>, Value), String> {
        let LookOptions {
            scale,
            region,
            mode,
            bands,
            grid,
            coords,
            onion,
            max_size,
            tile,
            out_path,
            bg,
        } = opts;
        let (scale, region, max_size, tile) = (*scale, *region, *max_size, *tile);
        let (grid, coords, onion) = (*grid, *coords, *onion);
        let mode = *mode;
        let bands = if *bands == 0 { 4 } else { (*bands).min(256) };
        let out_path = out_path.as_deref();
        let doc = atelier_core::document::AnalysisDocument::load_preview(
            &self.existing_doc_dir(id)?,
            frame,
            onion && mode == LookMode::Render,
        )?;
        // Adaptive default: big enough to judge a small sprite, clamped so a
        // large canvas doesn't waste vision tokens.
        let scale = scale.unwrap_or_else(|| crate::preview_scale(doc.meta().w, doc.meta().h));
        // Native, full-canvas image for the requested mode.
        let native = if mode == LookMode::Render && onion {
            doc.flatten_onion(frame)?
        } else {
            let image = doc.analysis_image(None, frame)?;
            match mode {
                LookMode::Render => image,
                LookMode::Value => ValueView::Grayscale.apply(image, 1),
                LookMode::Bands => ValueView::Bands.apply(image, bands.max(2)),
                LookMode::Saturation => ValueView::Saturation.apply(image, 1),
                LookMode::Hue => ValueView::Hue.apply(image, 1),
                LookMode::Notan => ValueView::Bands.apply(image, 3),
            }
        };
        let (view, ox, oy) = crop_region(&native, region)?;
        // Per-band coverage is the value-structure read; meaningful only for the
        // posterised modes.
        let band_arg = match mode {
            LookMode::Bands => Some(bands.max(2)),
            LookMode::Notan => Some(3),
            _ => None,
        };
        let stats = look_stats(&view, band_arg);
        // max_size bounds the complete tiled output. A tile needs at least one pixel.
        let repeats = tile.unwrap_or(1).clamp(1, MAX_TILE);
        let scale = crate::export_scale(scale);
        let (w, h) = view.dimensions();
        let long = w.max(h);
        let limit = max_size.filter(|&ms| ms > 0).map(|ms| ms / repeats);
        if limit == Some(0) {
            return Err("max_size must allow at least one pixel per tile".into());
        }
        let target = limit.unwrap_or(u32::MAX).min(long * scale);
        let dimension = |n: u32| {
            ((u64::from(n) * u64::from(target) + u64::from(long / 2)) / u64::from(long)).max(1)
                as u32
        };
        let (out_w, out_h) = (dimension(w), dimension(h));
        raster::checked_rgba_dimensions(
            "look preview",
            u64::from(out_w) * u64::from(repeats),
            u64::from(out_h) * u64::from(repeats),
        )?;
        // Fractional scaling cannot place a pixel grid at integer intervals.
        let applied_scale = if target.is_multiple_of(long) {
            target / long
        } else {
            1
        };
        let mut out = if (w, h) == (out_w, out_h) {
            view
        } else {
            image::imageops::resize(&view, out_w, out_h, image::imageops::FilterType::Nearest)
        };
        // Matte transparency on request — a white viewer backdrop (the common
        // default) makes white-hot FX pixels invisible; checker/dark keep the
        // silhouette readable. Applied under the art, before the grid overlay.
        if let Some(bg) = *bg {
            out = matte(&out, bg, applied_scale);
        }
        if grid && applied_scale >= 2 {
            // Aim for ~8px native grid cells; at least every pixel boundary.
            let step = (8).min((long as i32 / 2).max(1));
            overlay_grid(&mut out, ox, oy, applied_scale, step, coords);
        }
        // Tile the result N×N to eyeball seamlessness (the retired doc_render's
        // `tile`); applied after scale/grid so each cell shows the upscaled art.
        // Clamped: the buffer grows with N² — an unbounded N was a memory-abort.
        if repeats > 1 {
            out = tile_image(&out, repeats)?;
        }
        let png = crate::preview_png(&out, out_path)?;
        let mut report = json!({
            "doc_id": id, "frame": frame, "mode": mode,
            "native_size": [w, h],
            "render_size": [out.width(), out.height()],
            "scale": applied_scale,
            "region_origin": [ox, oy],
            "stats": stats,
        });
        if let Some(p) = out_path {
            report["path"] = json!(p);
        }
        Ok((png, report))
    }

    // -- doc_contact_sheet: the animator's flip-test -----------------------

    /// Every frame in one labelled inline grid — the flip-test the agent can't
    /// otherwise do. `onion` draws each cell over a 35%-alpha ghost of the
    /// PREVIOUS frame: the closest a single still image gets to letting a
    /// vision model perceive motion (spacing, overlap, popping) per pair.
    /// Returns `(png_bytes, report)`.
    pub fn contact_sheet(
        &self,
        id: &str,
        scale: u32,
        cols: usize,
        onion: bool,
    ) -> Result<(Vec<u8>, Value), String> {
        let (_dir, doc) = self.open(id)?;
        let n = doc.meta().frames.len();
        let cols = cols.max(1).min(n.max(1));
        let rows = n.div_ceil(cols);
        let (w, h) = (doc.meta().w, doc.meta().h);
        // Clamp ONCE and use it for both the sheet math and the cell renders:
        // cellw/cellh used to take the raw caller value while scale_nn clamped
        // internally — scale > 16 sized the cells for one image and drew another
        // (and an extreme value overflowed the sheet dimensions entirely).
        let s = crate::export_scale(scale);
        let (pad, label_h) = (3u32, raster::GLYPH_H as u32 + 1);
        let (cellw, scaled_h) = raster::checked_rgba_dimensions(
            "contact-sheet frame",
            w as u64 * s as u64,
            h as u64 * s as u64,
        )?;
        let cellh = scaled_h
            .checked_add(label_h)
            .ok_or("contact-sheet cell height overflows")?;
        let sheetw = (cols as u64)
            .checked_mul((cellw + pad) as u64)
            .and_then(|v| v.checked_add(pad as u64))
            .ok_or("contact-sheet width overflows")?;
        let sheeth = (rows as u64)
            .checked_mul((cellh + pad) as u64)
            .and_then(|v| v.checked_add(pad as u64))
            .ok_or("contact-sheet height overflows")?;
        let (sheetw, sheeth) = raster::checked_rgba_dimensions("contact sheet", sheetw, sheeth)?;
        let mut sheet = RgbaImage::from_pixel(sheetw, sheeth, Rgba([20, 20, 26, 255]));
        // Carry each frame's scaled render into the next iteration — the onion
        // ghost is the previous cell, not a second flatten+scale.
        let mut prev_scaled: Option<RgbaImage> = None;
        for f in 0..n {
            let scaled = scale_nn(&doc.flatten(f), s)?;
            let (col, row) = ((f % cols) as u32, (f / cols) as u32);
            let ox = pad + col * (cellw + pad);
            let oy = pad + row * (cellh + pad) + label_h;
            if onion && f > 0 {
                let ghost = match prev_scaled.take() {
                    Some(ghost) => ghost,
                    None => scale_nn(&doc.flatten(f - 1), s)?,
                };
                for (x, y, p) in ghost.enumerate_pixels() {
                    if p.0[3] > 0 {
                        let a = (p.0[3] as u32 * 35 / 100) as u8;
                        blend_put(
                            &mut sheet,
                            (ox + x) as i32,
                            (oy + y) as i32,
                            [p.0[0], p.0[1], p.0[2], a],
                        );
                    }
                }
            }
            for (x, y, p) in scaled.enumerate_pixels() {
                if p.0[3] > 0 {
                    blend_put(&mut sheet, (ox + x) as i32, (oy + y) as i32, p.0);
                }
            }
            if onion {
                prev_scaled = Some(scaled);
            }
            let dur = doc.meta().frames[f].duration_ms;
            draw_label(
                &mut sheet,
                ox as i32,
                (oy - label_h) as i32,
                &format!("F{} {}", f, dur),
                [200, 200, 210, 255],
            );
        }
        let png = encode_png(&sheet)?;
        Ok((
            png,
            json!({"doc_id": id, "frames": n, "cols": cols, "rows": rows, "size": [sheetw, sheeth]}),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_support::studio;

    #[test]
    fn max_size_bounds_the_final_preview_including_tiles_and_explicit_zoom() {
        let s = studio("look-limit");
        let created = s.doc_new("c", 32, 16).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        for (limit, scale, tile, width, height) in [
            (16, None, None, 16, 8),
            (32, None, None, 32, 16),
            (64, None, None, 64, 32),
            (40, Some(12), None, 40, 20),
            (32, Some(1), Some(2), 32, 16),
            (64, Some(1), None, 32, 16),
        ] {
            let (png, report) = s
                .look(
                    id,
                    0,
                    &LookOptions {
                        max_size: Some(limit),
                        scale,
                        tile,
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(report["render_size"], json!([width, height]));
            let image = image::load_from_memory(&png).unwrap();
            assert_eq!((image.width(), image.height()), (width, height));
        }
        assert!(
            s.look(
                id,
                0,
                &LookOptions {
                    max_size: Some(1),
                    tile: Some(2),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn contact_sheet_returns_a_grid() {
        let s = studio("contact");
        let created = s.doc_new("c", 4, 4).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        let (png, report) = s.contact_sheet(id, 4, 8, false).unwrap();
        assert_eq!(&png[0..4], b"\x89PNG");
        assert_eq!(report["frames"], 1);
    }

    #[test]
    fn matte_makes_transparency_opaque() {
        // A white viewer backdrop hides white-hot FX pixels — the matte is how
        // the agent actually sees them.
        let img = RgbaImage::from_pixel(8, 8, image::Rgba([255, 255, 255, 0]));
        for bg in [
            LookBackground::Checker,
            LookBackground::Dark,
            LookBackground::White,
        ] {
            let out = matte(&img, bg, 4);
            assert!(out.pixels().all(|p| p.0[3] == 255), "{bg:?}: fully opaque");
        }
        // Checker must alternate (two distinct backdrop tones visible).
        let out = matte(&img, LookBackground::Checker, 1);
        let tones: std::collections::HashSet<[u8; 4]> = out.pixels().map(|p| p.0).collect();
        assert_eq!(tones.len(), 2, "checker shows two cells");
    }

    #[test]
    fn overlay_pixel_applies_source_alpha_once() {
        let mut image = RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 0]));
        blend_put(&mut image, 0, 0, [10, 20, 30, 128]);
        assert_eq!(image.get_pixel(0, 0).0, [10, 20, 30, 128]);
    }

    #[test]
    fn look_bg_flows_through_the_options() {
        let s = studio("lookbg");
        let created = s.doc_new("c", 4, 4).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        let opts = LookOptions {
            scale: Some(1),
            bg: Some(LookBackground::Dark),
            ..Default::default()
        };
        let (png, _) = s.look(id, 0, &opts).unwrap();
        assert_eq!(&png[0..4], b"\x89PNG");
    }

    #[test]
    fn look_crops_before_scaling_and_repeats_the_result() {
        let s = studio("look-crop-tile");
        let created = s.doc_new("c", 4, 4).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        let legend = serde_json::from_value(json!({"r": [255, 0, 0, 255]})).unwrap();
        s.doc_paint_grid(
            id,
            0,
            0,
            None,
            1,
            1,
            legend,
            vec!["r.".into(), "..".into()],
            false,
        )
        .unwrap();
        let (png, report) = s
            .look(
                id,
                0,
                &LookOptions {
                    region: Some((1, 1, 2, 2)),
                    scale: Some(3),
                    tile: Some(2),
                    ..Default::default()
                },
            )
            .unwrap();
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (12, 12));
        assert_eq!(report["stats"]["opaque_pixels"], 1);
        for y in 0..12 {
            for x in 0..12 {
                let expected = if x % 6 < 3 && y % 6 < 3 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 0, 0]
                };
                assert_eq!(image.get_pixel(x, y).0, expected);
            }
        }
    }
}

#[cfg(test)]
mod hardening_tests {
    use super::*;

    #[test]
    fn look_stats_bounds_distinct_colours_and_marks_the_lower_bound() {
        let empty = look_stats(&RgbaImage::new(1, 1), None);
        assert_eq!(empty["distinct_colors_at_least"], 0);
        assert_eq!(empty["distinct_colors_exact"], true);

        let width = (MAX_TRACKED_DISTINCT_COLORS + 1) as u32;
        let mut image = RgbaImage::new(width, 1);
        for (index, pixel) in image.pixels_mut().enumerate() {
            let value = index as u32;
            *pixel = Rgba([(value >> 16) as u8, (value >> 8) as u8, value as u8, 255]);
        }

        let stats = look_stats(&image, None);
        assert_eq!(
            stats["distinct_colors_at_least"],
            MAX_TRACKED_DISTINCT_COLORS + 1
        );
        assert_eq!(stats["distinct_colors_exact"], false);
        assert_eq!(stats["distinct_colors_truncated"], true);
        assert_eq!(stats["opaque_pixels"], width);
    }

    #[test]
    fn look_tile_and_scale_are_capped_not_fatal() {
        let s = crate::test_support::studio("atelier-view-hard");
        let created = s.doc_new("c", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        // tile=u32::MAX used to attempt a (8·4·4G)² buffer; now clamps to 16.
        let (_png, r) = s
            .look(
                id,
                0,
                &LookOptions {
                    scale: Some(2),
                    tile: Some(u32::MAX),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            r["render_size"],
            json!([8 * 2 * super::MAX_TILE, 8 * 2 * super::MAX_TILE])
        );
        // A huge explicit scale is clamped AND reported as clamped (the grid
        // ruler and the report used to disagree with the actual resize).
        let (_png, r) = s
            .look(
                id,
                0,
                &LookOptions {
                    scale: Some(1_000_000),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(r["scale"], json!(16));
        assert_eq!(r["render_size"], json!([128, 128]));
    }

    #[test]
    fn previews_and_contact_sheets_obey_the_shared_output_budget() {
        let s = crate::test_support::studio("atelier-view-output-cap");
        let created = s.doc_new("large", 1024, 1024).unwrap();
        let id = created["doc_id"].as_str().unwrap();

        let look_error = s
            .look(
                id,
                0,
                &LookOptions {
                    scale: Some(16),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(look_error.contains("output safety cap"), "{look_error}");

        let sheet_error = s.contact_sheet(id, 16, 1, false).unwrap_err();
        assert!(sheet_error.contains("output safety cap"), "{sheet_error}");
    }
}
