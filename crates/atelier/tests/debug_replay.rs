use atelier_core::document::Document;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const COIN: &str = include_str!("../../../docs/examples/coin.adsl");

fn cli(dir: &Path, name: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atelier"));
    cmd.current_dir(dir)
        .env("ATELIER_HOME", dir.join("store"))
        .env("ATELIER_LOG", "off")
        .args(["replay", name]);
    cmd
}

fn run(cmd: &mut Command, success: bool) -> Value {
    let result = cmd.arg("--json").output().unwrap();
    assert_eq!(result.status.success(), success, "{result:?}");
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn final_debug_pixels_and_timeline_match_regular_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for (name, src) in [
        ("sprite.adsl", COIN.to_owned()),
        (
            "sprite.recipe",
            atelier_studio::dsl::dsl_to_recipe(COIN, None).unwrap(),
        ),
    ] {
        fs::write(dir.join(name), format!("# note\n\n{src}")).unwrap();
        let mut cmd = cli(dir, name);
        let report = run(cmd.args(["--step", "5"]), true);
        assert_eq!(report["line"], 7);
        assert_eq!(report["tool"], "doc_paint_grid");
        assert_eq!(report["bounds"], json!([1, 1, 10, 10]));
        let out = format!("{name}.png");
        let report = run(
            cli(dir, name).args(["--step", "last", "--frame", "1", "--image-out", &out]),
            true,
        );
        assert_eq!(report["bounds"], Value::Null);
        assert_eq!(report["frame"], 1);
        assert_eq!(report["step"], 9);
        let saved = run(&mut cli(dir, name), true);
        let doc = Document::load(
            &dir.join("store/documents")
                .join(saved["doc_id"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(
            doc.flatten(1),
            image::open(dir.join(out)).unwrap().into_rgba8()
        );
        assert_eq!(
            report["durations_ms"],
            json!(
                doc.meta()
                    .frames
                    .iter()
                    .map(|f| f.duration_ms)
                    .collect::<Vec<_>>()
            )
        );
        assert_eq!(report["tags"], json!(doc.meta().tags));
    }
}

#[test]
fn navigation_and_errors_do_not_publish() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let name = "sprite.adsl";
    fs::write(dir.join(name), COIN).unwrap();
    let mut debug = cli(dir, name)
        .arg("--debug")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    debug
        .stdin
        .take()
        .unwrap()
        .write_all(b"n\nj 5\nback\njump 5\nq\n")
        .unwrap();
    let result = debug.wait_with_output().unwrap();
    assert!(result.status.success());
    let text = String::from_utf8(result.stdout).unwrap();
    let steps: Vec<_> = text
        .lines()
        .filter(|s| s.starts_with('['))
        .map(|s| &s[..5])
        .collect();
    assert_eq!(steps, ["[1/9]", "[2/9]", "[5/9]", "[4/9]", "[5/9]"]);
    for n in ["0", "10", "bad"] {
        assert_eq!(run(cli(dir, name).args(["--step", n]), false)["ok"], false);
    }
    for bad in ["not_an_op", "layer rename index=50 name=missing"] {
        fs::write(dir.join(name), format!("# note\nnew 4 4 cat\n\n{bad}\n")).unwrap();
        let report = run(cli(dir, name).args(["--step", "last"]), false);
        assert_eq!(report["line"], 4, "{report}");
        assert_eq!(report["step"], 2);
    }
    assert!(!dir.join("store/documents").exists());
}
