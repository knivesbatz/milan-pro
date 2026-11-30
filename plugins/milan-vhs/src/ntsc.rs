// SPDX-License-Identifier: GPL-2.0-only
//
// Milan VHS, an OFX plug-in for NTSC composite and VHS tape emulation. Provenance: joncampbell123/composite-video-
// simulator (https://github.com/joncampbell123/composite-video-simulator, GPL-2.0) -> zhuker/ntsc
// (https://github.com/zhuker/ntsc, its Python rewrite, labelled Apache-2.0) -> JargeZ/ntscqt
// (https://github.com/JargeZ/ntscqt, a Qt application around that, labelled Apache-2.0) -> this Rust port by the Milan
// Pro contributors. Licensed under the GNU General Public License version 2 only; see LICENSE beside Cargo.toml. This
// program comes with ABSOLUTELY NO WARRANTY.
//
// Changes made in porting (from ntscqt's `app/ntsc.py` and the frame step of `app/Renderer.py`): translated from Python
// and numpy to Rust; every random number is drawn from a seed, the stage and the sample's position instead of a
// running generator (so any frame renders alone and the same on any number of threads); the head-switching point moves
// by the frame number instead of a counter; the DFT ringing runs as a per-row convolution (the same result: its mask
// depends on the horizontal frequency only) except with frequency noise; the field is processed as its own rows; the
// last line of the frame repeats the line above instead of staying black; rows run in parallel.

//! ntscqt's NTSC composite / VHS emulation: a picture is turned into YIQ, its chroma modulated onto a subcarrier in
//! the luma and decoded back, through ringing, noise, head switching, the VHS deck's filters and the TV's chroma
//! lowpass, as `Ntsc.composite_layer` does. Only field 0 (the even lines) is processed, as ntscqt's renderer does,
//! and the odd lines are the mean of their neighbours (`DefaultRenderer.apply_main_effect`).
//!
//! Integer and float types follow numpy: the planes are i32, the filters run in f64 and every store truncates
//! toward zero; floor divisions and shifts stay floors.
use crate::fft::{self, C};
use crate::ntsc_ring::RING_PATTERN;
use crate::par::par_bands;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex};

/// 315/88 MHz times 4: the sample rate of a scanline.
pub const NTSC_RATE: f64 = 315_000_000.00 / 88.0 * 4.0;

/// `VHSSpeed`: luma cut (Hz), chroma cut (Hz) and chroma delay (samples) of SP, LP and EP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VhsSpeed {
    Sp,
    Lp,
    Ep,
}

impl VhsSpeed {
    fn luma_cut(self) -> f64 {
        match self {
            VhsSpeed::Sp => 2_400_000.0,
            VhsSpeed::Lp => 1_900_000.0,
            VhsSpeed::Ep => 1_400_000.0,
        }
    }

    fn chroma_cut(self) -> f64 {
        match self {
            VhsSpeed::Sp => 320_000.0,
            VhsSpeed::Lp => 300_000.0,
            VhsSpeed::Ep => 280_000.0,
        }
    }

    fn chroma_delay(self) -> usize {
        match self {
            VhsSpeed::Sp => 9,
            VhsSpeed::Lp => 12,
            VhsSpeed::Ep => 14,
        }
    }
}

/// `Ntsc`'s settings, by ntscqt's names (without the leading underscore).
#[derive(Clone, Debug, PartialEq)]
pub struct Ntsc {
    pub composite_preemphasis_cut: f64,
    pub composite_preemphasis: f64,
    pub vhs_out_sharpen: f64,
    pub vhs_edge_wave: i64,
    pub vhs_head_switching: bool,
    pub head_switching_speed: f64,
    /// Where the head switch happens (0..1 of a field); the caller advances it by the frame (`head_switching_speed`).
    pub vhs_head_switching_point: f64,
    pub vhs_head_switching_phase: f64,
    pub vhs_head_switching_phase_noise: f64,
    pub color_bleed_before: bool,
    pub color_bleed_horiz: usize,
    pub color_bleed_vert: usize,
    pub ringing: f64,
    pub enable_ringing2: bool,
    pub ringing_power: i32,
    pub ringing_shift: f64,
    pub freq_noise_size: f64,
    pub freq_noise_amplitude: f64,
    pub composite_in_chroma_lowpass: bool,
    pub composite_out_chroma_lowpass: bool,
    pub composite_out_chroma_lowpass_lite: bool,
    pub video_chroma_noise: i64,
    pub video_chroma_phase_noise: i64,
    pub video_chroma_loss: i64,
    pub video_noise: i64,
    pub subcarrier_amplitude: i32,
    pub subcarrier_amplitude_back: i32,
    pub emulating_vhs: bool,
    pub nocolor_subcarrier: bool,
    pub vhs_chroma_vert_blend: bool,
    pub vhs_svideo_out: bool,
    pub output_ntsc: bool,
    pub video_scanline_phase_shift: i32,
    pub video_scanline_phase_shift_offset: i32,
    pub output_vhs_tape_speed: VhsSpeed,
    pub black_line_cut: bool,
}

impl Default for Ntsc {
    /// `Ntsc.__init__`'s values.
    fn default() -> Ntsc {
        Ntsc {
            composite_preemphasis_cut: 1_000_000.0,
            composite_preemphasis: 0.0,
            vhs_out_sharpen: 1.5,
            vhs_edge_wave: 0,
            vhs_head_switching: false,
            head_switching_speed: 0.0,
            vhs_head_switching_point: 1.0 - (4.5 + 0.01) / 262.5,
            vhs_head_switching_phase: (1.0 - 0.01) / 262.5,
            vhs_head_switching_phase_noise: 1.0 / 500.0 / 262.5,
            color_bleed_before: true,
            color_bleed_horiz: 0,
            color_bleed_vert: 0,
            ringing: 1.0,
            enable_ringing2: false,
            ringing_power: 2,
            ringing_shift: 0.0,
            freq_noise_size: 0.0,
            freq_noise_amplitude: 2.0,
            composite_in_chroma_lowpass: true,
            composite_out_chroma_lowpass: true,
            composite_out_chroma_lowpass_lite: true,
            video_chroma_noise: 0,
            video_chroma_phase_noise: 0,
            video_chroma_loss: 0,
            video_noise: 2,
            subcarrier_amplitude: 50,
            subcarrier_amplitude_back: 50,
            emulating_vhs: false,
            nocolor_subcarrier: false,
            vhs_chroma_vert_blend: true,
            vhs_svideo_out: false,
            output_ntsc: true,
            video_scanline_phase_shift: 180,
            video_scanline_phase_shift_offset: 0,
            output_vhs_tape_speed: VhsSpeed::Sp,
            black_line_cut: false,
        }
    }
}

/// An RGB picture (ntscqt's frame, its channels in RGB order rather than OpenCV's BGR).
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 3]>,
}

/// Field 0's lines as their own rows: row `r` (frame line `2r`) holds Y, I and Q, `w` samples each.
struct Field {
    w: usize,
    rows: usize,
    d: Vec<i32>,
}

// ---- random numbers: a pure function of (seed, stage, index) ----

const S_NOISE: u64 = 1;
const S_CHROMA_U: u64 = 2;
const S_CHROMA_V: u64 = 3;
const S_PHASE: u64 = 4;
const S_HEAD: u64 = 5;
const S_EDGE: u64 = 6;
const S_LOSS: u64 = 7;
const S_FREQ: u64 = 8;

#[inline]
fn mix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The key of one stage's numbers in frame `seed`.
fn stage(seed: u64, s: u64) -> u64 {
    mix64(seed ^ s.wrapping_mul(0xa24b_aed4_963e_e407))
}

/// Number `i` of a stage: 0..2^31 (ntscqt's `rand()`).
#[inline]
fn rnd(key: u64, i: u64) -> u32 {
    (mix64(key.wrapping_add(i)) >> 33) as u32
}

// ---- filters ----

/// `LowpassFilter.alpha` at `rate` for a cut at `hz`.
fn alpha(rate: f64, hz: f64) -> f64 {
    let dt = 1.0 / rate;
    let tau = 1.0 / (hz * 2.0 * PI);
    dt / (tau + dt)
}

/// `LowpassFilter.lowpass_array` starting from `prev` (scipy's `lfilter([a], [1, -(1 - a)])`).
fn lowpass(a: f64, prev: f64, x: &mut [f64]) {
    let b = 1.0 - a;
    let mut y = prev;
    for v in x {
        y = a * *v + b * y;
        *v = y;
    }
}

/// Three lowpasses in a row (`lowpassFilters`).
fn lowpass3(a: f64, prev: f64, x: &mut [f64]) {
    for _ in 0..3 {
        lowpass(a, prev, x);
    }
}

fn to_f64(row: &[i32], buf: &mut Vec<f64>) {
    buf.clear();
    buf.extend(row.iter().map(|&v| v as f64));
}

/// `composite_lowpass` (in: I at 1.3 MHz delayed 2, Q at 0.6 MHz delayed 4) and `composite_lowpass_tv` (2.6 MHz,
/// delayed 1) on one line's chroma.
fn composite_lowpass(i: &mut [i32], q: &mut [i32], tv: bool, buf: &mut Vec<f64>) {
    for (p, plane) in [i, q].into_iter().enumerate() {
        let (cutoff, delay) = match (tv, p) {
            (true, _) => (2_600_000.0, 1),
            (false, 0) => (1_300_000.0, 2),
            _ => (600_000.0, 4),
        };
        to_f64(plane, buf);
        lowpass3(alpha(NTSC_RATE, cutoff), 0.0, buf);
        let w = plane.len();
        for x in 0..w.saturating_sub(delay) {
            plane[x] = buf[x + delay] as i32;
        }
    }
}

fn composite_preemphasis(y: &mut [i32], amount: f64, cut: f64, buf: &mut Vec<f64>) {
    to_f64(y, buf);
    lowpass(alpha(NTSC_RATE, cut), 16.0, buf);
    for (v, lp) in y.iter_mut().zip(buf.iter()) {
        let s = *v as f64;
        *v = (s + (s - lp) * amount) as i32;
    }
}

/// The fast `video_noise` / `video_chroma_noise`: a lowpassed (alpha 0.5) run of numbers over the whole field,
/// line after line, shifted by one sample. Line `r` replays the 64 samples before it, which is the whole run to
/// within 2^-64, so lines are independent.
fn field_noise(row: &mut [i32], r: usize, key: u64, amp: i64) {
    let w = row.len();
    let m = (amp * 2 + 1) as u64;
    let num = |n: usize| ((rnd(key, n as u64) as u64 % m) as i64 - amp) as f64;
    let start = r * w;
    let mut y = 0.0f64;
    for n in start.saturating_sub(65)..start {
        y = 0.5 * num(n) + 0.5 * y;
    }
    for (x, v) in row.iter_mut().enumerate() {
        let n = start + x;
        if n > 0 {
            *v += y as i32;
        }
        y = 0.5 * num(n) + 0.5 * y;
    }
}

/// `_chroma_luma_xi` for field number 1 (ntscqt's renderer always passes 1) at frame line `y`.
fn chroma_luma_xi(nt: &Ntsc, y: usize) -> usize {
    let (fieldno, off) = (1i64, nt.video_scanline_phase_shift_offset as i64);
    let v = match nt.video_scanline_phase_shift {
        90 => fieldno + off + (y as i64 >> 1),
        180 => ((fieldno + y as i64) & 2) + off,
        270 => fieldno + off,
        _ => off,
    };
    (v & 3) as usize
}

const UMULT: [i32; 4] = [1, 0, -1, 0];
const VMULT: [i32; 4] = [0, 1, 0, -1];

fn chroma_into_luma(y: &mut [i32], i: &mut [i32], q: &mut [i32], xi: usize, amp: i32) {
    for x in 0..y.len() {
        let c = i[x].wrapping_mul(amp).wrapping_mul(UMULT[(x + xi) & 3]).wrapping_add(q[x].wrapping_mul(amp).wrapping_mul(VMULT[(x + xi) & 3]));
        y[x] = y[x].wrapping_add(c.div_euclid(50));
        i[x] = 0;
        q[x] = 0;
    }
}

fn chroma_from_luma(y: &mut [i32], i: &mut [i32], q: &mut [i32], xi: usize, amp: i32, chroma: &mut Vec<f64>) {
    let w = y.len();
    let y2 = |y: &[i32], x: usize| if x + 2 < w { y[x + 2] } else { 0 };
    let mut acc = y[0].wrapping_add(y[1]);
    chroma.clear();
    chroma.resize(w, 0.0);
    let mut c = vec![0i32; w];
    let mut acc4 = vec![0i32; w];
    for x in 0..w {
        let yd4 = if x >= 2 { y[x - 2] } else { 0 };
        acc = acc.wrapping_add(y2(y, x).wrapping_sub(yd4));
        acc4[x] = acc.div_euclid(4);
        c[x] = y2(y, x).wrapping_sub(acc4[x]);
    }
    y.copy_from_slice(&acc4);
    // Flip the part of the sine wave that would correspond to negative U and V values.
    let x0 = (4 - xi) & 3;
    for x in (x0 + 2..w).step_by(4) {
        c[x] = -c[x];
    }
    for x in (x0 + 3..w).step_by(4) {
        c[x] = -c[x];
    }
    for (o, v) in chroma.iter_mut().zip(&c) {
        *o = v.wrapping_mul(50) as f64 / amp as f64;
    }
    // Decode the colour right back out from the subcarrier just made.
    for (plane, s) in [(&mut *i, xi), (&mut *q, xi + 1)] {
        for m in 0..w / 2 {
            plane[2 * m] = if s + 2 * m < w { -chroma[s + 2 * m] as i32 } else { 0 };
        }
        let mut x = 1;
        while x < w - 2 {
            plane[x] = (plane[x - 1] + plane[x + 1]) >> 1;
            x += 2;
        }
        plane[w - 2] = 0;
        plane[w - 1] = 0;
    }
}

fn vhs_luma_lowpass(y: &mut [i32], luma_cut: f64, buf: &mut Vec<f64>, tmp: &mut Vec<f64>) {
    let a = alpha(NTSC_RATE, luma_cut);
    to_f64(y, buf);
    lowpass3(a, 16.0, buf);
    tmp.clear();
    tmp.extend_from_slice(buf);
    lowpass(a, 16.0, tmp);
    for ((v, f2), lp) in y.iter_mut().zip(buf.iter()).zip(tmp.iter()) {
        *v = (f2 + (f2 - lp) * 1.6) as i32;
    }
}

fn vhs_chroma_lowpass(i: &mut [i32], q: &mut [i32], cut: f64, delay: usize, buf: &mut Vec<f64>) {
    let a = alpha(NTSC_RATE, cut);
    for plane in [i, q] {
        to_f64(plane, buf);
        lowpass3(a, 0.0, buf);
        for x in 0..plane.len().saturating_sub(delay) {
            plane[x] = buf[x + delay] as i32;
        }
    }
}

fn vhs_sharpen(y: &mut [i32], luma_cut: f64, sharpen: f64, buf: &mut Vec<f64>) {
    to_f64(y, buf);
    lowpass3(alpha(NTSC_RATE, luma_cut * 4.0), 0.0, buf);
    for (v, ts) in y.iter_mut().zip(buf.iter()) {
        let s = *v as f64;
        *v = (s + (s - ts) * sharpen * 2.0) as i32;
    }
}

/// Shift a line right by `n`, zeros coming in.
fn shift_right(row: &mut [i32], n: usize) {
    let w = row.len();
    if n >= w {
        row.fill(0);
    } else if n > 0 {
        row.copy_within(0..w - n, n);
        row[..n].fill(0);
    }
}

// ---- whole-field passes ----

impl Field {
    /// `vhs_chroma_vert_blend`: each line's chroma averaged with the line above (the first blended line with zero,
    /// as ntscqt's padding does).
    fn vert_blend(&mut self) {
        let w = self.w;
        for r in (1..self.rows).rev() {
            for p in 1..3 {
                let cur = (r * 3 + p) * w;
                for x in 0..w {
                    let above = if r >= 2 { self.d[cur - 3 * w + x] } else { 0 };
                    self.d[cur + x] = (above + self.d[cur + x] + 1) >> 1;
                }
            }
        }
    }

    /// One plane (0 Y, 1 I, 2 Q) as f32 rows.
    fn plane(&self, p: usize) -> Vec<f32> {
        let w = self.w;
        let mut out = Vec::with_capacity(w * self.rows);
        for r in 0..self.rows {
            out.extend(self.d[(r * 3 + p) * w..(r * 3 + p + 1) * w].iter().map(|&v| v as f32));
        }
        out
    }

    fn set_plane(&mut self, p: usize, v: &[f32]) {
        let w = self.w;
        for r in 0..self.rows {
            for (d, s) in self.d[(r * 3 + p) * w..(r * 3 + p + 1) * w].iter_mut().zip(&v[r * w..(r + 1) * w]) {
                *d = *s as i32;
            }
        }
    }
}

fn split(row: &mut [i32], w: usize) -> (&mut [i32], &mut [i32], &mut [i32]) {
    let (y, iq) = row.split_at_mut(w);
    let (i, q) = iq.split_at_mut(w);
    (y, i, q)
}

// ---- ringing ----

/// A kernel's transform, split.
struct Spec {
    re: Vec<f32>,
    im: Vec<f32>,
}

/// How the ringing runs this frame.
enum Ring {
    None,
    /// A per-row circular convolution: the transform (of the padded length) of the kernel.
    Rows(Arc<Spec>),
    /// `ringing` with frequency noise: a full 2D transform.
    Noise2d,
}

/// The kernel of a mask over the shifted spectrum (`mask(j)`, j = 0..n, DC at n/2), as the transform of length
/// `next_pow2(2n - 1)` a linear convolution then folds back to the circular one. The real part of the inverse
/// transform only sees the mask's even part, so the kernel is real.
fn row_kernel(n: usize, mask: impl Fn(usize) -> f64) -> Arc<Spec> {
    let mk: Vec<f64> = (0..n).map(|k| mask((k + n / 2) % n)).collect();
    let even: Vec<f64> = (0..n).map(|k| 0.5 * (mk[k] + mk[(n - k) % n])).collect();
    let cos: Vec<f64> = (0..n).map(|i| (2.0 * PI * i as f64 / n as f64).cos()).collect();
    let m = (2 * n - 1).next_power_of_two();
    let (mut re, mut im) = (vec![0.0f32; m], vec![0.0f32; m]);
    for (x, hx) in re.iter_mut().take(n).enumerate() {
        let (mut s, mut idx) = (0.0f64, 0usize);
        for e in &even {
            s += e * cos[idx];
            idx += x;
            if idx >= n {
                idx -= n;
            }
        }
        *hx = (s / n as f64) as f32;
    }
    fft::pow2(m).run_split(&mut re, &mut im, false);
    Arc::new(Spec { re, im })
}

/// `ringing2`'s mask at shifted index `j`: the ring pattern stretched by `1 + shift` (OpenCV's linear resize),
/// its middle `n` taken, to the power `power`.
fn ring2_mask(n: usize, power: i32, shift: f64) -> Vec<f64> {
    let len = RING_PATTERN.len();
    let pat = |i: usize| (RING_PATTERN[i] as f64 / 255.0) as f32;
    let scalecols = (n as f64 * (1.0 + shift)) as usize;
    let scale = len as f64 / scalecols as f64;
    let at = |x: usize| -> f32 {
        let fx = ((x as f64 + 0.5) * scale - 0.5) as f32;
        let mut sx = fx.floor();
        let mut f = fx - sx;
        if sx < 0.0 {
            (sx, f) = (0.0, 0.0);
        }
        if sx >= (len - 1) as f32 {
            (sx, f) = ((len - 1) as f32, 0.0);
        }
        let i = sx as usize;
        let next = if i + 1 < len { pat(i + 1) } else { pat(i) };
        pat(i) * (1.0 - f) + next * f
    };
    let start = scalecols / 2 - n / 2;
    (0..n).map(|j| at(start + j).powi(power) as f64).collect()
}

fn ring_plan(nt: &Ntsc, n: usize, rows: usize) -> Ring {
    if nt.ringing == 1.0 {
        return Ring::None;
    }
    if !nt.enable_ringing2 && nt.freq_noise_size > 0.0 {
        return Ring::Noise2d;
    }
    if nt.enable_ringing2 && nt.ringing_power == 0 {
        return Ring::None; // a mask of ones
    }
    type Key = (usize, usize, bool, i32, u64, u64);
    static CACHE: Mutex<Vec<(Key, Arc<Spec>)>> = Mutex::new(Vec::new());
    let key: Key = (n, rows, nt.enable_ringing2, nt.ringing_power, nt.ringing_shift.to_bits(), nt.ringing.to_bits());
    if let Some(k) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|c| c.0 == key) {
        return Ring::Rows(k.1.clone());
    }
    let kernel = if nt.enable_ringing2 {
        let mask = ring2_mask(n, nt.ringing_power, nt.ringing_shift);
        row_kernel(n, |j| mask[j])
    } else {
        let (crow, ccol) = (rows / 2, n / 2);
        let mask_h = crow.min((1.0 + nt.ringing * crow as f64) as usize);
        row_kernel(n, |j| (j + mask_h >= ccol && j < ccol + mask_h) as u8 as f64)
    };
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if c.len() >= 8 {
        c.remove(0);
    }
    c.push((key, kernel.clone()));
    Ring::Rows(kernel)
}

/// Two lines (`b` may be absent) through the convolution of `spec`, packed as one complex signal.
fn ring_rows(a: &mut [i32], b: Option<&mut [i32]>, spec: &Spec, re: &mut Vec<f32>, im: &mut Vec<f32>) {
    let (n, m) = (a.len(), spec.re.len());
    re.clear();
    re.resize(m, 0.0);
    im.clear();
    im.resize(m, 0.0);
    re.iter_mut().zip(a.iter()).for_each(|(o, x)| *o = *x as f32);
    if let Some(b) = &b {
        im.iter_mut().zip(b.iter()).for_each(|(o, x)| *o = *x as f32);
    }
    let plan = fft::pow2(m);
    plan.run_split(re, im, false);
    for (((r, i), sr), si) in re.iter_mut().zip(im.iter_mut()).zip(&spec.re).zip(&spec.im) {
        (*r, *i) = (*r * sr - *i * si, *r * si + *i * sr);
    }
    plan.run_split(re, im, true);
    let inv = 1.0 / m as f32;
    let fold = |v: &[f32], x: usize| if x + n < m { (v[x] + v[x + n]) * inv } else { v[x] * inv };
    for (x, o) in a.iter_mut().enumerate() {
        *o = fold(re, x) as i32;
    }
    if let Some(b) = b {
        for (x, o) in b.iter_mut().enumerate() {
            *o = fold(im, x) as i32;
        }
    }
}

/// `ringing` with frequency noise: every plane through a 2D DFT, the band mask plus noise (the real and imaginary
/// parts each their own), and back.
fn ringing_2d(f: &mut Field, nt: &Ntsc, seed: u64, k: usize) {
    let (n, rows) = (f.w, f.rows);
    let (crow, ccol) = (rows / 2, n / 2);
    let mask_h = crow.min((1.0 + nt.ringing * crow as f64) as usize);
    let size = nt.freq_noise_size;
    let start = (ccol as f64 - (1.0 - size) * ccol as f64) as i64;
    let stop = (ccol as f64 + (1.0 - size) * ccol as f64) as i64;
    let nv = nt.freq_noise_amplitude / 2.0;
    let (dn, dr) = (fft::dft(n), fft::dft(rows));
    let scale = 1.0 / (rows * n) as f32;
    for p in 0..3 {
        let key = stage(seed, S_FREQ + p as u64);
        let mut x: Vec<C> = f.plane(p).into_iter().map(|v| C::new(v, 0.0)).collect();
        par_bands(&mut x, n, 1, k, |_, band| {
            let mut s = Vec::new();
            band.chunks_mut(n).for_each(|r| dn.run(r, false, &mut s));
        });
        let mut t = transpose(&x, rows, n);
        par_bands(&mut t, rows, 1, k, |c0, band| {
            let mut s = Vec::new();
            for (j, col) in band.chunks_mut(rows).enumerate() {
                let kc = c0 + j;
                dr.run(col, false, &mut s);
                let jc = (kc + ccol) % n;
                let band_v = (jc + mask_h >= ccol && jc < ccol + mask_h) as u8 as f64;
                let noise = if (start..stop).contains(&(jc as i64)) { 0.0 } else { nv };
                for (kr, v) in col.iter_mut().enumerate() {
                    let jr = (kr + rows / 2) % rows;
                    let u = |c: u64| rnd(key, ((jr * n + jc) * 2) as u64 + c) as f64 / 2_147_483_648.0;
                    let m0 = band_v + u(0) * noise - noise / 2.0;
                    let m1 = band_v + u(1) * noise - noise / 2.0;
                    *v = C::new((v.re as f64 * m0) as f32, (v.im as f64 * m1) as f32);
                }
                dr.run(col, true, &mut s);
            }
        });
        let mut x = transpose(&t, n, rows);
        par_bands(&mut x, n, 1, k, |_, band| {
            let mut s = Vec::new();
            band.chunks_mut(n).for_each(|r| dn.run(r, true, &mut s));
        });
        let out: Vec<f32> = x.iter().map(|v| v.re * scale).collect();
        f.set_plane(p, &out);
    }
}

fn transpose(x: &[C], rows: usize, cols: usize) -> Vec<C> {
    let mut t = vec![C::ZERO; x.len()];
    for r in 0..rows {
        for c in 0..cols {
            t[c * rows + r] = x[r * cols + c];
        }
    }
    t
}

// ---- chroma blur: OpenCV's Lanczos-4 resize, down by two and back ----

fn lanczos4(x: f32) -> [f32; 8] {
    if x < f32::EPSILON {
        return [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    }
    const S45: f64 = std::f64::consts::FRAC_1_SQRT_2;
    const CS: [[f64; 2]; 8] = [[1.0, 0.0], [-S45, -S45], [0.0, 1.0], [S45, -S45], [-1.0, 0.0], [S45, S45], [0.0, -1.0], [-S45, S45]];
    let y0 = -(x as f64 + 3.0) * PI * 0.25;
    let (s0, c0) = y0.sin_cos();
    let mut c = [0.0f32; 8];
    let mut sum = 0.0f32;
    for i in 0..8 {
        let y = -(x as f64 + 3.0 - i as f64) * PI * 0.25;
        c[i] = ((CS[i][0] * s0 + CS[i][1] * c0) / (y * y)) as f32;
        sum += c[i];
    }
    let inv = 1.0 / sum;
    c.map(|v| v * inv)
}

/// Each output index's eight taps (clamped to the input, as OpenCV repeats the edge) and weights.
fn taps(sn: usize, dn: usize) -> Vec<([usize; 8], [f32; 8])> {
    let scale = sn as f64 / dn as f64;
    (0..dn)
        .map(|d| {
            let fx = ((d as f64 + 0.5) * scale - 0.5) as f32;
            let sx = fx.floor();
            let first = sx as isize - 3;
            (std::array::from_fn(|i| (first + i as isize).clamp(0, sn as isize - 1) as usize), lanczos4(fx - sx))
        })
        .collect()
}

#[inline]
fn tap8(c: &[f32; 8], at: impl Fn(usize) -> f32) -> f32 {
    let mut s = 0.0f32;
    for (i, c) in c.iter().enumerate() {
        s += c * at(i);
    }
    s
}

/// The end of `composite_layer` and the start of `yiq2bgr`: the colour bleed when it comes after (`bleed`: horiz,
/// vert), `_blur_chroma` (OpenCV's Lanczos-4 resize of I and Q to half size and back, 2x less bandwidth for the
/// chroma, as yuv420), and each field line to RGB.
fn finish(f: &Field, bleed: Option<(usize, usize)>, k: usize) -> Vec<[u8; 3]> {
    let (w, h) = (f.w, f.rows);
    let (hz, vt) = bleed.unwrap_or((0, 0));
    let chroma = |r: usize, p: usize, x: usize| -> f32 { if r < vt || x < hz { 0.0 } else { f.d[((r - vt) * 3 + p) * w + x - hz] as f32 } };
    let mut rgb = vec![[0u8; 3]; h * w];
    if w < 4 || h < 2 {
        par_bands(&mut rgb, w, 1, k, |r0, band| {
            for (j, row) in band.chunks_mut(w).enumerate() {
                let r = r0 + j;
                for (x, o) in row.iter_mut().enumerate() {
                    *o = yiq2rgb(f.d[r * 3 * w + x], chroma(r, 1, x) as i32, chroma(r, 2, x) as i32);
                }
            }
        });
        return rgb;
    }
    let (dw, dh) = (w / 2, h / 2);
    let (txd, tyd, txu, tyu) = (taps(w, dw), taps(h, dh), taps(dw, w), taps(dh, h));
    // Down, across: each line's I and Q at half width.
    let mut hd = vec![0.0f32; h * 2 * dw];
    par_bands(&mut hd, 2 * dw, 1, k, |r0, band| {
        let mut line = vec![0.0f32; w];
        for (j, row) in band.chunks_mut(2 * dw).enumerate() {
            for (p, out) in row.chunks_mut(dw).enumerate() {
                line.iter_mut().enumerate().for_each(|(x, v)| *v = chroma(r0 + j, p + 1, x));
                for (o, (ix, c)) in out.iter_mut().zip(&txd) {
                    *o = tap8(c, |i| line[ix[i]]);
                }
            }
        }
    });
    // Down, along the field, then back up across: half the lines at full width.
    let mut hu = vec![0.0f32; dh * 2 * w];
    par_bands(&mut hu, 2 * w, 1, k, |r0, band| {
        let mut half = vec![0.0f32; dw];
        for (j, row) in band.chunks_mut(2 * w).enumerate() {
            let (iy, c) = &tyd[r0 + j];
            for (p, out) in row.chunks_mut(w).enumerate() {
                for (x, v) in half.iter_mut().enumerate() {
                    *v = tap8(c, |i| hd[iy[i] * 2 * dw + p * dw + x]);
                }
                for (o, (ix, c)) in out.iter_mut().zip(&txu) {
                    *o = tap8(c, |i| half[ix[i]]);
                }
            }
        }
    });
    // Back up along the field, truncated as numpy's astype(int32), and to RGB.
    par_bands(&mut rgb, w, 1, k, |r0, band| {
        for (j, row) in band.chunks_mut(w).enumerate() {
            let r = r0 + j;
            let (iy, c) = &tyu[r];
            for (x, o) in row.iter_mut().enumerate() {
                let i = tap8(c, |t| hu[iy[t] * 2 * w + x]) as i32;
                let q = tap8(c, |t| hu[iy[t] * 2 * w + w + x]) as i32;
                *o = yiq2rgb(f.d[r * 3 * w + x], i, q);
            }
        }
    });
    rgb
}

// ---- head switching ----

/// `vhs_head_switching`'s lines: (field row, first sample, shift).
fn head_switching(nt: &Ntsc, w: usize, h: usize, seed: u64) -> Vec<(usize, usize, i64)> {
    let twidth = (w + w / 10) as i64;
    let mut noise = 0.0;
    if nt.vhs_head_switching_phase_noise != 0.0 {
        let x = (rnd(stage(seed, S_HEAD), 0) % 2_000_000_000 + 1) as f64;
        noise = (x / 1_000_000_000.0 - 1.0) * nt.vhs_head_switching_phase_noise;
    }
    let t = twidth as f64 * if nt.output_ntsc { 262.5 } else { 312.5 };
    let p = ((nt.vhs_head_switching_point + noise).rem_euclid(1.0) * t) as i64;
    let mut y = p.div_euclid(twidth) * 2;
    let p = ((nt.vhs_head_switching_phase + noise).rem_euclid(1.0) * t) as i64;
    let x = p.rem_euclid(twidth);
    y -= if nt.output_ntsc { (262 - 240) * 2 } else { (312 - 288) * 2 };
    let mut tx = x;
    let ishif = if x >= twidth / 2 { x - twidth } else { x };
    let (mut shif, mut shy) = (0i64, 0);
    let mut out = Vec::new();
    while y < h as i64 {
        if y >= 0 && shif != 0 {
            out.push(((y / 2) as usize, tx as usize, shif));
        }
        shif = if shy == 0 { ishif } else { ((shif * 7) as f64 / 8.0) as i64 };
        tx = 0;
        y += 2;
        shy += 1;
    }
    out
}

fn head_switch_row(y: &mut [i32], tx: usize, shif: i64, twidth: usize) {
    let w = y.len();
    let tmp: Vec<i32> = y.iter().copied().chain(std::iter::repeat_n(0, twidth.saturating_sub(w))).collect();
    let mut x2 = (tx as i64 + twidth as i64 + shif).rem_euclid(twidth as i64) as usize;
    for v in y.iter_mut().skip(tx) {
        *v = tmp[x2];
        x2 += 1;
        if x2 == twidth {
            x2 = 0;
        }
    }
}

// ---- the frame ----

fn bgr2yiq(p: [u8; 3]) -> [i32; 3] {
    let (r, g, b) = (p[0] as f64, p[1] as f64, p[2] as f64);
    let dy = 0.30 * r + 0.59 * g + 0.11 * b;
    [(dy * 256.0) as i32, (256.0 * (-0.27 * (b - dy) + 0.74 * (r - dy))) as i32, (256.0 * (0.41 * (b - dy) + 0.48 * (r - dy))) as i32]
}

fn yiq2rgb(y: i32, i: i32, q: i32) -> [u8; 3] {
    let (y, i, q) = (y as f64, i as f64, q as f64);
    let c = |v: f64| ((v / 256.0) as i32).clamp(0, 255) as u8;
    [c(y + 0.956 * i + 0.621 * q), c(y - 0.272 * i - 0.647 * q), c(y - 1.106 * i + 1.703 * q)]
}

/// `cut_black_line_border`: the right 1.7% black.
fn cut_black_line_border(img: &mut Frame) {
    let lw = (img.w as f64 * 0.017) as usize;
    if lw == 0 {
        return;
    }
    for row in img.px.chunks_mut(img.w) {
        let w = row.len();
        row[w - lw..].fill([0; 3]);
    }
}

/// `Ntsc.composite_layer` on field 0 of `img` (`w` a multiple of 4, `h` even): the field's lines in RGB. `seed` is
/// the frame's: every random number comes from it.
fn composite_layer(nt: &Ntsc, img: &mut Frame, seed: u64, k: usize) -> Vec<[u8; 3]> {
    let (w, h) = (img.w, img.h);
    assert!(w % 4 == 0 && w >= 8 && h % 2 == 0 && h >= 4, "a frame of {w} x {h}");
    if nt.black_line_cut {
        cut_black_line_border(img);
    }
    let rows = h / 2;
    let mut f = Field { w, rows, d: vec![0; rows * 3 * w] };
    let px = &img.px;
    let bleed = nt.color_bleed_vert != 0 || nt.color_bleed_horiz != 0;
    // `color_bleed` before the rest moves the chroma as it is read.
    let (hz, vt) = if nt.color_bleed_before && bleed { (nt.color_bleed_horiz, nt.color_bleed_vert) } else { (0, 0) };
    let ring = ring_plan(nt, w, rows);
    par_bands(&mut f.d, 3 * w, 2, k, |r0, band| {
        let (mut buf, mut re, mut im) = (Vec::new(), Vec::new(), Vec::new());
        for (j, row) in band.chunks_mut(3 * w).enumerate() {
            let r = r0 + j;
            let line = |r: usize| &px[2 * r * w..][..w];
            let (y, i, q) = split(row, w);
            for (x, p) in line(r).iter().enumerate() {
                y[x] = bgr2yiq(*p)[0];
                [_, i[x], q[x]] = if r >= vt && x >= hz { bgr2yiq(line(r - vt)[x - hz]) } else { [0; 3] };
            }
            if nt.composite_in_chroma_lowpass {
                composite_lowpass(i, q, false, &mut buf);
            }
        }
        if let Ring::Rows(spec) = &ring {
            // Lines 2j and 2j + 1 share a transform (bands start on even lines).
            for pair in band.chunks_mut(6 * w) {
                if pair.len() == 6 * w {
                    let (a, b) = pair.split_at_mut(3 * w);
                    for (pa, pb) in a.chunks_mut(w).zip(b.chunks_mut(w)) {
                        ring_rows(pa, Some(pb), spec, &mut re, &mut im);
                    }
                } else {
                    for pa in pair.chunks_mut(w) {
                        ring_rows(pa, None, spec, &mut re, &mut im);
                    }
                }
            }
        }
    });
    if let Ring::Noise2d = ring {
        ringing_2d(&mut f, nt, seed, k);
    }
    // The numbers each line takes from a running state, drawn in line order.
    let mut hs: Vec<Option<(usize, i64)>> = vec![None; rows];
    if nt.vhs_head_switching {
        for (r, tx, shif) in head_switching(nt, w, h, seed) {
            hs[r] = Some((tx, shif));
        }
    }
    let phase: Vec<(f64, f64)> = if nt.video_chroma_phase_noise != 0 {
        let (key, pn) = (stage(seed, S_PHASE), nt.video_chroma_phase_noise);
        let m = (pn * 2 + 1) as u64;
        let mut noise = 0i64;
        (0..rows)
            .map(|r| {
                noise += (rnd(key, r as u64) as u64 % m) as i64 - pn;
                noise = (noise as f64 / 2.0) as i64;
                (noise as f64 * PI / 100.0).sin_cos()
            })
            .collect()
    } else {
        Vec::new()
    };
    let speed = nt.output_vhs_tape_speed;
    let edge: Vec<usize> = if nt.emulating_vhs && nt.vhs_edge_wave != 0 {
        let (key, a) = (stage(seed, S_EDGE), alpha(NTSC_RATE, speed.luma_cut()));
        let mut v: Vec<f64> = (0..h / 2).map(|r| (rnd(key, r as u64) as i64 % nt.vhs_edge_wave) as f64).collect();
        lowpass(a, 0.0, &mut v);
        v.into_iter().map(|x| x as i32 as usize).collect()
    } else {
        Vec::new()
    };
    let lost: Vec<bool> = if nt.video_chroma_loss != 0 {
        let key = stage(seed, S_LOSS);
        (0..rows).map(|r| (rnd(key, r as u64) % 100_000) < nt.video_chroma_loss as u32).collect()
    } else {
        Vec::new()
    };
    let keys = (stage(seed, S_NOISE), stage(seed, S_CHROMA_U), stage(seed, S_CHROMA_V));
    let twidth = w + w / 10;
    par_bands(&mut f.d, 3 * w, 1, k, |r0, band| {
        let (mut buf, mut tmp) = (Vec::new(), Vec::new());
        for (j, row) in band.chunks_mut(3 * w).enumerate() {
            let r = r0 + j;
            let (y, i, q) = split(row, w);
            let xi = chroma_luma_xi(nt, 2 * r);
            chroma_into_luma(y, i, q, xi, nt.subcarrier_amplitude);
            if nt.composite_preemphasis != 0.0 && nt.composite_preemphasis_cut > 0.0 {
                composite_preemphasis(y, nt.composite_preemphasis, nt.composite_preemphasis_cut, &mut buf);
            }
            if nt.video_noise != 0 {
                field_noise(y, r, keys.0, nt.video_noise);
            }
            if let Some((tx, shif)) = hs[r] {
                head_switch_row(y, tx, shif, twidth);
            }
            if !nt.nocolor_subcarrier {
                chroma_from_luma(y, i, q, xi, nt.subcarrier_amplitude_back, &mut buf);
            }
            if nt.video_chroma_noise != 0 {
                field_noise(i, r, keys.1, nt.video_chroma_noise);
                field_noise(q, r, keys.2, nt.video_chroma_noise);
            }
            if let Some(&(s, c)) = phase.get(r) {
                for (u, v) in i.iter_mut().zip(q.iter_mut()) {
                    let (uf, vf) = (*u as f64, *v as f64);
                    (*u, *v) = ((uf * c - vf * s) as i32, (uf * s + vf * c) as i32);
                }
            }
            if nt.emulating_vhs {
                if let Some(&e) = edge.get(r) {
                    for plane in [&mut *y, &mut *i, &mut *q] {
                        shift_right(plane, e);
                    }
                }
                vhs_luma_lowpass(y, speed.luma_cut(), &mut buf, &mut tmp);
                vhs_chroma_lowpass(i, q, speed.chroma_cut(), speed.chroma_delay(), &mut buf);
            }
        }
    });
    if nt.emulating_vhs && nt.vhs_chroma_vert_blend && nt.output_ntsc {
        f.vert_blend();
    }
    par_bands(&mut f.d, 3 * w, 1, k, |r0, band| {
        let mut buf = Vec::new();
        for (j, row) in band.chunks_mut(3 * w).enumerate() {
            let r = r0 + j;
            let (y, i, q) = split(row, w);
            if nt.emulating_vhs {
                vhs_sharpen(y, speed.luma_cut(), nt.vhs_out_sharpen, &mut buf);
                if !nt.vhs_svideo_out {
                    let xi = chroma_luma_xi(nt, 2 * r);
                    chroma_into_luma(y, i, q, xi, nt.subcarrier_amplitude);
                    chroma_from_luma(y, i, q, xi, nt.subcarrier_amplitude, &mut buf);
                }
            }
            if lost.get(r) == Some(&true) {
                i.fill(0);
                q.fill(0);
            }
            if nt.composite_out_chroma_lowpass {
                composite_lowpass(i, q, nt.composite_out_chroma_lowpass_lite, &mut buf);
            }
        }
    });
    let after = (!nt.color_bleed_before && bleed).then_some((nt.color_bleed_horiz, nt.color_bleed_vert));
    finish(&f, after, k)
}

/// `DefaultRenderer.apply_main_effect` on `img` (`w` a multiple of 4, `h` even): field 0 through
/// `composite_layer`, each line of the other field the mean of the lines around it (the last one a copy of the line
/// above, where ntscqt leaves it black).
pub fn apply_main_effect(nt: &Ntsc, img: &mut Frame, seed: u64, k: usize) {
    let rgb = composite_layer(nt, img, seed, k);
    let (w, h) = (img.w, img.h);
    par_bands(&mut img.px, w, 1, k, |l0, band| {
        for (j, row) in band.chunks_mut(w).enumerate() {
            let (l, r) = (l0 + j, (l0 + j) / 2);
            let a = &rgb[r * w..(r + 1) * w];
            if l % 2 == 0 || l + 1 >= h {
                row.copy_from_slice(a);
            } else {
                let b = &rgb[(r + 1) * w..(r + 2) * w];
                for ((o, a), b) in row.iter_mut().zip(a).zip(b) {
                    *o = std::array::from_fn(|c| ((a[c] as u16 + b[c] as u16) / 2) as u8);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ringing` / `ringing2` as ntscqt computes them: the field's 2D DFT, shifted, times the column mask, shifted
    /// back, inverse DFT scaled, real part.
    fn ring_2d(x: &[i32], rows: usize, n: usize, mask: &[f64]) -> Vec<f64> {
        let (dn, dr) = (fft::dft(n), fft::dft(rows));
        let mut s = Vec::new();
        let mut a: Vec<C> = x.iter().map(|&v| C::new(v as f32, 0.0)).collect();
        a.chunks_mut(n).for_each(|r| dn.run(r, false, &mut s));
        let mut t = transpose(&a, rows, n);
        t.chunks_mut(rows).for_each(|c| dr.run(c, false, &mut s));
        for (kc, col) in t.chunks_mut(rows).enumerate() {
            let m = mask[(kc + n / 2) % n] as f32;
            col.iter_mut().for_each(|v| *v = v.scale(m));
            dr.run(col, true, &mut s);
        }
        let mut a = transpose(&t, n, rows);
        a.chunks_mut(n).for_each(|r| dn.run(r, true, &mut s));
        a.iter().map(|v| v.re as f64 / (rows * n) as f64).collect()
    }

    /// The per-row convolution gives what the 2D DFT gives (to the truncation), for `ringing2` and `ringing`.
    #[test]
    fn row_ringing_is_the_2d_dft_ringing() {
        let (rows, n) = (6, 40);
        let x: Vec<i32> = (0..rows * n).map(|i| if (i % n) / 7 % 2 == 0 { 30_000 } else { -4_000 + (i as i32 * 37) % 900 }).collect();
        let band = |h: usize| (0..n).map(|j| (j + h >= n / 2 && j < n / 2 + h) as u8 as f64).collect::<Vec<f64>>();
        for mask in [ring2_mask(n, 6, 0.0), ring2_mask(n, 1, 0.9375), band(3), band(9)] {
            let want = ring_2d(&x, rows, n, &mask);
            let spec = row_kernel(n, |j| mask[j]);
            let mut got = x.clone();
            let (a, b) = got.split_at_mut(n);
            ring_rows(a, Some(&mut b[..n]), &spec, &mut Vec::new(), &mut Vec::new());
            ring_rows(&mut got[2 * n..3 * n], None, &spec, &mut Vec::new(), &mut Vec::new());
            for r in [0, 1, 2] {
                for c in 0..n {
                    let (g, w) = (got[r * n + c] as f64, want[r * n + c]);
                    assert!((g - w).abs() <= 1.5, "row {r} col {c}: {g} against {w}");
                }
            }
            assert!(got[..n] != x[..n] || mask.iter().all(|&m| m == 1.0), "the mask changes the line");
        }
    }

    /// A step through `ringing2` at power 6 overshoots on both sides of the edge: ringing.
    #[test]
    fn ringing2_rings() {
        let n = 256;
        let mask = ring2_mask(n, 6, 0.0);
        let spec = row_kernel(n, |j| mask[j]);
        let mut row: Vec<i32> = (0..n).map(|x| if (64..192).contains(&x) { 50_000 } else { 10_000 }).collect();
        ring_rows(&mut row, None, &spec, &mut Vec::new(), &mut Vec::new());
        assert!(row[60..64].iter().any(|&v| v < 9_000) && row[64..70].iter().any(|&v| v > 51_000), "{:?}", &row[56..72]);
    }

    /// Colour survives the trip onto the subcarrier and back (a flat field, away from the line ends).
    #[test]
    fn chroma_survives_the_subcarrier() {
        let nt = Ntsc::default();
        let w = 64;
        for (yv, iv, qv) in [(30_000, 4_000, -2_000), (12_000, -6_000, 3_000)] {
            for line in [0, 2, 4, 6] {
                let (mut y, mut i, mut q) = (vec![yv; w], vec![iv; w], vec![qv; w]);
                let xi = chroma_luma_xi(&nt, line);
                chroma_into_luma(&mut y, &mut i, &mut q, xi, 50);
                chroma_from_luma(&mut y, &mut i, &mut q, xi, 50, &mut Vec::new());
                for x in 8..w - 8 {
                    assert!(
                        (y[x] - yv).abs() <= 2 && (i[x] - iv).abs() <= 2 && (q[x] - qv).abs() <= 2,
                        "line {line} x {x}: {} {} {}",
                        y[x],
                        i[x],
                        q[x]
                    );
                }
            }
        }
    }

    /// ntscqt's constants: the NTSC sample rate, a lowpass's alpha, and YIQ in and out.
    #[test]
    fn constants_and_colour() {
        assert!((NTSC_RATE - 14_318_181.818).abs() < 0.01);
        let a = alpha(NTSC_RATE, VhsSpeed::Sp.luma_cut());
        assert!((a - 0.5129).abs() < 1e-3, "{a}");
        assert_eq!(bgr2yiq([255, 255, 255]), [65_280, 0, 0]);
        for p in [[255, 0, 0], [12, 200, 90], [128, 128, 128]] {
            let [y, i, q] = bgr2yiq(p);
            let back = yiq2rgb(y, i, q);
            assert!((0..3).all(|c| (back[c] as i32 - p[c] as i32).abs() <= 2), "{p:?} -> {back:?}");
        }
    }
}
