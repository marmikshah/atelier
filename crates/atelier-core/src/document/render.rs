//! Flattening, previews and read-only analysis of rendered frames.

use image::{Rgba, RgbaImage};

use crate::raster;

use super::{AnalysisDocument, CelMap, DocMeta, Document, FrameDiff};

pub(super) fn cel_image_from(
    meta: &DocMeta,
    cels: &CelMap,
    layer: usize,
    frame: usize,
) -> Result<RgbaImage, String> {
    if layer >= meta.layers.len() {
        return Err(format!("no layer {layer}"));
    }
    if frame >= meta.frames.len() {
        return Err(format!("no frame {frame}"));
    }
    let (width, height) = (meta.w, meta.h);
    let mut out = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 0]));
    if let Some((cel_x, cel_y, image)) = cels.get(&(layer, frame)) {
        for y in 0..image.height() {
            for x in 0..image.width() {
                let (target_x, target_y) = (
                    i64::from(*cel_x) + i64::from(x),
                    i64::from(*cel_y) + i64::from(y),
                );
                if target_x >= 0
                    && target_y >= 0
                    && target_x < i64::from(width)
                    && target_y < i64::from(height)
                {
                    out.put_pixel(target_x as u32, target_y as u32, *image.get_pixel(x, y));
                }
            }
        }
    }
    Ok(out)
}

pub(super) fn flatten_cels(meta: &DocMeta, cels: &CelMap, frame: usize) -> RgbaImage {
    let mut out = RgbaImage::from_pixel(meta.w, meta.h, Rgba([0, 0, 0, 0]));
    for (layer_index, layer) in meta.layers.iter().enumerate() {
        if !layer.visible || layer.opacity == 0 {
            continue;
        }
        if let Some((cel_x, cel_y, image)) = cels.get(&(layer_index, frame)) {
            raster::composite(&mut out, image, *cel_x, *cel_y, layer.opacity, layer.blend);
        }
    }
    out
}

impl AnalysisDocument {
    /// Render an onion preview only when all of its contributing frames were loaded.
    pub fn flatten_onion(&self, frame: usize) -> Result<RgbaImage, String> {
        if frame >= self.meta.frames.len()
            || self.layer.is_some()
            || !(frame.saturating_sub(1)..=(frame + 1).min(self.meta.frames.len() - 1))
                .all(|f| self.frames.contains(&f))
        {
            return Err(format!(
                "frame {frame} and its neighbours must be loaded for an onion preview"
            ));
        }
        Ok(flatten_onion_cels(&self.meta, &self.cels, frame))
    }

    /// Render one frame from the cels selected when this snapshot was loaded.
    /// Requests outside that selection fail instead of returning an incomplete
    /// image.
    pub fn analysis_image(&self, layer: Option<usize>, frame: usize) -> Result<RgbaImage, String> {
        if !self.frames.contains(&frame) {
            return Err(format!("frame {frame} was not loaded for analysis"));
        }
        if let Some(loaded_layer) = self.layer
            && layer != Some(loaded_layer)
        {
            return Err(format!(
                "analysis snapshot contains only layer {loaded_layer}"
            ));
        }
        match layer {
            Some(layer) => cel_image_from(&self.meta, &self.cels, layer, frame),
            None => Ok(flatten_cels(&self.meta, &self.cels, frame)),
        }
    }

    /// Per-pixel diff of two loaded frames over an (already clamped) region,
    /// without decoding unselected frames in the document.
    pub fn frame_diff_region(
        &self,
        frame_a: usize,
        frame_b: usize,
        layer: Option<usize>,
        region: (i32, i32, i32, i32),
    ) -> Result<FrameDiff, String> {
        let a = self.analysis_image(layer, frame_a)?;
        let b = self.analysis_image(layer, frame_b)?;
        Ok(diff_images(a, b, region))
    }

    /// Opaque-mass centroid of a loaded frame's silhouette.
    pub fn silhouette_center(
        &self,
        layer: Option<usize>,
        frame: usize,
        region: Option<(i32, i32, i32, i32)>,
    ) -> Result<Option<[f64; 2]>, String> {
        Ok(self.silhouette_stats(layer, frame, region)?.map(|(c, _)| c))
    }

    /// One-flatten combination of `silhouette_center` and the full-frame opaque count.
    pub fn silhouette_stats(
        &self,
        layer: Option<usize>,
        frame: usize,
        region: Option<(i32, i32, i32, i32)>,
    ) -> Result<Option<([f64; 2], u64)>, String> {
        let img = self.analysis_image(layer, frame)?;
        Ok(silhouette_image_stats(&img, region))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueView {
    Grayscale,
    Bands,
    Saturation,
    Hue,
}

impl ValueView {
    /// Map a rendered composite to this value view, preserving its alpha channel.
    pub fn apply(self, mut src: RgbaImage, bands: u32) -> RgbaImage {
        let bands = bands.max(1);
        for p in src.pixels_mut() {
            let c = p.0;
            if c[3] == 0 {
                *p = Rgba([0; 4]);
                continue;
            }
            let g = match self {
                ValueView::Grayscale => raster::luma(c),
                ValueView::Bands => {
                    // Posterise luma into `bands` even buckets, spread back to 0..255.
                    let l = raster::luma(c) as u32;
                    let b = (l * bands / 256).min(bands - 1);
                    if bands == 1 {
                        128
                    } else {
                        (b * 255 / (bands - 1)) as u8
                    }
                }
                ValueView::Saturation => (raster::saturation(c) * 255.0).round() as u8,
                ValueView::Hue => (raster::hue_deg(c) / 360.0 * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            };
            *p = Rgba([g, g, g, c[3]]);
        }
        src
    }
}

fn flatten_onion_cels(meta: &DocMeta, cels: &CelMap, frame: usize) -> RgbaImage {
    let n = meta.frames.len();
    let mut out = RgbaImage::from_pixel(meta.w, meta.h, Rgba([0, 0, 0, 0]));
    let ghost = |src: RgbaImage, tint: [u8; 3]| -> RgbaImage {
        let mut g = src;
        for p in g.pixels_mut() {
            if p.0[3] == 0 {
                continue;
            }
            let mix = |i: usize| ((p.0[i] as u32 + tint[i] as u32 * 2) / 3) as u8;
            p.0 = [mix(0), mix(1), mix(2), (p.0[3] as u32 * 90 / 255) as u8];
        }
        g
    };
    if frame > 0 {
        let g = ghost(flatten_cels(meta, cels, frame - 1), [70, 110, 255]);
        raster::composite(&mut out, &g, 0, 0, 255, raster::Blend::Normal);
    }
    if frame + 1 < n {
        let g = ghost(flatten_cels(meta, cels, frame + 1), [255, 90, 90]);
        raster::composite(&mut out, &g, 0, 0, 255, raster::Blend::Normal);
    }
    let cur = flatten_cels(meta, cels, frame);
    raster::composite(&mut out, &cur, 0, 0, 255, raster::Blend::Normal);
    out
}

impl Document {
    // -- render / export ----------------------------------------------------

    /// Analysis image for a frame: the flattened composite, or one layer's cel
    /// when `layer` is given. The single entry point read-only tools share.
    pub fn analysis_image(&self, layer: Option<usize>, frame: usize) -> Result<RgbaImage, String> {
        if frame >= self.meta.frames.len() {
            return Err(format!(
                "no frame {} (frames={})",
                frame,
                self.meta.frames.len()
            ));
        }
        match layer {
            Some(l) => self.cel_image(l, frame),
            None => Ok(self.flatten(frame)),
        }
    }

    /// Render a frame into analysis space: each opaque pixel becomes a grey
    /// level derived from `mode` (transparency preserved). `Grayscale` uses
    /// luma, `Bands` posterises luma into `bands` even steps, and
    /// `Saturation`/`Hue` scale that HSL channel to 0..255 grey. The shared
    /// core behind `doc_look`'s value modes.
    pub fn value_image(
        &self,
        frame: usize,
        mode: ValueView,
        bands: u32,
    ) -> Result<RgbaImage, String> {
        let src = self.analysis_image(None, frame)?;
        Ok(mode.apply(src, bands))
    }

    pub fn flatten(&self, frame: usize) -> RgbaImage {
        flatten_cels(&self.meta, &self.cels, frame)
    }

    /// Flatten `frame` with onion-skin ghosts of the neighbours behind it: the
    /// previous frame tinted blue and the next tinted red, both faded, so motion
    /// is visible at a glance.
    pub fn flatten_onion(&self, frame: usize) -> RgbaImage {
        flatten_onion_cels(&self.meta, &self.cels, frame)
    }

    // -- animation & tiling feedback (read-only diff/seam primitives) --------

    /// Per-pixel diff of two frames over an (already clamped) region. `layer`
    /// None diffs the flattened composite, else that cel. Classifies each pixel
    /// as unchanged / added (transparent→opaque) / removed (opaque→transparent)
    /// or recoloured (opaque→different opaque), tallying counts and the bbox of
    /// every changed pixel. Returns `(added, removed, recolored, change_bbox,
    /// img_a, img_b)` so callers can also build a text grid or overlay render.
    pub fn frame_diff_region(
        &self,
        frame_a: usize,
        frame_b: usize,
        layer: Option<usize>,
        region: (i32, i32, i32, i32),
    ) -> Result<FrameDiff, String> {
        let a = self.analysis_image(layer, frame_a)?;
        let b = self.analysis_image(layer, frame_b)?;
        Ok(diff_images(a, b, region))
    }

    /// Opaque-mass centroid of a loaded frame's silhouette.
    pub fn silhouette_center(
        &self,
        layer: Option<usize>,
        frame: usize,
        region: Option<(i32, i32, i32, i32)>,
    ) -> Result<Option<[f64; 2]>, String> {
        Ok(self.silhouette_stats(layer, frame, region)?.map(|(c, _)| c))
    }

    /// One-flatten combination of `silhouette_center` and the full-frame opaque count.
    pub fn silhouette_stats(
        &self,
        layer: Option<usize>,
        frame: usize,
        region: Option<(i32, i32, i32, i32)>,
    ) -> Result<Option<([f64; 2], u64)>, String> {
        let img = self.analysis_image(layer, frame)?;
        Ok(silhouette_image_stats(&img, region))
    }
}

fn diff_images(a: RgbaImage, b: RgbaImage, region: (i32, i32, i32, i32)) -> FrameDiff {
    let (x0, y0, x1, y1) = region;
    let (mut added, mut removed, mut recolored) = (0u32, 0u32, 0u32);
    let mut bbox: Option<[i32; 4]> = None;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let pa = a.get_pixel(x as u32, y as u32).0;
            let pb = b.get_pixel(x as u32, y as u32).0;
            if pa == pb {
                continue;
            }
            match (pa[3] > 0, pb[3] > 0) {
                (false, true) => added += 1,
                (true, false) => removed += 1,
                _ => recolored += 1, // both opaque (different) — recolour
            }
            bbox = Some(match bbox {
                Some([ax, ay, bx, by]) => [ax.min(x), ay.min(y), bx.max(x), by.max(y)],
                None => [x, y, x, y],
            });
        }
    }
    (added, removed, recolored, bbox, a, b)
}

/// Compare the opposite edges of a flattened frame along one tiling axis.
/// Returns mismatch count, maximum channel delta, and up to ten worst pixels.
pub fn seam_axis_img(
    img: &RgbaImage,
    horizontal: bool,
    threshold: i32,
) -> (u32, i32, Vec<[i32; 3]>) {
    {
        let (w, h) = (img.width() as i32, img.height() as i32);
        let mut mismatches = 0u32;
        let mut max_delta = 0i32;
        let mut all: Vec<[i32; 3]> = Vec::new();
        // The pairs of (far-edge, near-edge) cells along the seam.
        let pairs: Vec<((i32, i32), (i32, i32))> = if horizontal {
            (0..h).map(|y| ((w - 1, y), (0, y))).collect()
        } else {
            (0..w).map(|x| ((x, h - 1), (x, 0))).collect()
        };
        for ((fx, fy), (nx, ny)) in pairs {
            let pf = img.get_pixel(fx as u32, fy as u32).0;
            let pn = img.get_pixel(nx as u32, ny as u32).0;
            let delta = (0..4)
                .map(|c| (pf[c] as i32 - pn[c] as i32).abs())
                .max()
                .unwrap();
            if delta > threshold {
                mismatches += 1;
                max_delta = max_delta.max(delta);
                all.push([fx, fy, delta]);
            }
        }
        all.sort_by(|a, b| b[2].cmp(&a[2]));
        all.truncate(10);
        (mismatches, max_delta, all)
    }
}

fn silhouette_image_stats(
    img: &RgbaImage,
    region: Option<(i32, i32, i32, i32)>,
) -> Option<([f64; 2], u64)> {
    let (mut sx, mut sy, mut n, mut opaque) = (0f64, 0f64, 0u64, 0u64);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] == 0 {
            continue;
        }
        opaque += 1;
        if let Some((x0, y0, x1, y1)) = region {
            let (xi, yi) = (x as i32, y as i32);
            if xi < x0.min(x1) || xi > x0.max(x1) || yi < y0.min(y1) || yi > y0.max(y1) {
                continue;
            }
        }
        sx += x as f64;
        sy += y as f64;
        n += 1;
    }
    (n > 0).then(|| ([sx / n as f64, sy / n as f64], opaque))
}
