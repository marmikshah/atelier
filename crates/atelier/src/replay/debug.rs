//! Rebuild only the selected prefix. A jump never retains a history of canvases.
use super::{
    ColorChoice, JournalEntry, Studio, ToolName, parse_source, resolve_source, run_session,
};
use atelier_core::{document::Document, raster::compare_pixels};
use clap::Parser;
use image::RgbaImage;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "atelier replay")]
struct Options {
    source: String,
    #[arg(long)]
    home: Option<PathBuf>,
    /// Navigate with next, back, jump N and quit.
    #[arg(long, conflicts_with_all=["step","json","image_out"])]
    debug: bool,
    /// One-based operation number, or last.
    #[arg(long, required_unless_present = "debug")]
    step: Option<String>,
    /// Zero-based animation frame. Defaults to the operation's frame.
    #[arg(long)]
    frame: Option<usize>,
    /// Save the composited frame as a new PNG.
    #[arg(long)]
    image_out: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

pub(super) fn run(args: &[String]) -> i32 {
    let opts = match Options::try_parse_from(
        std::iter::once("replay").chain(args.iter().map(String::as_str)),
    ) {
        Ok(opts) => opts,
        Err(e) => {
            let _ = e.print();
            return e.exit_code();
        }
    };
    let mut lines = Vec::new();
    let result = execute(&opts, &mut lines);
    let Err(error) = result else { return 0 };
    // Parsers report physical lines, while validation and execution count operations.
    let number = |prefix: &str| -> Option<usize> {
        error
            .strip_prefix(prefix)?
            .split([' ', ':'])
            .next()?
            .parse()
            .ok()
    };
    let step = number("step ").or_else(|| {
        if error.starts_with("journal line ") && !error.split_whitespace().nth(2)?.ends_with(':') {
            number("journal line ")
        } else if error.starts_with("journal must") || error.starts_with("journal doc_new") {
            Some(1)
        } else {
            None
        }
    });
    let line = step
        .and_then(|n| lines.get(n.checked_sub(1)?).copied())
        .or_else(|| number("A-DSL line "))
        .or_else(|| number("journal line "));
    let step = step.or_else(|| lines.iter().position(|n| Some(*n) == line).map(|i| i + 1));
    if opts.json {
        println!(
            "{}",
            json!({"version":1,"ok":false,"source":opts.source,"step":step,"line":line,"error":error})
        );
    }
    eprintln!(
        "replay: {}{}: {error}",
        opts.source,
        line.map(|n| format!(":{n}")).unwrap_or_default()
    );
    1
}

fn execute(opts: &Options, lines: &mut Vec<usize>) -> Result<(), String> {
    let src = resolve_source(&opts.source, opts.home.as_deref())?;
    lines.extend(src.lines().enumerate().filter_map(|(i, s)| {
        let s = s.trim();
        (!s.is_empty() && !s.starts_with('#') && !s.starts_with("@id")).then_some(i + 1)
    }));
    let parsed = parse_source(&src)?;
    if parsed.torn_tail {
        return Err(format!(
            "journal line {}: incomplete final line",
            src.lines().count()
        ));
    }
    let entries = &parsed.entries;
    let count = entries.len();
    if count == 0 {
        return Err("no replay steps".into());
    }
    let mut step = match opts.step.as_deref() {
        None => 1,
        Some("last") => count,
        Some(n) => n
            .parse()
            .ok()
            .filter(|n| (1..=count).contains(n))
            .ok_or_else(|| format!("choose --step 1..{count} or last"))?,
    };
    loop {
        let (report, image) = inspect(entries, step, lines[step - 1], opts)?;
        if let Some(path) = &opts.image_out {
            save(&image, path)?;
        }
        if opts.json {
            println!("{report}");
        } else {
            display(&report, &image);
        }
        if !opts.debug {
            return Ok(());
        }
        eprintln!("next (n) · back (b) · jump N (j N) · quit (q)");
        let mut command = String::new();
        if std::io::stdin()
            .read_line(&mut command)
            .map_err(|e| e.to_string())?
            == 0
        {
            return Ok(());
        }
        let words: Vec<_> = command.split_whitespace().collect();
        match words.as_slice() {
            ["q" | "quit"] => return Ok(()),
            [] | ["n" | "next"] => step = count.min(step + 1),
            ["b" | "back"] => step = 1.max(step - 1),
            ["jump" | "j", n] | [n] if n.parse().is_ok_and(|i: usize| (1..=count).contains(&i)) => {
                step = n.parse().unwrap_or(step)
            }
            _ => eprintln!("choose a step from 1 to {count}"),
        }
    }
}

fn inspect(
    entries: &[JournalEntry],
    step: usize,
    line: usize,
    opts: &Options,
) -> Result<(Value, RgbaImage), String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let studio = Studio::with_home(temp.path().into());
    let tx = studio.begin_transaction(None)?;
    let mut before = None;
    let id = run_session(&entries[..step], &tx, None, false, |n, session| {
        if n + 1 == step {
            before = Some(session.snapshot()?);
        }
        Ok(())
    })?;
    let after = Document::load(&tx.studio().documents_dir().join(id))?;
    let current = &entries[step - 1];
    let meta = after.meta();
    let index = |key: &str| {
        current
            .args
            .get(key)?
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
    };
    let layer = index("layer").or_else(|| index("index"));
    let mut focus = index("frame");
    if current.tool == ToolName::DocFrame {
        if let Some(dest) = index("to_index") {
            focus = Some(dest)
        } else if focus.is_none() {
            focus = before.as_ref().map(|doc| doc.meta().frames.len())
        }
    }
    let frame = opts
        .frame
        .unwrap_or_else(|| focus.unwrap_or_default().min(meta.frames.len() - 1));
    let time = meta.frames.get(frame).ok_or_else(|| {
        format!(
            "step {step} has {} frames, cannot display frame {frame}",
            meta.frames.len()
        )
    })?;
    let old = before
        .as_ref()
        .filter(|d| frame < d.meta().frames.len())
        .map(|d| d.flatten(frame))
        .unwrap_or_default();
    let image = after.flatten(frame);
    let delta = compare_pixels(&old, &image, |_, _| {});
    let report = json!({"version":1,"ok":true,"source":opts.source,"step":step,"steps":entries.len(),"line":line,
        "tool":current.tool.as_str(),"op":current.args.get("op"),"layer":layer,
        "layer_name":layer.and_then(|n|meta.layers.get(n)).map(|l|&l.name),
        "frame":frame,"frames":meta.frames.len(),"duration_ms":time.duration_ms,
        "durations_ms":meta.frames.iter().map(|f|f.duration_ms).collect::<Vec<_>>(),
        "width":meta.w,"height":meta.h,"layers":meta.layers,"palette":meta.palette,"tags":meta.tags,
        "bounds":delta.bounds,"changed_pixels":delta.changed_pixels});
    Ok((report, image))
}

fn save(image: &RgbaImage, path: &Path) -> Result<(), String> {
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("png"))
    {
        return Err("--image-out requires a PNG path".into());
    }
    let parent = path
        .parent()
        .filter(|s| !s.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    image
        .write_to(tmp.as_file_mut(), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    tmp.persist_noclobber(path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    Ok(())
}

fn display(r: &Value, image: &RgbaImage) {
    let ansi = ColorChoice::Auto.use_ansi();
    println!(
        "[{}/{}] line {} · {} {} · layer {} · frame {} of {} ({} ms) · {} colours · {} changed pixels · bounds {}",
        r["step"],
        r["steps"],
        r["line"],
        r["tool"].as_str().unwrap_or_default(),
        r["op"].as_str().unwrap_or_default(),
        r["layer"],
        r["frame"],
        r["frames"],
        r["duration_ms"],
        r["palette"].as_array().map_or(0, Vec::len),
        r["changed_pixels"],
        r["bounds"]
    );
    let bounds = serde_json::from_value::<[u32; 4]>(r["bounds"].clone()).ok();
    let stride = image.width().div_ceil(64).max(image.height().div_ceil(32)) as usize;
    for y in (0..image.height()).step_by(stride) {
        let mut row = String::new();
        for x in (0..image.width()).step_by(stride) {
            let [red, green, blue, alpha] = image.get_pixel(x, y).0;
            let mark = bounds.is_some_and(|[l, t, w, h]| {
                x + stride as u32 > l && y + stride as u32 > t && x < l + w && y < t + h
            });
            if ansi && alpha > 0 {
                row.push_str(&format!("\x1b[38;2;{red};{green};{blue}m"));
            }
            row.push_str(match (alpha > 0, mark) {
                (true, true) => "▓▓",
                (true, false) => "██",
                (false, true) => "××",
                _ => "··",
            });
            if ansi && alpha > 0 {
                row.push_str("\x1b[0m");
            }
        }
        println!("{row}");
    }
}
