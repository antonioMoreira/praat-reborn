//! Min/max mipmap for drawing waveforms in O(pixel width) at any zoom.

/// Block size of level 0; each next level groups [`FANOUT`] blocks.
pub const BASE: usize = 16;
pub const FANOUT: usize = 4;

#[derive(Debug, Clone)]
struct Level {
    block: usize,
    min: Vec<f32>,
    max: Vec<f32>,
}

/// Peak pyramid for one channel.
#[derive(Debug, Clone)]
pub struct Peaks {
    levels: Vec<Level>,
}

/// One pixel column of the waveform.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Column {
    pub min: f32,
    pub max: f32,
}

impl Peaks {
    pub fn build(samples: &[f32]) -> Self {
        let mut levels = Vec::new();
        if samples.is_empty() {
            return Self { levels };
        }
        let (min, max): (Vec<f32>, Vec<f32>) = samples.chunks(BASE).map(min_max).unzip();
        levels.push(Level { block: BASE, min, max });
        while levels.last().unwrap().min.len() > 1 {
            let prev = levels.last().unwrap();
            let min = prev.min.chunks(FANOUT).map(|c| c.iter().copied().fold(f32::INFINITY, f32::min)).collect();
            let max = prev.max.chunks(FANOUT).map(|c| c.iter().copied().fold(f32::NEG_INFINITY, f32::max)).collect();
            levels.push(Level { block: prev.block * FANOUT, min, max });
        }
        Self { levels }
    }

    /// Fill `out` with one column per pixel, starting at fractional sample `s0`
    /// with `spp` samples per pixel. Columns outside the sound are `NaN`.
    pub fn columns(&self, samples: &[f32], s0: f64, spp: f64, out: &mut [Column]) {
        let n = samples.len();
        // Coarsest level whose block still fits inside one pixel.
        let level = self.levels.iter().rev().find(|l| (l.block as f64) <= spp);
        for (x, col) in out.iter_mut().enumerate() {
            let a = s0 + x as f64 * spp;
            let b = a + spp;
            if b <= 0.0 || a >= n as f64 {
                *col = Column { min: f32::NAN, max: f32::NAN };
                continue;
            }
            let a = a.max(0.0) as usize;
            let b = (b.ceil() as usize).min(n).max(a + 1);
            *col = match level {
                Some(l) => {
                    let ba = a / l.block;
                    let bb = b.div_ceil(l.block).min(l.min.len()).max(ba + 1);
                    let (mn, mx) = (&l.min[ba..bb], &l.max[ba..bb]);
                    Column {
                        min: mn.iter().copied().fold(f32::INFINITY, f32::min),
                        max: mx.iter().copied().fold(f32::NEG_INFINITY, f32::max),
                    }
                }
                None => {
                    let (min, max) = min_max(&samples[a..b]);
                    Column { min, max }
                }
            };
        }
    }

    /// Min and max of samples `[a, b)` using the pyramid (block-accurate at the edges).
    pub fn range_min_max(&self, samples: &[f32], a: usize, b: usize) -> Option<(f32, f32)> {
        let b = b.min(samples.len());
        if a >= b {
            return None;
        }
        let len = b - a;
        // Use a level whose blocks give ~≥256 blocks across the range, else raw.
        let level = self.levels.iter().rev().find(|l| l.block * 256 <= len);
        Some(match level {
            Some(l) => {
                let ba = a / l.block;
                let bb = b.div_ceil(l.block).min(l.min.len());
                (
                    l.min[ba..bb].iter().copied().fold(f32::INFINITY, f32::min),
                    l.max[ba..bb].iter().copied().fold(f32::NEG_INFINITY, f32::max),
                )
            }
            None => min_max(&samples[a..b]),
        })
    }
}

#[inline]
fn min_max(c: &[f32]) -> (f32, f32) {
    c.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saw(n: usize) -> Vec<f32> {
        (0..n).map(|i| ((i % 1000) as f32 / 500.0) - 1.0).collect()
    }

    #[test]
    fn columns_match_brute_force_bounds() {
        let s = saw(200_000);
        let p = Peaks::build(&s);
        for &spp in &[0.5, 3.0, 17.0, 100.0, 1234.5, 50_000.0] {
            let width = 64;
            let mut out = vec![Column::default(); width];
            let s0 = 777.0;
            p.columns(&s, s0, spp, &mut out);
            for (x, c) in out.iter().enumerate() {
                let a = (s0 + x as f64 * spp) as usize;
                if a >= s.len() {
                    assert!(c.min.is_nan());
                    continue;
                }
                let b = ((s0 + (x + 1) as f64 * spp).ceil() as usize).min(s.len()).max(a + 1);
                let (mn, mx) = min_max(&s[a..b]);
                // Pyramid columns may cover slightly more (block-aligned), never less.
                assert!(c.min <= mn && c.max >= mx, "spp={spp} x={x}");
            }
        }
    }

    #[test]
    fn range_min_max_exact_for_small_ranges() {
        let s = saw(10_000);
        let p = Peaks::build(&s);
        assert_eq!(p.range_min_max(&s, 0, 10), Some((-1.0, -1.0 + 9.0 / 500.0)));
        assert_eq!(p.range_min_max(&s, 5, 5), None);
    }
}
