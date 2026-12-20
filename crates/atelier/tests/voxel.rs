//! Explicit installation controls CLI, MCP discovery and generated game assets together.
use serde_json::Value;
use std::process::Command;

fn cli(dir: &std::path::Path, args: &[&str], ok: bool) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .current_dir(dir)
        .env("ATELIER_HOME", dir.join("store"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        ok,
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn voxel_requires_an_explicit_install() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let enabled = cfg!(feature = "voxel");
    for args in [
        &["tools", "--schema", "doc_draw"][..],
        &["--help"],
        &["skills"],
        &["completions", "bash"],
    ] {
        assert_eq!(cli(dir, args, true).contains("voxel"), enabled, "{args:?}");
    }
    cli(dir, &["voxel", "--help"], enabled);
    cli(dir, &["skills", "show", "voxel"], enabled);
    cli(dir, &["skills", "install", "--dir", "guides"], true);
    assert_eq!(dir.join("guides/atelier-voxel/SKILL.md").is_file(), enabled);
    let doctor: Value = serde_json::from_str(&cli(dir, &["doctor", "--json"], true)).unwrap();
    assert_eq!(doctor["demos"], if enabled { 5 } else { 4 });
    if !enabled {
        cli(dir, &["demo", "sprig"], false);
        cli(
            dir,
            &[
                "apply",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../showcase/projects/sprig/sprig.json"
                ),
            ],
            false,
        );
        assert_eq!(
            serde_json::from_str::<Value>(&cli(dir, &["list", "--json"], true)).unwrap()["count"],
            0
        );
    }
}

#[cfg(feature = "voxel")]
#[test]
fn character_sources_and_expanded_passes_share_the_art_pipeline() {
    use serde_json::json;
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut hero = json!({
        "op":"voxel_character","name":"finch","width":32,"height":32,"directions":8,
        "model":{"x":16,"y":21,"boxes":[[-2,-1,0,4,2,4,0,"body"]],
            "colors":[0,1,2],"rig":{"joints":{"body":[[0,0,0,0],[1,0,0,2]]}}},
        "palette":["#425466","#76bbee","#ffffe0"], "outline":0,
        "sockets":{"hat":"body"},"collision":[-4,-2,8,4],
        "animations":{"fly":{"frames":2,"duration_ms":85,"events":{"1":["flap"]}}}
    });
    fs::write(dir.join("finch.json"), hero.to_string()).unwrap();
    let generate = ["voxel", "finch.json", "--out", "pass.json", "--json"];
    cli(dir, &generate, true);
    cli(dir, &generate, false);
    cli(
        dir,
        &[
            "pack",
            "finch.json",
            "pass.json",
            "--out",
            "art",
            "--trim",
            "--deduplicate",
        ],
        true,
    );
    let atlas: Value = serde_json::from_slice(&fs::read(dir.join("art.json")).unwrap()).unwrap();
    let a = &atlas["sprites"]["finch"];
    assert_eq!(*a, atlas["sprites"]["pass"]);
    assert_eq!(a["frames"].as_array().unwrap().len(), 16);
    assert_eq!(a["tags"][7]["name"], "fly_se");
    let f = &a["frames"][15];
    assert_eq!(f["duration_ms"], 85);
    assert_eq!(f["game"]["pivot"], json!([16, 21]));
    assert_eq!(f["game"]["boxes"]["feet"], json!([12, 19, 8, 4]));
    assert_eq!(f["game"]["sockets"]["hat"], json!([16, 19]));
    assert_eq!(f["game"]["events"], json!(["flap"]));
    assert!(!dir.join("store").exists());
    hero.as_object_mut().unwrap().remove("op");
    let mut request = json!({"ops":[{"name":"voxel_character","arguments":hero}]});
    let args = ["call", "doc_apply", "--file", "request.json"];
    fs::write(dir.join("request.json"), request.to_string()).unwrap();
    let report: Value = serde_json::from_str(&cli(dir, &args, true)).unwrap();
    let id = report["doc_id"].as_str().unwrap();
    let recipe =
        fs::read_to_string(dir.join("store/documents").join(id).join("doc.recipe")).unwrap();
    assert!(recipe.contains("doc_draw"));
    assert!(!recipe.contains("voxel_character"));
    request["doc_id"] = json!(id);
    fs::write(dir.join("request.json"), request.to_string()).unwrap();
    cli(dir, &args, false);
}

#[cfg(feature = "voxel")]
#[test]
fn oversized_pass_is_rejected_before_publishing_an_unreadable_file() {
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let joint = "a".repeat(48);
    let source = json!({
        "op":"voxel_character","name":"crowd","width":16,"height":16,"directions":8,
        "model":{"x":8,"y":12,"colors":["#112233","#445566","#778899"],
            "boxes":vec![json!([0,0,0,1,1,1,0,joint]);512],
            "rig":{"joints":{(joint):[[0,0,0,0]]}}},
        "animations":{"a":{"frames":1},"b":{"frames":1},"c":{"frames":1},"d":{"frames":1}}
    });
    std::fs::write(tmp.path().join("large.json"), source.to_string()).unwrap();
    let report = cli(
        tmp.path(),
        &["voxel", "large.json", "--out", "pass.json", "--json"],
        false,
    );
    assert!(report.contains("1 MiB"), "{report}");
    assert!(!tmp.path().join("pass.json").exists());
}
