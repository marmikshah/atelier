//! Structural editing, palette, and critique operations.
//! Image-returning methods hand back raw PNG bytes; the server wraps them as
//! inline MCP image content so the pixels arrive in the same turn.

use image::RgbaImage;

use serde_json::{Value, json};

use super::{LayerOp, PaletteScheme, Studio};
use atelier_core::document::{DitherAxis, DitherPattern};
use atelier_core::raster::{self, Blend, SaturationCurve};

// -- shared raster helpers --------------------------------------------------

/// Crop an image to inclusive native corners (clamped to the canvas). Returns
/// the cropped image and its native origin `(ox, oy)`.
pub(super) fn crop_region(
    img: &RgbaImage,
    region: Option<(i32, i32, i32, i32)>,
) -> Result<(RgbaImage, i32, i32), String> {
    match region {
        None => Ok((img.clone(), 0, 0)),
        Some((x0, y0, x1, y1)) => {
            let (ax, ay, bx, by) = raster::clamp_region(x0, y0, x1, y1, img.width(), img.height())
                .ok_or("region is empty after clamping to the canvas")?;
            let sub = image::imageops::crop_imm(
                img,
                ax as u32,
                ay as u32,
                (bx - ax + 1) as u32,
                (by - ay + 1) as u32,
            )
            .to_image();
            Ok((sub, ax, ay))
        }
    }
}

/// Luma value-band edges: below SHADOW_MAX reads as shadow, below MID_MAX as
/// midtone, else light — the thirds look stats and critique both bin against.
pub(super) const SHADOW_MAX: u8 = 85;
pub(super) const MID_MAX: u8 = 170;

/// More colours per ramp are not useful for indexed pixel-art workflows and
/// turn a tiny request into disproportionate allocation and CPU work.
const MAX_PALETTE_RAMP_COLORS: usize = 256;

/// Generate the same ordered ramps for saved documents and in-memory scoring.
pub(super) fn palette_ramps(
    base: [u8; 4],
    scheme: PaletteScheme,
    count: usize,
    value_lo: Option<f32>,
    value_hi: Option<f32>,
    hue_shift: f32,
    sat_curve: SaturationCurve,
    anchor_midtone: bool,
) -> Result<Vec<Vec<[u8; 4]>>, String> {
    let minimum = if scheme == PaletteScheme::Mono { 1 } else { 2 };
    if !(minimum..=MAX_PALETTE_RAMP_COLORS).contains(&count) {
        return Err(format!(
            "palette count for {scheme:?} must be {minimum}..={MAX_PALETTE_RAMP_COLORS}, got {count}"
        ));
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
    let lo = value_lo.unwrap_or((lb - 0.32).max(0.04));
    let hi = value_hi.unwrap_or((lb + 0.32).min(0.97));
    let mut ramps = Vec::with_capacity(offsets.len());
    for off in offsets {
        let rgb = raster::oklab_to_srgb(raster::oklch_to_oklab((lb, cb, hb + off)));
        let anchor = [rgb[0], rgb[1], rgb[2], 255];
        ramps.push(raster::make_ramp_oklch(
            anchor,
            count,
            lo,
            hi,
            hue_shift,
            sat_curve,
            anchor_midtone,
        ));
    }
    Ok(ramps)
}

impl Studio {
    // -- doc_layer_ops: the structural backbone ----------------------------

    /// Layer-stack lifecycle in one tool: `move` | `insert` | `delete` |
    /// `rename` | `duplicate` | `merge_down`. Returns a compact mutation ack;
    /// callers that need the complete stack use `doc_info`.
    pub(crate) fn layer_ops(
        &self,
        id: &str,
        action: LayerOp,
        index: usize,
        to_index: Option<usize>,
        name: Option<String>,
        opacity: u8,
        blend: Blend,
    ) -> Result<Value, String> {
        let (dir, mut doc) = self.open(id)?;
        let mut new_index = None;
        match action {
            LayerOp::Move => doc.move_layer(index, to_index.ok_or("move needs to_index")?)?,
            LayerOp::Insert => new_index = Some(doc.insert_layer(index, name, opacity, blend)?),
            LayerOp::Delete => doc.delete_layer(index)?,
            LayerOp::Rename => doc.rename_layer(index, name.ok_or("rename needs name")?)?,
            LayerOp::Duplicate => new_index = Some(doc.duplicate_layer(index)?),
            LayerOp::MergeDown => doc.merge_down(index)?,
            LayerOp::Add | LayerOp::Set => {
                unreachable!("add/set are handled before layer_ops")
            }
        }
        doc.save(&dir)?;
        Ok(json!({
            "ok": true,
            "doc_id": id,
            "action": action.as_str(),
            "new_index": new_index,
            "layers": doc.meta().layers.len(),
        }))
    }

    // -- doc_snap_palette ---------------------------------------------------

    /// Snap a cel (or the whole document) to its locked palette by perceptual
    /// nearest colour. `palette` overrides the document's stored one.
    pub fn snap_palette(
        &self,
        id: &str,
        layer: Option<usize>,
        frame: Option<usize>,
        palette: Option<Vec<[u8; 4]>>,
        alpha: atelier_core::document::AlphaSnap,
    ) -> Result<Value, String> {
        let (dir, mut doc) = self.open(id)?;
        let pal = match palette {
            Some(p) => p,
            None => doc.meta().palette.clone(),
        };
        if pal.is_empty() {
            return Err(
                "no palette to snap to — pass `palette` or use doc_palette op=set first".into(),
            );
        }
        let changed = doc.snap_to_palette(&pal, layer, frame, alpha)?;
        doc.save(&dir)?;
        Ok(json!({"ok": true, "doc_id": id, "pixels_changed": changed, "palette_len": pal.len()}))
    }

    // -- doc_critique -------------------------------------------------------

    /// Aggregate conservative checks for specks, jagged contours, contrast,
    /// pillow shading, palette drift, and weak value grouping.
    pub fn critique(
        &self,
        id: &str,
        frame: usize,
        layer: Option<usize>,
        region: Option<(i32, i32, i32, i32)>,
    ) -> Result<Value, String> {
        let (_dir, doc) = self.open_analysis(id, &[frame], layer)?;
        let full = doc.analysis_image(layer, frame)?;
        let (img, _ox, _oy) = crop_region(&full, region)?;
        let palette = doc.meta().palette.clone();
        Ok(critique_image(id, frame, &img, &palette))
    }

    // -- doc_dither_ramp: graduated multi-tone dithering -------------------

    /// Graduated dithering across a whole ramp along an axis (h|v|radial) with
    /// an ordered or `ign` blue-noise pattern — master gradient shading.
    pub fn dither_ramp(
        &self,
        id: &str,
        layer: usize,
        frame: usize,
        region: Option<(i32, i32, i32, i32)>,
        ramp: Vec<[u8; 4]>,
        axis: DitherAxis,
        pattern: DitherPattern,
        only_existing: bool,
    ) -> Result<Value, String> {
        self.edit_with_ack(id, layer, frame, |d| {
            d.dither_ramp(layer, frame, region, &ramp, axis, pattern, only_existing)
                .map(|_| ())
        })
    }

    // -- doc_palette: one OKLCh generator for mono + harmony schemes -------

    /// Unified palette generator: one OKLCh engine for a single shading ramp
    /// (`scheme="mono"`) or a cohesive multi-hue scheme (complementary | triadic
    /// | analogous | split | tetradic), folding in the sat_curve / midtone-anchor
    /// / evenness-validation that the old `make_perceptual_ramp` had and the old
    /// `harmony_palette` lacked. Supersedes `palette_ramp` / `make_perceptual_ramp`
    /// / `harmony_palette`.
    pub fn palette(
        &self,
        base: [u8; 4],
        scheme: PaletteScheme,
        count: usize,
        value_lo: Option<f32>,
        value_hi: Option<f32>,
        hue_shift: f32,
        sat_curve: SaturationCurve,
        anchor_midtone: bool,
        set_doc: Option<&str>,
    ) -> Result<Value, String> {
        let ramps = palette_ramps(
            base,
            scheme,
            count,
            value_lo,
            value_hi,
            hue_shift,
            sat_curve,
            anchor_midtone,
        )?;
        let flat: Vec<[u8; 4]> = ramps.iter().flatten().copied().collect();
        let hex: Vec<String> = flat.iter().map(|c| crate::hex_rgb(c)).collect();
        // Evenness validation on the primary ramp.
        let ls: Vec<f32> = ramps[0]
            .iter()
            .map(|c| raster::srgb_to_oklab(*c).0)
            .collect();
        let steps: Vec<f32> = ls.windows(2).map(|w| w[1] - w[0]).collect();
        let monotonic = steps.iter().all(|d| *d > -0.001);
        let (mean_step, max_dev) = if steps.is_empty() {
            (0.0, 0.0)
        } else {
            let m = steps.iter().sum::<f32>() / steps.len() as f32;
            let dev = steps.iter().map(|d| (d - m).abs()).fold(0.0_f32, f32::max);
            (m, dev)
        };
        let mut out = json!({
            "scheme": scheme, "ramps": ramps, "palette": flat, "hex": hex, "count": flat.len(),
            "validation": {
                "monotonic_lightness": monotonic,
                "mean_step": (mean_step * 1000.0).round() / 1000.0,
                "max_step_deviation": (max_dev * 1000.0).round() / 1000.0,
                "even": max_dev < mean_step.abs() * 0.5 + 0.01,
            }
        });
        if let Some(did) = set_doc {
            self.edit(did, |d| d.set_palette(flat.clone()))?;
            out["set_doc"] = json!(did);
        }
        Ok(out)
    }
}

/// Pure scorecard over a single image — the guts of `critique`, factored out so
/// it can be unit-tested without a Studio/disk.
pub(crate) fn critique_image(
    id: &str,
    frame: usize,
    img: &RgbaImage,
    palette: &[[u8; 4]],
) -> Value {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let op = |x: i32, y: i32| -> Option<[u8; 4]> {
        if x < 0 || y < 0 || x >= w || y >= h {
            return None;
        }
        let p = img.get_pixel(x as u32, y as u32).0;
        if p[3] == 0 { None } else { Some(p) }
    };
    // -- value stats + masses --
    let (mut min, mut max, mut sum, mut n) = (255u8, 0u8, 0f64, 0u64);
    let (mut shadow, mut mid, mut light) = (0u64, 0u64, 0u64);
    for y in 0..h {
        for x in 0..w {
            if let Some(p) = op(x, y) {
                let v = raster::luma(p);
                min = min.min(v);
                max = max.max(v);
                sum += v as f64;
                n += 1;
                if v < SHADOW_MAX {
                    shadow += 1;
                } else if v < MID_MAX {
                    mid += 1;
                } else {
                    light += 1;
                }
            }
        }
    }
    if n == 0 {
        return json!({"doc_id": id, "frame": frame, "note": "nothing opaque to critique"});
    }
    let nf = n as f64;
    let contrast = (max - min) as f64 / 255.0;
    let masses = [shadow as f64 / nf, mid as f64 / nf, light as f64 / nf];
    let soup = masses.iter().all(|m| (0.22..=0.45).contains(m));

    // -- orphans: connected components of size <= 2 --
    let mut seen = vec![false; (w * h) as usize];
    let mut orphan_cells: Vec<Value> = Vec::new();
    let mut orphans = 0u32;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            if seen[i] || op(x, y).is_none() {
                continue;
            }
            // flood this component (4-conn), counting size
            let mut stack = vec![(x, y)];
            let mut cells = Vec::new();
            while let Some((px, py)) = stack.pop() {
                if px < 0 || py < 0 || px >= w || py >= h {
                    continue;
                }
                let j = (py * w + px) as usize;
                if seen[j] || op(px, py).is_none() {
                    continue;
                }
                seen[j] = true;
                cells.push((px, py));
                stack.extend_from_slice(&[(px + 1, py), (px - 1, py), (px, py + 1), (px, py - 1)]);
                if cells.len() > 2 {
                    // not an orphan; drain the rest without recording
                    while let Some((qx, qy)) = stack.pop() {
                        if qx < 0 || qy < 0 || qx >= w || qy >= h {
                            continue;
                        }
                        let k = (qy * w + qx) as usize;
                        if seen[k] || op(qx, qy).is_none() {
                            continue;
                        }
                        seen[k] = true;
                        stack.extend_from_slice(&[
                            (qx + 1, qy),
                            (qx - 1, qy),
                            (qx, qy + 1),
                            (qx, qy - 1),
                        ]);
                    }
                    break;
                }
            }
            if (1..=2).contains(&cells.len()) {
                orphans += 1;
                if orphan_cells.len() < 12 {
                    orphan_cells.push(json!([cells[0].0, cells[0].1]));
                }
            }
        }
    }

    // -- jaggies: outer-corner notches (un-AA'd staircases) --
    let mut jaggies = 0u32;
    let mut jag_cells: Vec<Value> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if op(x, y).is_some() {
                continue;
            }
            let nb = [op(x, y - 1), op(x, y + 1), op(x + 1, y), op(x - 1, y)];
            let cnt = nb.iter().filter(|p| p.is_some()).count();
            // exactly two perpendicular opaque neighbours == an outer step corner
            let perp = (nb[0].is_some() || nb[1].is_some()) && (nb[2].is_some() || nb[3].is_some());
            if cnt == 2 && perp {
                jaggies += 1;
                if jag_cells.len() < 12 {
                    jag_cells.push(json!([x, y]));
                }
            }
        }
    }

    // -- form lighting: per-form light direction + pillow-shading (the precise
    // per-component eye, superseding a whole-image radial guess) --
    let fa = crate::analysis::form_audit_image(img, 12);
    let pillow_forms = fa["pillow_forms"].as_u64().unwrap_or(0);
    let light_spread = fa["light_spread_deg"].as_f64();
    let light_inconsistent = light_spread.map(|s| s > 45.0).unwrap_or(false);

    // -- palette adherence --
    let palette_check = if palette.is_empty() {
        json!({"value": Value::Null, "verdict": "info", "note": "no locked palette"})
    } else {
        let inset: std::collections::HashSet<[u8; 4]> = palette.iter().copied().collect();
        let mut off = 0u64;
        for y in 0..h {
            for x in 0..w {
                if let Some(p) = op(x, y)
                    && !inset.contains(&p)
                {
                    off += 1;
                }
            }
        }
        let off_pct = (off as f64 / nf * 1000.0).round() / 10.0;
        json!({"off_palette_pct": off_pct, "verdict": if off_pct > 5.0 { "warn" } else { "ok" },
               "note": "exact-match check; soft FX bloom counts as off-palette — snap with doc_palette op=snap if undeliberate"})
    };

    let round = |x: f64| (x * 1000.0).round() / 1000.0;
    json!({
        "doc_id": id, "frame": frame, "opaque_pixels": n,
        "checks": {
            "contrast": {"value": round(contrast), "verdict": if contrast < 0.25 { "warn" } else { "ok" },
                         "min": min, "max": max, "mean": (sum / nf).round() as u32},
            "value_masses": {"shadow": round(masses[0]), "mid": round(masses[1]), "light": round(masses[2]),
                             "verdict": if soup { "warn" } else { "ok" },
                             "note": if soup { "even thirds — value soup; group into clearer masses" } else { "" }},
            "orphans": {"count": orphans, "verdict": if orphans > 0 { "warn" } else { "ok" }, "cells": orphan_cells,
                        "note": "isolated 1-2px islands; on FX sprites deliberate sparks/embers/motes are LEGITIMATE — fix only true strays"},
            "jaggies": {"count": jaggies, "verdict": if jaggies > (n / 12).max(6) as u32 { "warn" } else { "info" },
                        "cells": jag_cells, "note": "outer step corners; even out the stair steps, or place single mid-tone (selout) pixels in the corners — small curves on a locked palette always keep some, so judge by eye rather than chasing zero"},
            "pillow_shading": {"forms": pillow_forms, "verdict": if pillow_forms > 0 { "warn" } else { "ok" },
                               "note": "forms lit brightest at the centre with no light direction; shade from a light source"},
            "form_lighting": {"dominant_azimuth_deg": fa["dominant_light_azimuth_deg"].clone(),
                              "spread_deg": fa["light_spread_deg"].clone(),
                              "verdict": if light_inconsistent { "warn" } else { "ok" },
                              "note": "lit forms should agree on one light; wide spread = mixed light directions"},
            "palette_adherence": palette_check,
        }
    })
}

#[cfg(test)]
mod tests {

    use super::*;

    use crate::test_support::studio;

    /// Single draw-op shorthand: `params` is the op's JSON object (as `json!`).
    fn draw(s: &Studio, id: &str, frame: usize, op: &str, params: Value) -> Value {
        s.doc_draw(id, 0, frame, None, op, params.as_object().unwrap().clone())
            .unwrap()
    }

    #[test]
    fn palette_ramps_preserve_default_lightness_and_scheme_order() {
        use PaletteScheme::*;

        for (scheme, midtones) in [
            (Mono, &["#806040"][..]),
            (Complementary, &["#806040", "#496b89"]),
            (Triadic, &["#806040", "#39736c", "#705e84"]),
            (Analogous, &["#806040", "#72673c", "#875a4e"]),
            (Split, &["#806040", "#39707e", "#5d648b"]),
            (Tetradic, &["#806040", "#497258", "#496b89", "#7e5a75"]),
        ] {
            let ramps = palette_ramps(
                [128, 96, 64, 255],
                scheme,
                3,
                None,
                None,
                20.0,
                SaturationCurve::default(),
                true,
            )
            .unwrap();
            assert_eq!(crate::hex_rgb(&ramps[0][0]), "#1e1108");
            assert_eq!(crate::hex_rgb(&ramps[0][2]), "#d3c7b5");
            let actual: Vec<_> = ramps.iter().map(|r| crate::hex_rgb(&r[1])).collect();
            assert_eq!(actual, midtones, "{scheme:?}");
        }
    }

    #[test]
    fn palette_generation_rejects_unbounded_or_ambiguous_counts() {
        let s = studio("palette-count");
        let generate = |scheme, count| {
            s.palette(
                [128, 96, 64, 255],
                scheme,
                count,
                None,
                None,
                20.0,
                SaturationCurve::default(),
                false,
                None,
            )
        };
        assert!(generate(PaletteScheme::Mono, 0).is_err());
        assert!(generate(PaletteScheme::Triadic, 1).is_err());
        assert!(generate(PaletteScheme::Mono, MAX_PALETTE_RAMP_COLORS + 1).is_err());
        assert_eq!(
            generate(PaletteScheme::Mono, MAX_PALETTE_RAMP_COLORS).unwrap()["count"],
            json!(MAX_PALETTE_RAMP_COLORS)
        );
    }

    #[test]
    fn layer_ops_insert_and_merge() {
        let s = studio("layers");
        let created = s.doc_new("c", 4, 4).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        let r = s
            .layer_ops(
                id,
                LayerOp::Insert,
                0,
                None,
                Some("bg".into()),
                255,
                Blend::Normal,
            )
            .unwrap();
        assert_eq!(r["layers"], 2);
        let m = s
            .layer_ops(id, LayerOp::MergeDown, 1, None, None, 255, Blend::Normal)
            .unwrap();
        assert_eq!(m["layers"], 1);
    }

    #[test]
    fn critique_flags_an_orphan_speck() {
        let s = studio("crit");
        let created = s.doc_new("c", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        draw(
            &s,
            id,
            0,
            "pencil",
            json!({"points": [[1, 1]], "color": [255, 255, 255, 255]}),
        );
        let r = s.critique(id, 0, None, None).unwrap();
        assert_eq!(r["checks"]["orphans"]["count"], 1);
    }

    #[test]
    fn critique_flags_pillow_shading_via_form_audit() {
        let s = studio("critpillow");
        let created = s.doc_new("p", 16, 16).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        // Concentric squares: bright centre, dark all edges — pillow-shaded, no
        // light direction. The form-audit-backed check should warn.
        draw(
            &s,
            id,
            0,
            "rect",
            json!({"x0": 2, "y0": 2, "x1": 13, "y1": 13, "color": [50, 50, 60, 255], "fill": true}),
        );
        draw(
            &s,
            id,
            0,
            "rect",
            json!({"x0": 4, "y0": 4, "x1": 11, "y1": 11, "color": [90, 90, 105, 255], "fill": true}),
        );
        draw(
            &s,
            id,
            0,
            "rect",
            json!({"x0": 6, "y0": 6, "x1": 9, "y1": 9, "color": [140, 140, 160, 255], "fill": true}),
        );
        draw(
            &s,
            id,
            0,
            "rect",
            json!({"x0": 7, "y0": 7, "x1": 8, "y1": 8, "color": [200, 200, 225, 255], "fill": true}),
        );
        let r = s.critique(id, 0, None, None).unwrap();
        assert_eq!(r["checks"]["pillow_shading"]["verdict"], "warn");
        assert!(r["checks"]["pillow_shading"]["forms"].as_u64().unwrap() >= 1);
    }

    #[test]
    fn anim_audit_arc_reports_trajectory_shape() {
        let s = studio("arc");
        let created = s.doc_new("c", 16, 16).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        s.doc_add_frame(id, 100, None, 1).unwrap();
        s.doc_add_frame(id, 100, None, 1).unwrap();
        draw(
            &s,
            id,
            0,
            "pencil",
            json!({"points": [[2, 8]], "color": [255, 255, 255, 255]}),
        );
        draw(
            &s,
            id,
            1,
            "pencil",
            json!({"points": [[8, 2]], "color": [255, 255, 255, 255]}),
        );
        draw(
            &s,
            id,
            2,
            "pencil",
            json!({"points": [[14, 8]], "color": [255, 255, 255, 255]}),
        );
        let r = s
            .doc_anim_audit(id, None, None, crate::AnimAuditMode::Arc, None)
            .unwrap();
        assert!(r["arc_residual"].as_f64().unwrap() > 0.0);
        assert_eq!(r["shape"], "arced");
    }
}
