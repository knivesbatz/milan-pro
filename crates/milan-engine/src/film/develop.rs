//! Developing one frame: the film's spatial and per-pixel stages between scene light and the output table.
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: the develop and print graphs of `FotufilmHalide/Graph/Frame.h` and the stage expressions of
//! `Stages/{Exposure,Curves,Couplers,Development,Halation,Grain,Random,Print}.h`, with the configuration
//! `FilmEngineInvocation` (`FilmEngine.swift`) packs for them, rewritten as plain Rust passes over f32 planes. Left
//! out: the lens stages (diffusion filters, veiling glare, camera preflash), the luminance MTF arm, the regional tone
//! mask (highlights and shadows key on the pixel's own metered stops), Layered Transport, donor capture layers, the
//! forward-compensated coupler model (every stock takes the legacy neutral-anchored warp table), chromatic fringe,
//! grain mottle, the film grain (tile) model and the print's shadow/highlight detail. Grain is drawn from a
//! per-frame normalised Poisson quantile table (fotufilm's preview sampler) rather than its exact Poisson loop.
#![allow(clippy::excessive_precision)] // fotufilm's constants, digit for digit
use super::lut::Lut3;
use super::print::Output;
use super::recon;
use super::spectral::V3;
use super::stock::{Curve, GrainLaw, Stock};
use super::halation;

/// A curve tabulated over log exposure -8..8 (fotufilm's `curve_table`, finer).
#[derive(Clone, Debug)]
pub struct Table {
    v: Vec<f32>,
}

const T_MIN: f32 = -8.0;
const T_MAX: f32 = 8.0;
const T_N: usize = 8192;

impl Table {
    /// The tabulated densities (`T_N` of them over log exposure -8..8), for the GPU's copy (`gpu::film`).
    pub fn values(&self) -> &[f32] {
        &self.v
    }
    pub fn of(c: &Curve) -> Table {
        Table { v: (0..T_N).map(|i| c.density(T_MIN + (T_MAX - T_MIN) * i as f32 / (T_N - 1) as f32)).collect() }
    }
    #[inline]
    pub fn at(&self, x: f32) -> f32 {
        let q = ((x - T_MIN) * ((T_N - 1) as f32 / (T_MAX - T_MIN))).clamp(0.0, (T_N - 1) as f32);
        let i = (q as usize).min(T_N - 2);
        let f = q - i as f32;
        self.v[i] + f * (self.v[i + 1] - self.v[i])
    }
}

/// QDI-Hill inhibitor release (`inhibitor_release`).
#[inline]
pub fn release(a: f32, kappa: f32, gamma: f32) -> f32 {
    let a = a.clamp(0.0, 1.0);
    if gamma == 1.0 && kappa == 1.0 {
        return a;
    }
    let (r, k) = if gamma == 1.0 { (a, 1.0 - a) } else { (a.powf(gamma), (1.0 - a).powf(gamma)) };
    r / (r + kappa * k).max(1e-8)
}

pub const WARP_N: usize = 128;
const WARP_MIN: f32 = -4.0;
const WARP_MAX: f32 = 4.0;

/// The neutral anchor of the legacy coupler model (`FilmEngineInvocation.couplerWarp`): per record, the inhibition a
/// neutral subject releases, as a function of the inhibited log exposure.
pub fn coupler_warp(curves: &[Curve; 3], k: &[[f32; 3]; 3], scale: f32, kappa: [f32; 3], gamma: [f32; 3]) -> Vec<f32> {
    if scale <= 0.0 || k.iter().all(|r| r.iter().all(|&v| v == 0.0)) {
        return vec![0.0; 3 * WARP_N];
    }
    let solve_n = 4 * WARP_N;
    let lo = WARP_MIN - 1.0;
    let step = (WARP_MAX + 1.0 - lo) / (solve_n - 1) as f32;
    let act: Vec<Vec<f32>> = (0..3)
        .map(|l| {
            let c = &curves[l];
            let range = c.range();
            (0..solve_n)
                .map(|i| if range > 0.0 { release((c.density(lo + i as f32 * step) - c.d_min) / range, kappa[l], gamma[l]) } else { 0.0 })
                .collect()
        })
        .collect();
    let mut table = vec![0.0f32; 3 * WARP_N];
    for ch in 0..3 {
        let mut u = vec![0.0f32; solve_n];
        let mut off = vec![0.0f32; solve_n];
        for i in 0..solve_n {
            let released: f32 = (0..3).map(|d| k[ch][d] * act[d][i]).sum();
            off[i] = scale * released;
            u[i] = lo + i as f32 * step - off[i];
        }
        for i in 1..solve_n {
            if u[i] <= u[i - 1] {
                u[i] = u[i - 1] + 1e-6;
            }
        }
        let mut cur = 0;
        for s in 0..WARP_N {
            let target = WARP_MIN + (WARP_MAX - WARP_MIN) * s as f32 / (WARP_N - 1) as f32;
            while cur + 2 < solve_n && u[cur + 1] < target {
                cur += 1;
            }
            let span = u[cur + 1] - u[cur];
            let t = if span > 0.0 { ((target - u[cur]) / span).clamp(0.0, 1.0) } else { 0.0 };
            table[ch * WARP_N + s] = off[cur] + t * (off[cur + 1] - off[cur]);
        }
    }
    table
}

/// The warp at `u` (`coupler_warp`: linear for the linear release law, monotone cubic otherwise).
#[inline]
pub fn warp_at(w: &[f32], ch: usize, u: f32, cubic: bool) -> f32 {
    let q = ((u - WARP_MIN) * ((WARP_N - 1) as f32 / (WARP_MAX - WARP_MIN))).clamp(0.0, (WARP_N - 1) as f32);
    let i = (q as usize).min(WARP_N - 2);
    let f = q - i as f32;
    let b = ch * WARP_N;
    let (lo, hi) = (w[b + i], w[b + i + 1]);
    if !cubic {
        return lo + f * (hi - lo);
    }
    let prev = w[b + i.saturating_sub(1)];
    let next = w[b + (i + 2).min(WARP_N - 1)];
    let delta = (hi - lo).max(0.0);
    let ls = (0.5 * (hi - prev)).clamp(0.0, 3.0 * delta);
    let hs = (0.5 * (next - lo)).clamp(0.0, 3.0 * delta);
    let (f2, f3) = (f * f, f * f * f);
    (2.0 * f3 - 3.0 * f2 + 1.0) * lo + (f3 - 2.0 * f2 + f) * ls + (-2.0 * f3 + 3.0 * f2) * hi + (f3 - f2) * hs
}

/// Everything about a stock and its settings that does not change with the frame.
pub struct Develop {
    pub stock: Stock,
    pub curves: [Table; 3],
    pub d_min: V3,
    pub range: V3,
    pub coupler_k: [[f32; 3]; 3],
    pub coupler_scale: f32,
    pub warp: Vec<f32>,
    pub warp_cubic: bool,
    pub adjacency: f32,
    pub halation: halation::Kernel,
    pub halation_on: bool,
}

/// `FilmEngineInvocation.effectiveCouplerScale`: overdrive past 1 saturates.
pub fn effective_coupler_scale(s: f32) -> f32 {
    let n = s.max(0.0);
    if n <= 1.0 { n } else { 1.0 + (n - 1.0) / n }
}

impl Develop {
    pub fn new(stock: Stock, couplers: f32, halation_scale: f32, halo_colour: f32, base: &halation::Base) -> Develop {
        let curves = [Table::of(&stock.curves[0]), Table::of(&stock.curves[1]), Table::of(&stock.curves[2])];
        let d_min: V3 = std::array::from_fn(|l| stock.curves[l].d_min);
        let range: V3 = std::array::from_fn(|l| stock.curves[l].range().max(1e-6));
        let scale = effective_coupler_scale(couplers * stock.coupler_scale);
        let active = scale > 0.0 && stock.inhibition.iter().any(|r| r.iter().any(|&v| v != 0.0));
        let warp = coupler_warp(&stock.curves, &stock.inhibition, if active { scale } else { 0.0 }, stock.release_kappa, stock.release_gamma);
        let warp_cubic = stock.release_gamma.iter().chain(&stock.release_kappa).any(|&v| v != 1.0);
        let mut returned = stock.halation_strength.map(|s| s.max(0.0) * halation_scale * stock.halation_look);
        if halo_colour > 0.0 {
            let top = returned.iter().cloned().fold(0.0f32, f32::max);
            let t = halo_colour.min(1.0);
            returned = returned.map(|r| r + t * (top - r));
        }
        let kernel = halation::kernel(returned, base, stock.halation_haze_mm, stock.halation_matrix);
        let halation_on = kernel.mix.iter().any(|&m| m > 0.0);
        Develop {
            adjacency: stock.adjacency_strength * effective_coupler_scale(couplers),
            curves,
            d_min,
            range,
            coupler_k: stock.inhibition,
            coupler_scale: if active { scale } else { 0.0 },
            warp,
            warp_cubic,
            halation: kernel,
            halation_on,
            stock,
        }
    }
}

/// The per-frame settings the develop reads.
pub struct Frame<'a> {
    pub w: usize,
    pub h: usize,
    /// Pixels per millimetre of film.
    pub px_mm: f32,
    pub gain: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub grain: f32,
    pub grain_size: f32,
    pub seed: u32,
    pub exposure: &'a Lut3,
    pub out: &'a Output,
    /// The print stage's per-record exposure shift (log10), with the printer exposure.
    pub print_shift: V3,
    /// The enlarger's blur, mm on the film (0: nothing images the film).
    pub enlarger_mm: f32,
    pub threads: usize,
}

/// Rows of every plane in `planes` processed in parallel: `f(y, rows)` gets row `y` of each. The thread count follows
/// the work (about 48k values a thread), so small decimated planes do not pay for threads they cannot use.
pub fn par_rows_n(planes: &mut [Vec<f32>], w: usize, h: usize, k: usize, f: impl Fn(usize, &mut [&mut [f32]]) + Sync) {
    if w == 0 || h == 0 || planes.is_empty() {
        return;
    }
    let k = k.clamp(1, (w * h * planes.len()).div_ceil(49_152).max(1));
    let per = h.div_ceil(k).max(1) * w;
    let mut chunks: Vec<Vec<&mut [f32]>> = Vec::new();
    let mut rest: Vec<&mut [f32]> = planes.iter_mut().map(|p| p.as_mut_slice()).collect();
    while rest.first().is_some_and(|r| !r.is_empty()) {
        let mut head = Vec::with_capacity(rest.len());
        for r in rest.iter_mut() {
            let t = std::mem::take(r);
            let (a, b) = t.split_at_mut(per.min(t.len()));
            head.push(a);
            *r = b;
        }
        chunks.push(head);
    }
    let f = &f;
    let run = |i: usize, mut c: Vec<&mut [f32]>| {
        let rows = c[0].len() / w;
        for j in 0..rows {
            let mut r: Vec<&mut [f32]> = c.iter_mut().map(|s| &mut s[j * w..(j + 1) * w]).collect();
            f(i * (per / w) + j, &mut r);
        }
    };
    let run = &run;
    super::pool::run(chunks.into_iter().enumerate().map(|(i, c)| Box::new(move || run(i, c)) as Box<dyn FnOnce() + Send + '_>).collect());
}

/// `par_rows_n` over a fixed set of planes, the rows handed over as an array.
pub fn par_planes<const P: usize>(planes: &mut [Vec<f32>; P], w: usize, h: usize, k: usize, f: impl Fn(usize, [&mut [f32]; P]) + Sync) {
    par_rows_n(planes, w, h, k, |y, rows| {
        let mut it = rows.iter_mut().map(|r| &mut **r);
        f(y, std::array::from_fn(|_| it.next().expect("one row per plane")));
    });
}

// ---- planes kept between frames ----

/// Buffers a frame has finished with, kept for the next (`take`, `give`). A 1080p frame of the film works through some
/// forty planes of 8 MB, and a fresh one costs its page faults, which Windows serves one at a time however many threads
/// write: they were about half of a frame's time on 16 threads before the planes were kept.
pub(crate) struct Kept<T>(std::sync::Mutex<Vec<Vec<T>>>);

/// At most this many bytes kept in each.
const KEPT_BYTES: usize = 256 << 20;

impl<T: Clone + Default> Kept<T> {
    pub(crate) const fn new() -> Self {
        Kept(std::sync::Mutex::new(Vec::new()))
    }

    /// `n` values whose contents are unspecified (a kept buffer's): the caller writes every one.
    pub(crate) fn take(&self, n: usize) -> Vec<T> {
        let kept = self.0.lock().ok().and_then(|mut p| p.iter().position(|v| v.len() == n).map(|i| p.swap_remove(i)));
        kept.unwrap_or_else(|| vec![T::default(); n])
    }

    /// Buffers back for later frames (the oldest dropped past `KEPT_BYTES`).
    pub(crate) fn give(&self, bufs: impl IntoIterator<Item = Vec<T>>) {
        let Ok(mut p) = self.0.lock() else { return };
        p.extend(bufs.into_iter().filter(|v| !v.is_empty()));
        let size = std::mem::size_of::<T>().max(1);
        let mut total: usize = p.iter().map(|v| v.len() * size).sum();
        while total > KEPT_BYTES && !p.is_empty() {
            total -= p.remove(0).len() * size;
        }
    }
}

/// The develop's planes.
pub(crate) static PLANES: Kept<f32> = Kept::new();

fn plane(n: usize) -> Vec<f32> {
    PLANES.take(n)
}

fn recycle(planes: impl IntoIterator<Item = Vec<f32>>) {
    PLANES.give(planes)
}

/// The three planes of a blur's result.
fn three(v: Vec<Vec<f32>>) -> [Vec<f32>; 3] {
    let mut it = v.into_iter();
    std::array::from_fn(|_| it.next().unwrap_or_default())
}

/// The Gaussian's taps for `sigma`, or None where it is the identity to float precision (no radius, or an outer tap
/// under a millionth of the centre: fotufilm's floor sigma of 0.151 px lays such a kernel).
pub(crate) fn taps(sigma: f32) -> Option<Vec<f32>> {
    let r = radius(sigma);
    let t: Vec<f32> = (0..=r).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect();
    (r > 0 && t[1] >= 1e-6).then_some(t)
}

/// Whether a blur of `sigma` changes anything.
pub fn blurs(sigma: f32) -> bool {
    sigma > 0.15 && taps(sigma).is_some()
}

/// fotufilm's Gaussian truncation radius for `sigma` (`gaussianRadius`).
pub fn radius(sigma: f32) -> usize {
    if sigma <= 0.15 {
        return 0;
    }
    let var = 2.0 * sigma * sigma;
    let limit = (4.0 * sigma).ceil() as usize + 1;
    let tail: Vec<f32> = (1..=limit).map(|i| (-((i * i) as f32) / var).exp()).collect();
    let total = 1.0 + 2.0 * tail.iter().sum::<f32>();
    let mut dropped = 0.0;
    for r in (1..=limit).rev() {
        dropped += 2.0 * tail[r - 1];
        if dropped > 0.0027 * total {
            return r;
        }
    }
    1
}

/// Separable, edge-renormalised Gaussians (`fotufilm::cpu::gaussian`), one sigma per plane, all planes in two passes.
fn gauss_planes(src: &[&[f32]], sigmas: &[f32], w: usize, h: usize, k: usize) -> Vec<Vec<f32>> {
    let taps: Vec<Option<Vec<f32>>> = sigmas.iter().map(|&s| taps(s)).collect();
    let weight_at = |t: &[f32], x: usize, n: usize| -> f32 {
        t.iter().enumerate().map(|(i, v)| if i == 0 { *v } else { v * ((x + i < n) as u8 + (x >= i) as u8) as f32 }).sum()
    };
    let mut tmp: Vec<Vec<f32>> = src.iter().map(|_| plane(w * h)).collect();
    par_rows_n(&mut tmp, w, h, k, |y, rows| {
        for ((row, s), t) in rows.iter_mut().zip(src).zip(&taps) {
            let s = &s[y * w..(y + 1) * w];
            let Some(t) = t else {
                row.copy_from_slice(s);
                continue;
            };
            let r = t.len() - 1;
            let total = 1.0 / (t[0] + 2.0 * t[1..].iter().sum::<f32>());
            for (x, v) in row.iter_mut().enumerate() {
                let mut acc = t[0] * s[x];
                if x >= r && x + r < w {
                    for (i, ti) in t.iter().enumerate().skip(1) {
                        acc += ti * (s[x + i] + s[x - i]);
                    }
                    *v = acc * total;
                } else {
                    for (i, ti) in t.iter().enumerate().skip(1) {
                        if x + i < w {
                            acc += ti * s[x + i];
                        }
                        if x >= i {
                            acc += ti * s[x - i];
                        }
                    }
                    *v = acc / weight_at(t, x, w).max(1e-12);
                }
            }
        }
    });
    let mut out: Vec<Vec<f32>> = src.iter().map(|_| plane(w * h)).collect();
    par_rows_n(&mut out, w, h, k, |y, rows| {
        for ((row, s), t) in rows.iter_mut().zip(&tmp).zip(&taps) {
            let Some(t) = t else {
                row.copy_from_slice(&s[y * w..(y + 1) * w]);
                continue;
            };
            let inv = 1.0 / weight_at(t, y, h).max(1e-12);
            row.iter_mut().zip(&s[y * w..(y + 1) * w]).for_each(|(v, a)| *v = t[0] * a);
            for (i, ti) in t.iter().enumerate().skip(1) {
                if y + i < h {
                    row.iter_mut().zip(&s[(y + i) * w..(y + i + 1) * w]).for_each(|(v, a)| *v += ti * a);
                }
                if y >= i {
                    row.iter_mut().zip(&s[(y - i) * w..(y - i + 1) * w]).for_each(|(v, a)| *v += ti * a);
                }
            }
            row.iter_mut().for_each(|v| *v *= inv);
        }
    });
    recycle(tmp);
    out
}

/// The decimation fotufilm blurs a wide Gaussian on: the largest power of two keeping its sigma at a sample or more
/// (`gaussian_grid_stride`).
pub(crate) fn stride_for(sigma: f32, w: usize, h: usize) -> usize {
    let mut s = 1usize;
    while sigma / (s * 2) as f32 >= 1.0 && s < 64 && (w / (s * 2)).min(h / (s * 2)) >= 4 {
        s *= 2;
    }
    s
}

/// `accs[i] += weights[i] * blur(src[i], sigma)` for every plane: fotufilm's `gaussian` for a narrow kernel and its
/// decimated grid for a wide one (box down by the stride, the Gaussian there, bilinear back up).
pub fn blur_add_planes(src: &[&[f32]], sigma: f32, weights: &[f32], accs: &mut [Vec<f32>], w: usize, h: usize, k: usize) {
    blur_into(src, sigma, weights, accs, w, h, k, false)
}

/// `blur_add_planes`, or with `set` the blur times the weight written over `accs` (as added to zeros: `accs` need not
/// be cleared first).
#[allow(clippy::too_many_arguments)]
fn blur_into(src: &[&[f32]], sigma: f32, weights: &[f32], accs: &mut [Vec<f32>], w: usize, h: usize, k: usize, set: bool) {
    if w == 0 || h == 0 || src.is_empty() {
        return;
    }
    let stride = stride_for(sigma, w, h);
    if !blurs(sigma) || stride == 1 {
        let blurred: Vec<Vec<f32>> = if blurs(sigma) { gauss_planes(src, &vec![sigma; src.len()], w, h, k) } else { Vec::new() };
        par_rows_n(accs, w, h, k, |y, rows| {
            for (i, row) in rows.iter_mut().enumerate() {
                let s = if blurred.is_empty() { &src[i][y * w..(y + 1) * w] } else { &blurred[i][y * w..(y + 1) * w] };
                if set {
                    row.iter_mut().zip(s).for_each(|(a, v)| *a = weights[i] * v);
                } else {
                    row.iter_mut().zip(s).for_each(|(a, v)| *a += weights[i] * v);
                }
            }
        });
        recycle(blurred);
        return;
    }
    let (dw, dh) = (w.div_ceil(stride), h.div_ceil(stride));
    let mut down: Vec<Vec<f32>> = src.iter().map(|_| plane(dw * dh)).collect();
    par_rows_n(&mut down, dw, dh, k, |dy, rows| {
        let ys = dy * stride..((dy + 1) * stride).min(h);
        for (row, s) in rows.iter_mut().zip(src) {
            for (dx, v) in row.iter_mut().enumerate() {
                let xs = dx * stride..((dx + 1) * stride).min(w);
                let mut sum = 0.0f32;
                for y in ys.clone() {
                    sum += s[y * w + xs.start..y * w + xs.end].iter().sum::<f32>();
                }
                *v = sum / (ys.len() * xs.len()).max(1) as f32;
            }
        }
    });
    let ds = (sigma * sigma / (stride * stride) as f32 - 0.25).max(0.0625).sqrt();
    let refs: Vec<&[f32]> = down.iter().map(|d| d.as_slice()).collect();
    let g = gauss_planes(&refs, &vec![ds; refs.len()], dw, dh, k);
    recycle(down);
    let inv = 1.0 / stride as f32;
    let xs: Vec<(usize, usize, f32)> = (0..w)
        .map(|x| {
            let gx = ((x as f32 + 0.5) * inv - 0.5).clamp(0.0, (dw - 1) as f32);
            let x0 = (gx as usize).min(dw.saturating_sub(2));
            (x0, (x0 + 1).min(dw - 1), gx - x0 as f32)
        })
        .collect();
    par_rows_n(accs, w, h, k, |y, rows| {
        let gy = ((y as f32 + 0.5) * inv - 0.5).clamp(0.0, (dh - 1) as f32);
        let y0 = (gy as usize).min(dh.saturating_sub(2));
        let y1 = (y0 + 1).min(dh - 1);
        let fy = gy - y0 as f32;
        for (i, row) in rows.iter_mut().enumerate() {
            let (r0, r1) = (&g[i][y0 * dw..(y0 + 1) * dw], &g[i][y1 * dw..(y1 + 1) * dw]);
            let wt = weights[i];
            for (v, &(x0, x1, fx)) in row.iter_mut().zip(&xs) {
                let a = r0[x0] + fx * (r0[x1] - r0[x0]);
                let b = r1[x0] + fx * (r1[x1] - r1[x0]);
                if set {
                    *v = wt * (a + fy * (b - a));
                } else {
                    *v += wt * (a + fy * (b - a));
                }
            }
        }
    });
    recycle(g);
}

/// Each plane blurred by `sigma`.
pub fn blur_planes(src: &[&[f32]], sigma: f32, w: usize, h: usize, k: usize) -> Vec<Vec<f32>> {
    let mut out: Vec<Vec<f32>> = src.iter().map(|_| plane(w * h)).collect();
    blur_into(src, sigma, &vec![1.0; src.len()], &mut out, w, h, k, true);
    out
}

/// One plane blurred by `sigma`.
pub fn blur(src: &[f32], w: usize, h: usize, sigma: f32, k: usize) -> Vec<f32> {
    blur_planes(&[src], sigma, w, h, k).pop().unwrap_or_default()
}

// ---- random draws (`Stages/Random.h`) ----

#[inline]
pub fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

#[inline]
pub fn pixel_hash(x: u32, y: u32, seed: u32, layer: u32) -> u32 {
    pcg(x ^ pcg(y ^ pcg(seed ^ layer.wrapping_mul(0x9E37_79B9))))
}

/// A centred, unit-variance 1024-quantile table of Poisson(`lambda`), or of the normal law at 16 and above (fotufilm's
/// `poisson_inverse_cdf` / `normal_inverse_cdf`, normalised by the moments the table carries).
pub fn quantiles(lambda: f32, normal: bool) -> Vec<f32> {
    const Q: usize = 1024;
    let raw: Vec<f64> = if normal || lambda >= 16.0 {
        (0..Q).map(|i| inv_norm((i as f64 + 0.5) / Q as f64)).collect()
    } else {
        let l = lambda.max(1e-4) as f64;
        let mut out = Vec::with_capacity(Q);
        let (mut k, mut p, mut cdf) = (0u32, (-l).exp(), (-l).exp());
        for i in 0..Q {
            let u = (i as f64 + 0.5) / Q as f64;
            while cdf < u && k < 1000 {
                k += 1;
                p *= l / k as f64;
                cdf += p;
            }
            out.push(k as f64);
        }
        out
    };
    let mean = raw.iter().sum::<f64>() / Q as f64;
    let var = raw.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / Q as f64;
    let sd = var.sqrt().max(1e-9);
    raw.iter().map(|v| ((v - mean) / sd) as f32).collect()
}

/// The standard normal quantile (Acklam's rational approximation, |error| < 1.2e-9).
fn inv_norm(p: f64) -> f64 {
    const A: [f64; 6] =
        [-3.969683028665376e1, 2.209460984245205e2, -2.759285104469687e2, 1.383577518672690e2, -3.066479806614716e1, 2.506628277459239];
    const B: [f64; 5] = [-5.447609879822406e1, 1.615858368580409e2, -1.556989798598866e2, 6.680131188771972e1, -1.328068155288572e1];
    const C: [f64; 6] = [-7.784894002430293e-3, -3.223964580411365e-1, -2.400758277161838, -2.549732539343734, 4.374664141464968, 2.938163982698783];
    const D: [f64; 4] = [7.784695709041462e-3, 3.224671290700398e-1, 2.445134137142996, 3.754408661907416];
    let lo = 0.02425;
    if p < lo {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5]) / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p > 1.0 - lo {
        -inv_norm(1.0 - p)
    } else {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    }
}

// ---- grain geometry (`FilmEngineInvocation`) ----

fn lattice_cov(t: f32, sigma: f32) -> f64 {
    let pos = t as f64;
    let s = (2.0 * sigma as f64 * sigma as f64).max(1e-8).sqrt();
    let phi = |x: f64| (-0.5 * x * x).exp() / (2.0 * std::f64::consts::PI).sqrt();
    let cdf = |x: f64| 0.5 * (2.0 - halation::erfc(x / std::f64::consts::SQRT_2));
    let z = |x: f64| (x - pos) / s;
    (1.0 + pos) * (cdf(z(0.0)) - cdf(z(-1.0))) + (1.0 - pos) * (cdf(z(1.0)) - cdf(z(0.0))) + s * (phi(z(-1.0)) - 2.0 * phi(z(0.0)) + phi(z(1.0)))
}

fn sampled_corr(sigma: f32) -> f32 {
    let r = radius(sigma);
    if r == 0 || sigma <= 0.0 {
        return 0.0;
    }
    let taps: Vec<f64> = (-(r as i64)..=r as i64).map(|i| (-((i * i) as f64) / (2.0 * sigma as f64 * sigma as f64)).exp()).collect();
    let zero: f64 = taps.iter().map(|t| t * t).sum();
    let one: f64 = taps.windows(2).map(|p| p[0] * p[1]).sum();
    if zero > 0.0 { (one / zero) as f32 } else { 0.0 }
}

pub(crate) const SIGMA_FLOOR: f32 = 0.151;

fn solved_sigma(target: f32) -> f32 {
    if target <= 0.0 {
        return SIGMA_FLOOR;
    }
    let mut hi = 1.0f32;
    while sampled_corr(hi) < target && hi < 64.0 {
        hi *= 2.0;
    }
    let mut lo = SIGMA_FLOOR;
    if sampled_corr(lo) >= target {
        return lo;
    }
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if sampled_corr(mid) < target { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi)
}

fn fold_mixture(read: impl Fn(f32) -> f64, fold: f32, keep: f32) -> f64 {
    let k = keep.clamp(0.0, 1.0) as f64;
    k * k * read(0.0) + 2.0 * k * (1.0 - k) * read(fold) + (1.0 - k) * (1.0 - k) * read(fold * std::f32::consts::SQRT_2)
}

/// The lattice sigma that carries a clump of `clump` px through a fold (`discreteGrainSigma`).
pub fn grain_sigma(clump: f32, fold: f32, keep: f32) -> f32 {
    let read = |t: f32, f: f32| lattice_cov(t, (clump * clump + f * f / 2.0).sqrt());
    let r0 = fold_mixture(|f| read(0.0, f), fold, keep);
    let r1 = fold_mixture(|f| read(1.0, f), fold, keep);
    solved_sigma(if r0 > 0.0 { (r1 / r0) as f32 } else { 0.0 })
}

fn sampled_variance(sigma: f32) -> f32 {
    let r = radius(sigma);
    if r == 0 {
        return 0.0;
    }
    let (mut total, mut moment) = (0.0f32, 0.0f32);
    for o in -(r as i64)..=r as i64 {
        let w = (-((o * o) as f32) / (2.0 * sigma * sigma)).exp();
        total += w;
        moment += w * (o * o) as f32;
    }
    moment / total
}

/// Exponentially scaled modified Bessel functions I0 and I1 (Numerical Recipes' polynomials).
fn bessel_i0e_i1e(x: f32) -> (f32, f32) {
    let ax = x.abs() as f64;
    if ax < 3.75 {
        let y = (ax / 3.75).powi(2);
        let i0 = 1.0 + y * (3.5156229 + y * (3.0899424 + y * (1.2067492 + y * (0.2659732 + y * (0.360768e-1 + y * 0.45813e-2)))));
        let i1 = ax * (0.5 + y * (0.87890594 + y * (0.51498869 + y * (0.15084934 + y * (0.2658733e-1 + y * (0.301532e-2 + y * 0.32411e-3))))));
        let e = (-ax).exp();
        ((i0 * e) as f32, (i1 * e) as f32)
    } else {
        let y = 3.75 / ax;
        let i0 = (0.39894228
            + y * (0.1328592e-1
                + y * (0.225319e-2
                    + y * (-0.157565e-2 + y * (0.916281e-2 + y * (-0.2057706e-1 + y * (0.2635537e-1 + y * (-0.1647633e-1 + y * 0.392377e-2))))))))
            / ax.sqrt();
        let i1 = (0.39894228
            + y * (-0.3988024e-1
                + y * (-0.362018e-2
                    + y * (0.163801e-2 + y * (-0.1031555e-1 + y * (0.2282967e-1 + y * (-0.2895312e-1 + y * (0.1787654e-1 - y * 0.420059e-2))))))))
            / ax.sqrt();
        (i0 as f32, i1 as f32)
    }
}

const APERTURE_MM: f32 = 0.024;

/// The share of a Gaussian clump field's granularity a 48 um aperture keeps (`granularityApertureResponse`).
pub fn aperture_response(sigma_mm: f32) -> f32 {
    if sigma_mm <= 0.0 {
        return 1.0;
    }
    let z = APERTURE_MM * APERTURE_MM / (2.0 * sigma_mm * sigma_mm);
    let (i0, i1) = bessel_i0e_i1e(z);
    (1.0 - (i0 + i1)).max(1e-4).sqrt()
}

/// Stage timings for the benchmark test (test builds only).
#[cfg(test)]
pub static PROFILE: std::sync::Mutex<Vec<(&'static str, f64)>> = std::sync::Mutex::new(Vec::new());

struct Marks(std::time::Instant);

impl Marks {
    #[inline]
    fn mark(&mut self, _stage: &'static str) {
        #[cfg(test)]
        if let Ok(mut p) = PROFILE.lock() {
            p.push((_stage, self.0.elapsed().as_secs_f64() * 1000.0));
        }
        self.0 = std::time::Instant::now();
    }
}

/// The frame: `input` (linear Rec.2020 scene light) developed and printed, as three planes of linear Display P3 (or
/// Cineon code values).
pub fn run(dev: &Develop, fr: &Frame, input: &[V3]) -> [Vec<f32>; 3] {
    let (w, h, k) = (fr.w, fr.h, fr.threads.max(1));
    let n = w * h;
    let st = &dev.stock;
    let mut m = Marks(std::time::Instant::now());
    // 1. Creative scene controls, then the spectral exposure table.
    let mut e: [Vec<f32>; 3] = std::array::from_fn(|_| plane(n));
    par_planes(&mut e, w, h, k, |y, [r, g, b]| {
        for x in 0..w {
            let s = creative(input[y * w + x], fr);
            let (p, scale) = recon::domain(s, fr.gain);
            let v = fr.exposure.sample(p);
            r[x] = (v[0] * scale).max(0.0);
            g[x] = (v[1] * scale).max(0.0);
            b[x] = (v[2] * scale).max(0.0);
        }
    });
    m.mark("exposure");
    // 2. Emulsion MTF (the primary scale), then halation.
    let mtf: Vec<f32> = st.emulsion_diffusion_mm.iter().map(|s| s * fr.px_mm).collect();
    if mtf.iter().any(|&s| blurs(s)) {
        let b = three(gauss_planes(&[&e[0], &e[1], &e[2]], &mtf, w, h, k));
        recycle(std::mem::replace(&mut e, b));
    }
    m.mark("mtf");
    if dev.halation_on {
        let hk = &dev.halation;
        let mx = hk.matrix;
        // Each source record's scattered light, where some receiver takes it back.
        let needed: Vec<usize> = (0..3).filter(|&c| (0..3).any(|r| mx[r][c] != 0.0)).collect();
        let mut acc: Vec<Vec<f32>> = needed.iter().map(|_| plane(n)).collect();
        par_rows_n(&mut acc, w, h, k, |_, rows| rows.iter_mut().for_each(|r| r.fill(0.0)));
        for (s, sigma) in hk.sigma_mm.iter().enumerate() {
            let src: Vec<&[f32]> = needed.iter().map(|&c| e[c].as_slice()).collect();
            let wts: Vec<f32> = needed.iter().map(|&c| hk.weights[c][s]).collect();
            if wts.iter().any(|&v| v > 0.0) {
                blur_add_planes(&src, sigma * fr.px_mm, &wts, &mut acc, w, h, k);
            }
        }
        let mut scattered: Vec<Option<Vec<f32>>> = vec![None, None, None];
        for (c, a) in needed.into_iter().zip(acc) {
            scattered[c] = Some(a);
        }
        par_planes(&mut e, w, h, k, |y, [r, g, b]| {
            let o = y * w;
            for x in 0..w {
                let direct = [r[x], g[x], b[x]];
                let mut add = [0.0f32; 3];
                for (c, s) in scattered.iter().enumerate() {
                    if let Some(s) = s {
                        let ret = s[o + x] - direct[c];
                        for (a, row) in add.iter_mut().zip(&mx) {
                            *a += row[c] * ret;
                        }
                    }
                }
                (r[x], g[x], b[x]) = (direct[0] + add[0], direct[1] + add[1], direct[2] + add[2]);
            }
        });
        recycle(scattered.into_iter().flatten());
    }
    m.mark("halation");
    // 3. Log exposure; the couplers' release and the adjacency effect read the records' activation.
    let couplers = dev.coupler_scale > 0.0;
    let adj_sigma = st.adjacency_radius_mm * fr.px_mm;
    let adjacency = dev.adjacency > 0.0 && blurs(adj_sigma);
    let mut rel: Option<[Vec<f32>; 3]> = None;
    let mut logged = false;
    let mut resid: Option<[Vec<f32>; 3]> = None;
    if couplers || adjacency {
        let [e0, e1, e2] = std::mem::take(&mut e);
        let z = || plane(n);
        let mut planes: [Vec<f32>; 9] = [e0, e1, e2, z(), z(), z(), z(), z(), z()];
        par_planes(&mut planes, w, h, k, |_, [l0, l1, l2, a0, a1, a2, r0, r1, r2]| {
            for (l, ((lg, a), r)) in [l0, l1, l2].into_iter().zip([a0, a1, a2]).zip([r0, r1, r2]).enumerate() {
                let (t, lo, inv, kap, gam) = (&dev.curves[l], dev.d_min[l], 1.0 / dev.range[l], st.release_kappa[l], st.release_gamma[l]);
                for x in 0..w {
                    lg[x] = lg[x].max(1e-6).log10();
                    a[x] = (t.at(lg[x]) - lo) * inv;
                    r[x] = release(a[x], kap, gam);
                }
            }
        });
        let [e0, e1, e2, a0, a1, a2, r0, r1, r2] = planes;
        e = [e0, e1, e2];
        logged = true;
        let cs = st.coupler_diffusion_mm * fr.px_mm;
        if couplers && blurs(cs) {
            let b = three(blur_planes(&[&r0, &r1, &r2], cs, w, h, k));
            recycle([r0, r1, r2]);
            rel = Some(b);
        } else if couplers {
            rel = Some([r0, r1, r2]);
        } else {
            recycle([r0, r1, r2]);
        }
        if adjacency {
            let b = blur_planes(&[&a0, &a1, &a2], adj_sigma, w, h, k);
            let mut act = [a0, a1, a2];
            for (a, b) in act.iter_mut().zip(&b) {
                a.iter_mut().zip(b).for_each(|(a, b)| *a -= b);
            }
            recycle(b);
            resid = Some(act);
        } else {
            recycle([a0, a1, a2]);
        }
    }
    m.mark("couplers");
    // 4. Develop: inhibition, the characteristic curves (complemented for a reversal), and grain.
    let grain = (fr.grain > 0.0 && st.grain_strength > 0.0).then(|| Grain::new(dev, fr));
    m.mark("grain");
    par_planes(&mut e, w, h, k, |y, [pr, pg, pb]| {
        let o = y * w;
        let mut rows = [pr, pg, pb];
        let draws = grain.as_ref().map(|g| g.row(y, w));
        for x in 0..w {
            let mut lg =
                if logged { [rows[0][x], rows[1][x], rows[2][x]] } else { [rows[0][x], rows[1][x], rows[2][x]].map(|v| v.max(1e-6).log10()) };
            if let Some(rel) = &rel {
                let rv = [rel[0][o + x], rel[1][o + x], rel[2][o + x]];
                for (c, l) in lg.iter_mut().enumerate() {
                    let kc = dev.coupler_k[c];
                    let u = *l - dev.coupler_scale * (kc[0] * rv[0] + kc[1] * rv[1] + kc[2] * rv[2]);
                    *l = u + warp_at(&dev.warp, c, u, dev.warp_cubic);
                }
            }
            if let Some(rs) = &resid {
                for (c, l) in lg.iter_mut().enumerate() {
                    *l += dev.adjacency * rs[c][o + x];
                }
            }
            for (c, row) in rows.iter_mut().enumerate() {
                let f = dev.curves[c].at(lg[c]);
                let mut d = if st.reversal { 2.0 * dev.d_min[c] + dev.range[c] - f } else { f };
                if let (Some(g), Some(dr)) = (&grain, &draws) {
                    let net = (d - dev.d_min[c]).clamp(0.0, dev.range[c]);
                    d += g.plan.amp[c] * g.plan.mods[c].at(net) * dr[c][x];
                }
                row[x] = d;
            }
        }
    });
    recycle(rel.into_iter().chain(resid).flatten().chain(grain.and_then(|g| g.fields).into_iter().flatten()));
    m.mark("curves");
    // 5. The enlarger's blur on the film's transmittance (a print only).
    let es = (fr.enlarger_mm * fr.px_mm).max(SIGMA_FLOOR);
    if fr.enlarger_mm > 0.0 && fr.out.paper.is_some() && !fr.out.code_values && blurs(es) {
        par_planes(&mut e, w, h, k, |_, rows| rows.into_iter().for_each(|r| r.iter_mut().for_each(|d| *d = 10f32.powf(-*d))));
        let b = three(gauss_planes(&[&e[0], &e[1], &e[2]], &[es; 3], w, h, k));
        recycle(std::mem::replace(&mut e, b));
        par_planes(&mut e, w, h, k, |_, rows| rows.into_iter().for_each(|r| r.iter_mut().for_each(|t| *t = -t.max(1e-6).log10())));
    }
    m.mark("enlarger");
    // 6. Print: the film table, the paper's curves and its table.
    let out = fr.out;
    par_planes(&mut e, w, h, k, |_, [r, g, b]| {
        for x in 0..r.len() {
            let a: V3 = [(r[x] - dev.d_min[0]) / dev.range[0], (g[x] - dev.d_min[1]) / dev.range[1], (b[x] - dev.d_min[2]) / dev.range[2]];
            let rel = out.film.sample(a);
            let mut v = match &out.paper {
                Some(p) => {
                    let t = &p.tables;
                    let pa: V3 = std::array::from_fn(|c| (t[c].at(p.mid[c] + fr.print_shift[c] + rel[c]) - p.curves[c].d_min) / p.ranges[c]);
                    p.lut.sample(pa)
                }
                None => rel,
            };
            if out.mono {
                v = [(v[0] + v[1] + v[2]) / 3.0; 3];
            }
            (r[x], g[x], b[x]) = (v[0], v[1], v[2]);
        }
    });
    m.mark("print");
    e
}

/// The creative scene controls (`creative_exposure`), keyed on the pixel's own metered stops.
#[inline]
fn creative(rgb: V3, fr: &Frame) -> V3 {
    let mut c = rgb;
    if fr.highlights != 0.0 || fr.shadows != 0.0 {
        let l = super::spectral::LUMA_2020;
        let metered = (l[0] * c[0] + l[1] * c[1] + l[2] * c[2]) * fr.gain / 0.18;
        let stops = metered.max(1e-6).log2();
        let hi = (stops / 6.0).clamp(0.0, 1.0);
        let lo = (-stops / 6.0).clamp(0.0, 1.0);
        let ev = 3.0 * (fr.highlights * hi * hi * (3.0 - 2.0 * hi) + fr.shadows * lo * lo * (3.0 - 2.0 * lo));
        let g = ev.exp2();
        c = c.map(|v| v * g);
    }
    if fr.saturation != 1.0 || fr.vibrance != 0.0 {
        let l = super::spectral::LUMA_2020;
        let luma = l[0] * c[0] + l[1] * c[1] + l[2] * c[2];
        let peak = c[0].max(c[1]).max(c[2]);
        let colour = (peak - c[0].min(c[1]).min(c[2])) / peak.max(1e-6);
        let chroma = fr.saturation * (1.0 + fr.vibrance * (1.0 - colour));
        c = c.map(|v| luma + chroma * (v - luma));
    }
    c
}

/// The clump grain of a frame (`Stages/Grain.h`, `FilmEngineInvocation`'s grain block): per-record amplitude, the
/// density modulation, the draws' quantile table and the lattice blur (`GrainPlan`, shared with the GPU's twin), and
/// either the blurred fields or the draws made per row where the field needs no blur.
struct Grain {
    plan: GrainPlan,
    fields: Option<[Vec<f32>; 3]>,
}

/// Everything about a frame's grain but its fields.
pub(crate) struct GrainPlan {
    pub amp: V3,
    pub mods: [Table1; 3],
    pub table: Vec<f32>,
    /// The lattice blur of each record's draws, px.
    pub sigmas: V3,
    pub seed: u32,
    pub mono: bool,
    pub own: f32,
    pub shared: f32,
}

impl GrainPlan {
    pub fn new(dev: &Develop, fr: &Frame) -> GrainPlan {
        let st = &dev.stock;
        let px = fr.px_mm;
        let size = st.grain_size_mm * fr.grain_size;
        let clump_mm: V3 = st.grain_size_ratio.map(|r| size / 2.0 * r);
        let fold = if fr.out.paper.is_some() && fr.enlarger_mm > 0.0 {
            let s = fr.enlarger_mm * px;
            (s * s - sampled_variance(s)).max(0.0).sqrt()
        } else {
            0.0
        };
        let sigmas: V3 = clump_mm.map(|c| grain_sigma(c * px, fold, 1.0));
        let amp: V3 = std::array::from_fn(|l| {
            st.grain_strength * fr.grain * st.grain_weights[l] * std::f32::consts::PI.sqrt() * APERTURE_MM * px / aperture_response(clump_mm[l])
        });
        let anchor = st.granularity_anchor(1) + st.grain_fog;
        let coverage = (1.0 - 10f32.powf(-anchor.max(1e-3))).clamp(1e-4, 0.99);
        let lambda = -(1.0 - coverage).ln() / (std::f32::consts::PI * size * size) / (px * px);
        let mono = st.monochrome;
        let rho = st.grain_correlation.clamp(0.0, 1.0);
        GrainPlan {
            amp,
            mods: std::array::from_fn(|l| Table1::modulation(st, l, dev.range[l])),
            table: quantiles(lambda, mono || st.grain_law == GrainLaw::Silver),
            sigmas,
            seed: fr.seed,
            mono,
            own: (1.0 - rho).sqrt(),
            shared: rho.sqrt(),
        }
    }

    /// The draws are blurred into fields (some record's lattice blur changes anything).
    pub fn blurred(&self) -> bool {
        self.sigmas.iter().any(|&s| blurs(s))
    }
}

impl Grain {
    fn new(dev: &Develop, fr: &Frame) -> Grain {
        let (w, h, k) = (fr.w, fr.h, fr.threads.max(1));
        let mut g = Grain { plan: GrainPlan::new(dev, fr), fields: None };
        if g.plan.blurred() {
            let mut noise: [Vec<f32>; 3] = std::array::from_fn(|_| plane(w * h));
            par_planes(&mut noise, w, h, k, |y, [r, gg, b]| {
                let d = g.row(y, w);
                r.copy_from_slice(&d[0]);
                gg.copy_from_slice(&d[1]);
                b.copy_from_slice(&d[2]);
            });
            let b = three(gauss_planes(&[&noise[0], &noise[1], &noise[2]], &g.plan.sigmas, w, h, k));
            recycle(noise);
            g.fields = Some(b);
        }
        g
    }

    /// Row `y`'s grain field per record: the blurred field, or the draws themselves.
    fn row(&self, y: usize, w: usize) -> [Vec<f32>; 3] {
        if let Some(f) = &self.fields {
            return std::array::from_fn(|c| f[c][y * w..(y + 1) * w].to_vec());
        }
        let p = &self.plan;
        let draw = |x: usize, layer: u32| p.table[(pixel_hash(x as u32, y as u32, p.seed, layer) >> 22) as usize];
        let mut out: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0f32; w]);
        for x in 0..w {
            let shared = draw(x, 3);
            if p.mono {
                (out[0][x], out[1][x], out[2][x]) = (shared, shared, shared);
            } else {
                for (c, o) in out.iter_mut().enumerate() {
                    o[x] = p.own * draw(x, c as u32) + p.shared * shared;
                }
            }
        }
        out
    }
}

/// The grain modulation of a record tabulated over its density range.
pub(crate) struct Table1 {
    pub v: Vec<f32>,
    pub range: f32,
}

impl Table1 {
    fn modulation(st: &Stock, l: usize, range: f32) -> Table1 {
        Table1 { v: (0..=512).map(|i| st.grain_modulation(l, range * i as f32 / 512.0)).collect(), range }
    }
    #[inline]
    fn at(&self, net: f32) -> f32 {
        let q = (net / self.range.max(1e-6) * 512.0).clamp(0.0, 512.0);
        let i = (q as usize).min(511);
        let f = q - i as f32;
        self.v[i] + f * (self.v[i + 1] - self.v[i])
    }
}
