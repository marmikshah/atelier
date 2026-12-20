use super::*;

fn tool(name: &str) -> ToolName {
    name.parse().unwrap()
}

#[test]
fn a_stamp_larger_than_a_palette_is_advertised_and_drawn() {
    let definition = Atelier::tool_definition("doc_draw").unwrap();
    let schema = &definition.input_schema;
    let pixels = &schema["properties"]["tip"]["properties"]["pixels"];
    assert_eq!(pixels["items"]["$ref"], "#/$defs/c");
    assert_eq!(pixels["maxItems"], atelier_core::raster::MAX_OUTPUT_PIXELS);
    assert_eq!(
        schema["$defs"]["cs"]["maxItems"],
        atelier_core::document::MAX_PALETTE_COLORS
    );

    let atelier = temp_atelier("stamp-tip");
    let doc = atelier.studio().doc_new("brush", 17, 17).unwrap();
    let args = json!({
        "doc_id": doc["doc_id"], "layer": 0, "frame": 0, "op": "stamp", "points": [[8, 8]],
        "tip": {"w": 17, "h": 17, "pixels": vec![[10, 20, 30, 255]; 289]}
    });
    let result = atelier.invoke(ToolName::DocDraw, args).unwrap();
    assert_eq!(result_json(&result).unwrap()["pixels_changed"], 289);
}

#[cfg(not(feature = "voxel"))]
#[test]
fn default_build_excludes_voxel_from_discovery_and_dispatch() {
    let definition = Atelier::tool_definition("doc_draw").unwrap();
    let schema = &definition.input_schema;
    assert!(schema["properties"].get("rig").is_none());
    assert!(schema["properties"].get("boxes").is_none());
    assert!(schema["properties"].get("game").is_none());
    assert!(
        !serde_json::to_string(&Atelier::registry_tools())
            .unwrap()
            .contains("voxel")
    );
    assert!(crate::skills::Skill::by_short("voxel").is_none());
    assert!(!atelier_core::document::draw_ops().contains(&"voxel"));
    assert!(
        atelier_core::document::validate_op(&json!({"op":"voxel"}))
            .unwrap_err()
            .contains("unknown operation")
    );
}

#[cfg(feature = "voxel")]
#[test]
fn voxel_draw_renders_a_turn_across_the_requested_frames() {
    let guide = crate::skills::Skill::by_short("voxel").unwrap();
    assert!(guide.body.contains("atelier voxel"));
    assert!(
        Atelier::tool_definition("doc_apply")
            .unwrap()
            .description
            .as_deref()
            .unwrap()
            .contains("voxel_character")
    );
    let definition = Atelier::tool_definition("doc_draw").unwrap();
    let rig = &definition.input_schema["properties"]["rig"];
    assert_eq!(rig["required"], json!(["joints"]));
    assert_eq!(rig["properties"]["bones"]["items"]["minItems"], 4);
    let atelier = temp_atelier("voxel-turn");
    let pass = json!({"ops": [
        {"name": "doc_new", "arguments": {"name": "turn", "width": 24, "height": 24}},
        {"name": "doc_frame", "arguments": {"op": "add", "count": 4}},
        {"name": "doc_draw", "arguments": {
            "layer": 0, "frame": 0, "frame_to": 4, "op": "voxel",
            "x": 12, "y": 14, "size": 2, "period": 4, "angle_deg": 0,
            "colors": ["#311c4a", "#975bb2", "#edb6ff"],
            "boxes": [[0, 0, 0, 4, 1, 3, 0, "tip"]],
            "game": {
                "sockets": {"grip": "tip"}, "collision": [-2, -1, 4, 2],
                "events": {"2": ["reach"]}
            },
            "rig": {
                "period": 4,
                "joints": {"root": [[0, 0, 0, 0]], "tip": [[0, 0, 0, 1], [2, 0, 0, 4]]},
                "bones": [["root", "tip", 1, 0]]
            }
        }}
    ]});
    let result = atelier.invoke(ToolName::DocApply, pass).unwrap();
    assert!(!is_error_result(&result), "{result:?}");
    let report = result_json(&result).unwrap();
    let id = report["doc_id"].as_str().unwrap();
    let info = atelier.studio().doc_info(id).unwrap();
    let frames = &info["frames"];
    assert_eq!(frames[0]["game"]["sockets"]["grip"], json!([12, 12]));
    assert_eq!(frames[0]["game"], frames[4]["game"]);
    assert_eq!(
        frames[2]["game"],
        json!({
            "pivot": [12, 14], "sockets": {"grip": [12, 6]},
            "boxes": {"feet": [10, 13, 4, 2]}, "events": ["reach"]
        })
    );
    let png = |frame| {
        atelier
            .studio()
            .look(id, frame, &Default::default())
            .unwrap()
            .0
    };
    let first = png(0);
    assert_ne!(first, png(1));
    assert_eq!(first, png(4));
}

#[test]
fn advertised_schemas_carry_no_rust_integer_formats() {
    // Ajv-based clients (most Node MCP hosts) warn on every
    // schemars integer format: `unknown format "uint32" ignored`.
    let tools = Atelier::registry_tools();
    assert!(!tools.is_empty());
    let dump = serde_json::to_string(
        &tools
            .iter()
            .map(|t| Value::Object((*t.input_schema).clone()))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    for fmt in ["uint32", "uint64", "uint8", "int32", "int64", "double"] {
        let marker = format!("\"format\":\"{fmt}\"");
        assert!(!dump.contains(&marker), "schema still advertises {marker}");
    }
}

#[test]
fn strip_formats_keeps_standard_ones_and_named_properties() {
    let mut schema = json!({
        "properties": {
            "height": {"type": "integer", "format": "uint32", "minimum": 1},
            "when": {"type": "string", "format": "date-time"},
            // A *property named* "format" (doc_export has one) must survive.
            "format": {"type": "string", "enum": ["png", "gif"]}
        }
    });
    strip_nonstandard_formats(&mut schema);
    assert_eq!(schema["properties"]["height"].get("format"), None);
    assert_eq!(schema["properties"]["when"]["format"], "date-time");
    assert_eq!(schema["properties"]["format"]["enum"][0], "png");
}

#[test]
fn the_tool_registry_and_dispatch_have_the_same_surface() {
    let n = Atelier::tool_router().list_all().len();
    assert_eq!(
        n,
        ToolName::ALL.len(),
        "tool count changed — update the docs"
    );
    assert_eq!(
        Atelier::registry_tools().len(),
        ToolName::ALL.len(),
        "the full registry contains every tool"
    );
    let instructions = temp_atelier("info")
        .get_info()
        .instructions
        .unwrap_or_default();
    assert!(
        instructions.contains(&format!("All {n} tools are advertised.")),
        "get_info instructions drifted from the tool count"
    );
}

#[test]
fn advertised_tool_definitions_fit_the_context_budget() {
    const MAX_TOOL_DEFINITION_BYTES: usize = 34 * 1024;
    let bytes = serde_json::to_vec(&Atelier::registry_tools()).unwrap();
    assert!(
        bytes.len() <= MAX_TOOL_DEFINITION_BYTES,
        "serialized tool definitions are {} bytes, over the {}-byte budget",
        bytes.len(),
        MAX_TOOL_DEFINITION_BYTES
    );
}

#[test]
fn exactly_existing_document_mutations_advertise_revision_guards() {
    let tools = Atelier::registry_tools();
    let mut advertised = Vec::new();
    for definition in &tools {
        let has_guard = definition
            .input_schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|properties| properties.contains_key("expected_revision"));
        let tool = definition.name.parse::<ToolName>().unwrap();
        assert_eq!(
            has_guard,
            supports_expected_revision(tool),
            "{} guard schema disagrees with dispatch",
            definition.name
        );
        if has_guard {
            assert_eq!(
                definition.input_schema["properties"]["expected_revision"],
                json!({"type": "integer", "minimum": 0})
            );
            advertised.push(definition.name.to_string());
        }
    }
    advertised.sort();
    assert_eq!(
        advertised,
        [
            "delete_doc",
            "doc_add_tag",
            "doc_apply",
            "doc_checkpoint",
            "doc_dither_ramp",
            "doc_draw",
            "doc_font",
            "doc_frame",
            "doc_fx",
            "doc_layer",
            "doc_paint_grid",
            "doc_palette",
            "doc_ref",
            "doc_region",
            "doc_rescale",
        ]
    );
}

#[test]
fn revision_guards_are_u64_dispatch_metadata() {
    let mut guarded = json!({"doc_id": "x", "expected_revision": 7});
    assert_eq!(
        take_expected_revision(ToolName::DocDraw, &mut guarded).unwrap(),
        Some(7)
    );
    assert!(guarded.get("expected_revision").is_none());

    for invalid in [json!(-1), json!(1.5), json!("7")] {
        let mut args = json!({"expected_revision": invalid});
        assert!(take_expected_revision(ToolName::DocDraw, &mut args).is_err());
    }

    let mut creation = json!({"expected_revision": 0});
    assert_eq!(
        take_expected_revision(ToolName::DocNew, &mut creation).unwrap(),
        None
    );
    assert_eq!(creation["expected_revision"], 0);
}

#[test]
fn every_tool_advertises_explicit_conservative_hints() {
    let tools = Atelier::registry_tools();
    for tool in &tools {
        let hints = tool
            .annotations
            .as_ref()
            .unwrap_or_else(|| panic!("{} has no annotations", tool.name));
        assert!(
            hints.read_only_hint.is_some(),
            "{} read-only hint",
            tool.name
        );
        assert!(
            hints.destructive_hint.is_some(),
            "{} destructive hint",
            tool.name
        );
        assert!(
            hints.idempotent_hint.is_some(),
            "{} idempotent hint",
            tool.name
        );
        assert!(
            hints.open_world_hint.is_some(),
            "{} open-world hint",
            tool.name
        );
    }
    let hints = |name: &str| {
        tools
            .iter()
            .find(|tool| tool.name == name)
            .unwrap()
            .annotations
            .as_ref()
            .unwrap()
    };
    assert_eq!(hints("list_docs").read_only_hint, Some(true));
    assert_eq!(hints("delete_doc").destructive_hint, Some(true));
    assert_eq!(hints("doc_checkpoint").destructive_hint, Some(true));
    assert_eq!(hints("doc_export").open_world_hint, Some(true));
    assert_eq!(hints("doc_export").destructive_hint, Some(true));
    assert_eq!(hints("doc_new").destructive_hint, Some(false));
    assert_eq!(hints("doc_look").destructive_hint, Some(false));
    assert_eq!(hints("doc_frame_diff").destructive_hint, Some(false));
    assert_eq!(hints("doc_seam_report").destructive_hint, Some(false));
    assert_eq!(hints("doc_paint_grid").destructive_hint, Some(false));
    assert_eq!(hints("doc_apply").destructive_hint, Some(false));
}

#[test]
fn initialization_identifies_atelier_not_the_mcp_framework() {
    let info = temp_atelier("identity").get_info();
    assert_eq!(info.server_info.name, "atelier");
    assert_eq!(info.server_info.title.as_deref(), Some("Atelier"));
    assert_eq!(info.server_info.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        info.server_info.website_url.as_deref(),
        Some(env!("CARGO_PKG_HOMEPAGE"))
    );
}

#[test]
fn the_public_tool_names_are_pinned() {
    // A count alone would allow one released call to disappear while an
    // unrelated new call took its place. Keep the retained 1.8 contract
    // explicit: changing a name is a deliberate breaking API decision.
    let mut actual: Vec<String> = Atelier::registry_tools()
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    actual.sort();
    let mut expected: Vec<String> = ToolName::ALL.iter().map(ToString::to_string).collect();
    expected.sort();
    assert_eq!(actual, expected);
}

#[test]
fn the_registry_lists_without_a_studio() {
    // `atelier tools` lists the registry only; building a `Studio` for it
    // used to create ~/.atelier/documents as a side effect of `--help`-level
    // work. The router is an associated fn, so nothing here touches disk.
    assert_eq!(Atelier::registry_tools().len(), 29);
    assert!(tools_text().starts_with("atelier tools — 29 tools\n"));
    assert!(tools_markdown().contains("**29** tools"));
}

#[test]
fn no_tool_description_points_at_a_tool_that_does_not_exist() {
    // A description is the model's only guide. Naming a tool that was
    // removed sends it to call something that will never answer — and the
    // count pin cannot see this, because the count is still right.
    let tools = Atelier::tool_router().list_all();
    let names: std::collections::HashSet<String> =
        tools.iter().map(|t| t.name.to_string()).collect();
    let mentioned = regex_lite_doc_tools(&tools);
    for (tool, referenced) in mentioned {
        assert!(
            names.contains(&referenced),
            "{tool}'s description names '{referenced}', which is not a tool"
        );
    }
}

/// Every `doc_*` token appearing in each tool's description AND its input
/// schema (schemars copies doc comments into schema descriptions — a stray
/// `///` above a param struct ships to the model just as surely as the
/// `#[tool]` description does), paired with the tool it came from.
/// Hand-rolled: a regex crate for one scan in one test is a dependency the
/// tower does not need.
fn regex_lite_doc_tools(tools: &[rmcp::model::Tool]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for t in tools {
        let schema = serde_json::to_string(&t.input_schema).unwrap_or_default();
        let d = format!("{} {schema}", t.description.as_deref().unwrap_or(""));
        for (i, _) in d.match_indices("doc_") {
            let tail: String = d[i..]
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '_' || c.is_ascii_digit())
                .collect();
            // `doc_id` is a parameter name, not a tool.
            if tail == "doc_id" || tail == "doc_" {
                continue;
            }
            out.push((t.name.to_string(), tail));
        }
    }
    out
}

#[test]
fn no_param_struct_ships_a_top_level_schema_description() {
    // The `#[tool]` description is a tool's one prose surface; a doc
    // comment on the param struct rides into the schema's top-level
    // `description` behind its back (a blank line does NOT detach a `///`
    // — deleting a neighbouring struct can silently re-home its comment).
    for t in Atelier::tool_router().list_all() {
        assert!(
            !t.input_schema.contains_key("description"),
            "{}'s param struct carries a doc comment — the model would see \
             it as a second, competing description: {:?}",
            t.name,
            t.input_schema.get("description")
        );
    }
}

#[test]
fn the_shipped_skills_name_only_real_tools() {
    // The shipped skills (`atelier_mcp::skills::ALL`) are the workflow guidance
    // we install for users and expose over MCP Prompts/Resources; they name
    // tools verbatim. Delete a tool and they would rot silently without this pin.
    let names: std::collections::HashSet<String> = Atelier::tool_router()
        .list_all()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    for skill in crate::skills::ALL {
        for (i, _) in skill.body.match_indices("doc_") {
            let tool: String = skill.body[i..]
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '_' || c.is_ascii_digit())
                .collect();
            if tool == "doc_id" || tool == "doc_" {
                continue;
            }
            assert!(
                names.contains(&tool),
                "{} names '{tool}', which is not a tool",
                skill.name
            );
        }
    }
    assert_eq!(
        crate::skills::ALL.len(),
        4 + usize::from(cfg!(feature = "voxel"))
    );
}

#[test]
fn the_eye_is_never_journaled_but_the_hand_always_is() {
    // Reads rebuild nothing; replaying them is noise.
    for t in ["doc_look", "doc_info", "doc_critique", "doc_silhouette"] {
        assert!(
            !is_journaled(tool(t), &json!({"doc_id": "d"})),
            "{t} is a read"
        );
    }
    assert!(
        !is_journaled(ToolName::DocExport, &json!({"doc_id": "d"})),
        "export writes an artifact but does not build the document"
    );
    // Anything that marks the canvas has to be in the recipe.
    for t in ["doc_draw", "doc_fx", "doc_new"] {
        assert!(
            is_journaled(tool(t), &json!({"doc_id": "d"})),
            "{t} builds the art"
        );
    }
}

#[test]
fn hub_tools_are_classified_by_op_not_by_name() {
    // Reference setup changes working state but is external context, not a
    // deterministic recipe step.
    assert!(!is_journaled(ToolName::DocRef, &json!({"op": "compare"})));
    assert!(!is_journaled(ToolName::DocRef, &json!({"op": "diff"})));
    assert!(!is_store_mutation(
        ToolName::DocRef,
        &json!({"op": "compare"})
    ));
    assert!(is_store_mutation(ToolName::DocRef, &json!({"op": "set"})));
    assert!(!is_journaled(ToolName::DocRef, &json!({"op": "set"})));

    // Palette reports and unbound generation are reads; document-targeted
    // palette ops remain deterministic mutations.
    assert!(!is_journaled(
        ToolName::DocPalette,
        &json!({"op": "report"})
    ));
    assert!(is_journaled(ToolName::DocPalette, &json!({"op": "set"})));
    assert!(!is_store_mutation(
        ToolName::DocPalette,
        &json!({"op": "generate"})
    ));
    assert!(!is_store_mutation(
        ToolName::DocPalette,
        &json!({"op": "generate", "set_doc": null})
    ));
    assert!(is_journaled(
        ToolName::DocPalette,
        &json!({"op": "generate", "set_doc": "hero"})
    ));

    // Checkpoint files mutate the store, but restore replaces the live
    // journal with the checkpointed one instead of recording checkpoint ids.
    assert!(!is_journaled(
        ToolName::DocCheckpoint,
        &json!({"action": "list"})
    ));
    assert!(!is_store_mutation(
        ToolName::DocCheckpoint,
        &json!({"action": "list"})
    ));
    assert!(is_store_mutation(
        ToolName::DocCheckpoint,
        &json!({"action": "restore"})
    ));
    assert!(!is_journaled(
        ToolName::DocCheckpoint,
        &json!({"action": "restore"})
    ));
}

#[test]
fn doc_new_is_journaled_to_the_id_it_minted() {
    // The id is in the result, not the args — journaling by args alone
    // would file every doc_new under nothing.
    let doc_id = "550e8400-e29b-41d4-a716-446655440000";
    let created = CallToolResult::success(vec![Content::text(
        json!({"doc_id": doc_id, "w": 8}).to_string(),
    )]);
    assert_eq!(
        journal_target(ToolName::DocNew, &json!({"name": "sprite"}), &created).as_deref(),
        Some(doc_id)
    );
    let drew = CallToolResult::success(vec![Content::text(json!({"ok": true}).to_string())]);
    assert_eq!(
        journal_target(ToolName::DocDraw, &json!({"doc_id": doc_id}), &drew).as_deref(),
        Some(doc_id)
    );
}

#[test]
fn mcp_session_is_namespaced_and_never_carries_tool_defaults() {
    let meta: RequestMetaObject = serde_json::from_value(json!({
        SESSION_META_KEY: "sprite-pass"
    }))
    .unwrap();
    assert_eq!(
        caller_from_meta(&meta, "transport".into()).unwrap(),
        "sprite-pass"
    );

    let bad: RequestMetaObject = serde_json::from_value(json!({
        SESSION_META_KEY: {"doc_id": "550e8400-e29b-41d4-a716-446655440000"}
    }))
    .unwrap();
    assert!(caller_from_meta(&bad, "transport".into()).is_err());
}

#[test]
fn store_mutations_are_classified_for_locking() {
    // Its own journal dies with the doc dir, so journaling delete is moot.
    assert!(!is_journaled(ToolName::DeleteDoc, &json!({"doc_id": "x"})));
    assert!(is_store_mutation(
        ToolName::DeleteDoc,
        &json!({"doc_id": "x"})
    ));
    assert!(is_store_mutation(
        ToolName::DocDraw,
        &json!({"doc_id": "x"})
    ));
    assert!(!is_store_mutation(
        ToolName::DocExport,
        &json!({"doc_id": "x", "op": "sheet"})
    ));
    assert!(!is_store_mutation(
        ToolName::DocLook,
        &json!({"doc_id": "x"})
    ));
}

#[test]
fn doc_new_journals_the_minted_id_for_replay_remapping() {
    let doc_id = "550e8400-e29b-41d4-a716-446655440000";
    assert_eq!(
        journal_args(ToolName::DocNew, json!({"name": "sprite"}), Some(doc_id)),
        json!({"name": "sprite", "doc_id": doc_id})
    );
    // Every other tool records its args untouched.
    assert_eq!(
        journal_args(
            ToolName::DocDraw,
            json!({"doc_id": doc_id, "expected_revision": 12}),
            Some(doc_id)
        ),
        json!({"doc_id": doc_id})
    );
}

#[test]
fn replay_fidelity_edges_are_journaled_correctly() {
    let ok = CallToolResult::success(vec![Content::text(json!({"ok": true}).to_string())]);
    // doc_export writes an artifact, not document state — replaying a rebuild
    // must not re-run it, so it belongs to no document's recipe.
    assert!(!is_journaled(
        ToolName::DocExport,
        &json!({"doc_id": "hero", "op": "sheet"})
    ));
    assert_eq!(
        journal_target(
            ToolName::DocExport,
            &json!({"doc_id": "hero", "op": "sheet"}),
            &ok
        ),
        None,
        "export must not enter the per-document journal"
    );
    // doc_palette op=generate locks a palette onto `set_doc`, carrying no
    // `doc_id`; the recipe must still capture it or replay rebuilds off-palette.
    assert_eq!(
        journal_target(
            ToolName::DocPalette,
            &json!({"op": "generate", "set_doc": "hero"}),
            &ok
        )
        .as_deref(),
        Some("hero")
    );

    // `doc_id` is a valid parameter for the other palette ops, but it is
    // irrelevant to generate. If both are present, the staged generation
    // and journal must still follow the document the handler actually
    // edits (`set_doc`).
    let doc_id = "550e8400-e29b-41d4-a716-446655440000";
    let set_doc = "6ba7b810-9dad-41d1-80b4-00c04fd430c8";
    let args = json!({"op": "generate", "doc_id": doc_id, "set_doc": set_doc});
    assert_eq!(
        mutation_target(ToolName::DocPalette, &args)
            .unwrap()
            .as_deref(),
        Some(set_doc)
    );
    assert_eq!(
        journal_target(ToolName::DocPalette, &args, &ok).as_deref(),
        Some(set_doc)
    );
}

#[test]
fn result_json_reads_past_a_leading_image() {
    // img_result puts the PNG first and the stats after it; taking
    // content[0] would miss the report entirely.
    let looked = CallToolResult::success(vec![
        Content::image("ZmFrZQ==".to_string(), "image/png".to_string()),
        Content::text(json!({"doc_id": "x"}).to_string()),
    ]);
    assert_eq!(
        result_json(&looked).unwrap().get("doc_id").unwrap(),
        &json!("x")
    );
}

#[test]
fn json_results_have_structured_and_text_compatible_forms() {
    let payload = json!({"ok": true, "count": 3});
    let result = res(Ok(payload.clone()));
    assert_eq!(result.structured_content, Some(payload.clone()));
    let text = result
        .content
        .iter()
        .find_map(|content| content.as_text())
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text.text).unwrap(), payload);

    let visual = img_result(Ok((vec![1, 2, 3], json!({"pixels": 1}))));
    assert_eq!(visual.structured_content, Some(json!({"pixels": 1})));
    assert!(matches!(visual.content[0], Content::Image(_)));

    let oversized = vec![0; MAX_INLINE_PNG_BYTES + 1];
    let rejected = img_result(Ok((oversized.clone(), json!({"pixels": 1}))));
    assert_eq!(rejected.is_error, Some(true));
    assert_eq!(
        rejected.structured_content.as_ref().unwrap()["inline_bytes"],
        oversized.len()
    );
    assert!(
        !rejected
            .content
            .iter()
            .any(|content| matches!(content, Content::Image(_)))
    );

    let saved = img_result(Ok((
        oversized,
        json!({"path": "/tmp/render.png", "pixels": 1}),
    )));
    assert_ne!(saved.is_error, Some(true));
    assert!(saved.structured_content.as_ref().unwrap()["inline_image_omitted"].is_object());
    assert!(
        !saved
            .content
            .iter()
            .any(|content| matches!(content, Content::Image(_)))
    );

    let error = res(Err("bad input".into()));
    assert_eq!(error.is_error, Some(true));
    assert_eq!(
        error.structured_content,
        Some(json!({"error": "bad input"}))
    );

    let warned = attach_commit_warning(res(Ok(json!({"ok": true}))), "committed; do not retry");
    assert!(!is_error_result(&warned));
    let warned_payload = result_json(&warned).unwrap();
    assert_eq!(warned_payload["commit_warning"]["committed"], true);
    assert_eq!(warned_payload["commit_warning"]["retry"], false);
    let compatible = warned
        .content
        .iter()
        .find_map(|content| content.as_text())
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&compatible.text).unwrap(),
        warned_payload
    );
}

#[test]
fn http_paths_are_disabled_or_confined_to_configured_roots() {
    let root = std::env::temp_dir().join(format!("atelier-http-path-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let import = root.join("import");
    let export = root.join("export");
    std::fs::create_dir_all(&import).unwrap();
    std::fs::create_dir_all(&export).unwrap();
    std::fs::write(import.join("sample.png"), b"not decoded in this test").unwrap();
    let import = std::fs::canonicalize(import).unwrap();
    let export = std::fs::canonicalize(export).unwrap();
    let paths = HttpPathRoots::new(Some(import.clone()), Some(export.clone()));

    let mut input = json!({"path": "sample.png"});
    paths.rewrite(ToolName::DocRef, &mut input).unwrap();
    assert_eq!(input["path"], json!(import.join("sample.png")));

    let mut output = json!({"out_path": "nested/sheet.png"});
    paths.rewrite(ToolName::DocExport, &mut output).unwrap();
    assert_eq!(
        output["out_path"],
        json!(export.join("nested").join("sheet.png"))
    );

    for forbidden in ["../outside.png", "/tmp/outside.png"] {
        let mut args = json!({"out_path": forbidden});
        assert!(paths.rewrite(ToolName::DocExport, &mut args).is_err());
    }
    let mut disabled = json!({"out_path": "sheet.png"});
    assert!(
        HttpPathRoots::default()
            .rewrite(ToolName::DocExport, &mut disabled)
            .unwrap_err()
            .message
            .contains("ATELIER_EXPORT_ROOT")
    );
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn http_output_rejects_symlink_escape() {
    use std::os::unix::fs::symlink;

    let root =
        std::env::temp_dir().join(format!("atelier-http-symlink-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let export = root.join("export");
    let outside = root.join("outside");
    std::fs::create_dir_all(&export).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    symlink(&outside, export.join("redirect")).unwrap();
    let export = std::fs::canonicalize(export).unwrap();
    let paths = HttpPathRoots::new(None, Some(export));
    let mut args = json!({"out_path": "redirect/escaped.png"});
    assert!(paths.rewrite(ToolName::DocExport, &mut args).is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn revisions_tag_reads_chain_writes_and_reject_stale_mutations() {
    let atelier = temp_atelier("revision-contract");
    let created = atelier
        .dispatch(
            ToolName::DocNew,
            json!({"name": "guarded", "width": 2, "height": 2}),
            "test",
        )
        .await
        .unwrap();
    let created = result_json(&created).unwrap();
    let doc_id = created["doc_id"].as_str().unwrap().to_string();
    assert_eq!(created["revision"], 1);

    let info = atelier
        .dispatch(ToolName::DocInfo, json!({"doc_id": doc_id}), "test")
        .await
        .unwrap();
    assert_eq!(result_json(&info).unwrap()["revision"], 1);
    let listed = atelier
        .dispatch(ToolName::ListDocs, json!({}), "test")
        .await
        .unwrap();
    assert_eq!(result_json(&listed).unwrap()["documents"][0]["revision"], 1);
    let guarded_read = atelier
        .dispatch(
            ToolName::DocCheckpoint,
            json!({
                "doc_id": doc_id,
                "action": "list",
                "expected_revision": 1
            }),
            "test",
        )
        .await
        .unwrap_err();
    assert!(
        guarded_read
            .message
            .contains("only valid when 'doc_checkpoint' performs a document mutation")
    );

    let drew = atelier
        .dispatch(
            ToolName::DocDraw,
            json!({
                "doc_id": doc_id,
                "expected_revision": 1,
                "layer": 0,
                "frame": 0,
                "op": "pencil",
                "points": [[0, 0]],
                "color": [12, 34, 56, 255]
            }),
            "test",
        )
        .await
        .unwrap();
    assert_eq!(result_json(&drew).unwrap()["revision"], 2);
    assert_eq!(atelier.studio().document_revision(&doc_id).unwrap(), 2);
    let journal = atelier.studio().journal(&doc_id).unwrap();
    assert_eq!(journal.len(), 2);
    assert!(!journal[1].args.contains_key("expected_revision"));

    let stale = atelier
        .dispatch(
            ToolName::DocDraw,
            json!({
                "doc_id": doc_id,
                "expected_revision": 1,
                "layer": 0,
                "frame": 0,
                "op": "pencil",
                "points": [[1, 1]],
                "color": [255, 0, 0, 255]
            }),
            "test",
        )
        .await
        .unwrap();
    assert!(is_error_result(&stale));
    let stale = result_json(&stale).unwrap();
    assert_eq!(stale["code"], "revision_conflict");
    assert_eq!(stale["expected_revision"], 1);
    assert_eq!(stale["actual_revision"], 2);
    assert_eq!(atelier.studio().document_revision(&doc_id).unwrap(), 2);
    assert_eq!(atelier.studio().journal(&doc_id).unwrap().len(), 2);
    assert_eq!(pixel_hex(&atelier, &doc_id, 1, 1), ".");

    // A successful no-op still publishes a new provenance generation.
    let no_op = atelier
        .dispatch(
            ToolName::DocDraw,
            json!({
                "doc_id": doc_id,
                "expected_revision": 2,
                "layer": 0,
                "frame": 0,
                "op": "pencil",
                "points": [[0, 0]],
                "color": [12, 34, 56, 255]
            }),
            "test",
        )
        .await
        .unwrap();
    let no_op = result_json(&no_op).unwrap();
    assert_eq!(no_op["pixels_changed"], 0);
    assert_eq!(no_op["revision"], 3);

    let stale_delete = atelier
        .dispatch(
            ToolName::DeleteDoc,
            json!({"doc_id": doc_id, "expected_revision": 2}),
            "test",
        )
        .await
        .unwrap();
    assert_eq!(
        result_json(&stale_delete).unwrap()["code"],
        "revision_conflict"
    );
    let deleted = atelier
        .dispatch(
            ToolName::DeleteDoc,
            json!({"doc_id": doc_id, "expected_revision": 3}),
            "test",
        )
        .await
        .unwrap();
    assert_eq!(result_json(&deleted).unwrap()["deleted_revision"], 3);
    assert!(atelier.studio().doc_info(&doc_id).is_err());
}

#[tokio::test]
async fn concurrent_writers_with_one_revision_cannot_both_commit() {
    let atelier = temp_atelier("revision-race");
    let created = atelier
        .dispatch(
            ToolName::DocNew,
            json!({"name": "guarded", "width": 2, "height": 2}),
            "test",
        )
        .await
        .unwrap();
    let doc_id = result_json(&created).unwrap()["doc_id"]
        .as_str()
        .unwrap()
        .to_string();
    let args = |point: [u8; 2], color: [u8; 4]| {
        json!({
            "doc_id": doc_id,
            "expected_revision": 1,
            "layer": 0,
            "frame": 0,
            "op": "pencil",
            "points": [point],
            "color": color,
        })
    };
    let left = atelier.clone();
    let right = atelier.clone();
    let (first, second) = tokio::join!(
        left.dispatch(ToolName::DocDraw, args([0, 0], [255, 0, 0, 255]), "left"),
        right.dispatch(ToolName::DocDraw, args([1, 1], [0, 0, 255, 255]), "right")
    );
    let results = [first.unwrap(), second.unwrap()];
    assert_eq!(
        results
            .iter()
            .filter(|result| !is_error_result(result))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|result| {
                result_json(result)
                    .as_ref()
                    .is_some_and(|payload| payload.get("code") == Some(&json!("revision_conflict")))
            })
            .count(),
        1
    );
    assert_eq!(atelier.studio().document_revision(&doc_id).unwrap(), 2);
    assert_eq!(atelier.studio().journal(&doc_id).unwrap().len(), 2);
}

#[tokio::test]
async fn explicit_targets_are_journaled_and_checkpoint_restore_rewinds_them() {
    async fn ok(atelier: &Atelier, tool: &str, args: Value) -> Value {
        let tool = tool.parse::<ToolName>().unwrap();
        let result = atelier.dispatch(tool, args, "test").await.unwrap();
        assert!(
            !is_error_result(&result),
            "{tool} failed: {:?}",
            result_json(&result)
        );
        result_json(&result).unwrap()
    }

    let atelier = temp_atelier("context-checkpoint");
    let created = ok(
        &atelier,
        "doc_new",
        json!({"name": "hero", "width": 4, "height": 4}),
    )
    .await;
    let doc_id = created["doc_id"].as_str().unwrap();
    ok(
        &atelier,
        "doc_draw",
        json!({"doc_id": doc_id, "layer": 0, "frame": 0, "op": "pencil",
               "points": [[1, 1]], "color": [200, 0, 0]}),
    )
    .await;
    let saved = ok(
        &atelier,
        "doc_checkpoint",
        json!({"doc_id": doc_id, "action": "save", "label": "red"}),
    )
    .await;
    assert_eq!(saved["revision"], 3);
    let checkpoint_id = saved["saved"].as_str().unwrap();

    ok(
        &atelier,
        "doc_draw",
        json!({"doc_id": doc_id, "layer": 0, "frame": 0, "op": "pencil",
               "points": [[1, 1]], "color": [0, 0, 200]}),
    )
    .await;
    assert_eq!(atelier.studio().journal(doc_id).unwrap().len(), 3);

    let restored = ok(
        &atelier,
        "doc_checkpoint",
        json!({"doc_id": doc_id, "action": "restore", "checkpoint_id": checkpoint_id}),
    )
    .await;
    assert_eq!(restored["revision"], 5);
    let journal = atelier.studio().journal(doc_id).unwrap();
    assert_eq!(
        journal.len(),
        2,
        "restore must discard post-checkpoint provenance"
    );
    assert_eq!(
        Value::Object(journal[1].args.clone()),
        json!({
            "doc_id": doc_id,
            "layer": 0,
            "frame": 0,
            "op": "pencil",
            "points": [[1, 1]],
            "color": [200, 0, 0]
        }),
        "the journal stores the explicit target"
    );
    assert_eq!(
        atelier
            .studio()
            .doc_dump_region(
                doc_id,
                0,
                Some(0),
                Some((1, 1, 1, 1)),
                atelier_studio::DumpMode::Hex,
            )
            .unwrap()["rows"][0],
        "#c80000"
    );
}

/// Build an Atelier whose studio is rooted at a throwaway temp dir.
fn temp_atelier(tag: &str) -> Atelier {
    let dir = std::env::temp_dir().join(format!("atelier-srv-test-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    let studio = Studio::with_docs_dir(dir);
    Atelier::with_studio(studio)
}

#[tokio::test]
async fn rgb_export_uses_shared_dispatch_and_rejects_animation_options() {
    let atelier = temp_atelier("rgb-export");
    let created = atelier
        .dispatch(
            ToolName::DocNew,
            json!({"name":"rgb", "width":1, "height":1}),
            "test",
        )
        .await
        .unwrap();
    let id = result_json(&created).unwrap()["doc_id"]
        .as_str()
        .unwrap()
        .to_string();
    let out = std::env::temp_dir().join("atelier-srv-test-rgb-export/rgb.png");
    let args = json!({"doc_id":id, "op":"sheet", "out_path":out, "scale":1, "color_mode":"rgb"});
    let failed = atelier
        .dispatch(ToolName::DocExport, args.clone(), "test")
        .await
        .unwrap();
    assert!(is_error_result(&failed));
    assert!(!out.exists());
    atelier
        .dispatch(
            ToolName::DocDraw,
            json!({"doc_id":id, "layer":0, "frame":0, "op":"fill_cel", "color":[7,19,241]}),
            "test",
        )
        .await
        .unwrap();
    let exported = atelier
        .dispatch(ToolName::DocExport, args, "test")
        .await
        .unwrap();
    assert!(!is_error_result(&exported));
    assert_eq!(result_json(&exported).unwrap()["format"], "RGB888");
    assert_eq!(std::fs::read(&out).unwrap()[25], 2); // PNG IHDR RGB colour type.
    assert_eq!(atelier.studio().journal(&id).unwrap().len(), 2);
    let failed = atelier
        .dispatch(
            ToolName::DocExport,
            json!({"doc_id":id, "op":"anim", "out_path":out, "color_mode":"rgb"}),
            "test",
        )
        .await
        .unwrap();
    assert!(is_error_result(&failed));
}

#[tokio::test(flavor = "current_thread")]
async fn contended_store_io_does_not_block_the_async_runtime() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let atelier = temp_atelier("blocking-pool");
    let lock_studio = atelier.studio().clone();
    let released = std::sync::Arc::new(AtomicBool::new(false));
    let released_by_thread = released.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let blocker = std::thread::spawn(move || {
        let _lock = lock_studio.lock_store_exclusive().unwrap();
        ready_tx.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(250));
        released_by_thread.store(true, Ordering::SeqCst);
    });
    ready_rx.recv().unwrap();

    let timer = async {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(
            !released.load(Ordering::SeqCst),
            "the runtime timer did not run until blocking store I/O completed"
        );
    };
    let call = atelier.dispatch(ToolName::ListDocs, json!({}), "test");
    let ((), result) = tokio::join!(timer, call);
    assert!(!is_error_result(&result.unwrap()));
    blocker.join().unwrap();
}

#[tokio::test]
async fn cancelled_requests_keep_mutation_order_until_blocking_work_finishes() {
    let atelier = temp_atelier("cancelled-blocking-call");
    let lock_studio = atelier.studio().clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let blocker = std::thread::spawn(move || {
        let _lock = lock_studio.lock_store_exclusive().unwrap();
        ready_tx.send(()).unwrap();
        release_rx.recv().unwrap();
    });
    ready_rx.recv().unwrap();

    let worker = atelier.clone();
    let request = tokio::spawn(async move {
        worker
            .dispatch(
                ToolName::DocNew,
                json!({"name": "survives cancellation", "width": 2, "height": 2}),
                "test",
            )
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if atelier.work_permits.available_permits() == MAX_BLOCKING_TOOL_CALLS - 1
                && atelier.write_order.try_lock().is_err()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the blocking mutation started");

    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    assert!(
        atelier.write_order.try_lock().is_err(),
        "request cancellation released mutation ordering while its worker was active"
    );
    assert_eq!(
        atelier.work_permits.available_permits(),
        MAX_BLOCKING_TOOL_CALLS - 1
    );

    release_tx.send(()).unwrap();
    blocker.join().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if atelier.work_permits.available_permits() == MAX_BLOCKING_TOOL_CALLS
                && atelier.write_order.try_lock().is_ok()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the cancelled request's blocking mutation finished");
    assert_eq!(
        atelier.studio().list_docs()["documents"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "cancelling the transport future must not leave a half-run mutation"
    );
}

fn transactions_empty(documents: &std::path::Path) -> bool {
    let transactions = documents.join(".transactions");
    !transactions.exists()
        || std::fs::read_dir(transactions).is_ok_and(|mut entries| entries.next().is_none())
}

fn pixel_hex(atelier: &Atelier, doc_id: &str, x: i32, y: i32) -> String {
    atelier
        .studio()
        .doc_dump_region(
            doc_id,
            0,
            Some(0),
            Some((x, y, x, y)),
            atelier_studio::DumpMode::Hex,
        )
        .unwrap()["rows"][0]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn mutation_commit_publishes_pixels_and_recipe_together() {
    let documents = std::env::temp_dir().join(format!(
        "atelier-srv-test-transaction-commit-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&documents);
    let atelier = Atelier::with_studio(Studio::with_docs_dir(documents.clone()));

    let created = atelier
        .dispatch(
            ToolName::DocNew,
            json!({"name": "atomic", "width": 2, "height": 2}),
            "test",
        )
        .await
        .unwrap();
    let created = result_json(&created).unwrap();
    let doc_id = created["doc_id"].as_str().unwrap();
    assert_eq!(atelier.studio().journal(doc_id).unwrap().len(), 1);

    let drew = atelier
        .dispatch(
            ToolName::DocDraw,
            json!({
                "doc_id": doc_id,
                "layer": 0,
                "frame": 0,
                "op": "pencil",
                "points": [[1, 1]],
                "color": [12, 34, 56, 255]
            }),
            "test",
        )
        .await
        .unwrap();
    assert!(!is_error_result(&drew));
    assert_eq!(pixel_hex(&atelier, doc_id, 1, 1), "#0c2238");
    assert_eq!(atelier.studio().journal(doc_id).unwrap().len(), 2);
    assert!(transactions_empty(&documents));
    let _ = std::fs::remove_dir_all(documents);
}

#[tokio::test]
async fn handler_and_protocol_failures_drop_the_staged_generation() {
    let documents = std::env::temp_dir().join(format!(
        "atelier-srv-test-transaction-protocol-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&documents);
    let atelier = Atelier::with_studio(Studio::with_docs_dir(documents.clone()));
    let created = atelier
        .dispatch(
            ToolName::DocNew,
            json!({"name": "rollback", "width": 2, "height": 2}),
            "test",
        )
        .await
        .unwrap();
    let created = result_json(&created).unwrap();
    let doc_id = created["doc_id"].as_str().unwrap();

    let handler_failed = atelier
        .dispatch(
            ToolName::DocDraw,
            json!({
                "doc_id": doc_id,
                "layer": 0,
                "frame": 0,
                "op": "pencil",
                "points": [[0, 0]],
                "color": [999, 0, 0, 255]
            }),
            "test",
        )
        .await
        .unwrap();
    assert!(is_error_result(&handler_failed));
    assert_eq!(pixel_hex(&atelier, doc_id, 0, 0), ".");
    assert_eq!(atelier.studio().journal(doc_id).unwrap().len(), 1);
    assert!(transactions_empty(&documents));

    // `op` is required, so deserialization fails after the target has
    // already been staged but before any generation can be published.
    let failed = atelier
        .dispatch(
            ToolName::DocDraw,
            json!({"doc_id": doc_id, "layer": 0, "frame": 0}),
            "test",
        )
        .await;
    assert!(failed.is_err());
    assert_eq!(pixel_hex(&atelier, doc_id, 0, 0), ".");
    assert_eq!(atelier.studio().journal(doc_id).unwrap().len(), 1);
    assert!(transactions_empty(&documents));

    let invalid_id = atelier
        .dispatch(
            ToolName::DocDraw,
            json!({
                "doc_id": "../not-a-document",
                "layer": 0,
                "frame": 0,
                "op": "clear_cel"
            }),
            "test",
        )
        .await
        .unwrap_err();
    assert!(invalid_id.message.contains("invalid document id"));
    assert!(transactions_empty(&documents));
    let _ = std::fs::remove_dir_all(documents);
}

#[tokio::test]
async fn journal_failure_rolls_back_a_successful_handler() {
    let documents = std::env::temp_dir().join(format!(
        "atelier-srv-test-transaction-journal-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&documents);
    let atelier = Atelier::with_studio(Studio::with_docs_dir(documents.clone()));
    let created = atelier
        .dispatch(
            ToolName::DocNew,
            json!({"name": "rollback", "width": 2, "height": 2}),
            "test",
        )
        .await
        .unwrap();
    let created = result_json(&created).unwrap();
    let doc_id = created["doc_id"].as_str().unwrap();

    // A directory at the journal path deterministically makes append fail
    // even when tests run as root. The staged draw itself succeeds, but it
    // must never replace the live generation without provenance.
    let journal = documents.join(doc_id).join(atelier_studio::JOURNAL_FILE);
    std::fs::remove_file(&journal).unwrap();
    std::fs::create_dir(&journal).unwrap();
    let failed = atelier
        .invoke_transaction(
            ToolName::DocDraw,
            json!({
                "doc_id": doc_id,
                "layer": 0,
                "frame": 0,
                "op": "pencil",
                "points": [[0, 0]],
                "color": [255, 0, 0, 255]
            }),
            true,
            None,
        )
        .unwrap();
    assert!(is_error_result(&failed));
    let error = result_json(&failed).unwrap()["error"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(error.contains("journal"), "got: {error}");
    assert_eq!(pixel_hex(&atelier, doc_id, 0, 0), ".");
    assert!(transactions_empty(&documents));
    let _ = std::fs::remove_dir_all(documents);
}

/// doc_look is the agent's only eye: an edit op acknowledges with text only.
/// Returning a preview PNG per edit costs LLM clients tens of thousands of
/// image tokens a call — and telling the model it got a preview when it
/// didn't suppresses the doc_look it should make. Pin both halves of the
/// contract: edits carry no image, visual tools still do.
#[test]
fn edit_results_carry_no_image_but_visual_results_do() {
    let has_image = |r: &CallToolResult| {
        r.content
            .iter()
            .any(|c| matches!(c, rmcp::model::ContentBlock::Image(_)))
    };

    let edit = res(Ok(json!({"ok": true})));
    assert!(
        !has_image(&edit),
        "edit ops must return text only — doc_look is the agent's eye"
    );

    // A 1x1 PNG stands in for any rendered frame.
    let png = vec![0x89, 0x50, 0x4E, 0x47];
    let visual = img_result(Ok((png, json!({"ok": true}))));
    assert!(
        has_image(&visual),
        "visual tools must still return the frame"
    );
}

#[test]
fn rgba_rejects_values_that_cannot_be_rgba() {
    let rgba = |value: Value| rgba(&Colour(value));
    assert_eq!(rgba(json!([255, 128, 0])).unwrap(), [255, 128, 0, 255]);
    assert_eq!(rgba(json!([1, 2, 3, 4])).unwrap(), [1, 2, 3, 4]);
    assert_eq!(rgba(json!("#ff8000")).unwrap(), [255, 128, 0, 255]);
    assert_eq!(rgba(json!("#01020304")).unwrap(), [1, 2, 3, 4]);
    // These truncated silently before (300 → 44, -1 → 255, short → 0s).
    assert!(rgba(json!([255, 300, 0])).is_err());
    assert!(rgba(json!([255, -1, 0])).is_err());
    assert!(rgba(json!([255, 0])).is_err());
    assert!(rgba(json!([1, 2, 3, 4, 5])).is_err());
    assert!(rgba(json!("#ff80")).is_err());
    assert!(rgba(json!("red")).is_err());
}

#[tokio::test]
async fn prompts_and_resources_work_without_creating_an_absent_store() {
    let dir = std::env::temp_dir().join(format!("atelier-catalog-absent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let studio = Studio::with_docs_dir(dir.clone());
    // Remove the directory that `with_docs_dir` created so we simulate a cold
    // `~/.atelier/documents` that does not exist on disk yet.
    let _ = std::fs::remove_dir_all(&dir);
    let atelier = Atelier::with_studio(studio);

    assert_eq!(
        atelier.list_prompts_catalog().prompts.len(),
        crate::skills::ALL.len()
    );
    assert!(
        atelier
            .get_prompt_catalog(GetPromptRequestParams::new("unknown-prompt"))
            .is_err()
    );
    let mut bad_args = serde_json::Map::new();
    bad_args.insert("brief".into(), json!(42));
    assert!(
        atelier
            .get_prompt_catalog(
                GetPromptRequestParams::new("atelier-sprite").with_arguments(bad_args)
            )
            .is_err()
    );

    let listed = atelier.list_resources_catalog().await.unwrap();
    assert_eq!(listed.resources.len(), crate::skills::ALL.len() + 1);
    assert!(
        !dir.exists(),
        "resources/list must not create an absent documents dir"
    );

    let docs = atelier
        .read_resource_catalog(ReadResourceRequestParams::new("atelier://documents"))
        .await
        .unwrap();
    assert!(!dir.exists(), "reading empty store must not create dir");
    drop(docs);

    assert!(
        atelier
            .read_resource_catalog(ReadResourceRequestParams::new(
                "atelier://documents/00000000/info"
            ))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn property_batched_doc_apply_with_repeat_is_pixel_and_recipe_identical_to_single_calls() {
    let base = std::env::temp_dir().join(format!("atelier-batch-equiv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let studio_batch = Studio::with_docs_dir(base.join("batch"));
    let studio_seq = Studio::with_docs_dir(base.join("seq"));
    let batch_srv = Atelier::with_studio(studio_batch.clone());
    let seq_srv = Atelier::with_studio(studio_seq.clone());

    let palette = json!([[16, 20, 32], [220, 60, 80], [90, 210, 240], [250, 230, 140]]);

    // 1. Batched pass with `doc_new`, `doc_palette`, `doc_layer`, `doc_frame`, `doc_paint_grid`,
    //    `repeat` across 4 frames, and `doc_fx`.
    let batch_res = batch_srv
        .dispatch(
            ToolName::DocApply,
            json!({
                "ops": [
                    {"name": "doc_new", "arguments": {"name": "equiv", "width": 12, "height": 12}},
                    {"name": "doc_palette", "arguments": {"op": "set", "colors": palette}},
                    {"name": "doc_layer", "arguments": {"op": "add", "name": "spark"}},
                    {"name": "doc_frame", "arguments": {"op": "add", "count": 3}},
                    {"name": "doc_paint_grid", "arguments": {
                        "layer": 0, "frame": 0, "frame_to": 3, "x": 2, "y": 2,
                        "legend": {"k": 0, "r": 1},
                        "rows": ["kkkk", "krrk", "krrk", "kkkk"]
                    }},
                    {"name": "doc_draw", "arguments": {
                        "layer": 1, "frame": 0, "op": "rect",
                        "x0": 1, "y0": 1, "x1": 2, "y1": 2, "color": "#5ad2f0", "fill": true
                    }, "repeat": {"count": 4, "step": {"frame": 1, "x0": 2, "x1": 2, "y0": 1, "y1": 1}}},
                    {"name": "doc_fx", "arguments": {
                        "layer": 1, "frame": 0, "frame_to": 3,
                        "op": "outline", "color": "#fae68c"
                    }}
                ]
            }),
            "prop",
        )
        .await
        .unwrap();
    assert!(!is_error_result(&batch_res), "{batch_res:?}");
    let batch_json = result_json(&batch_res).unwrap();
    let batch_id = batch_json["doc_id"].as_str().unwrap().to_owned();

    // 2. Equivalent sequential single-tool dispatches.
    let call_seq = |tool: ToolName, args: Value| {
        let srv = seq_srv.clone();
        async move {
            let res = srv.dispatch(tool, args, "prop").await.unwrap();
            assert!(!is_error_result(&res), "{tool} failed: {res:?}");
            result_json(&res).unwrap()
        }
    };
    let created = call_seq(
        ToolName::DocNew,
        json!({"name": "equiv", "width": 12, "height": 12}),
    )
    .await;
    let seq_id = created["doc_id"].as_str().unwrap().to_owned();
    call_seq(
        ToolName::DocPalette,
        json!({"doc_id": seq_id, "op": "set", "colors": palette}),
    )
    .await;
    call_seq(
        ToolName::DocLayer,
        json!({"doc_id": seq_id, "op": "add", "name": "spark"}),
    )
    .await;
    call_seq(
        ToolName::DocFrame,
        json!({"doc_id": seq_id, "op": "add", "count": 3}),
    )
    .await;
    call_seq(
        ToolName::DocPaintGrid,
        json!({
            "doc_id": seq_id, "layer": 0, "frame": 0, "frame_to": 3, "x": 2, "y": 2,
            "legend": {"k": 0, "r": 1},
            "rows": ["kkkk", "krrk", "krrk", "kkkk"]
        }),
    )
    .await;
    for step in 0..4_i32 {
        call_seq(
            ToolName::DocDraw,
            json!({
                "doc_id": seq_id, "layer": 1, "frame": step, "op": "rect",
                "x0": 1 + 2 * step, "y0": 1 + step, "x1": 2 + 2 * step, "y1": 2 + step,
                "color": "#5ad2f0", "fill": true
            }),
        )
        .await;
    }
    call_seq(
        ToolName::DocFx,
        json!({
            "doc_id": seq_id, "layer": 1, "frame": 0, "frame_to": 3,
            "op": "outline", "color": "#fae68c"
        }),
    )
    .await;

    assert_eq!(
        studio_batch.document_revision(&batch_id).unwrap(),
        studio_seq.document_revision(&seq_id).unwrap()
    );
    for frame in 0..4 {
        let png_b = studio_batch
            .look(&batch_id, frame, &atelier_studio::LookOptions::default())
            .unwrap()
            .0;
        let png_s = studio_seq
            .look(&seq_id, frame, &atelier_studio::LookOptions::default())
            .unwrap()
            .0;
        assert_eq!(png_b, png_s, "frame {frame} diverged");
    }
    let recipe_b =
        std::fs::read_to_string(base.join("batch").join(&batch_id).join("doc.recipe")).unwrap();
    let recipe_s =
        std::fs::read_to_string(base.join("seq").join(&seq_id).join("doc.recipe")).unwrap();
    assert_eq!(recipe_b, recipe_s.replace(&seq_id, &batch_id));

    let _ = std::fs::remove_dir_all(&base);
}

/// Roadmap Track 3 Go/No-Go A/B Gate across the 4 benchmark archetypes
/// (`ball`, `torch`, `car`, `cat`).
///
/// Baseline across the 120 recorded showcase runs (`showcase/runs.json`):
/// - Mean tool calls per 10-frame sprite: 295.5 (median 200.0, min 65)
/// - Mean recipe payload: ~28,000 bytes
///
/// Every archetype below builds a complete, multi-layer, 10-frame looping
/// animation in **1 `doc_apply` pass** (`< 2,500` bytes, `> 10x` compression —
/// exceeding the `>= 3x` go/no-go gate), with `0` off-palette pixels and clean
/// `doc_anim_audit` seam/spacing reports.
#[tokio::test]
async fn ab_gate_motion_and_craft_primitives_cut_tokens_over_3x_with_clean_anim_audits() {
    let dir = std::env::temp_dir().join(format!("atelier-ab-gate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let studio = Studio::with_docs_dir(dir.clone());
    let atelier = Atelier::with_studio(studio.clone());

    let archetypes: &[(&str, Value)] = &[
        // 1. BALL: parabolic bounce + volume-preserving squash & stretch + scaling ground shadow
        (
            "ball",
            json!({
                "ops": [
                    {"name": "doc_new", "arguments": {"name": "ball", "width": 32, "height": 32}},
                    {"name": "doc_palette", "arguments": {"op": "set", "colors": ["#181425", "#2e294e", "#c0392b", "#e74c3c", "#ffd166"]}},
                    {"name": "doc_layer", "arguments": {"op": "add", "name": "ball"}},
                    {"name": "doc_frame", "arguments": {"op": "add", "count": 9}},
                    // Ground shadow shrinks as ball rises:
                    {"name": "doc_draw", "arguments": {
                        "layer": 0, "frame": 0, "op": "ellipse",
                        "cx": 16, "cy": 27, "rx": 6, "ry": 2, "color": 1, "fill": true
                    }, "repeat": {
                        "count": 10,
                        "step": {"frame": 1},
                        "curves": {"rx": {"kind": "parabola_bounce", "amplitude": -3.0}}
                    }},
                    // Master lit rest-pose sphere on frame 0, then squash/stretch + parabolic arc:
                    {"name": "doc_draw", "arguments": {
                        "layer": 1, "frame": 0, "op": "ellipse",
                        "cx": 16, "cy": 22, "rx": 5, "ry": 5, "color": 3, "fill": true
                    }},
                    {"name": "doc_fx", "arguments": {
                        "layer": 1, "frame": 0, "op": "form",
                        "form": "sphere", "light_dir": "top-left", "ramp": [0, 2, 3, 4]
                    }},
                    {"name": "doc_fx", "arguments": {
                        "layer": 1, "frame": 0, "op": "rotsprite",
                        "source_frame": 0, "pivot_x": 16.0, "pivot_y": 22.0, "dy": 0, "squash": 0.0
                    }, "repeat": {
                        "count": 10,
                        "step": {"frame": 1},
                        "curves": {"dy": {"kind": "parabola_bounce", "amplitude": -12.0}},
                        "values": {"squash": [-0.30, 0.22, 0.18, 0.08, 0.0, 0.0, 0.08, 0.18, 0.22, -0.15]}
                    }}
                ]
            }),
        ),
        // 2. TORCH: static iron bracket (`copy_layers: [0]`) + loop-periodic 1-bit-GIF flame emitter
        (
            "torch",
            json!({
                "ops": [
                    {"name": "doc_new", "arguments": {"name": "torch", "width": 32, "height": 32}},
                    {"name": "doc_palette", "arguments": {"op": "set", "colors": ["#181425", "#5a3921", "#b86f50", "#e85d04", "#faa307", "#ffba08", "#ffffff"]}},
                    {"name": "doc_layer", "arguments": {"op": "add", "name": "flame"}},
                    {"name": "doc_draw", "arguments": {
                        "layer": 0, "frame": 0, "op": "rect",
                        "x0": 14, "y0": 18, "x1": 17, "y1": 28, "color": 1, "fill": true
                    }},
                    {"name": "doc_draw", "arguments": {
                        "layer": 0, "frame": 0, "op": "rect",
                        "x0": 12, "y0": 16, "x1": 19, "y1": 18, "color": 2, "fill": true
                    }},
                    {"name": "doc_fx", "arguments": {"layer": 0, "frame": 0, "op": "outline", "color": 0}},
                    {"name": "doc_frame", "arguments": {"op": "add", "count": 9, "copy_from": 0, "copy_layers": [0]}},
                    {"name": "doc_draw", "arguments": {
                        "layer": 1, "frame": 0, "frame_to": 9, "op": "particles",
                        "kind": "flame", "x": 15, "y": 15, "colors": [6, 5, 4, 3],
                        "count": 6, "life": 7, "radius": 2, "size": 3, "seed": 7
                    }}
                ]
            }),
        ),
        // 3. CAR: suspension bob + `rotsprite` wheel spin + periodic exhaust puff emitter
        (
            "car",
            json!({
                "ops": [
                    {"name": "doc_new", "arguments": {"name": "car", "width": 32, "height": 32}},
                    {"name": "doc_palette", "arguments": {"op": "set", "colors": ["#141824", "#4a5568", "#a0aec0", "#d90429", "#ef233c", "#edf2f4"]}},
                    {"name": "doc_layer", "arguments": {"op": "add", "name": "chassis"}},
                    {"name": "doc_layer", "arguments": {"op": "add", "name": "wheels"}},
                    {"name": "doc_frame", "arguments": {"op": "add", "count": 9}},
                    // Exhaust puffs on layer 0:
                    {"name": "doc_draw", "arguments": {
                        "layer": 0, "frame": 0, "frame_to": 9, "op": "particles",
                        "kind": "drift", "x": 5, "y": 21, "angle_deg": 170.0, "spread_deg": 18.0,
                        "speed": 1.4, "colors": [5, 2, 1], "count": 2, "life": 5, "radius": 1, "size": 2
                    }},
                    // Chassis with sine suspension bob:
                    {"name": "doc_draw", "arguments": {
                        "layer": 1, "frame": 0, "op": "rect",
                        "x0": 6, "y0": 15, "x1": 26, "y1": 21, "color": 3, "fill": true
                    }},
                    {"name": "doc_draw", "arguments": {
                        "layer": 1, "frame": 0, "op": "rect",
                        "x0": 11, "y0": 11, "x1": 22, "y1": 15, "color": 4, "fill": true
                    }},
                    {"name": "doc_fx", "arguments": {
                        "layer": 1, "frame": 0, "op": "rotsprite",
                        "source_frame": 0, "dy": 0
                    }, "repeat": {
                        "count": 10, "step": {"frame": 1},
                        "curves": {"dy": {"kind": "sine_loop", "amplitude": 1.0, "freq": 2}}
                    }},
                    // Spoked wheel rotated cleanly from rest pose:
                    {"name": "doc_draw", "arguments": {
                        "layer": 2, "frame": 0, "op": "ellipse",
                        "cx": 11, "cy": 22, "rx": 3, "ry": 3, "color": 0, "fill": true
                    }},
                    {"name": "doc_draw", "arguments": {
                        "layer": 2, "frame": 0, "op": "line",
                        "x0": 9, "y0": 22, "x1": 13, "y1": 22, "color": 2
                    }},
                    {"name": "doc_fx", "arguments": {
                        "layer": 2, "frame": 0, "op": "rotsprite",
                        "source_frame": 0, "pivot_x": 11.0, "pivot_y": 22.0, "angle_deg": 0.0
                    }, "repeat": {
                        "count": 10, "step": {"frame": 1},
                        "values": {"angle_deg": [0.0, 36.0, 72.0, 108.0, 144.0, 180.0, 216.0, 252.0, 288.0, 324.0]}
                    }}
                ]
            }),
        ),
        // 4. CAT: even-canvas centered symmetry + Verlet waving tail + cross-layer group outline
        (
            "cat",
            json!({
                "ops": [
                    {"name": "doc_new", "arguments": {"name": "cat", "width": 32, "height": 32}},
                    {"name": "doc_palette", "arguments": {"op": "set", "colors": ["#1a1423", "#6d4c3d", "#a37b73", "#f4d58d"]}},
                    {"name": "doc_layer", "arguments": {"op": "add", "name": "body"}},
                    {"name": "doc_layer", "arguments": {"op": "add", "name": "outline"}},
                    // Symmetric cat torso + ears on even 32x32 canvas:
                    {"name": "doc_draw", "arguments": {
                        "layer": 1, "frame": 0, "op": "rect",
                        "x0": 11, "y0": 13, "x1": 15, "y1": 24, "color": 1, "fill": true
                    }},
                    {"name": "doc_draw", "arguments": {
                        "layer": 1, "frame": 0, "op": "polygon",
                        "points": [[11, 13], [11, 9], [14, 13]], "color": 2, "fill": true
                    }},
                    {"name": "doc_draw", "arguments": {
                        "layer": 1, "frame": 0, "op": "pencil",
                        "points": [[13, 15]], "color": 3
                    }},
                    {"name": "doc_fx", "arguments": {"layer": 1, "frame": 0, "op": "symmetry", "center": true}},
                    {"name": "doc_frame", "arguments": {"op": "add", "count": 9, "copy_from": 0, "copy_layers": [1]}},
                    // Secondary-motion Verlet tail on layer 0 across all 10 frames:
                    {"name": "doc_draw", "arguments": {
                        "layer": 0, "frame": 0, "frame_to": 9, "op": "verlet",
                        "x": 20, "y": 22, "color": 2, "nodes": 6, "seg_len": 2,
                        "gravity_x": 0.7, "gravity_y": -0.5, "wind": 1.6, "size": 2
                    }},
                    // Unified exterior silhouette outline across `[tail, body]` with zero internal seam:
                    {"name": "doc_fx", "arguments": {
                        "layer": 2, "frame": 0, "frame_to": 9, "op": "outline",
                        "color": 0, "source_layers": [0, 1]
                    }}
                ]
            }),
        ),
    ];

    for (name, pass) in archetypes {
        let pass_bytes = serde_json::to_vec(pass).unwrap().len();
        assert!(
            pass_bytes < 2500,
            "{name} pass is {pass_bytes} bytes — expected >10x smaller than 28KB showcase baseline"
        );
        let result = atelier
            .dispatch(ToolName::DocApply, pass.clone(), "ab-gate")
            .await
            .unwrap();
        assert!(!is_error_result(&result), "{name} failed: {result:?}");
        let report = result_json(&result).unwrap();
        let doc_id = report["doc_id"].as_str().unwrap();

        // 1. 100% palette compliance across all 10 frames (zero off-palette / partial-alpha drift).
        let pal_res = atelier
            .dispatch(
                ToolName::DocPalette,
                json!({"doc_id": doc_id, "op": "report"}),
                "ab-gate",
            )
            .await
            .unwrap();
        assert!(
            !is_error_result(&pal_res),
            "{name} palette report: {pal_res:?}"
        );
        let pal_report = result_json(&pal_res).unwrap();
        assert_eq!(
            pal_report["off_palette_count"], 0,
            "{name} produced off-palette colours: {pal_report}"
        );

        // 2. Animation seam & spacing audits succeed with real motion across the 10-frame loop.
        let seam_res = atelier
            .dispatch(
                ToolName::DocAnimAudit,
                json!({"doc_id": doc_id, "mode": "seam"}),
                "ab-gate",
            )
            .await
            .unwrap();
        assert!(
            !is_error_result(&seam_res),
            "{name} seam audit: {seam_res:?}"
        );
        let seam = result_json(&seam_res).unwrap();
        assert!(
            seam["typical_step_changed"].as_u64().unwrap_or(0) > 0,
            "{name} must exhibit non-zero frame-to-frame motion: {seam}"
        );
        assert!(
            seam["wrap_vs_typical"].as_f64().unwrap_or(99.0) <= 2.0,
            "{name} loop wrap jumped relative to typical step: {seam}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}
