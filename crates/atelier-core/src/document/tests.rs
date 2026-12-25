use super::operation::{OPS, OpSide, op_keys};
use super::*;
use image::Rgba;

#[test]
fn the_op_table_is_the_single_source_of_truth() {
    // One table (`OPS`) drives dispatch, validation and the doc_draw/doc_fx
    // split — the three lists it replaced were hand-synced and drifted.
    let mut seen = std::collections::HashSet::new();
    for s in OPS {
        assert!(seen.insert(s.name), "duplicate op name {}", s.name);
        // Validation reads the same key lists the table declares.
        assert_eq!(
            op_keys(s.name),
            Some((s.required, s.optional)),
            "{}: validator disagrees with the table",
            s.name
        );
        // Dispatch finds every entry. A missing-required-arg op may Err or
        // panic; either proves the executor exists. The only forbidden outcome
        // is "unknown operation".
        let mut d = Document::new("t", 8, 8);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            d.apply_op_raw(0, 0, &json!({"op": s.name}))
        }));
        if let Ok(Err(e)) = r {
            assert!(!e.contains("unknown operation"), "{}: {e}", s.name);
        }
    }
    // The vocabularies are filtered views: disjoint, and covering every op.
    for op in draw_ops() {
        assert!(OPS.iter().any(|s| s.name == *op && s.side == OpSide::Draw));
        assert!(!fx_ops().contains(op), "{op} is in both vocabularies");
    }
    for op in fx_ops() {
        assert!(OPS.iter().any(|s| s.name == *op && s.side == OpSide::Fx));
    }
    // And the reverse: an unknown op IS reported (the guard isn't vacuous).
    assert!(op_keys("nope").is_none());
    let mut d = Document::new("t", 8, 8);
    let e = d.apply_op_raw(0, 0, &json!({"op": "nope"})).unwrap_err();
    assert!(e.contains("unknown operation"));
}

#[test]
fn operation_schemas_are_registry_derived_and_resource_bounded() {
    for (side, names) in [(OpSide::Draw, draw_ops()), (OpSide::Fx, fx_ops())] {
        let schema = operation_schema(side);
        let value = schema.as_value();
        let branches = value["oneOf"].as_array().unwrap();
        assert!(branches.len() <= names.len());
        for name in names {
            let spec = OPS.iter().find(|spec| spec.name == *name).unwrap();
            let matching: Vec<&Value> = branches
                .iter()
                .filter(|branch| schema_branch_names_op(branch, name))
                .collect();
            assert_eq!(matching.len(), 1, "schema must name {name} exactly once");
            let branch = matching[0];
            let required: Vec<&str> = branch
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(required, spec.required);
            for key in spec.required.iter().chain(spec.optional) {
                assert!(
                    schema_has_operation_key(value, key),
                    "{name}.{key} has no advertised type"
                );
            }
        }
    }
    let draw = operation_schema(OpSide::Draw);
    assert_eq!(
        draw.as_value()["properties"]["octaves"]["maximum"],
        MAX_NOISE_OCTAVES
    );
    let fx = operation_schema(OpSide::Fx);
    assert_eq!(
        fx.as_value()["properties"]["max_colors"]["maximum"],
        MAX_QUANTIZE_COLORS
    );
    assert_eq!(
        schema_for_operation_key(draw.as_value(), "size").unwrap()["minimum"],
        1
    );
}

fn schema_branch_names_op(branch: &Value, op: &str) -> bool {
    let selector = &branch["properties"]["op"];
    selector["const"].as_str() == Some(op)
        || selector["enum"]
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name.as_str() == Some(op)))
}

fn schema_has_operation_key(schema: &Value, key: &str) -> bool {
    schema_for_operation_key(schema, key).is_some()
}

fn schema_for_operation_key<'a>(schema: &'a Value, key: &str) -> Option<&'a Value> {
    if let Some(value) = schema["properties"].get(key) {
        return Some(value);
    }
    schema["patternProperties"]
        .as_object()?
        .iter()
        .find_map(|(pattern, value)| {
            let body = pattern.strip_prefix('^')?.strip_suffix('$')?;
            let body = body
                .strip_prefix('(')
                .and_then(|body| body.strip_suffix(')'))
                .unwrap_or(body);
            body.split('|')
                .any(|candidate| candidate == key)
                .then_some(value)
        })
}

#[test]
fn procedural_work_factors_are_rejected_outside_the_contract() {
    let noise = |octaves| {
        json!({
            "op": "noise",
            "stops": [{"pos": 0.0, "color": [0, 0, 0]}],
            "x0": 0,
            "y0": 0,
            "x1": 1,
            "y1": 1,
            "octaves": octaves
        })
    };
    assert!(validate_op(&noise(1)).is_ok());
    assert!(validate_op(&noise(MAX_NOISE_OCTAVES)).is_ok());
    assert!(validate_op(&noise(0)).unwrap_err().contains("1..=16"));
    assert!(
        validate_op(&noise(MAX_NOISE_OCTAVES + 1))
            .unwrap_err()
            .contains("1..=16")
    );

    let quantize = |max_colors| json!({"op": "quantize", "colors": [], "max_colors": max_colors});
    assert!(validate_op(&quantize(1)).is_ok());
    assert!(validate_op(&quantize(MAX_QUANTIZE_COLORS)).is_ok());
    assert!(validate_op(&quantize(0)).unwrap_err().contains("1..=256"));
    assert!(
        validate_op(&quantize(MAX_QUANTIZE_COLORS + 1))
            .unwrap_err()
            .contains("1..=256")
    );

    let mut document = Document::new("bounded quantize", 1, 1);
    document.fill_cel(0, 0, [10, 20, 30, 255]).unwrap();
    assert!(
        document
            .quantize(0, 0, Vec::new(), MAX_QUANTIZE_COLORS + 1)
            .unwrap_err()
            .contains("1..=256")
    );

    let too_many_colors = vec![json!([0, 0, 0]); MAX_PALETTE_COLORS + 1];
    assert!(
        validate_op(&json!({"op": "quantize", "colors": too_many_colors, "max_colors": 16}))
            .unwrap_err()
            .contains("at most 256 colours")
    );
    assert!(
        document
            .quantize(0, 0, vec![[0, 0, 0, 255]; MAX_PALETTE_COLORS + 1], 16,)
            .unwrap_err()
            .contains("at most 256 colours")
    );

    let too_many_stops = vec![json!({"pos": 0.0, "color": [0, 0, 0]}); MAX_GRADIENT_STOPS + 1];
    assert!(
        validate_op(&json!({
            "op": "gradient_map",
            "stops": too_many_stops,
        }))
        .unwrap_err()
        .contains("1..=64 entries")
    );
    assert!(
        document
            .gradient_map(
                0,
                0,
                vec![(0.0, [0, 0, 0, 255]); MAX_GRADIENT_STOPS + 1],
                None,
            )
            .unwrap_err()
            .contains("1..=64 colour stops")
    );
}

#[test]
fn brush_size_is_positive_in_the_operation_contract() {
    let pencil = |size| {
        json!({
            "op": "pencil",
            "points": [[0, 0]],
            "color": [1, 2, 3],
            "size": size,
        })
    };
    assert!(validate_op(&pencil(1)).is_ok());
    for size in [0, -1] {
        let error = validate_op(&pencil(size)).unwrap_err();
        assert!(
            error.contains("'size' must be an integer in 1..="),
            "{error}"
        );
    }
}

#[test]
fn palette_set_and_index() {
    let mut d = Document::new("t", 4, 4);
    d.set_palette(vec![[1, 1, 1, 255], [2, 2, 2, 255]]).unwrap();
    assert_eq!(d.meta.palette.len(), 2);
    assert_eq!(d.meta.palette[1], [2, 2, 2, 255]);
}

#[test]
fn frame_ops_delete_reindexes_and_protects_last() {
    let mut d = Document::new("t", 2, 2);
    d.pencil(0, 0, &[(0, 0)], [1, 1, 1, 255], 1).unwrap();
    d.add_frames(100, None, 1).unwrap();
    d.pencil(0, 1, &[(0, 0)], [2, 2, 2, 255], 1).unwrap();
    d.add_frames(100, None, 1).unwrap();
    d.pencil(0, 2, &[(0, 0)], [3, 3, 3, 255], 1).unwrap();
    d.add_tag("mid", 1, 1, TagDirection::Forward).unwrap();
    d.add_tag("all", 0, 2, TagDirection::Forward).unwrap();
    d.frame_ops(FrameAction::Delete, 1, None, None).unwrap();
    assert_eq!(d.meta.frames.len(), 2);
    // Frame 2's cel slid down to index 1.
    assert_eq!(d.get_pixel(0, 1, 0, 0).unwrap(), [3, 3, 3, 255]);
    // The tag covering only the deleted frame is gone; the spanning one shrank.
    assert_eq!(d.meta.tags.len(), 1);
    assert_eq!((d.meta.tags[0].from, d.meta.tags[0].to), (0, 1));
    d.frame_ops(FrameAction::Delete, 1, None, None).unwrap();
    assert!(d.frame_ops(FrameAction::Delete, 0, None, None).is_err()); // last frame protected
}

#[test]
fn frame_ops_move_remaps_tags_without_ballooning() {
    // A tagged frame moved far away LEAVES its tag (no ballooning over
    // untagged frames).
    let mut d = Document::new("t", 2, 2);
    for _ in 0..3 {
        d.add_frames(100, None, 1).unwrap();
    }
    d.add_tag("walk", 0, 1, TagDirection::Forward).unwrap();
    d.frame_ops(FrameAction::Move, 1, Some(3), None).unwrap();
    assert_eq!((d.meta.tags[0].from, d.meta.tags[0].to), (0, 0));

    // A reorder entirely INSIDE a tag keeps the tag's full coverage.
    let mut e = Document::new("t", 2, 2);
    e.add_frames(100, None, 1).unwrap();
    e.add_frames(100, None, 1).unwrap();
    e.add_tag("all", 0, 2, TagDirection::Forward).unwrap();
    e.frame_ops(FrameAction::Move, 1, Some(2), None).unwrap();
    assert_eq!((e.meta.tags[0].from, e.meta.tags[0].to), (0, 2));

    // A single-frame tag follows its frame.
    let mut s = Document::new("t", 2, 2);
    for _ in 0..3 {
        s.add_frames(100, None, 1).unwrap();
    }
    s.add_tag("pose", 1, 1, TagDirection::Forward).unwrap();
    s.frame_ops(FrameAction::Move, 1, Some(3), None).unwrap();
    assert_eq!((s.meta.tags[0].from, s.meta.tags[0].to), (3, 3));
}

#[test]
fn frame_ops_move_and_duplicate() {
    let mut d = Document::new("t", 2, 2);
    d.pencil(0, 0, &[(0, 0)], [1, 1, 1, 255], 1).unwrap();
    d.add_frames(100, None, 1).unwrap();
    d.pencil(0, 1, &[(0, 0)], [2, 2, 2, 255], 1).unwrap();
    d.frame_ops(FrameAction::Move, 0, Some(1), None).unwrap();
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [2, 2, 2, 255]);
    assert_eq!(d.get_pixel(0, 1, 0, 0).unwrap(), [1, 1, 1, 255]);
    d.frame_ops(FrameAction::Duplicate, 0, None, None).unwrap();
    assert_eq!(d.meta.frames.len(), 3);
    assert_eq!(d.get_pixel(0, 1, 0, 0).unwrap(), [2, 2, 2, 255]); // the copy
    assert_eq!(d.get_pixel(0, 2, 0, 0).unwrap(), [1, 1, 1, 255]); // shifted
}

#[test]
fn duplicate_frame_persists_copied_cels_over_existing_successor_files() {
    let dir = std::env::temp_dir().join(format!(
        "atelier-duplicate-frame-persistence-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut document = Document::new("duplicate", 2, 2);
    document
        .add_layer(None, 255, raster::Blend::Normal)
        .unwrap();
    document
        .frame_ops(FrameAction::Insert, 1, None, Some(200))
        .unwrap();
    let colors = [
        [[255, 0, 0, 255], [0, 0, 255, 255]],
        [[0, 255, 0, 255], [255, 255, 0, 255]],
    ];
    for (layer, frames) in colors.iter().enumerate() {
        for (frame, color) in frames.iter().enumerate() {
            document.fill_cel(layer, frame, *color).unwrap();
        }
    }
    document.save(&dir).unwrap();

    // Match separate CLI/MCP calls: load a clean generation whose successor
    // PNGs already exist, duplicate, save, and inspect a fresh load.
    let mut document = Document::load(&dir).unwrap();
    document
        .frame_ops(FrameAction::Duplicate, 0, None, None)
        .unwrap();
    document.save(&dir).unwrap();
    let loaded = Document::load(&dir).unwrap();
    assert_eq!(loaded.meta.frames.len(), 3);
    for (layer, frames) in colors.iter().enumerate() {
        for (frame, expected) in [frames[0], frames[0], frames[1]].iter().enumerate() {
            assert_eq!(
                loaded.get_pixel(layer, frame, 0, 0).unwrap(),
                *expected,
                "layer {layer}, frame {frame}"
            );
        }
    }
    assert_eq!(loaded.meta.frames[1].duration_ms, 100);
    assert_eq!(loaded.meta.frames[2].duration_ms, 200);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn refused_layer_edits_preserve_metadata_and_cels() {
    let mut doc = Document::new("layers", 1, 1);
    doc.fill_cel(0, 0, [1, 2, 3, 255]).unwrap();
    let name = "é".repeat(MAX_DOCUMENT_NAME_BYTES / 2);
    doc.rename_layer(0, name.clone()).unwrap();
    let before = doc.structure();
    let oversized = name + "x";
    let blend = raster::Blend::Normal;
    assert!(doc.add_layer(Some(oversized.clone()), 255, blend).is_err());
    assert!(
        doc.insert_layer(0, Some(oversized.clone()), 255, blend)
            .is_err()
    );
    assert!(doc.rename_layer(0, oversized).is_err());
    assert!(doc.duplicate_layer(0).is_err()); // Generated name includes " copy".
    assert_eq!(doc.structure(), before);

    for _ in 1..MAX_DOCUMENT_LAYERS {
        doc.add_layer(None, 255, blend).unwrap();
    }
    doc.rename_layer(0, "source".into()).unwrap();
    let before = doc.structure();
    assert!(doc.add_layer(None, 255, blend).is_err());
    assert!(doc.insert_layer(0, None, 255, blend).is_err());
    assert!(doc.duplicate_layer(0).is_err());
    assert_eq!(doc.structure(), before);
    assert_eq!(doc.get_pixel(0, 0, 0, 0).unwrap(), [1, 2, 3, 255]);
}

#[test]
fn move_layer_reorders_and_cels_follow() {
    let mut d = Document::new("t", 4, 4);
    d.add_layer(None, 255, raster::Blend::Normal).unwrap(); // layer 1
    d.pencil(0, 0, &[(0, 0)], [255, 0, 0, 255], 1).unwrap();
    d.pencil(1, 0, &[(1, 1)], [0, 0, 255, 255], 1).unwrap();
    d.move_layer(0, 1).unwrap();
    // old layer 1 (blue) is now index 0; old layer 0 (red) is index 1
    assert_eq!(d.get_pixel(0, 0, 1, 1).unwrap(), [0, 0, 255, 255]);
    assert_eq!(d.get_pixel(1, 0, 0, 0).unwrap(), [255, 0, 0, 255]);
}

#[test]
fn insert_and_delete_layer_shift_cels() {
    let mut d = Document::new("t", 4, 4);
    d.pencil(0, 0, &[(0, 0)], [9, 9, 9, 255], 1).unwrap();
    d.insert_layer(0, Some("bg".into()), 255, raster::Blend::Normal)
        .unwrap();
    // the drawn cel moved from layer 0 to layer 1
    assert_eq!(d.meta.layers.len(), 2);
    assert_eq!(d.get_pixel(1, 0, 0, 0).unwrap(), [9, 9, 9, 255]);
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [0, 0, 0, 0]);
    d.delete_layer(0).unwrap();
    assert_eq!(d.meta.layers.len(), 1);
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [9, 9, 9, 255]);
}

#[test]
fn delete_last_layer_is_refused() {
    let mut d = Document::new("t", 4, 4);
    assert!(d.delete_layer(0).is_err());
}

#[test]
fn duplicate_layer_copies_cels_above() {
    let mut d = Document::new("t", 4, 4);
    d.pencil(0, 0, &[(2, 2)], [7, 7, 7, 255], 1).unwrap();
    let ni = d.duplicate_layer(0).unwrap();
    assert_eq!(ni, 1);
    assert_eq!(d.get_pixel(0, 0, 2, 2).unwrap(), [7, 7, 7, 255]);
    assert_eq!(d.get_pixel(1, 0, 2, 2).unwrap(), [7, 7, 7, 255]);
}

#[test]
fn merge_down_bakes_upper_onto_lower() {
    let mut d = Document::new("t", 4, 4);
    d.add_layer(None, 255, raster::Blend::Normal).unwrap();
    d.pencil(0, 0, &[(0, 0)], [255, 0, 0, 255], 1).unwrap();
    d.pencil(1, 0, &[(0, 0)], [0, 0, 255, 255], 1).unwrap();
    d.merge_down(1).unwrap();
    assert_eq!(d.meta.layers.len(), 1);
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [0, 0, 255, 255]);
}

#[test]
fn cel_wide_ops_are_reachable_from_their_single_op_tool() {
    // The vocabulary drives doc_draw/doc_fx dispatch, so an op the registry can
    // execute but the vocabulary doesn't name would be unreachable.
    for op in ["fill_cel", "clear_cel"] {
        assert!(op_keys(op).is_some(), "{op} lost its registry entry");
        assert!(
            draw_ops().contains(&op),
            "{op} is dispatchable but missing from the draw vocabulary — doc_draw rejects it"
        );
    }
}

#[test]
fn clear_cel_rejects_a_target_that_does_not_exist() {
    let mut d = Document::new("t", 4, 4);
    assert!(
        d.clear_cel(99, 0).is_err(),
        "clearing a nonexistent layer reported success"
    );
    assert!(
        d.clear_cel(0, 99).is_err(),
        "clearing a nonexistent frame reported success"
    );
    assert!(d.clear_cel(0, 0).is_ok(), "clearing a real cel must work");
}

#[test]
fn cel_change_summary_matches_materialized_diffs_for_sparse_and_absent_cels() {
    fn materialized_summary(before: &RgbaImage, after: &RgbaImage) -> (u64, Option<[u32; 4]>) {
        let (mut changed, mut bbox): (u64, Option<[u32; 4]>) = (0, None);
        for (before_pixel, (x, y, after_pixel)) in before.pixels().zip(after.enumerate_pixels()) {
            if before_pixel == after_pixel {
                continue;
            }
            changed += 1;
            bbox = Some(match bbox {
                None => [x, y, x, y],
                Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
            });
        }
        (changed, bbox)
    }

    let mut document = Document::new("t", 4, 4);
    let empty = document.cel_full(0, 0);
    let sparse = RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255]));
    document.set_cel(0, 0, 1, 1, sparse).unwrap();
    let materialized = document.cel_full(0, 0);
    assert_eq!(
        document.cel_change_summary(0, 0, &empty).unwrap(),
        materialized_summary(&empty, &materialized)
    );

    document.clear_cel(0, 0).unwrap();
    let empty_again = document.cel_full(0, 0);
    assert_eq!(
        document.cel_change_summary(0, 0, &materialized).unwrap(),
        materialized_summary(&materialized, &empty_again)
    );
}

#[test]
fn snap_to_palette_picks_perceptual_nearest() {
    let mut d = Document::new("t", 4, 4);
    d.pencil(0, 0, &[(0, 0)], [200, 10, 10, 255], 1).unwrap();
    let changed = d
        .snap_to_palette(
            &[[255, 0, 0, 255], [0, 0, 255, 255]],
            None,
            None,
            AlphaSnap::Preserve,
        )
        .unwrap();
    assert_eq!(changed, 1);
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [255, 0, 0, 255]);
}

#[test]
fn replace_color_recolours_aa_edges() {
    // A solid pixel and a same-RGB anti-aliased (low-alpha) edge: both should
    // recolour at tol 0 now that the match ignores alpha (RGB max-channel).
    let mut d = Document::new("t", 3, 1);
    d.pencil(0, 0, &[(0, 0)], [200, 0, 0, 255], 1).unwrap();
    d.pencil(0, 0, &[(1, 0)], [200, 0, 0, 80], 1).unwrap();
    d.replace_color(0, 0, [200, 0, 0, 255], [0, 0, 255, 255], 0)
        .unwrap();
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [0, 0, 255, 255]);
    assert_eq!(d.get_pixel(0, 0, 1, 0).unwrap(), [0, 0, 255, 255]); // AA edge too
}

/// Transparent is [0,0,0,0], so an RGB-only match made a black outline on an
/// empty canvas indistinguishable from the background: a fill OUTSIDE the shape
/// ate the outline, and a fill inside escaped to the whole canvas. The most
/// ordinary pixel-art setup there is.
#[test]
fn bucket_fill_does_not_cross_the_transparent_boundary() {
    let mut d = Document::new("t", 12, 12);
    d.rect(0, 0, 3, 3, 8, 8, [0, 0, 0, 255], false, 1).unwrap();
    // Click outside the ring, tol 0.
    d.bucket_fill(0, 0, 0, 0, [255, 0, 0, 255], 0).unwrap();
    assert_eq!(
        d.get_pixel(0, 0, 3, 3).unwrap(),
        [0, 0, 0, 255],
        "the fill ate the black outline"
    );
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [255, 0, 0, 255]);
    // The interior is fenced off by the ring, so it stays empty.
    assert_eq!(d.get_pixel(0, 0, 5, 5).unwrap(), [0, 0, 0, 0]);

    // The inverse: filling a black shape must not escape into the background.
    let mut d = Document::new("t", 12, 12);
    d.rect(0, 0, 3, 3, 8, 8, [0, 0, 0, 255], true, 1).unwrap();
    d.bucket_fill(0, 0, 5, 5, [0, 255, 0, 255], 0).unwrap();
    assert_eq!(d.get_pixel(0, 0, 5, 5).unwrap(), [0, 255, 0, 255]);
    assert_eq!(
        d.get_pixel(0, 0, 0, 0).unwrap(),
        [0, 0, 0, 0],
        "the fill escaped into the transparent background"
    );
}

/// Same root cause as the fill: `from` = an opaque black repainted every
/// transparent pixel, turning the empty canvas fully opaque.
#[test]
fn replace_color_leaves_the_transparent_background_alone() {
    let mut d = Document::new("t", 8, 8);
    d.rect(0, 0, 2, 2, 5, 5, [0, 0, 0, 255], true, 1).unwrap();
    d.replace_color(0, 0, [0, 0, 0, 255], [255, 0, 0, 255], 0)
        .unwrap();
    assert_eq!(d.get_pixel(0, 0, 3, 3).unwrap(), [255, 0, 0, 255]);
    assert_eq!(
        d.get_pixel(0, 0, 0, 0).unwrap(),
        [0, 0, 0, 0],
        "replace_color painted the transparent background"
    );
}

/// A stroke wholly off-canvas inverted the clamped bbox, which panicked in
/// release as well as debug (`clamp` with min > max). Nothing is visible, so it
/// must clip silently like every other primitive.
#[test]
fn stroke_entirely_off_canvas_clips_instead_of_panicking() {
    let mut d = Document::new("t", 16, 16);
    for pts in [
        vec![(-100.0, -100.0, 2.0), (-90.0, -90.0, 2.0)],
        vec![(200.0, 200.0, 2.0), (300.0, 300.0, 2.0)],
        vec![(-50.0, 8.0, 2.0), (-40.0, 8.0, 2.0)],
    ] {
        d.stroke_f(0, 0, &pts, [255, 0, 0, 255], true, false)
            .unwrap();
    }
    // Canvas untouched, no panic.
    assert_eq!(d.get_pixel(0, 0, 8, 8).unwrap(), [0, 0, 0, 0]);
}

#[test]
fn snap_opaque_collapses_bloom_to_crisp_palette() {
    // A continuous-tone bloom: one bright core + one faint halo pixel, both
    // off-palette tints. Opaque snap should make the core a solid palette
    // colour and clear the faint halo — crisp, not soft.
    let mut d = Document::new("t", 4, 4);
    let pal = [[255, 0, 0, 255], [0, 0, 255, 255]];
    d.pencil(0, 0, &[(0, 0)], [200, 12, 12, 200], 1).unwrap(); // bright core
    d.pencil(0, 0, &[(1, 0)], [180, 30, 30, 30], 1).unwrap(); // faint halo
    d.snap_to_palette(&pal, None, None, AlphaSnap::Opaque(128))
        .unwrap();
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [255, 0, 0, 255]); // core → solid
    assert_eq!(d.get_pixel(0, 0, 1, 0).unwrap(), [0, 0, 0, 0]); // halo → cleared
}

#[test]
fn fx_resnaps_to_locked_palette_by_default() {
    // A blur across two flat palette blocks averages the boundary into
    // off-palette mud. With a palette locked, the continuous-tone FX path
    // must re-snap by default so every pixel stays on-palette.
    let mut d = Document::new("t", 4, 4);
    let pal = vec![[220, 30, 30, 255], [30, 30, 220, 255]];
    d.set_palette(pal.clone()).unwrap();
    d.apply_op(
        0,
        0,
        &json!({"op": "fill_cel", "color": [220, 30, 30, 255]}),
    )
    .unwrap();
    d.apply_op(
        0,
        0,
        &json!({"op": "rect", "x0": 2, "y0": 0, "x1": 3, "y1": 3, "color": [30, 30, 220, 255], "fill": true}),
    )
    .unwrap();
    d.apply_op(0, 0, &json!({"op": "blur", "radius": 1}))
        .unwrap();
    for y in 0..4 {
        for x in 0..4 {
            let p = d.get_pixel(0, 0, x, y).unwrap();
            assert!(pal.contains(&p), "pixel {p:?} at {x},{y} off-palette");
        }
    }
}

#[test]
fn fx_snap_false_keeps_continuous_tone() {
    // The same blur with `snap:false` opts out — the blended boundary is
    // allowed to stay off-palette.
    let mut d = Document::new("t", 4, 4);
    let pal = vec![[220, 30, 30, 255], [30, 30, 220, 255]];
    d.set_palette(pal.clone()).unwrap();
    d.apply_op(
        0,
        0,
        &json!({"op": "fill_cel", "color": [220, 30, 30, 255]}),
    )
    .unwrap();
    d.apply_op(
        0,
        0,
        &json!({"op": "rect", "x0": 2, "y0": 0, "x1": 3, "y1": 3, "color": [30, 30, 220, 255], "fill": true}),
    )
    .unwrap();
    d.apply_op(0, 0, &json!({"op": "blur", "radius": 1, "snap": false}))
        .unwrap();
    let has_off = (0..4)
        .flat_map(|y| (0..4).map(move |x| (x, y)))
        .any(|(x, y)| !pal.contains(&d.get_pixel(0, 0, x, y).unwrap()));
    assert!(
        has_off,
        "snap:false should leave off-palette blended pixels"
    );
}

#[test]
fn malformed_colour_errors_instead_of_black_fallback() {
    // A malformed colour used to silently become BLACK — the footgun the
    // model benchmark surfaced (one run burned 13 calls repainting around
    // it). It must reject loudly at validation time now.
    for bad in [
        json!("#ff00f"),
        json!("ff00ff"),
        json!("#gg00ff"),
        json!("#ff00ff0"),
        json!({"r": 255, "g": 0, "b": 255}),
        json!([255, 0]),
        json!([255, 0, 300]),
    ] {
        let e = validate_op(&json!({"op": "outline", "color": bad}))
            .expect_err("malformed colour must be rejected");
        assert!(e.contains("colour array"), "unhelpful error: {e}");
    }
    // Well-formed colours still pass, 3 or 4 channels, as arrays or hex.
    validate_op(&json!({"op": "outline", "color": [255, 0, 255]})).unwrap();
    validate_op(&json!({"op": "outline", "color": [255, 0, 255, 128]})).unwrap();
    validate_op(&json!({"op": "outline", "color": "#ff00ff"})).unwrap();
    validate_op(&json!({"op": "outline", "color": "#FF00FF80"})).unwrap();
}

#[test]
fn hex_colours_paint_exactly_like_their_arrays() {
    let paint = |ops: &[Value]| {
        let mut d = Document::new("t", 8, 2);
        for op in ops {
            d.apply_op(0, 0, op).unwrap();
        }
        d.cel_full(0, 0)
    };
    let arrays = paint(&[
        json!({"op": "fill_cel", "color": [26, 19, 48]}),
        json!({"op": "pencil", "points": [[1, 0]], "color": [255, 0, 255, 128]}),
        json!({"op": "gradient", "x0": 0, "y0": 1, "x1": 7, "y1": 1,
               "stops": [{"pos": 0.0, "color": [0, 0, 0]}, {"pos": 1.0, "color": [255, 255, 255]}]}),
        json!({"op": "scatter", "x0": 0, "y0": 0, "x1": 7, "y1": 1, "seed": 3,
               "colors": [[9, 9, 9], [200, 10, 10]]}),
    ]);
    let hex = paint(&[
        json!({"op": "fill_cel", "color": "#1a1330"}),
        json!({"op": "pencil", "points": [[1, 0]], "color": "#FF00FF80"}),
        json!({"op": "gradient", "x0": 0, "y0": 1, "x1": 7, "y1": 1,
               "stops": [{"pos": 0.0, "color": "#000000"}, {"pos": 1.0, "color": "#ffffff"}]}),
        json!({"op": "scatter", "x0": 0, "y0": 0, "x1": 7, "y1": 1, "seed": 3,
               "colors": ["#090909", [200, 10, 10]]}),
    ]);
    assert_eq!(arrays, hex);
}

#[test]
fn gradient_map_remaps_luminance_keeps_alpha() {
    let mut d = Document::new("t", 4, 1);
    d.pencil(0, 0, &[(0, 0)], [20, 20, 20, 255], 1).unwrap(); // dark
    d.pencil(0, 0, &[(1, 0)], [240, 240, 240, 200], 1).unwrap(); // light, soft alpha
    d.apply_op(
        0,
        0,
        &json!({"op": "gradient_map", "stops": [
            {"pos": 0.0, "color": [10, 0, 40, 255]},
            {"pos": 1.0, "color": [255, 200, 80, 255]}
        ]}),
    )
    .unwrap();
    let dark = d.get_pixel(0, 0, 0, 0).unwrap();
    let light = d.get_pixel(0, 0, 1, 0).unwrap();
    // Dark maps near the first stop, light near the last; alpha preserved.
    assert!(
        dark[0] < 40 && dark[2] > 20,
        "dark → deep stop, got {dark:?}"
    );
    assert!(
        light[0] > 200 && light[1] > 150,
        "light → warm stop, got {light:?}"
    );
    assert_eq!(light[3], 200);
    // Transparent pixels untouched.
    assert_eq!(d.get_pixel(0, 0, 3, 0).unwrap(), [0, 0, 0, 0]);
}

#[test]
fn load_rejects_traversal_cel_paths() {
    let dir = std::env::temp_dir().join("atelier-cel-traversal-test");
    let _ = std::fs::remove_dir_all(&dir);
    let mut d = Document::new("t", 8, 8);
    d.fill_cel(0, 0, [1, 2, 3, 255]).unwrap();
    d.save(&dir).unwrap();
    assert!(Document::load(&dir).is_ok()); // the well-formed doc loads

    // Rewrite doc.json to point a cel at an escaping path.
    let jp = dir.join("doc.json");
    let s = std::fs::read_to_string(&jp).unwrap();
    let poisoned = s.replace("cels/L0_F0.png", "../../../../etc/passwd");
    assert_ne!(poisoned, s, "expected a cel path to rewrite");
    std::fs::write(&jp, poisoned).unwrap();
    match Document::load(&dir) {
        Err(e) => assert!(e.contains("suspicious cel path"), "unexpected error: {e}"),
        Ok(_) => panic!("traversal path must be refused"),
    }
}

#[test]
fn load_rejects_oversized_metadata_before_reading_it() {
    let dir = std::env::temp_dir().join(format!(
        "atelier-metadata-size-limit-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut document = Document::new("bounded", 8, 8);
    document.save(&dir).unwrap();

    let metadata = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(dir.join("doc.json"))
        .unwrap();
    metadata.set_len(MAX_DOCUMENT_METADATA_BYTES + 1).unwrap();

    let error = Document::load(&dir)
        .err()
        .expect("oversized metadata must fail");
    assert!(error.contains("limit is"), "got: {error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn persisted_metadata_cardinality_and_name_limits_are_explicit() {
    assert_eq!(MAX_QUANTIZE_COLORS, MAX_PALETTE_COLORS);
    let base = Document::new("bounded", 8, 8).meta().clone();

    let mut metadata = base.clone();
    metadata.name = "n".repeat(MAX_DOCUMENT_NAME_BYTES + 1);
    assert!(metadata.validate().unwrap_err().contains("document name"));

    let mut metadata = base.clone();
    metadata.layers[0].name = "l".repeat(MAX_DOCUMENT_NAME_BYTES + 1);
    assert!(metadata.validate().unwrap_err().contains("layer name"));

    let mut metadata = base.clone();
    metadata.tags.push(TagMeta {
        name: "t".repeat(MAX_DOCUMENT_NAME_BYTES + 1),
        from: 0,
        to: 0,
        direction: TagDirection::Forward,
    });
    assert!(metadata.validate().unwrap_err().contains("tag name"));

    let mut metadata = base.clone();
    metadata.palette = vec![[0, 0, 0, 255]; MAX_PALETTE_COLORS + 1];
    assert!(metadata.validate().unwrap_err().contains("palette"));

    let mut metadata = base.clone();
    metadata.layers = vec![metadata.layers[0].clone(); MAX_DOCUMENT_LAYERS + 1];
    assert!(metadata.validate().unwrap_err().contains("layers"));

    let mut metadata = base.clone();
    metadata.frames = vec![metadata.frames[0].clone(); MAX_DOCUMENT_FRAMES + 1];
    assert!(metadata.validate().unwrap_err().contains("frames"));

    let mut metadata = base.clone();
    metadata.tags = vec![
        TagMeta {
            name: "tag".into(),
            from: 0,
            to: 0,
            direction: TagDirection::Forward,
        };
        MAX_DOCUMENT_TAGS + 1
    ];
    assert!(metadata.validate().unwrap_err().contains("tags"));

    let mut metadata = base;
    metadata.cels = vec![
        CelMeta {
            layer: 0,
            frame: 0,
            x: 0,
            y: 0,
            file: "cels/L0_F0.png".into(),
        };
        MAX_DOCUMENT_CELS + 1
    ];
    assert!(metadata.validate().unwrap_err().contains("cels"));
}

#[test]
fn save_rejects_invalid_metadata_before_touching_disk() {
    let dir = std::env::temp_dir().join(format!(
        "atelier-save-metadata-preflight-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut document = Document::new(&"n".repeat(MAX_DOCUMENT_NAME_BYTES + 1), 8, 8);

    let error = document.save(&dir).unwrap_err();
    assert!(error.contains("document name"), "got: {error}");
    assert!(
        !dir.exists(),
        "save must validate before creating the document directory"
    );
}

#[test]
fn aggregate_cel_pixels_are_rejected_before_decoding() {
    const CEL_SIDE: u32 = 1024;
    const CEL_COUNT: usize = 65;

    assert_eq!(
        checked_cel_pixel_total([(MAX_DOCUMENT_CEL_PIXELS, 1)]).unwrap(),
        MAX_DOCUMENT_CEL_PIXELS
    );
    assert!(checked_cel_pixel_total([(MAX_DOCUMENT_CEL_PIXELS, 1), (1, 1)]).is_err());

    let dir = std::env::temp_dir().join(format!("atelier-cel-pixel-budget-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("cels")).unwrap();

    let frames = vec![
        FrameMeta {
            game: None,
            duration_ms: DEFAULT_FRAME_MS,
        };
        CEL_COUNT
    ];
    let cels: Vec<CelMeta> = (0..CEL_COUNT)
        .map(|frame| CelMeta {
            layer: 0,
            frame,
            x: 0,
            y: 0,
            file: cel_file(0, frame),
        })
        .collect();
    let metadata = DocMeta {
        schema: DOCUMENT_SCHEMA,
        name: "hostile aggregate".into(),
        w: 8,
        h: 8,
        palette: Vec::new(),
        layers: vec![LayerMeta {
            name: "Layer 1".into(),
            opacity: 255,
            visible: true,
            blend: raster::Blend::Normal,
        }],
        frames,
        tags: Vec::new(),
        cels,
        reference: None,
        font: None,
    };
    std::fs::write(dir.join("doc.json"), serde_json::to_vec(&metadata).unwrap()).unwrap();

    // One small-on-disk PNG is hard-linked under every canonical cel name. The
    // 65th cel crosses the 64M-pixel document budget; load must reject after
    // header probes and before retaining decoded RGBA buffers.
    let first = dir.join(cel_file(0, 0));
    image::GrayImage::new(CEL_SIDE, CEL_SIDE)
        .save(&first)
        .unwrap();
    for frame in 1..CEL_COUNT {
        std::fs::hard_link(&first, dir.join(cel_file(0, frame))).unwrap();
    }

    let error = Document::load(&dir)
        .err()
        .expect("aggregate cel pixels must be bounded");
    assert!(error.contains("decoded pixels"), "got: {error}");
    assert!(error.contains("256 MiB"), "got: {error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn analysis_load_decodes_only_the_requested_frame_and_layer() {
    let dir = std::env::temp_dir().join(format!(
        "atelier-analysis-targeted-load-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut document = Document::new("targeted", 4, 4);
    document
        .add_layer(Some("top".into()), 255, raster::Blend::Normal)
        .unwrap();
    document.add_frames(DEFAULT_FRAME_MS, None, 1).unwrap();
    for layer in 0..2 {
        for frame in 0..2 {
            document
                .fill_cel(layer, frame, [layer as u8, frame as u8, 30, 255])
                .unwrap();
        }
    }
    document.save(&dir).unwrap();

    let structure = AnalysisDocument::load_structure(&dir).unwrap();
    assert!(structure.cels.is_empty());
    assert_eq!(structure.structure()["cels"].as_array().unwrap().len(), 4);

    let analysis = AnalysisDocument::load(&dir, &[1], Some(1)).unwrap();
    assert_eq!(analysis.cels.len(), 1);
    assert!(analysis.cels.contains_key(&(1, 1)));
    assert_eq!(
        analysis
            .analysis_image(Some(1), 1)
            .unwrap()
            .get_pixel(0, 0)
            .0,
        [1, 1, 30, 255]
    );
    assert!(analysis.analysis_image(Some(1), 0).is_err());
    assert!(analysis.analysis_image(Some(0), 1).is_err());
    let duplicate_frames = vec![0; MAX_DOCUMENT_FRAMES + 1];
    let error = AnalysisDocument::load(&dir, &duplicate_frames, None)
        .err()
        .expect("an oversized frame selector must fail before allocation");
    assert!(
        error.contains("frame entries; limit is 4096"),
        "got: {error}"
    );
    let error = AnalysisDocument::load(&dir, &[7, 6], None)
        .err()
        .expect("the first invalid frame must fail");
    assert!(error.contains("no frame 7"), "got: {error}");

    let complete = Document::load(&dir).unwrap();
    let frame = AnalysisDocument::load(&dir, &[0], None).unwrap();
    assert_eq!(frame.cels.len(), 2);
    assert_eq!(
        frame.analysis_image(None, 0).unwrap(),
        complete.analysis_image(None, 0).unwrap()
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn preview_only_decodes_the_frame_and_optional_onion_neighbours() {
    let dir = std::env::temp_dir().join(format!("atelier-preview-{}", uuid::Uuid::new_v4()));
    let mut doc = Document::new("timeline", 4, 4);
    doc.add_frames(DEFAULT_FRAME_MS, None, 3).unwrap();
    for frame in 0..4 {
        doc.fill_cel(0, frame, [40 * frame as u8, 120, 160, 128])
            .unwrap();
    }
    doc.save(&dir).unwrap();
    for frame in 0..4 {
        let one = AnalysisDocument::load_preview(&dir, frame, false).unwrap();
        assert_eq!(one.cels.len(), 1);
        assert_eq!(one.analysis_image(None, frame).unwrap(), doc.flatten(frame));
        let onion = AnalysisDocument::load_preview(&dir, frame, true).unwrap();
        assert_eq!(
            onion.cels.len(),
            if frame == 0 || frame == 3 { 2 } else { 3 }
        );
        assert_eq!(
            onion.flatten_onion(frame).unwrap(),
            doc.flatten_onion(frame)
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn analysis_load_probes_unselected_cels_without_decoding_them() {
    use std::os::unix::fs::symlink;

    let dir =
        std::env::temp_dir().join(format!("atelier-analysis-probe-all-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut document = Document::new("targeted", 4, 4);
    document.add_frames(DEFAULT_FRAME_MS, None, 1).unwrap();
    document.fill_cel(0, 0, [1, 2, 3, 255]).unwrap();
    document.fill_cel(0, 1, [4, 5, 6, 255]).unwrap();
    document.save(&dir).unwrap();

    let unrelated = dir.join(cel_file(0, 1));
    std::fs::remove_file(&unrelated).unwrap();
    symlink("/etc/passwd", &unrelated).unwrap();
    let error = AnalysisDocument::load(&dir, &[0], None)
        .err()
        .expect("every stored cel must still be nofollow-probed");
    assert!(error.contains("regular file"), "got: {error}");

    std::fs::remove_file(&unrelated).unwrap();
    document.save(&dir).unwrap();
    let unrelated = dir.join(cel_file(0, 1));
    let mut bytes = std::fs::read(&unrelated).unwrap();
    let mut offset = 8usize;
    loop {
        let length = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        if &bytes[offset + 4..offset + 8] == b"IDAT" {
            bytes[offset + 8] ^= 0xff;
            break;
        }
        offset += 12 + length;
    }
    std::fs::write(&unrelated, bytes).unwrap();
    assert!(
        Document::load(&dir).is_err(),
        "a complete load must decode the corrupt cel"
    );
    let analysis = AnalysisDocument::load(&dir, &[0], None)
        .expect("an unselected cel payload must not be decoded");
    assert_eq!(analysis.cels.len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn load_rejects_symlinked_document_files() {
    use std::os::unix::fs::symlink;

    let root = std::env::temp_dir().join(format!(
        "atelier-document-symlink-safety-{}",
        std::process::id()
    ));
    let document_dir = root.join("document");
    let linked_dir = root.join("linked-document");
    let _ = std::fs::remove_dir_all(&root);

    let mut document = Document::new("safe", 8, 8);
    document.fill_cel(0, 0, [1, 2, 3, 255]).unwrap();
    document.save(&document_dir).unwrap();
    symlink(&document_dir, &linked_dir).unwrap();
    let error = Document::load(&linked_dir)
        .err()
        .expect("symlinked document directory must fail");
    assert!(error.contains("symlinks are refused"), "got: {error}");

    std::fs::remove_file(&linked_dir).unwrap();
    let cels = document_dir.join("cels");
    let held_cels = document_dir.join("held-cels");
    std::fs::rename(&cels, &held_cels).unwrap();
    symlink(&held_cels, &cels).unwrap();
    let error = Document::load(&document_dir)
        .err()
        .expect("symlinked cels directory must fail");
    assert!(error.contains("real directory"), "got: {error}");
    assert!(document.save(&document_dir).is_err());
    std::fs::remove_file(&cels).unwrap();
    std::fs::rename(&held_cels, &cels).unwrap();

    let cel = document_dir.join("cels/L0_F0.png");
    std::fs::remove_file(&cel).unwrap();
    symlink("/etc/passwd", &cel).unwrap();
    let error = Document::load(&document_dir)
        .err()
        .expect("symlinked cel must fail");
    assert!(error.contains("regular file"), "got: {error}");

    std::fs::remove_file(&cel).unwrap();
    document.save(&document_dir).unwrap();
    let metadata = document_dir.join("doc.json");
    std::fs::remove_file(&metadata).unwrap();
    symlink("/etc/passwd", &metadata).unwrap();
    let error = Document::load(&document_dir)
        .err()
        .expect("symlinked metadata must fail");
    assert!(error.contains("regular file"), "got: {error}");

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn persisted_document_shape_is_strict() {
    let dir = std::env::temp_dir().join("atelier-strict-doc-shape-test");
    let _ = std::fs::remove_dir_all(&dir);
    let mut document = Document::new("strict", 8, 8);
    document.save(&dir).unwrap();
    let path = dir.join("doc.json");
    let current: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(
        current.get("reference").is_some_and(Value::is_null),
        "the current optional field is explicit, not inferred when absent"
    );
    assert_eq!(current["schema"], json!(DOCUMENT_SCHEMA));

    let mut unversioned = current.clone();
    unversioned.as_object_mut().unwrap().remove("schema");
    std::fs::write(&path, serde_json::to_vec(&unversioned).unwrap()).unwrap();
    assert!(
        Document::load(&dir).is_err(),
        "the format version must be explicit"
    );

    let mut future = current.clone();
    future["schema"] = json!(DOCUMENT_SCHEMA + 1);
    std::fs::write(&path, serde_json::to_vec(&future).unwrap()).unwrap();
    let error = Document::load(&dir).err().expect("future format must fail");
    assert!(
        error.contains("unsupported document format"),
        "got: {error}"
    );

    let mut missing = current.clone();
    missing.as_object_mut().unwrap().remove("palette");
    std::fs::write(&path, serde_json::to_vec(&missing).unwrap()).unwrap();
    assert!(Document::load(&dir).is_err(), "missing fields must fail");

    let mut unknown = current.clone();
    unknown["linked"] = json!(true);
    std::fs::write(&path, serde_json::to_vec(&unknown).unwrap()).unwrap();
    assert!(Document::load(&dir).is_err(), "unknown fields must fail");

    let mut bad_blend = current;
    bad_blend["layers"][0]["blend"] = json!("source-over");
    std::fs::write(&path, serde_json::to_vec(&bad_blend).unwrap()).unwrap();
    let error = Document::load(&dir).err().expect("invalid blend must fail");
    assert!(error.contains("source-over"), "got: {error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persisted_documents_obey_the_core_canvas_limit() {
    let dir = std::env::temp_dir().join("atelier-stored-canvas-limit-test");
    let _ = std::fs::remove_dir_all(&dir);
    let mut document = Document::new("bounded", 8, 8);
    document.save(&dir).unwrap();
    let path = dir.join("doc.json");
    let mut meta: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    meta["w"] = json!(MAX_DOCUMENT_DIMENSION + 1);
    std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
    let error = Document::load(&dir)
        .err()
        .expect("oversized canvas must fail");
    assert!(error.contains("document dimensions"), "got: {error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn sheet_image_errors_on_dimension_overflow() {
    // Built directly, past the studio's 4096 cap; a wild scale overflows the
    // frame-width u32 and must error instead of wrapping to a garbage buffer.
    let mut d = Document::new("t", 100_000, 4);
    d.fill_cel(0, 0, [1, 1, 1, 255]).unwrap();
    assert!(d.sheet_image(50_000).is_err()); // 100000 * 50000 overflows u32
}

#[test]
fn oversized_generated_outputs_are_rejected_before_writing_files() {
    let d = Document::new("t", 1024, 1024);

    let dir = std::env::temp_dir().join(format!("atelier-output-cap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, result) in [
        (
            "sheet.png",
            d.export_sheet_with_color_mode(&dir.join("sheet.png"), 16, PngColorMode::Rgba)
                .map(|_| ()),
        ),
        (
            "anim.gif",
            d.export_gif(&dir.join("anim.gif"), 16, None).map(|_| ()),
        ),
        (
            "anim.png",
            d.export_apng(&dir.join("anim.png"), 16, None).map(|_| ()),
        ),
    ] {
        let error = result.unwrap_err();
        assert!(error.contains("output safety cap"), "{name}: {error}");
        assert!(
            !dir.join(name).exists(),
            "{name} was created before validation"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rgb_sheet_preserves_pixels_scaling_and_both_metadata_dialects() {
    let dir = std::env::temp_dir().join(format!("atelier_rgb_sheet_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut d = Document::new("rgb", 2, 1);
    d.fill_cel(0, 0, [1, 127, 254, 255]).unwrap();
    d.pencil(0, 0, &[(1, 0)], [253, 2, 129, 255], 1).unwrap();
    d.add_frames(80, Some(0), 1).unwrap();
    for standard in [false, true] {
        let out = dir.join(if standard {
            "standard.png"
        } else {
            "native.png"
        });
        if standard {
            d.export_sheet_std_with_color_mode(&out, 3, PngColorMode::Rgb)
                .unwrap();
        } else {
            d.export_sheet_with_color_mode(&out, 3, PngColorMode::Rgb)
                .unwrap();
        }
        let reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).unwrap()))
            .read_info()
            .unwrap();
        assert_eq!(reader.info().color_type, png::ColorType::Rgb);
        assert_eq!(reader.info().bit_depth, png::BitDepth::Eight);
        let image = image::open(&out).unwrap().to_rgb8();
        assert_eq!(image.dimensions(), (12, 3));
        for (x, _, p) in image.enumerate_pixels() {
            assert_eq!(
                p.0,
                if x % 6 < 3 {
                    [1, 127, 254]
                } else {
                    [253, 2, 129]
                }
            );
        }
        let sidecar: Value =
            serde_json::from_slice(&std::fs::read(out.with_extension("json")).unwrap()).unwrap();
        assert_eq!(
            if standard {
                &sidecar["meta"]["format"]
            } else {
                &sidecar["format"]
            },
            "RGB888"
        );
    }
    let out = dir.join("default.png");
    d.export_sheet_with_color_mode(&out, 1, PngColorMode::Rgba)
        .unwrap();
    let reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).unwrap()))
        .read_info()
        .unwrap();
    assert_eq!(reader.info().color_type, png::ColorType::Rgba);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rgb_sheet_rejects_transparency_without_replacing_outputs() {
    let dir = std::env::temp_dir().join(format!("atelier_rgb_alpha_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for alpha in [0, 254] {
        let mut d = Document::new("alpha", 1, 1);
        d.fill_cel(0, 0, [10, 20, 30, 255]).unwrap();
        d.add_frames(100, None, 1).unwrap();
        d.fill_cel(0, 1, [40, 50, 60, alpha]).unwrap();
        for standard in [false, true] {
            let out = dir.join("existing.png");
            let sidecar = out.with_extension("json");
            std::fs::write(&out, b"previous PNG").unwrap();
            std::fs::write(&sidecar, b"previous sidecar").unwrap();
            let result = if standard {
                d.export_sheet_std_with_color_mode(&out, 2, PngColorMode::Rgb)
            } else {
                d.export_sheet_with_color_mode(&out, 2, PngColorMode::Rgb)
            };
            assert!(result.unwrap_err().contains("fully opaque"));
            assert_eq!(std::fs::read(&out).unwrap(), b"previous PNG");
            assert_eq!(std::fs::read(&sidecar).unwrap(), b"previous sidecar");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn export_sheet_std_writes_engine_parsable_json() {
    let mut d = Document::new("runner", 8, 8);
    d.fill_cel(0, 0, [255, 0, 0, 255]).unwrap();
    d.add_frames(80, Some(0), 1).unwrap();
    d.add_tag("run", 0, 1, TagDirection::Forward).unwrap();
    let dir = std::env::temp_dir().join("atelier-std-json-test");
    let _ = std::fs::create_dir_all(&dir);
    let out = dir.join("runner.png");
    let r = d
        .export_sheet_std_with_color_mode(&out, 2, PngColorMode::Rgba)
        .unwrap();
    assert_eq!(r["meta_format"], "standard");
    let meta: Value =
        serde_json::from_str(&std::fs::read_to_string(out.with_extension("json")).unwrap())
            .unwrap();
    // The hash layout engines parse: frames keyed by name, rect under
    // "frame", per-frame "duration", tags under meta.frameTags.
    let f0 = &meta["frames"]["runner 0"];
    assert_eq!(f0["frame"]["w"], 16); // 8px * scale 2
    assert_eq!(f0["frame"]["x"], 0);
    assert_eq!(meta["frames"]["runner 1"]["frame"]["x"], 16);
    assert_eq!(meta["frames"]["runner 1"]["duration"], 80);
    assert_eq!(meta["meta"]["image"], "runner.png");
    assert_eq!(meta["meta"]["frameTags"][0]["name"], "run");
    assert_eq!(meta["meta"]["size"]["w"], 32);
}

#[test]
fn stroke_f_keeps_subpixel_position() {
    // A 1px AA stroke centred on row 3 lights that row nearly solid; nudging
    // it half a pixel down splits its coverage between rows 3 and 4, so the
    // row-3 alpha must drop. If the point were rounded to an integer first
    // (the old double-quantize) both cases would be identical.
    let on_row = |y: f32| {
        let mut d = Document::new("t", 12, 8);
        d.stroke_f(
            0,
            0,
            &[(2.0, y, 1.0), (8.0, y, 1.0)],
            [255, 255, 255, 255],
            true,
            false,
        )
        .unwrap();
        d.get_pixel(0, 0, 5, 3).unwrap()[3]
    };
    let centred = on_row(3.0);
    let nudged = on_row(3.5);
    assert!(
        centred > nudged + 40,
        "sub-pixel nudge should lower row-3 coverage (centred={centred}, nudged={nudged})"
    );
}

#[test]
fn snap_flatten_melts_partial_alpha_onto_backdrop() {
    // A faint bluish bloom over a dark backdrop should flatten to an opaque
    // on-palette colour rather than staying semi-transparent off-palette.
    let mut d = Document::new("t", 4, 4);
    let pal = [[20, 20, 40, 255], [120, 140, 255, 255]];
    d.pencil(0, 0, &[(0, 0)], [168, 207, 255, 60], 1).unwrap();
    d.snap_to_palette(&pal, None, None, AlphaSnap::Flatten([20, 20, 40, 255]))
        .unwrap();
    let p = d.get_pixel(0, 0, 0, 0).unwrap();
    assert_eq!(p[3], 255); // fully opaque after flatten
    assert!(pal.contains(&p)); // and on-palette
}

#[test]
fn stroke_is_gap_free_union() {
    // A thin diagonal capsule: the union rasterizer must leave NO empty row
    // across the span (the gap-free property stacked beziers lack).
    let mut d = Document::new("t", 48, 48);
    d.stroke(
        0,
        0,
        &[(2, 2, 2), (45, 45, 2)],
        [255, 255, 255, 255],
        false,
        false,
    )
    .unwrap();
    for y in 4..44 {
        let any = (0..48).any(|x| d.get_pixel(0, 0, x, y).unwrap()[3] > 0);
        assert!(any, "row {y} had a gap");
    }
}

#[test]
fn stroke_tapers_toward_zero_width_tip() {
    let mut d = Document::new("t", 48, 16);
    d.stroke(
        0,
        0,
        &[(8, 8, 0), (40, 8, 10)],
        [255, 255, 255, 255],
        false,
        false,
    )
    .unwrap();
    let col = |x: i32| {
        (0..16)
            .filter(|&y| d.get_pixel(0, 0, x, y).unwrap()[3] > 0)
            .count()
    };
    assert!(col(10) <= 2, "tip should be ~1px, got {}", col(10));
    assert!(col(38) >= 7, "wide end should be ~10px, got {}", col(38));
}

#[test]
fn stroke_aa_emits_fractional_coverage() {
    // Bresenham yields zero partial-alpha pixels; the analytic coverage core
    // must produce a smooth AA edge.
    let mut d = Document::new("t", 32, 32);
    d.stroke(
        0,
        0,
        &[(4, 4, 3), (28, 28, 3)],
        [255, 255, 255, 255],
        true,
        false,
    )
    .unwrap();
    let frac = (0..32)
        .flat_map(|y| (0..32).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let a = d.get_pixel(0, 0, x, y).unwrap()[3];
            a > 0 && a < 255
        })
        .count();
    assert!(
        frac >= 20,
        "AA capsule should have ≥20 fractional pixels, got {frac}"
    );
}

#[test]
fn save_load_round_trip() {
    let dir = std::env::temp_dir().join(format!("atelier_doc_rt_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let mut d = Document::new("rt", 4, 4);
    let mut img = RgbaImage::from_pixel(2, 2, Rgba([0, 0, 0, 0]));
    img.put_pixel(0, 0, Rgba([10, 20, 30, 255]));
    d.set_cel(0, 0, 1, 1, img).unwrap();
    d.save(&dir).unwrap();

    let loaded = Document::load(&dir).unwrap();
    assert_eq!(loaded.meta.name, "rt");
    assert_eq!((loaded.meta.w, loaded.meta.h), (4, 4));
    // the cel is recorded in meta at the offset it was placed
    assert_eq!(loaded.meta.cels.len(), 1);
    let c = &loaded.meta.cels[0];
    assert_eq!((c.layer, c.frame, c.x, c.y), (0, 0, 1, 1));
    // the pixel painted into the cel survives the round-trip
    let cel_img = image::open(dir.join(&c.file)).unwrap().to_rgba8();
    assert_eq!(cel_img.get_pixel(0, 0).0, [10, 20, 30, 255]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn structure_reports_layers_frames_and_cels() {
    let mut d = Document::new("s", 4, 4);
    d.add_layer(None, 255, raster::Blend::Normal).unwrap();
    let img = RgbaImage::from_pixel(1, 1, Rgba([1, 1, 1, 255]));
    d.set_cel(1, 0, 0, 0, img).unwrap();
    let v = d.structure();
    assert_eq!(v["name"], "s");
    assert_eq!(v["layers"].as_array().unwrap().len(), 2);
    assert_eq!(v["frames"].as_array().unwrap().len(), 1);
    let cels = v["cels"].as_array().unwrap();
    assert_eq!(cels.len(), 1);
    assert_eq!(cels[0]["layer"], 1);
    assert_eq!(cels[0]["frame"], 0);
}

#[test]
fn filled_ellipse_top_row_is_wide_not_a_nub() {
    // Regression: the old rasteriser left a single-pixel spike at each
    // cardinal tip. The half-pixel-inflated test rounds them.
    let mut d = Document::new("t", 48, 24);
    d.ellipse(0, 0, 24, 12, 12, 8, [0, 200, 0, 255], true)
        .unwrap();
    let top = 12 - 8; // y of the extreme top row
    let width = (0..48)
        .filter(|x| d.get_pixel(0, 0, *x, top).unwrap()[3] > 0)
        .count();
    assert!(width >= 5, "top row width {} — looks like a nub", width);
}

#[test]
fn ellipse_outline_is_closed_and_thin() {
    // Every outline pixel is opaque; the centre stays empty (true ring).
    let mut d = Document::new("t", 40, 40);
    d.ellipse(0, 0, 20, 20, 15, 15, [200, 0, 0, 255], false)
        .unwrap();
    assert_eq!(d.get_pixel(0, 0, 20, 20).unwrap(), [0, 0, 0, 0]); // hollow centre
    assert!(d.get_pixel(0, 0, 20, 5).unwrap()[3] > 0); // top of ring drawn
    assert!(d.get_pixel(0, 0, 5, 20).unwrap()[3] > 0); // left of ring drawn
}

#[test]
fn filled_polygon_covers_interior_only() {
    let mut d = Document::new("t", 24, 24);
    let tri = [(2, 2), (20, 2), (11, 18)];
    d.polygon(0, 0, &tri, [60, 60, 200, 255], true).unwrap();
    assert!(d.get_pixel(0, 0, 11, 8).unwrap()[3] > 0); // inside
    assert_eq!(d.get_pixel(0, 0, 2, 17).unwrap(), [0, 0, 0, 0]); // outside (bottom-left)
    assert!(d.get_pixel(0, 0, 11, 18).unwrap()[3] > 0); // apex vertex stroked
}

#[test]
fn polyline_draws_segments_and_can_close() {
    let mut d = Document::new("t", 16, 16);
    d.polyline(0, 0, &[(1, 1), (10, 1), (10, 10)], [9, 9, 9, 255], 1, false)
        .unwrap();
    assert!(d.get_pixel(0, 0, 5, 1).unwrap()[3] > 0); // along first segment
    assert!(d.get_pixel(0, 0, 10, 5).unwrap()[3] > 0); // along second segment
    assert_eq!(d.get_pixel(0, 0, 5, 10).unwrap(), [0, 0, 0, 0]); // open: no closing edge
}

#[test]
fn form_sphere_gives_volume_toward_light() {
    let mut d = Document::new("t", 32, 32);
    // A flat-filled disc — no volume yet.
    d.ellipse(0, 0, 16, 16, 12, 12, [120, 120, 120, 255], true)
        .unwrap();
    let ramp: Vec<[u8; 4]> = vec![
        [20, 20, 20, 255],
        [70, 70, 70, 255],
        [120, 120, 120, 255],
        [180, 180, 180, 255],
        [240, 240, 240, 255],
    ];
    d.form(0, 0, "top-left", "sphere", None, Some(ramp), 1.0)
        .unwrap();
    let lum = |p: [u8; 4]| p[0] as i32 + p[1] as i32 + p[2] as i32;
    let tl = d.get_pixel(0, 0, 9, 9).unwrap(); // toward the light
    let br = d.get_pixel(0, 0, 23, 23).unwrap(); // away from it
    assert!(tl[3] > 0 && br[3] > 0); // both still opaque
    assert!(
        lum(tl) > lum(br),
        "lit corner {:?} should outshine shadow corner {:?}",
        tl,
        br
    );
}

#[test]
fn form_auto_brightens_interior_over_edge() {
    let mut d = Document::new("t", 32, 32);
    d.ellipse(0, 0, 16, 16, 12, 12, [120, 120, 120, 255], true)
        .unwrap();
    d.form(0, 0, "top", "auto", None, None, 1.0).unwrap();
    let lum = |p: [u8; 4]| p[0] as i32 + p[1] as i32 + p[2] as i32;
    let core = d.get_pixel(0, 0, 16, 16).unwrap(); // deep interior
    let edge = d.get_pixel(0, 0, 16, 27).unwrap(); // bottom rim
    assert!(core[3] > 0 && edge[3] > 0);
    assert!(
        lum(core) > lum(edge),
        "interior {:?} should be brighter than the rim {:?}",
        core,
        edge
    );
}

#[test]
fn text_renders_known_glyph_exactly() {
    // 'I' is a top bar, a centre stem, and a bottom bar in its 3×5 cell.
    let mut d = Document::new("t", 8, 8);
    d.text(0, 0, 1, 1, "I", [255, 255, 255, 255], 1).unwrap();
    let on = |x, y| d.get_pixel(0, 0, x, y).unwrap()[3] > 0;
    // top bar (y=1): all three columns lit
    assert!(on(1, 1) && on(2, 1) && on(3, 1));
    // centre stem (x=2) for the three middle rows
    assert!(on(2, 2) && on(2, 3) && on(2, 4));
    // the stem's flanks stay empty
    assert!(!on(1, 2) && !on(3, 2));
    // bottom bar (y=5): all three columns lit
    assert!(on(1, 5) && on(2, 5) && on(3, 5));
}

#[test]
fn text_size_two_doubles_every_pixel() {
    // Each lit cell becomes a 2×2 block, so the top bar spans y=0..1.
    let mut d = Document::new("t", 16, 16);
    d.text(0, 0, 0, 0, "I", [10, 20, 30, 255], 2).unwrap();
    let on = |x, y| d.get_pixel(0, 0, x, y).unwrap()[3] > 0;
    // top bar doubled vertically and across all six scaled columns
    for x in 0..6 {
        assert!(on(x, 0) && on(x, 1), "top bar block missing at x={x}");
    }
    // centre stem (cell col 1 -> scaled cols 2,3) doubled at the second row band
    assert!(on(2, 2) && on(3, 2) && on(2, 3) && on(3, 3));
}

#[test]
fn text_returns_layout_width() {
    // size 1: glyph is 3px, +1px spacing between glyphs, no trailing space.
    let mut d = Document::new("t", 32, 8);
    assert_eq!(d.text(0, 0, 0, 0, "", [0; 4], 1).unwrap(), 0);
    assert_eq!(d.text(0, 0, 0, 0, "I", [255; 4], 1).unwrap(), 3);
    assert_eq!(d.text(0, 0, 0, 0, "II", [255; 4], 1).unwrap(), 7); // 3 + 1 + 3
    // size 2 scales the whole width.
    assert_eq!(d.text(0, 0, 0, 0, "II", [255; 4], 2).unwrap(), 14);
}

#[test]
fn text_size_is_clamped_against_runaway_scaling() {
    // A huge size completes (no hang) and behaves as the 64 clamp ceiling.
    let mut d = Document::new("t", 256, 512);
    let clamped = d.text(0, 0, 0, 0, "I", [255; 4], 64).unwrap();
    let huge = d.text(0, 0, 0, 0, "I", [255; 4], 9999).unwrap();
    assert_eq!(huge, clamped);
    assert_eq!(huge, 3 * 64); // 192px, the clamped glyph width
}

#[test]
fn text_unknown_char_is_hollow_box() {
    // '@' is not in the font, so it renders as the 3×5 hollow box.
    let mut d = Document::new("t", 8, 8);
    d.text(0, 0, 0, 0, "@", [255, 255, 255, 255], 1).unwrap();
    let on = |x, y| d.get_pixel(0, 0, x, y).unwrap()[3] > 0;
    assert!(on(0, 0) && on(2, 0) && on(0, 4) && on(2, 4)); // corners
    assert!(!on(1, 2)); // hollow centre
}

#[test]
fn text_op_validates() {
    // The "text" op must be known and have its required keys checked.
    let ok = json!({"op": "text", "x": 0, "y": 0, "text": "HI", "color": [255, 255, 255]});
    assert!(validate_op(&ok).is_ok());
    // Missing the required `text` key is rejected.
    let missing = json!({"op": "text", "x": 0, "y": 0, "color": [255, 255, 255]});
    assert!(validate_op(&missing).is_err());
}

/// Two opaque full-cel layers, top with `mode`, flattened at frame 0.
fn blend_two(mode: &str, bottom: [u8; 4], top: [u8; 4]) -> [u8; 4] {
    let mut d = Document::new("t", 1, 1);
    d.fill_cel(0, 0, bottom).unwrap();
    let l = d.add_layer(None, 255, mode.parse().unwrap()).unwrap();
    d.fill_cel(l, 0, top).unwrap();
    d.flatten(0).get_pixel(0, 0).0
}

#[test]
fn normal_blend_matches_plain_source_over() {
    // Opaque top fully covers the backdrop, unchanged from old compositor.
    assert_eq!(
        blend_two("normal", [255, 0, 0, 255], [0, 255, 0, 255]),
        [0, 255, 0, 255]
    );
}

#[test]
fn multiply_darkens_screen_lightens() {
    // red x green channelwise -> black; red screen green -> yellow.
    assert_eq!(
        blend_two("multiply", [255, 0, 0, 255], [0, 255, 0, 255]),
        [0, 0, 0, 255]
    );
    assert_eq!(
        blend_two("screen", [255, 0, 0, 255], [0, 255, 0, 255]),
        [255, 255, 0, 255]
    );
    assert_eq!(
        blend_two("add", [200, 100, 0, 255], [100, 200, 50, 255]),
        [255, 255, 50, 255]
    );
}

#[test]
fn multiply_over_empty_backdrop_keeps_source() {
    // No backdrop (αb=0): a multiply layer must not collapse to black.
    let mut d = Document::new("t", 1, 1);
    let l = d.add_layer(None, 255, raster::Blend::Multiply).unwrap();
    d.fill_cel(l, 0, [40, 90, 160, 255]).unwrap();
    assert_eq!(d.flatten(0).get_pixel(0, 0).0, [40, 90, 160, 255]);
}

#[test]
fn layer_opacity_blends_toward_backdrop() {
    // A 50%-opacity red layer over an opaque black backdrop flattens to ~half red.
    let mut d = Document::new("t", 1, 1);
    d.fill_cel(0, 0, [0, 0, 0, 255]).unwrap();
    let l = d.add_layer(None, 128, raster::Blend::Normal).unwrap();
    d.fill_cel(l, 0, [255, 0, 0, 255]).unwrap();
    let p = d.flatten(0).get_pixel(0, 0).0;
    assert!(
        (p[0] as i32 - 128).abs() <= 2,
        "expected ~128, got {}",
        p[0]
    );
    assert_eq!(p[3], 255);
}

#[test]
fn get_pixel_reads_back_a_drawn_pixel() {
    let mut d = Document::new("t", 8, 8);
    d.pencil(0, 0, &[(3, 4)], [10, 20, 30, 255], 1).unwrap();
    assert_eq!(d.get_pixel(0, 0, 3, 4).unwrap(), [10, 20, 30, 255]);
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [0, 0, 0, 0]); // untouched
    assert_eq!(d.get_pixel(0, 0, 99, 99).unwrap(), [0, 0, 0, 0]); // OOB
}

#[test]
fn shift_wrap_rolls_pixels_around() {
    let mut d = Document::new("t", 4, 4);
    d.pencil(0, 0, &[(3, 0)], [9, 9, 9, 255], 1).unwrap();
    d.shift(0, 0, 1, 0, true).unwrap(); // (3+1)%4 = 0
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [9, 9, 9, 255]);
}

#[test]
fn move_region_clears_source_and_fills_dest() {
    let mut d = Document::new("t", 8, 8);
    d.pencil(0, 0, &[(1, 1)], [5, 5, 5, 255], 1).unwrap();
    d.move_region(0, 0, 1, 1, 1, 1, 3, 0).unwrap();
    assert_eq!(d.get_pixel(0, 0, 1, 1).unwrap(), [0, 0, 0, 0]); // source cleared
    assert_eq!(d.get_pixel(0, 0, 4, 1).unwrap(), [5, 5, 5, 255]); // moved here
}

#[test]
fn move_region_does_not_punch_a_hole_in_dest_art() {
    // Move a 2x2 block that contains a transparent corner over existing art;
    // the transparent corner must NOT erase the art already there.
    let mut d = Document::new("t", 8, 8);
    d.pencil(0, 0, &[(0, 0)], [9, 9, 9, 255], 1).unwrap(); // only opaque pixel of the 2x2 source
    d.pencil(0, 0, &[(6, 2)], [7, 7, 7, 255], 1).unwrap(); // dest art, under the block's transparent corner
    // Move the 2x2 rect (0,0)-(1,1) by (+5,+1): source(0,0)->(5,1), source(1,1)->(6,2).
    d.move_region(0, 0, 0, 0, 1, 1, 5, 1).unwrap();
    assert_eq!(d.get_pixel(0, 0, 5, 1).unwrap(), [9, 9, 9, 255]); // opaque pixel landed
    assert_eq!(d.get_pixel(0, 0, 6, 2).unwrap(), [7, 7, 7, 255]); // dest art survived the transparent corner
}

#[test]
fn blur_spreads_a_dot() {
    let mut d = Document::new("t", 5, 5);
    d.pencil(0, 0, &[(2, 2)], [255, 255, 255, 255], 1).unwrap();
    d.blur(0, 0, 1, None).unwrap();
    assert!(d.get_pixel(0, 0, 2, 1).unwrap()[3] > 0); // bled into neighbour
    assert!(d.get_pixel(0, 0, 2, 2).unwrap()[3] < 255); // centre softened
}

#[test]
fn drop_shadow_adds_offset_silhouette() {
    let mut d = Document::new("t", 8, 8);
    d.rect(0, 0, 1, 1, 3, 3, [255, 255, 255, 255], true, 1)
        .unwrap();
    d.drop_shadow(0, 0, 2, 2, [0, 0, 0, 255], 200, 0).unwrap();
    assert_eq!(d.get_pixel(0, 0, 2, 2).unwrap(), [255, 255, 255, 255]); // art still on top
    assert!(d.get_pixel(0, 0, 5, 5).unwrap()[3] > 0); // shadow offset by (2,2)
}

#[test]
fn gradient_linear_lerps_between_stops() {
    let mut d = Document::new("t", 4, 1);
    d.gradient(
        0,
        0,
        "linear",
        0,
        0,
        3,
        0,
        vec![(0.0, [0, 0, 0, 255]), (1.0, [255, 255, 255, 255])],
        "none",
        0,
        None,
        false,
    )
    .unwrap();
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [0, 0, 0, 255]);
    assert_eq!(d.get_pixel(0, 0, 3, 0).unwrap(), [255, 255, 255, 255]);
    assert_eq!(d.get_pixel(0, 0, 1, 0).unwrap(), [85, 85, 85, 255]); // t=1/3
}

#[test]
fn gradient_dither_uses_only_stop_colors() {
    let mut d = Document::new("t", 8, 8);
    let (a, b) = ([10, 20, 30, 255], [200, 210, 220, 255]);
    d.gradient(
        0,
        0,
        "linear",
        0,
        0,
        7,
        0,
        vec![(0.0, a), (1.0, b)],
        "bayer",
        0,
        None,
        false,
    )
    .unwrap();
    for x in 0..8 {
        for y in 0..8 {
            let p = d.get_pixel(0, 0, x, y).unwrap();
            assert!(p == a || p == b, "dither pixel {:?} not a stop colour", p);
        }
    }
}

#[test]
fn gradient_region_clips() {
    let mut d = Document::new("t", 8, 8);
    d.gradient(
        0,
        0,
        "linear",
        0,
        0,
        7,
        0,
        vec![(0.0, [9, 9, 9, 255]), (1.0, [9, 9, 9, 255])],
        "none",
        0,
        Some((2, 2, 5, 5)),
        false,
    )
    .unwrap();
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [0, 0, 0, 0]); // outside region untouched
    assert_eq!(d.get_pixel(0, 0, 3, 3).unwrap(), [9, 9, 9, 255]); // inside painted
}

#[test]
fn gradient_region_fully_off_canvas_is_a_no_op() {
    let mut d = Document::new("t", 8, 8);
    d.gradient(
        0,
        0,
        "linear",
        0,
        0,
        7,
        0,
        vec![(0.0, [9, 9, 9, 255]), (1.0, [9, 9, 9, 255])],
        "none",
        0,
        Some((20, 20, 30, 30)),
        false,
    )
    .unwrap(); // succeeds without painting anything
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [0, 0, 0, 0]);
}

#[test]
fn scatter_is_deterministic_and_density_bounded() {
    let count = |seed: u64, dens: f32| {
        let mut d = Document::new("t", 16, 16);
        d.scatter(0, 0, 0, 0, 15, 15, &[[255, 0, 0, 255]], dens, seed, 1)
            .unwrap();
        (0..16)
            .flat_map(|y| (0..16).map(move |x| (x, y)))
            .filter(|(x, y)| d.get_pixel(0, 0, *x, *y).unwrap()[3] > 0)
            .count()
    };
    assert_eq!(count(0, 0.0), 0); // density 0 paints nothing
    assert_eq!(count(7, 0.3), count(7, 0.3)); // same seed reproduces
    assert!(count(7, 0.3) < count(7, 0.8)); // higher density paints more
}

#[test]
fn symmetry_mirrors_across_vertical_axis() {
    let mut d = Document::new("t", 4, 4);
    d.pencil(0, 0, &[(0, 1)], [9, 9, 9, 255], 1).unwrap();
    d.symmetry(0, 0, Some(1), None, true, false).unwrap(); // reflect left over column 1
    assert_eq!(d.get_pixel(0, 0, 2, 1).unwrap(), [9, 9, 9, 255]); // 2*1-0 = 2
}

#[test]
fn quantize_snaps_to_palette() {
    let mut d = Document::new("t", 4, 4);
    d.pencil(0, 0, &[(0, 0)], [250, 10, 10, 255], 1).unwrap();
    d.pencil(0, 0, &[(1, 0)], [10, 10, 250, 255], 1).unwrap();
    d.quantize(0, 0, vec![[255, 0, 0, 255], [0, 0, 255, 255]], 2)
        .unwrap();
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [255, 0, 0, 255]);
    assert_eq!(d.get_pixel(0, 0, 1, 0).unwrap(), [0, 0, 255, 255]);
}

#[test]
fn quantize_derives_palette_by_median_cut() {
    let mut d = Document::new("t", 4, 4);
    d.fill_cel(0, 0, [20, 30, 40, 255]).unwrap();
    let pal = d.quantize(0, 0, vec![], 4).unwrap();
    assert!(!pal.is_empty() && pal.len() <= 4);
}

#[test]
fn adjust_hue_rotates_red_toward_green() {
    let mut d = Document::new("t", 2, 2);
    d.fill_cel(0, 0, [200, 0, 0, 255]).unwrap(); // hue 0
    d.adjust(0, 0, None, 120.0, 0.0, 0.0).unwrap(); // +120° → green
    let p = d.get_pixel(0, 0, 0, 0).unwrap();
    assert!(
        p[1] > p[0] && p[1] > p[2],
        "expected green-dominant, got {:?}",
        p
    );
}

fn doc_with_frames(n: usize) -> Document {
    let mut d = Document::new("t", 4, 4);
    while d.meta.frames.len() < n {
        d.add_frames(100, None, 1).unwrap();
    }
    d
}

#[test]
fn no_tag_plays_whole_timeline_forward() {
    let d = doc_with_frames(4);
    assert_eq!(d.play_sequence(None).unwrap(), vec![0, 1, 2, 3]);
}

#[test]
fn forward_tag_is_inclusive_range() {
    let mut d = doc_with_frames(5);
    d.add_tag("walk", 1, 3, TagDirection::Forward).unwrap();
    assert_eq!(d.play_sequence(Some("walk")).unwrap(), vec![1, 2, 3]);
}

#[test]
fn reverse_tag_plays_high_to_low() {
    let mut d = doc_with_frames(5);
    d.add_tag("rev", 1, 3, TagDirection::Reverse).unwrap();
    assert_eq!(d.play_sequence(Some("rev")).unwrap(), vec![3, 2, 1]);
}

#[test]
fn pingpong_does_not_duplicate_endpoints() {
    let mut d = doc_with_frames(4);
    d.add_tag("blink", 0, 2, TagDirection::Pingpong).unwrap();
    // open -> half -> closed -> half (-> loops to open), no double closed/open
    assert_eq!(d.play_sequence(Some("blink")).unwrap(), vec![0, 1, 2, 1]);
}

#[test]
fn pingpong_two_frame_range_has_no_inner_turnaround() {
    let mut d = doc_with_frames(3);
    d.add_tag("pp", 0, 1, TagDirection::Pingpong).unwrap();
    assert_eq!(d.play_sequence(Some("pp")).unwrap(), vec![0, 1]);
}

#[test]
fn unknown_tag_errors() {
    let d = doc_with_frames(2);
    assert!(d.play_sequence(Some("nope")).is_err());
}

#[test]
fn tag_range_clamps_to_existing_frames() {
    // A tag added when there were more frames must not index out of bounds.
    let mut d = doc_with_frames(5);
    d.add_tag("big", 0, 4, TagDirection::Forward).unwrap();
    d.meta.frames.truncate(3);
    assert_eq!(d.play_sequence(Some("big")).unwrap(), vec![0, 1, 2]);
}

#[test]
fn export_sheet_writes_png_and_json_sidecar() {
    let dir = std::env::temp_dir().join(format!("atelier_sheet_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut d = doc_with_frames(3);
    d.fill_cel(0, 0, [255, 0, 0, 255]).unwrap();
    let out = dir.join("sheet.png");
    d.export_sheet_with_color_mode(&out, 2, PngColorMode::Rgba)
        .unwrap();
    // 3 frames × (4·2) wide, (4·2) tall.
    let png = image::open(&out).unwrap().to_rgba8();
    assert_eq!(png.dimensions(), (24, 8));
    let json: Value =
        serde_json::from_str(&std::fs::read_to_string(out.with_extension("json")).unwrap())
            .unwrap();
    assert_eq!(json["frames"].as_array().unwrap().len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_gif_writes_nonempty_file() {
    let dir = std::env::temp_dir().join(format!("atelier_gif_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut d = doc_with_frames(2);
    d.fill_cel(0, 0, [0, 255, 0, 255]).unwrap();
    d.fill_cel(0, 1, [0, 0, 255, 255]).unwrap();
    let out = dir.join("anim.gif");
    let n = d.export_gif(&out, 1, None).unwrap();
    assert_eq!(n, 2);
    let bytes = std::fs::metadata(&out).unwrap().len();
    assert!(bytes > 0, "gif should be nonempty");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `acTL` frame count from APNG bytes: scan for the chunk type marker, read
/// the following 4-byte big-endian `num_frames` field (start of its data).
fn apng_frame_count(bytes: &[u8]) -> Option<u32> {
    let pos = bytes.windows(4).position(|w| w == b"acTL")?;
    let n = &bytes[pos + 4..pos + 8];
    Some(u32::from_be_bytes([n[0], n[1], n[2], n[3]]))
}

/// First `fcTL`'s `(delay_num, delay_den)` from APNG bytes: the two big-endian
/// u16 fields at offsets 20 and 22 into the chunk data (after the marker).
fn apng_first_frame_delay(bytes: &[u8]) -> Option<(u16, u16)> {
    let pos = bytes.windows(4).position(|w| w == b"fcTL")? + 4;
    let num = u16::from_be_bytes([bytes[pos + 20], bytes[pos + 21]]);
    let den = u16::from_be_bytes([bytes[pos + 22], bytes[pos + 23]]);
    Some((num, den))
}

#[test]
fn export_apng_is_animated_png_with_matching_frame_count() {
    let dir = std::env::temp_dir().join(format!("atelier_apng_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut d = doc_with_frames(2);
    d.fill_cel(0, 0, [0, 255, 0, 128]).unwrap(); // partial alpha — APNG keeps it
    d.fill_cel(0, 1, [0, 0, 255, 255]).unwrap();
    let out = dir.join("anim.png");
    let n = d.export_apng(&out, 2, None).unwrap();
    assert_eq!(n, 2);
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    assert_eq!(apng_frame_count(&bytes), Some(2), "acTL frame count");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_apng_honours_tag_direction() {
    let dir = std::env::temp_dir().join(format!("atelier_apng_tag_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut d = doc_with_frames(3);
    // pingpong over 0..2 plays 0,1,2,1 — 4 frames from a 3-frame range.
    d.add_tag("pp", 0, 2, TagDirection::Pingpong).unwrap();
    let out = dir.join("pp.png");
    let n = d.export_apng(&out, 1, Some("pp")).unwrap();
    assert_eq!(n, 4);
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(
        apng_frame_count(&bytes),
        Some(4),
        "acTL matches pingpong len"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_apng_long_delay_does_not_wrap() {
    let dir = std::env::temp_dir().join(format!("atelier_apng_long_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut d = doc_with_frames(1);
    d.set_frame_duration(0, 70_000).unwrap(); // > u16::MAX ms — used to wrap
    let out = dir.join("long.png");
    d.export_apng(&out, 1, None).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    // 70_000ms is encoded as 7000/100s, not a truncated u16.
    assert_eq!(apng_first_frame_delay(&bytes), Some((7000, 100)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn per_op_opacity_blends() {
    let mut d = Document::new("t", 2, 2);
    d.fill_cel(0, 0, [0, 0, 0, 255]).unwrap();
    d.apply_op(0, 0, &json!({"op":"rect","x0":0,"y0":0,"x1":1,"y1":1,"color":[200,0,0],"fill":true,"opacity":128})).unwrap();
    let p = d.get_pixel(0, 0, 0, 0).unwrap();
    assert!(
        (p[0] as i32 - 100).abs() <= 2,
        "expected ~100, got {}",
        p[0]
    ); // 50% red over black
    assert_eq!(p[3], 255);
}

#[test]
fn erase_turns_any_op_into_an_eraser() {
    // Drawing [0,0,0,0] is a no-op under source-over, so before `erase` there
    // was no way to punch a shaped hole — every showcase FX agent wanted one.
    let mut d = Document::new("t", 4, 4);
    d.fill_cel(0, 0, [200, 0, 0, 255]).unwrap();
    d.apply_op(
        0,
        0,
        &json!({"op":"ellipse","cx":1,"cy":1,"rx":1,"ry":1,"color":[1,2,3],"fill":true,"erase":true}),
    )
    .unwrap();
    assert_eq!(d.get_pixel(0, 0, 1, 1).unwrap(), [0, 0, 0, 0], "hole");
    assert_eq!(d.get_pixel(0, 0, 3, 3).unwrap(), [200, 0, 0, 255], "kept");
    // The stencil colour never lands.
    for y in 0..4 {
        for x in 0..4 {
            assert_ne!(d.get_pixel(0, 0, x, y).unwrap(), [1, 2, 3, 255]);
        }
    }
}

#[test]
fn erase_removes_pixels_that_already_match_the_stroke_colour() {
    // The stencil used to be found by diffing before and after the stroke,
    // so erasing with the colour already there changed nothing.
    let mut d = Document::new("t", 4, 1);
    d.fill_cel(0, 0, [200, 0, 0, 255]).unwrap();
    d.apply_op(
        0,
        0,
        &json!({"op":"pencil","points":[[1,0],[2,0]],"color":[200,0,0],"erase":true}),
    )
    .unwrap();
    assert_eq!(d.get_pixel(0, 0, 0, 0).unwrap(), [200, 0, 0, 255]);
    assert_eq!(d.get_pixel(0, 0, 1, 0).unwrap(), [0, 0, 0, 0]);
    assert_eq!(d.get_pixel(0, 0, 2, 0).unwrap(), [0, 0, 0, 0]);
    assert_eq!(d.get_pixel(0, 0, 3, 0).unwrap(), [200, 0, 0, 255]);
    // A flood fill still erases the region it finds, not the whole cel.
    let mut d = Document::new("t", 4, 1);
    d.fill_cel(0, 0, [200, 0, 0, 255]).unwrap();
    d.apply_op(
        0,
        0,
        &json!({"op":"pencil","points":[[2,0]],"color":[0,0,200]}),
    )
    .unwrap();
    d.apply_op(
        0,
        0,
        &json!({"op":"fill","x":0,"y":0,"color":[200,0,0],"erase":true}),
    )
    .unwrap();
    assert_eq!(d.get_pixel(0, 0, 1, 0).unwrap(), [0, 0, 0, 0]);
    assert_eq!(
        d.get_pixel(0, 0, 2, 0).unwrap(),
        [0, 0, 200, 255],
        "stopped at the edge"
    );
    assert_eq!(
        d.get_pixel(0, 0, 3, 0).unwrap(),
        [200, 0, 0, 255],
        "beyond the edge"
    );
}

#[test]
fn silhouette_center_of_known_shape() {
    let mut d = Document::new("t", 6, 6);
    // Filled 3×3 block from (1,1) to (3,3): bbox-centre is (2,2).
    d.rect(0, 0, 1, 1, 3, 3, [255, 255, 255, 255], true, 1)
        .unwrap();
    let c = d.silhouette_center(None, 0, None).unwrap().unwrap();
    assert_eq!(c, [2.0, 2.0]);
}

#[test]
fn seam_axis_solid_is_seamless_edge_mismatch_is_not() {
    let mut d = Document::new("t", 4, 4);
    d.fill_cel(0, 0, [120, 120, 120, 255]).unwrap();
    // A solid cel tiles seamlessly: far edge == near edge on both axes.
    let (mh, _, _) = seam_axis_img(&d.flatten(0), true, 8);
    let (mv, _, _) = seam_axis_img(&d.flatten(0), false, 8);
    assert_eq!(mh, 0);
    assert_eq!(mv, 0);
    // Recolour the far (right) column so it no longer matches x=0.
    d.line(0, 0, 3, 0, 3, 3, [10, 10, 10, 255], 1).unwrap();
    let (mh2, max_delta, _) = seam_axis_img(&d.flatten(0), true, 8);
    assert!(mh2 > 0, "edge mismatch should be detected");
    assert!(max_delta > 8, "delta should exceed threshold");
}

// -- hardening regression tests (the review pass) -----------------------------

#[test]
fn huge_coordinates_cannot_wedge_the_drawing_primitives() {
    let mut d = Document::new("t", 8, 8);
    // Each of these used to loop over the raw input span (billions of steps).
    d.rect(0, 0, 0, 0, i32::MAX, i32::MAX, [9, 9, 9, 255], true, 1)
        .unwrap();
    assert_eq!(d.get_pixel(0, 0, 7, 7).unwrap(), [9, 9, 9, 255]);
    d.ellipse(0, 0, 4, 4, i32::MAX, i32::MAX, [1, 1, 1, 255], true)
        .unwrap();
    assert_eq!(d.get_pixel(0, 0, 4, 4).unwrap(), [1, 1, 1, 255]);
    d.line(0, 0, -2_000_000_000, 0, 2_000_000_000, 7, [5, 5, 5, 255], 1)
        .unwrap();
    // A horizontal-ish line across the whole canvas still lands.
    assert_eq!(d.get_pixel(0, 0, 4, 3).unwrap()[3], 255);
    // Fully off-canvas line: clipped away, no hang, no pixels.
    let mut d2 = Document::new("t", 8, 8);
    d2.line(
        0,
        0,
        i32::MAX - 10,
        i32::MAX - 10,
        i32::MAX,
        i32::MAX,
        [1, 1, 1, 255],
        1,
    )
    .unwrap();
    assert_eq!(
        d2.flatten(0)
            .pixels()
            .filter(|pixel| pixel.0[3] > 0)
            .count(),
        0
    );
    // brush/size clamps: an absurd brush size covers the canvas, it doesn't loop.
    d2.pencil(0, 0, &[(4, 4)], [7, 7, 7, 255], i32::MAX)
        .unwrap();
    assert_eq!(
        d2.flatten(0)
            .pixels()
            .filter(|pixel| pixel.0[3] > 0)
            .count(),
        64
    );
}

#[test]
fn fx_parameters_are_clamped_to_sane_bounds() {
    let mut d = Document::new("t", 8, 8);
    d.rect(0, 0, 0, 0, 7, 7, [200, 30, 30, 255], true, 1)
        .unwrap();
    // These used to run O(param) loops straight from caller input.
    d.bevel(0, 0, [255, 255, 255, 128], [0, 0, 0, 128], i32::MAX)
        .unwrap();
    d.noise(
        0,
        0,
        "cloud",
        0,
        0,
        7,
        7,
        4.0,
        u32::MAX,
        1,
        vec![(0.0, [0, 0, 0, 255]), (1.0, [255, 255, 255, 255])],
        false,
    )
    .unwrap();
    d.blur(0, 0, i32::MAX, None).unwrap();
    d.scatter(0, 0, 0, 0, 7, 7, &[[1, 2, 3, 255]], 1.0, 42, i32::MAX)
        .unwrap();
}

#[test]
fn bevel_applies_its_color_alpha_once() {
    let mut d = Document::new("t", 5, 5);
    d.fill_cel(0, 0, [0, 0, 0, 255]).unwrap();
    d.bevel(0, 0, [255, 255, 255, 128], [0, 0, 0, 128], 1)
        .unwrap();
    // Top-centre is a light-only edge. Source alpha 128 over opaque black is
    // half white; passing that alpha as a second opacity used to yield ~64.
    assert_eq!(d.get_pixel(0, 0, 2, 0).unwrap(), [128, 128, 128, 255]);
}

#[test]
fn operation_wrapper_scalars_reject_out_of_range_values() {
    // 300 as u8 == 44: truncation used to silently apply a wrong opacity.
    let e = validate_op(&json!({"op": "rect", "x0": 0, "y0": 0, "x1": 1, "y1": 1,
        "color": [1, 2, 3], "opacity": 300}))
    .unwrap_err();
    assert!(e.contains("opacity"), "got: {e}");
    let e = validate_op(&json!({"op": "drop_shadow", "color": [1, 2, 3], "shadow_opacity": 999}))
        .unwrap_err();
    assert!(e.contains("shadow_opacity"), "got: {e}");
    for bad in [
        json!({"op": "clear_cel", "blend_mode": "source-over"}),
        json!({"op": "clear_cel", "blend_mode": 1}),
        json!({"op": "clear_cel", "erase": "true"}),
    ] {
        assert!(validate_op(&bad).is_err(), "accepted {bad}");
    }
    // And the good path still passes.
    assert!(
        validate_op(&json!({"op": "drop_shadow", "color": [1, 2, 3], "shadow_opacity": 255}))
            .is_ok()
    );
}

#[test]
fn public_apply_op_enforces_strict_value_types_and_ranges() {
    let mut d = Document::new("t", 4, 4);
    for bad in [
        json!({"op": "rect", "x0": "0", "y0": 0, "x1": 1, "y1": 1, "color": [1, 2, 3]}),
        json!({"op": "line", "x0": i64::MAX, "y0": 0, "x1": 1, "y1": 1, "color": [1, 2, 3]}),
        json!({"op": "scale", "w": -1, "h": 4}),
        json!({"op": "pencil", "points": [[0]], "color": [1, 2, 3]}),
        json!({"op": "gradient", "stops": [{"pos": 0.0, "color": "#000"}]}),
        json!({"op": "flip", "horizontal": 1}),
    ] {
        assert!(d.apply_op(0, 0, &bad).is_err(), "accepted {bad}");
    }
    assert!(
        d.cel_keys().is_empty(),
        "rejected operations must not paint"
    );
}

#[test]
fn save_writes_only_dirtied_cels_and_sweeps_stale_files() {
    let dir = std::env::temp_dir().join(format!("atelier-dirty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let modified = |p: &std::path::Path| std::fs::metadata(p).unwrap().modified().unwrap();
    let mut d = Document::new("t", 4, 4);
    d.add_frames(100, None, 1).unwrap();
    d.rect(0, 0, 0, 0, 1, 1, [1, 1, 1, 255], true, 1).unwrap();
    d.rect(0, 1, 0, 0, 1, 1, [2, 2, 2, 255], true, 1).unwrap();
    d.save(&dir).unwrap();
    let f0 = dir.join("cels/L0_F0.png");
    let f1 = dir.join("cels/L0_F1.png");
    let m0 = modified(&f0);
    let m1 = modified(&f1);
    std::thread::sleep(std::time::Duration::from_millis(20));
    // Edit ONLY frame 0 and re-save: frame 1's file must not be rewritten.
    d.rect(0, 0, 2, 2, 3, 3, [3, 3, 3, 255], true, 1).unwrap();
    d.save(&dir).unwrap();
    assert!(modified(&f0) > m0, "dirtied cel should be rewritten");
    assert_eq!(modified(&f1), m1, "untouched cel must not be re-encoded");
    // Deleting frame 1 must sweep its file (and keep frame 0's).
    d.frame_ops(FrameAction::Delete, 1, None, None).unwrap();
    d.save(&dir).unwrap();
    assert!(!f1.exists(), "stale cel file should be swept");
    assert!(f0.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_load_round_trip_still_recovers_every_cel() {
    // The dirty-set must never lose an edit: draw on both frames, reload.
    let dir = std::env::temp_dir().join(format!("atelier-dirty-rt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut d = Document::new("t", 4, 4);
    d.add_frames(100, Some(0), 1).unwrap();
    d.rect(0, 0, 0, 0, 1, 1, [10, 0, 0, 255], true, 1).unwrap();
    d.rect(0, 1, 2, 2, 3, 3, [0, 0, 10, 255], true, 1).unwrap();
    d.save(&dir).unwrap();
    let back = Document::load(&dir).unwrap();
    assert_eq!(back.get_pixel(0, 0, 0, 0).unwrap(), [10, 0, 0, 255]);
    assert_eq!(back.get_pixel(0, 1, 3, 3).unwrap(), [0, 0, 10, 255]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn structural_ops_keep_cel_and_tag_invariants() {
    // Deterministic mini-fuzzer: random layer/frame lifecycle ops (seeded by
    // raster::hash2, no new deps), asserting the meta↔cel lock-step after
    // EVERY step — the invariant the remap choke points exist to keep.
    for seed in 0..40u64 {
        let mut d = Document::new("t", 4, 4);
        for step in 0..120i32 {
            let h = crate::raster::hash2(step, seed as i32, seed);
            let layers = d.meta().layers.len();
            let frames = d.meta().frames.len();
            match h % 8 {
                0 => {
                    let _ = d.insert_layer(
                        (h >> 8) as usize % (layers + 1),
                        None,
                        255,
                        raster::Blend::Normal,
                    );
                }
                1 => {
                    let _ = d.delete_layer((h >> 8) as usize % (layers + 1));
                }
                2 => {
                    let _ = d.move_layer((h >> 8) as usize % layers, (h >> 16) as usize % layers);
                }
                3 => {
                    let _ = d.duplicate_layer((h >> 8) as usize % layers);
                }
                4 => {
                    let _ = d.frame_ops(
                        FrameAction::Insert,
                        (h >> 8) as usize % (frames + 1),
                        None,
                        None,
                    );
                }
                5 => {
                    let _ = d.frame_ops(
                        FrameAction::Delete,
                        (h >> 8) as usize % (frames + 1),
                        None,
                        None,
                    );
                }
                6 => {
                    let _ = d.frame_ops(
                        FrameAction::Move,
                        (h >> 8) as usize % frames,
                        Some((h >> 16) as usize % frames),
                        None,
                    );
                }
                _ => {
                    let _ = d.add_tag("t", 0, frames - 1, TagDirection::Forward);
                    d.rect(
                        0,
                        0,
                        (h >> 8) as i32 % 4,
                        (h >> 16) as i32 % 4,
                        (h >> 8) as i32 % 4,
                        (h >> 16) as i32 % 4,
                        [1, 2, 3, 255],
                        true,
                        1,
                    )
                    .unwrap();
                }
            }
            // The lock-step invariant, after every single op.
            for (l, f) in d.cel_keys() {
                assert!(
                    l < d.meta().layers.len() && f < d.meta().frames.len(),
                    "seed {seed} step {step}: cel ({l},{f}) escaped the structure"
                );
            }
            for t in &d.meta().tags {
                assert!(
                    t.from <= t.to && t.to < d.meta().frames.len(),
                    "seed {seed} step {step}: tag {:?} out of bounds",
                    t.name
                );
            }
        }
        // And the whole history flattens + round-trips without a panic.
        for f in 0..d.meta().frames.len() {
            let _ = d.flatten(f);
        }
        let dir = std::env::temp_dir().join(format!("atelier-fuzz-{seed}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        d.save(&dir).unwrap();
        let back = Document::load(&dir).unwrap();
        assert_eq!(
            back.meta().layers.len(),
            d.meta().layers.len(),
            "seed {seed}: layer count lost in round-trip"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn sheet_sidecar_collisions_and_blocked_destinations_preserve_both_outputs() {
    let dir = std::env::temp_dir().join(format!("atelier-sidecar-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let d = Document::new("pair", 1, 1);
    for standard in [false, true] {
        let export = |path: &std::path::Path| {
            if standard {
                d.export_sheet_std_with_color_mode(path, 1, PngColorMode::Rgba)
            } else {
                d.export_sheet_with_color_mode(path, 1, PngColorMode::Rgba)
            }
        };
        for name in ["sprite.json", "sprite.JSON"] {
            let path = dir.join(name);
            std::fs::write(&path, "keep").unwrap();
            assert!(export(&path).unwrap_err().contains("sidecar"));
            assert_eq!(std::fs::read(&path).unwrap(), b"keep");
            std::fs::remove_file(path).unwrap();
        }
        let png = dir.join("sprite.png");
        let json = png.with_extension("json");
        std::fs::write(&png, "previous PNG").unwrap();
        std::fs::create_dir(&json).unwrap();
        assert!(export(&png).is_err());
        assert_eq!(std::fs::read(&png).unwrap(), b"previous PNG");
        assert!(json.is_dir());
        std::fs::remove_dir(&json).unwrap();
        std::fs::hard_link(&png, &json).unwrap();
        assert!(export(&png).is_err());
        assert_eq!(std::fs::read(&json).unwrap(), b"previous PNG");
        std::fs::remove_file(&json).unwrap();
        std::fs::remove_file(&png).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn concurrent_sheet_exports_publish_matching_image_and_metadata() {
    let dir = std::env::temp_dir().join(format!("atelier-sheet-race-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let png = dir.join("sprite.png");
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|threads| {
        for width in 1..=8 {
            let (png, start) = (&png, &start);
            threads.spawn(move || {
                let d = Document::new("race", width, 2);
                start.wait();
                d.export_sheet_with_color_mode(png, 1, PngColorMode::Rgba)
                    .unwrap();
            });
        }
    });
    let metadata: Value =
        serde_json::from_slice(&std::fs::read(png.with_extension("json")).unwrap()).unwrap();
    assert_eq!(metadata["frame_w"], image::image_dimensions(png).unwrap().0);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn point_and_bezier_operation_caps_reject_dos_payloads() {
    let over_curve: Vec<Value> = (0..=MAX_BEZIER_POINTS)
        .map(|i| json!([i as f32, (i % 5) as f32]))
        .collect();
    let err = validate_op(&json!({
        "op": "curve",
        "points": over_curve,
        "color": [255, 255, 255, 255],
    }))
    .unwrap_err();
    assert!(err.contains("at most"), "got: {err}");

    let over_poly: Vec<Value> = (0..=MAX_OPERATION_POINTS)
        .map(|i| json!([i as i32, 0]))
        .collect();
    let err = validate_op(&json!({
        "op": "polyline",
        "points": over_poly,
        "color": [255, 255, 255, 255],
    }))
    .unwrap_err();
    assert!(err.contains("at most"), "got: {err}");

    // Direct Rust `flatten_bezier` calls remain bounded even past `MAX_BEZIER_POINTS`.
    let big: Vec<(f32, f32)> = (0..256)
        .map(|i| (i as f32, if i % 2 == 0 { 0.0 } else { 32.0 }))
        .collect();
    let flat = crate::raster::flatten_bezier(&big, 0.25);
    assert_eq!(flat.first().copied(), Some((0.0, 0.0)));
    assert_eq!(flat.last().copied(), Some((255.0, 32.0)));
}

#[test]
fn extreme_i32_coordinates_clip_cleanly_without_overflow_panics() {
    let mut doc = Document::new("overflow-guard", 8, 8);
    doc.apply_op(
        0,
        0,
        &json!({"op": "pencil", "points": [[2, 2]], "color": [255, 0, 0, 255]}),
    )
    .unwrap();
    doc.drop_shadow(0, 0, i32::MAX, i32::MIN, [0, 0, 0, 255], 128, 1)
        .unwrap();
    let mut legend = std::collections::HashMap::new();
    legend.insert('#', [0, 255, 0, 255]);
    let (painted, clipped) = doc
        .paint_grid(0, 0, i32::MAX, i32::MAX, &legend, &["##".to_string()], true)
        .unwrap();
    assert_eq!((painted, clipped), (0, 2));
    doc.text(
        0,
        0,
        i32::MAX - 1,
        i32::MAX - 1,
        "HI",
        [255, 255, 255, 255],
        4,
    )
    .unwrap();
    let tip = RgbaImage::from_pixel(4, 4, Rgba([255, 255, 0, 255]));
    let stamped = doc
        .stamp_tip(0, 0, &[(i32::MAX, i32::MIN), (-10_000, 10_000)], &tip, None)
        .unwrap();
    assert_eq!(stamped, 0);
}

#[test]
fn property_random_extreme_draw_fx_and_region_ops_never_panic_or_corrupt_dimensions() {
    let mut doc = Document::new("prop-clip", 16, 12);
    doc.add_layer(Some("fg".into()), 220, crate::raster::Blend::Normal)
        .unwrap();
    doc.add_frames(100, None, 1).unwrap();

    let pick_coord = |seed: i32, salt: i32| -> i32 {
        let h = crate::raster::hash2(seed, salt, 0xA7E1_1E20);
        match h % 12 {
            0 => i32::MIN,
            1 => i32::MIN + 1,
            2 => i32::MAX,
            3 => i32::MAX - 1,
            4 => -100_000 + ((h >> 8) as i32 % 500),
            5 => 100_000 - ((h >> 8) as i32 % 500),
            _ => ((h >> 4) % 48) as i32 - 16,
        }
    };

    for step in 0..600_i32 {
        let layer = (crate::raster::hash2(step, 1, 7) as usize) % 2;
        let frame = (crate::raster::hash2(step, 2, 7) as usize) % 2;
        let x0 = pick_coord(step, 10);
        let y0 = pick_coord(step, 11);
        let x1 = pick_coord(step, 12);
        let y1 = pick_coord(step, 13);
        let color = [
            (crate::raster::hash2(step, 20, 9) & 0xFF) as u8,
            (crate::raster::hash2(step, 21, 9) & 0xFF) as u8,
            (crate::raster::hash2(step, 22, 9) & 0xFF) as u8,
            255,
        ];

        match step % 10 {
            0 => {
                let _ = doc.apply_op(
                    layer,
                    frame,
                    &json!({"op":"line","x0":x0,"y0":y0,"x1":x1,"y1":y1,"color":color,"size":(step % 4) + 1}),
                );
            }
            1 => {
                let _ = doc.apply_op(
                    layer,
                    frame,
                    &json!({"op":"rect","x0":x0,"y0":y0,"x1":x1,"y1":y1,"color":color,"fill":step % 2 == 0}),
                );
            }
            2 => {
                let _ = doc.apply_op(
                    layer,
                    frame,
                    &json!({"op":"ellipse","cx":x0,"cy":y0,"rx":(step % 20) - 2,"ry":(step % 15) - 2,"color":color,"fill":step % 3 == 0}),
                );
            }
            3 => {
                let x2 = pick_coord(step, 14);
                let y2 = pick_coord(step, 15);
                let _ = doc.apply_op(
                    layer,
                    frame,
                    &json!({"op":"polygon","points":[[x0,y0],[x1,y1],[x2,y2]],"color":color}),
                );
            }
            4 => {
                let xm = pick_coord(step, 16);
                let ym = pick_coord(step, 17);
                let _ = doc.apply_op(
                    layer,
                    frame,
                    &json!({"op":"curve","points":[[x0,y0],[xm,ym],[x1,y1]],"color":color,"width":2,"aa":false}),
                );
            }
            5 => {
                let mut legend = std::collections::HashMap::new();
                legend.insert('k', color);
                let rows = vec!["k.k".to_string(), ".k.".to_string()];
                let _ = doc.paint_grid(layer, frame, x0, y0, &legend, &rows, step % 2 == 0);
            }
            6 => {
                let _ = doc.clear_region(layer, frame, x0, y0, x1, y1);
            }
            7 => {
                let dx = pick_coord(step, 18);
                let dy = pick_coord(step, 19);
                let _ = doc.move_region(layer, frame, x0, y0, x1, y1, dx, dy);
            }
            8 => {
                let _ = doc.drop_shadow(layer, frame, x0, y0, color, 160, (step % 3) - 1);
            }
            _ => {
                let _ = doc.apply_op(layer, frame, &json!({"op":"shift","dx":x0,"dy":y0}));
            }
        }

        for l in 0..2 {
            for f in 0..2 {
                let cel = doc.cel_image(l, f).unwrap();
                assert_eq!((cel.width(), cel.height()), (16, 12));
            }
        }
    }

    let rendered = doc.flatten(0);
    assert_eq!((rendered.width(), rendered.height()), (16, 12));
}

#[test]
fn property_colour_space_and_rescale_round_trips_preserve_invariants() {
    // 1. sRGB <-> OKLab and sRGB <-> HSL round-trip within <= 1 LSB across 1,024 colours.
    for i in 0..1024_i32 {
        let rgb = match i {
            0 => [0, 0, 0],
            1 => [255, 255, 255],
            2 => [255, 0, 0],
            3 => [0, 255, 0],
            4 => [0, 0, 255],
            5..=20 => {
                let g = ((i - 5) * 17) as u8;
                [g, g, g]
            }
            _ => [
                (crate::raster::hash2(i, 1, 99) & 0xFF) as u8,
                (crate::raster::hash2(i, 2, 99) & 0xFF) as u8,
                (crate::raster::hash2(i, 3, 99) & 0xFF) as u8,
            ],
        };
        let lab = crate::raster::srgb_to_oklab([rgb[0], rgb[1], rgb[2], 255]);
        let back_oklab = crate::raster::oklab_to_srgb(lab);
        for c in 0..3 {
            let diff = (i16::from(rgb[c]) - i16::from(back_oklab[c])).abs();
            assert!(
                diff <= 1,
                "OKLab drift > 1 LSB for {rgb:?} -> {back_oklab:?}"
            );
        }

        let (h, s, l) = crate::raster::rgb_to_hsl(rgb[0], rgb[1], rgb[2]);
        let back_hsl = crate::raster::hsl_to_rgb(h, s, l);
        for c in 0..3 {
            let diff = (i16::from(rgb[c]) - i16::from(back_hsl[c])).abs();
            assert!(diff <= 1, "HSL drift > 1 LSB for {rgb:?} -> {back_hsl:?}");
        }
    }

    // 2. Multi-layer, multi-frame rescale `UpNearest` -> `DownMajority` / `DownNearest` is exact identity.
    let build_sample = |factor: u32| {
        let mut doc = Document::new("rescale-id", 7, 5);
        doc.add_layer(Some("top".into()), 255, crate::raster::Blend::Normal)
            .unwrap();
        doc.add_frames(80, None, 1).unwrap();
        for layer in 0..2 {
            for frame in 0..2 {
                for y in 0..5_i32 {
                    for x in 0..7_i32 {
                        let h = crate::raster::hash2(
                            x + layer as i32 * 11,
                            y + frame as i32 * 13,
                            u64::from(factor),
                        );
                        if h & 3 != 0 {
                            let rgba = [
                                (h & 0xFF) as u8,
                                ((h >> 8) & 0xFF) as u8,
                                ((h >> 16) & 0xFF) as u8,
                                255,
                            ];
                            let _ = doc.apply_op(
                                layer,
                                frame,
                                &json!({"op":"pencil","points":[[x,y]],"color":rgba}),
                            );
                        }
                    }
                }
            }
        }
        doc
    };

    for factor in [2_u32, 3, 4, 8] {
        let original = build_sample(factor);
        for down_mode in [Rescale::DownMajority, Rescale::DownNearest] {
            let mut round = build_sample(factor);
            round.rescale(Rescale::UpNearest, factor).unwrap();
            assert_eq!((round.meta().w, round.meta().h), (7 * factor, 5 * factor));
            round.rescale(down_mode, factor).unwrap();
            assert_eq!((round.meta().w, round.meta().h), (7, 5));
            for frame in 0..2 {
                assert_eq!(
                    round.flatten(frame),
                    original.flatten(frame),
                    "factor={factor}, down_mode={down_mode:?}"
                );
            }
        }
    }
}

#[test]
fn palette_indices_alpha_lock_copy_layers_even_symmetry_and_group_fx_work_together() {
    let mut doc = Document::new("craft", 16, 16);
    doc.set_palette(vec![
        [16, 18, 28, 255],    // 0: outline ink
        [60, 120, 210, 255],  // 1: torso blue
        [140, 210, 255, 255], // 2: highlight sky
        [240, 180, 70, 255],  // 3: arm gold
    ])
    .unwrap();
    let arm_layer = doc
        .add_layer(Some("arm".into()), 255, crate::raster::Blend::Normal)
        .unwrap();
    let outline_layer = doc
        .add_layer(Some("outline".into()), 255, crate::raster::Blend::Normal)
        .unwrap();

    // 1. Palette index `1` on `rect` + even-canvas `symmetry center=true` (`0 <-> 15`, `7 <-> 8`).
    doc.apply_op(
        0,
        0,
        &json!({"op":"rect","x0":4,"y0":4,"x1":7,"y1":11,"color":1,"fill":true}),
    )
    .unwrap();
    doc.apply_op(0, 0, &json!({"op":"symmetry","center":true}))
        .unwrap();
    assert_eq!(doc.get_pixel(0, 0, 11, 6).unwrap(), [60, 120, 210, 255]);
    assert_eq!(doc.get_pixel(0, 0, 12, 6).unwrap(), [0, 0, 0, 0]);

    // Out-of-range palette index errors loudly.
    assert!(
        doc.apply_op(0, 0, &json!({"op":"pencil","points":[[0,0]],"color":9}))
            .is_err()
    );

    // 2. `clip_to_opaque: true` keeps a wide highlight stroke strictly inside torso silhouette.
    doc.apply_op(
        0,
        0,
        &json!({"op":"rect","x0":0,"y0":4,"x1":15,"y1":5,"color":2,"fill":true,"clip_to_opaque":true}),
    )
    .unwrap();
    assert_eq!(doc.get_pixel(0, 0, 2, 4).unwrap(), [0, 0, 0, 0]);
    assert_eq!(doc.get_pixel(0, 0, 5, 4).unwrap(), [140, 210, 255, 255]);

    // 3. `stroke` defaults to `aa=false` when palette is locked (binary alpha 0/255 only).
    doc.apply_op(
        arm_layer,
        0,
        &json!({"op":"stroke","points":[[10,6],[13,9]],"color":3,"width":2.0}),
    )
    .unwrap();
    for px in doc.cel_image(arm_layer, 0).unwrap().pixels() {
        assert!(
            px.0[3] == 0 || px.0[3] == 255,
            "locked-palette stroke emitted partial alpha: {:?}",
            px.0
        );
    }

    // 4. Cross-layer `source_layers: [0, 1]` outlines the union on `outline_layer`
    //    WITHOUT drawing an internal seam over `torso` (`layer 0`)!
    doc.apply_op(
        outline_layer,
        0,
        &json!({"op":"outline","color":0,"source_layers":[0, arm_layer]}),
    )
    .unwrap();
    assert_eq!(
        doc.get_pixel(outline_layer, 0, 10, 6).unwrap(),
        [0, 0, 0, 0],
        "overlap between arm and torso must not receive an internal seam pixel"
    );
    assert_eq!(
        doc.get_pixel(outline_layer, 0, 3, 6).unwrap(),
        [16, 18, 28, 255],
        "exterior silhouette receives 1px outline"
    );

    // 5. Selective `copy_layers: [0]` copies static torso into frames 1..=3 while leaving arm & outline empty.
    doc.add_frames_filtered(100, Some(0), Some(&[0]), 3)
        .unwrap();
    assert_eq!(doc.meta().frames.len(), 4);
    for f in 1..=3 {
        assert_eq!(doc.get_pixel(0, f, 5, 6).unwrap(), [60, 120, 210, 255]);
        assert_eq!(doc.get_pixel(arm_layer, f, 10, 6).unwrap(), [0, 0, 0, 0]);
        assert_eq!(doc.get_pixel(outline_layer, f, 3, 6).unwrap(), [0, 0, 0, 0]);
    }
}

#[test]
fn fixed_point_rotsprite_particles_and_verlet_preserve_palette_binary_alpha_and_periodicity() {
    let palette = vec![
        [20, 16, 28, 255],
        [180, 60, 40, 255],
        [245, 140, 45, 255],
        [255, 230, 110, 255],
    ];
    let mut doc = Document::new("motion", 24, 24);
    doc.set_palette(palette.clone()).unwrap();
    let flame_layer = doc
        .add_layer(Some("flame".into()), 255, crate::raster::Blend::Normal)
        .unwrap();
    let tail_layer = doc
        .add_layer(Some("tail".into()), 255, crate::raster::Blend::Normal)
        .unwrap();

    // Draw an 8x8 ball on layer 0, frame 0, then duplicate empty timeline out to 8 frames.
    doc.apply_op(
        0,
        0,
        &json!({"op":"ellipse","cx":12,"cy":12,"rx":4,"ry":4,"color":1,"fill":true}),
    )
    .unwrap();
    let rest_area = doc
        .cel_image(0, 0)
        .unwrap()
        .pixels()
        .filter(|p| p.0[3] > 0)
        .count();
    doc.add_frames(80, None, 7).unwrap();

    // 1. `rotsprite` from `source_frame: 0` with squash/stretch and arbitrary angles stays 100% on-palette.
    for f in 1..8 {
        let angle = (f as f64) * 33.5;
        let squash = if f % 2 == 0 { -0.25 } else { 0.25 };
        doc.apply_op(
            0,
            f,
            &json!({
                "op": "rotsprite",
                "source_frame": 0,
                "angle_deg": angle,
                "squash": squash,
                "pivot_x": 12.0,
                "pivot_y": 12.0
            }),
        )
        .unwrap();
        let img = doc.cel_image(0, f).unwrap();
        let area = img.pixels().filter(|p| p.0[3] > 0).count();
        let ratio = (area as f64) / (rest_area as f64);
        assert!(
            (0.80..=1.25).contains(&ratio),
            "area-conserving squash drifted at frame {f}: {area} vs {rest_area}"
        );
        for px in img.pixels() {
            assert!(
                px.0[3] == 0 || palette.contains(&px.0),
                "off-palette pixel: {:?}",
                px.0
            );
        }
    }

    // 2. Periodic `particles` across `period = 8`: every pixel is 255-alpha on-palette, and
    //    evaluating at frame 8 (`period`) matches frame 0 pixel-for-pixel!
    doc.add_frames(80, None, 1).unwrap(); // frame 8 == 1 full period past frame 0
    for f in 0..=8 {
        doc.apply_op(
            flame_layer,
            f,
            &json!({
                "op": "particles",
                "kind": "flame",
                "x": 12,
                "y": 19,
                "colors": [3, 2, 1],
                "count": 5,
                "life": 6,
                "period": 8,
                "periodic": true,
                "seed": 42
            }),
        )
        .unwrap();
        for px in doc.cel_image(flame_layer, f).unwrap().pixels() {
            assert!(px.0[3] == 0 || (px.0[3] == 255 && palette.contains(&px.0)));
        }
    }
    assert_eq!(
        doc.cel_image(flame_layer, 0).unwrap(),
        doc.cel_image(flame_layer, 8).unwrap(),
        "periodic particle emitter must wrap seamlessly from frame P-1 to frame 0"
    );

    // 3. `verlet` chain wraps seamlessly at `period = 8` too.
    for f in [0_usize, 3, 8] {
        doc.apply_op(
            tail_layer,
            f,
            &json!({
                "op": "verlet",
                "x": 10,
                "y": 10,
                "color": 2,
                "nodes": 5,
                "seg_len": 2,
                "wind": 1.4,
                "anchor_amp_x": 2.0,
                "period": 8
            }),
        )
        .unwrap();
    }
    assert_ne!(
        doc.cel_image(tail_layer, 0).unwrap(),
        doc.cel_image(tail_layer, 3).unwrap(),
        "verlet chain must animate across the cycle"
    );
    assert_eq!(
        doc.cel_image(tail_layer, 0).unwrap(),
        doc.cel_image(tail_layer, 8).unwrap(),
        "verlet chain must return to exact limit-cycle state at frame P"
    );
}

#[test]
fn export_aseprite_and_godot_tres_write_spec_compliant_linked_cels_and_sprite_frames() {
    let tmp = std::env::temp_dir().join(format!("atelier-ase-godot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut doc = Document::new("hero", 16, 16);
    doc.set_palette(vec![
        [24, 20, 37, 255],
        [90, 57, 33, 255],
        [255, 186, 8, 255],
    ])
    .unwrap();
    doc.rename_layer(0, "ground".into()).unwrap();
    let spark = doc
        .add_layer(Some("spark".into()), 255, raster::Blend::Normal)
        .unwrap();
    doc.apply_op(
        0,
        0,
        &json!({"op": "rect", "x0": 0, "y0": 12, "x1": 15, "y1": 15, "color": 1, "fill": true}),
    )
    .unwrap();
    doc.add_frames_filtered(80, Some(0), Some(&[0]), 2).unwrap();
    for f in 0..3 {
        doc.apply_op(
            spark,
            f,
            &json!({"op": "pencil", "points": [[4 + f as i32 * 3, 6]], "color": 2}),
        )
        .unwrap();
    }
    doc.add_tag("hop", 0, 2, super::TagDirection::Pingpong)
        .unwrap();

    // 1. Native `.aseprite` export with Linked-Cel deduplication on layer 0 frames 1..=2
    let ase_path = tmp.join("hero.aseprite");
    let ase_meta = doc.export_aseprite(&ase_path).unwrap();
    assert_eq!(ase_meta["format"], "aseprite");
    assert_eq!(ase_meta["layers"], 2);
    assert_eq!(ase_meta["frames"], 3);
    assert_eq!(ase_meta["linked_cels"], 2);
    let raw = std::fs::read(&ase_path).unwrap();
    assert!(raw.len() > 128);
    assert_eq!(u16::from_le_bytes([raw[4], raw[5]]), 0xA5E0);
    assert_eq!(u16::from_le_bytes([raw[6], raw[7]]), 3);
    assert_eq!(u16::from_le_bytes([raw[8], raw[9]]), 16);
    assert_eq!(u16::from_le_bytes([raw[10], raw[11]]), 16);
    assert_eq!(u16::from_le_bytes([raw[12], raw[13]]), 32);

    // 2. Godot 4 `SpriteFrames` (`.tres`) spritesheet export
    let sheet_png = tmp.join("hero.png");
    let gd_meta = doc
        .export_sheet_godot_with_color_mode(&sheet_png, 2, super::PngColorMode::Rgba)
        .unwrap();
    assert_eq!(gd_meta["meta_format"], "godot");
    assert!(sheet_png.is_file());
    let tres_path = tmp.join("hero.tres");
    let tres = std::fs::read_to_string(&tres_path).unwrap();
    assert!(tres.contains("[gd_resource type=\"SpriteFrames\" load_steps=4 format=3]"));
    assert!(tres.contains("path=\"hero.png\""));
    assert!(tres.contains("Rect2(32, 0, 32, 32)"));
    assert!(tres.contains("&\"hop\""));
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn game_data_moves_and_rescales_with_frames() {
    let mut doc = Document::new("courier", 8, 8);
    let game: FrameGame = serde_json::from_value(serde_json::json!({
        "pivot":[4,7],"sockets":{"hand":[6,4]},"boxes":{"body":[-1,1,1,6]},"events":["step"]
    }))
    .unwrap();
    doc.set_frame_game(0, game.clone()).unwrap();
    doc.frame_ops(FrameAction::Duplicate, 0, None, None)
        .unwrap();
    doc.set_frame_game(0, FrameGame::default()).unwrap();
    doc.frame_ops(FrameAction::Move, 1, Some(0), None).unwrap();
    assert_eq!(doc.meta().frames[0].game.as_deref(), Some(&game));
    assert!(doc.meta().frames[1].game.is_none());
    doc.rescale(Rescale::UpNearest, 2).unwrap();
    assert_eq!(
        doc.meta().frames[0].game.as_ref().unwrap().sockets["hand"],
        [12, 8]
    );
    doc.rescale(Rescale::DownNearest, 4).unwrap();
    let scaled = doc.meta().frames[0].game.as_ref().unwrap();
    assert_eq!(scaled.pivot, Some([2, 3]));
    assert_eq!(scaled.boxes["body"], [-1, 0, 1, 4]);
    assert_eq!(scaled.events, ["step"]);
}
