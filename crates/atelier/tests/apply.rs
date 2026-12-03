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
    let example = include_str!("../../../docs/running.md")
        .split_once("## Apply an editing pass")
        .unwrap()
        .1
        .split_once("```json\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    fs::write(home.0.join("spark.json"), example).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atelier"));
    cmd.current_dir(&home.0)
        .env("ATELIER_HOME", &home.0)
        .env("ATELIER_LOG", "off");
    let output = cmd
        .args(["apply", "spark.json", "--image-out", "frames.png"])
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
