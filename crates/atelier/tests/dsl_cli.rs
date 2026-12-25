#![cfg(feature = "research")]
//! End-to-end CLI tests for `atelier dsl` (`encode`, `decode`, `score`,
//! `decompile`, `corrupt`) and `atelier replay <file.adsl>`.

use std::fs;
use std::process::Command;

use serde_json::Value;

#[test]
fn dsl_cli_encodes_decodes_replays_decompiles_scores_and_corrupts_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_atelier");
    let root = std::env::temp_dir().join(format!("atelier-dsl-cli-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let home = root.join("home");

    // 1. Author an animated 2-layer sprite directly in compact A-DSL (with one dead wipe op to prune)
    let adsl_path = root.join("torch.adsl");
    let raw_adsl = "\
new 24 24 torch
pal set #181425 #5a3921 #b86f50 #faa307 #ffffff
layer add name=flame
draw L0 F0 rect @box 2,2..20,20 color=1 +fill
draw L0 F0 clear_cel
draw L0 F0 rect @box 10,13..13,21 color=1 +fill
fx L0 F0 form form=cylinder-v light_dir=top-left ramp=[0,1,2]
frame add copy_from=0 copy_layers=[0] count=3
draw L1 F0..3 particles colors=[4,3,2] count=4 kind=flame life=4 radius=2 seed=3 size=2 x=11 y=12
";
    fs::write(&adsl_path, raw_adsl).unwrap();

    // 2. `atelier dsl encode --prune --json` prunes the dead `rect + clear_cel`
    let enc_out = Command::new(bin)
        .args(["dsl", "encode", "--prune", "--no-id", "--json"])
        .arg(&adsl_path)
        .output()
        .unwrap();
    assert!(
        enc_out.status.success(),
        "{}",
        String::from_utf8_lossy(&enc_out.stderr)
    );
    let enc_json: Value = serde_json::from_slice(&enc_out.stdout).unwrap();
    assert_eq!(enc_json["pruned_entries"], 1);
    let pruned_adsl = enc_json["dsl"].as_str().unwrap();
    let pruned_path = root.join("torch_pruned.adsl");
    fs::write(&pruned_path, pruned_adsl).unwrap();

    // 3. `atelier dsl decode` -> `.recipe` and `atelier replay <adsl> --export`
    let recipe_path = root.join("torch.recipe");
    let dec_out = Command::new(bin)
        .args(["dsl", "decode"])
        .arg(&pruned_path)
        .arg("--out")
        .arg(&recipe_path)
        .output()
        .unwrap();
    assert!(
        dec_out.status.success(),
        "{}",
        String::from_utf8_lossy(&dec_out.stderr)
    );
    assert!(recipe_path.is_file());

    let gif_adsl = root.join("from_adsl.gif");
    let gif_recipe = root.join("from_recipe.gif");
    for (src, gif) in [(&pruned_path, &gif_adsl), (&recipe_path, &gif_recipe)] {
        let rep = Command::new(bin)
            .args(["replay"])
            .arg(src)
            .arg("--home")
            .arg(&home)
            .arg("--export")
            .arg(gif)
            .args(["--scale", "2"])
            .output()
            .unwrap();
        assert!(
            rep.status.success(),
            "{}",
            String::from_utf8_lossy(&rep.stderr)
        );
    }
    assert_eq!(
        fs::read(&gif_adsl).unwrap(),
        fs::read(&gif_recipe).unwrap(),
        "replaying .adsl directly must match replaying decoded .recipe byte-for-byte"
    );

    // 4. Export a horizontal PNG spritesheet from the replayed document, then `atelier dsl decompile` it
    let list_out = Command::new(bin)
        .args(["library", "--json", "--home"])
        .arg(&home)
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let docs: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    let doc_id = docs["documents"][0]["doc_id"].as_str().unwrap();
    let short_id = &doc_id[..8];

    let sheet_png = root.join("sheet.png");
    let exp = Command::new(bin)
        .args([
            "call",
            "doc_export",
            &serde_json::json!({
                "doc_id": short_id,
                "op": "sheet",
                "scale": 1,
                "out_path": sheet_png,
            })
            .to_string(),
            "--home",
        ])
        .arg(&home)
        .output()
        .unwrap();
    assert!(exp.status.success());
    assert!(sheet_png.is_file());

    let decomp_path = root.join("decompiled.adsl");
    let decomp = Command::new(bin)
        .args(["dsl", "decompile"])
        .arg(&sheet_png)
        .args(["--tile-w", "24", "--tile-h", "24", "--out"])
        .arg(&decomp_path)
        .output()
        .unwrap();
    assert!(
        decomp.status.success(),
        "{}",
        String::from_utf8_lossy(&decomp.stderr)
    );

    // 5. `atelier dsl score` against frame 0 reference PNG
    let frame0_png = root.join("frame0.png");
    let look = Command::new(bin)
        .args([
            "call",
            "doc_look",
            &serde_json::json!({"doc_id": short_id, "frame": 0, "scale": 1}).to_string(),
            "--home",
        ])
        .arg(&home)
        .arg("--image-out")
        .arg(&frame0_png)
        .output()
        .unwrap();
    assert!(look.status.success());

    let score_out = Command::new(bin)
        .args(["dsl", "score"])
        .arg(&decomp_path)
        .arg("--ref")
        .arg(&frame0_png)
        .args([
            "--width",
            "24",
            "--height",
            "24",
            "--frames",
            "4",
            "--require-palette",
        ])
        .output()
        .unwrap();
    assert!(
        score_out.status.success(),
        "{}",
        String::from_utf8_lossy(&score_out.stderr)
    );
    let score: Value = serde_json::from_slice(&score_out.stdout).unwrap();
    assert_eq!(score["valid"], true);
    assert_eq!(score["r_exec"], 1.0);
    assert_eq!(score["r_sem"], 1.0);

    // 6. `atelier dsl corrupt --flaw orphan_specks` produces verified repair pair
    let corrupt_out = Command::new(bin)
        .args([
            "dsl",
            "corrupt",
            short_id,
            "--flaw",
            "orphan_specks",
            "--home",
        ])
        .arg(&home)
        .output()
        .unwrap();
    assert!(
        corrupt_out.status.success(),
        "{}",
        String::from_utf8_lossy(&corrupt_out.stderr)
    );
    let sample: Value = serde_json::from_slice(&corrupt_out.stdout).unwrap();
    assert!(
        sample["repaired_reward"]["total_reward"].as_f64().unwrap()
            > sample["corrupted_reward"]["total_reward"].as_f64().unwrap()
    );

    let _ = fs::remove_dir_all(&root);
}

fn check_layer_program(edits: &str, expected_error: Option<&str>) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("library");
    let coin = include_str!("../../../docs/examples/coin.adsl");
    fs::write(temp.path().join("coin.adsl"), format!("{coin}\n{edits}\n")).unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_atelier"))
            .current_dir(temp.path())
            .env("ATELIER_HOME", &home)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            expected_error.is_none(),
            "{args:?}: {output:?}"
        );
        output
    };

    let score = run(&["dsl", "score", "coin.adsl"]);
    assert!(!home.exists(), "scoring must stay in memory");
    let report: Value = serde_json::from_slice(&score.stdout).unwrap();
    assert_eq!(report["valid"], expected_error.is_none());
    assert_eq!(
        report["r_exec"],
        if expected_error.is_some() { 0.0 } else { 1.0 }
    );
    let replay = run(&["replay", "coin.adsl"]);
    let pack = run(&["pack", "coin.adsl", "--out", "atlas"]);
    if let Some(error) = expected_error {
        assert_eq!(report["total_reward"], 0.0);
        assert!(
            report["error"].as_str().unwrap().contains(error),
            "{report}"
        );
        for output in [replay, pack] {
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(error),
                "{output:?}"
            );
        }
    }
}

#[test]
fn score_replay_and_pack_agree_on_layer_name_bytes() {
    let error = Some("layer name is 1025 UTF-8 bytes");
    for op in ["add", "insert index=0", "rename index=0"] {
        for name in ["a".repeat(1024), "é".repeat(512)] {
            check_layer_program(&format!("layer {op} name=\"{name}\""), None);
            check_layer_program(&format!("layer {op} name=\"{name}x\""), error);
        }
    }

    // The duplicate's generated " copy" suffix consumes five bytes.
    for source in ["a".repeat(1019), "é".repeat(509) + "a"] {
        let duplicate =
            |name: &str| format!("layer rename index=0 name=\"{name}\"\nlayer duplicate index=0");
        check_layer_program(&duplicate(&source), None);
        check_layer_program(&duplicate(&(source + "x")), error);
    }
}

#[test]
fn score_replay_and_pack_agree_on_layer_count() {
    let full = "layer add\n".repeat(255); // The coin starts with one layer.
    check_layer_program(&format!("{full}layer rename index=0 name=full"), None);
    for op in ["add", "insert index=0", "duplicate index=0"] {
        check_layer_program(
            &format!("{full}layer {op}"),
            Some("document has 257 layers"),
        );
    }
}
