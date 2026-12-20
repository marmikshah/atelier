//! Shortcuts for people at a terminal. All edits still go through journaled operations.
use std::path::{Path, PathBuf};

use atelier_mcp::server::{self, Atelier};
use atelier_studio::{
    AnimationFormat, DocumentId, ExportOp, LookOptions, Studio, ToolName, parse_journal,
};
use serde_json::{Value, json};

const CAT: &str = include_str!("../../../showcase/replays/opus-5.5-xhigh/cat.recipe");
const TORCH: &str = include_str!("../../../showcase/replays/opus-5.5-xhigh/torch.recipe");
const POTION: &str = include_str!("../../../showcase/replays/opus-5.5-xhigh/potion.recipe");
const TRAIN: &str =
    include_str!("../../../showcase/projects/the-saffron-line/the-saffron-line.json");
#[cfg(feature = "voxel")]
const SPRIG: &str = include_str!("../../../showcase/projects/sprig/rooftop.json");

enum Demo {
    Sprite(&'static str),
    Scene(&'static str),
}

// Name, embedded source and GIF scale used by its showcase preview.
const DEMOS: &[(&str, Demo, u32)] = &[
    ("cat", Demo::Sprite(CAT), 4),
    ("torch", Demo::Sprite(TORCH), 4),
    ("potion", Demo::Sprite(POTION), 4),
    ("train", Demo::Scene(TRAIN), 4),
    #[cfg(feature = "voxel")]
    ("sprig", Demo::Scene(SPRIG), 2),
];
fn usage() -> String {
    format!("usage:
  atelier demo [{}] [--palette blue-fire|autumn] [--out NAME.gif]
  atelier new NAME [--size N]
  atelier preview [NAME] [--out FILE.png | --watch]
  atelier export NAME FILE.gif|FILE.apng|FILE.png|FILE.aseprite|FILE.recipe|FILE.atelierpack
  atelier doctor
All accept --home DIR and --json (except --watch). NAME can be an exact name, UUID or unique ID prefix.
Demo writes a GIF and recipe to the current directory. Presets are for cat, torch and potion.
Preview saves the first frame as preview.png by default. Output paths must be new.", demo_names().collect::<Vec<_>>().join("|"))
}

pub(crate) fn demo_names() -> impl Iterator<Item = &'static str> {
    DEMOS.iter().map(|d| d.0)
}

#[derive(Default)]
struct Options<'a> {
    home: Option<PathBuf>,
    out: Option<&'a str>,
    palette: Option<&'a str>,
    size: Option<u32>,
    json: bool,
    watch: bool,
    positional: Vec<&'a str>,
}

fn parse<'a>(cmd: &str, args: &'a [String]) -> Result<Options<'a>, String> {
    let mut o = Options::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--home" => crate::args::take_home(args, &mut i, &mut o.home)?,
            "--out" if matches!(cmd, "demo" | "preview") && o.out.is_none() => {
                o.out = Some(crate::args::option_value(args, &mut i, "-")?)
            }
            "--size" if cmd == "new" && o.size.is_none() => {
                o.size = Some(
                    crate::args::option_value(args, &mut i, "-")?
                        .parse()
                        .map_err(|_| "expected a positive integer size")?,
                )
            }
            "--palette" if cmd == "demo" && o.palette.is_none() => {
                o.palette = Some(crate::args::option_value(args, &mut i, "-")?)
            }
            "--json" if !o.json => o.json = true,
            "--watch" if cmd == "preview" && !o.watch => o.watch = true,
            arg if arg.starts_with('-') || arg.trim().is_empty() => {
                return Err(format!("unknown, empty or repeated argument '{arg}'"));
            }
            arg => o.positional.push(arg),
        }
        i += 1;
    }
    if o.watch && (o.json || o.out.is_some()) {
        return Err("--watch cannot be combined with --json or --out".into());
    }
    let count = o.positional.len();
    if !matches!(
        (cmd, count),
        ("new", 1) | ("export", 2) | ("demo" | "preview", 0 | 1) | ("doctor", 0)
    ) {
        return Err(format!("unexpected number of arguments for {cmd}"));
    }
    Ok(o)
}

// Keep UUIDs authoritative. A duplicate label must never select arbitrary artwork.
fn resolve(studio: &Studio, name: Option<&str>) -> Result<String, String> {
    let _guard = studio.lock_store_shared()?;
    if let Some(label) = name
        && DocumentId::is_valid(label)
    {
        return Ok(label.into());
    }
    let docs = studio.list_docs();
    let mut found = docs["documents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| name.is_none_or(|n| d["name"] == n))
        .filter_map(|d| d["doc_id"].as_str());
    match (found.next(), found.next()) {
        (Some(id), None) => Ok(id.to_owned()),
        (None, _) => {
            if let Some(label) = name
                && let Some(id) = studio.expand_id_prefix(label)?
            {
                return Ok(id);
            }
            Err("no matching document. Run atelier list or atelier demo".into())
        }
        _ => Err("multiple documents match. Use a document ID from atelier list".into()),
    }
}

fn available(path: &Path) -> Result<(), String> {
    if path.symlink_metadata().is_ok() {
        return Err(format!(
            "{} already exists. Choose a new output path",
            path.display()
        ));
    }
    Ok(())
}

fn export(studio: &Studio, id: &str, path: &Path, scale: u32) -> Result<(), String> {
    available(path)?;
    let ext = path
        .extension()
        .and_then(|p| p.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if ext == "atelierpack" {
        return studio.pack_document(id, path).map(|_| ());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    // Render in a private directory, then publish without replacing a concurrent export.
    let dir = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
    let file = dir.path().join(format!("asset.{ext}"));
    let output = file.to_str().ok_or("output path is not UTF-8")?;
    {
        let _guard = studio.lock_store_shared()?;
        match ext.as_str() {
            "gif" | "apng" => {
                let format = if ext == "gif" {
                    AnimationFormat::Gif
                } else {
                    AnimationFormat::Apng
                };
                studio.doc_export(
                    id,
                    ExportOp::Anim,
                    output,
                    Some(scale),
                    None,
                    Some(format),
                    None,
                    None,
                )?;
            }
            "aseprite" => {
                studio.doc_export(id, ExportOp::Aseprite, output, None, None, None, None, None)?;
            }
            "png" => {
                let (png, _) = studio.look(
                    id,
                    0,
                    &LookOptions {
                        scale: Some(1),
                        ..Default::default()
                    },
                )?;
                std::fs::write(&file, png).map_err(|e| e.to_string())?;
            }
            "recipe" => {
                let mut source = String::new();
                for e in studio.journal(id)? {
                    source.push_str(&e.encode(id)?);
                }
                if source.is_empty() {
                    return Err("document has no recipe".into());
                }
                std::fs::write(&file, source).map_err(|e| e.to_string())?;
            }
            _ => return Err("choose .gif, .png, .apng, .aseprite, .recipe or .atelierpack".into()),
        }
    }
    std::fs::hard_link(&file, path).map_err(|e| format!("cannot publish {}: {e}", path.display()))
}

fn sprite(
    name: &str,
    source: &str,
    preset: Option<&str>,
) -> Result<atelier_studio::ParsedJournal, String> {
    let mut recipe = parse_journal(source)?;
    let first = &mut recipe.entries[0];
    first.args.insert("name".into(), json!(name));
    let id = first.args["doc_id"].clone();
    if let Some(key) = preset {
        let base = recipe
            .entries
            .iter()
            .rev()
            .find(|e| e.tool == ToolName::DocPalette && e.args["op"] == "set")
            .and_then(|e| e.args["colors"].as_array())
            .ok_or("missing demo palette")?;
        let colors = match key {
            "blue-fire" => [
                "#081C37", "#20487E", "#218EC3", "#64E0FF", "#E1FFFA", "#FFFFFF",
            ],
            "autumn" => [
                "#30152D", "#832E47", "#CF5828", "#FFAF3B", "#FFF1AC", "#FFFFFF",
            ],
            _ => return Err("choose blue-fire or autumn".into()),
        };
        let order: &[usize] = match name {
            "cat" => &[0, 1, 2, 4, 3, 5],
            "potion" => &[0, 1, 2, 4, 5, 3],
            _ => &[0, 1, 2, 3, 4],
        };
        let to: Vec<_> = order.iter().map(|&i| colors[i]).collect();
        let args = json!({"doc_id":id,"op":"swap","from":base,"to":to});
        recipe.entries.push(atelier_studio::JournalEntry::new(
            ToolName::DocPalette,
            args.as_object().unwrap().clone(),
        ));
    }
    Ok(recipe)
}

async fn demo(studio: &Studio, name: &str, options: &Options<'_>) -> Result<Value, String> {
    let Some((_, demo, scale)) = DEMOS.iter().find(|d| d.0 == name) else {
        return Err(format!(
            "choose one of {}",
            demo_names().collect::<Vec<_>>().join(", ")
        ));
    };
    let file = options
        .out
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("{name}.gif")));
    if file
        .extension()
        .is_none_or(|v| !v.eq_ignore_ascii_case("gif"))
    {
        return Err("--out requires a .gif path".into());
    }
    let source = file.with_extension("recipe");
    available(&file)?;
    available(&source)?;
    let id = match demo {
        Demo::Sprite(recipe) => {
            crate::replay::restore(&sprite(name, recipe, options.palette)?, studio)?
        }
        Demo::Scene(scene) => {
            if options.palette.is_some() {
                return Err(format!("{name} uses its original palette"));
            }
            let mut pass: Value = serde_json::from_str(scene).map_err(|e| e.to_string())?;
            pass["ops"][0]["arguments"]["name"] = json!(name);
            let result = Atelier::with_studio(studio.clone())
                .dispatch(ToolName::DocApply, pass, "cli")
                .await
                .map_err(|e| e.to_string())?;
            let report = server::result_json(&result).unwrap_or_default();
            report["doc_id"]
                .as_str()
                .ok_or_else(|| format!("cannot build {name}: {report}"))?
                .to_string()
        }
    };
    for path in [&file, &source] {
        export(studio, &id, path, *scale)
            .map_err(|error| format!("saved document {id}, export failed: {error}"))?;
    }
    Ok(json!({"doc_id":id,"name":name,"gif":file,"recipe":source}))
}

async fn execute(cmd: &str, o: &Options<'_>) -> Result<Value, String> {
    let studio = o
        .home
        .clone()
        .map(Studio::with_home)
        .unwrap_or_else(Studio::new);
    let name = o.positional.first().copied();
    match cmd {
        "demo" => demo(&studio, name.unwrap_or("cat"), o).await,
        "new" => {
            let n = o.size.unwrap_or(32);
            let created = studio.create_document(name.unwrap(), n, n)?;
            Ok(json!({"doc_id":created["doc_id"],"name":name,"width":n,"height":n}))
        }
        "doctor" => {
            let report = studio.verify_store()?;
            for (name, demo, _) in DEMOS {
                match demo {
                    Demo::Sprite(recipe) => {
                        sprite(name, recipe, None)?;
                    }
                    Demo::Scene(scene) => {
                        serde_json::from_str::<Value>(scene).map_err(|e| e.to_string())?;
                    }
                }
            }
            Ok(
                json!({"version":env!("CARGO_PKG_VERSION"),"store":studio.documents_dir(),"ok":report.ok,"documents":report.documents,"warnings":report.warnings,"errors":report.errors,"issues":report.issues,"demos":DEMOS.len(),"research":cfg!(feature="research")}),
            )
        }
        _ => {
            let id = resolve(&studio, name)?;
            if o.watch {
                return crate::watch::serve(studio, id).await.map(|_| Value::Null);
            }
            let file = if cmd == "export" {
                o.positional[1]
            } else {
                o.out.unwrap_or("preview.png")
            };
            if cmd == "preview" && !file.to_ascii_lowercase().ends_with(".png") {
                return Err("preview requires a PNG path".into());
            }
            export(&studio, &id, Path::new(file), 4)?;
            Ok(json!({"doc_id":id,"path":file}))
        }
    }
}

pub(crate) async fn run(cmd: &str, args: &[String]) -> i32 {
    if matches!(args,[arg] if arg=="--help"||arg=="-h") {
        println!("{}", usage());
        return 0;
    }
    let o = match parse(cmd, args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{cmd}: {e}\n{}", usage());
            return 2;
        }
    };
    let r = match execute(cmd, &o).await {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{cmd}: {e}");
            return 1;
        }
    };
    if r.is_null() {
        return 0;
    }
    if o.json {
        println!("{r}");
    } else if cmd == "doctor" {
        println!(
            "Atelier {} · {} bundled demos\n{} · {} documents · {} errors · {} warnings",
            env!("CARGO_PKG_VERSION"),
            r["demos"],
            r["store"].as_str().unwrap_or_default(),
            r["documents"],
            r["errors"],
            r["warnings"]
        );
        for issue in r["issues"].as_array().into_iter().flatten() {
            println!("{} — {}", issue["message"], issue["action"]);
        }
    } else {
        println!("Document {}", r["doc_id"].as_str().unwrap_or_default());
        for k in ["gif", "recipe", "path"] {
            if let Some(path) = r[k].as_str() {
                println!("Saved {path}");
            }
        }
    }
    i32::from(r["ok"] == false)
}
