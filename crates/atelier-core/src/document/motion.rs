//! Deterministic Q16.16 fixed-point pixel motion, clean-edge `RotSprite`
//! rotation, volume-preserving squash & stretch, loop-periodic 1-bit-GIF-safe
//! particle emitters, and Verlet secondary-motion chains.
//!
//! All trigonometric, kinematic, and constraint math runs in 64/128-bit
//! integer fixed-point (`FP_ONE = 65_536`) + [`crate::raster::hash2`], so
//! animations replay byte-for-byte identically across x86_64, ARM64, macOS,
//! Linux, and Windows with zero floating-point FMA drift.

use image::{Rgba, RgbaImage};

use crate::raster;

use super::Document;

/// Q16.16 fixed-point unit (`1.0 == 65_536`).
pub const FP_ONE: i64 = 65_536;
const FP_HALF: i64 = 32_768;

/// Exact `round(sin(deg) * 65536)` for integer degrees `0..=90`.
const SIN_DEG_Q16: [i64; 91] = [
    0, 1144, 2287, 3430, 4572, 5712, 6850, 7987, 9121, 10252, 11380, 12505, 13626, 14742, 15855,
    16962, 18064, 19161, 20252, 21336, 22415, 23486, 24550, 25607, 26656, 27697, 28729, 29753,
    30767, 31772, 32768, 33754, 34729, 35693, 36647, 37590, 38521, 39441, 40348, 41243, 42126,
    42995, 43852, 44695, 45525, 46341, 47143, 47930, 48703, 49461, 50203, 50931, 51643, 52339,
    53020, 53684, 54332, 54963, 55578, 56175, 56756, 57319, 57865, 58393, 58903, 59396, 59870,
    60326, 60764, 61183, 61584, 61966, 62328, 62672, 62997, 63303, 63589, 63856, 64104, 64332,
    64540, 64729, 64898, 65048, 65177, 65287, 65376, 65446, 65496, 65526, 65536,
];

/// Quantize a finite `f64` into Q16.16 fixed-point, clamped to safe `i32` bounds.
pub fn quantize_q16(value: f64) -> i64 {
    if !value.is_finite() {
        return 0;
    }
    let clamped = value.clamp(-32_768.0, 32_768.0);
    (clamped * (FP_ONE as f64)).round() as i64
}

/// Deterministic Q16.16 sine of `millideg` (`1° == 1000` millidegrees).
pub fn sin_mdeg_q16(millideg: i64) -> i64 {
    let m = millideg.rem_euclid(360_000);
    let (quadrant_m, sign) = if m <= 90_000 {
        (m, 1)
    } else if m <= 180_000 {
        (180_000 - m, 1)
    } else if m <= 270_000 {
        (m - 180_000, -1)
    } else {
        (360_000 - m, -1)
    };
    let deg = (quadrant_m / 1000) as usize;
    let frac = quadrant_m % 1000;
    let s0 = SIN_DEG_Q16[deg];
    let s1 = SIN_DEG_Q16[(deg + 1).min(90)];
    let interp = s0 + ((s1 - s0) * frac + 500) / 1000;
    sign * interp
}

/// Deterministic Q16.16 cosine of `millideg` (`1° == 1000` millidegrees).
pub fn cos_mdeg_q16(millideg: i64) -> i64 {
    sin_mdeg_q16(millideg + 90_000)
}

/// Exact integer floor square root for non-negative `i128`.
fn isqrt_i128(n: i128) -> i64 {
    if n <= 0 {
        return 0;
    }
    let mut x = 1_i128 << ((128 - (n as u128).leading_zeros()).div_ceil(2));
    loop {
        let next = (x + n / x) >> 1;
        if next >= x {
            return i64::try_from(x).unwrap_or(i64::MAX);
        }
        x = next;
    }
}

fn round_q16_to_i32(v_q16: i64) -> i32 {
    let shifted = if v_q16 >= 0 {
        (v_q16 + FP_HALF) >> 16
    } else {
        -(((-v_q16) + FP_HALF) >> 16)
    };
    shifted.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Evaluate a loop-exact or damped-spring curve offset at `iteration` out of
/// `count` frames, using Q16.16 fixed-point arithmetic.
///
/// Supported `kind`s:
/// - `"sine_loop"`: seamless `A * sin(2π * (freq * i / count + phase))`
/// - `"cosine_loop"`: seamless `A * cos(2π * (freq * i / count + phase))`
/// - `"parabola_bounce"`: periodic projectile arc `A * 4 * u * (1 - u)` (`0` at ground, `A` at apex)
/// - `"triangle_loop"`: constant-speed periodic wave oscillating in `[-A, +A]`
/// - `"spring_recoil"`: damped harmonic recoil settling cleanly to `0` at `count - 1`
pub fn eval_motion_curve(
    kind: &str,
    iteration: u16,
    count: u16,
    amplitude: f64,
    phase: f64,
    freq: u16,
) -> Result<f64, String> {
    if count == 0 {
        return Err("curve count must be at least 1".into());
    }
    let amp_q16 = quantize_q16(amplitude);
    let freq_i = i64::from(freq.max(1));
    let n = i64::from(count);
    let i = i64::from(iteration);
    let phase_mdeg = (phase.rem_euclid(1.0) * 360_000.0).round() as i64;
    // Normalized cycle progress in `0..360_000` millidegrees.
    let cycle_mdeg = ((i * freq_i * 360_000) / n + phase_mdeg).rem_euclid(360_000);

    let factor_q16 = match kind {
        "sine_loop" => sin_mdeg_q16(cycle_mdeg),
        "cosine_loop" => cos_mdeg_q16(cycle_mdeg),
        "parabola_bounce" => {
            // u in Q16.16 over [0, 1): 4 * u * (1 - u) peaks at 1.0 when u = 0.5.
            let u_q16 = (cycle_mdeg * FP_ONE) / 360_000;
            let one_minus_u = FP_ONE - u_q16;
            (4 * u_q16 * one_minus_u) / FP_ONE
        }
        "triangle_loop" => {
            // 0 -> +1 at 90°, 0 at 180°, -1 at 270°, 0 at 360°.
            if cycle_mdeg <= 90_000 {
                (cycle_mdeg * FP_ONE) / 90_000
            } else if cycle_mdeg <= 270_000 {
                FP_ONE - ((cycle_mdeg - 90_000) * FP_ONE) / 90_000
            } else {
                -FP_ONE + ((cycle_mdeg - 270_000) * FP_ONE) / 90_000
            }
        }
        "spring_recoil" => {
            if count == 1 || iteration + 1 == count {
                0
            } else {
                // Envelope `(1 - t)^2` * `cos(2π * freq * t + phase)` gives crisp
                // physical overshoot and guarantees exact 0 rest at the last frame.
                let rem_q16 = ((n - 1 - i) * FP_ONE) / (n - 1);
                let env_q16 = (rem_q16 * rem_q16) / FP_ONE;
                let osc_mdeg = ((i * freq_i * 360_000) / (n - 1) + phase_mdeg).rem_euclid(360_000);
                (env_q16 * cos_mdeg_q16(osc_mdeg)) / FP_ONE
            }
        }
        other => {
            return Err(format!(
                "unknown motion curve '{other}' — expected sine_loop | cosine_loop | parabola_bounce | triangle_loop | spring_recoil"
            ));
        }
    };

    let delta_q16 = (i128::from(amp_q16) * i128::from(factor_q16)) / i128::from(FP_ONE);
    Ok((delta_q16 as f64) / (FP_ONE as f64))
}

/// Configuration for [`Document::rotsprite`].
#[derive(Clone, Debug)]
pub struct RotSpriteParams {
    pub angle_deg: f64,
    pub squash: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub dx: i32,
    pub dy: i32,
    pub pivot_x: Option<f64>,
    pub pivot_y: Option<f64>,
    pub source_frame: Option<usize>,
    pub source_layer: Option<usize>,
}

impl Default for RotSpriteParams {
    fn default() -> Self {
        Self {
            angle_deg: 0.0,
            squash: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            dx: 0,
            dy: 0,
            pivot_x: None,
            pivot_y: None,
            source_frame: None,
            source_layer: None,
        }
    }
}

/// Configuration for [`Document::particles`].
#[derive(Clone, Debug)]
pub struct ParticleParams {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub kind: String,
    pub colors: Vec<[u8; 4]>,
    pub count: i32,
    pub life: i32,
    pub speed: Option<f64>,
    pub angle_deg: Option<f64>,
    pub spread_deg: Option<f64>,
    pub gravity: Option<f64>,
    pub drag: i32,
    pub swirl: Option<f64>,
    pub radius: i32,
    pub size: i32,
    pub streak: Option<bool>,
    pub periodic: Option<bool>,
    pub period: Option<i32>,
    pub seed: u64,
}

/// Configuration for [`Document::verlet`].
#[derive(Clone, Debug)]
pub struct VerletParams {
    pub x: i32,
    pub y: i32,
    pub color: [u8; 4],
    pub colors: Option<Vec<[u8; 4]>>,
    pub nodes: usize,
    pub seg_len: i32,
    pub size: i32,
    pub taper: bool,
    pub gravity_x: f64,
    pub gravity_y: f64,
    pub wind: f64,
    pub damping: i32,
    pub stiffness: usize,
    pub anchor_amp_x: f64,
    pub anchor_amp_y: f64,
    pub phase: f64,
    pub period: Option<i32>,
    pub seed: u64,
}

impl Document {
    /// Clean-edge pixel-art rotation (`RotSprite` 8× EPX upsampling) around an
    /// arbitrary pivot, combined with area-conserving squash & stretch and
    /// translation, sampling non-destructively from `source_frame`/`source_layer`
    /// when provided so multi-frame rotations accumulate zero blur.
    pub fn rotsprite(
        &mut self,
        layer: usize,
        frame: usize,
        params: &RotSpriteParams,
    ) -> Result<(), String> {
        self.check_cel(layer, frame)?;
        let src_layer = params.source_layer.unwrap_or(layer);
        let src_frame = params.source_frame.unwrap_or(frame);
        let src = self.cel_image(src_layer, src_frame)?;
        let (canvas_w, canvas_h) = (self.meta.w as i32, self.meta.h as i32);

        // Find tight opaque bounding box of `src` so 8x EPX only processes
        // active art pixels, keeping memory tiny even on 4096x4096 canvases.
        let (mut min_x, mut min_y) = (canvas_w, canvas_h);
        let (mut max_x, mut max_y) = (-1_i32, -1_i32);
        for y in 0..canvas_h {
            for x in 0..canvas_w {
                if src.get_pixel(x as u32, y as u32).0[3] > 0 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        if max_x < min_x {
            return self.clear_cel(layer, frame);
        }

        // Volume-preserving squash & stretch: `sy = 1 + squash`, `sx = 1 / sy`.
        let sy_squash_q16 = (FP_ONE + quantize_q16(params.squash)).clamp(FP_ONE / 4, FP_ONE * 4);
        let sx_squash_q16 = (FP_ONE * FP_ONE) / sy_squash_q16;
        let user_sx_q16 = quantize_q16(params.scale_x);
        let user_sy_q16 = quantize_q16(params.scale_y);
        if user_sx_q16 <= 0 || user_sy_q16 <= 0 {
            return Err("rotsprite scale_x and scale_y must be positive".into());
        }
        let sx_q16 = ((sx_squash_q16 * user_sx_q16) / FP_ONE).clamp(FP_ONE / 16, FP_ONE * 16);
        let sy_q16 = ((sy_squash_q16 * user_sy_q16) / FP_ONE).clamp(FP_ONE / 16, FP_ONE * 16);

        // Pivot in pixel-space Q16.16 (pixel (x,y) has centre `(x + 0.5, y + 0.5)`).
        let pivot_x_q16 = match params.pivot_x {
            Some(px) => quantize_q16(px) + FP_HALF,
            None => (i64::from(min_x) + i64::from(max_x) + 1) * FP_HALF,
        };
        let pivot_y_q16 = match params.pivot_y {
            Some(py) => quantize_q16(py) + FP_HALF,
            None => (i64::from(min_y) + i64::from(max_y) + 1) * FP_HALF,
        };
        let dx_q16 = i64::from(params.dx) * FP_ONE;
        let dy_q16 = i64::from(params.dy) * FP_ONE;

        // Crop `src` with a 1px transparent border before 8x EPX so outer edges
        // smooth cleanly against transparency.
        let crop_x0 = (min_x - 1).max(0);
        let crop_y0 = (min_y - 1).max(0);
        let crop_x1 = (max_x + 1).min(canvas_w - 1);
        let crop_y1 = (max_y + 1).min(canvas_h - 1);
        let crop_w = (crop_x1 - crop_x0 + 1) as u32;
        let crop_h = (crop_y1 - crop_y0 + 1) as u32;

        // If the cropped patch at 8x would exceed MAX_OUTPUT_PIXELS, fall back to
        // 2x EPX or 1x direct sampling so huge full-canvas backgrounds stay safe.
        let epx_factor: i64 =
            if u64::from(crop_w) * u64::from(crop_h) * 64 <= raster::MAX_OUTPUT_PIXELS {
                8
            } else if u64::from(crop_w) * u64::from(crop_h) * 4 <= raster::MAX_OUTPUT_PIXELS {
                2
            } else {
                1
            };

        let mut patch = RgbaImage::from_pixel(crop_w, crop_h, Rgba([0, 0, 0, 0]));
        for y in 0..crop_h {
            for x in 0..crop_w {
                patch.put_pixel(
                    x,
                    y,
                    *src.get_pixel((crop_x0 as u32) + x, (crop_y0 as u32) + y),
                );
            }
        }
        let hi_patch = if epx_factor == 8 {
            let x2 = raster::upscale_epx(&patch);
            let x4 = raster::upscale_epx(&x2);
            raster::upscale_epx(&x4)
        } else if epx_factor == 2 {
            raster::upscale_epx(&patch)
        } else {
            patch
        };

        let angle_mdeg = (params.angle_deg * 1000.0).round() as i64;
        let cos_q16 = cos_mdeg_q16(angle_mdeg);
        let sin_q16 = sin_mdeg_q16(angle_mdeg);

        // Compute destination AABB of the 4 transformed crop corners so we only
        // visit destination pixels that can land inside the source crop.
        let corners = [
            (i64::from(crop_x0) * FP_ONE, i64::from(crop_y0) * FP_ONE),
            (i64::from(crop_x1 + 1) * FP_ONE, i64::from(crop_y0) * FP_ONE),
            (i64::from(crop_x0) * FP_ONE, i64::from(crop_y1 + 1) * FP_ONE),
            (
                i64::from(crop_x1 + 1) * FP_ONE,
                i64::from(crop_y1 + 1) * FP_ONE,
            ),
        ];
        let mut dst_min_x = canvas_w - 1;
        let mut dst_min_y = canvas_h - 1;
        let mut dst_max_x = 0_i32;
        let mut dst_max_y = 0_i32;
        for (cx, cy) in corners {
            let rx = ((cx - pivot_x_q16) * sx_q16) / FP_ONE;
            let ry = ((cy - pivot_y_q16) * sy_q16) / FP_ONE;
            let tx = pivot_x_q16 + dx_q16 + (rx * cos_q16 - ry * sin_q16) / FP_ONE;
            let ty = pivot_y_q16 + dy_q16 + (rx * sin_q16 + ry * cos_q16) / FP_ONE;
            let px = (tx >> 16) as i32;
            let py = (ty >> 16) as i32;
            dst_min_x = dst_min_x.min(px - 2);
            dst_min_y = dst_min_y.min(py - 2);
            dst_max_x = dst_max_x.max(px + 2);
            dst_max_y = dst_max_y.max(py + 2);
        }
        let x_start = dst_min_x.max(0);
        let y_start = dst_min_y.max(0);
        let x_end = dst_max_x.min(canvas_w - 1);
        let y_end = dst_max_y.min(canvas_h - 1);

        let mut out = RgbaImage::from_pixel(self.meta.w, self.meta.h, Rgba([0, 0, 0, 0]));
        let hi_w = i64::from(hi_patch.width());
        let hi_h = i64::from(hi_patch.height());
        let crop_x0_q16 = i64::from(crop_x0) * FP_ONE;
        let crop_y0_q16 = i64::from(crop_y0) * FP_ONE;

        if x_start <= x_end && y_start <= y_end {
            for dy_px in y_start..=y_end {
                let vy = i64::from(dy_px) * FP_ONE + FP_HALF - pivot_y_q16 - dy_q16;
                for dx_px in x_start..=x_end {
                    let vx = i64::from(dx_px) * FP_ONE + FP_HALF - pivot_x_q16 - dx_q16;
                    // Inverse rotation (-angle):
                    let unrot_x = (vx * cos_q16 + vy * sin_q16) / FP_ONE;
                    let unrot_y = (-vx * sin_q16 + vy * cos_q16) / FP_ONE;
                    // Inverse scale:
                    let src_x_q16 = pivot_x_q16 + (unrot_x * FP_ONE) / sx_q16 - crop_x0_q16;
                    let src_y_q16 = pivot_y_q16 + (unrot_y * FP_ONE) / sy_q16 - crop_y0_q16;
                    if src_x_q16 < 0 || src_y_q16 < 0 {
                        continue;
                    }
                    let hx = (src_x_q16 * epx_factor) >> 16;
                    let hy = (src_y_q16 * epx_factor) >> 16;
                    if hx >= 0 && hy >= 0 && hx < hi_w && hy < hi_h {
                        let px = *hi_patch.get_pixel(hx as u32, hy as u32);
                        if px.0[3] > 0 {
                            out.put_pixel(dx_px as u32, dy_px as u32, px);
                        }
                    }
                }
            }
        }

        *self.cel_canvas(layer, frame)? = out;
        Ok(())
    }

    /// Deterministic, loop-periodic, 1-bit-GIF-safe particle & flame emitter.
    ///
    /// Particles age by stepping through `params.colors` (hot → cool) and
    /// tapering integer brush size (`size` → `1`px) at full `255` alpha, so
    /// animations export cleanly to GIF without semi-transparent fringes.
    pub fn particles(
        &mut self,
        layer: usize,
        frame: usize,
        params: &ParticleParams,
    ) -> Result<(), String> {
        if params.colors.is_empty() {
            return Err("particles requires at least 1 colour in 'colors'".into());
        }
        let count = params.count.clamp(1, 256);
        let life = params.life.clamp(1, 128);
        let drag = i64::from(params.drag.clamp(0, 95));
        let radius = params.radius.clamp(0, 512);
        let base_size = params.size.clamp(1, 16);
        let total_frames = (self.meta.frames.len() as i32).max(1);
        let period = params.period.unwrap_or(total_frames).clamp(1, 4096);

        let (def_speed, def_angle, def_spread, def_grav, def_swirl, def_periodic, def_streak) =
            match params.kind.as_str() {
                "flame" => (1.8, -90.0, 24.0, -0.12, 1.2, true, false),
                "burst" => (3.2, -90.0, 180.0, 0.22, 0.0, false, true),
                "fountain" => (2.8, -90.0, 35.0, 0.35, 0.3, true, true),
                "rise" => (1.1, -90.0, 18.0, -0.04, 0.9, true, false),
                "drift" => (1.2, 20.0, 15.0, 0.02, 0.8, true, false),
                other => {
                    return Err(format!(
                        "unknown particles kind '{other}' — expected flame | burst | fountain | rise | drift"
                    ));
                }
            };

        let speed_q16 = quantize_q16(params.speed.unwrap_or(def_speed)).max(0);
        let angle_mdeg = (params.angle_deg.unwrap_or(def_angle) * 1000.0).round() as i64;
        let spread_mdeg = (params.spread_deg.unwrap_or(def_spread).abs() * 1000.0).round() as i64;
        let grav_q16 = quantize_q16(params.gravity.unwrap_or(def_grav));
        let swirl_q16 = quantize_q16(params.swirl.unwrap_or(def_swirl)).max(0);
        let periodic = params.periodic.unwrap_or(def_periodic && period > 1);
        let streak = params.streak.unwrap_or(def_streak);

        let origin_x = params.x.unwrap_or((self.meta.w as i32) / 2);
        let origin_y = params.y.unwrap_or((self.meta.h as i32) / 2);
        let img = self.cel_canvas(layer, frame)?;

        let t = if periodic {
            (frame as i32).rem_euclid(period)
        } else {
            frame as i32
        };

        // Paint oldest particles first so younger/hotter core particles sit on top.
        for age in (0..life).rev() {
            let spawn_step = t - age;
            if !periodic && spawn_step < 0 {
                continue;
            }
            // In non-periodic `burst` mode, emit all `count` particles on frame 0.
            if !periodic && params.kind == "burst" && spawn_step > 0 {
                continue;
            }
            let canonical_step = if periodic {
                spawn_step.rem_euclid(period)
            } else {
                spawn_step
            };

            for slot in 0..count {
                let h0 = raster::hash2(slot, canonical_step * 7 + 1, params.seed);
                let h1 = raster::hash2(slot, canonical_step * 7 + 2, params.seed);
                let h2 = raster::hash2(slot, canonical_step * 7 + 3, params.seed);
                let h3 = raster::hash2(slot, canonical_step * 7 + 4, params.seed);

                // Per-particle lifetime jitter (75%..=100% of `life`) so everything
                // does not pop out on the exact same ring.
                let min_life = ((life * 3) / 4).max(1);
                let span_life = (life - min_life + 1).max(1) as u32;
                let p_life = min_life + ((h0 % span_life) as i32);
                if age >= p_life {
                    continue;
                }

                // Spawn offset inside `[-radius, +radius]`.
                let (ox_q16, oy_q16) = if radius > 0 {
                    let span = (2 * radius + 1) as u32;
                    let rx = ((h1 % span) as i32) - radius;
                    let ry = (((h1 >> 16) % span) as i32) - radius;
                    // For flame/rise, tighten vertical spawn spread so base stays anchored.
                    let ry_scaled = if matches!(params.kind.as_str(), "flame" | "rise") {
                        ry / 2
                    } else {
                        ry
                    };
                    (i64::from(rx) * FP_ONE, i64::from(ry_scaled) * FP_ONE)
                } else {
                    (0, 0)
                };

                // Emission angle in `[angle - spread, angle + spread]` and speed jitter `[0.55, 1.25]`.
                let jitter_mdeg = if spread_mdeg > 0 {
                    let span = (2 * spread_mdeg + 1) as u64;
                    ((u64::from(h2) % span) as i64) - spread_mdeg
                } else {
                    0
                };
                let dir_mdeg = angle_mdeg + jitter_mdeg;
                let speed_scale_pct = 55 + (i64::from(h3 & 0xFF) * 70) / 255; // 55..=125%
                let p_speed_q16 = (speed_q16 * speed_scale_pct) / 100;
                let mut vx_q16 = (p_speed_q16 * cos_mdeg_q16(dir_mdeg)) / FP_ONE;
                let mut vy_q16 = (p_speed_q16 * sin_mdeg_q16(dir_mdeg)) / FP_ONE;

                let mut px_q16 = i64::from(origin_x) * FP_ONE + ox_q16;
                let mut py_q16 = i64::from(origin_y) * FP_ONE + oy_q16;
                let mut prev_x_q16 = px_q16;
                let mut prev_y_q16 = py_q16;
                let swirl_phase = (i64::from(h3 >> 8) % 360) * 1000;

                // Step kinematics deterministically from 0..age.
                for step_idx in 0..age {
                    prev_x_q16 = px_q16;
                    prev_y_q16 = py_q16;
                    let lateral_q16 = if swirl_q16 > 0 {
                        let wave_mdeg = swirl_phase + i64::from(step_idx + 1) * 55_000;
                        let wave = (swirl_q16 * sin_mdeg_q16(wave_mdeg)) / FP_ONE;
                        // Flames pinch inward toward the centre axis as they rise.
                        let pinch = if params.kind == "flame" {
                            -(px_q16 - i64::from(origin_x) * FP_ONE) / 8
                        } else {
                            0
                        };
                        wave + pinch
                    } else {
                        0
                    };
                    px_q16 += vx_q16 + lateral_q16;
                    py_q16 += vy_q16;
                    vx_q16 = (vx_q16 * (100 - drag)) / 100;
                    vy_q16 = (vy_q16 * (100 - drag)) / 100 + grav_q16;
                }

                // Age -> palette ramp index (0 = hottest/youngest, last = coolest/oldest)
                // and integer brush size taper (base_size -> 1).
                let color_idx = ((age as usize) * params.colors.len()) / (p_life as usize).max(1);
                let mut color = params.colors[color_idx.min(params.colors.len() - 1)];
                color[3] = 255; // Strictly 1-bit-GIF-safe opaque pixel!

                let rem_life = (p_life - 1 - age).max(0);
                let cur_size = 1 + ((base_size - 1) * rem_life) / p_life.max(1);

                let x_px = round_q16_to_i32(px_q16);
                let y_px = round_q16_to_i32(py_q16);
                let px_prev = round_q16_to_i32(prev_x_q16);
                let py_prev = round_q16_to_i32(prev_y_q16);

                if streak && age > 0 && ((x_px - px_prev).abs() + (y_px - py_prev).abs() >= 2) {
                    raster::draw_line(img, px_prev, py_prev, x_px, y_px, color, cur_size);
                } else {
                    raster::brush(img, x_px, y_px, color, cur_size);
                }
            }
        }

        Ok(())
    }

    /// Deterministic fixed-point N-node Verlet chain for tails, capes, scarves,
    /// hair, antennae, and hanging ropes with 2-cycle periodic warm-up so loops
    /// exhibit natural travelling-wave follow-through and zero seam pop.
    pub fn verlet(
        &mut self,
        layer: usize,
        frame: usize,
        params: &VerletParams,
    ) -> Result<(), String> {
        let n_nodes = params.nodes.clamp(2, 32);
        let seg_q16 = i64::from(params.seg_len.clamp(1, 64)) * FP_ONE;
        let base_size = params.size.clamp(1, 16);
        let damping = i64::from(params.damping.clamp(0, 99));
        let iters = params.stiffness.clamp(1, 16);
        let gx_q16 = quantize_q16(params.gravity_x);
        let gy_q16 = quantize_q16(params.gravity_y);
        let wind_q16 = quantize_q16(params.wind);
        let amp_x_q16 = quantize_q16(params.anchor_amp_x);
        let amp_y_q16 = quantize_q16(params.anchor_amp_y);
        let phase_mdeg = (params.phase.rem_euclid(1.0) * 360_000.0).round() as i64;

        let total_frames = (self.meta.frames.len() as i32).max(1);
        let period = params.period.unwrap_or(total_frames).clamp(1, 4096);
        let target_t = (frame as i32).rem_euclid(period);

        let anchor_at = |step: i32| -> (i64, i64) {
            let cyc = ((i64::from(step.rem_euclid(period)) * 360_000) / i64::from(period)
                + phase_mdeg)
                .rem_euclid(360_000);
            let ax = i64::from(params.x) * FP_ONE + (amp_x_q16 * sin_mdeg_q16(cyc)) / FP_ONE;
            let ay = i64::from(params.y) * FP_ONE + (amp_y_q16 * cos_mdeg_q16(cyc)) / FP_ONE;
            (ax, ay)
        };

        // Initialize rest chain along the gravity/hang direction (default straight down).
        let (ax0, ay0) = anchor_at(0);
        let (dir_x_q16, dir_y_q16) = {
            let mag = isqrt_i128(
                i128::from(gx_q16) * i128::from(gx_q16) + i128::from(gy_q16) * i128::from(gy_q16),
            );
            if mag > 0 {
                ((gx_q16 * FP_ONE) / mag, (gy_q16 * FP_ONE) / mag)
            } else {
                (0, FP_ONE)
            }
        };
        let mut pos: Vec<(i64, i64)> = (0..n_nodes)
            .map(|k| {
                let k_i = k as i64;
                (
                    ax0 + (k_i * seg_q16 * dir_x_q16) / FP_ONE,
                    ay0 + (k_i * seg_q16 * dir_y_q16) / FP_ONE,
                )
            })
            .collect();
        let mut prev = pos.clone();

        // Run 2 warm-up periods when `period > 1` so travelling waves settle into
        // a periodic limit cycle across Frame[period - 1] -> Frame[0].
        let warmup_cycles = if period > 1 { 2 } else { 0 };
        let total_steps = warmup_cycles * period + target_t;

        for step in 0..=total_steps {
            let (ax, ay) = anchor_at(step);
            pos[0] = (ax, ay);
            prev[0] = (ax, ay);

            let cyc_mdeg = ((i64::from(step.rem_euclid(period)) * 360_000) / i64::from(period)
                + phase_mdeg)
                .rem_euclid(360_000);

            for k in 1..n_nodes {
                let (cx, cy) = pos[k];
                let (px, py) = prev[k];
                let vx = ((cx - px) * damping) / 100;
                let vy = ((cy - py) * damping) / 100;

                // Travelling wind flutter increases toward the free tip (`k / (n_nodes - 1)`).
                let tip_weight_q16 = ((k as i64) * FP_ONE) / ((n_nodes - 1) as i64);
                let node_phase = cyc_mdeg - (k as i64) * 35_000;
                let flutter = (wind_q16 * sin_mdeg_q16(node_phase)) / FP_ONE;
                // Apply wind perpendicular to hang direction so vertical tails wave horizontally
                // and horizontal capes wave vertically!
                let wx = ((-dir_y_q16 * flutter) / FP_ONE * tip_weight_q16) / FP_ONE;
                let wy = ((dir_x_q16 * flutter) / FP_ONE * tip_weight_q16) / FP_ONE;

                prev[k] = (cx, cy);
                pos[k] = (cx + vx + gx_q16 + wx, cy + vy + gy_q16 + wy);
            }

            // Distance constraint projection (Jakobsen solver).
            for _ in 0..iters {
                pos[0] = (ax, ay);
                for k in 1..n_nodes {
                    let dx = pos[k].0 - pos[k - 1].0;
                    let dy = pos[k].1 - pos[k - 1].1;
                    let dist = isqrt_i128(
                        i128::from(dx) * i128::from(dx) + i128::from(dy) * i128::from(dy),
                    );
                    if dist == 0 {
                        pos[k] = (
                            pos[k - 1].0 + (seg_q16 * dir_x_q16) / FP_ONE,
                            pos[k - 1].1 + (seg_q16 * dir_y_q16) / FP_ONE,
                        );
                        continue;
                    }
                    let diff_x = (i128::from(dx) * i128::from(seg_q16)) / i128::from(dist);
                    let diff_y = (i128::from(dy) * i128::from(seg_q16)) / i128::from(dist);
                    if k == 1 {
                        pos[1] = (pos[0].0 + diff_x as i64, pos[0].1 + diff_y as i64);
                    } else {
                        // Split correction 50/50 between interior nodes for realistic whip inertia.
                        let err_x = (dx - diff_x as i64) / 2;
                        let err_y = (dy - diff_y as i64) / 2;
                        pos[k - 1].0 += err_x;
                        pos[k - 1].1 += err_y;
                        pos[k].0 -= err_x;
                        pos[k].1 -= err_y;
                    }
                }
            }
        }
        let _ = params.seed;

        let img = self.cel_canvas(layer, frame)?;
        let seg_count = n_nodes - 1;
        for seg in 0..seg_count {
            let (x0, y0) = (round_q16_to_i32(pos[seg].0), round_q16_to_i32(pos[seg].1));
            let (x1, y1) = (
                round_q16_to_i32(pos[seg + 1].0),
                round_q16_to_i32(pos[seg + 1].1),
            );
            let seg_color = match &params.colors {
                Some(ramp) if !ramp.is_empty() => {
                    let idx = (seg * ramp.len()) / seg_count.max(1);
                    ramp[idx.min(ramp.len() - 1)]
                }
                _ => params.color,
            };
            let seg_size = if params.taper && seg_count > 1 {
                let rem = (seg_count - 1 - seg) as i32;
                1 + ((base_size - 1) * rem) / ((seg_count - 1) as i32)
            } else {
                base_size
            };
            raster::draw_line(img, x0, y0, x1, y1, seg_color, seg_size.max(1));
        }

        Ok(())
    }
}
