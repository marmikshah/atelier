//! `atelier dsl` — bijective `A-DSL` transpilation, dead-op DAG pruning,
//! zero-disk RLVR scoring, inverse-graphics decompilation, and corrupt-and-repair
//! trajectory generation.

use std::io::Read;
use std::path::{Path, PathBuf};

#[cfg(feature = "research")]
use atelier_studio::decompile::{
    CorruptFlaw, decompile_document_to_dsl, decompile_layered_manifest, decompile_spritesheet,
    generate_corrupt_and_repair,
};
use atelier_studio::dsl::{
    dsl_to_recipe, entries_to_dsl, is_dsl_source, parse_program, prune_dead_ops,
    recipe_to_dsl_with_options,
};
#[cfg(feature = "research")]
use atelier_studio::open_bounded;
#[cfg(feature = "research")]
use atelier_studio::rlvr::{MemorySession, RewardConfig, evaluate_program};
use atelier_studio::{MAX_JOURNAL_BYTES, write_export_bytes};
use serde_json::json;

#[cfg(not(feature = "research"))]
const USAGE: &str = "usage:
    atelier dsl encode <recipe|doc-id|--stdin> [--prune] [--no-id] [--json] [--out FILE] [--home DIR]
    atelier dsl decode <file.adsl|--stdin> [--doc-id UUID] [--out FILE]";

#[cfg(feature = "research")]
const USAGE: &str = "\
usage:
    atelier dsl encode <recipe|doc-id|--stdin> [--prune] [--no-id] [--json] [--out FILE] [--home DIR]
    atelier dsl decode <file.adsl|--stdin> [--doc-id UUID] [--out FILE]
    atelier dsl score <program|doc-id|--stdin> [--ref IMAGE.png] [--width W] [--height H]
                      [--frames N] [--require-palette] [--tile-seam] [--home DIR]
    atelier dsl decompile <image.png|program|doc-id> [--name NAME] [--tile-w W] [--tile-h H]
                          [--duration-ms MS] [--out FILE] [--home DIR]
    atelier dsl decompile --layered-json <manifest.json> [--out FILE]
    atelier dsl corrupt <program|doc-id|--stdin> [--flaw orphan_specks|pillow_shading|seam_pop|off_palette]
                        [--seed N] [--out FILE] [--home DIR]";

pub(crate) fn run(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h" | "help") {
        println!("{USAGE}");
        return 0;
    }
    match args[0].as_str() {
        "encode" => run_encode(&args[1..]),
        "decode" => run_decode(&args[1..]),
        #[cfg(feature = "research")]
        "score" => run_score(&args[1..]),
        #[cfg(feature = "research")]
        "decompile" => run_decompile(&args[1..]),
        #[cfg(feature = "research")]
        "corrupt" => run_corrupt(&args[1..]),
        #[cfg(not(feature = "research"))]
        "score" | "decompile" | "corrupt" => {
            eprintln!("This build omits the research feature. Use the standard Atelier binary.");
            2
        }
        other => {
            eprintln!("atelier dsl: unknown subcommand '{other}'\n{USAGE}");
            2
        }
    }
}

fn read_stdin_bounded() -> Result<String, String> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(MAX_JOURNAL_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read stdin: {e}"))?;
    if bytes.len() as u64 > MAX_JOURNAL_BYTES {
        return Err(format!(
            "stdin exceeds {MAX_JOURNAL_BYTES}-byte program limit"
        ));
    }
    String::from_utf8(bytes).map_err(|e| format!("stdin is not UTF-8: {e}"))
}

fn load_program_input(
    target: Option<&str>,
    stdin: bool,
    home: Option<&Path>,
) -> Result<String, (i32, String)> {
    match (target, stdin) {
        (Some(_), true) => Err((
            2,
            "pass either a source argument or --stdin, not both".into(),
        )),
        (None, false) => Err((
            2,
            "missing program source (file, doc-id, or --stdin)".into(),
        )),
        (None, true) => read_stdin_bounded().map_err(|e| (2, e)),
        (Some(t), false) => crate::replay::resolve_source(t, home).map_err(|e| (2, e)),
    }
}

fn write_or_print(text: &str, out_path: Option<&str>) -> Result<(), String> {
    if let Some(path) = out_path {
        write_export_bytes(Path::new(path), text.as_bytes())
            .map_err(|e| format!("cannot write {path}: {e}"))
    } else {
        print!("{text}");
        if !text.is_empty() && !text.ends_with('\n') {
            println!();
        }
        Ok(())
    }
}

fn run_encode(args: &[String]) -> i32 {
    let mut target: Option<&str> = None;
    let mut stdin = false;
    let mut prune = false;
    let mut include_id = true;
    let mut as_json = false;
    let mut out_path: Option<&str> = None;
    let mut home: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return 0;
            }
            "--stdin" => stdin = true,
            "--prune" => prune = true,
            "--no-id" => include_id = false,
            "--json" => as_json = true,
            "--out" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl encode: --out requires a file path\n{USAGE}");
                    return 2;
                };
                out_path = Some(v.as_str());
            }
            "--home" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl encode: --home requires a directory\n{USAGE}");
                    return 2;
                };
                home = Some(PathBuf::from(v));
            }
            flag if flag.starts_with('-') => {
                eprintln!("atelier dsl encode: unknown flag '{flag}'\n{USAGE}");
                return 2;
            }
            pos => {
                if target.is_some() {
                    eprintln!("atelier dsl encode: unexpected extra argument '{pos}'\n{USAGE}");
                    return 2;
                }
                target = Some(pos);
            }
        }
        i += 1;
    }

    let src = match load_program_input(target, stdin, home.as_deref()) {
        Ok(s) => s,
        Err((code, msg)) => {
            eprintln!("atelier dsl encode: {msg}");
            return code;
        }
    };

    let result = if is_dsl_source(&src) {
        parse_program(&src, None).and_then(|entries| {
            let orig_len = entries.len();
            let chosen = if prune {
                prune_dead_ops(&entries)
            } else {
                entries
            };
            let dsl = entries_to_dsl(&chosen, include_id)?;
            Ok((
                dsl.clone(),
                atelier_studio::dsl::DslStats {
                    original_entries: orig_len,
                    emitted_entries: chosen.len(),
                    pruned_entries: orig_len.saturating_sub(chosen.len()),
                    recipe_bytes: src.len(),
                    dsl_bytes: dsl.len(),
                },
            ))
        })
    } else {
        recipe_to_dsl_with_options(&src, prune, include_id)
    };

    let (dsl, stats) = match result {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("atelier dsl encode: {e}");
            return 1;
        }
    };

    let output = if as_json {
        let ratio = if stats.dsl_bytes == 0 {
            1.0
        } else {
            (stats.recipe_bytes as f64 / stats.dsl_bytes as f64 * 100.0).round() / 100.0
        };
        serde_json::to_string_pretty(&json!({
            "dsl": dsl,
            "original_entries": stats.original_entries,
            "emitted_entries": stats.emitted_entries,
            "pruned_entries": stats.pruned_entries,
            "input_bytes": stats.recipe_bytes,
            "dsl_bytes": stats.dsl_bytes,
            "compression_ratio": ratio,
        }))
        .unwrap_or_default()
    } else {
        dsl
    };

    if let Err(e) = write_or_print(&output, out_path) {
        eprintln!("atelier dsl encode: {e}");
        return 1;
    }
    0
}

fn run_decode(args: &[String]) -> i32 {
    let mut target: Option<&str> = None;
    let mut stdin = false;
    let mut doc_id: Option<&str> = None;
    let mut out_path: Option<&str> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return 0;
            }
            "--stdin" => stdin = true,
            "--doc-id" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl decode: --doc-id requires a UUIDv4\n{USAGE}");
                    return 2;
                };
                doc_id = Some(v.as_str());
            }
            "--out" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl decode: --out requires a file path\n{USAGE}");
                    return 2;
                };
                out_path = Some(v.as_str());
            }
            flag if flag.starts_with('-') => {
                eprintln!("atelier dsl decode: unknown flag '{flag}'\n{USAGE}");
                return 2;
            }
            pos => {
                if target.is_some() {
                    eprintln!("atelier dsl decode: unexpected extra argument '{pos}'\n{USAGE}");
                    return 2;
                }
                target = Some(pos);
            }
        }
        i += 1;
    }

    let src = match (target, stdin) {
        (Some(_), true) => {
            eprintln!("atelier dsl decode: pass either a file or --stdin, not both");
            return 2;
        }
        (None, false) => {
            eprintln!("atelier dsl decode: missing A-DSL file or --stdin\n{USAGE}");
            return 2;
        }
        (None, true) => match read_stdin_bounded() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("atelier dsl decode: {e}");
                return 2;
            }
        },
        (Some(path), false) => match crate::replay::read_source(Path::new(path), path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("atelier dsl decode: {e}");
                return 2;
            }
        },
    };

    let recipe = match dsl_to_recipe(&src, doc_id) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("atelier dsl decode: {e}");
            return 1;
        }
    };
    if let Err(e) = write_or_print(&recipe, out_path) {
        eprintln!("atelier dsl decode: {e}");
        return 1;
    }
    0
}

#[cfg(feature = "research")]
fn run_score(args: &[String]) -> i32 {
    let mut target: Option<&str> = None;
    let mut stdin = false;
    let mut ref_path: Option<&str> = None;
    let mut cfg = RewardConfig::default();
    let mut home: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return 0;
            }
            "--stdin" => stdin = true,
            "--require-palette" => cfg.require_locked_palette = true,
            "--tile-seam" => cfg.check_tile_seam = true,
            "--ref" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl score: --ref requires an image path\n{USAGE}");
                    return 2;
                };
                ref_path = Some(v.as_str());
            }
            "--width" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<u32>().ok()) else {
                    eprintln!("atelier dsl score: --width requires a positive integer");
                    return 2;
                };
                cfg.expected_width = Some(v);
            }
            "--height" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<u32>().ok()) else {
                    eprintln!("atelier dsl score: --height requires a positive integer");
                    return 2;
                };
                cfg.expected_height = Some(v);
            }
            "--frames" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<usize>().ok()) else {
                    eprintln!("atelier dsl score: --frames requires a positive integer");
                    return 2;
                };
                cfg.expected_frames = Some(v);
            }
            "--home" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl score: --home requires a directory");
                    return 2;
                };
                home = Some(PathBuf::from(v));
            }
            flag if flag.starts_with('-') => {
                eprintln!("atelier dsl score: unknown flag '{flag}'\n{USAGE}");
                return 2;
            }
            pos => {
                if target.is_some() {
                    eprintln!("atelier dsl score: unexpected extra argument '{pos}'\n{USAGE}");
                    return 2;
                }
                target = Some(pos);
            }
        }
        i += 1;
    }

    let src = match load_program_input(target, stdin, home.as_deref()) {
        Ok(s) => s,
        Err((code, msg)) => {
            eprintln!("atelier dsl score: {msg}");
            return code;
        }
    };

    let ref_img = match ref_path {
        None => None,
        Some(p) => match open_bounded(Path::new(p)) {
            Ok(img) => Some(img),
            Err(e) => {
                eprintln!("atelier dsl score: cannot load --ref '{p}': {e}");
                return 2;
            }
        },
    };

    let report = evaluate_program(&src, &cfg, ref_img.as_ref());
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    if report.valid { 0 } else { 1 }
}

#[cfg(feature = "research")]
fn run_decompile(args: &[String]) -> i32 {
    let mut target: Option<&str> = None;
    let mut layered_json: Option<&str> = None;
    let mut name: Option<&str> = None;
    let mut tile_w: Option<u32> = None;
    let mut tile_h: Option<u32> = None;
    let mut duration_ms: u32 = 100;
    let mut out_path: Option<&str> = None;
    let mut home: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return 0;
            }
            "--layered-json" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl decompile: --layered-json requires a manifest path");
                    return 2;
                };
                layered_json = Some(v.as_str());
            }
            "--name" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl decompile: --name requires a value");
                    return 2;
                };
                name = Some(v.as_str());
            }
            "--tile-w" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<u32>().ok()) else {
                    eprintln!("atelier dsl decompile: --tile-w requires a positive integer");
                    return 2;
                };
                tile_w = Some(v);
            }
            "--tile-h" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<u32>().ok()) else {
                    eprintln!("atelier dsl decompile: --tile-h requires a positive integer");
                    return 2;
                };
                tile_h = Some(v);
            }
            "--duration-ms" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<u32>().ok()) else {
                    eprintln!("atelier dsl decompile: --duration-ms requires a positive integer");
                    return 2;
                };
                duration_ms = v;
            }
            "--out" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl decompile: --out requires a file path");
                    return 2;
                };
                out_path = Some(v.as_str());
            }
            "--home" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl decompile: --home requires a directory");
                    return 2;
                };
                home = Some(PathBuf::from(v));
            }
            flag if flag.starts_with('-') => {
                eprintln!("atelier dsl decompile: unknown flag '{flag}'\n{USAGE}");
                return 2;
            }
            pos => {
                if target.is_some() {
                    eprintln!("atelier dsl decompile: unexpected extra argument '{pos}'");
                    return 2;
                }
                target = Some(pos);
            }
        }
        i += 1;
    }

    let dsl_res: Result<String, String> = if let Some(manifest_path) = layered_json {
        if target.is_some() {
            eprintln!(
                "atelier dsl decompile: cannot combine --layered-json with a positional target"
            );
            return 2;
        }
        let mpath = Path::new(manifest_path);
        let raw = match crate::replay::read_source(mpath, manifest_path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("atelier dsl decompile: {e}");
                return 2;
            }
        };
        decompile_layered_manifest(mpath, &raw)
    } else {
        let Some(tgt) = target else {
            eprintln!("atelier dsl decompile: missing target image or document\n{USAGE}");
            return 2;
        };
        let p = Path::new(tgt);
        let is_raster = p.is_file()
            && p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png" | "gif" | "webp" | "bmp"
                )
            });
        if is_raster {
            let sheet = match open_bounded(p) {
                Ok(img) => img,
                Err(e) => {
                    eprintln!("atelier dsl decompile: {e}");
                    return 1;
                }
            };
            let inferred_name =
                name.unwrap_or_else(|| p.file_stem().and_then(|s| s.to_str()).unwrap_or("sprite"));
            decompile_spritesheet(inferred_name, &sheet, tile_w, tile_h, duration_ms)
                .and_then(|entries| entries_to_dsl(&entries, false))
        } else {
            let src = match crate::replay::resolve_source(tgt, home.as_deref()) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("atelier dsl decompile: {e}");
                    return 2;
                }
            };
            MemorySession::execute_program(&src)
                .and_then(|s| decompile_document_to_dsl(s.document(), false))
        }
    };

    match dsl_res {
        Ok(dsl) => {
            if let Err(e) = write_or_print(&dsl, out_path) {
                eprintln!("atelier dsl decompile: {e}");
                return 1;
            }
            0
        }
        Err(e) => {
            eprintln!("atelier dsl decompile: {e}");
            1
        }
    }
}

#[cfg(feature = "research")]
fn run_corrupt(args: &[String]) -> i32 {
    let mut target: Option<&str> = None;
    let mut stdin = false;
    let mut flaw = CorruptFlaw::OrphanSpecks;
    let mut seed: u64 = 1;
    let mut out_path: Option<&str> = None;
    let mut home: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return 0;
            }
            "--stdin" => stdin = true,
            "--flaw" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl corrupt: --flaw requires a flaw name");
                    return 2;
                };
                match v.parse::<CorruptFlaw>() {
                    Ok(f) => flaw = f,
                    Err(e) => {
                        eprintln!("atelier dsl corrupt: {e}");
                        return 2;
                    }
                }
            }
            "--seed" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("atelier dsl corrupt: --seed requires a non-negative integer");
                    return 2;
                };
                seed = v;
            }
            "--out" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl corrupt: --out requires a file path");
                    return 2;
                };
                out_path = Some(v.as_str());
            }
            "--home" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("atelier dsl corrupt: --home requires a directory");
                    return 2;
                };
                home = Some(PathBuf::from(v));
            }
            flag if flag.starts_with('-') => {
                eprintln!("atelier dsl corrupt: unknown flag '{flag}'\n{USAGE}");
                return 2;
            }
            pos => {
                if target.is_some() {
                    eprintln!("atelier dsl corrupt: unexpected extra argument '{pos}'");
                    return 2;
                }
                target = Some(pos);
            }
        }
        i += 1;
    }

    let src = match load_program_input(target, stdin, home.as_deref()) {
        Ok(s) => s,
        Err((code, msg)) => {
            eprintln!("atelier dsl corrupt: {msg}");
            return code;
        }
    };

    match generate_corrupt_and_repair(&src, flaw, seed) {
        Ok(sample) => {
            let text = serde_json::to_string_pretty(&sample).unwrap_or_default();
            if let Err(e) = write_or_print(&text, out_path) {
                eprintln!("atelier dsl corrupt: {e}");
                return 1;
            }
            0
        }
        Err(e) => {
            eprintln!("atelier dsl corrupt: {e}");
            1
        }
    }
}
