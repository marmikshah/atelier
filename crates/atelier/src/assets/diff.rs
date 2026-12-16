use atelier_core::{
    document::Document,
    raster::{MAX_OUTPUT_PIXELS, compare_pixels},
};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub(super) struct Options {
    before: PathBuf,
    after: PathBuf,
    /// New directory for before, after and highlighted PNGs.
    #[arg(long)]
    out: Option<PathBuf>,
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
                    println!(
                        "{} changed pixels · first difference at frame {}",
                        result["changed_pixels"], result["first_difference"]
                    );
                    if result["timing_changed"] == true {
                        println!("Frame timing changed");
                    }
                }
            }
            i32::from(result["equal"] != true)
        }
    }
}

fn describe(doc: &Document) -> Value {
    let m = doc.meta();
    json!({"width":m.w,"height":m.h,"frames":m.frames.len()})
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
        if !shape && !time && missing.is_none() && delta.changed_pixels == 0 {
            continue;
        }
        total += delta.changed_pixels;
        timing |= time;
        let mut item = json!({"frame":i,"changed_pixels":delta.changed_pixels,"bounds":delta.bounds,
            "duration_ms":dt,"timing_changed":time,"missing":missing});
        if let (Some(out), Some(highlight)) = (&opts.out, mask) {
            if written == 0 {
                if let Some(parent) = out.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::create_dir(out).map_err(|e| {
                    format!("--out requires a new directory {}: {e}", out.display())
                })?;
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
    Ok(
        json!({"version":1,"ok":true,"equal":changes.is_empty(),"before":describe(&a),"after":describe(&b),
        "dimensions_changed":shape,"timing_changed":timing,"changed_pixels":total,
        "first_difference":changes.first().map(|v|&v["frame"]),"changes":changes,"omitted_images":omitted}),
    )
}
