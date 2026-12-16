//! Exercise the same executable, asset paths and JSON output as a game build.
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const COIN: &str = include_str!("../../../docs/examples/coin.adsl");
const SPARK: &str = include_str!("../../../docs/examples/spark.json");
const PROJECT: &str = include_str!("../../../docs/examples/atelier.toml");

fn example() -> TempDir {
    let temp = tempdir().unwrap();
    for (name, text) in [
        ("coin.adsl", COIN),
        ("spark.json", SPARK),
        ("atelier.toml", PROJECT),
    ] {
        fs::write(temp.path().join(name), text).unwrap();
    }
    temp
}

fn cli(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atelier"));
    cmd.current_dir(dir)
        .env("ATELIER_HOME", dir.join("library"))
        .env("ATELIER_LOG", "off");
    cmd
}

fn call(dir: &Path, args: &[&str], ok: bool) -> Value {
    let output = cli(dir).args(args).arg("--json").output().unwrap();
    assert_eq!(output.status.success(), ok, "{args:?}: {output:?}");
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"))
}

fn run(dir: &Path, args: &[&str]) -> Value {
    call(dir, args, true)
}

#[test]
fn incremental_build_is_portable_and_invalidates_only_affected_assets() {
    let temp = example();
    let dir = temp.path();
    assert_eq!(run(dir, &["build"])["built"], json!(["coin", "spark"]));
    let bytes = |name: &str| fs::read(dir.join("generated").join(name)).unwrap();
    let names = [
        "coin.gif",
        "coin.png",
        "coin.tres",
        "coin.aseprite",
        "spark.png",
        "spark.json",
        "spark.apng",
    ];
    let before = names.map(bytes);
    let second = example();
    run(second.path(), &["build"]);
    for (name, expected) in names.iter().zip(&before) {
        assert_eq!(
            &fs::read(second.path().join("generated").join(name)).unwrap(),
            expected
        );
    }
    assert_eq!(run(dir, &["build"])["skipped"], json!(["coin", "spark"]));
    assert_eq!(
        run(dir, &["build", "--release"])["built"],
        json!(["coin", "spark"])
    );
    fs::remove_file(dir.join("generated/coin.tres")).unwrap();
    assert_eq!(run(dir, &["build"])["built"], json!(["coin"]));
    fs::write(dir.join("generated/spark.png"), b"stale").unwrap();
    assert_eq!(run(dir, &["build"])["built"], json!(["spark"]));
    assert_eq!(names.map(bytes), before);
    fs::write(dir.join("coin.adsl"), COIN.replace("#ffdd63", "#0099ff")).unwrap();
    assert_eq!(run(dir, &["build"])["built"], json!(["coin"]));
    assert_ne!(bytes("coin.gif"), before[0]);
    fs::write(
        dir.join("atelier.toml"),
        PROJECT.replace("scale = 1", "scale = 2"),
    )
    .unwrap();
    assert_eq!(run(dir, &["build"])["built"], json!(["coin"]));
    assert_eq!(
        image::image_dimensions(dir.join("generated/coin.png")).unwrap(),
        (96, 24)
    );
    assert!(!dir.join("library").exists());
}

#[test]
fn failures_preserve_outputs_and_protect_other_files() {
    let temp = example();
    let dir = temp.path();
    let out = dir.join("generated");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("spark.json"), "unrelated").unwrap();
    assert!(
        call(dir, &["build"], false)["error"]
            .as_str()
            .unwrap()
            .contains("unrelated")
    );
    assert_eq!(fs::read(out.join("spark.json")).unwrap(), b"unrelated");
    assert!(!out.join("coin.gif").exists());
    fs::remove_file(out.join("spark.json")).unwrap();
    run(dir, &["build"]);
    let before = fs::read(out.join("coin.gif")).unwrap();
    fs::write(dir.join("coin.adsl"), COIN.replace("#ffdd63", "#0099ff")).unwrap();
    fs::write(dir.join("spark.json"), "{").unwrap();
    let error = call(dir, &["build"], false);
    assert!(error["error"].as_str().unwrap().contains("spark.json"));
    assert_eq!(fs::read(out.join("coin.gif")).unwrap(), before);
    fs::write(dir.join("spark.json"), SPARK).unwrap();
    for text in [
        PROJECT.replace("version = 1", "version = 2"),
        PROJECT.replace("scale = 1", "scle = 1"),
        PROJECT.replace("godot", "godot\", \"png"),
        PROJECT.replace("\"spark\"", "\"Coin\""),
        PROJECT.replace("spark.json", "../spark.json"),
        PROJECT.replace("generated", "../other"),
        PROJECT.replace("generated", ".git/other"),
    ] {
        fs::write(dir.join("atelier.toml"), text).unwrap();
        call(dir, &["build"], false);
    }
    assert_eq!(fs::read(out.join("coin.gif")).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn manifest_rejects_symlinked_paths() {
    let dir = example();
    let outside = tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("generated")).unwrap();
    call(dir.path(), &["build"], false);
    assert_eq!(outside.path().read_dir().unwrap().count(), 0);
}

// Always reap the process even if an assertion fails or the watcher hangs.
struct Watcher(Child);
impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn watch_recovers_from_a_broken_source_without_an_output_loop() {
    let temp = example();
    let dir = temp.path();
    let mut child = Watcher(
        cli(dir)
            .args(["build", "--watch", "--json"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let stdout = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx
                .send(serde_json::from_str::<Value>(&line).unwrap())
                .is_err()
            {
                break;
            }
        }
    });
    let next = || rx.recv_timeout(Duration::from_secs(15)).unwrap();
    assert_eq!(next()["built"], json!(["coin", "spark"]));
    let before = fs::read(dir.join("generated/coin.gif")).unwrap();
    fs::write(dir.join("coin.adsl"), "bad").unwrap();
    assert_eq!(next()["ok"], false);
    assert_eq!(fs::read(dir.join("generated/coin.gif")).unwrap(), before);
    fs::write(dir.join("coin.adsl"), COIN.replace("#ffdd63", "#ff2211")).unwrap();
    assert_eq!(next()["built"], json!(["coin"]));
    assert_ne!(fs::read(dir.join("generated/coin.gif")).unwrap(), before);
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(800)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    drop(child);
    reader.join().unwrap();
}

#[test]
fn corrupted_inventory_does_not_remove_arbitrary_files() {
    let temp = example();
    let dir = temp.path();
    run(dir, &["build"]);
    let out = dir.join("generated");
    let path = out.join(".atelier-build.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let bytes = b"notes";
    fs::write(out.join("notes.txt"), bytes).unwrap();
    record["items"]["coin"]["files"]["notes.txt"] = json!(blake3::hash(bytes).to_hex().as_str());
    fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
    call(dir, &["build"], false);
    assert_eq!(fs::read(out.join("notes.txt")).unwrap(), bytes);
}

#[test]
fn project_accepts_unicode_names_and_rejects_reserved_device_names() {
    let temp = example();
    let dir = temp.path();
    fs::write(
        dir.join("atelier.toml"),
        PROJECT.replace("\"coin\"", "\"金貨\""),
    )
    .unwrap();
    run(dir, &["build"]);
    assert!(dir.join("generated/金貨.png").is_file());
    fs::write(
        dir.join("atelier.toml"),
        PROJECT.replace("\"coin\"", "\"con\""),
    )
    .unwrap();
    call(dir, &["build"], false);
    assert!(dir.join("generated/金貨.png").is_file());
}
