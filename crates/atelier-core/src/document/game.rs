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
