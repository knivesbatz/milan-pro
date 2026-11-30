// SPDX-License-Identifier: GPL-3.0-only
//
// Milan VHS, an OFX plug-in for NTSC composite and VHS tape emulation. Provenance: joncampbell123/composite-video-
// simulator (GPL-2.0) -> zhuker/ntsc (its Python rewrite) -> JargeZ/ntscqt (a Qt application around that) -> this
// Rust port by the Milan Pro contributors. Licensed under the GNU General Public License version 3 only; see LICENSE
// beside Cargo.toml. This program comes with ABSOLUTELY NO WARRANTY.

//! A frame through the emulation (`ntsc`), whatever its size and pixel depth.
//!
//! Resolution: ntscqt renders a large source at 600 lines (`NtscApp.set_render_heigth`; `Renderer.prepare_frame`
//! resizes to that height and keeps the aspect, the width even and padded to a multiple of 4). The plug-in does the
//! same at its Render height (600 by default) whatever the picture's size, so its filters, which work in samples of a
//! scanline, give a 1080p, a 4K and a preview-sized picture the same look: the picture is box-filtered down (or
//! bilinear up) to the working size, processed, and scaled back with a bilinear filter. Alpha is kept from the source
//! as it was; transparent pixels go in as black.
//!
//! Determinism: ntscqt draws from one running generator; here every number is a function of the frame's seed (the
//! Seed parameter and the frame number) and its position (`ntsc`), and the head-switching point moves by Head switch
//! move speed per frame from the frame number. Any frame renders alone, in any order, on any number of threads, with
//! the same pixels.
//!
//! The camcorder date stamp (an addition of this port) is drawn on the working picture before the tape, so it smears
//! with it.
use crate::ntsc::{self, Frame};
use crate::par::par_bands;
use crate::params::{Values, frame_seed, settings};

/// A premultiplied RGBA pixel the plug-in reads and writes: 8 bits or 32-bit float a channel.
pub trait Pixel: Copy + Send + Sync {
    /// Straight RGB, 0..255 (black when transparent).
    fn straight255(self) -> [f32; 3];
    /// Straight RGB `c` (0..255) premultiplied by `src`'s alpha, which it keeps.
    fn under(c: [f32; 3], src: Self) -> Self;
}

impl Pixel for [u8; 4] {
    fn straight255(self) -> [f32; 3] {
        let a = self[3] as f32;
        if a <= 0.0 { [0.0; 3] } else { [self[0] as f32 / a * 255.0, self[1] as f32 / a * 255.0, self[2] as f32 / a * 255.0] }
    }

    fn under(c: [f32; 3], src: Self) -> Self {
        let a = src[3] as f32;
        let q = |v: f32| (v / 255.0).clamp(0.0, 1.0) * a + 0.5;
        [q(c[0]) as u8, q(c[1]) as u8, q(c[2]) as u8, src[3]]
    }
}

impl Pixel for [f32; 4] {
    fn straight255(self) -> [f32; 3] {
        let a = self[3];
        if a <= 0.0 { [0.0; 3] } else { [self[0] / a * 255.0, self[1] / a * 255.0, self[2] / a * 255.0] }
    }

    fn under(c: [f32; 3], src: Self) -> Self {
        let a = src[3].clamp(0.0, 1.0);
        let q = |v: f32| (v / 255.0).clamp(0.0, 1.0) * a;
        [q(c[0]), q(c[1]), q(c[2]), src[3]]
    }
}

/// Where a picture's rows are: `stride` pixels apart, the top row first (`bottom_up` false) or last (OFX's order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: usize,
    pub h: usize,
    pub stride: usize,
    pub bottom_up: bool,
}

impl Layout {
    /// Rows of `w` pixels one after another, the top row first.
    pub fn packed(w: usize, h: usize) -> Layout {
        Layout { w, h, stride: w, bottom_up: false }
    }

    /// The memory row of picture row `y` (0 at the top), and back.
    fn row(&self, y: usize) -> usize {
        if self.bottom_up { self.h - 1 - y } else { y }
    }

    /// Pixels the layout covers: every row's stride but the last row's width.
    pub fn len(&self) -> usize {
        if self.h == 0 { 0 } else { self.stride * (self.h - 1) + self.w }
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
}

/// The working size for a `w` x `h` picture at `lines` (`resize_to_height`, then padded to a multiple of 4):
/// (width, padded width, height).
pub fn working_size(w: usize, h: usize, lines: f64) -> (usize, usize, usize) {
    let lh = ((lines.round().max(0.0) as usize).max(8) / 2) * 2;
    let lw = (((w as f64 * (lh as f64 / h.max(1) as f64)) as usize) / 2 * 2).max(8);
    (lw, lw.div_ceil(4) * 4, lh)
}

/// The frame number at OFX time `t` (frames): the whole number when within float error of one, else its floor.
pub fn frame_at(t: f64) -> i64 {
    let r = t.round();
    if (t - r).abs() < 1e-3 { r as i64 } else { t.floor() as i64 }
}

/// The emulation of `src` (laid out as `at`) at frame `frame` with values `v`, into `dst` (laid out as `out`, the
/// same size), on up to `k` threads.
pub fn apply<P: Pixel>(src: &[P], at: Layout, dst: &mut [P], out: Layout, v: &Values, frame: i64, k: usize) {
    let (w, h) = (at.w, at.h);
    assert!(out.w == w && out.h == h && src.len() >= at.len() && dst.len() >= out.len(), "source and output differ");
    if w == 0 || h == 0 {
        return;
    }
    let (lw, pw, lh) = working_size(w, h, v.get("render_height"));
    let px = |x: usize, y: usize| src[at.row(y) * at.stride + x];
    // Down to the working size (straight colour; transparent is black), rounded to 8 bits as ntscqt's frames are.
    let down = across(w, h, lw, k, |y, x| px(x, y).straight255());
    let mut frame_px = Frame { w: pw, h: lh, px: vec![[0; 3]; pw * lh] };
    along(&down, lw, h, lh, &mut frame_px.px, Layout::packed(pw, lh), k, |_, line, row| {
        for (x, o) in row.iter_mut().enumerate() {
            // `expand_to_4width`: the padding mirrors the last columns.
            let sx = if x < lw { x } else { 2 * lw - 1 - x };
            *o = line[sx].map(|v| (v + 0.5).clamp(0.0, 255.0) as u8);
        }
    });
    if v.on("stamp") {
        stamp(&mut frame_px, lw, &v.text);
    }
    ntsc::apply_main_effect(&settings(v, frame), &mut frame_px, frame_seed(v, frame), k);
    // Back to the picture's size, under the source's alpha.
    let fp = &frame_px.px;
    let up = across(lw, lh, w, k, |y, x| fp[y * pw + x].map(|v| v as f32));
    along(&up, w, lh, h, &mut dst[..out.len()], out, k, |y, line, row| {
        for (x, (o, c)) in row.iter_mut().zip(line).enumerate() {
            *o = P::under(*c, px(x, y));
        }
    });
}

/// The camcorder date stamp: `text` in 5 x 7 glyphs at the bottom left, near white.
fn stamp(f: &mut Frame, lw: usize, text: &str) {
    let hf = f.h as f32;
    let s = ((hf / 110.0).round() as usize).max(1);
    let (x0, y0) = ((0.05 * hf).round() as usize, (hf - 0.07 * hf - 7.0 * s as f32).round().max(0.0) as usize);
    for (n, ch) in text.to_uppercase().chars().take(28).enumerate() {
        for (row, bits) in glyph(ch).iter().enumerate() {
            for c in 0..5 {
                if bits >> (4 - c) & 1 == 0 {
                    continue;
                }
                for dy in 0..s {
                    for dx in 0..s {
                        let (x, y) = (x0 + (n * 6 + c) * s + dx, y0 + row * s + dy);
                        if x < lw && y < f.h {
                            let p = &mut f.px[y * f.w + x];
                            let to = [255.0, 255.0, 216.75];
                            *p = std::array::from_fn(|i| (p[i] as f32 + (to[i] - p[i] as f32) * 0.9).round() as u8);
                        }
                    }
                }
            }
        }
    }
}

/// A 5 x 7 glyph (rows, the leftmost column the high bit); unknown characters are blank. The font of Milan Pro's own
/// former VHS (Classic) date stamp (it was in `mvfx/looks.rs`, MIT, by the same contributors).
fn glyph(c: char) -> [u8; 7] {
    const DIGITS: [[u8; 7]; 10] = [
        [14, 17, 19, 21, 25, 17, 14],
        [4, 12, 4, 4, 4, 4, 14],
        [14, 17, 1, 2, 4, 8, 31],
        [31, 2, 4, 2, 1, 17, 14],
        [2, 6, 10, 18, 31, 2, 2],
        [31, 16, 30, 1, 1, 17, 14],
        [6, 8, 16, 30, 17, 17, 14],
        [31, 1, 2, 4, 8, 8, 8],
        [14, 17, 17, 14, 17, 17, 14],
        [14, 17, 17, 15, 1, 2, 12],
    ];
    const LETTERS: [[u8; 7]; 26] = [
        [14, 17, 17, 31, 17, 17, 17],
        [30, 17, 17, 30, 17, 17, 30],
        [14, 17, 16, 16, 16, 17, 14],
        [28, 18, 17, 17, 17, 18, 28],
        [31, 16, 16, 30, 16, 16, 31],
        [31, 16, 16, 30, 16, 16, 16],
        [14, 17, 16, 23, 17, 17, 15],
        [17, 17, 17, 31, 17, 17, 17],
        [14, 4, 4, 4, 4, 4, 14],
        [7, 2, 2, 2, 2, 18, 12],
        [17, 18, 20, 24, 20, 18, 17],
        [16, 16, 16, 16, 16, 16, 31],
        [17, 27, 21, 21, 17, 17, 17],
        [17, 17, 25, 21, 19, 17, 17],
        [14, 17, 17, 17, 17, 17, 14],
        [30, 17, 17, 30, 16, 16, 16],
        [14, 17, 17, 17, 21, 18, 13],
        [30, 17, 17, 30, 20, 18, 17],
        [15, 16, 16, 14, 1, 1, 30],
        [31, 4, 4, 4, 4, 4, 4],
        [17, 17, 17, 17, 17, 17, 14],
        [17, 17, 17, 17, 17, 10, 4],
        [17, 17, 17, 21, 21, 21, 10],
        [17, 17, 10, 4, 10, 17, 17],
        [17, 17, 17, 10, 4, 4, 4],
        [31, 1, 2, 4, 8, 16, 31],
    ];
    match c {
        '0'..='9' => DIGITS[c as usize - '0' as usize],
        'A'..='Z' => LETTERS[c as usize - 'A' as usize],
        ':' => [0, 12, 12, 0, 12, 12, 0],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '/' => [0, 1, 2, 4, 8, 16, 0],
        '>' => [16, 24, 28, 30, 28, 24, 16],
        _ => [0; 7],
    }
}

/// One axis of a resize: each output's first input and weights (a box over the footprint when shrinking, linear
/// between centres when growing; edges repeated).
fn weights(sn: usize, dn: usize) -> Vec<(usize, Vec<f32>)> {
    let s = sn as f64 / dn as f64;
    (0..dn)
        .map(|d| {
            if s > 1.0 {
                let (a, b) = (d as f64 * s, (d as f64 + 1.0) * s);
                let first = a.floor() as usize;
                let last = (b.ceil() as usize).min(sn);
                let ws = (first..last).map(|i| ((b.min(i as f64 + 1.0) - a.max(i as f64)) / s) as f32).collect();
                (first, ws)
            } else {
                let x = ((d as f64 + 0.5) * s - 0.5).clamp(0.0, (sn - 1) as f64);
                let i = x.floor() as usize;
                let t = (x - i as f64) as f32;
                if i + 1 < sn { (i, vec![1.0 - t, t]) } else { (i, vec![1.0]) }
            }
        })
        .collect()
}

/// The first half of a resize: each of the `sh` lines of `at(y, x)` (`sw` wide) resized across to `dw`.
fn across(sw: usize, sh: usize, dw: usize, k: usize, at: impl Fn(usize, usize) -> [f32; 3] + Sync) -> Vec<[f32; 3]> {
    let wx = weights(sw, dw);
    let mut tmp = vec![[0.0f32; 3]; sh * dw];
    par_bands(&mut tmp, dw, 1, k, |r0, band| {
        for (j, row) in band.chunks_mut(dw).enumerate() {
            for (o, (first, ws)) in row.iter_mut().zip(&wx) {
                let mut acc = [0.0f32; 3];
                for (i, wt) in ws.iter().enumerate() {
                    let p = at(r0 + j, first + i);
                    acc = std::array::from_fn(|c| acc[c] + p[c] * wt);
                }
                *o = acc;
            }
        }
    });
    tmp
}

/// The second half: the `sh` lines of `tmp` (`dw` wide) resized along to `dh` lines, each handed to `put` with its
/// picture row and its row of `out` (laid out as `lay`).
#[allow(clippy::too_many_arguments)] // the two halves of one resize; a struct would only rename them
fn along<T: Send>(
    tmp: &[[f32; 3]],
    dw: usize,
    sh: usize,
    dh: usize,
    out: &mut [T],
    lay: Layout,
    k: usize,
    put: impl Fn(usize, &[[f32; 3]], &mut [T]) + Sync,
) {
    let wy = weights(sh, dh);
    par_bands(out, lay.stride, 1, k, |m0, band| {
        let mut line = vec![[0.0f32; 3]; dw];
        for (j, row) in band.chunks_mut(lay.stride).enumerate() {
            // The memory row's picture row (its own inverse).
            let y = lay.row(m0 + j);
            let (first, ws) = &wy[y];
            line.fill([0.0; 3]);
            for (i, wt) in ws.iter().enumerate() {
                let src = &tmp[(first + i) * dw..(first + i + 1) * dw];
                for (o, p) in line.iter_mut().zip(src) {
                    *o = std::array::from_fn(|c| o[c] + p[c] * wt);
                }
            }
            let n = lay.w.min(row.len());
            put(y, &line, &mut row[..n]);
        }
    });
}

/// `src` (`sw` x `sh`) resized to `dw` x `dh`.
#[cfg(test)]
fn resample(src: &[[f32; 3]], sw: usize, sh: usize, dw: usize, dh: usize, k: usize) -> Vec<[f32; 3]> {
    let tmp = across(sw, sh, dw, k, |y, x| src[y * sw + x]);
    let mut out = vec![[0.0f32; 3]; dw * dh];
    along(&tmp, dw, sh, dh, &mut out, Layout::packed(dw, dh), k, |_, line, row| row.copy_from_slice(line));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    type Img = (usize, usize, Vec<[u8; 4]>);

    /// Colour bars over a gradient, with a sharp-edged box: `w` x `h`, the same picture at any size.
    fn picture(w: usize, h: usize) -> Img {
        let px = (0..w * h)
            .map(|n| {
                let (x, y) = (n % w, n / w);
                let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                let bars = [[235, 235, 16], [16, 235, 235], [16, 235, 16], [235, 16, 235], [235, 16, 16], [16, 16, 235]];
                let c = if v < 0.5 { bars[(u * 6.0) as usize % 6] } else { [(u * 255.0) as u8; 3] };
                let c = if (0.6..0.8).contains(&u) && (0.6..0.8).contains(&v) { [250, 250, 250] } else { c };
                [c[0], c[1], c[2], 255]
            })
            .collect();
        (w, h, px)
    }

    fn eval(preset: &str, seed: f64) -> Values {
        let mut v = Values::preset(preset).unwrap_or_else(|| panic!("preset {preset}"));
        v.set("seed", seed);
        v
    }

    fn run(img: &Img, v: &Values, frame: i64, k: usize) -> Vec<[u8; 4]> {
        let mut out = img.2.clone();
        apply(&img.2, Layout::packed(img.0, img.1), &mut out, Layout::packed(img.0, img.1), v, frame, k);
        out
    }

    fn fnv(px: &[[u8; 4]]) -> u64 {
        px.iter().flatten().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
    }

    /// The same frame twice, on one thread and on several, and reached after other frames or alone: the same pixels.
    #[test]
    fn frames_are_deterministic() {
        let pic = picture(320, 180);
        for preset in ["Camcorder 2003", "Worn Tape", "Noisy S-Video", "Rental Tape"] {
            let e = eval(preset, 3.0);
            let a = run(&pic, &e, 7, 1);
            assert!(a == run(&pic, &e, 7, 1), "{preset}: the same frame twice");
            assert!(a == run(&pic, &e, 7, 4), "{preset}: on four threads");
            assert!(a != pic.2, "{preset} changes the picture");
            // Sequential frames 0..7 then 7 again, against 7 alone (above).
            let mut last = None;
            for n in 0..=7 {
                last = Some(run(&pic, &e, n, 3));
            }
            assert!(last.unwrap() == a, "{preset}: frame 7 after 0..6 is frame 7 alone");
            assert!(run(&pic, &e, 8, 2) != a, "{preset}: the next frame has new noise");
            assert!(run(&pic, &eval(preset, 4.0), 7, 2) != a, "{preset}: another seed, other noise");
        }
    }

    /// A fixed picture, preset, seed and frame give fixed pixels: the hashes the port had in Milan Pro's engine
    /// (a change in the port shows up here).
    #[test]
    fn a_fixed_frame_has_a_fixed_hash() {
        let pic = picture(320, 180);
        let got: Vec<u64> = ["Default", "Camcorder 2003", "Noisy S-Video", "Clean S-Video", "Rental Tape", "Noisy Composite"]
            .iter()
            .map(|p| fnv(&run(&pic, &eval(p, 5.0), 12, 2)))
            .collect();
        assert_eq!(got, HASHES.to_vec(), "{got:#x?}");
    }

    /// FNV-1a of the frames above (x86-64 Windows: `f64::sin` and friends come from its C runtime).
    const HASHES: [u64; 6] =
        [0x47fc_c5eb_3871_86bf, 0x9060_f13d_cf24_cd04, 0x9324_d02d_4492_6de9, 0xd92a_81fc_4f41_b2a1, 0xcae5_7ddf_e393_3e0b, 0xacd9_bab1_2492_6695];

    /// The look does not depend on the picture's size: a 4K and a 1080p frame (and a 640 x 360 preview) come out the
    /// same once brought to one size.
    #[test]
    fn the_look_is_resolution_independent() {
        let e = eval("Rental Tape", 1.0);
        let small = |w: usize, h: usize, px: &[[u8; 4]]| {
            let src: Vec<[f32; 3]> = px.iter().map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
            resample(&src, w, h, 320, 180, 4)
        };
        let base = small(1920, 1080, &run(&picture(1920, 1080), &e, 3, 6));
        for (w, h) in [(3840, 2160), (640, 360)] {
            let other = small(w, h, &run(&picture(w, h), &e, 3, 6));
            let mean = base.iter().zip(&other).map(|(a, b)| (0..3).map(|c| (a[c] - b[c]).abs()).sum::<f32>()).sum::<f32>() / (base.len() * 3) as f32;
            assert!(mean < 6.0, "{w} x {h} against 1080p: mean difference {mean}");
        }
    }

    /// The working size: ntscqt's `resize_to_height` and its padding to a multiple of 4.
    #[test]
    fn working_sizes() {
        assert_eq!(working_size(1920, 1080, 600.0), (1066, 1068, 600));
        assert_eq!(working_size(3840, 2160, 600.0), (1066, 1068, 600));
        assert_eq!(working_size(720, 480, 480.0), (720, 720, 480));
        assert_eq!(working_size(160, 90, 600.0), (1066, 1068, 600));
    }

    /// A flat grey through the defaults stays near that grey, and alpha is kept.
    #[test]
    fn grey_stays_grey_and_alpha_is_kept() {
        let mut pic: Img = (256, 144, vec![[128, 128, 128, 255]; 256 * 144]);
        pic.2[0] = [0, 0, 0, 0];
        let out = run(&pic, &eval("Default", 0.0), 0, 2);
        let mid = out[72 * 256 + 128];
        assert!(mid.iter().take(3).all(|&c| (118..=138).contains(&c)) && mid[3] == 255, "{mid:?}");
        assert_eq!(out[0][3], 0);
    }

    /// The date stamp appears only when on, near white at the bottom left.
    #[test]
    fn the_stamp_is_an_option() {
        let pic: Img = (640, 360, vec![[20, 20, 60, 255]; 640 * 360]);
        let mut e = eval("Default", 0.0);
        let off = run(&pic, &e, 0, 2);
        e.set("stamp", 1.0);
        let on = run(&pic, &e, 0, 2);
        let bright = |px: &[[u8; 4]]| px.iter().filter(|p| p[0] > 150).count();
        assert_eq!(bright(&off), 0);
        assert!(bright(&on) > 100, "the stamp shows");
    }

    /// OFX's row order (the bottom row first) and padded rows give the same picture as top-first packed rows; a float
    /// frame of the same picture comes out within an 8-bit step of the 8-bit one.
    #[test]
    fn layouts_and_depths_agree() {
        let pic = picture(200, 120);
        let e = eval("Camcorder 2003", 2.0);
        let want = run(&pic, &e, 5, 3);
        let (w, h, stride) = (200, 120, 203);
        let lay = Layout { w, h, stride, bottom_up: true };
        let mut flipped = vec![[0u8; 4]; lay.len()];
        for y in 0..h {
            flipped[lay.row(y) * stride..][..w].copy_from_slice(&pic.2[y * w..][..w]);
        }
        let mut out = vec![[9u8; 4]; lay.len()];
        apply(&flipped, lay, &mut out, lay, &e, 5, 3);
        for y in 0..h {
            assert!(out[lay.row(y) * stride..][..w] == want[y * w..][..w], "row {y}");
        }
        let float: Vec<[f32; 4]> = pic.2.iter().map(|p| p.map(|v| v as f32 / 255.0)).collect();
        let mut fo = float.clone();
        apply(&float, Layout::packed(w, h), &mut fo, Layout::packed(w, h), &e, 5, 3);
        let worst = fo.iter().zip(&want).flat_map(|(f, b)| (0..4).map(move |c| (f[c] * 255.0 - b[c] as f32).abs())).fold(0.0f32, f32::max);
        assert!(worst <= 1.0, "float against 8-bit: {worst}");
    }

    /// OFX time to frame numbers: whole frames despite float error, else the frame the time falls in.
    #[test]
    fn frames_from_ofx_time() {
        assert_eq!([frame_at(7.0), frame_at(6.999_999_5), frame_at(7.000_000_4), frame_at(7.5), frame_at(-0.0)], [7, 7, 7, 7, 0]);
    }

    /// Milliseconds per frame at 1080p and 960 x 540 on the machine's threads, per preset, 8-bit and float.
    /// `cargo test --release -- --ignored --nocapture vhs_timing`
    #[test]
    #[ignore]
    fn vhs_timing() {
        let k = crate::par::threads();
        for (w, h) in [(1920, 1080), (960, 540)] {
            let pic = picture(w, h);
            let float: Vec<[f32; 4]> = pic.2.iter().map(|p| p.map(|v| v as f32 / 255.0)).collect();
            for preset in ["Default", "Camcorder 2003", "Noisy S-Video", "Rental Tape", "Noisy Composite"] {
                let e = eval(preset, 0.0);
                run(&pic, &e, 3, k);
                let n = 10;
                let t = std::time::Instant::now();
                for _ in 0..n {
                    std::hint::black_box(run(&pic, &e, 3, k));
                }
                let byte = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
                let mut fo = float.clone();
                let t = std::time::Instant::now();
                for _ in 0..n {
                    apply(&float, Layout::packed(w, h), &mut fo, Layout::packed(w, h), &e, 3, k);
                }
                let fl = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
                println!("vhs {w}x{h} {preset}: {byte:.1} ms 8-bit, {fl:.1} ms float, on {k} threads");
            }
        }
    }
}
