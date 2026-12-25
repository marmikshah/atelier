//! `atelier completions <bash|zsh|fish>` — shell completion scripts generated
//! directly from the live CLI subcommands and `ToolName::ALL` registry.

use atelier_studio::ToolName;

const USAGE: &str = "usage: atelier completions <bash|zsh|fish>";

pub(crate) fn run(args: &[String]) -> i32 {
    match args {
        [arg] if matches!(arg.as_str(), "--help" | "-h") => {
            println!("{USAGE}");
            0
        }
        [shell] => match generate(shell) {
            Some(script) => {
                print!("{script}");
                0
            }
            None => {
                eprintln!(
                    "atelier completions: unknown shell '{shell}' (expected bash, zsh, or fish)\n{USAGE}"
                );
                2
            }
        },
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn tool_words() -> String {
    ToolName::ALL
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn agent_words() -> String {
    crate::connect::AGENTS
        .iter()
        .map(|agent| agent.command)
        .collect::<Vec<_>>()
        .join(" ")
}

fn skill_words() -> String {
    crate::skills::ALL
        .iter()
        .map(|skill| skill.short)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn generate(shell: &str) -> Option<String> {
    let tools = tool_words();
    let agents = agent_words();
    let skills = skill_words();
    let skill_targets = crate::skills::TARGETS
        .iter()
        .map(|&(name, _)| name)
        .chain(["all"])
        .collect::<Vec<_>>()
        .join(" ");
    match shell {
        "bash" => Some(format!(
            r#"_atelier() {{
    local cur prev cmd
    COMPREPLY=()
    cur="${{COMP_WORDS[COMP_CWORD]}}"
    prev="${{COMP_WORDS[COMP_CWORD-1]}}"
    cmd="${{COMP_WORDS[1]:-}}"

    if [[ $COMP_CWORD -eq 1 ]]; then
        COMPREPLY=( $(compgen -W "demo new list preview export doctor build check diff pack tiles import call apply replay dsl library init tools skills connect install status uninstall completions --http --compact --version --help" -- "$cur") )
        return 0
    fi

    case "$cmd" in
        call)
            if [[ $COMP_CWORD -eq 2 ]]; then
                COMPREPLY=( $(compgen -W "{tools}" -- "$cur") )
            else
                COMPREPLY=( $(compgen -W "--file --stdin --home --image-out --help" -- "$cur") )
            fi
            ;;
        init)
            COMPREPLY=( $(compgen -W "--template godot --help" -- "$cur") )
            ;;
        build)
            COMPREPLY=( $(compgen -f -W "--manifest-path --watch --release --json --help" -- "$cur") )
            ;;
        check)
            COMPREPLY=( $(compgen -f -W "--manifest-path --max-size --max-colors --palette --strict --json --help" -- "$cur") )
            ;;
        tiles)
            COMPREPLY=( $(compgen -f -W "--out --map --background --inset --json --help" -- "$cur") )
            ;;
        diff)
            COMPREPLY=( $(compgen -f -W "--playback --render-only --out --json --help" -- "$cur") )
            ;;
        pack)
            COMPREPLY=( $(compgen -f -W "--out --max-size --padding --extrude --trim --deduplicate --power-of-two --json --help" -- "$cur") )
            ;;
        import)
            COMPREPLY=( $(compgen -f -W "--name --tile-w --tile-h --auto --duration-ms --transparent --preview --home --json --help" -- "$cur") )
            ;;
        apply)
            COMPREPLY=( $(compgen -f -W "--dry-run --stdin --home --image-out --help" -- "$cur") )
            ;;
        replay)
            if [[ "$prev" == "--color" ]]; then
                COMPREPLY=( $(compgen -W "auto always never" -- "$cur") )
            else
                COMPREPLY=( $(compgen -f -W "--show --debug --step --frame --image-out --export --scale --home --color --verbose --json --help" -- "$cur") )
            fi
            ;;
        library)
            if [[ $COMP_CWORD -eq 2 ]]; then
                COMPREPLY=( $(compgen -W "verify pack unpack rm reset --json --home --help" -- "$cur") )
            else
                COMPREPLY=( $(compgen -W "--json --home --out --replace --yes --prefix --all --discard-unsupported --help" -- "$cur") )
            fi
            ;;
        tools)
            if [[ "$prev" == "--schema" ]]; then
                COMPREPLY=( $(compgen -W "{tools}" -- "$cur") )
            else
                COMPREPLY=( $(compgen -W "--markdown --json --schema --help" -- "$cur") )
            fi
            ;;
        skills)
            if [[ $COMP_CWORD -eq 2 ]]; then
                COMPREPLY=( $(compgen -W "install show --help" -- "$cur") )
            elif [[ "${{COMP_WORDS[2]:-}}" == "show" ]]; then
                COMPREPLY=( $(compgen -W "{skills}" -- "$cur") )
            elif [[ "$prev" == "--for" ]]; then
                COMPREPLY=( $(compgen -W "{skill_targets}" -- "$cur") )
            elif [[ "$prev" == "--dir" ]]; then
                COMPREPLY=( $(compgen -d -- "$cur") )
            else
                COMPREPLY=( $(compgen -W "--for --dir --help" -- "$cur") )
            fi
            ;;
        connect)
            COMPREPLY=( $(compgen -W "--if-missing --compact --help {agents}" -- "$cur") )
            ;;
        completions)
            COMPREPLY=( $(compgen -W "bash zsh fish" -- "$cur") )
            ;;
        dsl)
            if [[ $COMP_CWORD -eq 2 ]]; then
                COMPREPLY=( $(compgen -W "encode decode score decompile corrupt --help" -- "$cur") )
            else
                COMPREPLY=( $(compgen -f -W "--prune --no-id --json --out --stdin --doc-id --ref --width --height --frames --require-palette --tile-seam --tile-w --tile-h --duration-ms --layered-json --flaw --seed --home --help" -- "$cur") )
            fi
            ;;
        uninstall)
            COMPREPLY=( $(compgen -W "--documents --yes --help" -- "$cur") )
            ;;
        install)
            COMPREPLY=( $(compgen -W "--port --bind --home --help" -- "$cur") )
            ;;
        status)
            COMPREPLY=( $(compgen -W "--json --help" -- "$cur") )
            ;;
    esac
}}
complete -F _atelier atelier
"#
        )),
        "zsh" => Some(format!(
            r#"#compdef atelier

_atelier() {{
    local -a commands tools skills
    commands=(
        'build:Build assets from atelier.toml'
        'check:Validate asset exports'
        'tiles:Create terrain tiles and Tiled maps'
        'diff:Compare sprites'
        'pack:Pack texture atlases'
        'import:Import an editable sprite'
        'demo:Make a bundled animation'
        'new:Create a document'
        'list:List documents'
        'preview:Save a frame or watch live edits'
        'export:Save a new copy'
        'doctor:Check the selected store'
        'call:Run one tool call in-process'
        'apply:Commit a JSON editing pass'
        'replay:Replay a recipe, A-DSL file, or document journal'
        'dsl:Transpile A-DSL, score RLVR rewards, decompile, or corrupt-and-repair'
        'library:Inspect, verify, archive, reset, or prune documents'
        'init:Stamp a directory-local ./.atelier store'
        'tools:List tools or dump schemas'
        'skills:Inspect or install bundled agent skills'
        'connect:Register MCP server and skills with agents'
        'install:Install or reconfigure Linux systemd user daemon'
        'status:Show Linux daemon status'
        'uninstall:Remove Atelier registrations, skills, and binary'
        'completions:Emit shell completion script'
    )
    tools=({tools})
    skills=({skills})

    if (( CURRENT == 2 )); then
        _describe 'command' commands
        return
    fi

    case "${{words[2]}}" in
        call)
            if (( CURRENT == 3 )); then
                compadd -a tools
            else
                _arguments '--file[Read JSON args from file]:file:_files' '--stdin[Read JSON args from stdin]' '--home[Store home]:dir:_files -/' '--image-out[Save inline PNG]:file:_files' '--help[Show help]'
            fi
            ;;
        init)
            _arguments '--template:starter:(godot)' '--help'
            ;;
        build)
            _arguments '*:source:_files' '--manifest-path:manifest-path:_files' '--watch' '--release' '--json' '--help'
            ;;
        check)
            _arguments '*:source:_files' '--manifest-path:file:_files' '--max-size' '--max-colors' '--palette' '--strict' '--json' '--help'
            ;;
        tiles)
            _arguments '*:source:_files' '--out:file:_files' '--map:file:_files' '--background:file:_files' '--inset' '--json' '--help'
            ;;
        diff)
            _arguments '*:source:_files' '--playback' '--render-only' '--out:out:_files' '--json' '--help'
            ;;
        pack)
            _arguments '*:source:_files' '--out:out:_files' '--max-size' '--padding' '--extrude' '--trim' '--deduplicate' '--power-of-two' '--json' '--help'
            ;;
        import)
            _arguments '*:source:_files' '--name' '--tile-w' '--tile-h' '--auto' '--duration-ms' '--transparent' '--preview:preview:_files' '--home:home:_files' '--json' '--help'
            ;;
        apply)
            _arguments '1:pass:_files' '--dry-run[Preview without committing]' '--stdin[Read pass from stdin]' '--home[Store home]:dir:_files -/' '--image-out[Save contact sheet]:file:_files' '--help[Show help]'
            ;;
        replay)
            _arguments '1:recipe:_files' '--show[Preview changed pixels in terminal]' '--debug[Step through a replay]' '--step[Operation number or last]:step:' '--frame[Animation frame]:frame:' '--image-out[Save PNG]:file:_files' '--json[Machine-readable output]' '--export[Export GIF]:gif:_files' '--scale[GIF scale 1..16]:scale:' '--home[Store home]:dir:_files -/' '--color[Colour mode]:mode:(auto always never)' '--help[Show help]'
            ;;
        library)
            if (( CURRENT == 3 )); then
                compadd verify pack unpack rm reset --json --home --help
            fi
            ;;
        tools)
            if [[ "${{words[CURRENT-1]}}" == "--schema" ]]; then
                compadd -a tools
            else
                compadd --markdown --json --schema --help
            fi
            ;;
        skills)
            if (( CURRENT == 3 )); then
                compadd -- install show --help
            elif [[ "${{words[3]}}" == "show" ]]; then
                compadd -a skills
            elif [[ "${{words[CURRENT-1]}}" == "--for" ]]; then
                compadd -- {skill_targets}
            elif [[ "${{words[CURRENT-1]}}" == "--dir" ]]; then
                _files -/
            else
                compadd -- --for --dir --help
            fi
            ;;
        connect)
            compadd -- --if-missing --compact --help {agents}
            ;;
        completions)
            compadd bash zsh fish
            ;;
        dsl)
            if (( CURRENT == 3 )); then
                compadd encode decode score decompile corrupt --help
            fi
            ;;
    esac
}}

_atelier "$@"
"#
        )),
        "fish" => {
            let mut out = String::from(
                "complete -c atelier -f\n\
                 complete -c atelier -n '__fish_use_subcommand' -a 'demo new list preview export doctor build check diff pack tiles import call apply replay dsl library init tools skills connect install status uninstall completions'\n",
            );
            for tool in ToolName::ALL {
                out.push_str(&format!(
                    "complete -c atelier -n '__fish_seen_subcommand_from call; and not __fish_seen_subcommand_from {tools}' -a '{tool}'\n"
                ));
            }
            out.push_str(
                "complete -c atelier -n '__fish_seen_subcommand_from library' -a 'verify pack unpack rm reset'\n\
                 complete -c atelier -n '__fish_seen_subcommand_from completions' -a 'bash zsh fish'\n\
                 complete -c atelier -n '__fish_seen_subcommand_from dsl' -a 'encode decode score decompile corrupt'\n\
                 complete -c atelier -n '__fish_seen_subcommand_from init' -l template -x -a godot\n\
                 complete -c atelier -n '__fish_seen_subcommand_from build' -F -l manifest-path -l watch -l release -l json -l help\n\
                 complete -c atelier -n '__fish_seen_subcommand_from check' -F -l manifest-path -l max-size -l max-colors -l palette -l strict -l json -l help\n\
                 complete -c atelier -n '__fish_seen_subcommand_from tiles' -F -l out -l map -l background -l inset -l json -l help\n\
                 complete -c atelier -n '__fish_seen_subcommand_from diff' -F -l playback -l render-only -l out -l json -l help\n\
                 complete -c atelier -n '__fish_seen_subcommand_from pack' -F -l out -l max-size -l padding -l extrude -l trim -l deduplicate -l power-of-two -l json -l help\n\
                 complete -c atelier -n '__fish_seen_subcommand_from import' -F -l name -l tile-w -l tile-h -l auto -l duration-ms -l transparent -l preview -l home -l json -l help\n\
                 complete -c atelier -n '__fish_seen_subcommand_from tools' -l markdown -l json -l schema -l help\n",
            );
            out.push_str(&format!(
                "complete -c atelier -n '__fish_seen_subcommand_from connect' -l if-missing -l compact -l help\n\
                 complete -c atelier -n '__fish_seen_subcommand_from connect' -a '{agents}'\n\
                 complete -c atelier -n '__fish_seen_subcommand_from skills; and not __fish_seen_subcommand_from install show' -a 'install show'\n\
                 complete -c atelier -n '__fish_seen_subcommand_from skills; and __fish_seen_subcommand_from install' -l for -x -a '{skill_targets}'\n\
                 complete -c atelier -n '__fish_seen_subcommand_from skills; and __fish_seen_subcommand_from install' -l dir -r -F\n"
            ));
            for skill in crate::skills::ALL {
                out.push_str(&format!(
                    "complete -c atelier -n '__fish_seen_subcommand_from show' -a '{}'\n",
                    skill.short
                ));
            }
            Some(out)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_install_completes_only_installable_targets() {
        for shell in ["bash", "zsh", "fish"] {
            let script = generate(shell).expect(shell);
            let targets = script
                .lines()
                .find(|line| line.contains("gemini all"))
                .expect(shell);
            assert!(targets.contains("claude codex cursor gemini all"));
            for unsupported in ["claude-desktop", "windsurf", "zed"] {
                assert!(!targets.contains(unsupported), "{shell}: {targets}");
            }
            assert!(script.contains("if-missing"), "{shell}");
            assert!(script.contains(&agent_words()), "{shell}");
        }
    }

    #[test]
    fn generates_completions_containing_live_tools_for_all_three_shells() {
        for shell in ["bash", "zsh", "fish"] {
            let script = generate(shell).expect(shell);
            assert!(script.contains("doc_paint_grid"), "{shell} missing tools");
            assert!(script.contains("doc_apply"), "{shell} missing doc_apply");
            for word in ["manifest-path", "power-of-two", "tile-w"] {
                assert!(script.contains(word), "{shell} missing {word}");
            }
            assert!(script.contains("completions"), "{shell} missing subcommand");
        }
        assert!(generate("powershell").is_none());
    }
}
