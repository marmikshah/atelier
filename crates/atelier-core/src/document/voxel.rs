//! Render a box model directly into a cel, with one depth sample per pixel.
//! A column shares the same ground-plane ray all the way up the screen.

mod character;
mod rig;

pub use character::character_pass;

use image::RgbaImage;
use serde::Deserialize;
use serde_json::Value;

use super::FrameGame;
use super::motion::{FP_ONE, cos_mdeg_q16, sin_mdeg_q16};
use crate::raster;

pub(super) use rig::MAX_JOINTS;

pub(super) const MAX_BOXES: usize = 512;
const LIMIT: i64 = 256;
const MAX_SIZE: i64 = 64;

pub(super) struct Block {
    x: [i64; 2],
    y: [i64; 2],
    z: [i64; 2],
    material: usize,
}

struct Model {
    size: i64,
    materials: i64,
    work: i64,
    blocks: Vec<Block>,
}

impl Model {
    // Static boxes and generated bones share one depth pass and one budget.
    // Each block costs at most its projected bounding rectangle plus rounding.
    fn add(
        &mut self,
        [x, y, z]: [i64; 3],
        [w, d, h]: [i64; 3],
        material: i64,
    ) -> Result<(), String> {
        if !(0..self.materials).contains(&material) {
            return Err(format!("voxel has no color triple for material {material}"));
        }
        if self.blocks.len() >= MAX_BOXES {
            return Err(format!(
                "voxel exceeds {MAX_BOXES} boxes including bone samples"
            ));
        }
        let span = w + d;
        self.work += (span + 2) * (span / 2 + h + 2);
        if self.work > raster::MAX_OUTPUT_PIXELS as i64 {
            return Err("voxel projected area exceeds pixel budget, reduce size or boxes".into());
        }
        let bounds = |a, extent| [a * FP_ONE, (a + extent) * FP_ONE];
        self.blocks.push(Block {
            x: bounds(x, w),
            y: bounds(y, d),
            z: bounds(z, h),
            material: material as usize,
        });
        Ok(())
    }
}

pub(super) fn parse_boxes(
    op: &Value,
    frame: usize,
) -> Result<(Vec<Block>, Option<FrameGame>), String> {
    let size = op["size"].as_i64().unwrap_or(1);
    if !(1..=MAX_SIZE).contains(&size) {
        return Err(format!("voxel size must be 1..={MAX_SIZE}"));
    }
    if op["period"].as_i64().is_some_and(|n| n < 1) {
        return Err("voxel period must be positive".into());
    }
    let count = op["colors"].as_array().map_or(0, Vec::len);
    if count == 0 || !count.is_multiple_of(3) {
        return Err("voxel colors needs one [X side, Y side, top] triple per material".into());
    }
    let boxes = op["boxes"]
        .as_array()
        .filter(|b| b.len() <= MAX_BOXES)
        .ok_or_else(|| format!("voxel boxes must be an array of at most {MAX_BOXES} entries"))?;
    let mut model = Model {
        size,
        materials: (count / 3) as i64,
        work: 0,
        blocks: Vec::with_capacity(boxes.len()),
    };
    let pose = match op.get("rig") {
        Some(rig) => rig::Pose::read(rig, frame, &mut model)?,
        None => rig::Pose::default(),
    };
    for (i, entry) in boxes.iter().enumerate() {
        let invalid =
            || format!("voxel boxes[{i}] needs [x,y,z,w,d,h,material] with an optional joint name");
        let ([x, y, z, w, d, h, m], [dx, dy, dz]) = if entry.get(7).is_some() {
            let (x, y, z, w, d, h, m, name) =
                <(i64, i64, i64, i64, i64, i64, i64, &str)>::deserialize(entry)
                    .map_err(|_| invalid())?;
            ([x, y, z, w, d, h, m], pose.joint(name)?)
        } else {
            (
                <[i64; 7]>::deserialize(entry).map_err(|_| invalid())?,
                [0; 3],
            )
        };
        if ![x, y, z].iter().all(|v| (-LIMIT..=LIMIT).contains(v))
            || ![w, d, h].iter().all(|v| (1..=LIMIT).contains(v))
        {
            return Err(format!(
                "voxel boxes[{i}] needs coordinates within ±{LIMIT} and dimensions 1..={LIMIT}"
            ));
        }
        model.add(
            [x * size + dx, y * size + dy, z * size + dz],
            [w * size, d * size, h * size],
            m,
        )?;
    }
    if model.blocks.is_empty() {
        return Err("voxel needs at least one box or bone".into());
    }
    let game = op
        .get("game")
        .map(|value| character::metadata(op, frame, &model.blocks, &pose, value))
        .transpose()?;
    Ok((model.blocks, game))
}

// Interval of depths t for which lo <= origin + direction*t < hi.
// At a cardinal view one axis is parallel to the ray.
fn slab([lo, hi]: [i64; 2], origin: i64, direction: i64) -> Option<(i64, i64)> {
    if direction == 0 {
        return (lo..hi).contains(&origin).then_some((i64::MIN, i64::MAX));
    }
    let a = (lo - origin) * FP_ONE / direction;
    let b = (hi - origin) * FP_ONE / direction;
    Some((a.min(b), a.max(b)))
}

fn rotation(angle: f64, period: i32, frame: usize) -> (i64, i64) {
    let mut yaw = (angle.rem_euclid(360.0) * 1000.0).round() as i64;
    if period > 0 {
        yaw += (frame % period as usize) as i64 * 360_000 / i64::from(period);
    }
    (sin_mdeg_q16(yaw), cos_mdeg_q16(yaw))
}

pub(super) fn draw(
    img: &mut RgbaImage,
    boxes: &[Block],
    colors: &[[u8; 4]],
    x: i32,
    y: i32,
    angle: f64,
    period: i32,
    frame: usize,
) {
    let (s, c) = rotation(angle, period, frame);
    let mut column = vec![(i64::MIN, 0); img.height() as usize];
    let base = i64::from(y) * FP_ONE;
    for px in 0..img.width() {
        let u = i64::from(px) - i64::from(x);
        // Cull distant anchors before scaling to fixed point.
        if u.abs() > 6 * LIMIT * MAX_SIZE {
            continue;
        }
        column.fill((i64::MIN, 0));
        // Inverse projection at pixel centres. World X = c*u + s*t,
        // Y = -s*u + c*t. Screen v = t/2 - Z gives 2:1 edges at 45°.
        let u2 = 2 * u + 1;
        for b in boxes {
            let Some((x0, x1)) = slab(b.x, c * u2 / 2, s) else {
                continue;
            };
            let Some((y0, y1)) = slab(b.y, -s * u2 / 2, c) else {
                continue;
            };
            let (far, near) = (x0.max(y0), x1.min(y1));
            if far >= near {
                continue;
            }
            let row = |v: i64| {
                ((base + v + FP_ONE / 2 - 1) >> 16).clamp(0, i64::from(img.height())) as usize
            };
            let start = row(far / 2 - b.z[1]);
            let end = row(near / 2 - b.z[0]);
            for (offset, hit) in column[start..end].iter_mut().enumerate() {
                let v = (start + offset) as i64 * FP_ONE + FP_ONE / 2 - base;
                let top = 2 * (v + b.z[1]);
                let depth = near.min(top);
                // Resolve coplanar details in recipe order.
                if depth >= hit.0 {
                    let face = if top < near { 2 } else { usize::from(y1 <= x1) };
                    *hit = (depth, 3 * b.material + face);
                }
            }
        }
        for (py, &(depth, index)) in column.iter().enumerate() {
            if depth != i64::MIN {
                let pixel = img.get_pixel_mut(px, py as u32);
                pixel.0 = raster::over(pixel.0, colors[index]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, validate_op};
    use serde_json::json;

    fn model() -> Value {
        json!({
            "op":"voxel", "x":12, "y":16, "angle_deg":0, "size":2,
            "colors":["#ff0000", "#00ff00", "#0000ff"],
            "boxes":[[-2,-2,0,4,4,4,0]]
        })
    }

    #[test]
    fn faces_use_exact_palette_entries_and_erase_the_same_silhouette() {
        let mut doc = Document::new("faces", 24, 24);
        let palette = vec![[100, 0, 0, 255], [0, 150, 0, 255], [0, 0, 200, 255]];
        doc.set_palette(palette.clone()).unwrap();
        let mut op = model();
        op["colors"] = json!([0, 1, 2]);
        for (angle, side) in [(0, 1), (90, 0), (180, 1), (-90, 0)] {
            op["angle_deg"] = json!(angle);
            doc.apply_op(0, 0, &op).unwrap();
            let img = doc.cel_image(0, 0).unwrap();
            for (x, y, pixel) in img.enumerate_pixels() {
                let expected = match (x, y) {
                    (8..16, 6..10) => palette[2],
                    (8..16, 10..18) => palette[side],
                    _ => [0; 4],
                };
                assert_eq!(pixel.0, expected, "{angle}° at {x},{y}");
            }
        }
        op["erase"] = json!(true);
        doc.apply_op(0, 0, &op).unwrap();
        assert!(doc.cel_image(0, 0).unwrap().pixels().all(|p| p.0[3] == 0));
    }

    #[test]
    fn front_block_occludes_back_block_until_the_view_reverses() {
        let mut doc = Document::new("depth", 24, 24);
        let mut op = model();
        op["colors"] = json!([
            "#ff0000", "#ff0000", "#ff0000", "#0000ff", "#0000ff", "#0000ff"
        ]);
        op["boxes"] = json!([[-2, 0, 0, 4, 2, 4, 0], [-2, -2, 0, 4, 2, 4, 1]]);
        for (angle, expected) in [(0, [255, 0, 0, 255]), (180, [0, 0, 255, 255])] {
            op["angle_deg"] = json!(angle);
            doc.apply_op(0, 0, &op).unwrap();
            assert_eq!(doc.get_pixel(0, 0, 12, 12).unwrap(), expected);
        }
    }

    #[test]
    fn adjacent_blocks_join_without_seams() {
        let mut op = model();
        for angle in (0..360).step_by(5) {
            let mut doc = Document::new("split", 24, 24);
            doc.add_frames(100, None, 1).unwrap();
            op["angle_deg"] = json!(angle);
            doc.apply_op(0, 0, &op).unwrap();
            let mut split = op.clone();
            split["boxes"] = json!([[-2, -2, 0, 2, 4, 4, 0], [0, -2, 0, 2, 4, 4, 0]]);
            doc.apply_op(0, 1, &split).unwrap();
            assert_eq!(
                doc.cel_image(0, 0).unwrap(),
                doc.cel_image(0, 1).unwrap(),
                "{angle}°"
            );
        }
    }

    #[test]
    fn malformed_or_excessive_models_fail_before_drawing() {
        let mut doc = Document::new("errors", 24, 24);
        for (key, value) in [
            ("colors", json!([0, 1])),
            ("size", json!(65)),
            ("period", json!(0)),
            ("boxes", json!([])),
            ("boxes", json!([[0, 0, 0, 1, 1, 1]])),
            ("boxes", json!([[0, 0, 0, 1, 1, 1, 0, 2]])),
            ("boxes", json!([[0, 0, 0, 1, 1, 1, 1]])),
            ("boxes", json!([[0, 0, 0, 1, 0, 1, 0]])),
            ("boxes", json!([[0, 0.5, 0, 1, 1, 1, 0]])),
            ("boxes", json!([[i64::MIN, 0, 0, 1, 1, 1, 0]])),
            ("boxes", json!(vec![[0, 0, 0, 1, 1, 1, 0]; MAX_BOXES + 1])),
            ("boxes", json!(vec![[0, 0, 0, 256, 256, 256, 0]; 128])),
        ] {
            let mut op = model();
            op[key] = value;
            assert!(validate_op(&op).is_err(), "{op}");
            assert!(doc.apply_op(0, 0, &op).is_err());
        }
        assert!(doc.cel_keys().is_empty());
    }
}
