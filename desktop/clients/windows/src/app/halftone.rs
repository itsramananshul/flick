//! The first-run backdrop (brand/DESIGN.md, "Dot waves"): ink dots on a
//! fixed 9 DIP grid over paper. For each cell centre p:
//! uv = p / min(width, height) - (0.025 t, 0);
//! n = |snoise3(uv * 1.8, t * 0.07)| ^ 1.7;
//! radius = min(n * 1.6, 1) * 0.46 * cell, skipped below 0.45 DIP;
//! ink at opacity 0.25 + 0.45 * (radius / (0.46 * cell)).
//! Gustavson 3D simplex noise scaled x32, its permutation shuffled from the
//! fixed seed 0x5EEDF11C with a 64-bit LCG. Never coloured.

use super::{gfx::Canvas, style};

/// 3D simplex noise (Gustavson's formulation), about -1..1.
pub struct Noise {
    perm: [u8; 512],
}

const GRAD: [[f32; 3]; 12] = [
    [1., 1., 0.],
    [-1., 1., 0.],
    [1., -1., 0.],
    [-1., -1., 0.],
    [1., 0., 1.],
    [-1., 0., 1.],
    [1., 0., -1.],
    [-1., 0., -1.],
    [0., 1., 1.],
    [0., -1., 1.],
    [0., 1., -1.],
    [0., -1., -1.],
];

impl Noise {
    /// A fixed shuffle of 0..=255 (the same waves every run): Fisher-Yates
    /// driven by the LCG s = s * 6364136223846793005 + 1442695040888963407.
    pub fn new(seed: u64) -> Self {
        let mut p: [u8; 256] = std::array::from_fn(|i| i as u8);
        let mut s = seed;
        for i in (1..256).rev() {
            s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            p.swap(i, ((s >> 33) % (i as u64 + 1)) as usize);
        }
        Self { perm: std::array::from_fn(|i| p[i & 255]) }
    }

    pub fn get(&self, x: f32, y: f32, z: f32) -> f32 {
        const F3: f32 = 1. / 3.;
        const G3: f32 = 1. / 6.;
        let s = (x + y + z) * F3;
        let (i, j, k) = ((x + s).floor(), (y + s).floor(), (z + s).floor());
        let t = (i + j + k) * G3;
        let (x0, y0, z0) = (x - (i - t), y - (j - t), z - (k - t));
        let (i1, j1, k1, i2, j2, k2) = if x0 >= y0 {
            if y0 >= z0 {
                (1, 0, 0, 1, 1, 0)
            } else if x0 >= z0 {
                (1, 0, 0, 1, 0, 1)
            } else {
                (0, 0, 1, 1, 0, 1)
            }
        } else if y0 < z0 {
            (0, 0, 1, 0, 1, 1)
        } else if x0 < z0 {
            (0, 1, 0, 0, 1, 1)
        } else {
            (0, 1, 0, 1, 1, 0)
        };
        let corners = [
            (x0, y0, z0, 0, 0, 0),
            (x0 - i1 as f32 + G3, y0 - j1 as f32 + G3, z0 - k1 as f32 + G3, i1, j1, k1),
            (x0 - i2 as f32 + 2. * G3, y0 - j2 as f32 + 2. * G3, z0 - k2 as f32 + 2. * G3, i2, j2, k2),
            (x0 - 1. + 3. * G3, y0 - 1. + 3. * G3, z0 - 1. + 3. * G3, 1, 1, 1),
        ];
        let (ii, jj, kk) = ((i as i32 & 255) as usize, (j as i32 & 255) as usize, (k as i32 & 255) as usize);
        let p = &self.perm;
        let mut n = 0.;
        for (cx, cy, cz, a, b, c) in corners {
            let t = 0.6 - cx * cx - cy * cy - cz * cz;
            if t > 0. {
                let h = p[ii + a + p[jj + b + p[kk + c] as usize] as usize] as usize % 12;
                let gr = GRAD[h];
                let t2 = t * t;
                n += t2 * t2 * (gr[0] * cx + gr[1] * cy + gr[2] * cz);
            }
        }
        32. * n
    }
}

/// A dot's radius (DIPs) at (`x`, `y`) DIPs at `time` seconds, on a field
/// whose shorter side is `short` DIPs.
pub fn radius(noise: &Noise, x: f32, y: f32, short: f32, time: f32) -> f32 {
    let u = x / short - style::HALFTONE_DRIFT * time;
    let v = y / short;
    let f = style::HALFTONE_FREQ;
    let n = noise.get(u * f, v * f, time * style::HALFTONE_SPEED).abs().powf(style::HALFTONE_GAMMA);
    let r = (n * 1.6).min(1.) * style::HALFTONE_MAX * style::HALFTONE_CELL;
    if r < style::HALFTONE_MIN_R { 0. } else { r }
}

/// Fill `w` x `h` DIPs with the dots at `time` seconds.
pub fn paint(cv: &Canvas, noise: &Noise, w: f32, h: f32, time: f32) {
    let cell = style::HALFTONE_CELL;
    let short = w.min(h).max(1.);
    let full = style::HALFTONE_MAX * cell;
    let (cols, rows) = ((w / cell).ceil() as i32, (h / cell).ceil() as i32);
    for r in 0..rows {
        for c in 0..cols {
            let (x, y) = (c as f32 * cell + cell / 2., r as f32 * cell + cell / 2.);
            let rad = radius(noise, x, y, short, time);
            if rad > 0. {
                cv.fill_circle(x, y, rad, style::HALFTONE_DOT.alpha(0.25 + 0.45 * (rad / full)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_stays_in_range_varies_and_repeats() {
        let n = Noise::new(style::HALFTONE_SEED);
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..4000 {
            let v = n.get(i as f32 * 0.137, i as f32 * 0.071, i as f32 * 0.013);
            lo = lo.min(v);
            hi = hi.max(v);
        }
        assert!(lo >= -1.01 && hi <= 1.01, "{lo} {hi}");
        assert!(hi - lo > 1., "{lo} {hi}");
        assert_eq!(n.get(1.3, 2.7, 0.4), Noise::new(style::HALFTONE_SEED).get(1.3, 2.7, 0.4));
    }

    #[test]
    fn dots_are_never_bigger_than_their_cell_and_drift_with_time() {
        let n = Noise::new(style::HALFTONE_SEED);
        let mut changed = 0;
        for i in 0..200 {
            let (x, y) = (i as f32 * 9., (i % 13) as f32 * 9.);
            let (a, b) = (radius(&n, x, y, 780., 0.), radius(&n, x, y, 780., 3.));
            assert!(a <= style::HALFTONE_CELL / 2. && b <= style::HALFTONE_CELL / 2.);
            changed += (a != b) as i32;
        }
        assert!(changed > 50);
    }
}
