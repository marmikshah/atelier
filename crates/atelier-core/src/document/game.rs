//! Per-frame data in untrimmed source pixels. This data never changes raster output.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Document;

#[derive(Serialize, Deserialize, JsonSchema, Default, Clone, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct FrameGame {
    /// Origin relative to the top left of the untrimmed sprite.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[i32; 2]>,
    /// Named attachment points in source pixels.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sockets: BTreeMap<String, [i32; 2]>,
    /// Axis-aligned collision rectangles [x, y, width, height].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub boxes: BTreeMap<String, [i32; 4]>,
    /// Ordered event names fired on entry into this frame.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
}

impl FrameGame {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.sockets.len() + self.boxes.len() + self.events.len() > 32 {
            return Err("at most 32 sockets, boxes and events per frame".into());
        }
        for name in self
            .sockets
            .keys()
            .chain(self.boxes.keys())
            .chain(&self.events)
        {
            if name.trim().is_empty() || name.len() > 96 || name.chars().any(char::is_control) {
                return Err("game names must be 1..96 bytes without control characters".into());
            }
        }
        let points = self.pivot.iter().chain(self.sockets.values()).flatten();
        if points
            .chain(self.boxes.values().flatten())
            .any(|n| n.unsigned_abs() > 65536)
        {
            return Err("game coordinates must be within ±65536 pixels".into());
        }
        if self.boxes.values().any(|b| b[2] <= 0 || b[3] <= 0) {
            return Err("collision boxes require positive width and height".into());
        }
        Ok(())
    }

    pub(super) fn rescale(&mut self, up: bool, factor: i32) -> Result<(), String> {
        let scale = |n: i32| if up { n * factor } else { n.div_euclid(factor) };
        for point in self.pivot.iter_mut().chain(self.sockets.values_mut()) {
            *point = point.map(scale);
        }
        for b in self.boxes.values_mut() {
            // Round the far edges out so thin boxes survive reduction.
            let [x, y, w, h] = *b;
            *b = [
                scale(x),
                scale(y),
                -scale(-x - w) - scale(x),
                -scale(-y - h) - scale(y),
            ];
        }
        self.validate()
    }
}

impl Document {
    /// Replace the entire game record. An empty record removes it.
    pub fn set_frame_game(&mut self, frame: usize, game: FrameGame) -> Result<(), String> {
        let target = self
            .meta
            .frames
            .get_mut(frame)
            .ok_or_else(|| format!("no frame {frame}"))?;
        game.validate()?;
        target.game = (game != FrameGame::default()).then(|| Box::new(game));
        Ok(())
    }
}

impl Document {
    /// Add an animated component as a new layer. Sample the selected part clip
    /// at the beginning of each base pose. Keep the base timeline and tags.
    pub fn attach_part(
        &mut self,
        part: &Self,
        tag: Option<&str>,
        socket: Option<&str>,
        offset: [i32; 2],
    ) -> Result<(), String> {
        let frames = self.meta.frames.len();
        if self.meta.layers.len() >= super::MAX_DOCUMENT_LAYERS
            || self.cels.len() + frames > super::MAX_DOCUMENT_CELS
        {
            return Err("part exceeds layer or cel limit".into());
        }
        super::checked_cel_pixel_total(
            self.cels
                .values()
                .map(|(_, _, im)| (u64::from(im.width()), u64::from(im.height())))
                .chain(std::iter::repeat_n(
                    (u64::from(part.meta.w), u64::from(part.meta.h)),
                    frames,
                )),
        )?;
        let seq = part.play_sequence(tag)?;
        let mut duration = 0u64;
        let mut ends = Vec::new();
        for i in &seq {
            let delay = part.meta.frames[*i].duration_ms;
            if delay == 0 {
                return Err(format!("part frame {i} must have a positive duration"));
            }
            duration += u64::from(delay);
            ends.push(duration);
        }
        if duration == 0 {
            return Err("part has no frames".into());
        }
        let mut elapsed = 0;
        let mut placements = Vec::with_capacity(frames);
        for (i, frame) in self.meta.frames.iter().enumerate() {
            let current = elapsed % duration;
            let index = seq[ends.partition_point(|end| *end <= current)];
            elapsed += u64::from(frame.duration_ms);
            let mut pos = offset;
            if let Some(name) = socket {
                let point = frame
                    .game
                    .as_ref()
                    .and_then(|g| g.sockets.get(name))
                    .ok_or_else(|| format!("missing socket '{name}' on frame {i}"))?;
                let pivot = part.meta.frames[index]
                    .game
                    .as_ref()
                    .and_then(|g| g.pivot)
                    .unwrap_or_default();
                for axis in 0..2 {
                    pos[axis] = offset[axis]
                        .checked_add(point[axis] - pivot[axis])
                        .ok_or("part position overflow")?;
                }
            }
            if pos.iter().any(|n| n.unsigned_abs() > 65536) {
                return Err("part position exceeds ±65536 pixels".into());
            }
            placements.push((index, pos));
        }
        let layer = self.add_layer(
            Some(part.meta.name.clone()),
            255,
            crate::raster::Blend::Normal,
        )?;
        for (frame, (index, [x, y])) in placements.into_iter().enumerate() {
            self.set_cel(layer, frame, x, y, part.flatten(index))?;
        }
        Ok(())
    }
}
