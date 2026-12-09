//! `atelier connect` — hand Atelier to the coding agents and MCP clients on
//! this machine.
//!
//! CLI-managed agents (`claude`, `codex`) get Atelier registered through their
//! own `mcp add` command. JSON-configured clients (`cursor`, `gemini`,
//! `claude-desktop`, `windsurf`, `zed`) have `atelier` merged conservatively
//! into their configuration file while preserving all other settings, plus
//! bundled skills installed wherever the client supports a `skills/` folder.
//! `atelier uninstall` undoes both.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Map, Value, json};

use crate::service;

const USAGE: &str = "usage: atelier connect [--compact] [claude] [codex] [cursor] [gemini] [claude-desktop] [windsurf] [zed]

Register atelier's MCP server with each client and install bundled skills where
supported. With no names, connects every supported agent detected on PATH or in
your home configuration directories. Run it again after moving the binary; it
replaces the earlier registration. Pass --compact to register the seven-tool
authoring interface.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonClient {
    Cursor,
    Gemini,
    ClaudeDesktop,
    Windsurf,
    Zed,
}

impl JsonClient {
    pub fn config_path(self, home: &Path) -> PathBuf {
        match self {
            Self::Cursor => home.join(".cursor/mcp.json"),
            Self::Gemini => home.join(".gemini/settings.json"),
            Self::ClaudeDesktop => {
                if cfg!(target_os = "macos") {
                    home.join("Library/Application Support/Claude/claude_desktop_config.json")
                } else if cfg!(target_os = "windows") {
                    std::env::var_os("APPDATA")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| home.join("AppData/Roaming"))
                        .join("Claude/claude_desktop_config.json")
                } else {
                    home.join(".config/Claude/claude_desktop_config.json")
                }
            }
            Self::Windsurf => home.join(".codeium/windsurf/mcp_config.json"),
            Self::Zed => {
                if cfg!(target_os = "windows") {
                    std::env::var_os("APPDATA")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| home.join("AppData/Roaming"))
                        .join("Zed/settings.json")
                } else {
                    home.join(".config/zed/settings.json")
                }
            }
        }
    }

    fn servers_key(self) -> &'static str {
        match self {
            Self::Zed => "context_servers",
            Self::Cursor | Self::Gemini | Self::ClaudeDesktop | Self::Windsurf => "mcpServers",
        }
    }

    fn entry_value(self, binary: &Path, compact: bool) -> Value {
        let bin = binary.to_string_lossy();
        let args: Vec<&str> = if compact { vec!["--compact"] } else { vec![] };
        match self {
            Self::Zed => json!({
                "command": {
                    "path": bin,
                    "args": args,
                }
            }),
            Self::Cursor | Self::Gemini | Self::ClaudeDesktop | Self::Windsurf => {
                if args.is_empty() {
                    json!({ "command": bin })
                } else {
                    json!({ "command": bin, "args": args })
                }
            }
        }
    }

    fn detected(self, home: Option<&Path>) -> bool {
        match self {
            Self::Gemini => {
                command_on_path("gemini")
                    || command_on_path("agy")
                    || home.is_some_and(|h| h.join(".gemini").is_dir())
            }
            Self::Cursor | Self::ClaudeDesktop | Self::Windsurf | Self::Zed => {
                home.is_some_and(|h| self.config_path(h).parent().is_some_and(Path::is_dir))
            }
        }
    }

    fn is_registered(self, home: &Path) -> bool {
        let path = self.config_path(home);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return false;
        };
        let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw) else {
            return false;
        };
        root.get(self.servers_key())
            .and_then(Value::as_object)
            .is_some_and(|servers| servers.contains_key("atelier"))
    }

    fn register(self, home: &Path, binary: &Path, compact: bool) -> Result<PathBuf, String> {
        let path = self.config_path(home);
        let mut root = read_json_object_or_empty(&path)?;
        let key = self.servers_key();
        let servers_val = root
            .entry(key.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let Some(servers) = servers_val.as_object_mut() else {
            return Err(format!(
                "{}: expected '{}' to be a JSON object",
                path.display(),
                key
            ));
        };
        servers.insert("atelier".into(), self.entry_value(binary, compact));
        let rendered = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        crate::fsutil::write_text(&path, &format!("{rendered}\n"))?;
        Ok(path)
    }

    fn unregister(self, home: &Path) -> Result<(), String> {
        let path = self.config_path(home);
        if !path.exists() {
            return Ok(());
        }
        let mut root = read_json_object_or_empty(&path)?;
        let key = self.servers_key();
        if let Some(servers) = root.get_mut(key).and_then(Value::as_object_mut) {
            servers.remove("atelier");
            if servers.is_empty() {
                root.remove(key);
            }
        }
        let backup = backup_sibling(&path);
        if root.is_empty() {
            std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        } else {
            let rendered = serde_json::to_string_pretty(&Value::Object(root))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            crate::fsutil::write_text(&path, &format!("{rendered}\n"))?;
        }
        if let Some(backup) = backup {
            let _ = std::fs::remove_file(backup);
        }
        Ok(())
    }
}

fn backup_sibling(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    Some(path.with_file_name(format!("{name}.atelier-backup")))
}

fn read_json_object_or_empty(path: &Path) -> Result<Map<String, Value>, String> {
    match std::fs::read_to_string(path) {
        Ok(raw) if raw.trim().is_empty() => Ok(Map::new()),
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(map)) => Ok(map),
            Ok(_) => Err(format!(
                "{}: top-level JSON value must be an object",
                path.display()
            )),
            Err(error) => Err(format!(
                "{}: cannot update non-standard JSON automatically ({error}); edit it manually",
                path.display()
            )),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Mechanism {
    Cli {
        add: &'static [&'static str],
        remove: &'static [&'static str],
    },
    Json {
        client: JsonClient,
        skills_target: Option<&'static str>,
    },
}

/// A coding agent or MCP desktop client supported by `atelier connect`.
#[derive(Debug, PartialEq, Eq)]
pub struct Agent {
    /// Selector name on `atelier connect <name>`.
    pub command: &'static str,
    /// Product name shown to the user.
    pub label: &'static str,
    mechanism: Mechanism,
}

pub const AGENTS: &[Agent] = &[
    Agent {
        command: "claude",
        label: "Claude Code",
        mechanism: Mechanism::Cli {
            add: &["mcp", "add", "--scope", "user", "atelier", "--"],
            remove: &["mcp", "remove", "--scope", "user", "atelier"],
        },
    },
    Agent {
        command: "codex",
        label: "Codex",
        mechanism: Mechanism::Cli {
            add: &["mcp", "add", "atelier", "--"],
            remove: &["mcp", "remove", "atelier"],
        },
    },
    Agent {
        command: "cursor",
        label: "Cursor",
        mechanism: Mechanism::Json {
            client: JsonClient::Cursor,
            skills_target: Some("cursor"),
        },
    },
    Agent {
        command: "gemini",
        label: "Gemini CLI",
        mechanism: Mechanism::Json {
            client: JsonClient::Gemini,
            skills_target: Some("gemini"),
        },
    },
    Agent {
        command: "claude-desktop",
        label: "Claude Desktop",
        mechanism: Mechanism::Json {
            client: JsonClient::ClaudeDesktop,
            skills_target: None,
        },
    },
    Agent {
        command: "windsurf",
        label: "Windsurf",
        mechanism: Mechanism::Json {
            client: JsonClient::Windsurf,
            skills_target: None,
        },
    },
    Agent {
        command: "zed",
        label: "Zed",
        mechanism: Mechanism::Json {
            client: JsonClient::Zed,
            skills_target: None,
        },
    },
];

/// Whether `program` resolves to an executable file on `PATH`.
pub(crate) fn command_on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| is_executable_in_dir(&dir, program))
}

#[cfg(unix)]
fn is_executable_in_dir(dir: &Path, program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(dir.join(program))
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_in_dir(dir: &Path, program: &str) -> bool {
    if dir.join(program).is_file() {
        return true;
    }
    for ext in ["exe", "cmd", "bat"] {
        if dir.join(format!("{program}.{ext}")).is_file() {
            return true;
        }
    }
    false
}

impl Agent {
    fn by_command(command: &str) -> Option<&'static Agent> {
        AGENTS.iter().find(|agent| agent.command == command)
    }

    /// Whether this client is detected on the machine during bare `atelier connect`.
    pub fn detected(&self, home: Option<&Path>) -> bool {
        match self.mechanism {
            Mechanism::Cli { .. } => command_on_path(self.command),
            Mechanism::Json { client, .. } => client.detected(home),
        }
    }

    /// Whether this client currently has an `atelier` MCP server registered.
    pub fn registered(&self, home: Option<&Path>) -> bool {
        match self.mechanism {
            Mechanism::Cli { .. } => {
                command_on_path(self.command)
                    && Command::new(self.command)
                        .args(["mcp", "get", "atelier"])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                        .is_ok_and(|status| status.success())
            }
            Mechanism::Json { client, .. } => home.is_some_and(|h| client.is_registered(h)),
        }
    }

    fn run_cli(&self, args: &[&str], server_args: &[&OsStr]) -> Result<(), String> {
        let mut command = Command::new(self.command);
        command.args(args).args(server_args).stdin(Stdio::null());
        let output = command
            .output()
            .map_err(|error| format!("{}: {error}", self.command))?;
        if output.status.success() {
            return Ok(());
        }
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        Err(format!(
            "`{} {}` failed{}{detail}",
            self.command,
            args.join(" "),
            if detail.is_empty() { "" } else { ": " }
        ))
    }

    /// Remove the registration `connect` made.
    pub fn unregister(&self, home: Option<&Path>) -> Result<(), String> {
        match self.mechanism {
            Mechanism::Cli { remove, .. } => self.run_cli(remove, &[]),
            Mechanism::Json { client, .. } => {
                let home = home.ok_or_else(|| {
                    format!("{}: HOME is not set; cannot locate config", self.label)
                })?;
                client.unregister(home)
            }
        }
    }

    /// Register `binary` as the client's `atelier` server, replacing any
    /// earlier registration, and install bundled skills where supported.
    fn connect(&self, binary: &Path, home: &Path, compact: bool) -> Result<Vec<String>, String> {
        match self.mechanism {
            Mechanism::Cli { add, .. } => {
                // Claude refuses to add over an existing name; Codex overwrites.
                let _ = self.unregister(Some(home));
                let mut server_args = vec![binary.as_os_str()];
                if compact {
                    server_args.push(OsStr::new("--compact"));
                }
                self.run_cli(add, &server_args)?;
                let skills = crate::skills::target_directory(self.command, home)
                    .ok_or_else(|| format!("{}: no skills folder is known", self.command))?;
                let count = crate::skills::write_to(&skills)?;
                Ok(vec![
                    format!("MCP server registered → {}", tilde(binary, home)),
                    format!("{count} skills installed in {}", tilde(&skills, home)),
                ])
            }
            Mechanism::Json {
                client,
                skills_target,
            } => {
                let config_path = client.register(home, binary, compact)?;
                let mut done = vec![format!(
                    "MCP server registered in {} → {}",
                    tilde(&config_path, home),
                    tilde(binary, home)
                )];
                if let Some(target) = skills_target {
                    let skills = crate::skills::target_directory(target, home)
                        .ok_or_else(|| format!("{target}: no skills folder is known"))?;
                    let count = crate::skills::write_to(&skills)?;
                    done.push(format!(
                        "{count} skills installed in {}",
                        tilde(&skills, home)
                    ));
                }
                Ok(done)
            }
        }
    }
}

/// `path` with the home directory written as `~`, for reading.
fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => Path::new("~").join(rest).display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

/// The absolute path agents should start, as this process was started.
/// Symlinks are kept, so a link a package manager maintains survives updates.
fn binary() -> Result<PathBuf, String> {
    std::env::current_exe()
        .and_then(std::path::absolute)
        .map_err(|error| format!("cannot resolve this binary's path: {error}"))
}

/// Entry point for `atelier connect`. Returns a process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return 0;
    }
    let mut chosen: Vec<&'static Agent> = Vec::new();
    let compact = args.iter().any(|arg| arg == "--compact");
    for arg in args.iter().filter(|arg| *arg != "--compact") {
        match Agent::by_command(arg) {
            Some(agent) if !chosen.iter().any(|c| c.command == agent.command) => chosen.push(agent),
            Some(_) => {}
            None => {
                eprintln!("atelier: unknown agent '{arg}'\n\n{USAGE}");
                return 2;
            }
        }
    }
    let home = service::home();
    if chosen.is_empty() {
        chosen = AGENTS
            .iter()
            .filter(|agent| agent.detected(home.as_deref()))
            .collect();
        if chosen.is_empty() {
            eprintln!(
                "No supported agent found on PATH or in home config (looked for {}).\n\
                 Pass a client explicitly (e.g. `atelier connect cursor`) or see\n\
                 `atelier skills install --help` to write skills to any directory.",
                AGENTS
                    .iter()
                    .map(|agent| agent.command)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return 0;
        }
    }
    let (binary, home) = match (binary(), home) {
        (Ok(binary), Some(home)) => (binary, home),
        (Err(error), _) => {
            eprintln!("atelier: {error}");
            return 1;
        }
        (_, None) => {
            eprintln!("atelier: HOME is not set, so there is no config or skills folder to write");
            return 1;
        }
    };
    let mut failed = false;
    for agent in chosen {
        if matches!(agent.mechanism, Mechanism::Cli { .. }) && !command_on_path(agent.command) {
            eprintln!("✗ {}: `{}` is not on PATH", agent.label, agent.command);
            failed = true;
            continue;
        }
        match agent.connect(&binary, &home, compact) {
            Ok(done) => {
                for what in done {
                    println!("✓ {}: {what}", agent.label);
                }
            }
            Err(error) => {
                eprintln!("✗ {}: {error}", agent.label);
                failed = true;
            }
        }
    }
    if failed {
        1
    } else {
        eprintln!("Start a new agent session to use atelier.");
        0
    }
}
