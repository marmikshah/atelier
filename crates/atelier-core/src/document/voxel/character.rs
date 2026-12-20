//! Compile named actions to an ordinary, editable pass. A single draw covers a
//! whole clip, including its gameplay data, without one edit per frame.
use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Block, FP_ONE, FrameGame, rig::Pose, rotation};
use crate::document::{
    DEFAULT_FRAME_MS, MAX_DOCUMENT_CEL_PIXELS, MAX_DOCUMENT_DIMENSION, MAX_DOCUMENT_FRAMES,
    MAX_PALETTE_COLORS, check_name_size, color_or_index, validate_op,
};

type Events = BTreeMap<usize, Vec<String>>;
type Sockets = BTreeMap<String, String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Game {
    #[serde(default)]
    sockets: Sockets,
    collision: Option<[i32; 4]>,
    #[serde(default)]
    events: Events,
}

// Compute the exact same yaw and scale as the rasterizer. The footprint
// encloses the ground contacts, excluding higher parts such as outstretched arms.
pub(super) fn metadata(
    op: &Value,
    frame: usize,
    blocks: &[Block],
    pose: &Pose<'_>,
    spec: &Value,
) -> Result<FrameGame, String> {
    let game = Game::deserialize(spec).map_err(|e| format!("voxel game: {e}"))?;
    let x = op["x"].as_i64().ok_or("missing voxel x")? as i32;
    let y = op["y"].as_i64().ok_or("missing voxel y")? as i32;
    let (s, c) = rotation(
        op["angle_deg"].as_f64().unwrap_or(45.0),
        op["period"].as_i64().unwrap_or(0) as i32,
        frame,
    );
    let mut data = FrameGame {
        pivot: Some([x, y]),
        ..Default::default()
    };
    data.validate()?;
    // Keep the extra half pixel of vertical precision until rounding. Sockets
    // use nearest pixels, ground boxes enclose both fractional edges.
    let unit = 2 * FP_ONE;
    let project = |u, v| [2 * (u * c - v * s), u * s + v * c];
    let round = |n: i64| (n + FP_ONE).div_euclid(unit) as i32;
    for (name, joint) in game.sockets {
        let [u, v, z] = pose.joint(&joint)?;
        let [px, py] = project(u, v);
        data.sockets
            .insert(name, [x + round(px), y + round(py) - z as i32]);
    }
    let bounds = if let Some([dx, dy, w, h]) = game.collision {
        [
            x.checked_add(dx).ok_or("collision x overflow")?,
            y.checked_add(dy).ok_or("collision y overflow")?,
            w,
            h,
        ]
    } else {
        let floor = blocks.iter().map(|b| b.z[0]).min().ok_or("empty model")?;
        let (mut l, mut t, mut r, mut b) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for block in blocks.iter().filter(|block| block.z[0] == floor) {
            for u in block.x {
                for v in block.y {
                    let [px, py] = project(u / FP_ONE, v / FP_ONE);
                    l = l.min(px);
                    t = t.min(py);
                    r = r.max(px);
                    b = b.max(py);
                }
            }
        }
        let floor = |n: i64| n.div_euclid(unit) as i32;
        [
            x + floor(l),
            y + floor(t),
            -floor(-r) - floor(l),
            -floor(-b) - floor(t),
        ]
    };
    data.boxes.insert("feet".into(), bounds);
    if let Some(events) = game.events.get(&frame) {
        data.events.clone_from(events);
    }
    data.validate()?;
    Ok(data)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Character {
    op: String,
    name: String,
    width: u32,
    height: u32,
    #[serde(default)]
    palette: Vec<Value>,
    model: Map<String, Value>,
    directions: usize,
    animations: BTreeMap<String, Clip>,
    outline: Option<Value>,
    #[serde(default)]
    sockets: Sockets,
    collision: Option<[i32; 4]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clip {
    frames: usize,
    duration_ms: Option<u32>,
    rig: Option<Map<String, Value>>,
    #[serde(default)]
    events: Events,
}

fn merge_rig(base: Option<&Value>, clip: &Clip) -> Result<Option<Value>, String> {
    if base.is_none() && clip.rig.is_none() {
        return Ok(None);
    }
    let mut rig = base.cloned().unwrap_or_else(|| json!({"joints":{}}));
    if !rig["joints"].is_object() {
        return Err("model.rig needs a joints object".into());
    }
    if rig.get("start").is_some() {
        return Err("character clips set their own start, omit model.rig.start".into());
    }
    if let Some(n) = rig.get("period")
        && n.as_u64()
            .is_none_or(|n| !(1..=MAX_DOCUMENT_FRAMES as u64).contains(&n))
    {
        return Err("invalid model.rig.period".into());
    }
    if let Some(overrides) = &clip.rig {
        for (name, value) in overrides {
            match name.as_str() {
                "joints" => {
                    let joints = value.as_object().ok_or("clip joints must be an object")?;
                    for (joint, keys) in joints {
                        rig["joints"][joint] = keys.clone();
                    }
                }
                "bones" => rig["bones"] = value.clone(),
                "period" if value.as_u64() == Some(clip.frames as u64) => (),
                _ => {
                    return Err(format!(
                        "invalid clip rig '{name}', period must match frames"
                    ));
                }
            }
        }
    }
    rig["period"] = json!(clip.frames);
    Ok(Some(rig))
}

// These limits match doc_apply. Check size incrementally before duplicating
// a large model across many headings. Keep all drawing edits consecutive to
// reuse the batch renderer's open document.
#[derive(Default)]
struct Pass {
    setup: Vec<Value>,
    draws: Vec<Value>,
    bytes: usize,
}

impl Pass {
    fn add(&mut self, name: &str, arguments: Value) -> Result<(), String> {
        self.bytes += serde_json::to_vec(&arguments)
            .map_err(|e| e.to_string())?
            .len();
        if self.setup.len() + self.draws.len() >= 256 || self.bytes > 8 * 1024 * 1024 {
            return Err("voxel character exceeds 256 edits or 8 MiB, split the actions".into());
        }
        let edits = if matches!(name, "doc_draw" | "doc_fx") {
            &mut self.draws
        } else {
            &mut self.setup
        };
        edits.push(json!({"name":name,"arguments":arguments}));
        Ok(())
    }
}

/// Expand one `voxel_character` description into an ordinary `doc_apply` pass.
/// Clip names sort lexically. Each direction preserves the clip-local phase.
pub fn character_pass(source: &Value) -> Result<Value, String> {
    let spec = Character::deserialize(source).map_err(|e| format!("voxel character: {e}"))?;
    let dirs: &[&str] = match spec.directions {
        1 => &["s"],
        4 => &["s", "w", "n", "e"],
        8 => &["s", "sw", "w", "nw", "n", "ne", "e", "se"],
        _ => return Err("directions must be 1, 4 or 8".into()),
    };
    if spec.op != "voxel_character" || spec.animations.is_empty() || spec.name.trim().is_empty() {
        return Err("expected op=voxel_character with a name and at least one animation".into());
    }
    check_name_size("character", &spec.name)?;
    if ![spec.width, spec.height]
        .into_iter()
        .all(|n| (1..=MAX_DOCUMENT_DIMENSION).contains(&n))
    {
        return Err(format!(
            "character dimensions must be 1..={MAX_DOCUMENT_DIMENSION}"
        ));
    }
    let pixels = u64::from(spec.width) * u64::from(spec.height);
    let mut frames = 0;
    for (name, action) in &spec.animations {
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            return Err("animation names must be nonblank without control characters".into());
        }
        check_name_size("character tag", &format!("{name}_sw"))?;
        if !(1..=256).contains(&action.frames)
            || action.duration_ms == Some(0)
            || action.events.keys().any(|t| *t >= action.frames)
        {
            return Err(format!(
                "{name} needs 1..=256 frames, positive duration and events inside the clip"
            ));
        }
        frames += action.frames * dirs.len();
        if frames > MAX_DOCUMENT_FRAMES || frames as u64 * pixels > MAX_DOCUMENT_CEL_PIXELS {
            return Err("character exceeds the document frame or pixel budget".into());
        }
    }
    for key in spec.model.keys() {
        if !matches!(
            key.as_str(),
            "x" | "y" | "boxes" | "colors" | "size" | "rig"
        ) {
            return Err(format!("unexpected voxel model field '{key}'"));
        }
    }
    let mut pass = Pass::default();
    pass.add(
        "doc_new",
        json!({"name":spec.name,"width":spec.width,"height":spec.height}),
    )?;
    if spec.palette.len() > MAX_PALETTE_COLORS {
        return Err("character palette exceeds 256 colors".into());
    }
    let palette = spec
        .palette
        .iter()
        .map(|v| color_or_index(v, &[]))
        .collect::<Result<Vec<_>, _>>()?;
    if !palette.is_empty() {
        pass.add("doc_palette", json!({"op":"set","colors":spec.palette}))?;
    }
    if let Some(colors) = spec.model.get("colors").and_then(Value::as_array) {
        for v in colors {
            color_or_index(v, &palette)?;
        }
    }
    if let Some(outline) = &spec.outline {
        color_or_index(outline, &palette)?;
    }
    let mut start = 0;
    for (name, clip) in &spec.animations {
        let duration = clip.duration_ms.unwrap_or(DEFAULT_FRAME_MS);
        let mut add = clip.frames * dirs.len();
        if start == 0 {
            pass.add(
                "doc_frame",
                json!({"op":"duration","frame":0,"duration_ms":duration}),
            )?;
            add -= 1;
        }
        while add > 0 {
            let count = add.min(256);
            pass.add(
                "doc_frame",
                json!({"op":"add","count":count,"duration_ms":duration}),
            )?;
            add -= count;
        }
        let rig = merge_rig(spec.model.get("rig"), clip)?;
        for (i, dir) in dirs.iter().enumerate() {
            let end = start + clip.frames - 1;
            let tag = format!("{name}_{dir}");
            pass.add("doc_add_tag", json!({"name":tag,"from":start,"to":end}))?;
            let mut op = Value::Object(spec.model.clone());
            op["op"] = json!("voxel");
            op["angle_deg"] = json!(i * 360 / dirs.len());
            if let Some(rig) = &rig {
                op["rig"] = rig.clone();
                op["rig"]["start"] = json!(start);
            }
            let events: Events = clip
                .events
                .iter()
                .map(|(&t, e)| (start + t, e.clone()))
                .collect();
            op["game"] = json!({"sockets":spec.sockets,"collision":spec.collision,"events":events});
            validate_op(&op).map_err(|e| format!("{tag}: {e}"))?;
            // Check every pose, including stretched bones and projected sockets.
            for frame in start..=end {
                super::parse_boxes(&op, frame).map_err(|e| format!("{tag} frame {frame}: {e}"))?;
            }
            let span = (u64::from(MAX_DOCUMENT_DIMENSION).pow(2) / pixels).min(256) as usize;
            for first in (start..=end).step_by(span) {
                let last = end.min(first + span - 1);
                op["layer"] = json!(0);
                op["frame"] = json!(first);
                op["frame_to"] = json!(last);
                pass.add("doc_draw", op.clone())?;
                if let Some(color) = &spec.outline {
                    pass.add(
                        "doc_fx",
                        json!({"op":"outline","color":color,"layer":0,"frame":first,"frame_to":last}),
                    )?;
                }
            }
            start = end + 1;
        }
    }
    pass.setup.extend(pass.draws);
    Ok(json!({"ops":pass.setup}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    fn source() -> Value {
        json!({
            "op":"voxel_character","name":"button","width":32,"height":32,
            "model":{"x":16,"y":22,"size":2,"colors":[0,1,2],
                "boxes":[[-2,-1,0,4,2,3,0],[-1,-1,0,2,2,1,0,"hand"]],
                "rig":{"joints":{"hand":[[0,2,0,4]]}}},
            "palette":["#114466","#4488aa","#bbeeff"],"directions":4,
            "sockets":{"grip":"hand"},
            "animations":{"idle":{"frames":1},"reach":{"frames":3,
                "rig":{"joints":{"hand":[[0,2,0,4],[2,4,2,5]]}},
                "events":{"1":["release"]}}}
        })
    }

    #[test]
    fn clip_start_resets_pose_and_projects_scaled_game_data() {
        let pass = character_pass(&source()).unwrap();
        let mut doc = Document::new("button", 32, 32);
        doc.set_palette(vec![[0, 0, 0, 255]; 3]).unwrap();
        doc.add_frames(100, None, 15).unwrap();
        for edit in pass["ops"].as_array().unwrap() {
            if edit["name"] != "doc_draw" {
                continue;
            }
            let mut op = edit["arguments"].clone();
            let a = op.as_object_mut().unwrap();
            a.remove("layer");
            let start = a.remove("frame").unwrap().as_u64().unwrap() as usize;
            let end = a.remove("frame_to").unwrap().as_u64().unwrap() as usize;
            for i in start..=end {
                doc.apply_op(0, i, &op).unwrap();
            }
        }
        let game = |i: usize| doc.meta().frames[i].game.as_ref().unwrap();
        assert_eq!(game(4).sockets["grip"], [20, 14]);
        assert_eq!(game(5).sockets["grip"], [22, 14]);
        assert_eq!(game(5).boxes["feet"], [12, 21, 8, 2]);
        assert_eq!(game(7).sockets["grip"], [16, 16]);
        assert_eq!(game(7).boxes["feet"], [14, 20, 4, 4]);
        for i in 0..16 {
            assert_eq!(game(i).pivot, Some([16, 22]));
            assert_eq!(game(i).events == ["release"], [5, 8, 11, 14].contains(&i));
        }
    }

    #[test]
    fn rejects_invalid_timelines_and_attachments_before_output() {
        for (key, bad) in [
            ("/directions", json!(5)),
            ("/width", json!(0)),
            ("/animations/reach/frames", json!(0)),
            ("/model/colors", json!([1, 2, 4])),
            ("/animations/reach/events", json!({"3":["bad"]})),
            ("/sockets/grip", json!("unknown")),
            ("/model/rig/joints/hand", json!([])),
            ("/animations/reach/rig", json!({"typo":{}})),
            ("/model/y", json!(i32::MAX)),
        ] {
            let mut request = source();
            *request.pointer_mut(key).unwrap() = bad;
            assert!(character_pass(&request).is_err(), "{key}");
        }
        let mut request = source();
        request["collision"] = json!([0, 0, 0, 12]);
        assert!(character_pass(&request).is_err());
        request["collision"] = json!([i32::MAX, 0, 4, 12]);
        assert!(character_pass(&request).is_err());
    }

    #[test]
    fn footprint_keeps_fractional_ground_contact_on_either_side_of_the_origin() {
        let mut op = json!({"op":"voxel","x":10,"y":10,"game":{},"angle_deg":0,
            "colors":[0,1,2],"boxes":[[0,1,0,1,1,1,0]]});
        for (depth, top) in [(1, 10), (-1, 9)] {
            op["boxes"][0][1] = json!(depth);
            let (_, data) = super::super::parse_boxes(&op, 0).unwrap();
            assert_eq!(data.unwrap().boxes["feet"], [10, top, 1, 1]);
        }
    }

    #[test]
    fn sprig_has_all_six_animations_in_eight_directions() {
        let src = include_str!("../../../../../showcase/projects/sprig/character.json");
        let pass = character_pass(&serde_json::from_str(src).unwrap()).unwrap();
        let ops = pass["ops"].as_array().unwrap();
        let tags: Vec<_> = ops
            .iter()
            .filter(|edit| edit["name"] == "doc_add_tag")
            .collect();
        assert_eq!(tags.len(), 48);
        assert_eq!(tags.last().unwrap()["arguments"]["to"], 335);
        assert!(ops.len() <= 256);
    }
}
