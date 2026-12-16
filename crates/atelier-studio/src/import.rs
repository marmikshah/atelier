//! Lossless import recipes use the same editor operations as hand-authored
//! recipes. No external paths, research features or opaque data blobs.
use std::collections::HashMap;

use atelier_core::document::{DEFAULT_FRAME_MS, Imported};
use serde_json::{Value, json};

use crate::{
    DocumentId, JournalEntry, MAX_FRAME_COUNT, MAX_JOURNAL_BYTES, MAX_JOURNAL_ENTRIES,
    ParsedJournal, ToolName,
};

struct Recipe {
    id: DocumentId,
    entries: Vec<JournalEntry>,
    bytes: u64,
}

impl Recipe {
    fn push(&mut self, tool: ToolName, mut arguments: Value) -> Result<(), String> {
        arguments["doc_id"] = json!(self.id);
        let Value::Object(args) = arguments else {
            return Err("invalid import arguments".into());
        };
        let step = JournalEntry::new(tool, args);
        self.bytes += step.encode(self.id.as_str())?.len() as u64;
        if self.bytes > MAX_JOURNAL_BYTES || self.entries.len() >= MAX_JOURNAL_ENTRIES {
            return Err("import would exceed the replayable recipe budget".into());
        }
        self.entries.push(step);
        Ok(())
    }

    // Cap each legend's size even for noisy truecolor images. Preserve RGBA
    // exactly, including partially transparent pixels outside a locked palette.
    fn cel(&mut self, layer: usize, frame: usize, pixels: &image::RgbaImage) -> Result<(), String> {
        const KEYS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let mut start = 0;
        while start < pixels.height() {
            let mut colors = HashMap::new();
            let mut legend = serde_json::Map::new();
            let mut rows = Vec::new();
            let mut end = start;
            while end < pixels.height() && colors.len() < 4096 {
                let mut row = String::with_capacity(pixels.width() as usize);
                for x in 0..pixels.width() {
                    let color = pixels.get_pixel(x, end).0;
                    if color == [0; 4] {
                        row.push('.');
                        continue;
                    }
                    let i = colors.len();
                    let symbol = colors.entry(color).or_insert_with(|| {
                        let ch = if i < KEYS.len() {
                            KEYS[i] as char
                        } else {
                            char::from_u32(0x4e00 + i as u32)
                                .expect("at most 8192 colors in this band")
                        };
                        legend.insert(ch.to_string(), json!(color));
                        ch
                    });
                    row.push(*symbol);
                }
                rows.push(row);
                end += 1;
            }
            if !legend.is_empty() {
                self.push(
                    ToolName::DocPaintGrid,
                    json!({"layer":layer,"frame":frame,
                    "x":0,"y":start,"rows":rows,"legend":legend}),
                )?;
            }
            start = end;
        }
        Ok(())
    }
}

/// Encode only present cels. A sparse timeline can contain millions of
/// layer/frame intersections, most of which require no pixels or operations.
pub fn import_recipe(source: &Imported) -> Result<ParsedJournal, String> {
    let doc = &source.document;
    let meta = doc.meta();
    let mut out = Recipe {
        id: DocumentId::new_v4(),
        entries: Vec::new(),
        bytes: 0,
    };
    out.push(
        ToolName::DocNew,
        json!({"name":meta.name,"width":meta.w,"height":meta.h}),
    )?;
    if !meta.palette.is_empty() {
        out.push(
            ToolName::DocPalette,
            json!({"op":"set","colors":meta.palette}),
        )?;
    }
    for (i, layer) in meta.layers.iter().enumerate() {
        let args = if i == 0 {
            json!({"op":"rename","index":0,"name":layer.name})
        } else {
            json!({"op":"add","name":layer.name})
        };
        out.push(ToolName::DocLayer, args)?;
        if !layer.visible
            || layer.opacity != 255
            || layer.blend != atelier_core::raster::Blend::Normal
        {
            out.push(
                ToolName::DocLayer,
                json!({"op":"set","index":i,"visible":layer.visible,
                "opacity":layer.opacity,"blend":layer.blend}),
            )?;
        }
    }
    if meta.frames[0].duration_ms != DEFAULT_FRAME_MS {
        out.push(
            ToolName::DocFrame,
            json!({"op":"duration","frame":0,"duration_ms":meta.frames[0].duration_ms}),
        )?;
    }
    for group in meta.frames[1..].chunk_by(|a, b| a.duration_ms == b.duration_ms) {
        for batch in group.chunks(MAX_FRAME_COUNT) {
            out.push(
                ToolName::DocFrame,
                json!({"op":"add","count":batch.len(),"duration_ms":batch[0].duration_ms}),
            )?;
        }
    }
    for tag in &meta.tags {
        out.push(ToolName::DocAddTag, json!(tag))?;
    }
    for cel in &meta.cels {
        out.cel(cel.layer, cel.frame, &doc.cel_full(cel.layer, cel.frame))?;
    }
    Ok(ParsedJournal {
        entries: out.entries,
        torn_tail: false,
    })
}
