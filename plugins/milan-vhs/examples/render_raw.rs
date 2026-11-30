// SPDX-License-Identifier: GPL-2.0-only
//
// Milan VHS, an OFX plug-in for NTSC composite and VHS tape emulation. Provenance: joncampbell123/composite-video-
// simulator (https://github.com/joncampbell123/composite-video-simulator, GPL-2.0) -> zhuker/ntsc
// (https://github.com/zhuker/ntsc, its Python rewrite, labelled Apache-2.0) -> JargeZ/ntscqt
// (https://github.com/JargeZ/ntscqt, a Qt application around that, labelled Apache-2.0) -> this Rust port by the Milan
// Pro contributors. Licensed under the GNU General Public License version 2 only; see LICENSE beside Cargo.toml. This
// program comes with ABSOLUTELY NO WARRANTY.

//! The plug-in's own CPU output for one frame, without a host: Milan Pro's end-to-end test compares what its plug-in
//! host renders with this.
//!
//! `render_raw <width> <height> <frame> <preset> <in> <out> [key=value ...]`: `<in>` and `<out>` are premultiplied
//! RGBA pixels, top row first, as 32-bit little-endian floats (`.f32`) or bytes (any other extension); `key=value` sets
//! a parameter after the preset (`stamp_text=...` the stamp's text).
use milan_vhs::params::Values;
use milan_vhs::vhs::{Layout, Pixel, apply};

fn run<P: Pixel + Default>(
    input: &[u8],
    size: usize,
    w: usize,
    h: usize,
    frame: i64,
    v: &Values,
    read: fn(&[u8]) -> P,
    write: fn(P, &mut Vec<u8>),
) -> Vec<u8> {
    let src: Vec<P> = input.chunks_exact(size).map(read).collect();
    assert_eq!(src.len(), w * h, "the input holds {} pixels, not {w} x {h}", src.len());
    let mut dst = vec![P::default(); w * h];
    apply(&src, Layout::packed(w, h), &mut dst, Layout::packed(w, h), v, frame, milan_vhs::par::threads());
    let mut out = Vec::with_capacity(input.len());
    dst.into_iter().for_each(|p| write(p, &mut out));
    out
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 6 {
        println!("render_raw <width> <height> <frame> <preset> <in> <out> [key=value ...]");
        std::process::exit(2);
    }
    let num = |s: &str| s.parse::<i64>().unwrap_or_else(|_| panic!("not a number: {s}"));
    let (w, h, frame) = (num(&a[0]) as usize, num(&a[1]) as usize, num(&a[2]));
    let mut v = Values::preset(&a[3]).unwrap_or_else(|| panic!("no preset {}", a[3]));
    for kv in &a[6..] {
        let (k, x) = kv.split_once('=').unwrap_or_else(|| panic!("not key=value: {kv}"));
        if k == "stamp_text" {
            v.text = x.to_string();
        } else {
            v.set(k, x.parse().unwrap_or_else(|_| panic!("not a number: {x}")));
        }
    }
    let input = std::fs::read(&a[4]).expect("the input file");
    let out = if a[4].ends_with(".f32") {
        run::<[f32; 4]>(
            &input,
            16,
            w,
            h,
            frame,
            &v,
            |b| std::array::from_fn(|i| f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]])),
            |p, o| p.iter().for_each(|x| o.extend_from_slice(&x.to_le_bytes())),
        )
    } else {
        run::<[u8; 4]>(&input, 4, w, h, frame, &v, |b| [b[0], b[1], b[2], b[3]], |p, o| o.extend_from_slice(&p))
    };
    std::fs::write(&a[5], out).expect("the output file");
}
