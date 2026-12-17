//! Turn raster inputs into ordinary editable documents. The image decoders
//! composite GIF/APNG disposal and blend operations before we create cels.
use std::collections::BTreeSet;
use std::io::Cursor;

use image::codecs::{gif::GifDecoder, png::PngDecoder};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, Limits, RgbaImage};

use super::{
    CelMeta, Document, FrameMeta, MAX_DOCUMENT_CEL_PIXELS, MAX_DOCUMENT_DIMENSION,
    MAX_DOCUMENT_FRAMES, MAX_PALETTE_COLORS, cel_file,
};

pub const MAX_IMPORT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub struct ImportOptions {
    pub tile: Option<(u32, u32)>,
    pub auto: bool,
    pub duration_ms: Option<u32>,
    /// Discard exact matches to this RGB color, only when explicitly requested.
    pub transparent: Option<[u8; 3]>,
}

pub struct Imported {
    /// Original [columns, rows] for static PNGs, including inferred grids.
    pub grid: Option<[u32; 2]>,
    pub document: Document,
    pub warnings: BTreeSet<&'static str>,
}

fn dimensions(w: u32, h: u32) -> Result<(), String> {
    if w == 0 || h == 0 || w > MAX_DOCUMENT_DIMENSION || h > MAX_DOCUMENT_DIMENSION {
        return Err(format!(
            "frame {w}x{h} exceeds supported dimensions 1..={MAX_DOCUMENT_DIMENSION}"
        ));
    }
    Ok(())
}

impl Imported {
    pub fn decode(
        name: &str,
        ext: &str,
        bytes: &[u8],
        opts: &ImportOptions,
    ) -> Result<Self, String> {
        if bytes.len() > MAX_IMPORT_BYTES {
            return Err("import exceeds 64 MiB".into());
        }
        let mut limits = Limits::default();
        limits.max_alloc = Some(MAX_DOCUMENT_CEL_PIXELS * 4);
        let input = Cursor::new(bytes);
        let grid = opts.auto || opts.tile.is_some() || opts.duration_ms.is_some();
        let mut result = match ext {
            "ase" | "aseprite" if !grid => Self::aseprite(name, bytes)?,
            "gif" if !grid => {
                if !bytes.ends_with(&[0x3b]) {
                    return Err("missing GIF trailer".into());
                }
                let mut decoder = GifDecoder::new(input).map_err(|e| e.to_string())?;
                decoder.set_limits(limits).map_err(|e| e.to_string())?;
                let (w, h) = decoder.dimensions();
                Self::animation(name, w, h, decoder.into_frames())?
            }
            "png" | "apng" => {
                if !bytes.ends_with(b"\x00\x00\x00\x00IEND\xae\x42\x60\x82") {
                    return Err("missing PNG end chunk".into());
                }
                let decoder = PngDecoder::with_limits(input, limits).map_err(|e| e.to_string())?;
                let (w, h) = decoder.dimensions();
                if decoder.is_apng().map_err(|e| e.to_string())? {
                    if grid {
                        return Err("grid options are for static PNG only".into());
                    }
                    dimensions(w, h)?;
                    let frames = decoder.apng().map_err(|e| e.to_string())?.into_frames();
                    Self::animation(name, w, h, frames)?
                } else {
                    if ext == "apng" {
                        return Err("expected an animated PNG".into());
                    }
                    if u64::from(w) * u64::from(h) > MAX_DOCUMENT_CEL_PIXELS
                        || decoder.total_bytes() > MAX_DOCUMENT_CEL_PIXELS * 4
                    {
                        return Err("PNG exceeds decoded pixel budget".into());
                    }
                    let high_depth = decoder.color_type().bits_per_pixel()
                        > u16::from(decoder.color_type().channel_count()) * 8;
                    let mut sheet = DynamicImage::from_decoder(decoder)
                        .map_err(|e| e.to_string())?
                        .into_rgba8();
                    if let Some(key) = opts.transparent {
                        color_key(&mut sheet, key);
                    }
                    let (tw, th) = if opts.auto {
                        infer_grid(&sheet)?
                    } else {
                        opts.tile.unwrap_or((w, h))
                    };
                    dimensions(tw, th)?;
                    if !w.is_multiple_of(tw) || !h.is_multiple_of(th) {
                        return Err(format!(
                            "{w}x{h} sheet is not evenly divisible by {tw}x{th}"
                        ));
                    }
                    let count = (w / tw) * (h / th);
                    if count as usize > MAX_DOCUMENT_FRAMES {
                        return Err("too many tiles in sheet".into());
                    }
                    let ms = opts.duration_ms.unwrap_or(super::DEFAULT_FRAME_MS);
                    if ms == 0 {
                        return Err("duration must be positive".into());
                    }
                    let mut result = Self::empty(name, tw, th);
                    result.grid = Some([w / tw, h / th]);
                    if high_depth {
                        result
                            .warnings
                            .insert("16-bit PNG channels were converted to 8-bit RGBA.");
                    }
                    if count == 1 {
                        result.push(sheet, ms)?;
                    } else {
                        for i in 0..count {
                            let tile = image::imageops::crop_imm(
                                &sheet,
                                i % (w / tw) * tw,
                                i / (w / tw) * th,
                                tw,
                                th,
                            )
                            .to_image();
                            result.push(tile, ms)?;
                        }
                    }
                    result
                }
            }
            "gif" | "ase" | "aseprite" => return Err("grid options are for static PNG only".into()),
            _ => {
                return Err(format!(
                    "unsupported format '.{ext}', expected .aseprite, .ase, .png, .gif or .apng"
                ));
            }
        };
        let doc = &mut result.document;
        // PNG color keying precedes grid inference so it can reveal gutters.
        if result.grid.is_none()
            && let Some(key) = opts.transparent
        {
            for (_, _, image) in doc.cels.values_mut() {
                color_key(image, key);
            }
        }
        if doc.meta.palette.is_empty() {
            let mut colors = BTreeSet::new();
            'collect: for (_, _, image) in doc.cels.values() {
                for p in image.pixels().filter(|p| p[3] > 0) {
                    colors.insert(p.0);
                    if colors.len() > MAX_PALETTE_COLORS {
                        break 'collect;
                    }
                }
            }
            if colors.len() <= MAX_PALETTE_COLORS {
                doc.meta.palette = colors.into_iter().collect();
            } else {
                result.warnings.insert(
                    "More than 256 colors. Pixels were preserved without locking a palette.",
                );
            }
        }
        doc.meta.validate()?;
        Ok(result)
    }

    fn empty(name: &str, w: u32, h: u32) -> Self {
        let mut document = Document::new(name, w, h);
        document.meta.frames.clear();
        Self {
            grid: None,
            document,
            warnings: BTreeSet::new(),
        }
    }

    fn animation(name: &str, w: u32, h: u32, frames: image::Frames<'_>) -> Result<Self, String> {
        dimensions(w, h)?;
        let mut result = Self::empty(name, w, h);
        for frame in frames {
            let frame = frame.map_err(|e| e.to_string())?;
            let (num, den) = frame.delay().numer_denom_ms();
            if !num.is_multiple_of(den) {
                result
                    .warnings
                    .insert("Fractional frame delays were rounded to milliseconds.");
            }
            let millis = (u64::from(num) + u64::from(den) / 2) / u64::from(den);
            result.push(frame.into_buffer(), millis as u32)?;
        }
        Ok(result)
    }

    fn push(&mut self, image: RgbaImage, duration_ms: u32) -> Result<(), String> {
        let doc = &mut self.document;
        let frame = doc.meta.frames.len();
        if frame >= MAX_DOCUMENT_FRAMES
            || (frame as u64 + 1) * u64::from(doc.meta.w) * u64::from(doc.meta.h)
                > MAX_DOCUMENT_CEL_PIXELS
        {
            return Err("animation exceeds frame or decoded pixel budget".into());
        }
        if image.dimensions() != (doc.meta.w, doc.meta.h) {
            return Err("incomplete animation frame".into());
        }
        doc.meta.frames.push(FrameMeta {
            duration_ms,
            game: None,
        });
        doc.set_cel(0, frame, 0, 0, image)?;
        doc.meta.cels.push(CelMeta {
            layer: 0,
            frame,
            x: 0,
            y: 0,
            file: cel_file(0, frame),
        });
        Ok(())
    }
}

fn color_key(image: &mut RgbaImage, rgb: [u8; 3]) {
    for pixel in image.pixels_mut() {
        if pixel.0[..3] == rgb {
            pixel.0 = [0; 4];
        }
    }
}

/// A grid boundary needs a transparent gutter. Prefer the finest regular
/// subdivision with artwork in each span. Also recognize opaque square strips.
fn infer_grid(image: &RgbaImage) -> Result<(u32, u32), String> {
    let (w, h) = image.dimensions();
    if w > 65536 || h > 65536 {
        return Err("use explicit tile dimensions for large sheets".into());
    }
    let mut cols = vec![false; w as usize];
    let mut rows = vec![false; h as usize];
    for (x, y, p) in image.enumerate_pixels() {
        if p[3] != 0 {
            cols[x as usize] = true;
            rows[y as usize] = true;
        }
    }
    let span = |occupied: &[bool]| {
        let n = occupied.len();
        (2..=n.min(MAX_DOCUMENT_FRAMES))
            .rev()
            .filter(|count| n.is_multiple_of(*count))
            .map(|count| n / count)
            .find(|&step| {
                occupied.chunks_exact(step).all(|cell| cell.contains(&true))
                    && (step..n)
                        .step_by(step)
                        .all(|b| !occupied[b] && !occupied[b - 1])
            })
            .unwrap_or(n) as u32
    };
    let guess = (span(&cols), span(&rows));
    if guess != (w, h) {
        return Ok(guess);
    }
    let side = w.min(h);
    if w != h && w.max(h).is_multiple_of(side) && cols.contains(&true) {
        return Ok((side, side));
    }
    Err("ambiguous grid, supply --tile-w and --tile-h".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apng_composites_partial_frames_before_disposal() {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_animated(3, 0).unwrap();
            let mut writer = encoder.write_header().unwrap();
            writer.set_frame_delay(1, 10).unwrap();
            writer
                .write_image_data(&[255, 0, 0, 255, 0, 0, 0, 0])
                .unwrap();
            writer.set_frame_dimension(1, 1).unwrap();
            writer.set_frame_position(1, 0).unwrap();
            writer.set_dispose_op(png::DisposeOp::Background).unwrap();
            writer.set_frame_delay(3, 20).unwrap();
            writer.write_image_data(&[0, 255, 0, 255]).unwrap();
            writer.set_frame_position(0, 0).unwrap();
            writer.set_blend_op(png::BlendOp::Over).unwrap();
            writer.write_image_data(&[0, 0, 255, 0]).unwrap();
            writer.finish().unwrap();
        }
        let doc = Imported::decode("a", "png", &bytes, &ImportOptions::default())
            .unwrap()
            .document;
        assert_eq!(doc.meta().frames[1].duration_ms, 150);
        assert_eq!(doc.flatten(1).get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(doc.flatten(1).get_pixel(1, 0).0, [0, 255, 0, 255]);
        assert_eq!(doc.flatten(2), doc.flatten(0));
    }

    #[test]
    fn gif_restores_previous_canvas_after_a_partial_frame() {
        // GIF89a, 2x1 logical screen, black/red global palette. Every frame
        // contains one index, encoded as clear, index, end in 3-bit codes.
        let mut gif = b"GIF89a\x02\0\x01\0\x80\0\0\0\0\0\xff\0\0".to_vec();
        for (x, dispose, index) in [(0, 1, 1), (1, 3, 1), (0, 1, 0)] {
            gif.extend([
                0x21,
                0xf9,
                4,
                dispose << 2,
                7,
                0,
                0,
                0,
                0x2c,
                x,
                0,
                0,
                0,
                1,
                0,
                1,
                0,
                0,
                2,
                2,
                0x44 | (index << 3),
                1,
                0,
            ]);
        }
        gif.push(0x3b);
        let doc = Imported::decode("a", "gif", &gif, &ImportOptions::default())
            .unwrap()
            .document;
        assert_eq!(doc.meta().frames[0].duration_ms, 70);
        assert_eq!(doc.flatten(1).get_pixel(1, 0).0, [255, 0, 0, 255]);
        assert_eq!(doc.flatten(2).get_pixel(1, 0).0, [0; 4]);
        assert_eq!(doc.flatten(2).get_pixel(0, 0).0, [0, 0, 0, 255]);
    }
}
