use atelier_core::{
    document::{DocMeta, Document, TagDirection},
    raster::{MAX_OUTPUT_PIXELS, compare_pixels},
};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub(super) struct Options {
    before: PathBuf,
    after: PathBuf,
    /// New directory for before, after and highlighted PNGs.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Require matching animation tags and game data even for flat formats such as GIF.
    #[arg(long, conflicts_with = "render_only")]
    playback: bool,
    /// Compare just the rendered frames, dimensions and frame delays.
    #[arg(long)]
    render_only: bool,
    /// Print a versioned comparison report.
    #[arg(long)]
    json: bool,
}

pub(super) async fn run(opts: Options) -> i32 {
    match compare(&opts).await {
        Err(error) => {
            if opts.json {
                println!("{}", json!({"version":1,"ok":false,"error":error}));
            }
            eprintln!("diff: {error}");
            2
        }
        Ok(result) => {
            if opts.json {
                println!("{result}");
            } else {
                for key in ["before", "after"] {
                    let info = &result[key];
                    println!(
                        "{key}  {}×{} · {} frames",
                        info["width"], info["height"], info["frames"]
                    );
                }
                if result["equal"] == true {
                    println!("Identical renders");
                } else {
                    if let Some(frame) = result["first_difference"].as_u64() {
                        println!(
                            "{} changed pixels · first difference at frame {frame}",
                            result["changed_pixels"]
                        );
                    }
                    if result["timing_changed"] == true {
                        println!("Frame timing changed");
                    }
                    for change in result["changes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|v| v.get("game").is_some())
                    {
                        println!("Game data changed on frame {}", change["frame"]);
                    }
                    for change in result["tag_changes"].as_array().into_iter().flatten() {
                        println!(
                            "Tag {} · {} → {}",
                            change["name"],
                            label(&change["before"]),
                            label(&change["after"])
                        );
                    }
                }
            }
            i32::from(result["equal"] != true)
        }
    }
}

fn label(v: &Value) -> String {
    if v.is_null() {
        return "absent".into();
    }
    format!(
        "{}..{} {} ({} ms)",
        v["from"],
        v["to"],
        v["direction"].as_str().unwrap_or_default(),
        v["loop_ms"]
    )
}

fn supports_tags(path: &Path) -> bool {
    matches!(
        super::extension(path).as_str(),
        "adsl" | "recipe" | "json" | "ase" | "aseprite"
    )
}

// Compare clips by name, preserving the occurrence order of repeated names.
// A duration prefix sum keeps thousands of overlapping tags linear in space.
fn clips(meta: &DocMeta) -> BTreeMap<(&str, usize), Value> {
    let mut times = vec![0u64];
    for frame in &meta.frames {
        times.push(times[times.len() - 1] + u64::from(frame.duration_ms));
    }
    let mut occurrences = BTreeMap::new();
    let mut result = BTreeMap::new();
    for tag in &meta.tags {
        let n = occurrences.entry(tag.name.as_str()).or_insert(0);
        let mut ms = times[tag.to + 1] - times[tag.from];
        if tag.direction == TagDirection::Pingpong && tag.to > tag.from + 1 {
            ms += times[tag.to] - times[tag.from + 1];
        }
        result.insert(
            (tag.name.as_str(), *n),
            json!({"from":tag.from,"to":tag.to,"direction":tag.direction,"loop_ms":ms}),
        );
        *n += 1;
    }
    result
}

fn tag_changes(a: &DocMeta, b: &DocMeta) -> Vec<Value> {
    let (a, b) = (clips(a), clips(b));
    a.keys()
        .chain(b.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|k| {
            let (before, after) = (a.get(k), b.get(k));
            (before != after)
                .then(|| json!({"name":k.0,"occurrence":k.1,"before":before,"after":after}))
        })
        .collect()
}

fn new_report(out: &Path) -> Result<(), String> {
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir(out)
        .map_err(|e| format!("--out requires a new directory {}: {e}", out.display()))
}

fn describe(doc: &Document) -> Value {
    let m = doc.meta();
    let ms: u64 = m.frames.iter().map(|f| u64::from(f.duration_ms)).sum();
    json!({"width":m.w,"height":m.h,"frames":m.frames.len(),"duration_ms":ms})
}

async fn load(path: &Path) -> Result<Document, String> {
    super::read_document(path)
        .await
        .map_err(|e| format!("{}: {e}", path.display()))
}

async fn compare(opts: &Options) -> Result<Value, String> {
    let a = load(&opts.before).await?;
    let b = load(&opts.after).await?;
    let (am, bm) = (a.meta(), b.meta());
    let (w, h) = (am.w.max(bm.w), am.h.max(bm.h));
    let count = am.frames.len().max(bm.frames.len());
    let area = u64::from(w) * u64::from(h);
    if area * count as u64 > MAX_OUTPUT_PIXELS {
        return Err("comparison exceeds pixel budget".into());
    }
    let has_game = |p: &Path| matches!(super::extension(p).as_str(), "adsl" | "recipe" | "json");
    let compare_game =
        opts.playback || (!opts.render_only && has_game(&opts.before) && has_game(&opts.after));
    let shape = (am.w, am.h) != (bm.w, bm.h);
    let mut changes = Vec::new();
    let mut total = 0;
    let mut timing = false;
    let mut written = 0;
    let mut omitted = 0;
    for i in 0..count {
        let dt = [
            am.frames.get(i).map(|f| f.duration_ms),
            bm.frames.get(i).map(|f| f.duration_ms),
        ];
        let frame = |d: &Document| {
            if i < d.meta().frames.len() {
                d.flatten(i)
            } else {
                RgbaImage::new(w, h)
            }
        };
        let (before, after) = (frame(&a), frame(&b));
        let mut mask = opts
            .out
            .as_ref()
            .filter(|_| written < 8 && (written + 1) * area * 3 <= MAX_OUTPUT_PIXELS)
            .map(|_| RgbaImage::new(w, h));
        let delta = compare_pixels(&before, &after, |x, y| {
            if let Some(m) = mask.as_mut() {
                m.put_pixel(x, y, Rgba([255, 32, 128, 255]));
            }
        });
        let missing = if dt[0].is_none() {
            Some("before")
        } else if dt[1].is_none() {
            Some("after")
        } else {
            None
        };
        let time = missing.is_none() && dt[0] != dt[1];
        let ga = am.frames.get(i).and_then(|f| f.game.as_deref());
        let gb = bm.frames.get(i).and_then(|f| f.game.as_deref());
        let game_changed = compare_game && ga != gb;
        if !game_changed && !shape && !time && missing.is_none() && delta.changed_pixels == 0 {
            continue;
        }
        total += delta.changed_pixels;
        timing |= time;
        let mut item = json!({"frame":i,"changed_pixels":delta.changed_pixels,"bounds":delta.bounds,
            "duration_ms":dt,"timing_changed":time,"missing":missing});
        if game_changed {
            item["game"] = json!({"before":ga,"after":gb});
        }
        if let (Some(out), Some(highlight)) = (&opts.out, mask) {
            if written == 0 {
                new_report(out)?;
            }
            for (name, im) in [("before", before), ("after", after), ("diff", highlight)] {
                let filename = format!("{i:04}-{name}.png");
                let mut file =
                    std::fs::File::create_new(out.join(&filename)).map_err(|e| e.to_string())?;
                im.write_to(&mut file, image::ImageFormat::Png)
                    .map_err(|e| e.to_string())?;
                item["images"][name] = json!(filename);
            }
            written += 1;
        } else if opts.out.is_some() {
            omitted += 1;
        }
        changes.push(item);
    }
    let compare_tags = opts.playback
        || (!opts.render_only && supports_tags(&opts.before) && supports_tags(&opts.after));
    let tags = if compare_tags {
        tag_changes(am, bm)
    } else {
        Vec::new()
    };
    if let Some(out) = &opts.out
        && !tags.is_empty()
    {
        if written == 0 {
            new_report(out)?;
        }
        let file = std::fs::File::create_new(out.join("tags.json")).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(file, &tags).map_err(|e| e.to_string())?;
    }
    Ok(
        json!({"version":1,"ok":true,"equal":changes.is_empty()&&tags.is_empty(),
        "game_compared":compare_game,"tags_compared":compare_tags,"tag_changes":tags,"before":describe(&a),"after":describe(&b),
        "dimensions_changed":shape,"timing_changed":timing,"changed_pixels":total,
        "first_difference":changes.first().map(|v|&v["frame"]),"changes":changes,"omitted_images":omitted}),
    )
}
