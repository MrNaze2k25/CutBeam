//! Turning gray levels into laser on / laser off.
//!
//! All the arithmetic is on integers, so a picture gives the same dots on every
//! computer.

use cb_core::DitherMode;

/// Share of the error sent to one neighbour: `(dx, dy, weight)`.
type Spread = (isize, usize, i32);

const FLOYD_STEINBERG: (&[Spread], i32) = (&[(1, 0, 7), (-1, 1, 3), (0, 1, 5), (1, 1, 1)], 16);
const JARVIS: (&[Spread], i32) = (
    &[
        (1, 0, 7),
        (2, 0, 5),
        (-2, 1, 3),
        (-1, 1, 5),
        (0, 1, 7),
        (1, 1, 5),
        (2, 1, 3),
        (-2, 2, 1),
        (-1, 2, 3),
        (0, 2, 5),
        (1, 2, 3),
        (2, 2, 1),
    ],
    48,
);
const STUCKI: (&[Spread], i32) = (
    &[
        (1, 0, 8),
        (2, 0, 4),
        (-2, 1, 2),
        (-1, 1, 4),
        (0, 1, 8),
        (1, 1, 4),
        (2, 1, 2),
        (-2, 2, 1),
        (-1, 2, 2),
        (0, 2, 4),
        (1, 2, 2),
        (2, 2, 1),
    ],
    42,
);
/// Only 6/8 of the error is passed on, which keeps highlights clean.
const ATKINSON: (&[Spread], i32) = (
    &[
        (1, 0, 1),
        (2, 0, 1),
        (-1, 1, 1),
        (0, 1, 1),
        (1, 1, 1),
        (0, 2, 1),
    ],
    8,
);

/// Returns one value per pixel: 0 burns, 255 does not. `Grayscale` returns the
/// input. Returns an empty vector when the size does not match.
pub fn dither(pixels: &[u8], width: usize, height: usize, mode: DitherMode) -> Vec<u8> {
    if width.checked_mul(height) != Some(pixels.len()) {
        return Vec::new();
    }
    match mode {
        DitherMode::Grayscale => pixels.to_vec(),
        DitherMode::Threshold => pixels.iter().map(|p| snap(i32::from(*p))).collect(),
        DitherMode::FloydSteinberg => diffuse(pixels, width, FLOYD_STEINBERG),
        DitherMode::JarvisJudiceNinke => diffuse(pixels, width, JARVIS),
        DitherMode::Stucki => diffuse(pixels, width, STUCKI),
        DitherMode::Atkinson => diffuse(pixels, width, ATKINSON),
        // The lines need the real size of the dots: `cb-cam` draws them.
        DitherMode::Lines | DitherMode::Waves | DitherMode::Spiral | DitherMode::Hatching => {
            diffuse(pixels, width, STUCKI)
        }
    }
}

fn snap(value: i32) -> u8 {
    if value < 128 { 0 } else { 255 }
}

fn diffuse(pixels: &[u8], width: usize, (spreads, divisor): (&[Spread], i32)) -> Vec<u8> {
    // Sixteenths of a gray level, to keep the rounding error small.
    const UNIT: i32 = 16;
    let mut work: Vec<i32> = pixels.iter().map(|p| i32::from(*p) * UNIT).collect();
    let mut out = Vec::with_capacity(pixels.len());
    for index in 0..work.len() {
        let value = work[index];
        let dot = snap(value.div_euclid(UNIT));
        out.push(dot);
        let error = value - i32::from(dot) * UNIT;
        let column = index % width;
        for (dx, dy, weight) in spreads {
            let Some(x) = column.checked_add_signed(*dx).filter(|x| *x < width) else {
                continue;
            };
            if let Some(cell) = work.get_mut(index - column + dy * width + x) {
                *cell += error * weight / divisor;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_repeatable_and_binary() {
        let pixels: Vec<u8> = (0..64 * 48).map(|i| (i * 37 % 256) as u8).collect();
        for mode in DitherMode::ALL {
            let first = dither(&pixels, 64, 48, mode);
            assert_eq!(first, dither(&pixels, 64, 48, mode));
            assert_eq!(first.len(), pixels.len());
            if mode != DitherMode::Grayscale {
                assert!(first.iter().all(|p| *p == 0 || *p == 255), "{mode:?}");
            }
        }
    }

    #[test]
    fn known_pattern() {
        // By hand: 100 -> 0, 143.75 -> 255, 51.3 -> 0, 122.5 -> 0.
        let out = dither(&[100; 4], 4, 1, DitherMode::FloydSteinberg);
        assert_eq!(out, [0, 255, 0, 0]);
    }

    #[test]
    fn average_gray_is_kept() {
        for level in [32u8, 100, 128, 200] {
            let pixels = vec![level; 100 * 100];
            for mode in [
                DitherMode::FloydSteinberg,
                DitherMode::JarvisJudiceNinke,
                DitherMode::Stucki,
            ] {
                let out = dither(&pixels, 100, 100, mode);
                let mean = out.iter().map(|p| f64::from(*p)).sum::<f64>() / 10_000.0;
                assert!(
                    (mean - f64::from(level)).abs() < 6.0,
                    "{mode:?} {level} {mean}"
                );
            }
        }
    }

    #[test]
    fn odd_sizes_do_not_panic() {
        for mode in DitherMode::ALL {
            assert!(dither(&[], 0, 0, mode).is_empty());
            assert_eq!(dither(&[7], 1, 1, mode).len(), 1);
            assert!(dither(&[1, 2, 3], 2, 2, mode).is_empty());
            assert!(dither(&[1], usize::MAX, 2, mode).is_empty());
        }
    }
}
