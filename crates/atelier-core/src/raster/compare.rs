//! Native-resolution comparison shared by the editor and CLI.
use image::{Rgba, RgbaImage};
use serde::Serialize;

#[derive(Default, Serialize, Debug, PartialEq)]
pub struct PixelDelta {
    pub changed_pixels: u64,
    /// Top-left x, y and width, height. No bounds for identical frames.
    pub bounds: Option<[u32; 4]>,
}

/// Treat absent pixels as transparent. Ignore RGB under zero alpha.
pub fn compare_pixels(
    before: &RgbaImage,
    after: &RgbaImage,
    mut changed: impl FnMut(u32, u32),
) -> PixelDelta {
    let transparent = Rgba([0; 4]);
    let mut count = 0;
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..before.height().max(after.height()) {
        let width = |im: &RgbaImage| if y < im.height() { im.width() } else { 0 };
        for x in 0..width(before).max(width(after)) {
            let a = before.get_pixel_checked(x, y).unwrap_or(&transparent);
            let b = after.get_pixel_checked(x, y).unwrap_or(&transparent);
            if a != b && (a[3] != 0 || b[3] != 0) {
                changed(x, y);
                count += 1;
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
    }
    PixelDelta {
        changed_pixels: count,
        bounds: (count > 0).then(|| [left, top, right - left, bottom - top]),
    }
}

#[test]
fn invisible_rgb_is_ignored_but_alpha_and_edges_count() {
    let a = RgbaImage::from_pixel(2, 5, Rgba([255, 0, 0, 0]));
    let mut b = RgbaImage::new(5, 2);
    assert_eq!(
        compare_pixels(&a, &b, |_, _| panic!()),
        PixelDelta::default()
    );
    b.put_pixel(4, 0, Rgba([0, 0, 0, 1]));
    b.put_pixel(1, 1, Rgba([1, 2, 3, 255]));
    let d = compare_pixels(&a, &b, |_, _| {});
    assert_eq!(d.changed_pixels, 2);
    assert_eq!(d.bounds, Some([1, 0, 4, 2]));
}
