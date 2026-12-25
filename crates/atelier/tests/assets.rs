//! Exercise the same executable, asset paths and JSON output as a game build.
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use atelier_core::document::Document;
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const COIN: &str = include_str!("../../../docs/examples/coin.adsl");
const SPARK: &str = include_str!("../../../docs/examples/spark.json");
const PROJECT: &str = include_str!("../../../docs/examples/atelier.toml");
const TORCH: &str = include_str!("../../../showcase/replays/opus-5.5-xhigh/torch.recipe");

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
    let config = dir.join("atelier.toml");
    fs::write(&config, VARIANTS).unwrap();
    assert_eq!(next()["built"], json!(["gold", "silver"]));
    fs::write(&config, VARIANTS.replace("#bfcee5", "#309922")).unwrap();
    assert_eq!(next()["built"], json!(["silver"]));
    fs::write(&config, GAME).unwrap();
    assert_eq!(next()["built"], json!(["coin", "silver", "spark", "items"]));
    let page = || fs::read(dir.join("generated/items-0.png")).unwrap();
    let before = page();
    fs::write(&config, GAME.replace("#f1f9ff", "#209972")).unwrap();
    assert_eq!(next()["built"], json!(["silver", "items"]));
    assert_ne!(page(), before);
    drop(child);
    reader.join().unwrap();
}

#[test]
fn pack_keeps_durations_tags_and_blank_frames_across_pages() {
    let temp = example();
    let dir = temp.path();
    let source = "new 4 4 test\nframe add count=3 duration_ms=75\ngrid L0 F0 @1,1 R:#ff0000 | R\ngrid L0 F1 @2,3 R:#ff0000 | R\ngrid L0 F3 @0,0 B:#0000ff | BB/BB\ntag 0..3 walk\n";
    fs::create_dir(dir.join("art")).unwrap();
    fs::write(dir.join("art/test.adsl"), source).unwrap();
    fs::write(dir.join("art/coin.adsl"), COIN).unwrap();
    let args = [
        "pack",
        "art",
        "--out",
        "textures/page",
        "--max-size",
        "16",
        "--power-of-two",
        "--padding",
        "1",
        "--extrude",
        "1",
        "--trim",
        "--deduplicate",
    ];
    let r = run(dir, &args);
    let pages = r["pages"].as_array().unwrap();
    assert!(pages.len() > 1);
    let index = dir.join("textures/page.json");
    let bytes = fs::read(&index).unwrap();
    let data: Value = serde_json::from_slice(&bytes).unwrap();
    let test = &data["sprites"]["test"];
    assert_eq!(test["tags"][0]["name"], "walk");
    assert_eq!(test["frames"][0]["rect"], test["frames"][1]["rect"]);
    assert_eq!(test["frames"][0]["page"], test["frames"][1]["page"]);
    assert_eq!(test["frames"][1]["offset"], json!([2, 3]));
    assert_eq!(test["frames"][0]["duration_ms"], 100);
    assert_eq!(test["frames"][1]["duration_ms"], 75);
    assert_eq!(test["frames"].as_array().unwrap().len(), 4);
    let before = pages
        .iter()
        .map(|p| fs::read(dir.join("textures").join(p["file"].as_str().unwrap())).unwrap())
        .collect::<Vec<_>>();
    let q = run(dir, &args);
    assert_eq!(r, q);
    assert_eq!(bytes, fs::read(&index).unwrap());
    for (p, b) in pages.iter().zip(before) {
        assert_eq!(
            fs::read(dir.join("textures").join(p["file"].as_str().unwrap())).unwrap(),
            b
        );
    }
    let failure = call(
        dir,
        &["pack", "art", "--out", "textures/page", "--max-size", "4"],
        false,
    );
    assert!(failure["error"].as_str().unwrap().contains("coin frame 0"));
    assert_eq!(bytes, fs::read(&index).unwrap());
    run(dir, &["pack", "art", "--out", "textures/page"]);
    assert!(!dir.join("textures/page-1.png").exists());
}

#[test]
fn train_fits_a_single_bounded_page() {
    let dir = tempdir().unwrap();
    let r = run(
        dir.path(),
        &[
            "pack",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../showcase/projects/the-saffron-line/the-saffron-line.json"
            ),
            "--out",
            "train",
            "--padding",
            "2",
        ],
    );
    assert_eq!(r["frames"], 48);
    assert_eq!(
        r["pages"],
        json!([{"file":"train-0.png","width":1924,"height":368}])
    );
}

fn stored(dir: &Path, id: &Value) -> Document {
    Document::load(&dir.join("library/documents").join(id.as_str().unwrap())).unwrap()
}

#[test]
fn imports_replay_identically_without_source_files() {
    let temp = example();
    let dir = temp.path();
    fs::write(dir.join("torch.recipe"), TORCH).unwrap();
    fs::write(
        dir.join("atelier.toml"),
        PROJECT
            .replace("coin.adsl", "torch.recipe")
            .replace("\"godot\"", "\"godot\", \"apng\""),
    )
    .unwrap();
    run(dir, &["build"]);
    let origin = run(dir, &["replay", "torch.recipe"]);
    let original = stored(dir, &origin["doc_id"]);
    for ext in ["aseprite", "apng", "gif"] {
        let file = format!("generated/coin.{ext}");
        let imported = run(dir, &["import", &file]);
        let id = &imported["doc_id"];
        let a = stored(dir, id);
        assert_eq!(a.meta().frames.len(), 10);
        if ext == "aseprite" {
            assert_eq!(json!(original.meta().tags), json!(a.meta().tags));
            assert_eq!(json!(original.meta().layers), json!(a.meta().layers));
            assert_eq!(original.meta().palette, a.meta().palette);
        }
        fs::remove_file(dir.join(&file)).unwrap();
        let journal = dir
            .join("library/documents")
            .join(id.as_str().unwrap())
            .join("doc.recipe");
        let dest = tempdir().unwrap();
        let replay = run(dest.path(), &["replay", journal.to_str().unwrap()]);
        let b = stored(dest.path(), &replay["doc_id"]);
        assert_eq!(json!(a.meta().frames), json!(b.meta().frames));
        assert_eq!(json!(a.meta().layers), json!(b.meta().layers));
        assert_eq!(json!(a.meta().tags), json!(b.meta().tags));
        assert_eq!(a.meta().palette, b.meta().palette);
        for i in 0..10 {
            assert_eq!(a.flatten(i), b.flatten(i));
            assert_eq!(a.flatten(i), original.flatten(i), "{ext} frame {i}");
        }
        assert_eq!(run(dest.path(), &["library", "verify"])["ok"], true);
    }
}

#[test]
fn grid_preview_is_read_only_and_color_key_is_opt_in() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let mut sheet = RgbaImage::new(8, 8);
    for (x, y, r) in [(1, 1, 10), (5, 1, 20), (1, 5, 30), (5, 5, 40)] {
        sheet.put_pixel(x, y, Rgba([r, 100, 200, 255]));
    }
    let path = dir.join("grid.png");
    sheet.save(&path).unwrap();
    let before = fs::read(&path).unwrap();
    let preview = run(
        dir,
        &["import", "grid.png", "--auto", "--preview", "plan.png"],
    );
    assert_eq!(preview["frames"], 4);
    assert_eq!(preview["width"], 4);
    assert!(preview.get("doc_id").is_none());
    assert!(!dir.join("library").exists());
    call(
        dir,
        &["import", "grid.png", "--tile-w", "3", "--tile-h", "4"],
        false,
    );
    call(dir, &["import", "grid.png", "--preview", "grid.png"], false);
    fs::write(dir.join("bad.ase"), b"no header").unwrap();
    call(dir, &["import", "bad.ase"], false);
    assert!(!dir.join("library").exists());
    let raw = run(
        dir,
        &[
            "import",
            "grid.png",
            "--tile-w",
            "4",
            "--tile-h",
            "4",
            "--duration-ms",
            "88",
        ],
    );
    let ordinary = stored(dir, &raw["doc_id"]);
    assert_eq!(ordinary.meta().frames[2].duration_ms, 88);
    for i in 0..4 {
        assert_eq!(ordinary.flatten(i).get_pixel(1, 1)[0], (i as u8 + 1) * 10);
    }
    let cleared = run(
        dir,
        &["import", "grid.png", "--auto", "--transparent", "#0a64c8"],
    );
    let cleaned = stored(dir, &cleared["doc_id"]);
    assert_eq!(cleaned.flatten(0).get_pixel(1, 1)[3], 0);
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn an_atlas_beside_its_sources_never_packs_its_own_pages() {
    let temp = example();
    let dir = temp.path();
    let first = run(dir, &["pack", ".", "--out", "items"]);
    assert_eq!(first["sprites"], 1);
    assert_eq!(run(dir, &["pack", ".", "--out", "items"]), first);
    let before = fs::read(dir.join("items-0.png")).unwrap();
    call(dir, &["pack", "items-0.png", "--out", "items"], false);
    assert_eq!(fs::read(dir.join("items-0.png")).unwrap(), before);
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
fn opaque_strip_preview_preserves_grid_shape_and_high_color_import_keeps_rgba() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let strip = RgbaImage::from_pixel(32, 8, Rgba([11, 22, 33, 255]));
    strip.save(dir.join("strip.png")).unwrap();
    let p = run(
        dir,
        &["import", "strip.png", "--auto", "--preview", "view.png"],
    );
    assert_eq!(p["grid"], json!({"columns":4,"rows":1}));
    assert_eq!(
        image::image_dimensions(dir.join("view.png")).unwrap(),
        (37, 10)
    );
    let gradient = RgbaImage::from_fn(32, 32, |x, y| Rgba([x as u8, y as u8, 42, 137]));
    gradient.save(dir.join("many.png")).unwrap();
    let imported = run(dir, &["import", "many.png"]);
    assert_eq!(imported["palette"], 0);
    assert!(!imported["warnings"].as_array().unwrap().is_empty());
    assert_eq!(stored(dir, &imported["doc_id"]).cel_full(0, 0), gradient);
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

#[test]
fn diff_is_exact_and_never_overwrites_art() {
    let tmp = example();
    let d = tmp.path();
    let compare = |a: &str, b: &str, status| {
        let result = cli(d)
            .args(["diff", a, b, "--out", "report", "--json"])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(status), "{result:?}");
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let mut im = RgbaImage::new(5, 4);
    im.save(d.join("a.png")).unwrap();
    im.put_pixel(4, 1, Rgba([1, 2, 3, 0]));
    im.save(d.join("b.png")).unwrap();
    assert_eq!(compare("a.png", "b.png", 0)["equal"], true);
    assert!(!d.join("report").exists());
    im.put_pixel(4, 1, Rgba([1, 2, 3, 1]));
    im.save(d.join("b.png")).unwrap();
    let report = compare("a.png", "b.png", 1);
    assert_eq!(report["version"], 1);
    assert_eq!(report["first_difference"], 0);
    assert_eq!(report["changed_pixels"], 1);
    assert_eq!(report["changes"][0]["bounds"], json!([4, 1, 1, 1]));
    let mask = image::open(d.join("report/0000-diff.png"))
        .unwrap()
        .into_rgba8();
    assert_eq!(mask.pixels().filter(|p| p[3] > 0).count(), 1);
    assert_eq!(compare("a.png", "b.png", 2)["ok"], false);
    fs::write(d.join("bad.gif"), b"bad").unwrap();
    assert_eq!(compare("bad.gif", "a.png", 2)["ok"], false);
    assert!(!d.join("library").exists());
}

#[test]
fn diff_separates_timing_missing_frames_and_canvas_size() {
    let tmp = example();
    let d = tmp.path();
    run(d, &["build"]);
    for (src, dest) in [
        ("spark.json", "generated/spark.apng"),
        ("coin.adsl", "generated/coin.gif"),
    ] {
        assert_eq!(run(d, &["diff", src, dest])["equal"], true);
    }
    let change = |program: &str| {
        fs::write(d.join("other.adsl"), program).unwrap();
        call(d, &["diff", "coin.adsl", "other.adsl"], false)
    };
    let time = change(&COIN.replace("duration_ms=100", "duration_ms=230"));
    assert_eq!(time["first_difference"], 1);
    assert_eq!(time["changes"][0]["duration_ms"], json!([100, 230]));
    assert_eq!(time["changed_pixels"], 0);
    assert_eq!(time["timing_changed"], true);
    let extra = change(&COIN.replace("count=3", "count=4"));
    assert_eq!(extra["changes"][0]["missing"], "before");
    assert_eq!(extra["first_difference"], 4);
    assert_eq!(extra["timing_changed"], false);
    let size = change(&COIN.replace("12 12", "15 12"));
    assert_eq!(size["dimensions_changed"], true);
    assert_eq!(size["changed_pixels"], 0);
    assert!(!d.join("library").exists());
}

const VARIANTS: &str = include_str!("../../../docs/examples/variants.toml");

#[test]
fn named_palettes_only_rebuild_their_dependents() {
    let temp = example();
    let dir = temp.path();
    let config = dir.join("atelier.toml");
    fs::write(&config, VARIANTS).unwrap();
    let out = dir.join("generated/variants");
    let gold = || fs::read(out.join("gold.gif")).unwrap();
    let silver = || fs::read(out.join("silver.gif")).unwrap();
    let names = json!(["gold", "silver"]);
    assert_eq!(run(dir, &["build"])["built"], names);
    let before = (gold(), silver());
    assert_ne!(before.0, before.1);
    assert_eq!(run(dir, &["build"])["skipped"], names);
    let compare = run(
        dir,
        &[
            "diff",
            "generated/variants/silver.gif",
            "generated/variants/silver.aseprite",
        ],
    );
    assert_eq!(compare["equal"], true);
    let sheet = |name: &str| {
        fs::read_to_string(out.join(format!("{name}.json")))
            .unwrap()
            .replace(name, "coin")
    };
    assert_eq!(sheet("gold"), sheet("silver"));
    for invalid in [
        VARIANTS.replace("#bfcee5", "blue"),
        VARIANTS.replace("palette = \"silver\"", "palette = \"missing\""),
        VARIANTS.replace("name = \"silver\"", "name = \"Gold\""),
        VARIANTS.replace("#9c482b", "#FFDD63"),
        format!("{VARIANTS}\n[palettes.Silver]\n\"#ffffff\"=\"#010203\""),
    ] {
        fs::write(&config, invalid).unwrap();
        assert_eq!(call(dir, &["build"], false)["ok"], false);
        assert_eq!((gold(), silver()), before);
    }
    let changed = VARIANTS.replace("#bfcee5", "#00ff69");
    fs::write(&config, &changed).unwrap();
    let report = run(dir, &["build"]);
    assert_eq!(report["built"], json!(["silver"]));
    assert_eq!(report["skipped"], json!(["gold"]));
    assert_eq!(gold(), before.0);
    assert_ne!(silver(), before.1);
    assert_eq!(fs::read_to_string(dir.join("coin.adsl")).unwrap(), COIN);
    fs::write(dir.join("coin.adsl"), COIN.replace("#482238", "#110055")).unwrap();
    assert_eq!(run(dir, &["build"])["built"], names);
    fs::write(
        &config,
        changed
            .split("name = \"silver\"")
            .next()
            .unwrap()
            .trim_end()
            .trim_end_matches("[[assets]]"),
    )
    .unwrap();
    run(dir, &["build"]);
    assert!(!out.join("silver.gif").exists());
    assert!(out.join("gold.gif").exists());
    assert!(!dir.join("library").exists());
}

#[test]
fn diff_compares_clip_contracts_without_changing_flat_export_checks() {
    let tmp = example();
    let d = tmp.path();
    let finch = include_str!("../../../integrations/fixtures/src/finch.adsl");
    fs::write(d.join("a.adsl"), finch).unwrap();
    let change = |program: &str| {
        fs::write(d.join("b.adsl"), program).unwrap();
        call(d, &["diff", "a.adsl", "b.adsl"], false)
    };
    let report = change(&finch.replace("direction=pingpong", "direction=reverse"));
    assert_eq!(report["equal"], false);
    assert_eq!(report["changed_pixels"], 0);
    assert!(report["first_difference"].is_null());
    let edit = &report["tag_changes"][0];
    assert_eq!(edit["name"], "glide");
    assert_eq!(edit["before"]["loop_ms"], 420);
    assert_eq!(edit["after"]["loop_ms"], 340);
    assert_eq!(edit["after"]["direction"], "reverse");
    assert_eq!(
        run(d, &["diff", "a.adsl", "b.adsl", "--render-only"])["equal"],
        true
    );
    let result = cli(d)
        .args(["diff", "a.adsl", "b.adsl", "--out", "tags"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(text.contains("420 ms") && text.contains("340 ms") && !text.contains("null"));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(d.join("tags/tags.json")).unwrap()).unwrap(),
        report["tag_changes"]
    );
    let rename = change(&finch.replace("hover", "float"));
    assert_eq!(rename["tag_changes"].as_array().unwrap().len(), 2);
    assert!(rename["tag_changes"][0]["before"].is_null());
    assert!(rename["tag_changes"][1]["after"].is_null());
    assert_eq!(
        change(&finch.replace("0..2 glide", "1..2 glide"))["tag_changes"][0]["after"]["loop_ms"],
        240
    );
    let dropped = change(&format!("{finch}\ntag 0..0 hover\n"));
    assert_eq!(dropped["tag_changes"][0]["occurrence"], 1);
    run(d, &["build"]);
    assert_eq!(
        run(d, &["diff", "coin.adsl", "generated/coin.gif"])["tags_compared"],
        false
    );
    assert!(
        call(
            d,
            &["diff", "coin.adsl", "generated/coin.gif", "--playback"],
            false
        )["tag_changes"][0]["after"]
            .is_null()
    );
    assert_eq!(
        run(d, &["diff", "coin.adsl", "generated/coin.aseprite"])["tags_compared"],
        true
    );
}

const GAME: &str = include_str!("../../../docs/examples/game.toml");

#[test]
fn project_atlas_uses_named_assets_and_invalidates_only_dependent_pages() {
    let temp = example();
    let d = temp.path();
    let cfg = d.join("atelier.toml");
    let config = format!("{GAME}\n[[atlases]]\nname=\"extra\"\nassets=[\"spark\"]\n");
    fs::write(&cfg, &config).unwrap();
    let all = json!(["coin", "silver", "spark", "items", "extra"]);
    assert_eq!(run(d, &["build"])["built"], all);
    let out = d.join("generated");
    let page = || fs::read(out.join("items-0.png")).unwrap();
    let index: Value = serde_json::from_slice(&fs::read(out.join("items.json")).unwrap()).unwrap();
    assert_eq!(index["sprites"]["silver"]["tags"][0]["name"], "spin");
    assert_eq!(
        index["sprites"]["spark"]["frames"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(index["sprites"]["coin"]["source_size"], json!([12, 12]));
    let bytes = page();
    assert_eq!(run(d, &["build"])["skipped"], all);
    fs::write(out.join("items-0.png"), b"stale").unwrap();
    assert_eq!(run(d, &["build"])["built"], json!(["items"]));
    assert_eq!(bytes, page());
    fs::write(&cfg, config.replace("#bfcee5", "#00abab")).unwrap();
    let changed = run(d, &["build"]);
    assert_eq!(changed["built"], json!(["silver", "items"]));
    assert_eq!(changed["skipped"], json!(["coin", "spark", "extra"]));
    assert_ne!(bytes, page());
    let fresh = page();
    let preview = fs::read(out.join("silver.gif")).unwrap();
    let rejected = |manifest: &str| {
        fs::write(&cfg, manifest).unwrap();
        let result = call(d, &["build"], false);
        assert_eq!(result["ok"], false);
        assert_eq!(fresh, page());
        assert_eq!(preview, fs::read(out.join("silver.gif")).unwrap());
        result
    };
    for bad in [
        config.replace("256", "4"),
        config.replace("\"extra\"", "\"Items\""),
        config.replace("[\"spark\"]", "[\"spark\",\"spark\"]"),
        config.replace("[\"spark\"]", "[\"absent\"]"),
    ] {
        rejected(&bad);
    }
    // Claim the first atlas page directly, keeping all member references valid.
    let collision =
        format!("{config}\n[[assets]]\nname=\"items-0\"\nsource=\"coin.adsl\"\nexport=[\"png\"]\n");
    let lines: Vec<_> = collision.lines().collect();
    for newline in ["\n", "\r\n"] {
        assert_eq!(
            rejected(&lines.join(newline))["error"],
            "atlas name or page collision: items"
        );
    }
    fs::write(&cfg, config.replace("256", "16")).unwrap();
    run(d, &["build"]);
    assert!(out.join("items-1.png").exists());
    fs::write(&cfg, &config).unwrap();
    run(d, &["build"]);
    assert!(!out.join("items-1.png").exists());
    assert_eq!(page(), bytes);
    fs::write(&cfg, PROJECT).unwrap();
    run(d, &["build"]);
    assert!(!out.join("items-0.png").exists());
    assert!(!out.join("extra.json").exists());
}

#[test]
fn packed_project_matches_direct_pack_and_protects_unrelated_files() {
    let tmp = example();
    let d = tmp.path();
    let source = format!(
        "{COIN}\nframe duration frame=0 duration_ms=0\nframe duration frame=1 duration_ms=1\nframe duration frame=2 duration_ms=4294967295\n"
    );
    fs::write(d.join("coin.adsl"), &source).unwrap();
    let manifest =
        format!("{PROJECT}\n[[atlases]]\nname=\"game\"\nassets=[\"spark\",\"coin\"]\ntrim=true\n");
    let f = d.join("atelier.toml");
    fs::write(&f, &manifest).unwrap();
    fs::create_dir(d.join("generated")).unwrap();
    let page = d.join("generated/game-0.png");
    fs::write(&page, b"handmade").unwrap();
    call(d, &["build"], false);
    assert_eq!(fs::read(&page).unwrap(), b"handmade");
    assert!(!d.join("generated/coin.gif").exists());
    fs::remove_file(&page).unwrap();
    run(d, &["build"]);
    run(
        d,
        &[
            "pack",
            "spark.json",
            "coin.adsl",
            "--out",
            "reference/game",
            "--trim",
        ],
    );
    let index: Value =
        serde_json::from_slice(&fs::read(d.join("generated/game.json")).unwrap()).unwrap();
    let frames = &index["sprites"]["coin"]["frames"];
    assert_eq!(frames[0]["duration_ms"], 1);
    assert_eq!(frames[1]["duration_ms"], 1);
    assert_eq!(frames[2]["duration_ms"], u32::MAX);
    assert_eq!(frames[3]["duration_ms"], 100);
    assert_eq!(fs::read_to_string(d.join("coin.adsl")).unwrap(), source);
    for file in ["game-0.png", "game.json"] {
        assert_eq!(
            fs::read(d.join("generated").join(file)).unwrap(),
            fs::read(d.join("reference").join(file)).unwrap()
        );
    }
    fs::write(
        &f,
        manifest
            .replace("name = \"coin\"", "name = \"GAME-0\"")
            .replace("\"spark\",\"coin\"", "\"spark\",\"GAME-0\""),
    )
    .unwrap();
    assert!(
        call(d, &["build"], false)["error"]
            .as_str()
            .unwrap()
            .contains("collision")
    );
}

#[test]
fn godot_starter_is_buildable_and_preserves_existing_art() {
    let t = tempdir().unwrap();
    let d = t.path();
    let init = || {
        cli(d)
            .args(["init", "--template", "godot"])
            .output()
            .unwrap()
            .status
            .success()
    };
    fs::write(d.join("spark.json"), b"my asset").unwrap();
    assert!(!init());
    assert!(!d.join("coin.adsl").exists());
    assert_eq!(fs::read(d.join("spark.json")).unwrap(), b"my asset");
    fs::remove_file(d.join("spark.json")).unwrap();
    assert!(init());
    assert!(!init());
    assert_eq!(
        run(d, &["build"])["built"],
        json!(["coin", "silver", "spark", "items"])
    );
    for file in [
        "generated/items.json",
        "generated/items-0.png",
        "generated/coin.tres",
        "generated/silver.tres",
    ] {
        assert!(d.join(file).is_file());
    }
}

#[test]
fn packed_frames_retain_game_data_even_when_pixels_are_shared() {
    const SRC: &str = include_str!("../../../docs/examples/events.adsl");
    let temp = tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("events.adsl"), SRC).unwrap();
    run(
        root,
        &[
            "pack",
            "events.adsl",
            "--out",
            "atlas",
            "--trim",
            "--deduplicate",
        ],
    );
    let atlas: Value =
        serde_json::from_str(&fs::read_to_string(root.join("atlas.json")).unwrap()).unwrap();
    let frames = &atlas["sprites"]["events"]["frames"];
    assert_eq!(frames[0]["rect"], frames[1]["rect"]);
    assert_eq!(frames[0]["game"]["events"], json!(["step"]));
    assert_eq!(frames[1]["game"]["sockets"]["hand"], json!([5, 3]));
    assert_eq!(frames[0]["game"]["pivot"], json!([4, 7]));
    fs::write(root.join("other.adsl"), SRC.replace("wave", "clap")).unwrap();
    let diff = call(root, &["diff", "events.adsl", "other.adsl"], false);
    assert_eq!(diff["changed_pixels"], 0);
    assert_eq!(diff["changes"][0]["game"]["after"]["events"][0], "clap");
    run(
        root,
        &["diff", "events.adsl", "other.adsl", "--render-only"],
    );
    for bad in [
        SRC.replace("4,6]", "0,6]"),
        SRC.replace("events\"", "typo\""),
        SRC.replace("wave", " "),
    ] {
        fs::write(root.join("other.adsl"), bad).unwrap();
        call(root, &["pack", "other.adsl", "--out", "broken"], false);
    }
    assert!(!root.join("broken.json").exists());
}

#[test]
fn project_check_exercises_exports_and_collects_independent_diagnostics() {
    let temp = example();
    let root = temp.path();
    let game = include_str!("../../../docs/examples/game.toml");
    let project = root.join("atelier.toml");
    fs::write(&project, game).unwrap();
    let ok = run(
        root,
        &[
            "check",
            "--strict",
            "--max-size",
            "256",
            "--max-colors",
            "64",
        ],
    );
    assert_eq!(ok["warnings"], json!([]));
    assert!(!root.join("generated").exists());
    assert!(!root.join("library").exists());
    fs::write(
        &project,
        game.replace("\"silver\", \"spark\"", "\"silver\""),
    )
    .unwrap();
    let issues = call(
        root,
        &[
            "check",
            "--max-size",
            "8",
            "--max-colors",
            "3",
            "--palette",
            "#ffffff,#000000",
        ],
        false,
    );
    assert!(issues["warnings"][0].as_str().unwrap().contains("spark"));
    for detail in ["colours", "outside palette", "items-0.png"] {
        assert!(issues["errors"].to_string().contains(detail), "{issues}");
    }
    run(root, &["check"]);
    call(root, &["check", "--strict"], false);
    assert!(!root.join("generated").exists());
    fs::write(
        &project,
        game.replace("coin.adsl", "missing.adsl")
            .replace("spark.json", "bad.json"),
    )
    .unwrap();
    let broken = call(root, &["check"], false);
    assert_eq!(broken["errors"].as_array().unwrap().len(), 3);
    fs::write(
        &project,
        game.replace("\"silver\", \"spark\"", "\"silver\", \"missing\""),
    )
    .unwrap();
    assert!(
        call(root, &["check"], false)["errors"][0]
            .to_string()
            .contains("unknown asset")
    );
}

#[test]
fn attached_parts_follow_sockets_and_cache_only_their_dependents() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let game = include_str!("../../../docs/examples/courier.toml");
    let parcel = include_str!("../../../docs/examples/parcel.adsl");
    fs::write(root.join("atelier.toml"), game).unwrap();
    fs::write(
        root.join("events.adsl"),
        include_str!("../../../docs/examples/events.adsl"),
    )
    .unwrap();
    fs::write(root.join("parcel.adsl"), parcel).unwrap();
    run(root, &["check", "--strict"]);
    run(root, &["build"]);
    let dir = root.join("generated/courier");
    let sheet = image::open(dir.join("delivery.png")).unwrap().to_rgba8();
    // The reverse clip starts with the yellow corner. The next pose is brown,
    // placed one pixel upwards and left, relative to the base frame.
    assert_eq!(sheet.get_pixel(5, 3).0, [255, 221, 99, 255]);
    assert_eq!(sheet.get_pixel(8 + 4, 2).0, [156, 72, 43, 255]);
    let meta: Value =
        serde_json::from_slice(&fs::read(dir.join("delivery.json")).unwrap()).unwrap();
    assert_eq!(meta["frames"]["delivery 1"]["game"]["events"][0], "wave");
    assert_eq!(run(root, &["build"])["built"], json!([]));
    fs::write(
        root.join("parcel.adsl"),
        parcel.replace("#ee9b31", "#ff2266"),
    )
    .unwrap();
    assert_eq!(
        run(root, &["build"])["built"],
        json!(["delivery", "actors"])
    );
    let good = fs::read(dir.join("delivery.png")).unwrap();
    for invalid in [
        game.replace("hand", "foot"),
        game.replace("sparkle", "blink"),
        game.replace("parcel.adsl", "../parcel.adsl"),
    ] {
        fs::write(root.join("atelier.toml"), invalid).unwrap();
        call(root, &["check"], false);
        call(root, &["build"], false);
        assert_eq!(fs::read(dir.join("delivery.png")).unwrap(), good);
    }
}

#[test]
fn terrain_tiles_encode_every_edge_and_match_the_tiled_map() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let green = Rgba([45u8, 154, 63, 255]);
    let blue = Rgba([42u8, 58, 165, 255]);
    RgbaImage::from_pixel(6, 4, green)
        .save(root.join("tile.png"))
        .unwrap();
    RgbaImage::from_pixel(6, 4, blue)
        .save(root.join("ground.png"))
        .unwrap();
    fs::write(root.join("field.txt"), ".#.\r\n###\r\n.#.\r\n").unwrap();
    let args = [
        "tiles",
        "tile.png",
        "--map",
        "field.txt",
        "--background",
        "ground.png",
        "--out",
        "out/cross",
    ];
    let report = run(root, &args);
    assert_eq!(report["map_size"], json!([3, 3]));
    let sheet = image::open(root.join("out/cross.png")).unwrap().to_rgba8();
    assert_eq!(sheet.dimensions(), (24, 16));
    for n in 0..16 {
        let (x, y) = (n % 4 * 6, n / 4 * 4);
        assert_eq!(sheet.get_pixel(x + 2, y + 2), &green);
        for (dx, dy, bit) in [(3, 0, 1), (5, 2, 2), (3, 3, 4), (0, 2, 8)] {
            assert_eq!(
                sheet.get_pixel(x + dx, y + dy).0[3] != 0,
                n & bit != 0,
                "mask {n}, bit {bit}"
            );
        }
    }
    let map = || fs::read(root.join("out/cross.tmj")).unwrap();
    let good = map();
    let level: Value = serde_json::from_slice(&good).unwrap();
    assert_eq!(
        level["layers"][1]["data"],
        json!([0, 5, 0, 3, 16, 9, 0, 2, 0])
    );
    assert_eq!(
        level["tilesets"][0]["wangsets"][0]["wangtiles"][0]["wangid"],
        json!([1, 0, 0, 0, 0, 0, 0, 0])
    );
    assert_eq!(level["tilesets"][1]["firstgid"], 17);
    let preview = image::open(root.join("out/cross-preview.png"))
        .unwrap()
        .to_rgba8();
    assert_eq!(preview.dimensions(), (18, 12));
    assert_eq!(preview.get_pixel(0, 0), &blue);
    assert_eq!(preview.get_pixel(8, 5), &green);
    for bad in ["#.\n#\n", "x\n", "", ".#\n\n"] {
        fs::write(root.join("field.txt"), bad).unwrap();
        call(root, &args, false);
        assert_eq!(map(), good);
    }
    call(
        root,
        &["tiles", "out/cross.png", "--out", "out/cross"],
        false,
    );
    call(
        root,
        &["tiles", "tile.png", "--out", "out/cross", "--inset", "2"],
        false,
    );
    assert_eq!(map(), good);
    run(root, &["tiles", "tile.png", "--out", "out/cross"]);
    assert!(!root.join("out/cross-base.png").exists());
    assert_eq!(
        fs::read(root.join("out/cross.png")).unwrap(),
        fs::read(root.join("out/cross-preview.png")).unwrap()
    );
    call(root, &["tiles", "tile.png", "--out", "tile"], false);
    assert!(!root.join("tile.tmj").exists());
}
