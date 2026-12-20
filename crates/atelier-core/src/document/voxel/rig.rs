//! Sparse joint tracks in model space. The camera and pose clocks are independent.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use super::{LIMIT, MAX_BOXES, Model};
use crate::document::{MAX_DOCUMENT_FRAMES, MAX_OPERATION_POINTS};

pub(in crate::document) const MAX_JOINTS: usize = 128;

type Position = [i64; 3];
type Key = [i64; 4];

/// Linear interpolation rounded once to the nearest pixel after applying size.
/// Ties go towards positive infinity, so translating a track by a whole pixel
/// always translates the rendered joint by that same pixel.
fn between(a: Position, b: Position, elapsed: i64, duration: i64) -> Position {
    std::array::from_fn(|i| a[i] + ((b[i] - a[i]) * elapsed + duration / 2).div_euclid(duration))
}

fn sample(keys: &[Key], frame: usize, period: Option<i64>, size: i64) -> Position {
    let t = period.map_or(frame as i64, |p| frame as i64 % p);
    let pos = |[_, x, y, z]: Key| [x * size, y * size, z * size];
    let i = keys.partition_point(|k| k[0] <= t);
    let first = keys[0];
    let last = keys[keys.len() - 1];
    if i == 0 || i == keys.len() {
        // Hold endpoints for one-shots. A loop also interpolates the gap
        // between its last key and the first key of the next cycle.
        let Some(p) = period else {
            return pos(if i == 0 { first } else { last });
        };
        return between(
            pos(last),
            pos(first),
            (t - last[0]).rem_euclid(p),
            p + first[0] - last[0],
        );
    }
    let (a, b) = (keys[i - 1], keys[i]);
    between(pos(a), pos(b), t - a[0], b[0] - a[0])
}

#[derive(Default)]
pub(super) struct Pose<'a>(BTreeMap<&'a str, Position>);

impl<'a> Pose<'a> {
    pub(super) fn joint(&self, name: &str) -> Result<Position, String> {
        self.0
            .get(name)
            .copied()
            .ok_or_else(|| format!("voxel: unknown joint '{name}'"))
    }

    pub(super) fn read(rig: &'a Value, frame: usize, model: &mut Model) -> Result<Self, String> {
        let fields = rig.as_object().ok_or("voxel rig must be an object")?;
        for field in fields.keys() {
            if !matches!(field.as_str(), "period" | "joints" | "bones" | "start") {
                return Err(format!("voxel rig: unknown field '{field}'"));
            }
        }
        let max = MAX_DOCUMENT_FRAMES as i64;
        let frame = match rig.get("start") {
            None => frame,
            Some(start) => frame.saturating_sub(
                start
                    .as_u64()
                    .filter(|&n| n < MAX_DOCUMENT_FRAMES as u64)
                    .ok_or("voxel rig.start must be a document frame index")?
                    as usize,
            ),
        };
        let period = match rig.get("period") {
            None => None,
            Some(n) => Some(
                n.as_i64()
                    .filter(|v| (1..=max).contains(v))
                    .ok_or_else(|| format!("voxel rig.period must be 1..={max}"))?,
            ),
        };
        let tracks = rig["joints"]
            .as_object()
            .filter(|j| (1..=MAX_JOINTS).contains(&j.len()))
            .ok_or_else(|| format!("voxel rig.joints needs 1..={MAX_JOINTS} named tracks"))?;
        let mut pose = Self::default();
        let mut key_count = 0;
        for (name, track) in tracks {
            if name.trim().is_empty() || name.len() > 64 {
                return Err("voxel joint names must be nonblank and at most 64 bytes".into());
            }
            let values = track
                .as_array()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("voxel joint '{name}' needs at least one key"))?;
            key_count += values.len();
            if key_count > MAX_OPERATION_POINTS {
                return Err(format!(
                    "voxel rig exceeds {MAX_OPERATION_POINTS} total keys"
                ));
            }
            let mut keys = Vec::with_capacity(values.len());
            let mut previous = -1;
            for (index, value) in values.iter().enumerate() {
                let key = Key::deserialize(value).map_err(|_| {
                    format!("voxel joint '{name}' key {index} must be [frame,x,y,z] integers")
                })?;
                if key[0] <= previous || key[0] >= period.unwrap_or(max) {
                    return Err(format!(
                        "voxel joint '{name}' needs strictly increasing frames in 0..{}",
                        period.unwrap_or(max)
                    ));
                }
                if !key[1..].iter().all(|v| (-LIMIT..=LIMIT).contains(v)) {
                    return Err(format!("voxel joint '{name}' key {index} exceeds ±{LIMIT}"));
                }
                previous = key[0];
                keys.push(key);
            }
            pose.0
                .insert(name, sample(&keys, frame, period, model.size));
        }

        if let Some(bones) = rig.get("bones") {
            pose.add_bones(bones, model)?;
        }
        Ok(pose)
    }

    fn add_bones(&self, bones: &Value, model: &mut Model) -> Result<(), String> {
        let bones = bones
            .as_array()
            .filter(|v| v.len() <= MAX_BOXES)
            .ok_or_else(|| {
                format!("voxel rig.bones must be an array of at most {MAX_BOXES} bones")
            })?;
        for (i, bone) in bones.iter().enumerate() {
            let (from, to, width, material) = <(&str, &str, i64, i64)>::deserialize(bone)
                .map_err(|_| format!("voxel rig.bones[{i}] must be [from,to,width,material]"))?;
            if !(1..=LIMIT).contains(&width) {
                return Err(format!("voxel rig.bones[{i}] width must be 1..={LIMIT}"));
            }
            let a = self.joint(from)?;
            let b = self.joint(to)?;
            // Sample along the longest axis. Overlap the cubes so a
            // diagonal bone stays connected as its endpoints move.
            let side = width * model.size;
            let span = (0..3).map(|j| (a[j] - b[j]).abs()).max().unwrap();
            let step = (side / 2).max(1);
            let steps = (span + step - 1) / step;
            for n in 0..=steps {
                let center = between(a, b, n, steps.max(1));
                model.add(center.map(|v| v - side / 2), [side; 3], material)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, validate_op};
    use serde_json::json;

    fn model() -> Value {
        json!({
            "op":"voxel", "x":16, "y":20, "size":2, "angle_deg":0,
            "colors":["#441122", "#ff6644", "#ffeeaa"],
            "rig":{"joints":{"hand":[[0,-2,0,1], [4,2,0,3]]}},
            "boxes":[[-1,-1,0,2,2,2,0,"hand"]]
        })
    }

    #[test]
    fn sparse_tracks_hold_or_wrap_even_when_the_first_key_is_late() {
        let keys = [[2, -2, 0, 0], [6, 2, 4, 1]];
        assert_eq!(sample(&keys, 0, None, 4), [-8, 0, 0]);
        assert_eq!(sample(&keys, 3, None, 4), [-4, 4, 1]);
        assert_eq!(sample(&keys, 8, None, 4), [8, 16, 4]);
        assert_eq!(sample(&keys, 7, Some(8), 4), [4, 12, 3]);
        assert_eq!(sample(&keys, 0, Some(8), 4), [0, 8, 2]);
        assert_eq!(sample(&keys, 9, Some(8), 4), [-4, 4, 1]);
        assert_eq!(sample(&keys, 10, Some(8), 4), [-8, 0, 0]);
        assert_eq!(sample(&keys[..1], 17, Some(8), 4), [-8, 0, 0]);
    }

    #[test]
    fn attached_boxes_follow_joints_in_model_space_before_camera_rotation() {
        let mut doc = Document::new("hand", 32, 32);
        doc.add_frames(100, None, 8).unwrap();
        let mut op = model();
        op["period"] = json!(8);
        op["rig"]["period"] = json!(4);
        op["rig"]["joints"]["hand"][1][0] = json!(2);
        let mut reference = Document::new("still", 32, 32);
        reference.add_frames(100, None, 8).unwrap();
        for frame in 0..=8 {
            doc.apply_op(0, frame, &op).unwrap();
            let offset = [0, 1, 2, 1][frame % 4];
            let mut still = model();
            still.as_object_mut().unwrap().remove("rig");
            still["boxes"] = json!([[-3 + 2 * offset, -1, 1 + offset, 2, 2, 2, 0]]);
            still["angle_deg"] = json!(frame * 45);
            reference.apply_op(0, frame, &still).unwrap();
            assert_eq!(
                doc.cel_image(0, frame).unwrap(),
                reference.cel_image(0, frame).unwrap()
            );
        }
    }

    #[test]
    fn bones_and_boxes_share_depth_and_coplanar_attachments_win() {
        let mut op = model();
        op["rig"] = json!({"joints":{"a":[[0,-3,0,1]],"b":[[0,3,0,1]]},"bones":[["a","b",2,0]]});
        op["colors"] = json!([
            "#ff0000", "#ff0000", "#ff0000", "#0000ff", "#0000ff", "#0000ff"
        ]);
        op["boxes"] = json!([[0, 0, 0, 2, 1, 2, 1], [-3, -2, 0, 2, 1, 2, 1]]);
        let mut doc = Document::new("bone", 32, 32);
        doc.apply_op(0, 0, &op).unwrap();
        for x in 8..24 {
            let expected = if (16..20).contains(&x) {
                [0, 0, 255, 255]
            } else {
                [255, 0, 0, 255]
            };
            assert_eq!(doc.get_pixel(0, 0, x, 18).unwrap(), expected);
        }
        op["boxes"] = json!([]);
        op["rig"]["bones"] = json!([["a", "a", 1, 0]]);
        assert_eq!(super::super::parse_boxes(&op, 0).unwrap().0.len(), 1);
    }

    #[test]
    fn expanding_bones_observe_the_budget_before_compositing() {
        let mut doc = Document::new("stretch", 32, 32);
        doc.add_frames(100, None, 1).unwrap();
        let mut op = model();
        op["opacity"] = json!(128);
        op["rig"] = json!({
            "joints":{"root":[[0,-256,0,0]],"hand":[[0,-255,0,0],[1,256,0,0]]},
            "bones":[["root","hand",1,0]]
        });
        assert!(validate_op(&op).is_ok());
        let err = doc.apply_op(0, 1, &op).unwrap_err();
        assert!(err.contains("bone samples"), "{err}");
        assert!(doc.cel_keys().is_empty());
    }

    #[test]
    fn invalid_rigs_fail_before_touching_the_cel() {
        let mut doc = Document::new("bad", 32, 32);
        for rig in [
            json!(null),
            json!({}),
            json!({"joints":{}}),
            json!({"joints":{"hand":[]}}),
            json!({"joints":{"hand":[[0,0,0,0]]},"typo":true}),
            json!({"joints":{"wrong":[[0,0,0,0]]}}),
            json!({"joints":{"hand":[[0,0,0]]}}),
            json!({"joints":{"hand":[[0,257,0,0]]}}),
            json!({"joints":{"hand":[[0,0,0,0],[0,1,0,0]]}}),
            json!({"joints":{"hand":[[1,0,0,0],[0,1,0,0]]}}),
            json!({"joints":{"hand":[[0,0,0,0]]},"period":0}),
            json!({"joints":{"hand":[[3,0,0,0]]},"period":3}),
            json!({"joints":{"hand":[[0,0,0,0]]},"bones":[["hand","missing",1,0]]}),
            json!({"joints":{"hand":[[0,0,0,0]]},"bones":[["hand","hand",0,0]]}),
            json!({"joints":{"hand":[[0,0,0,0]]},"bones":[["hand","hand",1,1]]}),
            json!({"joints":{"hand":[[0,-256,0,0]],"tip":[[0,256,0,0]]},"bones":[["hand","tip",1,0]]}),
        ] {
            let mut op = model();
            op["rig"] = rig;
            assert!(validate_op(&op).is_err(), "{op}");
            assert!(doc.apply_op(0, 0, &op).is_err());
        }
        assert!(doc.cel_keys().is_empty());
    }
}
