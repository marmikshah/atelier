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

const USAGE: &str = "usage: atelier connect [--if-missing] [--compact] [claude] [codex] [cursor] [gemini] [claude-desktop] [windsurf] [zed]

Register atelier's MCP server with each client and install bundled skills where
supported. With no names, connects every supported agent detected on PATH or in
your home configuration directories. By default this replaces the earlier
registration. Pass --if-missing to keep existing registrations and still refresh
skills. Pass --compact to use the seven-tool interface for new registrations.";

#[derive(Default)]
struct ConnectOptions {
    if_missing: bool,
    compact: bool,
}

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
                agent_command("gemini").is_some()
                    || agent_command("agy").is_some()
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

    fn register(
        self,
        home: &Path,
        binary: &Path,
        options: &ConnectOptions,
    ) -> Result<Option<PathBuf>, String> {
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
        if options.if_missing && servers.contains_key("atelier") {
            return Ok(None);
        }
        servers.insert("atelier".into(), self.entry_value(binary, options.compact));
        let rendered = serde_json::to_string_pretty(&Value::Object(root))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        crate::fsutil::write_text(&path, &format!("{rendered}\n"))?;
        Ok(Some(path))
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
        add_replaces: bool,
    },
    Json(JsonClient),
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
            add_replaces: false,
        },
    },
    Agent {
        command: "codex",
        label: "Codex",
        mechanism: Mechanism::Cli {
            add: &["mcp", "add", "atelier", "--"],
            remove: &["mcp", "remove", "atelier"],
            add_replaces: true,
        },
    },
    Agent {
        command: "cursor",
        label: "Cursor",
        mechanism: Mechanism::Json(JsonClient::Cursor),
    },
    Agent {
        command: "gemini",
        label: "Gemini CLI",
        mechanism: Mechanism::Json(JsonClient::Gemini),
    },
    Agent {
        command: "claude-desktop",
        label: "Claude Desktop",
        mechanism: Mechanism::Json(JsonClient::ClaudeDesktop),
    },
    Agent {
        command: "windsurf",
        label: "Windsurf",
        mechanism: Mechanism::Json(JsonClient::Windsurf),
    },
    Agent {
        command: "zed",
        label: "Zed",
        mechanism: Mechanism::Json(JsonClient::Zed),
    },
];

/// Use the same PATH lookup for detection and execution. Unix can launch
/// the bare name. Windows needs the extension for batch launchers.
fn agent_command(program: &str) -> Option<Command> {
    let path = std::env::var_os("PATH")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::env::split_paths(&path)
            .any(|dir| {
                std::fs::metadata(dir.join(program))
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
            .then(|| Command::new(program))
    }
    #[cfg(not(unix))]
    {
        std::env::split_paths(&path)
            .find_map(|dir| windows_launcher(&dir, program))
            .map(Command::new)
    }
}

#[cfg(any(not(unix), test))]
fn windows_launcher(dir: &Path, program: &str) -> Option<PathBuf> {
    // npm can put an extensionless Unix shell script next to the .cmd shim.
    ["exe", "cmd", "bat"]
        .into_iter()
        .map(|ext| dir.join(format!("{program}.{ext}")))
        .find(|path| path.is_file())
        .and_then(|path| std::path::absolute(path).ok())
}

impl Agent {
    fn by_command(command: &str) -> Option<&'static Agent> {
        AGENTS.iter().find(|agent| agent.command == command)
    }

    /// Whether this client is detected on the machine during bare `atelier connect`.
    pub fn detected(&self, home: Option<&Path>) -> bool {
        match self.mechanism {
            Mechanism::Cli { .. } => agent_command(self.command).is_some(),
            Mechanism::Json(client) => client.detected(home),
        }
    }

    /// Whether this client currently has an `atelier` MCP server registered.
    pub fn registered(&self, home: Option<&Path>) -> bool {
        match self.mechanism {
            Mechanism::Cli { .. } => agent_command(self.command).is_some_and(|mut command| {
                command
                    .args(["mcp", "get", "atelier"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success())
            }),
            Mechanism::Json(client) => home.is_some_and(|h| client.is_registered(h)),
        }
    }

    fn run_cli(&self, args: &[&str], server_args: &[&OsStr]) -> Result<Vec<u8>, String> {
        let mut command = agent_command(self.command)
            .ok_or_else(|| format!("`{}` is not on PATH", self.command))?;
        command.args(args).args(server_args).stdin(Stdio::null());
        let output = command
            .output()
            .map_err(|error| format!("{}: {error}", self.command))?;
        if output.status.success() {
            return Ok(output.stdout);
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
            Mechanism::Cli { remove, .. } => self.run_cli(remove, &[]).map(|_| ()),
            Mechanism::Json(client) => {
                let home = home.ok_or_else(|| {
                    format!("{}: HOME is not set; cannot locate config", self.label)
                })?;
                client.unregister(home)
            }
        }
    }

    /// Codex's add overwrites an existing registration. A failed `mcp get`
    /// cannot distinguish a missing name from a broken CLI or config.
    fn codex_registered(&self) -> Result<bool, String> {
        #[derive(serde::Deserialize)]
        struct Server {
            name: String,
        }
        let list = self.run_cli(&["mcp", "list", "--json"], &[])?;
        let servers: Vec<Server> = serde_json::from_slice(&list)
            .map_err(|e| format!("cannot read `codex mcp list --json`: {e}"))?;
        Ok(servers.iter().any(|s| s.name == "atelier"))
    }

    fn connect(
        &self,
        binary: &Path,
        home: &Path,
        options: &ConnectOptions,
    ) -> Result<Vec<String>, String> {
        let kept = "existing MCP registration kept";
        let registration = match self.mechanism {
            Mechanism::Cli {
                add, add_replaces, ..
            } => {
                // Claude refuses duplicate names, so a failed lookup can
                // safely fall through to add. Only explicit replacement
                // should ever remove an existing Claude registration.
                let keep = options.if_missing
                    && if add_replaces {
                        self.codex_registered()?
                    } else {
                        self.registered(Some(home))
                    };
                if keep {
                    kept.to_owned()
                } else {
                    if !options.if_missing && !add_replaces {
                        let _ = self.unregister(Some(home));
                    }
                    let mut server_args = vec![binary.as_os_str()];
                    if options.compact {
                        server_args.push(OsStr::new("--compact"));
                    }
                    self.run_cli(add, &server_args)?;
                    format!("MCP server registered → {}", tilde(binary, home))
                }
            }
            Mechanism::Json(client) => match client.register(home, binary, options)? {
                Some(config_path) => format!(
                    "MCP server registered in {} → {}",
                    tilde(&config_path, home),
                    tilde(binary, home)
                ),
                None => kept.to_owned(),
            },
        };
        let mut done = vec![registration];
        if let Some(skills) = crate::skills::target_directory(self.command, home) {
            let count = crate::skills::write_to(&skills)?;
            done.push(format!(
                "{count} skills installed in {}",
                tilde(&skills, home)
            ));
        }
        Ok(done)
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
    let mut options = ConnectOptions::default();
    for arg in args {
        match arg.as_str() {
            "--compact" => options.compact = true,
            "--if-missing" => options.if_missing = true,
            _ => {
                let Some(agent) = Agent::by_command(arg) else {
                    eprintln!("atelier: unknown agent '{arg}'\n\n{USAGE}");
                    return 2;
                };
                if !chosen.contains(&agent) {
                    chosen.push(agent);
                }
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
        match agent.connect(&binary, &home, &options) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_launcher_prefers_native_executables_and_skips_unix_shims() {
        let bin = tempfile::tempdir().unwrap();
        let dir = bin.path();
        std::fs::write(dir.join("codex"), "#!/bin/sh").unwrap();
        assert!(windows_launcher(dir, "codex").is_none());
        for filename in ["codex.bat", "codex.cmd", "codex.exe"] {
            let path = dir.join(filename);
            std::fs::write(&path, "").unwrap();
            assert_eq!(windows_launcher(dir, "codex"), Some(path));
        }
    }
}
