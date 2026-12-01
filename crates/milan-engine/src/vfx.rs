//! Video FX on premultiplied gamma-space `Rgba8` pictures. Spatial sizes are fractions of the picture height
//! (decision 0.7). Colour effects share one `ColorOp`; Color Grading compiles its wheels and curves into one.
use crate::{Rgba8, Rgba8Image};
use std::path::Path;
use std::sync::Arc;
use crate::composite::{mul255, over, par_rows};
use crate::lut::{self, Cube};
use crate::plugins::{FxEval, GRADING};
use crate::raster;

/// Rec.709 luma weights.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

type M3 = [[f32; 3]; 3];

/// Per pixel: unpremultiply (only when a < 255), the matrix (0..255 space), the per-channel LUT, a mix with the
/// input, then premultiply again.
pub struct ColorOp {
    pub lut: [[u8; 256]; 3],
    pub m: Option<M3>,
    pub mix: f32,
}

impl ColorOp {
    /// A LUT from `f(channel, x)` on 0..1.
    pub fn tone(f: impl Fn(usize, f32) -> f32) -> Self {
        let lut = std::array::from_fn(|c| std::array::from_fn(|i| (f(c, i as f32 / 255.0).clamp(0.0, 1.0) * 255.0).round() as u8));
        Self { lut, m: None, mix: 1.0 }
    }

    fn matrix(m: M3, mix: f32) -> Self {
        Self { m: Some(m), mix, ..Self::tone(|_, x| x) }
    }

    /// Changes nothing (an HSL Adjust at its defaults, a mix of 0).
    pub fn is_identity(&self) -> bool {
        self.mix <= 0.0 || (self.m.is_none() && self.lut.iter().all(|l| l.iter().enumerate().all(|(i, v)| *v as usize == i)))
    }

    fn pixel(&self, p: Rgba8) -> Rgba8 {
        let [r, g, b, a] = p.to_array();
        if a == 0 {
            return p;
        }
        let orig = if a < 255 { [r, g, b].map(|v| ((v as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8) } else { [r, g, b] };
        let mut c = orig;
        if let Some(m) = &self.m {
            let f = c.map(|v| v as f32);
            c = std::array::from_fn(|i| (m[i][0] * f[0] + m[i][1] * f[1] + m[i][2] * f[2]).round().clamp(0.0, 255.0) as u8);
        }
        c = std::array::from_fn(|i| self.lut[i][c[i] as usize]);
        if self.mix < 1.0 {
            c = std::array::from_fn(|i| (orig[i] as f32 + (c[i] as f32 - orig[i] as f32) * self.mix).round() as u8);
        }
        if a < 255 {
            c = c.map(|v| mul255(v as u32, a as u32) as u8);
        }
        Rgba8::from_rgba_premultiplied(c[0], c[1], c[2], a)
    }
}

pub fn color_op(img: &mut Rgba8Image, op: &ColorOp, k: usize) {
    if op.is_identity() {
        return;
    }
    let w = img.size[0];
    par_rows(&mut img.pixels, w, k, |_, row| row.iter_mut().for_each(|p| *p = op.pixel(*p)));
}

/// Straight RGB 0..1 of a premultiplied pixel (black when transparent).
pub fn unpremul(p: Rgba8) -> [f32; 3] {
    let [r, g, b, a] = p.to_array();
    if a == 0 { [0.0; 3] } else { [r, g, b].map(|v| v as f32 / a as f32) }
}

/// Premultiply straight RGB 0..1 by alpha byte `a`, in gamma space like the compositor.
pub fn repremul(c: [f32; 3], a: u8) -> Rgba8 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * a as f32).round() as u8;
    Rgba8::from_rgba_premultiplied(q(c[0]), q(c[1]), q(c[2]), a)
}

/// A straight RGBA 0..1 colour, premultiplied (egui's own `from_rgba_unmultiplied` works in linear light).
pub fn premul(c: [f32; 4]) -> Rgba8 {
    repremul([c[0], c[1], c[2]], (c[3].clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// `a` to `b` by `t`; exactly `a` at 0 and `b` at 1.
pub fn lerp_px(a: Rgba8, b: Rgba8, t: f32) -> Rgba8 {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let (a, b) = (a.to_array(), b.to_array());
    let o: [u8; 4] = std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8);
    Rgba8::from_rgba_premultiplied(o[0], o[1], o[2], o[3])
}

/// Every channel scaled by `m`/255 (a coverage); unchanged at 255.
fn scale8(p: Rgba8, m: u8) -> Rgba8 {
    if m == 255 {
        return p;
    }
    let c = p.to_array().map(|v| mul255(v as u32, m as u32) as u8);
    Rgba8::from_rgba_premultiplied(c[0], c[1], c[2], c[3])
}

pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if e1 <= e0 {
        return (x >= e0) as u8 as f32;
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mm(a: M3, b: M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

/// Luma-preserving saturation.
fn saturation(s: f32) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (1.0 - s) * LUMA[j] + if i == j { s } else { 0.0 }))
}

// shortcut: hue turns in YIQ space, which is close to but not exact HSL; do per-pixel HSL if someone notices.
fn hsl(hue_deg: f32, sat: f32, lum: f32) -> Option<M3> {
    if hue_deg == 0.0 && sat == 1.0 && lum == 1.0 {
        return None;
    }
    const TO: M3 = [[0.299, 0.587, 0.114], [0.596, -0.274, -0.322], [0.211, -0.523, 0.312]];
    const FROM: M3 = [[1.0, 0.956, 0.621], [1.0, -0.272, -0.647], [1.0, -1.106, 1.703]];
    let (s, c) = hue_deg.to_radians().sin_cos();
    let rot = [[lum, 0.0, 0.0], [0.0, lum * sat * c, -lum * sat * s], [0.0, lum * sat * s, lum * sat * c]];
    Some(mm(FROM, mm(rot, TO)))
}

/// Apply plug-in `e` to `img` in place; an id this build does not know leaves it unchanged.
pub fn apply(img: &mut Rgba8Image, e: &FxEval, k: usize) {
    let [w, h] = img.size;
    if w == 0 || h == 0 {
        return;
    }
    let hf = h as f32;
    if let Some(op) = color_op_for(e) {
        return color_op(img, &op, k);
    }
    match e.id {
        "milan.fx.gaussian_blur" => {
            let (fx, fy) = blur_radii(e, h);
            soft_blur(img, fx, fy, k)
        }
        "milan.fx.sharpen" => {
            let (amount, r, threshold) = sharpen_params(e, h);
            sharpen(img, amount, r, threshold, k)
        }
        "milan.fx.vignette" => vignette(img, e, k),
        "milan.fx.mirror" => mirror(img, e.i("direction"), e.f("position"), k),
        "milan.fx.crop" => crop(img, e, k),
        "milan.fx.border" => {
            let (s, c) = (e.f("size") * hf, premul(e.c("color")));
            par_rows(&mut img.pixels, w, k, |y, row| {
                let dy = (y as f32 + 0.5).min(h as f32 - y as f32 - 0.5);
                for (x, p) in row.iter_mut().enumerate() {
                    if dy.min(x as f32 + 0.5).min(w as f32 - x as f32 - 0.5) < s {
                        *p = over(*p, c, 255);
                    }
                }
            });
        }
        "milan.fx.chroma_key" => chroma_key(img, e, px_of(e.f("blur"), h), k),
        "milan.fx.cookie_cutter" => cookie_cutter(img, e, k),
        "milan.fx.bezier_mask" => bezier_mask(img, e, k),
        crate::plugins::RED_EYE => red_eye(img, e, k),
        GRADING => Grade::new(e).apply(img, k),
        // Film Emulation (ported from the Fotufilm engine).
        crate::film::ID => crate::film::apply(img, e, k),
        // R33b: an OFX plug-in, through its plug-in host.
        // A4: OFX and AE-format effects, through the plug-in host.
        id if crate::ofx::is_hosted(id) => crate::ofx::apply(img, e),
        _ => {
            crate::mvfx::apply(img, e, k);
        }
    }
}

/// R21b: the `ColorOp` a colour plug-in compiles to (the GPU applies its LUT and matrix too); None for other ids.
pub fn color_op_for(e: &FxEval) -> Option<ColorOp> {
    Some(match e.id {
        "milan.fx.brightness_contrast" => {
            let (b, c, mid) = (e.f("brightness"), e.f("contrast"), e.f("center"));
            let slope = if c >= 0.0 { 1.0 / (1.0 - 0.99 * c) } else { 1.0 + c };
            ColorOp::tone(|_, x| (x - mid) * slope + mid + b)
        }
        "milan.fx.levels" => {
            let (i0, i1, g, o0, o1) = (e.f("in_start"), e.f("in_end"), e.f("gamma"), e.f("out_start"), e.f("out_end"));
            ColorOp::tone(|_, x| o0 + (o1 - o0) * ((x - i0) / (i1 - i0).max(1e-6)).clamp(0.0, 1.0).powf(1.0 / g))
        }
        "milan.fx.invert" => ColorOp { mix: e.f("amount"), ..ColorOp::tone(|_, x| 1.0 - x) },
        "milan.fx.black_white" => ColorOp::matrix([LUMA; 3], e.f("blend")),
        "milan.fx.sepia" => {
            const SEPIA: M3 = [[0.393, 0.769, 0.189], [0.349, 0.686, 0.168], [0.272, 0.534, 0.131]];
            ColorOp::matrix(SEPIA, e.f("amount"))
        }
        // At its defaults nothing changes (an identity op).
        "milan.fx.hsl" => hsl(e.f("hue"), e.f("saturation"), e.f("luminance")).map_or_else(|| ColorOp::tone(|_, x| x), |m| ColorOp::matrix(m, 1.0)),
        "milan.fx.color_corrector" => {
            let (s, g, gain, off) = (e.f("saturation"), e.f("gamma"), e.f("gain"), e.f("offset"));
            let op = ColorOp::tone(|_, x| ((x + off) * gain).clamp(0.0, 1.0).powf(1.0 / g));
            ColorOp { m: (s != 1.0).then(|| saturation(s)), ..op }
        }
        "milan.fx.exposure" => {
            let (gain, off, g) = (2f32.powf(e.f("exposure")), e.f("offset"), 1.0 / e.f("gamma").max(0.01));
            ColorOp::tone(|_, x| to_srgb((to_linear(x) * gain + off).max(0.0).powf(g)))
        }
        // MVFX colour looks (Bleach Bypass, Cross Process, Posterize, Threshold).
        _ => return crate::mvfx::color_op_for(e),
    })
}

/// A size in fractions of the picture height, in whole pixels.
pub(crate) fn px_of(v: f32, h: usize) -> usize {
    (v * h as f32).round().max(0.0) as usize
}

/// Gaussian Blur: the radii in (fractional) pixels for a picture `h` tall.
pub(crate) fn blur_radii(e: &FxEval, h: usize) -> (f32, f32) {
    (e.f("h_range") * h as f32, e.f("v_range") * h as f32)
}

/// Sharpen: (amount, radius in pixels, threshold). Under a pixel (a small radius in a small preview): a 1 px unsharp
/// mask at that share of the amount.
pub(crate) fn sharpen_params(e: &FxEval, h: usize) -> (f32, usize, f32) {
    let r = e.f("radius") * h as f32;
    (e.f("amount") * r.min(1.0), if r > 0.0 { px_of(e.f("radius"), h).max(1) } else { 0 }, e.f("threshold"))
}

/// sRGB to linear light, 0..1.
pub fn to_linear(x: f32) -> f32 {
    if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}

/// Linear light to sRGB, 0..1 (clamped).
pub fn to_srgb(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

/// Cookie Cutter: the picture inside a shape (circle, square, diamond, star) at a centre and size, with an optional
/// feather and a coloured border; Invert keeps the outside instead.
/// R58: Red Eye Reduction: inside one or two circles (the eyes; `size` is the radius as a share of the frame height,
/// soft for its outer `feather` share), a pixel's red is brought down to the mean of its green and blue as far as it is
/// red: redness (red over the mean of green and blue, as a share of red) above a threshold `sensitivity` lowers.
fn red_eye(img: &mut Rgba8Image, e: &FxEval, k: usize) {
    let [w, h] = img.size;
    let (wf, hf) = (w as f32, h as f32);
    let r = (e.f("size") * hf).max(0.5);
    let soft = e.f("feather").clamp(0.0, 1.0);
    let eyes: Vec<(f32, f32)> = (1..=e.i("eyes") + 1).map(|n| (e.f(&format!("x{n}")) * wf, e.f(&format!("y{n}")) * hf)).collect();
    let (amount, lo) = (e.f("amount"), 0.6 * (1.0 - e.f("sensitivity")));
    if amount <= 0.0 {
        return;
    }
    par_rows(&mut img.pixels, w, k, |y, row| {
        let py = y as f32 + 0.5;
        for (x, p) in row.iter_mut().enumerate() {
            let px = x as f32 + 0.5;
            // 1 inside the circle, falling to 0 over its outer `soft` share.
            let inside = eyes
                .iter()
                .map(|&(cx, cy)| (px - cx).hypot(py - cy) / r)
                .fold(0.0f32, |m, d| m.max(if soft > 0.0 { 1.0 - smoothstep(1.0 - soft, 1.0, d) } else { (d <= 1.0) as u8 as f32 }));
            if inside <= 0.0 || p.a() == 0 {
                continue;
            }
            let [cr, cg, cb] = unpremul(*p);
            let gb = (cg + cb) * 0.5;
            let redness = if cr > 0.0 { ((cr - gb) / cr).max(0.0) } else { 0.0 };
            let m = inside * amount * smoothstep(lo, lo + 0.15, redness);
            if m > 0.0 {
                *p = repremul([cr + (gb.min(cr) - cr) * m, cg, cb], p.a());
            }
        }
    });
}

fn cookie_cutter(img: &mut Rgba8Image, e: &FxEval, k: usize) {
    let [w, h] = img.size;
    let (hf, wf) = (h as f32, w as f32);
    let (cx, cy, size) = (e.f("x") * wf, e.f("y") * hf, e.f("size") * hf * 0.5);
    let shape = |r: f32| -> Vec<(f32, f32)> {
        let n = match e.i("shape") {
            0 => 96,
            1 | 2 => 4,
            _ => 10,
        };
        let turn = if e.i("shape") == 1 { std::f32::consts::FRAC_PI_4 } else { -std::f32::consts::FRAC_PI_2 };
        (0..n)
            .map(|i| {
                let a = turn + i as f32 / n as f32 * std::f32::consts::TAU;
                // A square's corners sit out on the diagonal; a star's inner points halfway in.
                let rr = match e.i("shape") {
                    1 => r * std::f32::consts::SQRT_2,
                    3 if i % 2 == 1 => r * 0.45,
                    _ => r,
                };
                (cx + rr * a.cos(), cy + rr * a.sin())
            })
            .collect()
    };
    let outer = raster::coverage(&shape(size), w, h);
    let border = e.f("border") * hf;
    let mut inner = if border > 0.0 { raster::coverage(&shape((size - border).max(0.0)), w, h) } else { outer.clone() };
    let mut outer = outer;
    let f = e.f("feather") * hf;
    raster::feather(&mut outer, w, h, f, k);
    raster::feather(&mut inner, w, h, f, k);
    let invert = e.on("invert");
    let bc = premul(e.c("border_color"));
    par_rows(&mut img.pixels, w, k, |y, row| {
        for (x, p) in row.iter_mut().enumerate() {
            let (o, i) = (outer[y * w + x].min(1.0), inner[y * w + x].min(1.0));
            let keep = if invert { 1.0 - o } else { i };
            let mut q = scale8(*p, (keep * 255.0).round() as u8);
            let b = ((o - i).max(0.0) * 255.0).round() as u32;
            if b > 0 {
                q = over(q, bc, b);
            }
            *p = q;
        }
    });
}

/// Bezier Masking: a closed path through up to 8 keyframable points (smooth or straight), positive or negative, with
/// feather and opacity.
fn bezier_mask(img: &mut Rgba8Image, e: &FxEval, k: usize) {
    let n = e.i("points").clamp(3, 8);
    let pts: Vec<(f32, f32)> = (1..=n).map(|i| (e.f(&format!("x{i}")), e.f(&format!("y{i}")))).collect();
    let m = raster::MaskPlan {
        path: raster::smooth_path(&pts, e.on("smooth")),
        negative: e.i("mode") == 1,
        opacity: e.f("opacity"),
        feather: e.f("feather"),
        feather_type: Default::default(),
    };
    raster::apply(img, &[m], k);
}

/// A Custom compositing mode: compositor `e` with the layer above as its map, applied to `acc` (the tracks below, or
/// a parent's children) at `opacity`.
pub fn compositor(acc: &mut Rgba8Image, map: &Rgba8Image, e: &FxEval, opacity: f32, k: usize) {
    let [w, h] = acc.size;
    if map.size != acc.size || w == 0 || h == 0 {
        return;
    }
    let src = acc.clone();
    let luma = |p: Rgba8| {
        let c = unpremul(p);
        (LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2]) * p.a() as f32 / 255.0
    };
    let at = |x: isize, y: isize| src.pixels[y.clamp(0, h as isize - 1) as usize * w + x.clamp(0, w as isize - 1) as usize];
    let o = opacity.clamp(0.0, 1.0);
    match e.id {
        // Displacement Map: the map's red moves pixels across, its green up and down (mid grey moves nothing).
        "milan.comp.displacement" => {
            let (ax, ay) = (e.f("horizontal") * w as f32, e.f("vertical") * h as f32);
            par_rows(&mut acc.pixels, w, k, |y, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    let m = map.pixels[y * w + x];
                    let (c, a) = (unpremul(m), m.a() as f32 / 255.0 * o);
                    let (dx, dy) = ((c[0] - 0.5) * 2.0 * ax * a, (c[1] - 0.5) * 2.0 * ay * a);
                    *p = at(x as isize + dx.round() as isize, y as isize + dy.round() as isize);
                }
            });
        }
        // Height Map: the map's brightness moves pixels along a direction.
        "milan.comp.height_map" => {
            let (s, c) = e.f("angle").to_radians().sin_cos();
            let amount = e.f("amount") * h as f32;
            par_rows(&mut acc.pixels, w, k, |y, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    let d = luma(map.pixels[y * w + x]) * amount * o;
                    *p = at(x as isize + (d * c).round() as isize, y as isize - (d * s).round() as isize);
                }
            });
        }
        // R7: Mask Generator: the map's channel, ramped from Low in (hidden) to High in (shown), masks the pixels below.
        "milan.comp.mask_generator" => {
            let (lo, hi, inv, ch) = (e.f("low"), e.f("high"), e.on("invert"), e.i("channel"));
            par_rows(&mut acc.pixels, w, k, |y, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    let m = map.pixels[y * w + x];
                    let mut v = mask_generator_value(m, ch, lo, hi);
                    if inv {
                        v = 1.0 - v;
                    }
                    let a = ((1.0 - o * (1.0 - v)) * 255.0).round() as u32;
                    if a < 255 {
                        let q = p.to_array().map(|c| mul255(c as u32, a) as u8);
                        *p = Rgba8::from_rgba_premultiplied(q[0], q[1], q[2], q[3]);
                    }
                }
            });
        }
        // Bump Map: the map's brightness is a relief lit from a direction.
        _ => {
            let (s, c) = e.f("angle").to_radians().sin_cos();
            let (height, light) = (e.f("height") * 8.0, e.f("intensity"));
            let lum_at = |x: usize, y: usize| luma(map.pixels[y.min(h - 1) * w + x.min(w - 1)]);
            par_rows(&mut acc.pixels, w, k, |y, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    let (gx, gy) = (lum_at(x + 1, y) - lum_at(x.saturating_sub(1), y), lum_at(x, y + 1) - lum_at(x, y.saturating_sub(1)));
                    // How much the slope faces the light: brighter towards it, darker away.
                    let shade = 1.0 + (-(gx * c) + gy * s) * height * light * o;
                    let q = p.to_array();
                    *p = Rgba8::from_rgba_premultiplied(
                        (q[0] as f32 * shade).round().clamp(0.0, q[3] as f32) as u8,
                        (q[1] as f32 * shade).round().clamp(0.0, q[3] as f32) as u8,
                        (q[2] as f32 * shade).round().clamp(0.0, q[3] as f32) as u8,
                        q[3],
                    );
                }
            });
        }
    }
}

/// R7: the Mask Generator's mask (0 hidden .. 1 shown) at map pixel `m`: channel `ch` (0 luminance, 1 alpha, 2-4 red,
/// green, blue; colour channels count only as far as the map is opaque) ramped from `lo` to `hi` (a hard step at `lo`
/// when they meet).
pub fn mask_generator_value(m: Rgba8, ch: usize, lo: f32, hi: f32) -> f32 {
    let (c, a) = (unpremul(m), m.a() as f32 / 255.0);
    let v = match ch {
        1 => a,
        2..=4 => c[ch - 2] * a,
        _ => (LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2]) * a,
    };
    if hi - lo > 1e-6 {
        ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
    } else if v >= lo {
        1.0
    } else {
        0.0
    }
}

/// One horizontal box pass of radius `r` from `src` into `dst`, clamped at the edges.
fn box_row(src: &[Rgba8], dst: &mut [Rgba8], r: usize) {
    let n = src.len() as isize;
    let at = |i: isize| src[i.clamp(0, n - 1) as usize].to_array();
    let (r, d) = (r as isize, 2 * r as u32 + 1);
    let mut sum = [0u32; 4];
    for i in -r..=r {
        let p = at(i);
        (0..4).for_each(|c| sum[c] += p[c] as u32);
    }
    for (x, out) in dst.iter_mut().enumerate() {
        let o = sum.map(|s| ((s + d / 2) / d) as u8);
        *out = Rgba8::from_rgba_premultiplied(o[0], o[1], o[2], o[3]);
        let (add, sub) = (at(x as isize + r + 1), at(x as isize - r));
        (0..4).for_each(|c| sum[c] = sum[c] + add[c] as u32 - sub[c] as u32);
    }
}

fn box3_rows(img: &mut Rgba8Image, r: usize, k: usize) {
    let w = img.size[0];
    par_rows(&mut img.pixels, w, k, |_, row| {
        let mut tmp = row.to_vec();
        for _ in 0..3 {
            box_row(&tmp, row, r);
            tmp.copy_from_slice(row);
        }
    });
}

pub(crate) fn transpose(img: &Rgba8Image) -> Rgba8Image {
    let [w, h] = img.size;
    Rgba8Image { size: [h, w], pixels: (0..w * h).map(|i| img.pixels[(i % h) * w + i / h]).collect() }
}

/// Three box passes per axis, about a Gaussian with sigma `rx` / `ry` pixels. Radius 0 leaves an axis alone.
pub fn blur(img: &mut Rgba8Image, rx: usize, ry: usize, k: usize) {
    if rx > 0 {
        box3_rows(img, rx, k);
    }
    if ry > 0 {
        let mut t = transpose(img);
        box3_rows(&mut t, ry, k);
        *img = transpose(&t);
    }
}

/// `blur` with radii in (fractional) pixels. One under a pixel blurs 1 px and mixes back to the source by that share,
/// so a small radius in a small preview (an event decoded at 1/4 or 1/8 size) still shows about as it renders.
fn soft_blur(img: &mut Rgba8Image, fx: f32, fy: f32, k: usize) {
    for (f, along_x) in [(fx, true), (fy, false)] {
        if f <= 0.0 {
            continue;
        }
        let r = (f.round() as usize).max(1);
        let before = (f < 1.0).then(|| img.clone());
        if along_x {
            blur(img, r, 0, k)
        } else {
            blur(img, 0, r, k)
        }
        if let Some(b) = before {
            img.pixels.iter_mut().zip(&b.pixels).for_each(|(p, q)| *p = lerp_px(*q, *p, f));
        }
    }
}

/// Unsharp mask: push each channel away from its blur where they differ by more than `threshold`.
fn sharpen(img: &mut Rgba8Image, amount: f32, r: usize, threshold: f32, k: usize) {
    if r == 0 || amount <= 0.0 {
        return;
    }
    let mut b = img.clone();
    blur(&mut b, r, r, k);
    let (w, thr) = (img.size[0], threshold * 255.0);
    par_rows(&mut img.pixels, w, k, |y, row| {
        for (p, bl) in row.iter_mut().zip(&b.pixels[y * w..]) {
            let (s, bl) = (p.to_array(), bl.to_array());
            let o: [u8; 3] = std::array::from_fn(|c| {
                let d = s[c] as f32 - bl[c] as f32;
                if d.abs() <= thr { s[c] } else { (s[c] as f32 + amount * d).round().clamp(0.0, s[3] as f32) as u8 }
            });
            *p = Rgba8::from_rgba_premultiplied(o[0], o[1], o[2], s[3]);
        }
    });
}

fn vignette(img: &mut Rgba8Image, e: &FxEval, k: usize) {
    let [w, h] = img.size;
    let (amount, size, soft, c) = (e.f("amount"), e.f("size"), e.f("softness"), premul(e.c("color")));
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    par_rows(&mut img.pixels, w, k, |y, row| {
        let dy = (y as f32 + 0.5 - cy) / cy;
        for (x, p) in row.iter_mut().enumerate() {
            let dx = (x as f32 + 0.5 - cx) / cx;
            // 0 at the centre, 1 in the corners.
            let r = (dx * dx + dy * dy).sqrt() / std::f32::consts::SQRT_2;
            *p = lerp_px(*p, c, amount * smoothstep(size - soft / 2.0, size + soft / 2.0, r));
        }
    });
}

/// Mirror about `pos` (0..1 of the width or height): direction 0 keeps the left half, 1 the right, 2 the top, 3 the bottom.
fn mirror(img: &mut Rgba8Image, dir: usize, pos: f32, k: usize) {
    let [w, h] = img.size;
    let src = img.pixels.clone();
    let n = if dir < 2 { w } else { h } as isize;
    let axis = (pos.clamp(0.0, 1.0) * n as f32).round() as isize;
    let keep_low = dir % 2 == 0;
    let map = |i: isize| if (i >= axis) == keep_low { 2 * axis - 1 - i } else { i };
    par_rows(&mut img.pixels, w, k, |y, row| {
        for (x, p) in row.iter_mut().enumerate() {
            let (sx, sy) = if dir < 2 { (map(x as isize), y as isize) } else { (x as isize, map(y as isize)) };
            *p = if (0..w as isize).contains(&sx) && (0..h as isize).contains(&sy) { src[sy as usize * w + sx as usize] } else { Rgba8::TRANSPARENT };
        }
    });
}

fn crop(img: &mut Rgba8Image, e: &FxEval, k: usize) {
    let [w, h] = img.size;
    let (wf, hf) = (w as f32, h as f32);
    let f = e.f("feather") * hf;
    let (l, t, r, b) = (e.f("left") * wf, e.f("top") * hf, (1.0 - e.f("right")) * wf, (1.0 - e.f("bottom")) * hf);
    // Coverage of a pixel centre `d` px inside an edge.
    let edge = |d: f32| if f <= 0.0 { (d > 0.0) as u8 as f32 } else { (d / f).clamp(0.0, 1.0) };
    par_rows(&mut img.pixels, w, k, |y, row| {
        let yc = y as f32 + 0.5;
        let cy = edge(yc - t) * edge(b - yc);
        for (x, p) in row.iter_mut().enumerate() {
            let xc = x as f32 + 0.5;
            *p = scale8(*p, (cy * edge(xc - l) * edge(r - xc) * 255.0).round() as u8);
        }
    });
}

/// BT.601 chroma of straight RGB 0..1.
pub(crate) fn cbcr(c: [f32; 3]) -> (f32, f32) {
    (-0.168736 * c[0] - 0.331264 * c[1] + 0.5 * c[2], 0.5 * c[0] - 0.418688 * c[1] - 0.081312 * c[2])
}

/// Spill suppression: the key colour's strongest channel is pulled down, by `amount`, to the larger of the other two
/// (a green screen's green cast on hair and edges goes; neutral colours keep theirs).
pub fn despill(c: [f32; 3], key: [f32; 4], amount: f32) -> [f32; 3] {
    let d = (0..3).max_by(|&a, &b| key[a].total_cmp(&key[b])).unwrap_or(1);
    let limit = (0..3).filter(|&i| i != d).map(|i| c[i]).fold(0.0, f32::max);
    let mut o = c;
    if c[d] > limit {
        o[d] = c[d] - amount.clamp(0.0, 1.0) * (c[d] - limit);
    }
    o
}

/// Alpha from the chroma distance to the key colour: 0 below `low`, 1 above `high`, smooth between; then spill
/// suppression (Milan Pro's; 0, off, by default, as VEGAS's keyer has none).
fn chroma_key(img: &mut Rgba8Image, e: &FxEval, r: usize, k: usize) {
    let [w, _] = img.size;
    let key = e.c("color");
    let (kb, kr) = cbcr([key[0], key[1], key[2]]);
    let (lo, hi) = (e.f("low"), e.f("high"));
    let mut mask = img.clone();
    par_rows(&mut mask.pixels, w, k, |_, row| {
        for p in row.iter_mut() {
            let (b, r) = cbcr(unpremul(*p));
            let m = (smoothstep(lo, hi, (b - kb).hypot(r - kr)) * 255.0).round() as u8;
            *p = Rgba8::from_rgba_premultiplied(m, m, m, m);
        }
    });
    blur(&mut mask, r, r, k);
    let mask_only = e.on("mask_only");
    let spill = e.f("spill");
    par_rows(&mut img.pixels, w, k, |y, row| {
        for (p, m) in row.iter_mut().zip(&mask.pixels[y * w..]) {
            *p = if mask_only {
                Rgba8::from_gray(m.a())
            } else if spill > 0.0 && p.a() > 0 {
                let q = scale8(*p, m.a());
                repremul(despill(unpremul(q), key, spill), q.a())
            } else {
                scale8(*p, m.a())
            };
        }
    });
}

/// "x:y;x:y" control points, sorted by x, each clamped to 0..1.
pub fn parse_points(s: &str) -> Vec<(f32, f32)> {
    let mut v: Vec<(f32, f32)> = s
        .split(';')
        .filter_map(|p| {
            let (x, y) = p.split_once(':')?;
            Some((x.trim().parse::<f32>().ok()?.clamp(0.0, 1.0), y.trim().parse::<f32>().ok()?.clamp(0.0, 1.0)))
        })
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.dedup_by(|a, b| a.0 == b.0);
    v
}

/// Monotone cubic (Fritsch-Carlson) through `pts`, flat outside them; no points = the identity.
pub fn monotone(pts: &[(f32, f32)], x: f32) -> f32 {
    let n = pts.len();
    match n {
        0 => return x,
        1 => return pts[0].1,
        _ => {}
    }
    if x <= pts[0].0 {
        return pts[0].1;
    }
    if x >= pts[n - 1].0 {
        return pts[n - 1].1;
    }
    let d: Vec<f32> = pts.windows(2).map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0)).collect();
    let mut m: Vec<f32> = (0..n)
        .map(|i| {
            if i == 0 {
                d[0]
            } else if i == n - 1 {
                d[n - 2]
            } else if d[i - 1] * d[i] <= 0.0 {
                0.0
            } else {
                (d[i - 1] + d[i]) / 2.0
            }
        })
        .collect();
    for i in 0..n - 1 {
        if d[i] == 0.0 {
            (m[i], m[i + 1]) = (0.0, 0.0);
        } else {
            let (a, b) = (m[i] / d[i], m[i + 1] / d[i]);
            let s = a * a + b * b;
            if s > 9.0 {
                let t = 3.0 / s.sqrt();
                (m[i], m[i + 1]) = (t * a * d[i], t * b * d[i]);
            }
        }
    }
    let i = pts.partition_point(|p| p.0 <= x) - 1;
    let ((x0, y0), (x1, y1)) = (pts[i], pts[i + 1]);
    let hgt = x1 - x0;
    let t = (x - x0) / hgt;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * y0 + (t3 - 2.0 * t2 + t) * hgt * m[i] + (-2.0 * t3 + 3.0 * t2) * y1 + (t3 - t2) * hgt * m[i + 1]
}

/// A LUT applied to every pixel (straight colour), alpha kept.
fn cube_img(img: &mut Rgba8Image, lut: &Cube, k: usize) {
    let w = img.size[0];
    par_rows(&mut img.pixels, w, k, |_, row| {
        for p in row.iter_mut().filter(|p| p.a() > 0) {
            *p = repremul(lut.apply(unpremul(*p)), p.a());
        }
    });
}

/// `milan.color_grading` compiled: input LUT, offset, lift, gain, gamma, curves, then saturation / temperature / tint,
/// then the look LUT. A LUT that fails to load is skipped (the panel shows `lut::load`'s error).
pub struct Grade {
    offset: [f32; 3],
    lift: [f32; 3],
    gain: [f32; 3],
    gamma: [f32; 3],
    master: Vec<(f32, f32)>,
    curves: [Vec<(f32, f32)>; 3],
    m: Option<M3>,
    input: Option<Arc<Cube>>,
    look: Option<Arc<Cube>>,
}

impl Grade {
    pub fn new(e: &FxEval) -> Self {
        // A wheel is R, G, B plus Y on every channel (added, or multiplied for gain and gamma).
        let wheel = |n: &str, add: bool| -> [f32; 3] {
            let y = e.f(&format!("{n}.y"));
            std::array::from_fn(|i| {
                let v = e.f(&format!("{n}.{}", ["r", "g", "b"][i]));
                if add { v + y } else { v * y }
            })
        };
        let lut = |k: &str| Some(e.t(k)).filter(|p| !p.trim().is_empty()).and_then(|p| lut::load(Path::new(p.trim())).ok());
        let (s, temp, tint) = (e.f("saturation"), e.f("temperature"), e.f("tint"));
        let m = (s != 1.0 || temp != 0.0 || tint != 0.0).then(|| {
            let d = [1.0 + 0.2 * temp, 1.0 - 0.2 * tint, 1.0 - 0.2 * temp];
            let sat = saturation(s);
            std::array::from_fn(|i| sat[i].map(|v| v * d[i]))
        });
        Self {
            offset: wheel("offset", true),
            lift: wheel("lift", true),
            gain: wheel("gain", false),
            gamma: wheel("gamma", false),
            master: parse_points(e.t("curve.m")),
            curves: ["curve.r", "curve.g", "curve.b"].map(|k| parse_points(e.t(k))),
            m,
            input: lut("input_lut"),
            look: lut("look_lut"),
        }
    }

    /// Steps 2-6 on one channel.
    fn tone(&self, c: usize, x: f32) -> f32 {
        let x = x + self.offset[c];
        let x = x + self.lift[c] * (1.0 - x);
        let x = (x * self.gain[c]).clamp(0.0, 1.0).powf(1.0 / self.gamma[c].max(1e-3));
        monotone(&self.curves[c], monotone(&self.master, x))
    }

    /// The whole grade on one straight colour, in float (for LUT export).
    pub fn rgb(&self, c: [f32; 3]) -> [f32; 3] {
        let c = self.input.as_ref().map_or(c, |l| l.apply(c));
        let c: [f32; 3] = std::array::from_fn(|i| self.tone(i, c[i]).clamp(0.0, 1.0));
        let c = self.m.map_or(c, |m| std::array::from_fn(|i| (m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2]).clamp(0.0, 1.0)));
        self.look.as_ref().map_or(c, |l| l.apply(c))
    }

    /// The grade as the passes it runs, in order (R21b: the GPU runs the same): the input LUT, the tone curve, the
    /// colour matrix, the look LUT.
    pub fn steps(&self) -> Vec<GradeStep> {
        let mut v = Vec::new();
        if let Some(l) = &self.input {
            v.push(GradeStep::Cube(l.clone()));
        }
        v.push(GradeStep::Op(ColorOp::tone(|c, x| self.tone(c, x))));
        if let Some(m) = self.m {
            v.push(GradeStep::Op(ColorOp::matrix(m, 1.0)));
        }
        if let Some(l) = &self.look {
            v.push(GradeStep::Cube(l.clone()));
        }
        v
    }

    fn apply(&self, img: &mut Rgba8Image, k: usize) {
        for step in self.steps() {
            match step {
                GradeStep::Cube(l) => cube_img(img, &l, k),
                GradeStep::Op(op) => color_op(img, &op, k),
            }
        }
    }
}

/// One pass of a `Grade`.
#[allow(clippy::large_enum_variant)] // a short list per grade, built once per evaluation
pub enum GradeStep {
    Cube(Arc<Cube>),
    Op(ColorOp),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::{find, new_fx, preset_eval, eval, PluginKind, catalog};
    use crate::project::{Curve, Keyframe, Keyframes};

    /// A busy test picture: every 8-bit level in red, gradients in green and blue, some half-transparent rows.
    fn picture(w: usize, h: usize) -> Rgba8Image {
        Rgba8Image {
            size: [w, h],
            pixels: (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let a = if y % 7 == 3 { 128 } else { 255 };
                    let c = [(i % 256) as u32, (x * 255 / w) as u32, (y * 255 / h) as u32].map(|v| mul255(v, a) as u8);
                    Rgba8::from_rgba_premultiplied(c[0], c[1], c[2], a as u8)
                })
                .collect(),
        }
    }

    fn fx(id: &str, vals: &[(&str, f32)]) -> FxEval {
        let mut f = new_fx(find(id).unwrap(), None);
        for (k, v) in vals {
            f.params.insert(k.to_string(), Keyframes { keys: vec![Keyframe { t: 0.0, v: *v, curve: Curve::Linear }] });
        }
        eval(&f, 0.0).unwrap()
    }

    fn with_text(mut e: FxEval, key: &str, v: &str) -> FxEval {
        for (k, val) in &mut e.vals {
            if *k == key {
                *val = crate::plugins::Val::T(v.into());
            }
        }
        e
    }

    fn run(id: &str, vals: &[(&str, f32)], img: &Rgba8Image) -> Rgba8Image {
        let mut out = img.clone();
        apply(&mut out, &fx(id, vals), 1);
        out
    }

    /// A Quarter preview decodes a 1080p event about 135 px tall: the default 0.002 radius (0.27 px) must still act,
    /// at about its share of a 1 px effect, as the render's 2 px one does.
    #[test]
    fn small_radii_still_act_at_preview_sizes() {
        let img = picture(64, 135);
        let diff = |a: &Rgba8Image| {
            a.pixels
                .iter()
                .zip(&img.pixels)
                .map(|(p, q)| p.to_array().iter().zip(q.to_array()).map(|(x, y)| x.abs_diff(y) as u32).sum::<u32>())
                .sum::<u32>()
        };
        for (id, vals) in [("milan.fx.sharpen", &[("radius", 0.002)][..]), ("milan.fx.gaussian_blur", &[("h_range", 0.002), ("v_range", 0.002)])] {
            let small = diff(&run(id, vals, &img));
            let one_px: Vec<(&str, f32)> = vals.iter().map(|&(k, _)| (k, 1.0 / 135.0)).collect();
            let full = diff(&run(id, &one_px, &img));
            assert!(small > 0 && small < full, "{id}: {small} vs {full} at 1 px");
        }
    }

    #[test]
    fn identity_parameters_are_a_no_op() {
        let img = picture(64, 40);
        // Bit-exact for the LUT effects.
        for (id, vals) in [
            ("milan.fx.brightness_contrast", &[][..]),
            ("milan.fx.levels", &[]),
            ("milan.fx.invert", &[("amount", 0.0)]),
            ("milan.fx.black_white", &[("blend", 0.0)]),
            ("milan.fx.sepia", &[("amount", 0.0)]),
            ("milan.fx.hsl", &[]),
            ("milan.fx.color_corrector", &[]),
            ("milan.fx.gaussian_blur", &[("h_range", 0.0), ("v_range", 0.0)]),
            ("milan.fx.sharpen", &[("amount", 0.0)]),
            ("milan.fx.vignette", &[("amount", 0.0)]),
            ("milan.fx.crop", &[]),
            ("milan.fx.border", &[("size", 0.0)]),
            (GRADING, &[]),
        ] {
            assert!(run(id, vals, &img).pixels == img.pixels, "{id}");
        }
        // Mirror at the far edge keeps everything.
        assert!(run("milan.fx.mirror", &[("position", 1.0)], &img).pixels == img.pixels);
    }

    #[test]
    fn invert_twice_and_black_and_white() {
        let img = Rgba8Image { size: [256, 1], pixels: (0..256).map(|i| Rgba8::from_rgb(i as u8, 255 - i as u8, (i * 7 % 256) as u8)).collect() };
        let twice = run("milan.fx.invert", &[], &run("milan.fx.invert", &[], &img));
        assert!(twice.pixels == img.pixels);
        assert_eq!(run("milan.fx.invert", &[], &img).pixels[10].to_array(), [245, 10, 185, 255]);
        for p in run("milan.fx.black_white", &[], &picture(32, 20)).pixels {
            assert!(p.r() == p.g() && p.g() == p.b(), "{p:?}");
        }
    }

    #[test]
    fn color_op_on_half_transparent_matches_f64() {
        let op = ColorOp::tone(|_, x| x + 0.2);
        for a in [60u8, 128, 200] {
            for v in 0..=a {
                let got = op.pixel(Rgba8::from_rgba_premultiplied(v, v, v, a)).r() as f64;
                let want = ((v as f64 / a as f64 + 0.2).min(1.0)) * a as f64;
                assert!((got - want).abs() <= 1.0, "a={a} v={v}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn blur_identity_constant_and_energy() {
        let img = picture(50, 30);
        let mut b = img.clone();
        blur(&mut b, 0, 0, 1);
        assert!(b.pixels == img.pixels);
        let mut flat = Rgba8Image::new([40, 30], Rgba8::from_rgb(90, 140, 200));
        let before = flat.pixels.clone();
        blur(&mut flat, 4, 6, 1);
        assert!(flat.pixels == before);
        // A blob in the middle keeps its total within 1%.
        let mut blob = Rgba8Image::new([80, 80], Rgba8::TRANSPARENT);
        for y in 30..50 {
            for x in 30..50 {
                blob.pixels[y * 80 + x] = Rgba8::WHITE;
            }
        }
        let sum = |i: &Rgba8Image| i.pixels.iter().map(|p| p.a() as f64).sum::<f64>();
        let s0 = sum(&blob);
        blur(&mut blob, 3, 3, 1);
        assert!((sum(&blob) - s0).abs() / s0 < 0.01);
        assert!(blob.pixels[40 * 80 + 25].a() > 0 && blob.pixels[40 * 80 + 40].a() == 255);
    }

    #[test]
    fn crop_mirror_and_chroma_key() {
        let img = Rgba8Image::new([40, 20], Rgba8::from_rgb(200, 100, 50));
        let c = run("milan.fx.crop", &[("left", 0.25), ("bottom", 0.5)], &img);
        for y in 0..20 {
            for x in 0..40 {
                let inside = x >= 10 && y < 10;
                assert_eq!(c.pixels[y * 40 + x], if inside { img.pixels[0] } else { Rgba8::TRANSPARENT }, "{x},{y}");
            }
        }
        let pic = picture(40, 20);
        let m = run("milan.fx.mirror", &[("position", 0.4)], &pic); // axis at x = 16
        for y in 0..20 {
            for d in 0..16 {
                assert_eq!(m.pixels[y * 40 + 15 - d], m.pixels[y * 40 + 16 + d]);
                assert_eq!(m.pixels[y * 40 + 15 - d], pic.pixels[y * 40 + 15 - d]);
            }
        }
        let key = Rgba8::from_rgb(0, 0, 255); // the default key colour, as in VEGAS
        let img = Rgba8Image { size: [2, 1], pixels: vec![key, Rgba8::from_rgb(220, 40, 160)] };
        let k = run("milan.fx.chroma_key", &[], &img);
        assert_eq!((k.pixels[0].a(), k.pixels[1].a()), (0, 255));
        assert_eq!(k.pixels[1], img.pixels[1]);
        let mask = run("milan.fx.chroma_key", &[("mask_only", 1.0)], &img);
        assert_eq!((mask.pixels[0], mask.pixels[1]), (Rgba8::BLACK, Rgba8::WHITE));
    }

    /// R7 acceptance: Exposure +1 doubles linear values (and -1 halves them).
    #[test]
    fn exposure_doubles_linear_light() {
        // Mid-tones: 8 bits are too coarse in the shadows to measure a ratio.
        for v in [60u8, 100, 150] {
            let img = Rgba8Image::new([1, 1], Rgba8::from_gray(v));
            let lin = |p: Rgba8| to_linear(p.r() as f32 / 255.0);
            let up = lin(run("milan.fx.exposure", &[("exposure", 1.0)], &img).pixels[0]);
            assert!((up / lin(img.pixels[0]) - 2.0).abs() < 0.03, "{v}: {up}");
            let down = lin(run("milan.fx.exposure", &[("exposure", -1.0)], &img).pixels[0]);
            assert!((down / lin(img.pixels[0]) - 0.5).abs() < 0.03, "{v}: {down}");
        }
        assert!(
            run("milan.fx.exposure", &[], &picture(32, 20)).pixels.iter().zip(&picture(32, 20).pixels).all(|(a, b)| a
                .to_array()
                .iter()
                .zip(b.to_array())
                .all(|(x, y)| x.abs_diff(y) <= 1))
        );
    }

    /// R7: spill suppression pulls a green cast down to the other channels (off by default); neutral colours stay.
    #[test]
    fn chroma_key_spill_suppression() {
        let key = [0.0, 0.7, 0.25, 1.0];
        assert_eq!(despill([0.6, 0.9, 0.5], key, 1.0), [0.6, 0.6, 0.5]);
        assert_eq!(despill([0.6, 0.9, 0.5], key, 0.5), [0.6, 0.75, 0.5]);
        assert_eq!(despill([0.5, 0.5, 0.5], key, 1.0), [0.5, 0.5, 0.5]);
        let img = Rgba8Image::new([1, 1], Rgba8::from_rgb(220, 235, 110)); // kept (far from the key), greenish
        let vals = [("color.r", 0.0), ("color.g", 0.7), ("color.b", 0.25)];
        assert_eq!(run("milan.fx.chroma_key", &vals, &img).pixels[0], img.pixels[0], "off by default");
        let out = run("milan.fx.chroma_key", &[vals[0], vals[1], vals[2], ("spill", 1.0)], &img).pixels[0];
        assert_eq!(out.to_array(), [220, 220, 110, 255]);
    }

    /// R58: Red Eye Reduction takes the red out inside its eye circles only, and leaves grey alone.
    #[test]
    fn red_eye_takes_the_red_out_inside_the_eyes() {
        // A red pupil at each eye and red outside them; a grey pixel inside an eye.
        let mut img = Rgba8Image::new([100, 100], Rgba8::from_rgb(200, 30, 40));
        let at = |x: usize, y: usize| y * 100 + x;
        img.pixels[at(42, 45)] = Rgba8::from_rgb(120, 120, 120);
        let out = run(crate::plugins::RED_EYE, &[("x1", 0.40), ("y1", 0.45), ("x2", 0.60), ("y2", 0.45), ("size", 0.05), ("feather", 0.0)], &img);
        let px = |x, y| out.pixels[at(x, y)].to_array();
        assert_eq!(px(40, 45), [35, 30, 40, 255], "eye 1: red down to the mean of green and blue");
        assert_eq!(px(60, 45), [35, 30, 40, 255], "eye 2");
        assert_eq!(px(42, 45), [120, 120, 120, 255], "grey is not red");
        assert_eq!(px(10, 10), [200, 30, 40, 255], "outside the eyes");
        let one = run(crate::plugins::RED_EYE, &[("eyes", 0.0), ("x1", 0.40), ("y1", 0.45), ("x2", 0.60), ("y2", 0.45), ("feather", 0.0)], &img);
        assert_eq!(one.pixels[at(60, 45)].to_array(), [200, 30, 40, 255], "one eye: the second is left alone");
        let none = run(crate::plugins::RED_EYE, &[("amount", 0.0)], &img);
        assert_eq!(none.pixels, img.pixels);
    }

    /// R7: Cookie Cutter keeps the inside of its shape (Invert the outside); Bezier Masking masks by its points.
    #[test]
    #[allow(clippy::identity_op)] // pixel indices written as row * width + column
    fn cookie_cutter_and_bezier_masking() {
        let img = Rgba8Image::new([40, 40], Rgba8::WHITE);
        let c = run("milan.fx.cookie_cutter", &[("size", 0.5)], &img); // a circle 20 px across in the middle
        assert_eq!((c.pixels[20 * 40 + 20].a(), c.pixels[2 * 40 + 2].a()), (255, 0));
        let inv = run("milan.fx.cookie_cutter", &[("size", 0.5), ("invert", 1.0)], &img);
        assert_eq!((inv.pixels[20 * 40 + 20].a(), inv.pixels[2 * 40 + 2].a()), (0, 255));
        let b = run("milan.fx.cookie_cutter", &[("size", 0.5), ("border", 0.1)], &Rgba8Image::new([40, 40], Rgba8::BLACK));
        assert_eq!(b.pixels[20 * 40 + 28], Rgba8::WHITE, "the border ring is the border colour");
        // Default Bezier Masking: a smooth shape through (0.5, 0.2), (0.8, 0.5), (0.5, 0.8), (0.2, 0.5).
        let m = run("milan.fx.bezier_mask", &[], &img);
        assert_eq!((m.pixels[20 * 40 + 20].a(), m.pixels[1 * 40 + 1].a()), (255, 0));
        let n = run("milan.fx.bezier_mask", &[("mode", 1.0)], &img);
        assert_eq!((n.pixels[20 * 40 + 20].a(), n.pixels[1 * 40 + 1].a()), (0, 255));
    }

    /// R7: the compositors. A mid-grey Displacement map moves nothing, a red one moves pixels across; a flat Bump Map
    /// leaves the picture; Height Map moves by brightness.
    #[test]
    fn compositors() {
        let ramp = Rgba8Image { size: [20, 4], pixels: (0..80).map(|i| Rgba8::from_gray((i % 20 * 10) as u8)).collect() };
        let e = |id: &str, vals: &[(&str, f32)]| {
            let mut f = new_fx(find(id).unwrap(), None);
            for (k, v) in vals {
                f.params.insert(k.to_string(), Keyframes { keys: vec![Keyframe { t: 0.0, v: *v, curve: Curve::Linear }] });
            }
            eval(&f, 0.0).unwrap()
        };
        let mut a = ramp.clone();
        compositor(
            &mut a,
            &Rgba8Image::new([20, 4], Rgba8::from_gray(128)),
            &e("milan.comp.displacement", &[("horizontal", 0.5), ("vertical", 0.0)]),
            1.0,
            1,
        );
        assert!(a.pixels.iter().zip(&ramp.pixels).all(|(x, y)| x.r().abs_diff(y.r()) <= 10));
        let mut b = ramp.clone();
        compositor(
            &mut b,
            &Rgba8Image::new([20, 4], Rgba8::from_rgb(255, 128, 0)),
            &e("milan.comp.displacement", &[("horizontal", 0.25), ("vertical", 0.0)]),
            1.0,
            1,
        );
        assert_eq!(b.pixels[2].r(), ramp.pixels[7].r(), "5 px across (a quarter of 20, full red)");
        let mut c = ramp.clone();
        compositor(&mut c, &Rgba8Image::new([20, 4], Rgba8::from_gray(90)), &e("milan.comp.bump_map", &[]), 1.0, 1);
        assert!(c.pixels == ramp.pixels, "a flat map has no relief");
        let mut d = ramp.clone();
        compositor(&mut d, &Rgba8Image::new([20, 4], Rgba8::WHITE), &e("milan.comp.height_map", &[("angle", 0.0), ("amount", 0.5)]), 1.0, 1);
        assert_eq!(d.pixels[0].r(), ramp.pixels[2].r(), "white moves 0.5 x 4 px = 2 px along 0°");
        // R7 (2026-12-01 sweep): Mask Generator: the map's luminance masks what is below; Invert flips it; a channel
        // and a Low / High in ramp choose what shows; opacity fades the mask out.
        let white = Rgba8Image::new([20, 4], Rgba8::WHITE);
        let mut m = white.clone();
        compositor(&mut m, &ramp, &e("milan.comp.mask_generator", &[]), 1.0, 1);
        assert_eq!((m.pixels[0].a(), m.pixels[10].a(), m.pixels[19].a()), (0, 100, 190), "luminance");
        let mut inv = white.clone();
        compositor(&mut inv, &ramp, &e("milan.comp.mask_generator", &[("invert", 1.0)]), 1.0, 1);
        assert_eq!((inv.pixels[0].a(), inv.pixels[19].a()), (255, 65));
        let mut hard = white.clone();
        compositor(&mut hard, &ramp, &e("milan.comp.mask_generator", &[("low", 0.5), ("high", 0.5)]), 1.0, 1);
        assert_eq!((hard.pixels[12].a(), hard.pixels[13].a()), (0, 255), "a hard step where Low and High in meet");
        let red = Rgba8Image::new([20, 4], Rgba8::from_rgb(255, 0, 0));
        let mut g = white.clone();
        compositor(&mut g, &red, &e("milan.comp.mask_generator", &[("channel", 3.0)]), 1.0, 1);
        assert_eq!(g.pixels[5].a(), 0, "no green in red");
        let mut half = white.clone();
        compositor(&mut half, &Rgba8Image::new([20, 4], Rgba8::TRANSPARENT), &e("milan.comp.mask_generator", &[("channel", 1.0)]), 0.5, 1);
        assert_eq!(half.pixels[0].a(), 128, "half opacity: half the mask");
        assert_eq!(mask_generator_value(Rgba8::from_rgba_premultiplied(0, 0, 0, 0), 2, 0.0, 1.0), 0.0);
    }

    #[test]
    fn striped_equals_single_thread() {
        let img = picture(300, 240);
        for info in catalog(PluginKind::VideoFx) {
            for pr in info.presets {
                let e = preset_eval(info, Some(pr));
                let (mut one, mut many) = (img.clone(), img.clone());
                apply(&mut one, &e, 1);
                apply(&mut many, &e, 5);
                assert!(one.pixels == many.pixels, "{} {}", info.id, pr.name);
            }
        }
    }

    #[test]
    fn grading_maths() {
        let grey = |v: u8| Rgba8Image::new([1, 1], Rgba8::from_gray(v));
        let g = |vals: &[(&str, f32)], v: u8| run(GRADING, vals, &grey(v)).pixels[0].r();
        assert_eq!(g(&[("gain.y", 2.0)], 100), 200);
        assert_eq!(g(&[("lift.y", 0.1)], 0), 26); // 0.1 x 255
        assert_eq!(g(&[("lift.y", 0.1)], 255), 255);
        assert_eq!(g(&[("lift.r", 0.1)], 0), 26);
        for v in [30u8, 128, 220] {
            let want = ((v as f64 / 255.0).powf(1.0 / 2.2) * 255.0).round() as i32;
            assert!((g(&[("gamma.y", 2.2)], v) as i32 - want).abs() <= 1);
        }
        // Saturation 0 makes grey; a curve passes through its points.
        let red = Rgba8Image::new([1, 1], Rgba8::from_rgb(200, 40, 40));
        let p = run(GRADING, &[("saturation", 0.0)], &red).pixels[0];
        assert!(p.r() == p.g() && p.g() == p.b());
        let pts = parse_points("1:1; 0:0;0.25:0.6;0.5:0.7");
        assert_eq!(pts[0], (0.0, 0.0));
        for &(x, y) in &pts {
            assert!((monotone(&pts, x) - y).abs() < 1e-6);
        }
        let ys: Vec<f32> = (0..=100).map(|i| monotone(&pts, i as f32 / 100.0)).collect();
        assert!(ys.windows(2).all(|w| w[1] >= w[0] - 1e-6), "monotone");
        let curved = with_text(fx(GRADING, &[]), "curve.m", "0:0;0.5:0.75;1:1");
        let mut img = grey(128);
        apply(&mut img, &curved, 1);
        assert!((img.pixels[0].r() as i32 - 191).abs() <= 1);
    }
}
