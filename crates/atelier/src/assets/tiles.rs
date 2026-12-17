//! Edge-based terrain tiles, Tiled map export and a pixel-exact level preview.
use std::fs;
use std::path::{Path, PathBuf};

use atelier_core::raster::{checked_rgba_dimensions, over};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};

use super::{check_name, path_string, publish::Outputs, read_document, read_text};

#[derive(clap::Args)]
pub(super) struct Options {
    /// Single-frame terrain texture.
    source: PathBuf,
    /// Optional same-size texture underneath the terrain.
    #[arg(long)]
    background: Option<PathBuf>,
    /// Text grid of # (terrain) and . (empty). Defaults to a palette of all variants.
    #[arg(long)]
    map: Option<PathBuf>,
    /// Pixels to leave clear along an unconnected edge (default one quarter of the shorter side).
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    inset: Option<u32>,
    /// Output filename stem for the tileset, Tiled map and preview.
    #[arg(long)]
    out: PathBuf,
    /// Print a versioned output summary.
    #[arg(long)]
    pub json: bool,
}

struct Grid {
    width: u32,
    height: u32,
    ids: Vec<u8>,
}

impl Grid {
    fn read(path: Option<&Path>) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(Self {
                width: 4,
                height: 4,
                ids: (1..=16).collect(),
            });
        };
        let text = read_text(path)?;
        let mut rows = Vec::new();
        let width = text.lines().next().unwrap_or_default().len();
        if !(1..=4096).contains(&width) {
            return Err("map width must be 1..4096 cells".into());
        }
        for (i, line) in text.lines().enumerate() {
            if i >= 4096 || (i + 1) * width > 262144 {
                return Err("map exceeds 4096 rows or 262144 cells".into());
            }
            if line.len() != width || line.bytes().any(|b| !matches!(b, b'.' | b'#')) {
                return Err(format!(
                    "map row {} must contain {width} cells of '.' or '#'",
                    i + 1
                ));
            }
            rows.push(line.as_bytes());
        }
        let height = rows.len();
        let mut ids = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                if rows[y][x] == b'.' {
                    ids.push(0);
                    continue;
                }
                let n = y > 0 && rows[y - 1][x] == b'#';
                let e = x + 1 < width && rows[y][x + 1] == b'#';
                let s = y + 1 < height && rows[y + 1][x] == b'#';
                let w = x > 0 && rows[y][x - 1] == b'#';
                ids.push(1 + u8::from(n) + 2 * u8::from(e) + 4 * u8::from(s) + 8 * u8::from(w));
            }
        }
        Ok(Self {
            width: width as u32,
            height: height as u32,
            ids,
        })
    }

    fn tiled(&self, stem: &str, w: u32, h: u32, background: bool) -> Value {
        let layer = |name: &str, id: u32, data: &[u8]| {
            json!({
                "id":id,"name":name,"type":"tilelayer","opacity":1,"visible":true,
                "width":self.width,"height":self.height,"x":0,"y":0,"data":data
            })
        };
        let mut layers = Vec::new();
        // Tiled stores edge and corner colours clockwise from the top edge.
        let wang: Vec<_> = (1u8..16)
            .map(|i| {
                json!({
                    "tileid":i,"wangid":[i&1,0,(i>>1)&1,0,(i>>2)&1,0,i>>3,0]
                })
            })
            .collect();
        let mut sets = vec![json!({
            "name":stem,"firstgid":1,"tilewidth":w,"tileheight":h,"columns":4,"tilecount":16,
            "margin":0,"spacing":0,"image":format!("{stem}.png"),"imagewidth":w*4,"imageheight":h*4,
            "wangsets":[{"name":"Connections","type":"edge","tile":15,"wangtiles":wang,
                "colors":[{"name":stem,"color":"#34bd85","tile":15,"probability":1}]}]
        })];
        if background {
            sets.push(json!({"name":format!("{stem}-base"),"firstgid":17,"tilewidth":w,"tileheight":h,
                "columns":1,"tilecount":1,"margin":0,"spacing":0,"image":format!("{stem}-base.png"),"imagewidth":w,"imageheight":h}));
            layers.push(layer("Ground", 1, &vec![17; self.ids.len()]));
        }
        layers.push(layer("Terrain", layers.len() as u32 + 1, &self.ids));
        json!({"type":"map","version":"1.10","orientation":"orthogonal","renderorder":"right-down",
            "infinite":false,"width":self.width,"height":self.height,"tilewidth":w,"tileheight":h,
            "nextlayerid":layers.len()+1,"nextobjectid":1,"layers":layers,"tilesets":sets})
    }
}

async fn texture(path: &Path) -> Result<RgbaImage, String> {
    let doc = read_document(path).await?;
    if doc.meta().frames.len() != 1 {
        return Err(format!("{}: expected a single frame", path.display()));
    }
    Ok(doc.flatten(0))
}

// Each cell retains its centre. Connected edges extend to the tile boundary.
// Two connected edges also fill their shared corner.
fn variants(source: &RgbaImage, inset: u32) -> RgbaImage {
    let (w, h) = source.dimensions();
    RgbaImage::from_fn(w * 4, h * 4, |x, y| {
        let bits = x / w + 4 * (y / h);
        let (x, y) = (x % w, y % h);
        let inside = (y >= inset || bits & 1 != 0)
            && (x < w - inset || bits & 2 != 0)
            && (y < h - inset || bits & 4 != 0)
            && (x >= inset || bits & 8 != 0);
        if inside {
            *source.get_pixel(x, y)
        } else {
            Rgba([0; 4])
        }
    })
}

pub(super) async fn run(opts: Options) -> Result<(String, Value), String> {
    let stem = path_string(Path::new(
        opts.out.file_name().ok_or("--out needs a filename stem")?,
    ))?;
    check_name(stem)?;
    check_name(&format!("{stem}-preview.png"))?;
    let dir = opts
        .out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let grid = Grid::read(opts.map.as_deref())?;
    let source = texture(&opts.source).await?;
    let (w, h) = source.dimensions();
    let inset = opts.inset.unwrap_or((w.min(h) / 4).max(1));
    if inset > w.min(h).saturating_sub(1) / 2 {
        return Err("inset must leave at least one centre pixel on both axes".into());
    }
    checked_rgba_dimensions("tileset", u64::from(w) * 4, u64::from(h) * 4)?;
    let (pw, ph) = checked_rgba_dimensions(
        "level",
        u64::from(w) * u64::from(grid.width),
        u64::from(h) * u64::from(grid.height),
    )?;
    let base = if let Some(path) = &opts.background {
        let image = texture(path).await?;
        if image.dimensions() != (w, h) {
            return Err(format!("background must be {w}×{h}"));
        }
        Some(image)
    } else {
        None
    };
    let mut outputs = Outputs::open(dir, &format!("tiles-{stem}"))?;
    let owned = outputs.owned_paths()?;
    for input in std::iter::once(&opts.source)
        .chain(opts.map.iter())
        .chain(opts.background.iter())
    {
        if owned.contains(&input.canonicalize().map_err(|e| e.to_string())?) {
            return Err(format!(
                "{} is a previous output of this tileset",
                input.display()
            ));
        }
    }
    let sheet = variants(&source, inset);
    let mut files = Vec::new();
    let mut png = |name: String, img: &RgbaImage| -> Result<(), String> {
        img.save(outputs.stage().join(&name))
            .map_err(|e| e.to_string())?;
        files.push(name);
        Ok(())
    };
    png(format!("{stem}.png"), &sheet)?;
    if let Some(base) = &base {
        png(format!("{stem}-base.png"), base)?;
    }
    let preview = RgbaImage::from_fn(pw, ph, |x, y| {
        let id = grid.ids[((y / h) * grid.width + x / w) as usize];
        let (x, y) = (x % w, y % h);
        let bg = base.as_ref().map_or([0; 4], |b| b.get_pixel(x, y).0);
        if id == 0 {
            return Rgba(bg);
        }
        let n = u32::from(id - 1);
        Rgba(over(bg, sheet.get_pixel(n % 4 * w + x, n / 4 * h + y).0))
    });
    png(format!("{stem}-preview.png"), &preview)?;
    let file = format!("{stem}.tmj");
    let map = grid.tiled(stem, w, h, base.is_some());
    fs::write(
        outputs.stage().join(&file),
        serde_json::to_vec_pretty(&map).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    files.push(file.clone());
    let report = json!({"ok":true,"version":1,"tile_size":[w,h],"variants":16,"inset":inset,"map_size":[grid.width,grid.height],
        "map":dir.join(&file),"sheet":dir.join(format!("{stem}.png")),"preview":dir.join(format!("{stem}-preview.png")),"files":files});
    outputs.add(stem, String::new(), files)?;
    outputs.finish()?;
    Ok((
        format!(
            "16 tiles · {}×{} cells · {}",
            grid.width,
            grid.height,
            dir.join(file).display()
        ),
        report,
    ))
}
