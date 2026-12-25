//! End-to-end contract for `atelier connect` and `atelier uninstall`, run
//! against stand-in `claude` and `codex` commands that record their calls and
//! keep a registration the way the real ones do.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

/// A throwaway home directory with its own `PATH` and a copy of the binary,
/// so uninstall removes the copy and not the one under test.
struct Machine {
    root: PathBuf,
}

impl Machine {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "atelier-agents-{label}-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("agents")).expect("create agents dir");
        std::fs::create_dir_all(root.join("local/bin")).expect("create bin dir");
        std::fs::copy(
            env!("CARGO_BIN_EXE_atelier"),
            root.join("local/bin/atelier"),
        )
        .expect("copy the binary");
        Self { root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn binary(&self) -> PathBuf {
        self.path("local/bin/atelier")
    }

    /// A stand-in agent command. Claude's `add` refuses an existing name and
    /// its `remove` fails when there is nothing to remove; Codex does neither.
    fn agent(&self, name: &str, strict: bool) {
        let strict = if strict { "yes" } else { "no" };
        let script = self.path("agents").join(name);
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" >> "$0.log"
registered="$0.registered"
case "$1 $2" in
  "mcp get") test -e "$registered" ;;
  "mcp list")
    if [ -e "$0.broken" ]; then echo 'bad configuration' >&2; exit 1; fi
    if [ -e "$registered" ]; then echo '[{{"name":"atelier","enabled":false}}]'
    else echo '[{{"name":"other"}}]'; fi ;;
  "mcp add")
    if [ -e "$0.reject" ]; then echo "add rejected" >&2; exit 1; fi
    if [ -e "$registered" ] && [ {strict} = yes ]; then echo "already exists" >&2; exit 1; fi
    printf '%s\n' "$*" > "$registered" ;;
  "mcp remove")
    if [ -e "$registered" ]; then rm "$registered"
    elif [ {strict} = yes ]; then echo "No MCP server named atelier" >&2; exit 1; fi ;;
  *) exit 2 ;;
esac
"#
            ),
        )
        .expect("write stand-in agent");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("make stand-in agent executable");
    }

    fn calls(&self, agent: &str) -> Vec<String> {
        std::fs::read_to_string(self.path("agents").join(format!("{agent}.log")))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn registered(&self, agent: &str) -> bool {
        self.path("agents")
            .join(format!("{agent}.registered"))
            .exists()
    }

    fn atelier(&self, args: &[&str]) -> Output {
        let path = std::env::join_paths([self.path("agents"), "/usr/bin".into(), "/bin".into()])
            .expect("join PATH");
        let mut command = Command::new(self.binary());
        command
            .args(args)
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.root)
            .env("CARGO_HOME", self.path(".cargo"))
            .env("ATELIER_LOG", "off");
        // On Linux, a process another test thread forks while a copy is being
        // written briefly holds it open, and exec refuses a file open for writing.
        for _ in 0..50 {
            match command.output() {
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                result => return result.expect("run atelier"),
            }
        }
        panic!("the copied binary stayed busy");
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn assert_ok(output: &Output) {
    assert!(
        output.status.success(),
        "exit {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The binary path an agent was told to start, from its recorded `add` call.
fn registered_binary(calls: &[String]) -> PathBuf {
    let add = calls
        .iter()
        .rfind(|call| call.starts_with("mcp add"))
        .expect("an add call");
    let (_, binary) = add.split_once(" -- ").expect("binary after --");
    PathBuf::from(binary)
}

fn same_file(a: &Path, b: &Path) -> bool {
    std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok()
}

#[test]
fn connect_registers_every_agent_and_uninstall_takes_it_all_back() {
    let machine = Machine::new("round-trip");
    machine.agent("claude", true);
    machine.agent("codex", false);

    let connected = machine.atelier(&["connect"]);
    assert_ok(&connected);
    let report = String::from_utf8_lossy(&connected.stdout);
    assert!(
        report.contains("Claude Code") && report.contains("Codex"),
        "{report}"
    );

    let claude = machine.calls("claude");
    assert_eq!(claude[0], "mcp remove --scope user atelier");
    assert!(
        claude[1].starts_with("mcp add --scope user atelier -- /"),
        "{claude:?}"
    );
    assert!(same_file(&registered_binary(&claude), &machine.binary()));
    let codex = machine.calls("codex");
    assert!(codex[0].starts_with("mcp add atelier -- /"), "{codex:?}");
    assert!(same_file(&registered_binary(&codex), &machine.binary()));
    for skills in [".claude/skills", ".agents/skills"] {
        let sprite = machine.path(skills).join("atelier-sprite/SKILL.md");
        assert!(sprite.is_file(), "{} missing", sprite.display());
    }

    // Again, over the existing registrations: Claude would refuse a bare add.
    assert_ok(&machine.atelier(&["connect", "--compact"]));
    for agent in ["claude", "codex"] {
        assert!(machine.registered(agent));
        let calls = machine.calls(agent);
        assert!(
            calls.last().unwrap().ends_with("/atelier --compact"),
            "{calls:?}"
        );
    }

    std::fs::create_dir_all(machine.path(".atelier/documents")).unwrap();
    let uninstalled = machine.atelier(&["uninstall", "--yes"]);
    assert_ok(&uninstalled);
    let plan = String::from_utf8_lossy(&uninstalled.stderr);
    assert!(plan.contains("Claude Code registration"), "{plan}");
    assert!(plan.contains("Codex registration"), "{plan}");
    assert!(!machine.registered("claude") && !machine.registered("codex"));
    assert_eq!(
        machine.calls("claude").last().map(String::as_str),
        Some("mcp remove --scope user atelier")
    );
    assert!(!machine.path(".claude/skills/atelier-sprite").exists());
    assert!(!machine.path(".agents/skills/atelier-sprite").exists());
    assert!(!machine.binary().exists());
    assert!(machine.path(".atelier/documents").is_dir(), "art is kept");
}

#[test]
fn if_missing_registers_new_clients_and_preserves_compact_mode_on_upgrade() {
    let machine = Machine::new("missing");
    machine.agent("claude", true);
    machine.agent("codex", false);
    std::fs::create_dir_all(machine.path(".cursor")).unwrap();

    assert_ok(&machine.atelier(&["connect", "--if-missing", "--compact"]));
    let cursor = machine.path(".cursor/mcp.json");
    let original = std::fs::read_to_string(&cursor).unwrap();
    assert!(original.contains("--compact"));
    let skill = machine.path(".agents/skills/atelier-sprite/SKILL.md");
    std::fs::remove_file(&skill).unwrap();

    assert_ok(&machine.atelier(&["connect", "--if-missing"]));
    assert_eq!(std::fs::read_to_string(cursor).unwrap(), original);
    assert!(
        skill.exists(),
        "skills refresh even for existing registrations"
    );
    for agent in ["claude", "codex"] {
        let calls = machine.calls(agent);
        assert!(!calls.iter().any(|c| c.starts_with("mcp remove")));
        assert_eq!(calls.iter().filter(|c| c.starts_with("mcp add")).count(), 1);
        let entry = machine.path(&format!("agents/{agent}.registered"));
        assert!(
            std::fs::read_to_string(entry)
                .unwrap()
                .contains("--compact")
        );
    }
}

#[test]
fn if_missing_preserves_custom_registrations_and_installs_skills() {
    let machine = Machine::new("custom");
    let custom = "docker run -i -e KEY=value atelier --compact";
    for agent in ["claude", "codex"] {
        machine.agent(agent, agent == "claude");
        std::fs::write(machine.path(&format!("agents/{agent}.registered")), custom).unwrap();
        std::fs::write(machine.path(&format!("agents/{agent}.reject")), "").unwrap();
    }
    let configs = [
        (
            ".cursor/mcp.json",
            r#"{"mcpServers":{"atelier":{"command":"docker","args":["run","atelier","--compact"],"env":{"KEY":"value"}},"other":{"command":"other"}}}"#,
        ),
        (
            ".gemini/settings.json",
            r#"{"theme":"dark","mcpServers":{"atelier":{"url":"http://localhost:8765/mcp"}}}"#,
        ),
        (
            ".config/zed/settings.json",
            r#"{"context_servers":{"atelier":{"command":{"path":"/custom","args":["--compact"]}}}}"#,
        ),
    ];
    for (file, body) in configs {
        let path = machine.path(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    for _ in 0..2 {
        assert_ok(&machine.atelier(&["connect", "--if-missing"]));
    }
    for (file, body) in configs {
        assert_eq!(std::fs::read_to_string(machine.path(file)).unwrap(), body);
        assert!(!machine.path(&format!("{file}.atelier-backup")).exists());
    }
    for agent in ["claude", "codex"] {
        let entry = machine.path(&format!("agents/{agent}.registered"));
        assert_eq!(std::fs::read_to_string(entry).unwrap(), custom);
        assert!(
            machine
                .calls(agent)
                .iter()
                .all(|c| !c.starts_with("mcp remove") && !c.starts_with("mcp add"))
        );
    }
    for client in [".claude", ".agents", ".cursor", ".gemini"] {
        assert!(
            machine
                .path(client)
                .join("skills/atelier-font/SKILL.md")
                .is_file()
        );
    }

    // Deliberate replacement is still available for a specific client.
    assert_ok(&machine.atelier(&["connect", "gemini"]));
    let current = std::fs::read_to_string(machine.path(".gemini/settings.json")).unwrap();
    assert!(!current.contains("localhost"));
    assert!(current.contains("dark"));
}

#[test]
fn failed_codex_lookup_or_replacement_keeps_a_working_registration() {
    let machine = Machine::new("cli-failure");
    machine.agent("codex", false);
    let path = machine.path("agents/codex.registered");
    std::fs::write(&path, "working").unwrap();
    std::fs::write(machine.path("agents/codex.broken"), "").unwrap();
    let failed = machine.atelier(&["connect", "--if-missing"]);
    assert_eq!(failed.status.code(), Some(1));
    assert_eq!(machine.calls("codex"), ["mcp list --json"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "working");

    std::fs::write(machine.path("agents/codex.reject"), "").unwrap();
    let failed = machine.atelier(&["connect", "codex"]);
    assert_eq!(failed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&failed.stderr).contains("add rejected"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "working");
}

#[test]
fn connect_with_no_agent_on_path_writes_nothing() {
    let machine = Machine::new("none");
    let output = machine.atelier(&["connect"]);
    assert_ok(&output);
    assert!(String::from_utf8_lossy(&output.stderr).contains("No supported agent"));
    assert!(!machine.path(".claude").exists());
    assert!(!machine.path(".agents").exists());
}

#[test]
fn connect_refuses_unknown_and_missing_agents() {
    let machine = Machine::new("refuse");
    machine.agent("codex", false);

    assert_eq!(
        machine.atelier(&["connect", "bogus"]).status.code(),
        Some(2)
    );
    let missing = machine.atelier(&["connect", "claude"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("not on PATH"));
    assert!(
        machine.calls("codex").is_empty(),
        "only the named agent is touched"
    );
}

#[test]
fn skills_list_show_and_install_match_the_motion_feature() {
    let machine = Machine::new("skills-motion");
    let enabled = atelier_mcp::MOTION_ENABLED;
    let list = machine.atelier(&["skills"]);
    assert_ok(&list);
    let listing = String::from_utf8_lossy(&list.stdout);
    assert_eq!(
        listing
            .lines()
            .any(|line| line.split_whitespace().next() == Some("motion")),
        enabled
    );

    let shown = machine.atelier(&["skills", "show", "motion"]);
    let dir = machine.path("custom skills");
    assert_ok(&machine.atelier(&["skills", "install", "--dir", dir.to_str().unwrap()]));
    let installed = dir.join("atelier-motion/SKILL.md");
    if enabled {
        assert_ok(&shown);
        assert!(shown.stdout.starts_with(b"---\nname: atelier-motion\n"));
        assert_eq!(std::fs::read(installed).unwrap(), shown.stdout);
    } else {
        assert_eq!(shown.status.code(), Some(2));
        assert!(!installed.exists());
    }
}

#[test]
fn skills_install_help_and_usage_errors_leave_the_machine_untouched() {
    let machine = Machine::new("skills-help");
    let dir = machine.path("custom skills");
    for help in ["--help", "-h"] {
        let output = machine.atelier(&["skills", "install", help, "--dir", dir.to_str().unwrap()]);
        assert_ok(&output);
        assert!(String::from_utf8_lossy(&output.stdout).contains("skills install"));
    }
    for args in [
        vec!["--dir"],
        vec!["--unknown"],
        vec!["--for", "--dir"],
        vec!["--dir", dir.to_str().unwrap(), "--for", "all"],
    ] {
        let mut command = vec!["skills", "install"];
        command.extend(args);
        assert_eq!(machine.atelier(&command).status.code(), Some(2));
    }
    assert!(!dir.exists());
    assert!(!machine.path(".claude/skills").exists());
}

#[test]
fn connect_and_uninstall_preserve_user_settings_across_json_mcp_clients() {
    use serde_json::{Value, json};

    let machine = Machine::new("json-clients");
    // Pre-populate Gemini and Zed configs with unrelated settings and other servers.
    let gemini_cfg = machine.path(".gemini/settings.json");
    std::fs::create_dir_all(gemini_cfg.parent().unwrap()).unwrap();
    std::fs::write(
        &gemini_cfg,
        serde_json::to_string_pretty(&json!({
            "theme": "Atelier Dark",
            "mcpServers": {
                "github": { "command": "/usr/local/bin/gh-mcp" }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let zed_cfg = machine.path(".config/zed/settings.json");
    std::fs::create_dir_all(zed_cfg.parent().unwrap()).unwrap();
    std::fs::write(
        &zed_cfg,
        serde_json::to_string_pretty(&json!({
            "buffer_font_size": 14,
            "context_servers": {
                "postgres": { "command": { "path": "pg-mcp", "args": [] } }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    // Bare `connect` auto-detects `.gemini` and `.config/zed` without touching absent Cursor/Windsurf.
    let auto = machine.atelier(&["connect"]);
    assert_ok(&auto);
    assert!(!machine.path(".cursor/mcp.json").exists());

    // Explicit `connect --compact` configures Cursor, Gemini, Claude Desktop, Windsurf, and Zed.
    let explicit = machine.atelier(&[
        "connect",
        "--compact",
        "cursor",
        "gemini",
        "claude-desktop",
        "windsurf",
        "zed",
    ]);
    assert_ok(&explicit);

    let cursor_json: Value =
        serde_json::from_str(&std::fs::read_to_string(machine.path(".cursor/mcp.json")).unwrap())
            .unwrap();
    assert_eq!(
        cursor_json["mcpServers"]["atelier"]["args"],
        json!(["--compact"])
    );
    assert!(
        machine
            .path(".cursor/skills/atelier-font/SKILL.md")
            .is_file()
    );
    assert!(
        machine
            .path(".gemini/skills/atelier-font/SKILL.md")
            .is_file()
    );

    let gemini_after: Value =
        serde_json::from_str(&std::fs::read_to_string(&gemini_cfg).unwrap()).unwrap();
    assert_eq!(gemini_after["theme"], "Atelier Dark");
    assert_eq!(
        gemini_after["mcpServers"]["github"]["command"],
        "/usr/local/bin/gh-mcp"
    );
    assert!(gemini_after["mcpServers"]["atelier"]["command"].is_string());

    let zed_after: Value =
        serde_json::from_str(&std::fs::read_to_string(&zed_cfg).unwrap()).unwrap();
    assert_eq!(zed_after["buffer_font_size"], 14);
    assert_eq!(
        zed_after["context_servers"]["atelier"]["command"]["args"],
        json!(["--compact"])
    );

    // Uninstall removes only `atelier` and cleans empty Cursor/Windsurf/Desktop files.
    let uninstalled = machine.atelier(&["uninstall", "--yes"]);
    assert_ok(&uninstalled);
    assert!(!machine.path(".cursor/mcp.json").exists());
    assert!(!machine.path(".codeium/windsurf/mcp_config.json").exists());
    assert!(!machine.path(".cursor/skills/atelier-font").exists());
    assert!(!machine.path(".gemini/skills/atelier-font").exists());

    let gemini_final: Value =
        serde_json::from_str(&std::fs::read_to_string(&gemini_cfg).unwrap()).unwrap();
    assert_eq!(gemini_final["theme"], "Atelier Dark");
    assert!(gemini_final["mcpServers"].get("atelier").is_none());
    assert_eq!(
        gemini_final["mcpServers"]["github"]["command"],
        "/usr/local/bin/gh-mcp"
    );

    let zed_final: Value =
        serde_json::from_str(&std::fs::read_to_string(&zed_cfg).unwrap()).unwrap();
    assert_eq!(zed_final["buffer_font_size"], 14);
    assert!(zed_final["context_servers"].get("atelier").is_none());
    assert!(zed_final["context_servers"].get("postgres").is_some());
}
