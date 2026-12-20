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

#![forbid(unsafe_code)]

// Store transactions use single-syscall atomic directory exchanges on Linux
// (`renameat2 RENAME_EXCHANGE`) and macOS (`renamex_np RENAME_SWAP`), falling
// back automatically to a store-locked, crash-journaled directory swap on
// Windows, *BSD, and network/FUSE filesystems (see `atelier-studio`).
// The optional background daemon uses Linux `systemd --user`.

use atelier_mcp::server;

mod args;
mod assets;
mod call;
mod completions;
mod connect;
mod dsl;
mod fsutil;
mod init;
mod library;
mod quick;
mod replay;
mod service;
mod skills;
mod uninstall;
mod watch;

const HELP: &str = "atelier — offline, headless pixel-art editing through a CLI and MCP server.

START HERE:
    atelier demo [cat|torch|potion|train] [--palette blue-fire|autumn]
    atelier new NAME [--size 32]       create a square document
    atelier list                       show documents, names and IDs
    atelier preview [NAME] [--watch]   save a PNG or follow live edits in a browser
    atelier export NAME FILE           .gif, .png, .apng, .aseprite, .recipe or .atelierpack
    atelier doctor                     check the selected store and bundled examples
    These commands also accept --home DIR and --json (except live watch).

ASSETS:
    atelier check [--strict] [--json]  validate project exports and budgets
    atelier build [--watch] [--json]   build game assets from atelier.toml
    atelier diff BEFORE AFTER          compare renders, timing and frame counts
    atelier tiles INPUT --out STEM    create connected terrain and a Tiled map
    atelier pack INPUT... --out STEM   create texture atlases and a JSON index
    atelier import FILE [--home DIR]   import Aseprite, PNG, GIF or APNG

USAGE:
    atelier                       run the MCP server over stdio (for clients that spawn it)
    atelier --http [ADDR]         run the streamable-HTTP MCP server (default 127.0.0.1:8765, endpoint /mcp)
    atelier --compact [--http [ADDR]]
                                  advertise seven MCP tools and look up other schemas on demand
    atelier install               install/reconfigure the background daemon; asks for port
            [--port PORT | --bind LOOPBACK_ADDR] [--home DIR]
    atelier status [--json]       show daemon state and log locations
    atelier connect [--compact] [AGENT]...
                                  register the MCP server and skills with installed agents
    atelier uninstall             remove atelier from this machine: its agent registrations,
            [--documents] [--yes]  the daemon, the installed agent skills, and this binary;
                                  keeps your documents unless --documents is passed;
                                  confirms first
    atelier library [--json] [--home DIR]
                                  list the documents in the store
            verify [--json] [--home DIR]
                                  validate stored metadata, cels, references, and journals
            pack <id> --out FILE [--home DIR]
                                  write a portable archive; never overwrites FILE
            unpack FILE [--home DIR] [--replace --yes]
                                  restore its UUID; replacement needs both flags
            rm <id>... | rm --prefix <p> | rm --all [--yes] [--home DIR]
                                  delete documents — permanent, confirms first
            reset <id> [--yes] [--discard-unsupported] [--home DIR]
                                  replace one damaged document with a blank canvas
    atelier replay <recipe|id>    replay a recipe file, or rebuild a document from its
                                  own journal (every document records one)
            [--show [--color auto|always|never]]
                                  save nothing; print each step with its layer name
                                  and the pixels it changed
            [--export FILE.gif [--scale N]] [--verbose|--json]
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
    atelier init [--template godot]
                                  stamp ./.atelier so this directory keeps its
                                  own art and recipes
    atelier tools [--markdown|--json|--schema <name>]
                                  list the tools (plain text; --markdown emits the
                                  full reference; --json dumps all schemas; --schema dumps one)
    atelier skills                the shipped skills; `skills install [--for AGENT|all]`
                                  writes them for your agent (~/.claude/skills by default, --dir DIR
                                  for anywhere else), `skills show <name>` prints one
    atelier dsl <encode|decode|score|decompile|corrupt>
                                  bijective A-DSL transpiler, zero-disk RLVR reward scorer,
                                  inverse-graphics decompiler, and corrupt-and-repair generator
    atelier completions <bash|zsh|fish>
                                  emit shell tab-completion script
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

fn help() -> std::borrow::Cow<'static, str> {
    #[cfg(feature = "voxel")]
    return HELP
        .replace("potion|train]", "potion|train|sprig]")
        .replace(
            "ASSETS:",
            "ASSETS:\n    atelier voxel INPUT --out FILE     generate a directional character pass",
        )
        .into();
    #[cfg(not(feature = "voxel"))]
    HELP.into()
}

/// Value following `flag` in `args`, if present.
#[allow(dead_code)]
fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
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
    let use_ansi = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        // The daemon's stderr is a log file; escape codes would gunk it up.
        .with_ansi(use_ansi)
        .init();
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    // Server modes (`atelier`, `atelier --http`, `atelier --compact`) emit
    // `info` telemetry on stderr by default; one-shot CLI subcommands default
    // to `warn` unless `ATELIER_LOG` is set explicitly.
    init_logging(
        args.get(1)
            .is_some_and(|arg| !matches!(arg.as_str(), "--http" | "--compact")),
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
        Some(cmd @ ("demo" | "new" | "preview" | "export" | "doctor")) => {
            std::process::exit(quick::run(cmd, &args[2..]).await)
        }
        #[cfg(feature = "voxel")]
        Some("voxel") => std::process::exit(assets::run(&args).await),
        Some("check" | "build" | "diff" | "pack" | "tiles" | "import") => {
            std::process::exit(assets::run(&args).await)
        }
        Some("list") => std::process::exit(library::run_list(&args[2..])),
        Some("library") => std::process::exit(library::run(&args[2..]).await),
        // The CLI front door: one tool call, in-process, through dispatch.
        Some("call") => std::process::exit(call::run(&args[2..], false).await),
        Some("apply") => std::process::exit(call::run(&args[2..], true).await),
        // Stamp ./.atelier, opting into a directory-local store.
        Some("init") => std::process::exit(init::run(&args[2..])),
        // Runs inside this runtime: an in-process dispatch loop, no transport.
        Some("replay") => std::process::exit(replay::run(&args[2..])),
        Some("--version") | Some("-V") => {
            println!("atelier {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        // List the tools (generated from the live registry). Plain text by
        // default; `--markdown` emits the complete reference;
        // `--schema <name>` dumps one tool's input JSON schema.
        Some("tools") => {
            const TOOLS_USAGE: &str =
                "usage: atelier tools [--markdown | --json | --schema <name>]";
            match &args[2..] {
                [] => print!("{}", server::tools_text()),
                [flag] if matches!(flag.as_str(), "--help" | "-h") => println!("{TOOLS_USAGE}"),
                [flag] if flag == "--markdown" => print!("{}", server::tools_markdown()),
                [flag] if flag == "--json" => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&server::Atelier::registry_tools())
                            .unwrap_or_default()
                    );
                }
                [flag, name] if flag == "--schema" && !name.starts_with('-') => {
                    match server::Atelier::tool_definition(name) {
                        Some(t) => println!(
                            "{}",
                            serde_json::to_string_pretty(&t.input_schema).unwrap_or_default()
                        ),
                        None => {
                            eprintln!("atelier: unknown tool '{name}' — see `atelier tools`");
                            std::process::exit(2);
                        }
                    }
                }
                _ => {
                    eprintln!("atelier: invalid tools arguments\n{TOOLS_USAGE}");
                    std::process::exit(2);
                }
            }
            return Ok(());
        }
        // Emit the shipped skills. `install [--dir DIR]` writes SKILL.md files
        // for supported agents; bare / `show <name>` prints. No network, no key.
        Some("skills") => std::process::exit(skills::run(&args[2..])),
        Some("dsl") => std::process::exit(dsl::run(&args[2..])),
        Some("completions") => std::process::exit(completions::run(&args[2..])),
        Some("--help") | Some("-h") => {
            println!("{}", help());
            return Ok(());
        }
        // Any other first token that isn't a known server flag is a mistake —
        // erroring beats silently starting the stdio server (which then blocks
        // on stdin) under a typo like `atelier serve`.
        Some(other) if !matches!(other, "--http" | "--compact") => {
            eprintln!("atelier: unknown argument '{other}'\n\n{}", help());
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
    use super::HELP;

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
}
