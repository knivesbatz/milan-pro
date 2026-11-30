//! MVFX optics: fisheye and punch lenses, zoom and motion blurs, camera shake. Kernels are mirrored in
//! `gpu/mvfx_optics.wgsl`.
use crate::Rgba8;
use super::pm::{self, Img, M, fw, hash3, pack, rnd};
use super::{Kernel, Src, Step, k};
use crate::composite::Affine;
use crate::plugins::FxEval;

/// R50: the rows live in `milan-core` (`plugins::mvfx::optics`).
pub use crate::plugins::mvfx::optics::PLUGINS;

pub const TEMPORAL: &[&str] = &["milan.fx.camera_shake"];
#[cfg(test)]
pub const BLURS: &[&str] = &["milan.fx.radial_blur", "milan.fx.linear_blur"];

pub static KERNELS: &[(&str, Kernel)] = &[("lens", k_lens), ("radial_blur", k_radial_blur), ("linear_blur", k_linear_blur)];

/// The lens kernel's settings: centre, radii, amount, mode (0 Spherize, 1 Pinch/Punch).
fn lens_m(e: &FxEval, wf: f32, hf: f32, mode: i32) -> M {
    let mut m = M::default();
    let rx = (e.f("sh") * wf / 2.0).max(1.0);
    let ry = if e.on("proportional") { rx } else { (e.f("sv") * hf / 2.0).max(1.0) };
    m.f[0] = [e.f("x") * wf, e.f("y") * hf, 1.0 / rx, 1.0 / ry];
    m.f[1] = [e.f("amount"), 0.0, 0.0, 0.0];
    m.i[0] = mode;
    m
}

/// Radial Blur's sample positions (fractions toward the centre) and weights, `n` of each.
fn radial_data(ty: usize, n: usize) -> Vec<f32> {
    let mut d = Vec::with_capacity(2 * n);
    let wts: Vec<f32> = (0..n).map(|i| if ty == 2 { (-(i as f32 / n as f32).powi(2) * 3.0).exp() } else { 1.0 }).collect();
    let total: f32 = wts.iter().sum();
    for (i, w) in wts.iter().enumerate() {
        d.push(i as f32 / (n - 1) as f32);
        d.push(w / total);
    }
    d
}

pub fn recipe(e: &FxEval, w: usize, h: usize) -> Option<Vec<Step>> {
    let (wf, hf) = (w as f32, h as f32);
    let one = |entry, m, data| vec![k(entry, m, data, Src::In(0), Src::In(0))];
    Some(match e.id {
        "milan.fx.spherize" => one("lens", lens_m(e, wf, hf, 0), vec![]),
        "milan.fx.pinch_punch" => one("lens", lens_m(e, wf, hf, 1), vec![]),
        "milan.fx.radial_blur" => {
            const N: usize = 24;
            let ty = e.i("type");
            let mut m = M::default();
            m.i = [ty as i32, N as i32, 0, 0];
            let s = e.f("strength");
            m.f[0] = [e.f("x") * wf, e.f("y") * hf, if ty == 1 { s * 0.08 * hf } else { s * 0.5 }, 0.0];
            one("radial_blur", m, pm::fwords(&radial_data(ty, N)))
        }
        "milan.fx.linear_blur" => {
            const N: usize = 24;
            let (s, c) = e.f("angle").to_radians().sin_cos();
            let len = e.f("amount") * 0.25 * hf;
            let mut d = Vec::with_capacity(2 * N);
            for i in 0..N {
                let t = (i as f32 / (N - 1) as f32 - 0.5) * len;
                d.extend([c * t, s * t]);
            }
            let mut m = M::default();
            m.i[0] = N as i32;
            m.f[0][0] = 1.0 / N as f32;
            one("linear_blur", m, pm::fwords(&d))
        }
        "milan.fx.camera_shake" => vec![Step::Draw { of: Src::In(0), m: shake(e, e.f(super::T) as f64, 1.0, w, h), bilinear: true }],
        _ => return None,
    })
}

/// A smooth random wiggle in -1..1 at time `x` (knots one apart), channel `ch`.
fn wiggle(seed: u32, x: f64, ch: u32) -> f64 {
    let k = x.floor();
    let u = x - k;
    let v = |n: f64| rnd(hash3(seed, n as i64 as u32, ch)) as f64 * 2.0 - 1.0;
    let s = (1.0 - (u * std::f64::consts::PI).cos()) / 2.0;
    v(k) + (v(k + 1.0) - v(k)) * s
}

/// Camera Shake at time `t` (s), scaled by `env` (the transition's ramp): picture pixels to pixels.
pub(crate) fn shake(e: &FxEval, t: f64, env: f64, w: usize, h: usize) -> Affine {
    let seed = e.f("seed").round() as u32;
    let x = t * e.f("frequency") as f64;
    let beat = e.f("beat") as f64;
    let env = env * if beat > 0.0 { (-(e.f("decay") as f64) * t.rem_euclid(beat)).exp() } else { 1.0 };
    let (wf, hf) = (w as f64, h as f64);
    let amt = e.f("amount") as f64 * hf * env;
    let (dx, dy, rot) = (wiggle(seed, x, 1) * amt, wiggle(seed, x, 2) * amt, wiggle(seed, x, 3) * e.f("rotation") as f64 * env);
    let z = 1.0 + (e.f("zoom") as f64 - 1.0) * env.min(1.0);
    Affine::translate(-wf / 2.0, -hf / 2.0).then(Affine::scale(z, z)).then(Affine::rotate(rot)).then(Affine::translate(wf / 2.0 + dx, hf / 2.0 + dy))
}

// ---- kernels (twins in gpu/mvfx_optics.wgsl) ----

fn k_lens(m: &M, _: &[u32], x: i32, y: i32, a: Img, _: Img) -> Rgba8 {
    let [cx, cy, irx, iry] = m.f[0];
    let amt = m.f[1][0];
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (ox, oy) = (px - cx, py - cy);
    let (dx, dy) = (ox * irx, oy * iry);
    let r2 = dx * dx + dy * dy;
    if r2 >= 1.0 {
        return pack(a.at(x, y));
    }
    let r = r2.sqrt().max(0.000001);
    let rs = if m.i[0] == 0 {
        let sp = 1.0 - (1.0 - r2).sqrt();
        r + amt * (sp - r)
    } else {
        let q = (1.0 - r) * (1.0 - r);
        r * (1.0 - amt * 0.75 * q)
    };
    let sc = rs / r;
    pack(a.bil(cx + ox * sc, cy + oy * sc, true))
}

fn k_radial_blur(m: &M, d: &[u32], x: i32, y: i32, a: Img, _: Img) -> Rgba8 {
    let [cx, cy, s, _] = m.f[0];
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (ox, oy) = (px - cx, py - cy);
    let dist = (ox * ox + oy * oy).sqrt();
    let mut acc = [0.0f32; 4];
    for i in 0..m.i[1] as usize {
        let (t, wgt) = (fw(d, 2 * i), fw(d, 2 * i + 1));
        let (qx, qy) = if m.i[0] == 1 {
            if dist > 0.0 { (px - ox / dist * s * t, py - oy / dist * s * t) } else { (px, py) }
        } else {
            let k = 1.0 - s * t;
            (cx + ox * k, cy + oy * k)
        };
        let q = a.bil(qx, qy, true);
        for (v, c) in acc.iter_mut().zip(q) {
            *v += c * wgt;
        }
    }
    pack(acc)
}

fn k_linear_blur(m: &M, d: &[u32], x: i32, y: i32, a: Img, _: Img) -> Rgba8 {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let mut acc = [0.0f32; 4];
    for i in 0..m.i[0] as usize {
        let q = a.bil(px + fw(d, 2 * i), py + fw(d, 2 * i + 1), true);
        for (v, c) in acc.iter_mut().zip(q) {
            *v += c;
        }
    }
    let n = m.f[0][0];
    pack(acc.map(|v| v * n))
}
