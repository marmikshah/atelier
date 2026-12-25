//! End-to-end smoke for the stdio MCP transport: spawn the real binary and
//! speak line-delimited JSON-RPC to it. `call` and `replay` dispatch
//! in-process, so this is the one test that still proves the stdio server
//! answers a real client.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use atelier_mcp::server::Atelier;
use serde_json::{Value, json};

fn advertised_tool_names(list: &Value) -> Vec<String> {
    let mut names: Vec<String> = list["tools"]
        .as_array()
        .expect("tools/list returned an array")
        .iter()
        .map(|tool| {
            tool["name"]
                .as_str()
                .expect("advertised tool has a name")
                .to_string()
        })
        .collect();
    names.sort();
    names
}

fn registry_tool_names() -> Vec<String> {
    let mut names: Vec<String> = Atelier::registry_tools()
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    names.sort();
    names
}

/// A spawned `atelier` stdio server with a reader thread pumping protocol
/// lines into a channel (a recv_timeout then bounds any server hang).
struct Session {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next_id: i64,
}

impl Session {
    fn spawn(compact: bool) -> Self {
        // An isolated store: the smoke doc must never land in a real one.
        let label = if compact { "compact" } else { "smoke" };
        let home =
            std::env::temp_dir().join(format!("atelier-stdio-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let mut command = Command::new(env!("CARGO_BIN_EXE_atelier"));
        if compact {
            command.arg("--compact");
        }
        let mut child = command
            .env_remove("ATELIER_HTTP")
            .env("ATELIER_HOME", &home)
            .env("ATELIER_LOG", "off") // stdout is the protocol stream; silence the log
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn atelier");
        let stdin = child.stdin.take().expect("stdin piped");
        let stdout = child.stdout.take().expect("stdout piped");
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        Session {
            child,
            stdin,
            rx,
            next_id: 0,
        }
    }

    fn initialize(&mut self) -> Value {
        let info = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "stdio-smoke", "version": "0"}
            }),
        );
        self.notify("notifications/initialized");
        info
    }

    /// One request/response round: send with a fresh id, wait for its answer.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let msg = self
                .rx
                .recv_timeout(Duration::from_secs(30))
                .expect("server answered within 30s");
            if msg.get("id").and_then(Value::as_i64) == Some(id) {
                assert!(msg.get("error").is_none(), "{method} failed: {msg}");
                return msg["result"].clone();
            }
        }
    }

    fn notify(&mut self, method: &str) {
        self.send(&json!({"jsonrpc": "2.0", "method": method}));
    }

    fn send(&mut self, msg: &Value) {
        writeln!(self.stdin, "{msg}").expect("write to server");
        self.stdin.flush().expect("flush to server");
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn stdio_server_handshakes_lists_and_calls() {
    let mut s = Session::spawn(false);
    let init = s.initialize();
    assert!(
        init["capabilities"]["tools"].is_object(),
        "tools capability advertised: {init}"
    );
    assert!(
        init["capabilities"]["prompts"].is_object(),
        "prompts capability advertised: {init}"
    );
    assert!(
        init["capabilities"]["resources"].is_object(),
        "resources capability advertised: {init}"
    );
    assert_eq!(
        init["serverInfo"]["name"], "atelier",
        "server identity: {init}"
    );
    assert_eq!(
        init["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION"),
        "server version: {init}"
    );

    let list = s.request("tools/list", json!({}));
    assert_eq!(
        advertised_tool_names(&list),
        registry_tool_names(),
        "stdio must advertise the canonical registry exactly"
    );

    let created = s.request(
        "tools/call",
        json!({
            "name": "doc_new",
            "arguments": {"name": "smoke", "width": 8, "height": 8}
        }),
    );
    let text = created["content"]
        .as_array()
        .and_then(|c| c.iter().find_map(|b| b.get("text")))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let created: Value = serde_json::from_str(text).expect("doc_new returned JSON text");
    let doc_id = created["doc_id"]
        .as_str()
        .expect("doc_new returned its opaque doc_id");
    assert!(
        atelier_studio::DocumentId::parse(doc_id).is_ok(),
        "create payload: {created}"
    );

    let info = s.request(
        "tools/call",
        json!({
            "_meta": {
                "io.github.marmikshah.atelier/session": "stdio-smoke"
            },
            "name": "doc_info",
            "arguments": {"doc_id": doc_id}
        }),
    );
    let text = info["content"]
        .as_array()
        .and_then(|c| c.iter().find_map(|b| b.get("text")))
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(text.contains("\"w\":8"), "explicit-id call payload: {text}");

    let drawn = s.request(
        "tools/call",
        json!({"name":"doc_draw","arguments":{
            "doc_id":doc_id,"layer":0,"frame":0,"op":"fill_cel","color":[17,31,241]
        }}),
    );
    assert_ne!(drawn["isError"], true);
    let font = s.request(
        "tools/call",
        json!({"name":"doc_font","arguments":{
            "doc_id":doc_id,"op":"set","expected_revision":2,"font":{
                "family":"Stdio Pixel","baseline":7,"ascent":7,"descent":1,
                "missing_glyph":0,"space_glyph":1,"glyphs":[
                    {"name":"missing","codepoints":[],"rect":[0,0,1,1],"advance":1},
                    {"name":"space","codepoints":[32],"rect":null,"advance":4},
                    {"name":"A","codepoints":[65],"rect":[1,0,1,1],"advance":2}
                ]
            }
        }}),
    );
    assert_ne!(font["isError"], true, "font config: {font}");
    let out = std::env::temp_dir().join(format!("atelier-stdio-smoke-{}", std::process::id()));
    let exported = s.request(
        "tools/call",
        json!({"name":"doc_export","arguments":{
            "doc_id":doc_id,"op":"font","out_path":out.join("font.ttf")
        }}),
    );
    assert_ne!(exported["isError"], true, "font export: {exported}");
    assert_eq!(
        &std::fs::read(out.join("font.ttf")).unwrap()[..4],
        &[0, 1, 0, 0]
    );
    let rgb = s.request(
        "tools/call",
        json!({"name":"doc_export","arguments":{
            "doc_id":doc_id,"op":"sheet","out_path":out.join("rgb.png"),"scale":1,"color_mode":"rgb"
        }}),
    );
    assert_ne!(rgb["isError"], true, "RGB export: {rgb}");
    assert_eq!(std::fs::read(out.join("rgb.png")).unwrap()[25], 2);

    // MCP Prompts: list all bundled skills and fetch `atelier-font` with arguments
    let prompts = s.request("prompts/list", json!({}));
    let prompt_names: Vec<&str> = prompts["prompts"]
        .as_array()
        .expect("prompts array")
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    let mut expected = vec![
        "atelier-sprite",
        "atelier-scene",
        "atelier-review",
        "atelier-font",
    ];
    if atelier_mcp::MOTION_ENABLED {
        expected.push("atelier-motion");
    }
    assert_eq!(prompt_names, expected);
    let got_prompt = s.request(
        "prompts/get",
        json!({
            "name": "atelier-font",
            "arguments": {"doc_id": &doc_id[..8], "brief": "5x7 uppercase arcade font"}
        }),
    );
    let prompt_text = got_prompt["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt message text");
    assert!(prompt_text.contains("5x7 uppercase arcade font"));
    assert!(prompt_text.contains(&doc_id[..8]));
    assert!(prompt_text.contains("missing_glyph"));

    // MCP Resource Templates & Resources (including short-ID resolution)
    let templates = s.request("resources/templates/list", json!({}));
    assert_eq!(
        templates["resourceTemplates"]
            .as_array()
            .expect("templates")
            .len(),
        4
    );
    assert_eq!(
        templates["resourceTemplates"][0]["description"]
            .as_str()
            .unwrap()
            .contains("`motion`"),
        atelier_mcp::MOTION_ENABLED
    );
    let resources = s.request("resources/list", json!({}));
    let uris: Vec<&str> = resources["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .filter_map(|r| r["uri"].as_str())
        .collect();
    assert!(uris.contains(&"atelier://skills/font"), "{uris:?}");
    assert_eq!(
        uris.contains(&"atelier://skills/motion"),
        atelier_mcp::MOTION_ENABLED
    );
    assert!(
        uris.contains(&format!("atelier://documents/{doc_id}/info").as_str()),
        "{uris:?}"
    );

    let skill_res = s.request("resources/read", json!({"uri": "atelier://skills/font"}));
    assert!(
        skill_res["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("name: atelier-font")
    );

    let short = &doc_id[..8];
    let info_res = s.request(
        "resources/read",
        json!({"uri": format!("atelier://documents/{short}/info")}),
    );
    let info_json: Value =
        serde_json::from_str(info_res["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(info_json["doc_id"], doc_id);
    assert_eq!(info_json["w"], 8);

    let recipe_res = s.request(
        "resources/read",
        json!({"uri": format!("atelier://documents/{short}/recipe")}),
    );
    let recipe_text = recipe_res["contents"][0]["text"].as_str().unwrap();
    assert!(
        recipe_text.contains("\"name\":\"doc_new\""),
        "{recipe_text}"
    );
    assert!(
        recipe_text.contains("\"name\":\"doc_font\""),
        "{recipe_text}"
    );

    let preview_res = s.request(
        "resources/read",
        json!({"uri": format!("atelier://documents/{short}/preview.png")}),
    );
    assert_eq!(preview_res["contents"][0]["mimeType"], "image/png");
    assert!(
        preview_res["contents"][0]["blob"]
            .as_str()
            .is_some_and(|b| b.len() > 32)
    );
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn compact_client_fetches_one_schema_then_applies_a_pass_with_one_preview() {
    let mut session = Session::spawn(true);
    let info = session.initialize();
    assert!(
        info["instructions"]
            .as_str()
            .unwrap()
            .contains("Compact discovery")
    );
    let list = session.request("tools/list", json!({}));
    assert_eq!(
        advertised_tool_names(&list),
        [
            "doc_apply",
            "doc_contact_sheet",
            "doc_export",
            "doc_info",
            "doc_look",
            "list_docs",
            "tool_help"
        ]
    );
    assert!(serde_json::to_vec(&list["tools"]).unwrap().len() <= 7 * 1024);
    let names = session.request("tools/call", json!({"name":"tool_help","arguments":{}}));
    assert!(
        names["structuredContent"]["tools"]
            .as_array()
            .unwrap()
            .contains(&json!("doc_frame"))
    );
    let detail = session.request(
        "tools/call",
        json!({"name":"tool_help","arguments":{"name":"doc_frame"}}),
    );
    let full = Atelier::registry_tools()
        .into_iter()
        .find(|tool| tool.name == "doc_frame")
        .unwrap();
    assert_eq!(
        detail["structuredContent"]["inputSchema"],
        json!(full.input_schema.as_ref())
    );
    let pass = session.request(
        "tools/call",
        json!({"name":"doc_apply","arguments":{
            "ops":[{"name":"doc_new","arguments":{"name":"compact","width":3,"height":3}},
                   {"name":"doc_frame","arguments":{"op":"add"}}], "preview":true
        }}),
    );
    assert_eq!(pass["structuredContent"]["revision"], 2, "{pass}");
    assert_eq!(pass["structuredContent"]["applied"], 2);
    let content = pass["content"].as_array().unwrap();
    assert_eq!(
        content
            .iter()
            .filter(|c| c["type"] == "image" && c["mimeType"] == "image/png")
            .count(),
        1
    );
    let text = content.iter().find(|c| c["type"] == "text").unwrap()["text"]
        .as_str()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(text).unwrap(),
        pass["structuredContent"]
    );
}
