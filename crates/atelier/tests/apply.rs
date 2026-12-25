//! The CLI, MCP dispatcher and replay journal agree on the concrete edits in a pass.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use atelier_mcp::server::{Atelier, is_error_result, result_json};
use atelier_studio::{Studio, ToolName};
use serde_json::{Value, json};

struct Library(PathBuf);

impl Library {
    fn new(test: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("atelier-apply-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn studio(&self) -> Studio {
        Studio::with_home(self.0.clone())
    }

    fn recipe(&self, id: &str) -> String {
        fs::read_to_string(self.0.join("documents").join(id).join("doc.recipe")).unwrap()
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn apply(atelier: &Atelier, args: Value, success: bool) -> Value {
    let result = atelier
        .dispatch(ToolName::DocApply, args, "test")
        .await
        .unwrap();
    let report = result_json(&result).unwrap();
    assert_eq!(!is_error_result(&result), success, "{report}");
    report
}

fn create() -> Value {
    json!({"name":"doc_new","arguments":{"name":"test", "width":8,"height":8}})
}

fn grid() -> Value {
    json!({"name":"doc_paint_grid","arguments":{
        "layer":0,"frame":0,"x":0,"y":0,"legend":{"X":"#ff9900"},"rows":["X"]
    }})
}

#[test]
fn cli_applies_the_documented_file_then_continues_from_stdin() {
    let home = Library::new("cli");
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/spark.json");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atelier"));
    cmd.current_dir(&home.0)
        .env("ATELIER_HOME", &home.0)
        .env("ATELIER_LOG", "off");
    let output = cmd
        .arg("apply")
        .arg(example)
        .args(["--image-out", "frames.png"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let id = report["doc_id"].as_str().unwrap();
    assert_eq!(report, json!({"doc_id":id, "applied":6, "revision":6}));
    assert!(
        fs::read(home.0.join("frames.png"))
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );

    let mut child = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["apply", "--stdin", "--home"])
        .arg(&home.0)
        .env("ATELIER_LOG", "off")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reverse = grid();
    reverse["arguments"]["frame"] = json!(3);
    reverse["repeat"] = json!({"count":4,"step":{"frame":-1}});
    let pass = json!({"doc_id": &id[..8], "expected_revision":6, "ops":[reverse]});
    write!(child.stdin.take().unwrap(), "{pass}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({"doc_id":id,"applied":4,"revision":10})
    );
    let entries = home.studio().journal(id).unwrap();
    assert_eq!(entries.len(), 10);
    for (frame, entry) in entries[2..6].iter().enumerate() {
        assert_eq!(entry.args["doc_id"], id);
        assert_eq!(entry.args["frame"], frame);
        assert_eq!(entry.args["x"], frame);
    }
    for (index, entry) in entries[6..].iter().enumerate() {
        assert_eq!(entry.args["frame"], 3 - index);
        assert!(!entry.args.contains_key("expected_revision"));
    }
}

#[tokio::test]
async fn failed_passes_roll_back_creations_pixels_and_recipe() {
    let home = Library::new("rollback");
    let studio = home.studio();
    let atelier = Atelier::with_studio(studio.clone());
    let mut bad = grid();
    bad["repeat"] = json!({"count":2,"step":{"frame":1}});
    let error = apply(&atelier, json!({"ops":[create(),bad]}), false).await;
    assert_eq!(error["code"], "batch_failed");
    assert_eq!(
        (error["op_index"].as_u64(), error["iteration"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(studio.list_docs()["documents"].as_array().unwrap().len(), 0);

    let created = apply(&atelier, json!({"ops":[create()]}), true).await;
    let id = created["doc_id"].as_str().unwrap();
    let no_target = apply(&atelier, json!({"ops":[grid()]}), false).await;
    assert_eq!(no_target["op_index"], 0);
    assert!(
        atelier
            .dispatch(
                ToolName::DocApply,
                json!({"expected_revision":0,"ops":[create()]}),
                "test"
            )
            .await
            .is_err()
    );
    let mut large = grid();
    large["arguments"]["rows"] = json!(["X".repeat(40_000)]);
    large["repeat"] = json!({"count":256});
    let too_large = apply(&atelier, json!({"doc_id":id,"ops":[large]}), false).await;
    assert!(too_large["error"].as_str().unwrap().contains("8 MiB"));
    let before = home.recipe(id);
    let before_pixels = studio.contact_sheet(id, 1, 1, false).unwrap().0;
    let malformed =
        json!({"name":"doc_layer","arguments":{"op":"rename","index":"bad","name":"x"}});
    for invalid in [
        bad,
        malformed,
        json!({"name":"doc_apply","arguments":{"ops":[]}}),
        json!({"name":"doc_ref","arguments":{"op":"set","path":"external.png"}}),
        json!({"name":"doc_export","arguments":{"op":"anim","out_path":"external.gif"}}),
        json!({"name":"doc_palette","arguments":{"op":"report"}}),
        json!({"name":"doc_layer","arguments":{"op":"add","doc_id":id}}),
        json!({"name":"doc_palette","arguments":{"set_doc":id}}),
        json!({"name":"doc_frame","arguments":{"op":"add","expected_revision":1}}),
        json!({"name":"doc_frame","arguments":{"op":"add"},"repeat":{"count":0}}),
        json!({"name":"doc_frame","arguments":{"op":"add"},"repeat":{"count":256}}),
        json!({"name":"doc_frame","arguments":{"op":"add"},"repeat":{"count":2,"step":{"missing":1}}}),
        create(),
    ] {
        let error = apply(
            &atelier,
            json!({"doc_id":id,"expected_revision":1,"ops":[grid(),invalid]}),
            false,
        )
        .await;
        assert_eq!(error["op_index"], 1, "{error}");
    }
    assert_eq!(home.recipe(id), before);
    assert_eq!(
        studio.contact_sheet(id, 1, 1, false).unwrap().0,
        before_pixels
    );
    assert_eq!(studio.document_revision(id).unwrap(), 1);

    let generated = apply(
        &atelier,
        json!({"doc_id":id,"ops":[{"name":"doc_palette","arguments":{"base":"#cc3300"}}]}),
        true,
    )
    .await;
    assert_eq!(generated["revision"], 2);
    assert_eq!(studio.journal(id).unwrap()[1].args["set_doc"], id);
    studio.set_document_revision(id, u64::MAX - 1).unwrap();
    let error = apply(&atelier, json!({"doc_id":id,"ops":[grid(),grid()]}), false).await;
    assert!(error["error"].as_str().unwrap().contains("overflow"));
    assert_eq!(studio.document_revision(id).unwrap(), u64::MAX - 1);
    assert_eq!(studio.journal(id).unwrap().len(), 2);
}

#[tokio::test]
async fn competing_guarded_passes_commit_once() {
    let home = Library::new("compete");
    let studio = home.studio();
    let atelier = Atelier::with_studio(studio.clone());
    let created = apply(&atelier, json!({"ops":[create()]}), true).await;
    let id = created["doc_id"].as_str().unwrap();
    let pass = json!({"doc_id":id,"expected_revision":1,"ops":[grid(),grid()]});
    let (one, two) = tokio::join!(
        atelier.dispatch(ToolName::DocApply, pass.clone(), "one"),
        atelier.dispatch(ToolName::DocApply, pass, "two")
    );
    let reports = [one.unwrap(), two.unwrap()];
    assert_eq!(reports.iter().filter(|r| !is_error_result(r)).count(), 1);
    let conflict = reports
        .iter()
        .find(|r| is_error_result(r))
        .and_then(result_json)
        .unwrap();
    assert_eq!(conflict["code"], "revision_conflict");
    assert_eq!(studio.document_revision(id).unwrap(), 3);
    assert_eq!(studio.journal(id).unwrap().len(), 3);
}

#[tokio::test]
async fn batched_showcase_reproduces_the_original_journal_and_gif() {
    let home = Library::new("torch");
    let atelier = Atelier::with_studio(home.studio());
    let source = include_str!("../../../showcase/replays/opus-5.5-xhigh/torch.recipe");
    let rows: Vec<Value> = source
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let old_id = rows[0]["arguments"]["doc_id"].as_str().unwrap();
    let mut id = None;
    let mut revision = 0;
    for chunk in rows.chunks(20) {
        let mut ops = chunk.to_vec();
        for edit in &mut ops {
            let args = edit["arguments"].as_object_mut().unwrap();
            args.remove("doc_id");
            args.remove("set_doc");
        }
        let mut pass = json!({"ops":ops});
        if let Some(id) = &id {
            pass["doc_id"] = json!(id);
            pass["expected_revision"] = json!(revision);
        }
        let report = apply(&atelier, pass, true).await;
        revision += chunk.len();
        assert_eq!(report["applied"], chunk.len());
        assert_eq!(report["revision"], revision);
        id = Some(report["doc_id"].as_str().unwrap().to_string());
    }
    let id = id.unwrap();
    assert_eq!(home.recipe(&id).replace(&id, old_id), source);
    let gif = home.0.join("torch.gif");
    let export = atelier
        .dispatch(
            ToolName::DocExport,
            json!({"doc_id":id,"op":"anim","format":"gif","out_path":gif}),
            "test",
        )
        .await
        .unwrap();
    assert!(!is_error_result(&export), "{:?}", result_json(&export));
    assert!(
        fs::read(&gif).unwrap()
            == include_bytes!("../../../showcase/gifs/opus-5.5-xhigh/torch.gif"),
        "batched GIF differs from the checked-in golden"
    );
}

#[tokio::test]
async fn dry_run_uses_the_real_pass_and_never_commits() {
    let home = Library::new("dry");
    let studio = home.studio();
    let atelier = Atelier::with_studio(studio.clone());
    let mut pass: Value =
        serde_json::from_str(include_str!("../../../docs/examples/spark.json")).unwrap();
    let command = |input: &Value, path: &str| {
        fs::write(home.0.join("edit.json"), input.to_string()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_atelier"))
            .current_dir(&home.0)
            .env("ATELIER_HOME", &home.0)
            .args(["apply", "edit.json", "--dry-run", "--image-out", path])
            .output()
            .unwrap()
    };
    let result = command(&pass, "before.png");
    assert!(result.status.success(), "{result:?}");
    pass["dry_run"] = json!(true);
    pass["preview"] = json!(true);
    let report = apply(&atelier, pass.clone(), true).await;
    assert_eq!(
        report,
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    );
    assert_eq!(
        report,
        json!({"committed":false,"applied":6,"base_revision":null,"affected_frames":[0,1,2,3]})
    );
    assert_eq!(studio.list_docs()["documents"], json!([]));
    pass["dry_run"] = json!(false);
    let saved = apply(&atelier, pass, true).await;
    let id = saved["doc_id"].as_str().unwrap();
    let sheet = || studio.contact_sheet(id, 4, 8, false).unwrap().0;
    assert_eq!(sheet(), fs::read(home.0.join("before.png")).unwrap());

    let original = home.recipe(id);
    let pixels = sheet();
    let listing = studio.list_docs();
    let mut change =
        json!({"doc_id":id,"expected_revision":6,"inspect":{"frame":0},"ops":[grid()]});
    let preview = command(&change, "proposal.png");
    assert!(preview.status.success(), "{preview:?}");
    let report: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(report["base_revision"], 6);
    assert_eq!(report["affected_frames"], json!([0]));
    assert!(report["inspection"]["grid"].is_object());
    assert!(!command(&change, "before.png").status.success());
    let mut bad = change.clone();
    bad["dry_run"] = json!(true);
    bad["ops"][0]["repeat"] = json!({"count":2,"step":{"frame":4}});
    assert_eq!(apply(&atelier, bad, false).await["iteration"], 1);
    assert_eq!(home.recipe(id), original);
    assert_eq!(studio.list_docs(), listing);
    assert_eq!(sheet(), pixels);
    assert_eq!(studio.document_revision(id).unwrap(), 6);
    let real = apply(&atelier, change.clone(), true).await;
    assert_eq!(real["revision"], 7);
    assert_eq!(real["inspection"], report["inspection"]);
    assert_eq!(sheet(), fs::read(home.0.join("proposal.png")).unwrap());
    for dry in [true, false] {
        change["dry_run"] = json!(dry);
        assert_eq!(
            apply(&atelier, change.clone(), false).await["code"],
            "revision_conflict"
        );
    }
    assert_eq!(studio.document_revision(id).unwrap(), 7);
}

#[test]
fn motion_example_and_discovery_require_the_same_opt_in() {
    let home = Library::new("motion-demo");
    let schema = &Atelier::tool_definition("doc_apply").unwrap().input_schema;
    let fields = &schema["properties"]["ops"]["items"]["properties"]["repeat"]["properties"];
    assert_eq!(fields.get("motion").is_some(), atelier_mcp::MOTION_ENABLED);

    let output = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["apply", "--dry-run", "--home"])
        .arg(&home.0)
        .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/motion.json"))
        .env("ATELIER_LOG", "off")
        .output()
        .unwrap();
    if atelier_mcp::MOTION_ENABLED {
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["applied"], 80);
        assert_eq!(
            report["affected_frames"],
            json!((0..16).collect::<Vec<_>>())
        );
        assert_eq!(report["committed"], false);
    } else {
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("unknown field `motion`"));
    }
    assert_eq!(home.studio().list_docs()["documents"], json!([]));
}

#[cfg(feature = "motion")]
#[tokio::test]
async fn motion_matches_explicit_values_in_pixels_and_portable_recipes() {
    let home = Library::new("motion-values");
    let studio = home.studio();
    let atelier = Atelier::with_studio(studio.clone());
    let mut point = grid();
    point["arguments"]["frame"] = json!(8);
    point["repeat"] = json!({
        "count":8, "step":{"frame":-1},
        "motion":{
            "x":{"keys":[[1,0],[5,6]],"spring":{}},
            "y":{"keys":[[1,6],[4,0],[7,6]],"gravity":[1,4,7]}
        }
    });
    let mut pass =
        json!({"ops":[create(),{"name":"doc_frame","arguments":{"op":"add","count":8}},point]});
    let first = apply(&atelier, pass.clone(), true).await;
    let a = first["doc_id"].as_str().unwrap();
    pass["ops"][2]["repeat"] = json!({
        "count":8, "step":{"frame":-1},
        "values":{"x":[3,2,1,1,3,4,5,5], "y":[6,6,3,1,0,1,3,6]}
    });
    let second = apply(&atelier, pass, true).await;
    let b = second["doc_id"].as_str().unwrap();
    assert_eq!(first["revision"], 10);
    assert_eq!(home.recipe(a).replace(a, b), home.recipe(b));
    let pixels = |id| studio.contact_sheet(id, 1, 3, false).unwrap().0;
    assert_eq!(pixels(a), pixels(b));
}

#[cfg(feature = "motion")]
#[tokio::test]
async fn invalid_motion_rolls_back_prior_edits() {
    let home = Library::new("motion-rollback");
    let studio = home.studio();
    let atelier = Atelier::with_studio(studio.clone());
    let doc = apply(&atelier, json!({"ops":[create()]}), true).await;
    let id = doc["doc_id"].as_str().unwrap();
    let before = home.recipe(id);
    for repeat in [
        json!({"count":2,"motion":{"x":{"keys":[[0,0],[0,3]]}}}),
        json!({"count":1,"motion":{"x":{"keys":[[0,1]],"spring":{"damping":0}}}}),
        json!({"count":1,"motion":{"x":{"keys":[[0,1]],"gravity":[0,1,2]}}}),
        json!({"count":1,"motion":{"x":{"keys":[[0,1]]}},"step":{"x":1}}),
        json!({"count":1,"motion":{"x":{"keys":[[0,1]]}},"values":{"x":[1]}}),
        json!({"count":1,"motion":{"x":{"keys":[[0,1]]}},"curves":{"x":{"kind":"sine_loop","amplitude":1}}}),
        json!({"count":1,"motion":{"doc_id":{"keys":[[0,1]]}}}),
    ] {
        let mut invalid = grid();
        invalid["repeat"] = repeat;
        let error = apply(&atelier, json!({"doc_id":id,"ops":[grid(),invalid]}), false).await;
        assert_eq!(error["op_index"], 1, "{error}");
        assert_eq!(error["iteration"], 0, "{error}");
        assert_eq!(studio.document_revision(id).unwrap(), 1);
        assert_eq!(home.recipe(id), before);
    }
}
