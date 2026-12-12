//! A unique document-id prefix works on every call and never reaches the journal.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

fn call(home: &PathBuf, tool: &str, args: Value) -> (bool, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["call", tool, &args.to_string(), "--home"])
        .arg(home)
        .env("ATELIER_LOG", "off")
        .output()
        .unwrap();
    let report = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    (output.status.success(), report)
}

#[test]
fn short_ids_read_and_write_and_are_journaled_in_full() {
    let home = std::env::temp_dir().join(format!("atelier-short-ids-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let (ok, created) = call(&home, "doc_new", json!({"name":"d","width":4,"height":4}));
    assert!(ok, "{created}");
    let id = created["doc_id"].as_str().unwrap();
    let short = &id[..8];

    let (ok, info) = call(&home, "doc_info", json!({"doc_id": short}));
    assert!(ok, "{info}");
    assert_eq!(info["doc_id"], id, "results carry the full id");

    let (ok, drawn) = call(
        &home,
        "doc_draw",
        json!({"doc_id": short, "layer":0, "frame":0, "op":"fill_cel", "color":[1,2,3]}),
    );
    assert!(ok, "{drawn}");
    let journal = fs::read_to_string(home.join("documents").join(id).join("doc.recipe")).unwrap();
    assert!(
        journal
            .lines()
            .all(|line| line.contains(&format!("\"doc_id\":\"{id}\""))),
        "every call names the full id: {journal}"
    );
    assert!(!journal.contains(&format!("\"{short}\"")), "{journal}");

    let (ok, missing) = call(&home, "doc_info", json!({"doc_id":"00000000"}));
    assert!(!ok);
    assert!(
        missing["error"]
            .as_str()
            .unwrap()
            .contains("no document id starts with")
    );

    // `library --json` emits structured store listing
    let lib_json = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["library", "--json", "--home"])
        .arg(&home)
        .output()
        .unwrap();
    assert!(lib_json.status.success());
    assert!(
        lib_json.stderr.is_empty(),
        "CLI defaults to quiet stderr without ATELIER_LOG: {}",
        String::from_utf8_lossy(&lib_json.stderr)
    );
    let listed: Value = serde_json::from_slice(&lib_json.stdout).unwrap();
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["documents"][0]["doc_id"], id);

    // `replay <short> --show --color=never` resolves short prefix and emits no ANSI escapes
    let replay_out = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["replay", short, "--show", "--color=never", "--home"])
        .arg(&home)
        .output()
        .unwrap();
    assert!(
        replay_out.status.success(),
        "{}",
        String::from_utf8_lossy(&replay_out.stderr)
    );
    let shown = String::from_utf8(replay_out.stdout).unwrap();
    assert!(shown.contains("draw fill_cel"), "{shown}");
    assert!(
        !shown.contains("\x1b["),
        "--color=never must not emit ANSI escapes: {shown}"
    );
    assert!(shown.contains("██"), "{shown}");

    // `library pack <short>` resolves short prefix
    let pack_path = home.join("short.atelierpack");
    let packed = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["library", "pack", short, "--out"])
        .arg(&pack_path)
        .arg("--home")
        .arg(&home)
        .output()
        .unwrap();
    assert!(
        packed.status.success(),
        "{}",
        String::from_utf8_lossy(&packed.stderr)
    );
    assert!(pack_path.is_file());

    // Damage the document so `library reset <short>` can recover it via short prefix
    fs::write(
        home.join("documents").join(id).join("doc.json"),
        b"{broken json",
    )
    .unwrap();
    let reset = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["library", "reset", short, "--yes", "--home"])
        .arg(&home)
        .output()
        .unwrap();
    assert!(
        reset.status.success(),
        "{}",
        String::from_utf8_lossy(&reset.stderr)
    );

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn every_cli_subcommand_supports_help_zero_and_structured_tools_and_completions() {
    let bin = env!("CARGO_BIN_EXE_atelier");
    let help_invocations: &[&[&str]] = &[
        &["--help"],
        &["install", "--help"],
        &["status", "--help"],
        &["connect", "--help"],
        &["uninstall", "--help"],
        &["library", "--help"],
        &["library", "verify", "--help"],
        &["library", "pack", "--help"],
        &["library", "unpack", "--help"],
        &["library", "rm", "--help"],
        &["library", "reset", "--help"],
        &["replay", "--help"],
        &["apply", "--help"],
        &["call", "--help"],
        &["init", "--help"],
        &["tools", "--help"],
        &["skills", "--help"],
        &["skills", "install", "--help"],
        &["skills", "show", "--help"],
        &["dsl", "--help"],
        &["dsl", "encode", "--help"],
        &["dsl", "decode", "--help"],
        #[cfg(feature = "research")]
        &["dsl", "score", "--help"],
        #[cfg(feature = "research")]
        &["dsl", "decompile", "--help"],
        #[cfg(feature = "research")]
        &["dsl", "corrupt", "--help"],
        &["completions", "--help"],
    ];
    for args in help_invocations {
        let out = Command::new(bin).args(*args).output().unwrap();
        assert!(
            out.status.success(),
            "`atelier {}` failed with {:?}: {}",
            args.join(" "),
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !out.stdout.is_empty(),
            "`atelier {}` printed nothing to stdout",
            args.join(" ")
        );
    }

    // `tools --bogus` exits 2 rather than silently returning plain text
    let bogus = Command::new(bin)
        .args(["tools", "--bogus"])
        .output()
        .unwrap();
    assert_eq!(bogus.status.code(), Some(2));

    // `tools --json` emits valid JSON array of tool definitions
    let tools_json = Command::new(bin)
        .args(["tools", "--json"])
        .output()
        .unwrap();
    assert!(tools_json.status.success());
    let parsed: Value = serde_json::from_slice(&tools_json.stdout).unwrap();
    assert!(
        parsed.as_array().is_some_and(|arr| arr.len() >= 25),
        "tools --json should return all registered tools"
    );

    // `completions bash|zsh|fish` exit 0
    for shell in ["bash", "zsh", "fish"] {
        let comp = Command::new(bin)
            .args(["completions", shell])
            .output()
            .unwrap();
        assert!(comp.status.success(), "{shell}");
        assert!(
            String::from_utf8_lossy(&comp.stdout).contains("doc_new"),
            "{shell}"
        );
    }
}
