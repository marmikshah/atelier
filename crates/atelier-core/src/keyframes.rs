//! Periodic scalar tracks for pixel motion. Time is measured in iterations.

/// Damped follower coefficients, both finite in `0.01..=1.0`.
#[derive(Clone, Copy, Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(inline)]
pub struct Spring {
    /// Fraction of the distance to the target added to velocity each step.
    #[schemars(range(min = 0.01, max = 1.0))]
    pub stiffness: f64,
    /// Fraction of the previous velocity discarded each step.
    #[schemars(range(min = 0.01, max = 1.0))]
    pub damping: f64,
}

impl Default for Spring {
    fn default() -> Self {
        Self {
            stiffness: 0.35,
            damping: 0.65,
        }
    }
}

/// Sample one loop of `count` iterations (1..=256). Supply at least one
/// `[iteration, absolute_value]` key in strictly increasing iteration order.
/// A single key holds its value. Other tracks interpolate monotonically
/// between each pair, including the last key back to the first.
///
/// `gravity` replaces the spans between three consecutive keys at
/// `[launch, apex, landing]` with a constant-acceleration arc. The apex must
/// be halfway between equal-valued endpoints and can lie on either side.
/// An optional spring follows the resulting track in periodic steady state
/// and may lag or overshoot keys. Round once at the end, ties away from zero.
pub fn sample(
    count: u16,
    keys: &[[i32; 2]],
    gravity: Option<[u16; 3]>,
    spring: Option<Spring>,
) -> Result<Vec<i32>, String> {
    if !(1..=256).contains(&count) {
        return Err("keyframe count must be 1..=256".into());
    }
    if keys.is_empty() || keys.len() > usize::from(count) {
        return Err("expected at least one key and at most one per iteration".into());
    }
    if keys.iter().any(|k| !(0..i32::from(count)).contains(&k[0]))
        || keys.windows(2).any(|p| p[0][0] >= p[1][0])
    {
        return Err(format!(
            "key iterations must be strictly increasing and in 0..{count}"
        ));
    }

    let mut values = cubic(usize::from(count), keys);
    if let Some(pins) = gravity {
        flight(&mut values, keys, pins)?;
    }
    if let Some(spring) = spring {
        follow(&mut values, spring)?;
    }
    values
        .into_iter()
        .map(|value| {
            let rounded = value.round();
            if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&rounded) {
                return Err("sampled motion value is outside the i32 range".into());
            }
            Ok(rounded as i32)
        })
        .collect()
}

/// PCHIP tangent as a fraction, from adjacent (duration, change in value)
/// pairs. The weighted harmonic mean favours the shorter span and keeps
/// both cubics monotone. At a plateau or reversal the tangent vanishes.
fn tangent((h, a): (usize, i128), (k, b): (usize, i128)) -> (i128, i128) {
    if a * b <= 0 {
        return (0, 1);
    }
    let (h, k) = (h as i128, k as i128);
    let (u, v) = (2 * k + h, k + 2 * h);
    ((u + v) * a * b, u * h * b + v * k * a)
}

fn cubic(count: usize, keys: &[[i32; 2]]) -> Vec<f64> {
    let n = keys.len();
    if n == 1 {
        return vec![f64::from(keys[0][1]); count];
    }
    let span = |i: usize| {
        let [x, y] = keys[i];
        let [end, to] = keys[(i + 1) % n];
        let length = (end - x).rem_euclid(count as i32) as usize;
        (length, i128::from(to) - i128::from(y))
    };

    let mut values = vec![0.0; count];
    let mut left = tangent(span(n - 1), span(0));
    for (i, &[start, from]) in keys.iter().enumerate() {
        let (length, delta) = span(i);
        let right = tangent((length, delta), span((i + 1) % n));
        let h = length as i128;
        let scale = h * h * h;
        for offset in 0..length {
            // Hermite basis in distances to the keys, scaled by h³.
            let d = offset as i128;
            let e = h - d;
            let rise = delta * d * d * (h + 2 * e);
            let (ln, ld) = (h * d * e * e * left.0, left.1);
            let (rn, rd) = (h * d * d * e * right.0, right.1);
            // Keep half-pixel ties exact even with fractional slopes.
            // Combine only the remainders over a common denominator.
            // Each numerator uses at most 106 bits and denominator 52.
            let whole = rise + ln / ld - rn / rd;
            let remainder = (ln % ld) * rd - (rn % rd) * ld;
            let fraction = remainder as f64 / (ld * rd) as f64;
            values[(start as usize + offset) % count] = (i128::from(from) + whole / scale) as f64
                + ((whole % scale) as f64 + fraction) / scale as f64;
        }
        left = right;
    }
    values
}

fn flight(values: &mut [f64], keys: &[[i32; 2]], pins: [u16; 3]) -> Result<(), String> {
    let [launch, apex, landing] = pins.map(i32::from);
    let Some(&[[_, ground], [_, peak], [_, end]]) = keys
        .windows(3)
        .find(|k| [k[0][0], k[1][0], k[2][0]] == [launch, apex, landing])
    else {
        return Err("gravity requires three consecutive explicit key iterations".into());
    };
    if apex - launch != landing - apex || ground != end || peak == ground {
        return Err("gravity requires equal endpoint values and a distinct midpoint apex".into());
    }
    let half = f64::from(apex - launch);
    let height = f64::from(peak) - f64::from(ground);
    for frame in launch..=landing {
        let d = f64::from(frame - apex);
        values[frame as usize] = f64::from(peak) - height * d * d / (half * half);
    }
    Ok(())
}

fn follow(values: &mut [f64], spring: Spring) -> Result<(), String> {
    let Spring { stiffness, damping } = spring;
    if !(0.01..=1.0).contains(&stiffness) || !(0.01..=1.0).contains(&damping) {
        return Err("spring stiffness and damping must each be in 0.01..=1.0".into());
    }
    let step = |[x, v]: [f64; 2], target: f64| {
        let v = (1.0 - damping) * v + stiffness * (target - x);
        [x + v, v]
    };

    // One loop maps state s = [position, velocity] to M s + bias.
    // Propagate the two basis vectors without forcing to get M's columns,
    // and the origin with forcing to get the bias.
    let mut position = [1.0, 0.0];
    let mut velocity = [0.0, 1.0];
    let mut bias = [0.0, 0.0];
    for &target in values.iter() {
        position = step(position, 0.0);
        velocity = step(velocity, 0.0);
        bias = step(bias, target);
    }

    // Solve (I - M) s = bias directly. Both roots of the step polynomial
    // z² - (2 - damping - stiffness) z + 1 - damping lie inside the unit
    // circle for the allowed coefficients, so the periodic state is unique.
    let [a, c] = position;
    let [b, d] = velocity;
    let [x, v] = bias;
    let det = (1.0 - a) * (1.0 - d) - b * c;
    let mut state = [((1.0 - d) * x + b * v) / det, (c * x + (1.0 - a) * v) / det];
    for target in values {
        state = step(state, *target);
        *target = state[0];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonuniform_spans_include_the_seam_and_flat_runs() {
        let keys = [[2, 0], [4, 40], [8, 80], [11, 80], [12, 30]];
        let values = sample(17, &keys, None, None).unwrap();
        assert_eq!(
            values,
            [
                2, 0, 0, 17, 40, 54, 67, 76, 80, 80, 80, 80, 30, 21, 14, 8, 4
            ]
        );
        // Secant slopes 20 and 10 over widths 2 and 4 give a tangent
        // of 180/13 at frame 4. A uniform-spacing mean would differ.
        assert!((cubic(17, &keys)[3] - (20.0 - 45.0 / 13.0)).abs() < 1e-12);
    }

    #[test]
    fn holds_and_pixel_ties_across_the_i32_range() {
        assert_eq!(sample(1, &[[0, i32::MIN]], None, None).unwrap(), [i32::MIN]);
        let held = sample(256, &[[255, i32::MAX]], None, Some(Spring::default()));
        assert_eq!(held.unwrap(), [i32::MAX; 256]);
        let keys = [[0, i32::MIN], [2, i32::MAX]];
        assert_eq!(
            sample(4, &keys, None, None).unwrap(),
            [i32::MIN, -1, i32::MAX, -1]
        );
        for sign in [-1, 1] {
            let values = sample(20, &[[0, 0], [10, sign * 125]], None, None).unwrap();
            assert_eq!(values[1], sign * 4); // ±3.5
            assert_eq!(values[19], values[1]);
            // A tangent of 162/25 at frame 3 puts frame 4 at exactly ±0.5.
            let keys = [[0, -37], [3, -7], [9, 20]].map(|[i, y]| [i, y * sign]);
            assert_eq!(sample(10, &keys, None, None).unwrap()[4], -sign);
        }
    }

    #[test]
    fn extreme_slopes_stay_monotone_through_a_long_span() {
        let keys = [
            [0, i32::MIN],
            [1, -1_000_000_000],
            [230, 1_000_000_000],
            [245, i32::MAX],
        ];
        let values = sample(256, &keys, None, None).unwrap();
        for [i, value] in keys {
            assert_eq!(values[i as usize], value);
        }
        assert!(values[..=245].is_sorted());
        assert!(values[245..].iter().rev().is_sorted());
    }

    #[test]
    fn rejects_bad_counts_and_keys() {
        for count in [0, 257, u16::MAX] {
            assert!(sample(count, &[[0, 0]], None, None).is_err());
        }
        for keys in [
            &[][..],
            &[[-1, 2]],
            &[[4, 2]],
            &[[1, 0], [1, 1]],
            &[[3, 0], [1, 1]],
            &[[0, 0]; 5],
        ] {
            assert!(sample(4, keys, None, None).is_err());
        }
    }

    #[test]
    fn gravity_replaces_only_the_flight_in_either_direction() {
        for sign in [-1, 1] {
            let keys = [[0, 12], [1, 2], [4, 11], [7, 2], [9, 10]].map(|[i, y]| [i, y * sign]);
            let cubic = sample(12, &keys, None, None).unwrap();
            let flight = sample(12, &keys, Some([1, 4, 7]), None).unwrap();
            assert_eq!(flight[..=1], cubic[..=1]);
            assert_eq!(flight[1..=7], [2, 7, 10, 11, 10, 7, 2].map(|y| y * sign));
            assert_eq!(flight[7..], cubic[7..]);
        }
    }

    #[test]
    fn gravity_requires_explicit_consecutive_symmetric_pins() {
        let keys = [[0, 0], [1, 2], [2, 4], [4, 0], [5, 4], [6, 1]];
        for pins in [
            [2, 3, 4], // missing key
            [0, 2, 4], // interior key
            [2, 4, 5], // asymmetric
            [4, 5, 6], // unequal endpoints
            [4, 2, 0],
            [0, 2, u16::MAX],
        ] {
            assert!(sample(7, &keys, Some(pins), None).is_err());
        }
        let flat = [[0, 0], [1, 0], [2, 0]];
        assert!(sample(3, &flat, Some([0, 1, 2]), None).is_err());
    }

    #[test]
    fn spring_follows_unsnapped_cubic_or_gravity_periodically() {
        let spring = Some(Spring::default());
        let values = sample(8, &[[1, 0], [5, 40]], None, spring).unwrap();
        // Snapping the targets first would give 21 at the seam.
        assert_eq!(values, [22, 10, 5, 8, 18, 30, 35, 32]);
        let mut shifted = sample(8, &[[2, 40], [6, 0]], None, spring).unwrap();
        shifted.rotate_right(3);
        assert_eq!(shifted, values);
        let keys = [[0, 0], [3, 9], [6, 0]];
        let arc = sample(9, &keys, Some([0, 3, 6]), spring).unwrap();
        assert_eq!(arc, [0, 1, 4, 7, 8, 8, 5, 2, 0]);
    }

    #[test]
    fn spring_satisfies_the_recurrence_across_the_seam_at_parameter_limits() {
        let targets = [1.0, 3.0, 8.0, 6.0, -5.0, -2.0];
        for stiffness in [0.01, 1.0] {
            for damping in [0.01, 1.0] {
                let mut positions = targets;
                follow(&mut positions, Spring { stiffness, damping }).unwrap();
                let mut x = positions[5];
                let mut v = x - positions[4];
                for (target, position) in targets.into_iter().zip(positions) {
                    v = (1.0 - damping) * v + stiffness * (target - x);
                    x += v;
                    assert!((position - x).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn rejects_invalid_coefficients_and_spring_overflow() {
        for bad in [f64::NAN, f64::INFINITY, 0.0, 0.009, 1.001] {
            for (stiffness, damping) in [(bad, 0.5), (0.5, bad)] {
                let spring = Spring { stiffness, damping };
                assert!(sample(1, &[[0, 1]], None, Some(spring)).is_err());
            }
        }
        let spring = Spring {
            stiffness: 1.0,
            damping: 0.01,
        };
        let keys = [[0, i32::MIN], [6, i32::MAX]];
        assert!(sample(12, &keys, None, Some(spring)).is_err());
    }
}
