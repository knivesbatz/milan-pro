// SPDX-License-Identifier: GPL-2.0-only
//
// Milan VHS, an OFX plug-in for NTSC composite and VHS tape emulation. Provenance: joncampbell123/composite-video-
// simulator (https://github.com/joncampbell123/composite-video-simulator, GPL-2.0) -> zhuker/ntsc
// (https://github.com/zhuker/ntsc, its Python rewrite, labelled Apache-2.0) -> JargeZ/ntscqt
// (https://github.com/JargeZ/ntscqt, a Qt application around that, labelled Apache-2.0) -> this Rust port by the Milan
// Pro contributors. Licensed under the GNU General Public License version 2 only; see LICENSE beside Cargo.toml. This
// program comes with ABSOLUTELY NO WARRANTY.

//! A small FFT for the VHS plug-in's ringing (`ntsc`): radix-2 complex transforms in f32 (the precision of the
//! OpenCV DFT the original uses), Bluestein's chirp transform for other lengths, and the plans cached by length.
//! Transforms are unnormalised; the caller scales.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C {
    pub re: f32,
    pub im: f32,
}

impl C {
    pub const ZERO: C = C { re: 0.0, im: 0.0 };

    pub const fn new(re: f32, im: f32) -> C {
        C { re, im }
    }

    #[inline]
    pub fn mul(self, o: C) -> C {
        C { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }

    #[inline]
    pub fn conj(self) -> C {
        C { re: self.re, im: -self.im }
    }

    #[inline]
    pub fn scale(self, s: f32) -> C {
        C { re: self.re * s, im: self.im * s }
    }
}

/// A radix-2 transform of a power-of-two length, on split real and imaginary arrays (so the butterflies of a stage
/// run over contiguous memory and vectorise).
pub struct Pow2 {
    n: usize,
    rev: Vec<u32>,
    /// Each stage's twiddles in turn (stage of span s: e^(-2 pi i j / s) for j < s/2), and the imaginary parts negated
    /// (the inverse's).
    tw_re: Vec<f32>,
    tw_im: Vec<f32>,
    tw_im_inv: Vec<f32>,
}

impl Pow2 {
    fn new(n: usize) -> Pow2 {
        assert!(n.is_power_of_two());
        let bits = n.trailing_zeros();
        let rev = (0..n as u32).map(|i| if bits == 0 { 0 } else { i.reverse_bits() >> (32 - bits) }).collect();
        let (mut tw_re, mut tw_im) = (Vec::with_capacity(n), Vec::with_capacity(n));
        let mut s = 2;
        while s <= n {
            for j in 0..s / 2 {
                let a = -2.0 * std::f64::consts::PI * j as f64 / s as f64;
                tw_re.push(a.cos() as f32);
                tw_im.push(a.sin() as f32);
            }
            s *= 2;
        }
        let tw_im_inv = tw_im.iter().map(|v| -v).collect();
        Pow2 { n, rev, tw_re, tw_im, tw_im_inv }
    }

    pub fn size(&self) -> usize {
        self.n
    }

    /// In place on `re` and `im` (`n` each); `inverse` uses the conjugate twiddles (no 1/n).
    pub fn run_split(&self, re: &mut [f32], im: &mut [f32], inverse: bool) {
        let n = self.n;
        assert!(re.len() == n && im.len() == n);
        for (i, &r) in self.rev.iter().enumerate().take(n) {
            let j = r as usize;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        // The first two stages as one radix-4 pass (twiddles 1 and -i or +i).
        let (mut s, mut off) = (2, 0);
        if n >= 4 {
            let sign = if inverse { -1.0 } else { 1.0 };
            for (br, bi) in re.chunks_exact_mut(4).zip(im.chunks_exact_mut(4)) {
                let (a0r, a0i, a1r, a1i) = (br[0] + br[1], bi[0] + bi[1], br[0] - br[1], bi[0] - bi[1]);
                let (a2r, a2i, a3r, a3i) = (br[2] + br[3], bi[2] + bi[3], br[2] - br[3], bi[2] - bi[3]);
                // a3 times -i (forward) or +i (inverse).
                let (t3r, t3i) = (sign * a3i, -sign * a3r);
                (br[0], bi[0], br[2], bi[2]) = (a0r + a2r, a0i + a2i, a0r - a2r, a0i - a2i);
                (br[1], bi[1], br[3], bi[3]) = (a1r + t3r, a1i + t3i, a1r - t3r, a1i - t3i);
            }
            (s, off) = (8, 3);
        }
        let tw_im_all = if inverse { &self.tw_im_inv } else { &self.tw_im };
        while s <= n {
            let half = s / 2;
            let (twr, twi) = (&self.tw_re[off..off + half], &tw_im_all[off..off + half]);
            for (br, bi) in re.chunks_exact_mut(s).zip(im.chunks_exact_mut(s)) {
                let (ur, vr) = br.split_at_mut(half);
                let (ui, vi) = bi.split_at_mut(half);
                let it = ur.iter_mut().zip(ui.iter_mut()).zip(vr.iter_mut().zip(vi.iter_mut())).zip(twr.iter().zip(twi));
                for (((ur, ui), (vr, vi)), (wr, wi)) in it {
                    let tr = *vr * wr - *vi * wi;
                    let ti = *vr * wi + *vi * wr;
                    *vr = *ur - tr;
                    *vi = *ui - ti;
                    *ur += tr;
                    *ui += ti;
                }
            }
            off += half;
            s *= 2;
        }
    }

    /// `run_split` on interleaved values.
    pub fn run(&self, a: &mut [C], inverse: bool) {
        let mut re: Vec<f32> = a.iter().map(|v| v.re).collect();
        let mut im: Vec<f32> = a.iter().map(|v| v.im).collect();
        self.run_split(&mut re, &mut im, inverse);
        for ((v, r), i) in a.iter_mut().zip(re).zip(im) {
            *v = C::new(r, i);
        }
    }
}

/// A transform of any length: radix-2 when it is a power of two, else Bluestein's over a radix-2 one.
pub struct Dft {
    n: usize,
    fft: Arc<Pow2>,
    /// Bluestein: the chirp e^(-pi i j^2 / n) and the transform of its conjugate filter; empty for a power of two.
    chirp: Vec<C>,
    filt: Vec<C>,
}

impl Dft {
    fn new(n: usize) -> Dft {
        if n.is_power_of_two() {
            return Dft { n, fft: pow2(n), chirp: Vec::new(), filt: Vec::new() };
        }
        let m = (2 * n - 1).next_power_of_two();
        let fft = pow2(m);
        let chirp: Vec<C> = (0..n)
            .map(|j| {
                // j^2 mod 2n keeps the angle small (and exact) for long transforms.
                let q = (j as u64 * j as u64) % (2 * n as u64);
                let a = -std::f64::consts::PI * q as f64 / n as f64;
                C::new(a.cos() as f32, a.sin() as f32)
            })
            .collect();
        let mut filt = vec![C::ZERO; m];
        filt[0] = chirp[0].conj();
        for j in 1..n {
            filt[j] = chirp[j].conj();
            filt[m - j] = chirp[j].conj();
        }
        fft.run(&mut filt, false);
        Dft { n, fft, chirp, filt }
    }

    /// In place over `x` (`n` long); `scratch` is reused between calls.
    pub fn run(&self, x: &mut [C], inverse: bool, scratch: &mut Vec<C>) {
        debug_assert_eq!(x.len(), self.n);
        if self.chirp.is_empty() {
            self.fft.run(x, inverse);
            return;
        }
        // The inverse is the conjugate of the forward transform of the conjugate.
        let m = self.fft.size();
        scratch.clear();
        scratch.resize(m, C::ZERO);
        for (j, v) in x.iter().enumerate() {
            let v = if inverse { v.conj() } else { *v };
            scratch[j] = v.mul(self.chirp[j]);
        }
        self.fft.run(scratch, false);
        for (s, f) in scratch.iter_mut().zip(&self.filt) {
            *s = s.mul(*f);
        }
        self.fft.run(scratch, true);
        let inv_m = 1.0 / m as f32;
        for (k, v) in x.iter_mut().enumerate() {
            let r = scratch[k].mul(self.chirp[k]).scale(inv_m);
            *v = if inverse { r.conj() } else { r };
        }
    }
}

/// The radix-2 plan of length `n` (a power of two), made once.
pub fn pow2(n: usize) -> Arc<Pow2> {
    static PLANS: Mutex<Option<HashMap<usize, Arc<Pow2>>>> = Mutex::new(None);
    let mut g = PLANS.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).entry(n).or_insert_with(|| Arc::new(Pow2::new(n))).clone()
}

/// The plan of length `n`, made once.
pub fn dft(n: usize) -> Arc<Dft> {
    static PLANS: Mutex<Option<HashMap<usize, Arc<Dft>>>> = Mutex::new(None);
    if let Some(d) = PLANS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&n)) {
        return d.clone();
    }
    // Made outside the lock: a Bluestein plan asks `pow2` for its own.
    let d = Arc::new(Dft::new(n));
    PLANS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry(n).or_insert(d).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(x: &[C], inverse: bool) -> Vec<C> {
        let n = x.len();
        let sign = if inverse { 1.0 } else { -1.0 };
        (0..n)
            .map(|k| {
                let (mut re, mut im) = (0.0f64, 0.0f64);
                for (j, v) in x.iter().enumerate() {
                    let a = sign * 2.0 * std::f64::consts::PI * ((j * k) % n) as f64 / n as f64;
                    re += v.re as f64 * a.cos() - v.im as f64 * a.sin();
                    im += v.re as f64 * a.sin() + v.im as f64 * a.cos();
                }
                C::new(re as f32, im as f32)
            })
            .collect()
    }

    #[test]
    fn transforms_match_the_definition() {
        for n in [1, 2, 8, 64, 3, 12, 150, 267, 300] {
            let x: Vec<C> = (0..n).map(|i| C::new(((i * 37 % 11) as f32) - 5.0, ((i * 13 % 7) as f32) * 0.5)).collect();
            for inverse in [false, true] {
                let mut y = x.clone();
                dft(n).run(&mut y, inverse, &mut Vec::new());
                let want = naive(&x, inverse);
                let scale = want.iter().map(|v| v.re.abs().max(v.im.abs())).fold(1.0f32, f32::max);
                for (a, b) in y.iter().zip(&want) {
                    assert!((a.re - b.re).abs() < 2e-5 * scale * n as f32 && (a.im - b.im).abs() < 2e-5 * scale * n as f32, "n {n}");
                }
            }
        }
    }
}
