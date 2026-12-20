//! `atelier call` — the CLI front door: one tool call, straight through the
//! same `Atelier::dispatch` path the MCP server uses (journaling, write
//! ordering and logging included), no transport at all. The whole op surface
//! is scriptable from any shell — and from any agent that has one:
//!
//! ```text
//! atelier call doc_new '{"name":"cat","width":32,"height":32}'
//! atelier call doc_paint_grid --file grid.json
//! atelier call doc_look '{"doc_id":"550e8400-e29b-41d4-a716-446655440000"}' --image-out /tmp/cat.png
//! ```
//!
//! stdout carries the tool's JSON report; the exit code carries the verdict:
//! 0 ok, 1 the tool ran and failed (`{"error": ...}` payload), 2 the call
//! itself was malformed (bad JSON, unknown tool, bad params).

use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::args::{option_value, take_home};
use atelier_mcp::server::{self, Atelier};
use atelier_studio::{Studio, ToolName};

/// One parsed invocation: which tool, with what args, rooted where.
struct Call {
    tool: ToolName,
    args: Value,
    home: Option<PathBuf>,
    image_out: Option<String>,
}

const CALL_USAGE: &str = "usage: atelier call <tool> ['<json>' | --file PATH | --stdin] \
                          [--home DIR] [--image-out PATH]";
const APPLY_USAGE: &str =
    "usage: atelier apply <pass.json> | --stdin [--dry-run] [--home DIR] [--image-out PATH]
A pass contains ops of {name, arguments}. Begin with doc_new or supply an existing doc_id.
Add repeat with count and step to increment integer arguments across frames.
--dry-run reports affected frames and discards the edits.
--image-out saves one contact sheet. Stdout contains doc_id, applied and revision.";

const MAX_CLI_INPUT_BYTES: u64 = 8 * 1024 * 1024;
pub(crate) const MAX_EDIT_PASS_BYTES: u64 = 1024 * 1024;

fn read_json(reader: impl Read, source: &str, tool: ToolName) -> Result<String, String> {
    let limit = if tool == ToolName::DocApply {
        MAX_EDIT_PASS_BYTES
    } else {
        MAX_CLI_INPUT_BYTES
    };
    let mut raw = String::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_string(&mut raw)
        .map_err(|error| format!("{source}: {error}"))?;
    if raw.len() as u64 > limit {
        return Err(if tool == ToolName::DocApply {
            "edit pass input exceeds 1 MiB".into()
        } else {
            "tool argument input exceeds 8 MiB".into()
        });
    }
    Ok(raw)
}

/// Parse `<tool> ['<json>' | --file PATH | --stdin]`. The three
/// arg sources are mutually exclusive — a paint-grid legend can outgrow a
/// comfortable shell argument, which is what --file/--stdin are for.
/// Every tool argument is explicit JSON; the CLI carries no active document,
/// layer, or frame.
/// Errors are usage errors (exit 2), never tool results.
fn parse(args: &[String], apply: bool) -> Result<Call, String> {
    let usage = if apply { APPLY_USAGE } else { CALL_USAGE };
    let mut tool = apply.then(|| ToolName::DocApply.to_string());
    let mut positional_json = None;
    let mut file = None;
    let mut stdin = false;
    let mut dry_run = false;
    let mut home = None;
    let mut image_out = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--file" => {
                if file.is_some() {
                    return Err("pass only one input file".into());
                }
                file = Some(option_value(args, &mut i, "--")?.to_owned());
            }
            "--dry-run" if apply && !dry_run => dry_run = true,
            "--stdin" if stdin => return Err("--stdin may only be passed once".into()),
            "--stdin" => stdin = true,
            "--home" => take_home(args, &mut i, &mut home)?,
            "--image-out" => {
                if image_out.is_some() {
                    return Err("--image-out may only be passed once".into());
                }
                image_out = Some(option_value(args, &mut i, "--")?.to_owned());
            }
            other if other.starts_with("--") => return Err(format!("unknown flag '{other}'")),
            other => {
                if tool.is_none() {
                    tool = Some(other.to_string());
                } else if apply {
                    if file.is_some() {
                        return Err("pass only one input file".into());
                    }
                    file = Some(other.to_owned());
                } else if positional_json.is_none() {
                    positional_json = Some(other.to_string());
                } else {
                    return Err(format!("unexpected argument '{other}'\n{usage}"));
                }
            }
        }
        i += 1;
    }
    let tool = tool
        .ok_or(usage)?
        .parse::<ToolName>()
        .map_err(|error| format!("{error}\n{usage}"))?;
    if positional_json.is_some() as u8 + file.is_some() as u8 + u8::from(stdin) > 1 {
        return Err("pass the args one way: '<json>' | --file PATH | --stdin".into());
    }
    if apply && file.is_none() && !stdin {
        return Err(usage.into());
    }
    let raw = if let Some(path) = file {
        let source = std::fs::File::open(&path).map_err(|error| format!("{path}: {error}"))?;
        read_json(source, &path, tool)?
    } else if stdin {
        read_json(std::io::stdin().lock(), "stdin", tool)?
    } else {
        positional_json.unwrap_or_else(|| "{}".into())
    };
    let mut args: Value = serde_json::from_str(raw.trim())
        .map_err(|e| format!("args must be a JSON object — {e}"))?;
    if !args.is_object() {
        return Err("args must be a JSON object".into());
    }
    if dry_run {
        args["dry_run"] = Value::Bool(true);
    }
    if tool == ToolName::DocApply && image_out.is_some() {
        args["preview"] = Value::Bool(true);
    }
    Ok(Call {
        tool,
        args,
        home,
        image_out,
    })
}

/// Persist the single inline image in a tool result. MCP image blocks carry
/// base64 by protocol definition; the CLI decodes that existing block rather
/// than teaching individual visual tools a second output-path parameter.
fn write_inline_image(
    result: &rmcp::model::CallToolResult,
    path: &Path,
    new_only: bool,
) -> Result<bool, String> {
    let mut images = result
        .content
        .iter()
        .filter_map(|content| content.as_image());
    let Some(image) = images.next() else {
        return Ok(false);
    };
    if images.next().is_some() {
        return Err("the result contains multiple inline images; --image-out expects one".into());
    }
    let bytes = STANDARD
        .decode(&image.data)
        .map_err(|error| format!("cannot decode the inline image: {error}"))?;
    if new_only {
        use std::io::Write;
        let parent = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        temp.write_all(&bytes).map_err(|e| e.to_string())?;
        temp.persist_noclobber(path)
            .map_err(|e| format!("dry-run needs a new preview path {}: {e}", path.display()))?;
        return Ok(true);
    }
    atelier_studio::write_export_bytes(path, &bytes)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(true)
}

pub(crate) async fn run(args: &[String], apply: bool) -> i32 {
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        println!("{}", if apply { APPLY_USAGE } else { CALL_USAGE });
        return 0;
    }
    let call = match parse(args, apply) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("atelier: {e}");
            return 2;
        }
    };
    let atelier = match call.home {
        Some(dir) => Atelier::with_studio(Studio::with_home(dir)),
        None => Atelier::new(),
    };
    let dry_run = call.tool == ToolName::DocApply && call.args["dry_run"] == true;
    let had_out_path = call.args.get("out_path").is_some();
    match atelier.dispatch(call.tool, call.args, "cli").await {
        // Protocol-level failure: the call itself, not the tool, was wrong.
        Err(e) => {
            eprintln!("atelier: {e}");
            2
        }
        Ok(result) => {
            let has_image = result.content.iter().any(|c| c.as_image().is_some());
            let tool_failed = server::is_error_result(&result);
            let image_error = if !tool_failed {
                match call.image_out.as_deref() {
                    Some(path) => match write_inline_image(&result, Path::new(path), dry_run) {
                        Ok(true) => None,
                        Ok(false) => {
                            Some(format!("the result has no inline image to write to {path}"))
                        }
                        Err(error) => Some(error),
                    },
                    None => None,
                }
            } else {
                None
            };
            for content in &result.content {
                if let Some(t) = content.as_text() {
                    println!("{}", t.text);
                }
            }
            if let Some(error) = &image_error {
                if call.tool == ToolName::DocApply && !dry_run {
                    eprintln!("atelier: pass committed. Saving the preview failed: {error}");
                } else {
                    eprintln!("atelier: {error}");
                }
            } else if has_image && call.image_out.is_none() && !had_out_path {
                eprintln!(
                    "atelier: the result carries an inline image — pass --image-out PATH to save it"
                );
            }
            i32::from(tool_failed || image_error.is_some())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[String]) -> Result<Call, String> {
        super::parse(args, false)
    }

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_requires_a_tool() {
        assert!(parse(&argv(&[])).is_err());
        let error = parse(&argv(&["atelier_agent"])).err().unwrap();
        assert!(error.contains("unknown tool"));
    }

    #[test]
    fn parse_defaults_args_to_an_empty_object() {
        let c = parse(&argv(&["list_docs"])).unwrap();
        assert_eq!(c.tool, ToolName::ListDocs);
        assert_eq!(c.args, serde_json::json!({}));
        assert!(c.home.is_none());
        assert!(c.image_out.is_none());
    }

    #[test]
    fn parse_takes_positional_json_home_and_image_output() {
        let c = parse(&argv(&[
            "doc_new",
            "{\"name\":\"cat\"}",
            "--home",
            "/tmp/x",
            "--image-out",
            "/tmp/cat.png",
        ]))
        .unwrap();
        assert_eq!(c.tool, ToolName::DocNew);
        assert_eq!(c.args["name"], "cat");
        assert_eq!(c.home.as_deref(), Some(Path::new("/tmp/x")));
        assert_eq!(c.image_out.as_deref(), Some("/tmp/cat.png"));
    }

    #[test]
    fn parse_rejects_removed_context_flags() {
        for flag in ["--doc", "--layer", "--frame"] {
            assert!(parse(&argv(&["doc_draw", "{}", flag, "x"])).is_err());
        }
    }

    #[test]
    fn parse_rejects_competing_arg_sources_and_bad_json() {
        assert!(parse(&argv(&["doc_look", "{}", "--stdin"])).is_err());
        assert!(parse(&argv(&["doc_look", "{}", "--file", "x.json"])).is_err());
        assert!(parse(&argv(&["doc_look", "not json"])).is_err());
        // An array is valid JSON but not a tool's argument shape.
        assert!(parse(&argv(&["doc_look", "[1,2]"])).is_err());
        assert!(parse(&argv(&["doc_look", "{}", "--nope"])).is_err());
        assert!(parse(&argv(&["doc_look", "{}", "--image-out"])).is_err());
        assert!(
            parse(&argv(&[
                "doc_look",
                "{}",
                "--image-out",
                "a.png",
                "--image-out",
                "b.png"
            ]))
            .is_err()
        );
        assert!(parse(&argv(&["a", "{}", "extra"])).is_err());
    }

    #[test]
    fn image_output_decodes_the_inline_mcp_block() {
        use rmcp::model::{CallToolResult, ContentBlock as Content};

        let root =
            std::env::temp_dir().join(format!("atelier-call-image-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = root.join("nested").join("result.bin");
        let result = CallToolResult::success(vec![
            Content::image("Zm9v", "image/png"),
            Content::text("{\"ok\":true}"),
        ]);

        assert!(write_inline_image(&result, &path, false).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"foo");
        let text_only = CallToolResult::success(vec![Content::text("{}")]);
        assert!(!write_inline_image(&text_only, &path, false).unwrap());

        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_call_round_trips_through_dispatch() {
        // The wiring `run` glues together, minus stdout: parse, root at a
        // throwaway home, dispatch, read the text report.
        let dir = std::env::temp_dir().join(format!("atelier-call-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.to_string_lossy().to_string();
        let atelier = Atelier::with_studio(Studio::with_home((&home).into()));

        let create = parse(&argv(&[
            "doc_new",
            "{\"name\":\"cat\",\"width\":8,\"height\":8}",
        ]))
        .unwrap();
        let result = atelier
            .dispatch(create.tool, create.args, "test")
            .await
            .unwrap();
        assert!(!server::is_error_result(&result));
        let report = server::result_json(&result).unwrap();
        let doc_id = report["doc_id"].as_str().unwrap().to_string();

        let info = parse(&argv(&["doc_info", &format!(r#"{{"doc_id":"{doc_id}"}}"#)])).unwrap();
        let result = atelier
            .dispatch(info.tool, info.args, "test")
            .await
            .unwrap();
        let report = server::result_json(&result).unwrap();
        assert_eq!(report["w"], 8);
        // doc_new is journaled: the recipe exists beside the document.
        assert!(
            dir.join("documents")
                .join(&doc_id)
                .join("doc.recipe")
                .exists()
        );
        assert!(
            !dir.join(doc_id).exists(),
            "--home is the Atelier home, not the documents directory"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
