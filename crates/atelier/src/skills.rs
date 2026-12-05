//! Bundled drawing guides and the `atelier skills` command.
//!
//! The prose lives in `skills/*.md`. This module owns its metadata, renders
//! each SKILL.md and resolves the destinations shared by connect and uninstall.

use std::path::{Path, PathBuf};

/// One skill: typed metadata plus a pure-prose markdown body (no frontmatter).
pub struct Skill {
    /// The agent skill name, e.g. `atelier-sprite`.
    pub name: &'static str,
    /// The short selector used on the command line, e.g. `sprite`.
    pub short: &'static str,
    /// One-line summary — the Claude frontmatter `description`.
    pub description: &'static str,
    /// The markdown body, authored in `skills/<short>.md`.
    pub body: &'static str,
}

pub const SPRITE: Skill = Skill {
    name: "atelier-sprite",
    short: "sprite",
    description: "Draw a single pixel-art subject — a character, creature, vehicle, prop, item or effect — as a layered, optionally animated atelier document. Use when asked to make a sprite, icon, or any one discrete object, still or animated. Builds it in parts on separate layers, looks at every pass, and fixes the specific thing that is wrong rather than redrawing. Driven through the atelier CLI (`atelier call`) or over MCP. For backgrounds and full scenes use atelier-scene; to judge finished art use atelier-review.",
    body: include_str!("../skills/sprite.md"),
};

pub const SCENE: Skill = Skill {
    name: "atelier-scene",
    short: "scene",
    description: "Draw a whole pixel-art picture — a background, environment, interior, landscape or composed scene — as a layered atelier document. Use when the subject is a place rather than an object, or when several elements must read together as one image. Builds it in depth bands on separate layers, looks at every pass, and fixes one band at a time rather than repainting the frame. Driven through the atelier CLI (`atelier call`) or over MCP. For a single object use atelier-sprite; to judge finished art use atelier-review.",
    body: include_str!("../skills/scene.md"),
};

pub const REVIEW: Skill = Skill {
    name: "atelier-review",
    short: "review",
    description: "Review finished or in-progress pixel art in an Atelier document. Use it to measure a sprite, scene, animation, or document set and propose a localized fix for each finding. It is read-only by default and works through `atelier call` or MCP. Use atelier-sprite or atelier-scene for creation workflows.",
    body: include_str!("../skills/review.md"),
};

/// Every shipped skill.
pub const ALL: &[&Skill] = &[&SPRITE, &SCENE, &REVIEW];

impl Skill {
    /// Resolve a short selector (`sprite`/`scene`/`review`) to a skill.
    pub fn by_short(short: &str) -> Option<&'static Skill> {
        ALL.iter().copied().find(|s| s.short == short)
    }

    /// The standard `SKILL.md`: YAML frontmatter over the prose body — the one
    /// file Claude Code, Codex and Cursor each load from their skills dir.
    pub fn skill_md(&self) -> String {
        format!(
            "---\nname: {}\ndescription: {}\n---\n\n{}\n",
            self.name,
            self.description,
            self.body.trim()
        )
    }
}

/// Skill search directories relative to the user's home, in installation order.
pub(crate) fn target_directories(
    home: &Path,
) -> impl Iterator<Item = (&'static str, PathBuf)> + '_ {
    [
        ("claude", ".claude"),
        ("codex", ".agents"),
        ("cursor", ".cursor"),
    ]
    .into_iter()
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
                                "atelier: unknown --for '{target}' (claude | codex | cursor | all)"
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
        Some("show") => match args.get(1).and_then(|n| Skill::by_short(n)) {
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
        assert!(Skill::by_short("nope").is_none());
        assert_eq!(ALL.len(), 3);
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
        assert_eq!(target_directory("unknown", home), None);
    }
}
