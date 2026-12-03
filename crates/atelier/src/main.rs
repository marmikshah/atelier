//! Atelier: an offline, headless pixel-art editor.
//!
//! Automation clients create layered and animated documents, apply drawing
//! operations, inspect PNG previews and measurements, and export assets.
//! Documents live in a flat, opaque-id-addressed store without process-global
//! selection state or a prescribed visual style.
//!
//! The CLI is the front door — every tool is one in-process call:
//!
//! ```text
//! atelier call doc_new '{"name":"cat","width":32,"height":32}'
//! atelier call doc_look '{"doc_id":"550e8400-e29b-41d4-a716-446655440000","out_path":"/tmp/cat.png"}'
//! ```
//!
//! MCP is an optional add-on transport for clients that only speak MCP:
//!
//! ```text
//! atelier                        # stdio (a client spawns it)
//! atelier --http [ADDR]          # Streamable HTTP, default 127.0.0.1:8765
//! ATELIER_HTTP=0.0.0.0:8765 ATELIER_HTTP_TOKEN=secret atelier
//!
//! # Extra allowed Host headers for LAN/remote use (DNS-rebind guard):
//! ATELIER_ALLOWED_HOSTS="my-workstation.local,192.168.1.20:8765"
//! ```
//!
//! Daemon (background HTTP server, survives logout/reboot), and the store:
//!
//! ```text
//! atelier install                # asks for port; systemd --user
//! atelier status
//! atelier connect                # register with Claude Code / Codex, install skills
//! atelier uninstall              # remove the registrations, daemon, skills, and binary
//! atelier tools [--markdown]     # the tool surface / the full reference
//! atelier library [COMMAND]      # inspect, archive, or prune the document store
//! atelier replay <journal|id>    # rebuild a document from its journal
//! atelier call <tool> '<json>'   # one tool call, in-process (the CLI front door)
//! atelier init                   # stamp a directory-local ./.atelier store
//! atelier skills [install|show]  # the shipped skills, for your agent
//! ```

// The store publishes each generation with an atomic directory exchange, which
// only some platforms provide (see `atelier-studio`'s `atomic_rename`). Linux
// and macOS both do; anything else is refused here rather than at the first
// mutation.
//
// CI checks Ubuntu, macOS, and the Alpine linux/amd64 container. The optional
// background daemon needs Linux with `systemd --user`.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("atelier needs an atomic directory exchange; only Linux and macOS provide one");

use atelier_mcp::server;

mod call;
mod connect;
mod fsutil;
mod init;
mod library;
mod replay;
mod service;
mod skills;
mod uninstall;

const HELP: &str = "atelier — offline, headless pixel-art editing through a CLI and MCP server.

USAGE:
    atelier                       run the MCP server over stdio (for clients that spawn it)
    atelier --http [ADDR]         run the streamable-HTTP MCP server (default 127.0.0.1:8765, endpoint /mcp)
    atelier --compact [--http [ADDR]]
                                  advertise seven MCP tools and look up other schemas on demand
    atelier install               install/reconfigure the background daemon; asks for port
            [--port PORT | --bind LOOPBACK_ADDR] [--home DIR]
    atelier status                show daemon state and log locations
    atelier connect [--compact] [AGENT]...\n                                  register the MCP server with Claude Code and Codex
                                  (claude, codex; default: those on PATH) and install
                                  their skills
    atelier uninstall             remove atelier from this machine: its agent registrations,
            [--documents] [--yes]  the daemon, the installed agent skills, and this binary;
                                  keeps your documents unless --documents is passed;
                                  confirms first
    atelier library [--home DIR]  list the documents in the store
            verify [--json] [--home DIR]
                                  validate stored metadata, cels, references, and journals
            pack <id> --out FILE [--home DIR]
                                  write a portable archive; never overwrites FILE
            unpack FILE [--home DIR] [--replace --yes]
                                  restore its UUID; replacement needs both flags
            rm <id>... | rm --prefix <p> | rm --all [--yes] [--home DIR]
                                  delete documents — permanent, confirms first
    atelier replay <recipe|id>    replay a recipe file, or rebuild a document from its
                                  own journal (every document records one)
            [--show]              save nothing; print each step with its layer name
                                  and the pixels it changed, in terminal colour
            [--export FILE.gif [--scale N]]
                                  save the rebuilt animation at 1–16× scale (default 4×)
            [--home DIR]          run against an isolated ATELIER_HOME
    atelier apply <pass.json> | --stdin
            [--home DIR] [--image-out PATH]
                                  commit a JSON editing pass and optionally save its contact sheet
    atelier call <tool> ['<json>' | --file PATH | --stdin]
            [--home DIR] [--image-out PATH]
                                  run one tool call in-process — the whole op
                                  surface, scriptable from a shell. --image-out saves
                                  an inline image; stdout gets the JSON report.
                                  exit 0 ok, 1 tool/output error, 2 bad call
    atelier init                  stamp ./.atelier so this directory keeps its
                                  own art and recipes
    atelier tools [--markdown|--schema <name>]
                                  list the tools (plain text; --markdown emits the
                                  full reference; --schema dumps one input schema)
    atelier skills                the shipped skills; `skills install [--for claude|codex|cursor|all]`
                                  writes them for your agent (~/.claude/skills by default, --dir DIR
                                  for anywhere else), `skills show <name>` prints one
    atelier --version             print the version

ENVIRONMENT:
    ATELIER_HOME             where documents/exports live (default ~/.atelier)
    ATELIER_HTTP             HTTP bind address (alternative to --http)
    ATELIER_HTTP_TOKEN       bearer token; required for non-loopback HTTP
    ATELIER_ALLOWED_HOSTS    extra allowed Host headers (DNS-rebinding guard)
    ATELIER_IMPORT_ROOT      HTTP-only root for relative reference-image paths
    ATELIER_EXPORT_ROOT      HTTP-only root for relative output paths
    ATELIER_LOG              log filter (RUST_LOG syntax; default info, output on stderr)

STORE:
    --home DIR overrides ATELIER_HOME, then ./.atelier, then ~/.atelier.
    Tools refuse unsupported or corrupt documents and leave them unchanged.
    library verify inspects saved data without changing it; library reset
    replaces one damaged document with a blank one after confirmation, and
    keeps documents that are only in another format.
";

/// Agents that load the standard `SKILL.md`: `--for` selector → skills dir
/// under the user's home. Codex and Cursor additionally read project-level
/// skill directories; that is what `--dir` is for.
const SKILL_TARGETS: &[&str] = &["claude", "codex", "cursor"];

/// Root directory for one client's skills, under the user's home. `--dir`
/// writes them anywhere else.
fn skill_target_root(target: &str, home: &std::path::Path) -> Option<std::path::PathBuf> {
    match target {
        "claude" => Some(home.join(".claude")),
        "codex" => Some(home.join(".agents")),
        "cursor" => Some(home.join(".cursor")),
        _ => None,
    }
}

/// `atelier skills` — inspect or install the shipped skills. Pure markdown
/// generation from the typed registry; no network, no key.
fn skills_cmd(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        // Write each SKILL.md for the selected agent(s) into <dir>/<name>/SKILL.md.
        Some("install") => {
            const USAGE: &str =
                "usage: atelier skills install [--for claude|codex|cursor|all | --dir DIR]";
            let options = &args[1..];
            if options
                .iter()
                .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
            {
                println!("{USAGE}");
                return 0;
            }
            let (flag, value) = match options {
                [] => ("--for", "claude"),
                [flag, value]
                    if matches!(flag.as_str(), "--for" | "--dir")
                        && !value.is_empty()
                        && !value.starts_with('-') =>
                {
                    (flag.as_str(), value.as_str())
                }
                _ => {
                    eprintln!("{USAGE}");
                    return 2;
                }
            };
            let dirs: Vec<std::path::PathBuf> = if flag == "--dir" {
                vec![std::path::PathBuf::from(value)]
            } else {
                // Agent skills dirs, not near the document store.
                let home = service::home().unwrap_or_else(|| std::path::PathBuf::from("."));
                match value {
                    "all" => SKILL_TARGETS
                        .iter()
                        .filter_map(|target| skill_target_root(target, &home))
                        .map(|root| root.join("skills"))
                        .collect(),
                    target => match skill_target_root(target, &home) {
                        Some(root) => vec![root.join("skills")],
                        None => {
                            eprintln!(
                                "atelier: unknown --for '{target}' (claude | codex | cursor | all)"
                            );
                            return 2;
                        }
                    },
                }
            };
            for dir in &dirs {
                match write_skills(dir) {
                    Ok(count) => eprintln!("installed {count} skills into {}", dir.display()),
                    Err(e) => {
                        eprintln!("atelier: {e}");
                        return 1;
                    }
                }
            }
            0
        }
        // Print one skill's SKILL.md.
        Some("show") => match args.get(1).and_then(|n| skills::Skill::by_short(n)) {
            Some(sk) => {
                print!("{}", sk.skill_md());
                0
            }
            None => {
                eprintln!("atelier: skills show <sprite|scene|review>");
                2
            }
        },
        None => {
            for sk in skills::ALL {
                println!("  {:<14} {}", sk.short, first_sentence(sk.description));
            }
            0
        }
        Some(other) => {
            eprintln!("atelier: unknown skills command '{other}' (install | show <name>)");
            2
        }
    }
}

/// Write each shipped skill to `<dir>/<name>/SKILL.md`, replacing existing
/// copies. Returns how many were written.
fn write_skills(dir: &std::path::Path) -> Result<usize, String> {
    for sk in skills::ALL {
        fsutil::write_text(&dir.join(sk.name).join("SKILL.md"), &sk.skill_md())?;
    }
    Ok(skills::ALL.len())
}

/// Value following `flag` in `args`, if present.
fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn first_sentence(s: &str) -> &str {
    s.split_once(". ").map(|(a, _)| a).unwrap_or(s)
}

/// Install the global `tracing` subscriber. Logs go to **stderr only** —
/// stdout is the stdio MCP transport, so a single log line there corrupts the
/// protocol stream. `ATELIER_LOG` uses `RUST_LOG` syntax (e.g. `debug`,
/// `atelier_mcp=trace`); default `info`, or `warn` when `quiet` so per-call
/// lines do not cut through output a person is reading.
fn init_logging(quiet: bool) {
    use std::io::IsTerminal;
    use tracing_subscriber::EnvFilter;
    // rmcp's per-request transport lifecycle chatters at info — three lines
    // per call under the stateless HTTP transport. Our own per-call line is
    // the signal; rmcp speaks only when something is wrong.
    let default = if quiet { "warn" } else { "info,rmcp=warn" };
    let filter = EnvFilter::try_from_env("ATELIER_LOG").unwrap_or_else(|_| EnvFilter::new(default));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        // The daemon's stderr is a log file; escape codes would gunk it up.
        .with_ansi(std::io::stderr().is_terminal())
        .init();
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    init_logging(
        args.get(1).is_some_and(|command| command == "replay")
            && args.iter().any(|arg| arg == "--show"),
    );

    // Subcommands / flags that don't start the server.
    match args.get(1).map(|s| s.as_str()) {
        // Background daemon management (systemd --user). The verb is
        // args[1], which service::run dispatches on directly.
        Some("install") | Some("status") => std::process::exit(service::run(&args[1..])),
        // Register with the agents on PATH and install their skills.
        Some("connect") => std::process::exit(connect::run(&args[2..])),
        // Remove the registrations, daemon, installed skills, and this binary.
        Some("uninstall") => std::process::exit(uninstall::run(&args[2..])),
        // Inspect / prune the document store.
        Some("library") => std::process::exit(library::run(&args[2..]).await),
        // The CLI front door: one tool call, in-process, through dispatch.
        Some("call") => std::process::exit(call::run(&args[2..], false).await),
        Some("apply") => std::process::exit(call::run(&args[2..], true).await),
        // Stamp ./.atelier, opting into a directory-local store.
        Some("init") => std::process::exit(init::run(&args[2..])),
        // Runs inside this runtime: an in-process dispatch loop, no transport.
        Some("replay") => std::process::exit(replay::run(&args[2..]).await),
        Some("--version") | Some("-V") => {
            println!("atelier {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        // List the tools (generated from the live registry). Plain text by
        // default; `--markdown` emits the complete reference;
        // `--schema <name>` dumps one tool's input JSON schema.
        Some("tools") => {
            let rest = &args[2..];
            if let Some(name) = flag_value(rest, "--schema") {
                match server::Atelier::registry_tools()
                    .into_iter()
                    .find(|t| t.name.as_ref() == name)
                {
                    Some(t) => println!(
                        "{}",
                        serde_json::to_string_pretty(&t.input_schema).unwrap_or_default()
                    ),
                    None => {
                        eprintln!("atelier: unknown tool '{name}' — see `atelier tools`");
                        std::process::exit(2);
                    }
                }
            } else if rest.iter().any(|a| a == "--markdown") {
                print!("{}", server::tools_markdown());
            } else {
                print!("{}", server::tools_text());
            }
            return Ok(());
        }
        // Emit the shipped skills. `install [--dir DIR]` writes SKILL.md files
        // for supported agents; bare / `show <name>` prints. No network, no key.
        Some("skills") => std::process::exit(skills_cmd(&args[2..])),
        Some("--help") | Some("-h") => {
            println!("{HELP}");
            return Ok(());
        }
        // Any other first token that isn't a known server flag is a mistake —
        // erroring beats silently starting the stdio server (which then blocks
        // on stdin) under a typo like `atelier serve`.
        Some(other) if !matches!(other, "--http" | "--compact") => {
            eprintln!("atelier: unknown argument '{other}'\n\n{HELP}");
            std::process::exit(2);
        }
        _ => {}
    }

    // Resolve HTTP address from --http flag or env; otherwise stdio. The next
    // token is the address only when it isn't another flag; otherwise default.
    let mut http_addr: Option<String> = std::env::var("ATELIER_HTTP").ok();
    let mut compact = false;
    let mut flags = args[1..].iter().peekable();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--compact" => compact = true,
            "--http" => {
                http_addr = Some(
                    flags
                        .next_if(|value| !value.starts_with("--"))
                        .cloned()
                        .unwrap_or_else(|| "127.0.0.1:8765".into()),
                );
            }
            other => {
                eprintln!("atelier: unknown server argument '{other}'");
                std::process::exit(2);
            }
        }
    }

    match http_addr {
        Some(addr) => {
            let mut allowed: Vec<String> = std::env::var("ATELIER_ALLOWED_HOSTS")
                .ok()
                .map(|s| {
                    s.split(',')
                        .map(|h| h.trim().to_string())
                        .filter(|h| !h.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            // Allow the bind host itself (with and without port).
            allowed.push(addr.clone());
            if let Some((host, _)) = addr.rsplit_once(':') {
                allowed.push(host.to_string());
            }
            server::run_http_with_compact_tools(&addr, allowed, compact).await
        }
        None => server::run_with_compact_tools(compact).await,
    }
}

#[cfg(test)]
mod tests {
    use super::{HELP, skill_target_root};
    use std::path::Path;

    #[test]
    fn core_commands_are_listed() {
        assert!(
            HELP.contains("atelier library"),
            "USAGE still lists its neighbours"
        );
        for cmd in ["atelier call", "atelier init", "atelier replay"] {
            assert!(HELP.contains(cmd), "USAGE must list the {cmd} subcommand");
        }
        assert!(HELP.contains("pack <id> --out FILE"));
        assert!(HELP.contains("unpack FILE [--home DIR] [--replace --yes]"));
    }

    #[test]
    fn each_skill_target_resolves_under_the_user_home() {
        let home = Path::new("user-home");
        assert_eq!(
            skill_target_root("claude", home),
            Some(home.join(".claude"))
        );
        assert_eq!(skill_target_root("codex", home), Some(home.join(".agents")));
        assert_eq!(
            skill_target_root("cursor", home),
            Some(home.join(".cursor"))
        );
        assert_eq!(skill_target_root("unknown", home), None);
    }
}
