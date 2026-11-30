//! Scene light to film-layer exposure: the spectral half of exposing the film, baked into fotufilm's exposure table.
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: `SpectralRuntime.exposureTable`, `domainExposure`, `sceneLight`, `SpectralLocus`,
//! `anchoredExposure`, `spectralExposure` and `monochromaticExposure` (`SpectralModel.swift`) rewritten in Rust.
//!
//! One part is Milan's own: the reflectance a Rec.2020 colour stands for. fotufilm recovers it from a posterior table
//! fitted to measured reflectance sets (`rec2020-reflectance-prior.coeff`, derived from CC BY 4.0 data), which Milan
//! does not ship. Here it is the smooth, bounded spectrum of the three-coefficient sigmoid family of Jakob and Hanika
//! ("A Low-Dimensional Function Space for Efficient Spectral Upsampling", 2019): `R(l) = s(c0 + c1 t + c2 t^2)` with
//! `s(x) = 1/2 + x / (2 sqrt(1 + x^2))`, solved per colour so that the spectrum under D65 is that colour. Every
//! reflectance it gives is physical (0..1) and smooth; it is not the measured prior, so saturated colours expose the
//! layers somewhat differently from fotufilm (docs/research/FILM_EMULATION.md).
use super::lut::{DIM, Lut3};
use super::spectral::{self, LUMA_2020, N, Spd, V3};
use std::sync::OnceLock;

/// The peak channel a colour's reflectance is evaluated at (`reconstructionAnchor`).
const ANCHOR: f32 = 0.25;

/// The linear map from a reflectance to its linear Rec.2020 colour under D65, white at (1, 1, 1).
fn to_rgb() -> &'static [[f64; N]; 3] {
    static M: OnceLock<[[f64; N]; 3]> = OnceLock::new();
    M.get_or_init(|| {
        let d65 = spectral::d65();
        let y = spectral::luminance(&d65) as f64;
        let mut m = [[0.0f64; N]; 3];
        for (i, col) in (0..N).map(|i| {
            let mut s = [0.0f32; N];
            s[i] = d65[i];
            (i, spectral::rec2020_from_xyz(spectral::xyz(&s)))
        }) {
            for c in 0..3 {
                m[c][i] = col[c] as f64 / y;
            }
        }
        let white: [f64; 3] = std::array::from_fn(|c| m[c].iter().sum());
        for c in 0..3 {
            m[c].iter_mut().for_each(|v| *v /= white[c]);
        }
        m
    })
}

fn sig(x: f64) -> f64 {
    0.5 + x / (2.0 * (1.0 + x * x).sqrt())
}

fn sig_d(x: f64) -> f64 {
    0.5 / (1.0 + x * x).powf(1.5)
}

fn t_of(i: usize) -> f64 {
    (spectral::nm(i) as f64 - 580.0) / 200.0
}

/// The sigmoid spectrum of coefficients `c`.
pub fn spectrum(c: [f32; 3]) -> Spd {
    std::array::from_fn(|i| {
        let t = t_of(i);
        sig(c[0] as f64 + c[1] as f64 * t + c[2] as f64 * t * t) as f32
    })
}

/// Coefficients whose spectrum is `target` (linear Rec.2020) under D65, or the closest one (Levenberg-Marquardt).
pub fn solve(target: V3) -> [f32; 3] {
    let m = to_rgb();
    let mean = ((target[0] + target[1] + target[2]) / 3.0).clamp(0.001, 0.999) as f64;
    let mut c = [(mean - 0.5) / (mean * (1.0 - mean)).sqrt(), 0.0, 0.0];
    let eval = |c: &[f64; 3]| -> ([f64; 3], [[f64; 3]; 3]) {
        let mut r = [0.0f64; 3];
        let mut j = [[0.0f64; 3]; 3];
        for i in 0..N {
            let t = t_of(i);
            let x = c[0] + c[1] * t + c[2] * t * t;
            let (s, ds) = (sig(x), sig_d(x));
            for ((rk, jk), mk) in r.iter_mut().zip(j.iter_mut()).zip(m.iter()) {
                *rk += mk[i] * s;
                jk[0] += mk[i] * ds;
                jk[1] += mk[i] * ds * t;
                jk[2] += mk[i] * ds * t * t;
            }
        }
        for (k, rk) in r.iter_mut().enumerate() {
            *rk -= target[k] as f64;
        }
        (r, j)
    };
    let norm = |r: &[f64; 3]| r.iter().map(|v| v * v).sum::<f64>();
    let (mut r, mut j) = eval(&c);
    let mut lambda = 1e-3;
    for _ in 0..80 {
        let e = norm(&r);
        if e < 1e-14 {
            break;
        }
        // (J^T J + lambda diag) d = -J^T r
        let mut a = [[0.0f64; 3]; 3];
        let mut g = [0.0f64; 3];
        for p in 0..3 {
            for q in 0..3 {
                a[p][q] = (0..3).map(|k| j[k][p] * j[k][q]).sum();
            }
            g[p] = -(0..3).map(|k| j[k][p] * r[k]).sum::<f64>();
        }
        let mut accepted = false;
        for _ in 0..12 {
            let mut aa = a;
            for (p, row) in aa.iter_mut().enumerate() {
                row[p] += lambda * (a[p][p] + 1e-12);
            }
            let Some(d) = solve3(aa, g) else {
                lambda *= 10.0;
                continue;
            };
            let next = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
            let (nr, nj) = eval(&next);
            if norm(&nr) < e {
                (c, r, j) = (next, nr, nj);
                lambda = (lambda * 0.3).max(1e-9);
                accepted = true;
                break;
            }
            lambda *= 10.0;
        }
        if !accepted {
            break;
        }
    }
    c.map(|v| v as f32)
}

fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(a);
    if d.abs() < 1e-300 || !d.is_finite() {
        return None;
    }
    Some(std::array::from_fn(|k| {
        let mut m = a;
        for (row, bv) in m.iter_mut().zip(b) {
            row[k] = bv;
        }
        det(m) / d
    }))
}

/// A colour the reflectance model reads: its spectrum's coefficients at the anchor, and the radiance it was taken out
/// at (0: no light).
#[derive(Clone, Copy, Debug)]
pub struct Anchored {
    c: [f32; 3],
    radiance: f32,
}

fn anchored(rgb: V3) -> Anchored {
    let peak = rgb[0].max(rgb[1]).max(rgb[2]);
    if peak <= 0.0 {
        return Anchored { c: [0.0; 3], radiance: 0.0 };
    }
    let radiance = peak / ANCHOR;
    Anchored { c: solve(rgb.map(|v| v / radiance)), radiance }
}

/// What one cell of the exposure table stands for (`SpectralRuntime.SceneLight`).
#[derive(Clone, Copy, Debug)]
pub enum Cell {
    None,
    Reflectance(Anchored),
    Extrapolated(Anchored, Anchored),
    Locus { face: Anchored, mirror: Anchored, luminance: f32, lower: usize, upper: usize, upper_share: f32, share: f32 },
}

/// The bands of the spectral locus and their chroma about the neutral axis (`SpectralLocus`).
struct Locus {
    bands: Vec<usize>,
    chroma: Vec<[f64; 3]>,
}

impl Locus {
    fn new() -> Locus {
        let bands: Vec<usize> = (0..N).filter(|&i| spectral::y_bar(i) >= 0.01).collect();
        let chroma = bands
            .iter()
            .map(|&b| {
                let mut s = [0.0f32; N];
                s[b] = 1.0;
                let rgb = spectral::rec2020_from_xyz(spectral::xyz(&s));
                let y = spectral::y_bar(b) as f64;
                rgb.map(|v| v as f64 / y - 1.0)
            })
            .collect();
        Locus { bands, chroma }
    }

    fn boundary(&self, dir: [f64; 3]) -> Option<(f64, usize, usize, f64)> {
        let mut best: Option<(f64, usize, usize, f64)> = None;
        let n = self.chroma.len();
        for lower in 0..n {
            let upper = (lower + 1) % n;
            let from = self.chroma[lower];
            let edge = [self.chroma[upper][0] - from[0], self.chroma[upper][1] - from[1]];
            let det = -dir[0] * edge[1] + edge[0] * dir[1];
            if det.abs() <= 1e-18 {
                continue;
            }
            let alpha = (-from[0] * edge[1] + edge[0] * from[1]) / det;
            let beta = (dir[0] * from[1] - dir[1] * from[0]) / det;
            if !(alpha > 0.0 && (-1e-9..=1.0 + 1e-9).contains(&beta)) {
                continue;
            }
            if best.is_none_or(|b| alpha < b.0) {
                best = Some((alpha, self.bands[lower], self.bands[upper], beta.clamp(0.0, 1.0)));
            }
        }
        best
    }
}

const MARGIN: f32 = 1.5 / (DIM - 1) as f32;

/// How a Rec.2020 colour is read (`SpectralRuntime.sceneLight`).
fn cell(rgb: V3, locus: &Locus) -> Cell {
    let peak = rgb[0].max(rgb[1]).max(rgb[2]);
    let binding = rgb[0].min(rgb[1]).min(rgb[2]);
    if binding >= -1e-6 * peak.max(1.0) {
        return Cell::Reflectance(anchored(rgb.map(|v| v.max(0.0))));
    }
    let lum = LUMA_2020[0] * rgb[0] + LUMA_2020[1] * rgb[1] + LUMA_2020[2] * rgb[2];
    if lum <= 0.0 {
        return Cell::None;
    }
    let (mut cube, mut bind_ch, mut peak_ch) = (1.0f32, 0usize, 0usize);
    for c in 0..3 {
        if rgb[c] < 0.0 {
            let reach = lum / (lum - rgb[c]);
            if reach < cube {
                cube = reach;
                bind_ch = c;
            }
        }
        if rgb[c] > rgb[peak_ch] {
            peak_ch = c;
        }
    }
    let face: V3 = std::array::from_fn(|c| (lum + cube * (rgb[c] - lum)).max(0.0));
    let mirrored = |p: V3| -> V3 { std::array::from_fn(|c| (face[c] * 2.0 - p[c]).max(0.0)) };
    if binding >= -MARGIN * peak {
        return Cell::Extrapolated(anchored(face), anchored(mirrored(rgb)));
    }
    let dir = rgb.map(|v| v as f64 / lum as f64 - 1.0);
    let Some((reach, lower, upper, upper_share)) = locus.boundary(dir) else {
        return Cell::Extrapolated(anchored(face), anchored(mirrored(rgb)));
    };
    let depth = lum - rgb[bind_ch];
    let rise = rgb[peak_ch] - lum;
    let start = lum * (1.0 + MARGIN) / (depth - MARGIN * rise);
    let margin_point: V3 = std::array::from_fn(|c| lum + start * (rgb[c] - lum));
    let reach = reach as f32;
    let share = if reach - start > 1e-6 { ((1.0 - start) / (reach - start)).clamp(0.0, 1.0) } else { 1.0 };
    Cell::Locus {
        face: anchored(face),
        mirror: anchored(mirrored(margin_point)),
        luminance: lum,
        lower,
        upper,
        upper_share: upper_share as f32,
        share,
    }
}

/// Every node of the 33^3 exposure domain as the light it stands for; stock-independent, made once (in parallel).
pub fn cells() -> &'static [Cell] {
    static C: OnceLock<Vec<Cell>> = OnceLock::new();
    C.get_or_init(|| {
        let locus = Locus::new();
        let d = DIM;
        let mut v = vec![Cell::None; d * d * d];
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
        let per = (d * d * d).div_ceil(threads);
        std::thread::scope(|s| {
            for (t, chunk) in v.chunks_mut(per).enumerate() {
                let locus = &locus;
                s.spawn(move || {
                    for (k, out) in chunk.iter_mut().enumerate() {
                        let i = t * per + k;
                        let p = [(i % d) as f32, ((i / d) % d) as f32, (i / (d * d)) as f32].map(|v| v / (d - 1) as f32);
                        *out = cell(spectral::mul(&spectral::DOMAIN_TO_REC2020, p), locus);
                    }
                });
            }
        });
        v
    })
}

/// The spectral exposure table of `sensitivity` under `scene`, calibrated against `reference` (`exposureTable`):
/// normalized layer exposure, 1 = metered mid-grey, of every node of the locus-enclosing domain.
pub fn exposure_table(sensitivity: &[Spd; 3], scene: &Spd, reference: &Spd) -> Lut3 {
    let (sy, ry) = (spectral::luminance(scene), spectral::luminance(reference));
    let refs: V3 = std::array::from_fn(|l| (0..N).map(|i| reference[i] / ry * sensitivity[l][i]).sum::<f32>().max(1e-12));
    let w: [Spd; 3] = std::array::from_fn(|l| std::array::from_fn(|i| scene[i] / sy * sensitivity[l][i] / refs[l]));
    let white: f32 = (0..N).map(|i| scene[i] / sy * spectral::y_bar(i)).sum();
    let expose = |a: &Anchored| -> V3 {
        if a.radiance <= 0.0 {
            return [0.0; 3];
        }
        let r = spectrum(a.c);
        std::array::from_fn(|l| a.radiance * (0..N).map(|i| r[i] * w[l][i]).sum::<f32>())
    };
    let extrapolate = |f: V3, m: V3| -> V3 { std::array::from_fn(|c| (f[c] * 2.0 - m[c]).max(0.0)) };
    let cells = cells();
    let d = DIM;
    Lut3::build(d, |p| {
        let s = (d - 1) as f32;
        let (x, y, z) = ((p[0] * s).round() as usize, (p[1] * s).round() as usize, (p[2] * s).round() as usize);
        match &cells[(z * d + y) * d + x] {
            Cell::None => [0.0; 3],
            Cell::Reflectance(a) => expose(a),
            Cell::Extrapolated(f, m) => extrapolate(expose(f), expose(m)),
            Cell::Locus { face, mirror, luminance, lower, upper, upper_share, share } => {
                let edge = extrapolate(expose(face), expose(mirror));
                let target = luminance * white;
                let lp = (1.0 - upper_share) * target / spectral::y_bar(*lower).max(1e-12);
                let up = upper_share * target / spectral::y_bar(*upper).max(1e-12);
                let mono: V3 = std::array::from_fn(|l| (lp * sensitivity[l][*lower] + up * sensitivity[l][*upper]) / refs[l]);
                std::array::from_fn(|c| (1.0 - share) * edge[c] + share * mono[c])
            }
        }
    })
}

/// Where scene Rec.2020 samples the table and the factor the sample is scaled by (`exposure_domain`): `gain` is the
/// exposure as a multiplier.
#[inline]
pub fn domain(rgb: V3, gain: f32) -> (V3, f32) {
    let y = LUMA_2020[0] * rgb[0] + LUMA_2020[1] * rgb[1] + LUMA_2020[2] * rgb[2];
    let d = spectral::mul(&spectral::REC2020_TO_DOMAIN, rgb);
    if y <= 0.0 {
        return ([0.0; 3], 0.0);
    }
    let t = d.map(|v| if v < 0.0 { y / (y - v) } else { 1.0 });
    let s = t[0].min(t[1]).min(t[2]);
    let outside = d.iter().any(|&v| v < 0.0);
    let w = d.map(|v| if outside { y + s * (v - y) } else { v }.max(0.0));
    let scale = w[0].max(w[1]).max(w[2]).max(1e-6);
    (w.map(|v| v / scale), scale * gain / 0.18)
}
