//! Bundled drawing guides and the `atelier skills` command.
//!
//! The prose and metadata live in [`atelier_mcp::skills`], shared with MCP
//! Prompts and Resources. This module resolves the destinations shared by
//! `connect` and `uninstall`.

use std::path::{Path, PathBuf};

pub use atelier_mcp::skills::{ALL, Skill};

/// Skill search directories relative to the user's home, in installation order.
pub(crate) const TARGETS: &[(&str, &str)] = &[
    ("claude", ".claude"),
    ("codex", ".agents"),
    ("cursor", ".cursor"),
    ("gemini", ".gemini"),
];

pub(crate) fn target_directories(
    home: &Path,
) -> impl Iterator<Item = (&'static str, PathBuf)> + '_ {
    TARGETS
        .iter()
        .copied()
        .map(move |(name, root)| (name, home.join(root).join("skills")))
}

pub(crate) fn target_directory(target: &str, home: &Path) -> Option<PathBuf> {
    target_directories(home)
        .find(|(name, _)| *name == target)
        .map(|(_, directory)| directory)
}

/// `atelier skills` — inspect or install the shipped skills. Pure markdown
/// generation from the typed registry; no network, no key.
pub(crate) fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        // Write each SKILL.md for the selected agent(s) into <dir>/<name>/SKILL.md.
        Some("install") => {
            const USAGE: &str =
                "usage: atelier skills install [--for claude|codex|cursor|gemini|all | --dir DIR]";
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
            let dirs: Vec<PathBuf> = if flag == "--dir" {
                vec![PathBuf::from(value)]
            } else {
                // Agent skills dirs, not near the document store.
                let home = crate::service::home().unwrap_or_else(|| PathBuf::from("."));
                match value {
                    "all" => target_directories(&home)
                        .map(|(_, directory)| directory)
                        .collect(),
                    target => match target_directory(target, &home) {
                        Some(directory) => vec![directory],
                        None => {
                            eprintln!(
                                "atelier: unknown --for '{target}' (claude | codex | cursor | gemini | all)"
                            );
                            return 2;
                        }
                    },
                }
            };
            for dir in &dirs {
                match write_to(dir) {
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
        Some("show") => {
            if args
                .get(1)
                .is_some_and(|arg| matches!(arg.as_str(), "--help" | "-h"))
            {
                let names = ALL.iter().map(|s| s.short).collect::<Vec<_>>().join("|");
                println!("usage: atelier skills show <{names}>");
                return 0;
            }
            match args.get(1).and_then(|n| Skill::by_short(n)) {
                Some(sk) if args.len() == 2 => {
                    print!("{}", sk.skill_md());
                    0
                }
                _ => {
                    let names = ALL.iter().map(|s| s.short).collect::<Vec<_>>().join("|");
                    eprintln!("atelier: skills show <{names}>");
                    2
                }
            }
        }
        Some("--help" | "-h") => {
            let names = ALL.iter().map(|s| s.short).collect::<Vec<_>>().join("|");
            println!(
                "usage:\n  \
                   atelier skills\n  \
                   atelier skills show <{names}>\n  \
                   atelier skills install [--for AGENT|all | --dir DIR]"
            );
            0
        }
        None => {
            for sk in ALL {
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
pub(crate) fn write_to(dir: &Path) -> Result<usize, String> {
    for sk in ALL {
        crate::fsutil::write_text(&dir.join(sk.name).join("SKILL.md"), &sk.skill_md())?;
    }
    Ok(ALL.len())
}

fn first_sentence(s: &str) -> &str {
    s.split_once(". ").map(|(a, _)| a).unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use atelier_mcp::skills::SPRITE;

    use super::*;

    #[test]
    fn bodies_are_pure_prose_no_frontmatter() {
        for sk in ALL {
            assert!(
                !sk.body.trim_start().starts_with("---"),
                "{} body still has frontmatter — metadata belongs in Rust",
                sk.name
            );
            assert!(sk.body.contains("#"), "{} body looks empty", sk.name);
        }
    }

    #[test]
    fn skill_md_round_trips_name_and_body() {
        let md = SPRITE.skill_md();
        assert!(md.starts_with("---\nname: atelier-sprite\n"));
        assert!(md.contains("description: Draw a single"));
        assert!(md.contains("# Drawing one subject"), "prose body missing");
    }

    #[test]
    fn short_selectors_resolve() {
        assert_eq!(Skill::by_short("scene").unwrap().name, "atelier-scene");
        assert_eq!(Skill::by_short("font").unwrap().name, "atelier-font");
        assert_eq!(
            Skill::by_short("motion").map(|skill| skill.name),
            atelier_mcp::MOTION_ENABLED.then_some("atelier-motion")
        );
        assert!(Skill::by_short("nope").is_none());
        assert_eq!(ALL.len(), 4 + usize::from(atelier_mcp::MOTION_ENABLED));
    }

    #[test]
    fn checkpoint_examples_use_the_advertised_action_field() {
        for skill in ALL {
            assert!(
                !skill.body.contains("doc_checkpoint op="),
                "{} uses the unsupported checkpoint op field",
                skill.name
            );
            assert!(
                skill.body.contains("doc_checkpoint action=save"),
                "{} should show the safe checkpoint form",
                skill.name
            );
        }
    }

    #[test]
    fn each_skill_target_resolves_under_the_user_home() {
        let home = Path::new("user-home");
        assert_eq!(
            target_directory("claude", home),
            Some(home.join(".claude/skills"))
        );
        assert_eq!(
            target_directory("codex", home),
            Some(home.join(".agents/skills"))
        );
        assert_eq!(
            target_directory("cursor", home),
            Some(home.join(".cursor/skills"))
        );
        assert_eq!(
            target_directory("gemini", home),
            Some(home.join(".gemini/skills"))
        );
        assert_eq!(target_directory("unknown", home), None);
    }
}
