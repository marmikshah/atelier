//! Deterministic shelf placement in input order. Only the page being encoded
//! needs a full output buffer. Rectangles exclude padding and extrusion.
use std::collections::{HashMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};

use image::{Rgba, RgbaImage};
use serde::Serialize;

use crate::raster::MAX_OUTPUT_PIXELS;

#[derive(Default, Clone, Copy)]
pub struct Layout {
    pub max_size: u32,
    pub padding: u32,
    pub extrude: u32,
    pub trim: bool,
    pub deduplicate: bool,
    pub power_of_two: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Placement {
    pub page: usize,
    /// Content [x, y, width, height] in the page.
    pub rect: [u32; 4],
    /// Destination [x, y] on the untrimmed canvas.
    pub offset: [u32; 2],
}

#[derive(Default)]
struct Page {
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    tiles: Vec<(Placement, RgbaImage)>,
}

pub struct Atlas {
    layout: Layout,
    pages: Vec<Page>,
    identical: HashMap<u64, Vec<(usize, usize)>>,
    pixels: u64,
}

impl Atlas {
    pub fn new(mut layout: Layout) -> Result<Self, String> {
        if !(1..=8192).contains(&layout.max_size) {
            return Err("max-size must be between 1 and 8192".into());
        }
        if layout.power_of_two {
            layout.max_size = 1 << layout.max_size.ilog2();
        }
        if (u64::from(layout.padding) + u64::from(layout.extrude)) * 2 >= u64::from(layout.max_size)
        {
            return Err("padding and extrusion leave no space for pixels".into());
        }
        Ok(Self {
            layout,
            pages: Vec::new(),
            identical: HashMap::new(),
            pixels: 0,
        })
    }

    pub fn insert(&mut self, image: RgbaImage) -> Result<Placement, String> {
        let (w, h) = image.dimensions();
        if w == 0 || h == 0 {
            return Err("empty frame dimensions".into());
        }
        let (image, offset) = if self.layout.trim {
            trim(image)
        } else {
            (image, [0, 0])
        };
        let (w, h) = image.dimensions();
        let border = self.layout.padding + self.layout.extrude;
        let size = self.layout.max_size;
        if w > size - border * 2 || h > size - border * 2 {
            return Err(format!(
                "{w}x{h} with {border}px border exceeds {size}x{size} page"
            ));
        }
        let (width, height) = (w + 2 * border, h + 2 * border);
        let mut hash = DefaultHasher::new();
        if self.layout.deduplicate {
            image.dimensions().hash(&mut hash);
            image.as_raw().hash(&mut hash);
            if let Some(matches) = self.identical.get(&hash.finish()) {
                for &(page, tile) in matches {
                    let (placement, other) = &self.pages[page].tiles[tile];
                    if *other == image {
                        return Ok(Placement {
                            offset,
                            ..*placement
                        });
                    }
                }
            }
        }
        self.pixels += u64::from(width) * u64::from(height);
        if self.pixels > MAX_OUTPUT_PIXELS {
            return Err("combined atlas tiles exceed the pixel budget".into());
        }
        if let Some(page) = self.pages.last_mut()
            && page.x + width > size
        {
            page.y = page.height;
            page.x = 0;
        }
        if self.pages.last().is_none_or(|p| p.y + height > size) {
            self.pages.push(Page::default());
        }
        let index = self.pages.len() - 1;
        let page = &mut self.pages[index];
        let placement = Placement {
            page: index,
            rect: [page.x + border, page.y + border, w, h],
            offset,
        };
        page.x += width;
        page.width = page.width.max(page.x);
        page.height = page.height.max(page.y + height);
        if self.layout.deduplicate {
            self.identical
                .entry(hash.finish())
                .or_default()
                .push((index, page.tiles.len()));
        }
        page.tiles.push((placement, image));
        Ok(placement)
    }

    pub fn render_pages(&self) -> impl Iterator<Item = RgbaImage> + '_ {
        self.pages.iter().map(|page| {
            let side = |n: u32| {
                if self.layout.power_of_two {
                    n.next_power_of_two()
                } else {
                    n
                }
            };
            let mut result = RgbaImage::new(side(page.width), side(page.height));
            let e = self.layout.extrude;
            for (placement, image) in &page.tiles {
                let [x, y, w, h] = placement.rect;
                if e == 0 {
                    image::imageops::replace(&mut result, image, x.into(), y.into());
                    continue;
                }
                for j in 0..h + 2 * e {
                    for i in 0..w + 2 * e {
                        let pixel = image.get_pixel(
                            i.saturating_sub(e).min(w - 1),
                            j.saturating_sub(e).min(h - 1),
                        );
                        result.put_pixel(x - e + i, y - e + j, *pixel);
                    }
                }
            }
            result
        })
    }
}

fn trim(image: RgbaImage) -> (RgbaImage, [u32; 2]) {
    let (mut left, mut top) = image.dimensions();
    let (mut right, mut bottom) = (0, 0);
    for (x, y, p) in image.enumerate_pixels() {
        if p[3] != 0 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    if right == 0 {
        return (RgbaImage::from_pixel(1, 1, Rgba([0; 4])), [0, 0]);
    }
    (
        image::imageops::crop_imm(&image, left, top, right - left, bottom - top).to_image(),
        [left, top],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_pages_reassemble_all_frames() {
        let mut atlas = Atlas::new(Layout {
            max_size: 19,
            power_of_two: true,
            padding: 1,
            extrude: 1,
            trim: true,
            deduplicate: true,
        })
        .unwrap();
        let mut frames = Vec::new();
        for i in 0..36u32 {
            let mut image = RgbaImage::new(18, 16);
            if i % 5 != 0 {
                let block =
                    RgbaImage::from_pixel(1 + i % 8, 1 + i % 10, Rgba([i as u8, 70, 90, 255]));
                image::imageops::replace(&mut image, &block, (i % 5).into(), (i % 4).into());
            }
            let placement = atlas.insert(image.clone()).unwrap();
            frames.push((image, placement));
        }
        let pages: Vec<_> = atlas.render_pages().collect();
        assert!(pages.len() > 1);
        for page in &pages {
            for side in [page.width(), page.height()] {
                assert!(side.is_power_of_two() && side <= 19);
            }
        }
        for (original, pos) in frames {
            let page = &pages[pos.page];
            let [x, y, w, h] = pos.rect;
            let [dx, dy] = pos.offset;
            let mut actual = RgbaImage::new(18, 16);
            image::imageops::replace(
                &mut actual,
                &image::imageops::crop_imm(page, x, y, w, h).to_image(),
                dx.into(),
                dy.into(),
            );
            assert_eq!(actual, original);
            assert_eq!(page.get_pixel(x - 1, y - 1), page.get_pixel(x, y));
            assert_eq!(page.get_pixel(x - 2, y - 2)[3], 0);
        }
    }
}
