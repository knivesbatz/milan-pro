//! A three-channel 3D lookup table, sampled by tetrahedral interpolation.
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: `SpectralLUT` and `SpectralRuntime.buildLUT` (`SpectralModel.swift`) rewritten in Rust, RGB
//! instead of RGBA nodes, built on scoped threads.
use super::spectral::V3;

/// fotufilm's table size.
pub const DIM: usize = 33;

#[derive(Clone, Debug, PartialEq)]
pub struct Lut3 {
    pub d: usize,
    /// Node (x, y, z) at `(z * d + y) * d + x`.
    pub v: Vec<V3>,
}

impl Lut3 {
    /// `f` at every node, the node's coordinates in 0..=1.
    pub fn build(d: usize, f: impl Fn(V3) -> V3 + Sync) -> Lut3 {
        let mut v = vec![[0.0f32; 3]; d * d * d];
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
        let slab = d * d;
        let per = d.div_ceil(threads);
        std::thread::scope(|s| {
            for (t, chunk) in v.chunks_mut(slab * per).enumerate() {
                let f = &f;
                s.spawn(move || {
                    for (k, node) in chunk.iter_mut().enumerate() {
                        let i = t * slab * per + k;
                        let (x, y, z) = (i % d, (i / d) % d, i / slab);
                        let s = (d - 1) as f32;
                        *node = f([x as f32 / s, y as f32 / s, z as f32 / s]);
                    }
                });
            }
        });
        Lut3 { d, v }
    }

    /// Tetrahedral interpolation at `p` (clamped to the cube; a non-finite coordinate reads 0).
    #[inline]
    pub fn sample(&self, p: V3) -> V3 {
        let d = self.d;
        if !(p[0].is_finite() && p[1].is_finite() && p[2].is_finite()) {
            return [0.0; 3];
        }
        let s = (d - 1) as f32;
        let q = [p[0].clamp(0.0, 1.0) * s, p[1].clamp(0.0, 1.0) * s, p[2].clamp(0.0, 1.0) * s];
        let x0 = (q[0] as usize).min(d - 2);
        let y0 = (q[1] as usize).min(d - 2);
        let z0 = (q[2] as usize).min(d - 2);
        let f = [q[0] - x0 as f32, q[1] - y0 as f32, q[2] - z0 as f32];
        let at = |x: usize, y: usize, z: usize| self.v[(z * d + y) * d + x];
        let c000 = at(x0, y0, z0);
        let c111 = at(x0 + 1, y0 + 1, z0 + 1);
        let lerp = |a: V3, b: V3, c: V3, d: V3, wa: f32, wb: f32, wc: f32| -> V3 {
            std::array::from_fn(|i| a[i] + wa * (b[i] - a[i]) + wb * (c[i] - b[i]) + wc * (d[i] - c[i]))
        };
        if f[0] >= f[1] {
            if f[1] >= f[2] {
                lerp(c000, at(x0 + 1, y0, z0), at(x0 + 1, y0 + 1, z0), c111, f[0], f[1], f[2])
            } else if f[0] >= f[2] {
                lerp(c000, at(x0 + 1, y0, z0), at(x0 + 1, y0, z0 + 1), c111, f[0], f[2], f[1])
            } else {
                lerp(c000, at(x0, y0, z0 + 1), at(x0 + 1, y0, z0 + 1), c111, f[2], f[0], f[1])
            }
        } else if f[0] >= f[2] {
            lerp(c000, at(x0, y0 + 1, z0), at(x0 + 1, y0 + 1, z0), c111, f[1], f[0], f[2])
        } else if f[1] >= f[2] {
            lerp(c000, at(x0, y0 + 1, z0), at(x0, y0 + 1, z0 + 1), c111, f[1], f[2], f[0])
        } else {
            lerp(c000, at(x0, y0, z0 + 1), at(x0, y0 + 1, z0 + 1), c111, f[2], f[1], f[0])
        }
    }
}
