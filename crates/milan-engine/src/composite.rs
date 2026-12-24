//! CPU compositor: premultiplied 8-bit `Rgba8` layers, bottom to top, row stripes on scoped threads.
use crate::{Rgba8, Rgba8Image};
use std::sync::Arc;
use crate::picture::Picture;
use crate::plan::{EventPlan, FramePlan, Item, Nested, SrcAt, TrackPlan};
use crate::plugins::FxEval;
use crate::wide::{Depth, WImage, Working};
use crate::{raster, transition, vfx};
use crate::project::{Composite, Halo};

/// x' = a x + b y + tx, y' = c x + d y + ty.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Affine {
    pub fn translate(x: f64, y: f64) -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: x, ty: y }
    }

    pub fn scale(sx: f64, sy: f64) -> Self {
        Self { a: sx, b: 0.0, c: 0.0, d: sy, tx: 0.0, ty: 0.0 }
    }

    /// Clockwise on screen (y points down): 90 degrees maps (1, 0) to (0, 1).
    pub fn rotate(deg: f64) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Self { a: c, b: -s, c: s, d: c, tx: 0.0, ty: 0.0 }
    }

    /// `self` first, then `o`.
    pub fn then(self, o: Affine) -> Affine {
        Affine {
            a: o.a * self.a + o.b * self.c,
            b: o.a * self.b + o.b * self.d,
            c: o.c * self.a + o.d * self.c,
            d: o.c * self.b + o.d * self.d,
            tx: o.a * self.tx + o.b * self.ty + o.tx,
            ty: o.c * self.tx + o.d * self.ty + o.ty,
        }
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.b * y + self.tx, self.c * x + self.d * y + self.ty)
    }

    pub fn inverse(&self) -> Option<Affine> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Affine { a, b, c, d, tx: -(a * self.tx + b * self.ty), ty: -(c * self.tx + d * self.ty) })
    }
}

/// Decoded pictures for the compositor; a None draws nothing (the implementation records why).
pub trait Sources {
    fn get(&mut self, s: &SrcAt, w: u32, h: u32) -> Option<Arc<Rgba8Image>>;

    /// GPU upload: the picture as the decoder gave it, for the GPU compositor to upload: its planes when it streamed
    /// them (`DecoderPool::planes`), which convert on the GPU to exactly what `get` gives.
    fn get_upload(&mut self, s: &SrcAt, w: u32, h: u32) -> Option<crate::yuv::Decoded> {
        self.get(s, w, h).map(crate::yuv::Decoded::Rgba)
    }

    /// What the pictures depend on besides the frame plan (the preview's quality: its scaler, proxies, planes): pictures
    /// made from them are cached apart per value (R33 temporal inputs).
    fn variant(&self) -> u64 {
        0
    }

    /// R40b: the picture in the float working space `wk`: a source decoded at 16 bits or in float (`MediaRef::wide`)
    /// through its input transform, anything 8-bit (generated media, an 8-bit nested timeline's source) as SDR.
    fn get_wide(&mut self, s: &SrcAt, w: u32, h: u32, wk: &Working) -> Option<Arc<WImage>> {
        let img = self.get(s, w, h)?;
        Some(Arc::new(match s.m.wide.as_deref() {
            Some(i) if s.generator.is_none() && img.size == [w as usize * i.depth.factor(), h as usize] => {
                i.convert(&img, w as usize, h as usize, i.depth == Depth::B8)
            }
            _ => wk.from_sdr8(&img),
        }))
    }
}

/// R21a: what composes a frame plan into a picture: this module's code (`CpuCompositor`, the reference) or the GPU
/// (`gpu::GpuCompositor`), which gives the same picture within 2 in 255 and leaves to the CPU what it does not do.
pub trait Compositor: Send + Sync {
    /// `compose`: frame `fp` at `w` x `h`; None when this compositor cannot make this frame (the caller then uses the
    /// CPU, which composes every frame). R21c: the GPU leaves the frame on the GPU (`Picture::gpu`).
    fn compose(&self, fp: &FramePlan, src: &mut dyn Sources, w: usize, h: usize, bilinear: bool, k: usize) -> Option<Picture>;
    /// R40b: `compose` in float, in working space `wk` (a 32-bit floating point project); None as for `compose`.
    #[allow(clippy::too_many_arguments)]
    fn compose_wide(
        &self,
        _fp: &FramePlan,
        _src: &mut dyn Sources,
        _w: usize,
        _h: usize,
        _bilinear: bool,
        _k: usize,
        _wk: &Arc<Working>,
    ) -> Option<Picture> {
        None
    }
    /// For the Preferences and the benches.
    fn name(&self) -> String;
    /// GPU upload: this compositor uploads decoded planes (`Sources::get_upload`), so the decoders may give them.
    fn planes(&self) -> bool {
        false
    }
}

/// The CPU compositor: `compose`, on `k` row stripes.
pub struct CpuCompositor;

impl Compositor for CpuCompositor {
    fn compose(&self, fp: &FramePlan, src: &mut dyn Sources, w: usize, h: usize, bilinear: bool, k: usize) -> Option<Picture> {
        Some(Picture::cpu(Arc::new(compose(fp, src, w, h, bilinear, k))))
    }

    fn compose_wide(
        &self,
        fp: &FramePlan,
        src: &mut dyn Sources,
        w: usize,
        h: usize,
        bilinear: bool,
        k: usize,
        wk: &Arc<Working>,
    ) -> Option<Picture> {
        Some(Picture::wide(Arc::new(crate::wide::compose::compose(fp, src, w, h, bilinear, k, wk)), wk.clone()))
    }

    fn name(&self) -> String {
        "CPU".into()
    }
}

/// round(x * y / 255) for x, y in 0..=255.
#[inline]
pub fn mul255(x: u32, y: u32) -> u32 {
    let t = x * y + 128;
    (t + (t >> 8)) >> 8
}

/// Row stripes per frame: half the cores, 1..=6.
pub fn stripes() -> usize {
    (std::thread::available_parallelism().map_or(1, |n| n.get()) / 2).clamp(1, 6)
}

/// Run `f(y, row)` over the rows of `px` (`w` wide), on up to `k` scoped threads.
pub(crate) fn par_rows(px: &mut [Rgba8], w: usize, k: usize, f: impl Fn(usize, &mut [Rgba8]) + Sync) {
    let rows = px.len() / w.max(1);
    if k <= 1 || rows < 2 * k || px.len() < 32_768 {
        px.chunks_mut(w).enumerate().for_each(|(y, r)| f(y, r));
        return;
    }
    let (per, low) = (rows.div_ceil(k), crate::proc::is_below_normal());
    let f = &f;
    std::thread::scope(|s| {
        for (i, chunk) in px.chunks_mut(per * w).enumerate() {
            s.spawn(move || {
                // R19: a render's stripes run at its below-normal priority.
                if low {
                    crate::proc::below_normal_thread();
                }
                chunk.chunks_mut(w).enumerate().for_each(|(j, r)| f(i * per + j, r))
            });
        }
    });
}

/// Premultiplied source-over of `s` scaled by `a8` onto `d`.
#[inline]
pub(crate) fn over(d: Rgba8, s: Rgba8, a8: u32) -> Rgba8 {
    let s = if a8 == 255 { s.to_array() } else { s.to_array().map(|c| mul255(c as u32, a8) as u8) };
    if s[3] == 255 {
        return Rgba8::from_rgba_premultiplied(s[0], s[1], s[2], 255);
    }
    let (d, inv) = (d.to_array(), 255 - s[3] as u32);
    let o: [u8; 4] = std::array::from_fn(|i| (s[i] as u32 + mul255(d[i] as u32, inv)).min(255) as u8);
    Rgba8::from_rgba_premultiplied(o[0], o[1], o[2], o[3])
}

/// Bilinear sample at 16.16 position (u, v) (pixel centres at integers), clamped to the edge pixels.
#[inline]
fn bilerp(src: &Rgba8Image, u: i64, v: i64) -> Rgba8 {
    let [sw, sh] = src.size;
    let (iu, iv) = (u >> 16, v >> 16);
    let (fu, fv) = (((u >> 8) & 255) as u32, ((v >> 8) & 255) as u32);
    let (x0, x1) = (iu.clamp(0, sw as i64 - 1) as usize, (iu + 1).clamp(0, sw as i64 - 1) as usize);
    let (y0, y1) = (iv.clamp(0, sh as i64 - 1) as usize, (iv + 1).clamp(0, sh as i64 - 1) as usize);
    let p = |x: usize, y: usize| src.pixels[y * sw + x].to_array();
    let (p00, p10, p01, p11) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
    let o: [u8; 4] = std::array::from_fn(|i| {
        let top = p00[i] as u32 * (256 - fu) + p10[i] as u32 * fu;
        let bot = p01[i] as u32 * (256 - fu) + p11[i] as u32 * fu;
        ((top * (256 - fv) + bot * fv + 32768) >> 16) as u8
    });
    Rgba8::from_rgba_premultiplied(o[0], o[1], o[2], o[3])
}

/// The whole-pixel offset when `m` is a scale-1 translation (within float noise), else None.
pub(crate) fn whole_pixel(m: Affine) -> Option<(i64, i64)> {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    (near(m.a, 1.0) && near(m.d, 1.0) && near(m.b, 0.0) && near(m.c, 0.0) && near(m.tx, m.tx.round()) && near(m.ty, m.ty.round()))
        .then(|| (m.tx.round() as i64, m.ty.round() as i64))
}

/// Resampling: `a` becomes (1 - w) a + w b, per premultiplied channel (pictures of one size).
pub fn blend_frames(a: &mut Rgba8Image, b: &Rgba8Image, w: f32, k: usize) {
    if a.size != b.size {
        return;
    }
    let (w8, cols) = ((w.clamp(0.0, 1.0) * 256.0).round() as u32, a.size[0]);
    par_rows(&mut a.pixels, cols, k, |y, row| {
        for (p, q) in row.iter_mut().zip(&b.pixels[y * cols..(y + 1) * cols]) {
            let (x, z) = (p.to_array(), q.to_array());
            let o: [u8; 4] = std::array::from_fn(|i| ((x[i] as u32 * (256 - w8) + z[i] as u32 * w8 + 128) >> 8) as u8);
            *p = Rgba8::from_rgba_premultiplied(o[0], o[1], o[2], o[3]);
        }
    });
}

/// Reduce Interlace Flicker: each row becomes (above + 2 x row + below) / 4, the edge rows repeated.
pub fn reduce_flicker(img: &mut Rgba8Image, k: usize) {
    let [w, h] = img.size;
    if h < 2 {
        return;
    }
    let src = img.pixels.clone();
    par_rows(&mut img.pixels, w, k, |y, row| {
        let line = |y: usize| &src[y * w..(y + 1) * w];
        let (up, mid, down) = (line(y.saturating_sub(1)), line(y), line((y + 1).min(h - 1)));
        for (x, p) in row.iter_mut().enumerate() {
            let (u, m, d) = (up[x].to_array(), mid[x].to_array(), down[x].to_array());
            let o: [u8; 4] = std::array::from_fn(|i| ((u[i] as u32 + 2 * m[i] as u32 + d[i] as u32 + 2) >> 2) as u8);
            *p = Rgba8::from_rgba_premultiplied(o[0], o[1], o[2], o[3]);
        }
    });
}

/// 16.16 fixed point: source positions in `draw`.
pub(crate) const ONE: f64 = 65536.0;

/// The destination pixels a `src`-sized picture drawn through `m` can touch: [x0, x1, y0, y1], None when none.
pub(crate) fn bounds(m: Affine, [sw, sh]: [usize; 2], [dw, dh]: [usize; 2]) -> Option<[usize; 4]> {
    let pts = [(0.0, 0.0), (sw as f64, 0.0), (0.0, sh as f64), (sw as f64, sh as f64)].map(|(x, y)| m.apply(x, y));
    let lo = |f: fn(&(f64, f64)) -> f64, max: usize| (pts.iter().map(f).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize).min(max);
    let hi = |f: fn(&(f64, f64)) -> f64, max: usize| (pts.iter().map(f).fold(f64::NEG_INFINITY, f64::max).ceil().max(0.0) as usize).min(max);
    let (x0, x1, y0, y1) = (lo(|p| p.0, dw), hi(|p| p.0, dw), lo(|p| p.1, dh), hi(|p| p.1, dh));
    (x0 < x1 && y0 < y1).then_some([x0, x1, y0, y1])
}

/// The destination pixels a `src`-sized picture covers at whole-pixel offset `(ox, oy)`: [x0, x1, y0, y1], None when none.
pub(crate) fn spans((ox, oy): (i64, i64), [sw, sh]: [usize; 2], [dw, dh]: [usize; 2]) -> Option<[usize; 4]> {
    let span = |o: i64, s: usize, d: usize| (o.clamp(0, d as i64) as usize, (o + s as i64).clamp(0, d as i64) as usize);
    let ((x0, x1), (y0, y1)) = (span(ox, sw, dw), span(oy, sh, dh));
    (x0 < x1 && y0 < y1).then_some([x0, x1, y0, y1])
}

/// Draw `src` through `m` (source pixel edges -> destination pixel edges) at `alpha` onto `dst`, source-over.
/// Outside the source rectangle nothing is drawn, so letterbox bars stay as they were.
pub fn draw(dst: &mut Rgba8Image, src: &Rgba8Image, m: Affine, alpha: f32, bilinear: bool, k: usize) {
    let a8 = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    let Some(inv) = m.inverse() else { return };
    let ([dw, _], [sw, sh]) = (dst.size, src.size);
    if a8 == 0 || sw == 0 || sh == 0 {
        return;
    }
    let Some([x0, x1, y0, y1]) = bounds(m, src.size, dst.size) else { return };
    if let Some((ox, oy)) = whole_pixel(m) {
        // Fast path: the source at its own size on the pixel grid (a full-frame event decoded at the preview size).
        if let Some([x0, x1, y0, y1]) = spans((ox, oy), src.size, dst.size) {
            par_rows(&mut dst.pixels[y0 * dw..y1 * dw], dw, k, |yr, row| {
                let srow = &src.pixels[((y0 + yr) as i64 - oy) as usize * sw..][..sw];
                for (x, px) in row.iter_mut().enumerate().take(x1).skip(x0) {
                    *px = over(*px, srow[(x as i64 - ox) as usize], a8);
                }
            });
        }
        return;
    }
    let (du, dv) = ((inv.a * ONE).round() as i64, (inv.c * ONE).round() as i64);
    let (umax, vmax) = ((sw as i64) << 16, (sh as i64) << 16);
    par_rows(&mut dst.pixels[y0 * dw..y1 * dw], dw, k, |yr, row| {
        let (u0, v0) = inv.apply(x0 as f64 + 0.5, (y0 + yr) as f64 + 0.5);
        let (mut u, mut v) = ((u0 * ONE).floor() as i64, (v0 * ONE).floor() as i64);
        for px in &mut row[x0..x1] {
            if u >= 0 && v >= 0 && u < umax && v < vmax {
                let s = if bilinear { bilerp(src, u - 32768, v - 32768) } else { src.pixels[(v >> 16) as usize * sw + (u >> 16) as usize] };
                *px = over(*px, s, a8);
            }
            u += du;
            v += dv;
        }
    });
}

/// B(backdrop, source) for one channel of an opaque source, in 0..=255: the modes kept in integer maths for speed.
fn blend_channel(mode: Composite, cd: u32, cs: u32) -> Option<u32> {
    Some(match mode {
        Composite::Add => (cd + cs).min(255),
        Composite::Subtract => cd.saturating_sub(cs),
        Composite::Multiply => mul255(cs, cd),
        Composite::Screen => cs + cd - mul255(cs, cd),
        Composite::Overlay if cd < 128 => mul255(2 * cs, cd),
        Composite::Overlay => 255 - mul255(2 * (255 - cs), 255 - cd),
        Composite::Darken => cs.min(cd),
        Composite::Lighten => cs.max(cd),
        Composite::Difference => cs.abs_diff(cd),
        _ => return None,
    })
}

/// B(backdrop, source) of a separable mode on one channel 0..=1 (W3C Compositing and Blending; VEGAS's Difference
/// Squared is the difference squared, Hard Mix Photoshop's).
fn separable(mode: Composite, b: f32, s: f32) -> f32 {
    use Composite::*;
    match mode {
        Add => (b + s).min(1.0),
        Subtract => (b - s).max(0.0),
        Multiply => b * s,
        Screen => b + s - b * s,
        Overlay => separable(HardLight, s, b),
        Darken => b.min(s),
        Lighten => b.max(s),
        Difference => (b - s).abs(),
        HardLight if s <= 0.5 => 2.0 * b * s,
        HardLight => 1.0 - 2.0 * (1.0 - b) * (1.0 - s),
        Dodge if b <= 0.0 => 0.0,
        Dodge if s >= 1.0 => 1.0,
        Dodge => (b / (1.0 - s)).min(1.0),
        Burn if b >= 1.0 => 1.0,
        Burn if s <= 0.0 => 0.0,
        Burn => 1.0 - ((1.0 - b) / s).min(1.0),
        DifferenceSquared => (b - s) * (b - s),
        SoftLight if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
        SoftLight => {
            let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
            b + (2.0 * s - 1.0) * (d - b)
        }
        Exclusion => b + s - 2.0 * b * s,
        HardMix => (b + s >= 1.0) as u8 as f32,
        _ => s,
    }
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// W3C SetLum (with ClipColor). A grey out of range (its channels all equal, so `l - n` or `x - l` is 0) is left
/// for the caller's clamp: the division would make a NaN, which `as u8` turned black (R21a: the GPU does the same).
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    let c = c.map(|v| v + d);
    let l = lum(c);
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    c.map(|v| if n < 0.0 && l > n { l + (v - l) * l / (l - n) } else { v })
        .map(|v| if x > 1.0 && x > l { l + (v - l) * (1.0 - l) / (x - l) } else { v })
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// W3C SetSat.
fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut i = [0, 1, 2];
    i.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
    let (lo, mid, hi) = (c[i[0]], c[i[1]], c[i[2]]);
    let mut o = [0.0; 3];
    if hi > lo {
        (o[i[1]], o[i[2]]) = ((mid - lo) * s / (hi - lo), s);
    }
    o
}

/// The blended colour B(Cb, Cs) of straight colours.
fn mix(mode: Composite, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3] {
    match mode {
        Composite::Hue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        Composite::Saturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        Composite::Color => set_lum(cs, lum(cb)),
        Composite::Luminosity => set_lum(cb, lum(cs)),
        _ => std::array::from_fn(|i| separable(mode, cb[i], cs[i])),
    }
}

/// `s` (premultiplied, its alpha scaled by `o`) composited onto `d` with `mode`, for any backdrop alpha (W3C general
/// formula). Cut takes the source's alpha out of the backdrop (an opaque backdrop goes black there). In a compositing
/// group (`group`), Multiply (Mask) is a mask: the backdrop keeps the source's luminance times its alpha.
fn blend_px(d: Rgba8, s: Rgba8, mode: Composite, o: f32, group: bool) -> Rgba8 {
    let f = |c: Rgba8| c.to_array().map(|v| v as f32 / 255.0);
    let (dp, sp) = (f(d), f(s).map(|v| v * o));
    let (ab, a) = (dp[3], sp[3]);
    let out = |c: [f32; 4]| {
        let q = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        Rgba8::from_rgba_premultiplied(q[0], q[1], q[2], q[3])
    };
    let straight = |c: [f32; 4], a: f32| if a > 0.0 { [c[0] / a, c[1] / a, c[2] / a] } else { [0.0; 3] };
    match mode {
        Composite::Cut => {
            let k = 1.0 - a;
            return out([dp[0] * k, dp[1] * k, dp[2] * k, if ab >= 1.0 { 1.0 } else { ab * k }]);
        }
        Composite::Multiply if group => {
            // At opacity o the mask goes 1 - o of the way back to clear.
            let m = lum(straight(sp, a)).min(1.0) * a + (1.0 - o);
            return out(dp.map(|v| v * m));
        }
        _ if a <= 0.0 => return d,
        _ => {}
    }
    let b = mix(mode, straight(dp, ab), straight(sp, a));
    let c: [f32; 3] = std::array::from_fn(|i| sp[i] * (1.0 - ab) + dp[i] * (1.0 - a) + a * ab * b[i].clamp(0.0, 1.0));
    out([c[0], c[1], c[2], a + ab - a * ab])
}

/// Composite `layer` onto `acc` with `mode` at `opacity`: (1 - a) Cd + a B(Cd, Cs) over an opaque backdrop, the W3C
/// general formula over a transparent one (inside a compositing group, `group`). Custom runs `compositor`.
pub(crate) fn blend(acc: &mut Rgba8Image, layer: &Rgba8Image, mode: Composite, opacity: f32, compositor: Option<&FxEval>, group: bool, k: usize) {
    if mode == Composite::Custom {
        // A compositor this build does not know draws the layer as Source Alpha.
        match compositor {
            Some(c) if crate::plugins::find(c.id).is_some() => return vfx::compositor(acc, layer, c, opacity, k),
            _ => return blend(acc, layer, Composite::SourceAlpha, opacity, None, group, k),
        }
    }
    let o8 = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    let o = o8 as f32 / 255.0;
    let mask = group && mode == Composite::Multiply;
    let w = acc.size[0];
    par_rows(&mut acc.pixels, w, k, |y, row| {
        for (d, &s) in row.iter_mut().zip(&layer.pixels[y * w..(y + 1) * w]) {
            if s.a() == 0 && !mask {
                continue;
            }
            if matches!(mode, Composite::SourceAlpha | Composite::ThreeD) {
                *d = over(*d, s, o8);
                continue;
            }
            let dd = d.to_array();
            if dd[3] < 255 || mask || blend_channel(mode, 0, 0).is_none() {
                *d = blend_px(*d, s, mode, o, group);
                continue;
            }
            let s = s.to_array().map(|c| mul255(c as u32, o8));
            let sa = s[3];
            if sa == 0 {
                continue;
            }
            let ch = |i: usize| {
                let cs = ((s[i] * 255 + sa / 2) / sa).min(255);
                (mul255(dd[i] as u32, 255 - sa) + mul255(sa, blend_channel(mode, dd[i] as u32, cs).unwrap_or(cs))).min(255) as u8
            };
            *d = Rgba8::from_rgba_premultiplied(ch(0), ch(1), ch(2), 255);
        }
    });
}

/// Track Motion then the frame size: normalised frame -> output pixels.
pub(crate) fn layer_to_out(l: &TrackPlan, w: usize, h: usize) -> Affine {
    l.motion.then(Affine::scale(w as f64, h as f64))
}

/// Decode size for an event: the smallest of full, 1/2, 1/4, 1/8 of the source covering its size on screen.
pub(crate) fn decode_size(e: &EventPlan, to_out: Affine) -> (u32, u32) {
    let (sw, sh) = (e.src.m.w.max(2), e.src.m.h.max(2));
    let m = e.place.then(to_out);
    let need = m.a.hypot(m.c).max(m.b.hypot(m.d) * sw as f64 / sh as f64);
    let w = [8, 4, 2, 1].into_iter().map(|d| sw / d).find(|&w| w as f64 >= need).unwrap_or(sw);
    let w = (w / 2 * 2).max(2);
    (w, ((w as f64 * sh as f64 / sw as f64 / 2.0).round() as u32 * 2).max(2))
}

/// Every source a frame will ask for, at the size it will ask: for decoder pre-warming.
pub fn requests(fp: &FramePlan, w: usize, h: usize) -> Vec<(&SrcAt, u32, u32)> {
    let mut v = Vec::new();
    for l in &fp.layers {
        let to_out = layer_to_out(l, w, h);
        for e in l.items.iter().flat_map(events) {
            let (dw, dh) = decode_size(e, to_out);
            match e.src.nested.as_deref() {
                // R6a: a nested timeline asks for what its own frame does, at the size it is composed.
                Some(Nested::Frame(fs)) => v.extend(fs.iter().flat_map(|f| requests(&f.0, dw as usize, dh as usize))),
                Some(Nested::Offline(_)) => {}
                None => v.push((&e.src, dw, dh)),
            }
        }
    }
    v
}

/// R6a: a nested timeline's frame `w` x `h` (transparent where nothing covers it), through the same sources.
fn compose_nested(fs: &[(FramePlan, f32)], src: &mut dyn Sources, w: u32, h: u32, bilinear: bool, k: usize) -> Rgba8Image {
    let frames: Vec<Rgba8Image> = fs.iter().map(|f| compose(&f.0, src, w as usize, h as usize, bilinear, k)).collect();
    if frames.len() == 1 { frames.into_iter().next().expect("one frame") } else { mean(&frames, &fs.iter().map(|f| f.1).collect::<Vec<_>>()) }
}

/// The events an item draws, bottom first, with the alpha factor each gets.
pub(crate) fn events(i: &Item) -> Vec<&EventPlan> {
    match i {
        Item::Event(e) => vec![e],
        Item::Mix { a, b, .. } => a.iter().chain(b).collect(),
    }
}

/// One event's source through its resampling, flicker filter, event FX and masks (on a copy). `to_out` (with Track
/// Motion) sets the decode size.
pub(crate) fn event_image(src: &mut dyn Sources, e: &EventPlan, to_out: Affine, bilinear: bool, k: usize) -> Option<Arc<Rgba8Image>> {
    let (dw, dh) = decode_size(e, to_out);
    let mut img = match e.src.nested.as_deref() {
        Some(Nested::Frame(fs)) => Some(Arc::new(compose_nested(fs, src, dw, dh, bilinear, k))),
        _ => src.get(&e.src, dw, dh),
    }?;
    if let Some((n, w)) = e.next {
        if let Some(b) = src.get(&SrcAt { m: e.src.m.clone(), sf: Some(n), generator: None, nested: None }, dw, dh) {
            blend_frames(Arc::make_mut(&mut img), &b, w, k);
        }
    }
    if e.flicker {
        reduce_flicker(Arc::make_mut(&mut img), k);
    }
    crate::mvfx::event_fx(Arc::make_mut(&mut img), e, src, (dw, dh), k);
    raster::apply(Arc::make_mut(&mut img), &e.masks, k);
    Some(img)
}

// ---- R33 temporal: an OFX plug-in's input at other times

thread_local! {
    /// The frames around the one this thread composes (`compose` sets it from `FramePlan::around`).
    static AROUND: std::cell::RefCell<Option<Arc<crate::plan::Around>>> = const { std::cell::RefCell::new(None) };
    /// Inputs composed for temporal plug-ins, by what they were made from (`input_key`), oldest first: a plug-in that
    /// reads t-2..t+2 composes each neighbour once, not five times as the frames go by.
    static INPUTS: std::cell::RefCell<std::collections::VecDeque<(u64, Arc<Rgba8Image>)>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    /// `INPUTS` for float projects (`temporal_input_wide`).
    static INPUTS_WIDE: std::cell::RefCell<std::collections::VecDeque<(u64, Arc<crate::wide::WImage>)>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// The temporal inputs kept per compositing thread, at most (bytes).
const INPUT_CACHE_BYTES: usize = 256 << 20;

/// Temporal inputs composed so far (not found in the cache): the tests count them.
pub static INPUTS_MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Run `f` with `around` as the frames around the one composed (as it was afterwards).
pub fn with_around<R>(around: Option<Arc<crate::plan::Around>>, f: impl FnOnce() -> R) -> R {
    let old = AROUND.with(|a| a.replace(around));
    let r = f();
    AROUND.with(|a| *a.borrow_mut() = old);
    r
}

/// The frames around the one this thread composes (None outside `compose`, or inside a neighbour's composition).
pub fn around() -> Option<Arc<crate::plan::Around>> {
    AROUND.with(|a| a.borrow().clone())
}

/// Where FX instance `inst` is in a frame plan, and its place in its chain.
pub(crate) enum Spot<'a> {
    /// On an event (of that track).
    Event(&'a TrackPlan, &'a EventPlan, usize),
    Track(&'a TrackPlan, usize),
    Output(usize),
}

pub(crate) fn spot<'a>(fp: &'a FramePlan, inst: &str) -> Option<Spot<'a>> {
    let at = |fx: &[FxEval]| fx.iter().position(|f| f.t("ofx.inst") == inst);
    if let Some(i) = at(&fp.out_fx) {
        return Some(Spot::Output(i));
    }
    for l in &fp.layers {
        if let Some(i) = at(&l.fx) {
            return Some(Spot::Track(l, i));
        }
        for e in l.items.iter().flat_map(events) {
            if let Some(i) = at(&e.fx) {
                return Some(Spot::Event(l, e, i));
            }
        }
    }
    None
}

/// 10.24: where an FX's picture is on the output frame (`placed`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// The picture's normalised coordinates (0..1, origin top left) to the output frame's: an event FX through the
    /// event's Pan/Crop and the track's Track Motion, a track FX through Track Motion, an output FX as it is.
    pub to_frame: Affine,
    /// The picture's size at full quality (an event FX: its media's; else the project's).
    pub size: [u32; 2],
    /// The FX's own time (seconds; event-relative for an event FX).
    pub at: f64,
}

/// 10.24: where FX instance `inst` is on frame `fp` of a `w` x `h` project; None when it is not on the frame.
pub fn placed(fp: &FramePlan, inst: &str, (w, h): (u32, u32)) -> Option<Placed> {
    let at = |f: &FxEval| f.f("ofx.time") as f64 / (f.f("ofx.fps") as f64).max(1.0);
    Some(match spot(fp, inst)? {
        Spot::Output(i) => Placed { to_frame: Affine::scale(1.0, 1.0), size: [w, h], at: at(&fp.out_fx[i]) },
        Spot::Track(l, i) => Placed { to_frame: l.motion, size: [w, h], at: at(&l.fx[i]) },
        Spot::Event(l, e, i) => Placed { to_frame: e.place.then(l.motion), size: [e.src.m.w, e.src.m.h], at: at(&e.fx[i]) },
    })
}

/// What the input at `s` is made from, as a cache key (its plan up to the FX, the size).
fn input_key(fp: &FramePlan, s: &Spot, size: [usize; 2], bilinear: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let text = match s {
        Spot::Event(_, e, i) => format!("e {:?} {:?} {:?} {} {:?}", e.src, e.next, e.flicker, size[0], &e.fx[..*i]),
        Spot::Track(l, i) => format!("t {:?} {:?} {:?} {:?}", l.items, l.motion, l.persp, &l.fx[..*i]),
        Spot::Output(i) => format!("o {} {:?} {:?}", fp.alpha, fp.layers, &fp.out_fx[..*i]),
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (text, size, bilinear).hash(&mut h);
    h.finish()
}

/// The input of the FX at `s` in frame plan `fp`, `size`, as that frame's own chain makes it: an event FX the event's
/// source through the resampling, flicker filter and event FX before it; a track FX the track's own frame (its events,
/// before Track Motion) through the track FX before it; a Video Output FX the composed frame through the output FX
/// before it. Temporal plug-ins before it in the chain get their current frame there.
fn input_at(src: &mut dyn Sources, fp: &FramePlan, s: &Spot, [w, h]: [usize; 2], bilinear: bool, k: usize) -> Option<Rgba8Image> {
    with_around(None, || match s {
        Spot::Event(_, e, i) => {
            let (dw, dh) = (w as u32, h as u32);
            let mut img = match e.src.nested.as_deref() {
                Some(Nested::Frame(fs)) => Arc::new(compose_nested(fs, src, dw, dh, bilinear, k)),
                _ => src.get(&e.src, dw, dh)?,
            };
            if let Some((n, wt)) = e.next {
                if let Some(b) = src.get(&SrcAt { m: e.src.m.clone(), sf: Some(n), generator: None, nested: None }, dw, dh) {
                    blend_frames(Arc::make_mut(&mut img), &b, wt, k);
                }
            }
            if e.flicker {
                reduce_flicker(Arc::make_mut(&mut img), k);
            }
            let mut before = (*e).clone();
            before.fx.truncate(*i);
            crate::mvfx::event_fx(Arc::make_mut(&mut img), &before, src, (dw, dh), k);
            Some(Arc::try_unwrap(img).unwrap_or_else(|a| (*a).clone()))
        }
        Spot::Track(l, i) => {
            let mut layer = Rgba8Image::new([w, h], Rgba8::TRANSPARENT);
            draw_items(&mut layer, src, l, 1.0, bilinear, k, false);
            for f in &l.fx[..*i] {
                vfx::apply(&mut layer, f, k);
            }
            Some(layer)
        }
        Spot::Output(i) => {
            let mut acc = compose_layers(fp, src, w, h, bilinear, k);
            for f in &fp.out_fx[..*i] {
                vfx::apply(&mut acc, f, k);
            }
            Some(acc)
        }
    })
}

/// R33 temporal: the input of OFX instance `inst` (on the frame being composed) `offset` frames away, `size`: composed
/// from that frame's plan (`FramePlan::around`), kept for the next frames. Further than `plan::REACH` it is the
/// farthest frame there; where the instance is not on a frame (before its event starts, after it ends) the nearest
/// frame towards this one that has it. None: no frames around (the caller decides), or none has it (the current frame).
/// `wide`: the sources are a float project's, seen at 8 bits (kept apart in the cache).
#[allow(clippy::too_many_arguments)]
pub fn temporal_input(
    src: &mut dyn Sources,
    inst: &str,
    offset: f64,
    size: [usize; 2],
    bilinear: bool,
    k: usize,
    wide: bool,
) -> Option<Arc<Rgba8Image>> {
    let variant = src.variant() ^ wide as u64;
    temporal_lookup(&INPUTS, inst, offset, size, bilinear, variant, |i| i.pixels.len() * 4, |fp, s| input_at(src, fp, s, size, bilinear, k))
}

/// `temporal_input` for a float project: the input composed in float, in working space `wk`
/// (`wide::compose::input_at`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn temporal_input_wide(
    src: &mut dyn Sources,
    inst: &str,
    offset: f64,
    size: [usize; 2],
    bilinear: bool,
    k: usize,
    wk: &crate::wide::Working,
) -> Option<Arc<crate::wide::WImage>> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{wk:?}").hash(&mut h);
    let variant = src.variant() ^ h.finish();
    temporal_lookup(
        &INPUTS_WIDE,
        inst,
        offset,
        size,
        bilinear,
        variant,
        |i| i.px.len() * 16,
        |fp, s| crate::wide::compose::input_at(src, fp, s, size, bilinear, k, wk),
    )
}

/// The frame `offset` from this one that has instance `inst` (see `temporal_input`), its input made by `make` unless
/// `cache` holds it.
#[allow(clippy::too_many_arguments)]
fn temporal_lookup<T>(
    cache: &'static std::thread::LocalKey<std::cell::RefCell<std::collections::VecDeque<(u64, Arc<T>)>>>,
    inst: &str,
    offset: f64,
    size: [usize; 2],
    bilinear: bool,
    variant: u64,
    bytes: fn(&T) -> usize,
    mut make: impl FnMut(&FramePlan, &Spot) -> Option<T>,
) -> Option<Arc<T>> {
    let a = around()?;
    let reach = crate::plan::REACH;
    let mut at = a.n + (offset.round() as i64).clamp(-reach, reach);
    let step = (a.n - at).signum();
    while at != a.n {
        if let Some(fp) = a.at(at) {
            if let Some(s) = spot(fp, inst) {
                let key = input_key(fp, &s, size, bilinear) ^ variant.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                if let Some(hit) = cache.with(|c| {
                    let mut c = c.borrow_mut();
                    let i = c.iter().position(|e| e.0 == key)?;
                    let e = c.remove(i)?;
                    c.push_back(e.clone());
                    Some(e.1)
                }) {
                    return Some(hit);
                }
                let img = Arc::new(make(fp, &s)?);
                INPUTS_MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                cache.with(|c| {
                    let mut c = c.borrow_mut();
                    c.push_back((key, img.clone()));
                    while c.iter().map(|e| bytes(&e.1)).sum::<usize>() > INPUT_CACHE_BYTES && c.len() > 1 {
                        c.pop_front();
                    }
                });
                return Some(img);
            }
        }
        at += step;
    }
    None
}

/// R33 temporal: the `fetch` of OFX effect `f` (a track or Video Output FX) on a picture of `size`: its input at other
/// times from the frames around (`temporal_input`).
pub(crate) fn apply_temporal(img: &mut Rgba8Image, f: &FxEval, src: &mut dyn Sources, bilinear: bool, k: usize) {
    let (inst, size) = (f.t("ofx.inst").to_string(), img.size);
    crate::ofx::apply_with(img, f, &mut |layer, offset| {
        if layer != 0 {
            return None;
        }
        temporal_input(src, &inst, offset, size, bilinear, k, false)
    });
}

/// Where `event_image`'s picture `img` lands: its pixels to the event's place, then to `place_out`.
pub(crate) fn event_to(img: &Rgba8Image, e: &EventPlan, place_out: Affine) -> Affine {
    event_to_size(img.size, e, place_out)
}

/// `event_to` for a picture `w` x `h` (R21b: one on the GPU).
pub(crate) fn event_to_size([w, h]: [usize; 2], e: &EventPlan, place_out: Affine) -> Affine {
    Affine::scale(1.0 / w as f64, 1.0 / h as f64).then(e.place).then(place_out)
}

/// One event's source, through its event FX (on a copy), drawn at `alpha`. `to_out` (with Track Motion) sets the
/// decode size; `place_out` is where it lands (without Track Motion when track FX come first).
#[allow(clippy::too_many_arguments)]
fn draw_event(dst: &mut Rgba8Image, src: &mut dyn Sources, e: &EventPlan, to_out: Affine, place_out: Affine, alpha: f32, bilinear: bool, k: usize) {
    if alpha <= 0.0 {
        return;
    }
    if let Some(img) = event_image(src, e, to_out, bilinear, k) {
        draw(dst, &img, event_to(&img, e, place_out), alpha, bilinear, k);
    }
}

/// A transition with a known kind: both sides as whole `w` x `h` frames without Track Motion, mixed. `draw_items` then
/// moves it as one picture: a wipe or push stays inside a picture-in-picture, as in VEGAS, whichever path the track takes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn transition_image(
    src: &mut dyn Sources,
    a: Option<&EventPlan>,
    b: Option<&EventPlan>,
    p: f32,
    kind: &FxEval,
    to_out: Affine,
    [w, h]: [usize; 2],
    bilinear: bool,
    k: usize,
) -> Rgba8Image {
    let frame = Affine::scale(w as f64, h as f64);
    let mut side = |e: Option<&EventPlan>| {
        let mut img = Rgba8Image::new([w, h], Rgba8::TRANSPARENT);
        if let Some(e) = e {
            draw_event(&mut img, src, e, to_out, frame, e.alpha, bilinear, k);
        }
        img
    };
    let (ia, ib) = (side(a), side(b));
    transition::mix(kind, &ia, &ib, p, k)
}

fn draw_items(dst: &mut Rgba8Image, src: &mut dyn Sources, l: &TrackPlan, gain: f32, bilinear: bool, k: usize, with_motion: bool) {
    let [w, h] = dst.size;
    let to_out = layer_to_out(l, w, h);
    let place_out = if with_motion { to_out } else { Affine::scale(w as f64, h as f64) };
    for item in &l.items {
        match item {
            Item::Mix { a, b, p, kind: Some(kind) } => {
                let img = transition_image(src, a.as_ref(), b.as_ref(), *p, kind, to_out, [w, h], bilinear, k);
                let m = if with_motion { Affine::scale(1.0 / w as f64, 1.0 / h as f64).then(to_out) } else { Affine::translate(0.0, 0.0) };
                draw(dst, &img, m, gain, bilinear, k);
            }
            _ => {
                // An unknown transition draws as a dissolve: A, then B at alpha p (or A alone at 1 - p, out to nothing).
                let (p, out) = if let Item::Mix { p, b, .. } = item { (*p, b.is_none()) } else { (1.0, false) };
                let evs = events(item);
                let last = evs.len().saturating_sub(1);
                for (i, e) in evs.into_iter().enumerate() {
                    let w = if out {
                        1.0 - p
                    } else if i == last {
                        p
                    } else {
                        1.0
                    };
                    draw_event(dst, src, e, to_out, place_out, e.alpha * gain * w, bilinear, k);
                }
            }
        }
    }
}

/// Fade to Color: each pixel `t` of the way to `color`, at its own alpha (where the track is transparent it stays so).
fn fade_to(img: &mut Rgba8Image, [r, g, b]: [u8; 3], t: f32, k: usize) {
    let w = img.size[0];
    par_rows(&mut img.pixels, w, k, |_, row| {
        for p in row.iter_mut() {
            let a = p.a() as u32;
            let c = Rgba8::from_rgba_premultiplied(mul255(r as u32, a) as u8, mul255(g as u32, a) as u8, mul255(b as u32, a) as u8, a as u8);
            *p = vfx::lerp_px(*p, c, t);
        }
    });
}

/// 3x3 inverse (row-major); None when singular.
fn inv3(m: [f64; 9]) -> Option<[f64; 9]> {
    let [a, b, c, d, e, f, g, h, i] = m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    (det.abs() > 1e-12).then(|| {
        [e * i - f * h, c * h - b * i, b * f - c * e, f * g - d * i, a * i - c * g, c * d - a * f, d * h - e * g, b * g - a * h, a * e - b * d]
            .map(|v| v / det)
    })
}

/// Draw the frame-sized `src` through projective `hm` (source frame 0..1 to destination frame 0..1) onto `dst`,
/// source-over. Points behind the camera are not drawn.
fn draw_persp(dst: &mut Rgba8Image, src: &Rgba8Image, hm: [f64; 9], bilinear: bool, k: usize) {
    let ([dw, dh], [sw, sh]) = (dst.size, src.size);
    let Some(q) = inv3(hm) else { return };
    par_rows(&mut dst.pixels, dw, k, |y, row| {
        let v = (y as f64 + 0.5) / dh as f64;
        for (x, px) in row.iter_mut().enumerate() {
            let u = (x as f64 + 0.5) / dw as f64;
            let z = q[6] * u + q[7] * v + q[8];
            // z is 1 / depth: a point behind the camera maps back with z <= 0.
            if z <= 1e-9 {
                continue;
            }
            let (su, sv) = ((q[0] * u + q[1] * v + q[2]) / z * sw as f64, (q[3] * u + q[4] * v + q[5]) / z * sh as f64);
            if su < 0.0 || sv < 0.0 || su >= sw as f64 || sv >= sh as f64 {
                continue;
            }
            let s = if bilinear {
                bilerp(src, (su * 65536.0) as i64 - 32768, (sv * 65536.0) as i64 - 32768)
            } else {
                src.pixels[sv as usize * sw + su as usize]
            };
            *px = over(*px, s, 255);
        }
    });
}

/// 2D Shadow / 2D Glow: the picture's alpha, coloured at the halo's intensity, blurred and offset, drawn under it.
fn add_halos(img: &mut Rgba8Image, halos: [Option<Halo>; 2], k: usize) {
    let [w, h] = img.size;
    let mut under: Option<Rgba8Image> = None;
    for halo in halos.into_iter().flatten() {
        let i8 = (halo.intensity.clamp(0.0, 1.0) * 255.0).round() as u32;
        let c = halo.color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32);
        let (dx, dy) = ((halo.x * w as f32).round() as i64, (halo.y * h as f32).round() as i64);
        let mut sh = Rgba8Image::new([w, h], Rgba8::TRANSPARENT);
        par_rows(&mut sh.pixels, w, k, |y, row| {
            let sy = y as i64 - dy;
            if !(0..h as i64).contains(&sy) {
                return;
            }
            for (x, p) in row.iter_mut().enumerate() {
                let sx = x as i64 - dx;
                if (0..w as i64).contains(&sx) {
                    let a = mul255(img.pixels[sy as usize * w + sx as usize].a() as u32, i8);
                    *p = Rgba8::from_rgba_premultiplied(mul255(c[0], a) as u8, mul255(c[1], a) as u8, mul255(c[2], a) as u8, a as u8);
                }
            }
        });
        let r = (halo.blur.max(0.0) * h as f32).round() as usize;
        vfx::blur(&mut sh, r, r, k);
        match &mut under {
            Some(u) => u.pixels.iter_mut().zip(&sh.pixels).for_each(|(d, s)| *d = over(*d, *s, 255)),
            None => under = Some(sh),
        }
    }
    if let Some(mut u) = under {
        u.pixels.iter_mut().zip(&img.pixels).for_each(|(d, s)| *d = over(*d, *s, 255));
        *img = u;
    }
}

/// R18b: `fx` run on a copy of `dst`, mixed back over it at `a` (all of it at 1).
pub(crate) fn adjust(dst: &mut Rgba8Image, fx: &[FxEval], a: f32, k: usize) {
    let mut img = dst.clone();
    for f in fx {
        vfx::apply(&mut img, f, k);
    }
    if a >= 1.0 {
        *dst = img;
        return;
    }
    let w = dst.size[0];
    par_rows(&mut dst.pixels, w, k, |y, row| {
        for (x, p) in row.iter_mut().enumerate() {
            *p = vfx::lerp_px(*p, img.pixels[y * w + x], a);
        }
    });
}

/// Track `l` composited onto `dst` (inside a compositing group when `group`: the backdrop may be transparent).
fn layer_onto(dst: &mut Rgba8Image, src: &mut dyn Sources, l: &TrackPlan, bilinear: bool, k: usize, group: bool) {
    // R18b: an Adjustment Track's or Adjustment Event's FX change what is below first.
    for (fx, a) in &l.adjust {
        adjust(dst, fx, *a, k);
    }
    if l.items.is_empty() {
        return;
    }
    let [w, h] = dst.size;
    let draws: usize = l.items.iter().map(|i| events(i).len()).sum();
    let halo = l.shadow.is_some() || l.glow.is_some();
    // Fast path: draw straight into the accumulator, sampling each pixel once.
    let plain = l.fx.is_empty() && l.fade.is_none() && !halo && l.persp.is_none();
    if plain && matches!(l.mode, Composite::SourceAlpha | Composite::ThreeD) && (l.opacity >= 1.0 || draws <= 1) {
        draw_items(dst, src, l, l.opacity, bilinear, k, true);
        return;
    }
    let layer = layer_image(src, l, [w, h], bilinear, k);
    blend(dst, &layer, l.mode, l.opacity, l.compositor.as_ref(), group, k);
}

/// Track `l`'s own `w` x `h` picture, as `layer_onto` blends it: its events, its track FX on the track's own frame
/// then Track Motion (or 3D Track Motion), 2D Shadow / Glow, Fade to Color.
pub(crate) fn layer_image(src: &mut dyn Sources, l: &TrackPlan, [w, h]: [usize; 2], bilinear: bool, k: usize) -> Rgba8Image {
    let mut layer = Rgba8Image::new([w, h], Rgba8::TRANSPARENT);
    let direct = l.fx.is_empty() && l.persp.is_none();
    draw_items(&mut layer, src, l, 1.0, bilinear, k, direct);
    if !direct {
        for f in &l.fx {
            // R33 temporal: the track's own frame at other times, from the frames around this one.
            if crate::ofx::is_temporal(f.id) {
                apply_temporal(&mut layer, f, src, bilinear, k);
            } else {
                vfx::apply(&mut layer, f, k);
            }
        }
        let mut moved = Rgba8Image::new([w, h], Rgba8::TRANSPARENT);
        match l.persp {
            Some(hm) => draw_persp(&mut moved, &layer, hm, bilinear, k),
            None => draw(&mut moved, &layer, Affine::scale(1.0 / w as f64, 1.0 / h as f64).then(layer_to_out(l, w, h)), 1.0, bilinear, k),
        }
        layer = moved;
    }
    if l.shadow.is_some() || l.glow.is_some() {
        add_halos(&mut layer, [l.shadow, l.glow], k);
    }
    if let Some((c, t)) = l.fade {
        fade_to(&mut layer, c, t, k);
    }
    layer
}

/// Compose one frame `w` x `h`: opaque black, then each track bottom to top, then the Video Output FX and the Video
/// Bus Track's Fade to Color. A compositing parent's children (just below it) are composited together first, then the
/// parent over them, then the group through Parent Motion with the Parent Composite Mode.
pub fn compose(fp: &FramePlan, src: &mut dyn Sources, w: usize, h: usize, bilinear: bool, k: usize) -> Rgba8Image {
    // R33 temporal: OFX plug-ins that read other frames compose them from the frames around this one.
    with_around(fp.around.clone(), || {
        let mut acc = compose_layers(fp, src, w, h, bilinear, k);
        finish(&mut acc, fp, src, bilinear, k);
        acc
    })
}

/// `compose` up to the Video Output FX: the tracks over black (or transparency).
fn compose_layers(fp: &FramePlan, src: &mut dyn Sources, w: usize, h: usize, bilinear: bool, k: usize) -> Rgba8Image {
    let mut acc = Rgba8Image::new([w, h], if fp.alpha { Rgba8::TRANSPARENT } else { Rgba8::BLACK });
    let mut group: Option<Rgba8Image> = None;
    let blank = || Rgba8Image::new([w, h], Rgba8::TRANSPARENT);
    for l in &fp.layers {
        if l.child {
            layer_onto(group.get_or_insert_with(blank), src, l, bilinear, k, true);
            continue;
        }
        let Some((mode, motion)) = l.parent else {
            // Children whose parent does not show composite as they are.
            if let Some(g) = group.take() {
                blend(&mut acc, &g, Composite::SourceAlpha, 1.0, None, false, k);
            }
            layer_onto(&mut acc, src, l, bilinear, k, false);
            continue;
        };
        let mut g = group.take().unwrap_or_else(blank);
        // A parent with no event here leaves its children as they are (an empty mask hides nothing); an adjusting
        // parent adjusts only them.
        if !l.items.is_empty() || !l.adjust.is_empty() {
            layer_onto(&mut g, src, l, bilinear, k, true);
        }
        if whole_pixel(motion).is_some_and(|o| o == (0, 0)) {
            blend(&mut acc, &g, mode, 1.0, None, false, k);
        } else {
            let mut moved = blank();
            draw(
                &mut moved,
                &g,
                Affine::scale(1.0 / w as f64, 1.0 / h as f64).then(motion).then(Affine::scale(w as f64, h as f64)),
                1.0,
                bilinear,
                k,
            );
            blend(&mut acc, &moved, mode, 1.0, None, false, k);
        }
    }
    if let Some(g) = group {
        blend(&mut acc, &g, Composite::SourceAlpha, 1.0, None, false, k);
    }
    acc
}

/// After the tracks: the Video Output FX, then the Video Bus Track's Fade to Color. (R33 temporal: an OFX plug-in
/// that reads other frames gets the frame composed there through the output FX before it, from `src`.)
pub(crate) fn finish(acc: &mut Rgba8Image, fp: &FramePlan, src: &mut dyn Sources, bilinear: bool, k: usize) {
    if !fp.out_fx.is_empty() {
        for f in &fp.out_fx {
            if crate::ofx::is_temporal(f.id) {
                apply_temporal(acc, f, src, bilinear, k);
            } else {
                vfx::apply(acc, f, k);
            }
        }
        // The output is opaque: whatever an output FX made transparent shows black.
        for p in &mut acc.pixels {
            let [r, g, b, _] = p.to_array();
            *p = Rgba8::from_rgb(r, g, b);
        }
    }
    if let Some((c, t)) = fp.fade {
        fade_to(acc, c, t, k);
    }
}

/// Motion blur / supersampling: the weighted mean of `frames` (one size), weights in `w`.
pub fn mean(frames: &[Rgba8Image], w: &[f32]) -> Rgba8Image {
    let total: f32 = w.iter().sum::<f32>().max(1e-6);
    let q: Vec<u32> = w.iter().map(|v| (v / total * 65536.0).round() as u32).collect();
    let mut out = frames[0].clone();
    for (i, p) in out.pixels.iter_mut().enumerate() {
        let mut s = [32768u32; 4];
        for (f, &q) in frames.iter().zip(&q) {
            let c = f.pixels[i].to_array();
            (0..4).for_each(|j| s[j] += c[j] as u32 * q);
        }
        let c = s.map(|v| (v >> 16).min(255) as u8);
        *p = Rgba8::from_rgba_premultiplied(c[0], c[1], c[2], c[3]);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::plan::{self, MediaRef};
    use crate::project::{Motion, PanCrop};

    pub(crate) fn media(w: u32, h: u32) -> Arc<MediaRef> {
        Arc::new(MediaRef {
            id: "m".into(),
            path: "m.mp4".into(),
            w,
            h,
            duration: 10.0,
            fps: 30.0,
            still: false,
            has_alpha: false,
            matrix: None,
            codec: None,
            deint: "",
            proxy: None,
            grid: 0.0,
            offset: 0.0,
            stream: 0,
            flow: false,
            pre: String::new(),
            input: Vec::new(),
            wide: None,
            planes: None,
        })
    }

    /// Fake decoder: left half `l`, right half `r`, at whatever size is asked.
    struct Halves(Rgba8, Rgba8);
    impl Sources for Halves {
        fn get(&mut self, _: &SrcAt, w: u32, h: u32) -> Option<Arc<Rgba8Image>> {
            let (w, h) = (w as usize, h as usize);
            Some(Arc::new(Rgba8Image { size: [w, h], pixels: (0..w * h).map(|i| if i % w < w / 2 { self.0 } else { self.1 }).collect() }))
        }
    }

    pub(crate) fn event(m: &Arc<MediaRef>, pc: PanCrop, alpha: f32) -> EventPlan {
        EventPlan {
            src: SrcAt { m: m.clone(), sf: Some(0), generator: None, nested: None },
            place: plan::place(pc, (m.w as f64, m.h as f64), (1920.0, 1080.0), true),
            alpha,
            fx: Vec::new(),
            next: None,
            flicker: false,
            masks: Vec::new(),
        }
    }

    pub(crate) fn layer(items: Vec<Item>, mode: Composite, opacity: f32, motion: Motion) -> TrackPlan {
        TrackPlan {
            mode,
            opacity,
            motion: plan::motion(motion, (1920.0, 1080.0)),
            persp: None,
            fx: Vec::new(),
            fade: None,
            compositor: None,
            child: false,
            parent: None,
            shadow: None,
            glow: None,
            items,
            adjust: Vec::new(),
        }
    }

    /// R4a acceptance, end to end from the project: a Transition Progress envelope at 0.25 renders the dissolve 25%
    /// mixed, a transition out to nothing leaves the event at 1 - p over black, and a Fade to Color envelope at -1
    /// draws the bottom colour where the track has a picture (and only there).
    #[test]
    fn progress_fade_out_transition_and_fade_to_color() {
        use crate::project::{Clip, Envelope, EnvKind, Keyframe, Keyframes, MediaItem, MediaType, Project, Transition, Curve};
        struct ById;
        impl Sources for ById {
            fn get(&mut self, s: &SrcAt, w: u32, h: u32) -> Option<Arc<Rgba8Image>> {
                let c = if &*s.m.id == "a" { Rgba8::from_gray(200) } else { Rgba8::from_gray(100) };
                Some(Arc::new(Rgba8Image::new([w as usize, h as usize], c)))
            }
        }
        let mut p = Project::new("t");
        p.settings.frame_rate = 30.0;
        for id in ["a", "b"] {
            p.media_pool.push(MediaItem {
                id: id.into(),
                media_type: MediaType::Video,
                duration: 100.0,
                width: Some(1920),
                height: Some(1080),
                frame_rate: Some(30.0),
                ..Default::default()
            });
        }
        let mut a = Clip::from_media(&p.media_pool[0], 0.0);
        (a.duration, a.fade_out) = (6.0, 2.0);
        let mut b = Clip::from_media(&p.media_pool[1], 4.0);
        (b.duration, b.fade_in) = (6.0, 2.0);
        let key = |t, v| Keyframe { t, v, curve: Curve::Linear };
        b.transition =
            Some(Transition { plugin: "milan.tr.dissolve".into(), progress: Keyframes { keys: vec![key(0.0, 0.25)] }, ..Default::default() });
        p.timeline.video_tracks[0].clips = vec![a, b];
        let frame = |p: &Project, t: f64| {
            let vp = plan::compile(p);
            compose(&plan::frame_plan(&vp, plan::frame_at(t, vp.fps)), &mut ById, W, H, true, 1)
        };
        assert_eq!(px(&frame(&p, 5.0), W / 2, H / 2), [175, 175, 175, 255]); // 200 x 0.75 + 100 x 0.25
        // b fades out to nothing through a dissolve: half way, half of b over black.
        let c = &mut p.timeline.video_tracks[0].clips[1];
        (c.fade_out, c.transition_out) = (2.0, Some(Transition { plugin: "milan.tr.dissolve".into(), ..Default::default() }));
        assert_eq!(px(&frame(&p, 9.0), W / 2, H / 2), [50, 50, 50, 255]);
        // Fade to Color at -1 over a half-size picture: the bottom colour on the picture, black around it.
        let t = &mut p.timeline.video_tracks[0];
        (t.fade_colors, t.motion) = (
            [[255, 255, 255], [0, 128, 255]],
            Keyframes { keys: vec![Keyframe { t: 0.0, v: Motion { w: 0.5, h: 0.5, ..Default::default() }, curve: Curve::Linear }] },
        );
        t.envelopes.push(Envelope { kind: EnvKind::FadeToColor, points: Keyframes { keys: vec![key(0.0, -1.0)] } });
        let out = frame(&p, 1.0);
        assert_eq!((px(&out, W / 2, H / 2), px(&out, 2, 2)), ([0, 128, 255, 255], [0, 0, 0, 255]));
        // At +0.5, half way to the top colour (white) from a's grey 200.
        p.timeline.video_tracks[0].envelopes[0].points.keys[0].v = 0.5;
        assert_eq!(px(&frame(&p, 1.0), W / 2, H / 2), [228, 228, 228, 255]);
    }

    /// R18b acceptance: a blur Adjustment Track over two tracks gives exactly the frame a Video Output blur gives; a track
    /// above it stays sharp, its Level mixes the blur in part way, a compositing child limits it, and an Adjustment
    /// Event blurs only while it plays, at its Opacity.
    #[test]
    fn adjustment_track_blur_equals_video_output_blur() {
        use crate::plugins::{find, new_fx};
        use crate::project::{Clip, Curve, Keyframe, Keyframes, MediaItem, MediaType, Project, Track, TrackKind};
        struct ById;
        impl Sources for ById {
            fn get(&mut self, s: &SrcAt, w: u32, h: u32) -> Option<Arc<Rgba8Image>> {
                let c = match &*s.m.id {
                    "a" => Rgba8::from_gray(200),
                    "b" => Rgba8::from_rgb(30, 160, 90),
                    _ => Rgba8::from_rgb(250, 20, 20),
                };
                Some(Arc::new(Rgba8Image::new([w as usize, h as usize], c)))
            }
        }
        let info = find("milan.fx.gaussian_blur").unwrap();
        let blur = new_fx(info, info.presets.iter().find(|p| p.name == "Heavy Blur"));
        let mut p = Project::new("t");
        p.settings.frame_rate = 30.0;
        for id in ["a", "b", "c"] {
            p.media_pool.push(MediaItem {
                id: id.into(),
                media_type: MediaType::Video,
                duration: 100.0,
                width: Some(1920),
                height: Some(1080),
                frame_rate: Some(30.0),
                ..Default::default()
            });
        }
        let half = Keyframes { keys: vec![Keyframe { t: 0.0, v: Motion { w: 0.5, h: 0.5, ..Default::default() }, curve: Curve::Linear }] };
        p.timeline.add_video_track();
        let clip = |p: &Project, k: usize| Clip { duration: 10.0, ..Clip::from_media(&p.media_pool[k], 0.0) };
        (p.timeline.video_tracks[0].clips, p.timeline.video_tracks[0].motion) = (vec![clip(&p, 1)], half.clone());
        // The grey one small at the upper left, so its own left edge (x 14) is a sharp edge away from the green one.
        let corner = Keyframes {
            keys: vec![Keyframe { t: 0.0, v: Motion { w: 0.25, h: 0.25, x: -0.3, y: -0.3, ..Default::default() }, curve: Curve::Linear }],
        };
        (p.timeline.video_tracks[1].clips, p.timeline.video_tracks[1].motion) = (vec![clip(&p, 0)], corner);
        let frame = |p: &Project, t: f64| {
            let vp = plan::compile(p);
            compose(&plan::frame_plan(&vp, plan::frame_at(t, vp.fps)), &mut ById, W, H, true, 1).pixels
        };
        let plain = frame(&p, 1.0);
        let mut out = p.clone();
        out.timeline.master.video_fx = vec![blur.clone()];
        let adj = Track { adjustment: true, fx: vec![blur.clone()], ..Track::new("Adjustment Track 1", TrackKind::Video) };
        let mut a = p.clone();
        a.timeline.video_tracks.insert(0, adj.clone());
        let blurred = frame(&out, 1.0);
        assert!(blurred != plain);
        assert!(frame(&a, 1.0) == blurred, "the adjustment track blurs what is below as the Video Output FX do");
        // A track above it is drawn after (sharp): a small red square in the middle stays pure red.
        let mut above = a.clone();
        above.timeline.video_tracks.insert(0, Track { clips: vec![clip(&above, 2)], motion: half.clone(), ..Track::new("Top", TrackKind::Video) });
        assert_eq!(px(&Rgba8Image { size: [W, H], pixels: frame(&above, 1.0) }, W / 2, H / 2), [250, 20, 20, 255]);
        // Level 50 %: half way between the sharp and the blurred frame.
        a.timeline.video_tracks[0].volume = 0.5;
        let mixed = frame(&a, 1.0);
        assert!(
            mixed
                .iter()
                .zip(&plain)
                .zip(&blurred)
                .all(|((m, s), b)| (0..4).all(|i| (m[i] as i32 - ((s[i] as f32 + b[i] as f32) * 0.5).round() as i32).abs() <= 1))
        );
        // Only its compositing children: with the green track its child, the grey one below stays sharp.
        a.timeline.video_tracks[0].volume = 1.0;
        a.timeline.video_tracks[1].child = true;
        let kids = frame(&a, 1.0);
        let edge = 20 * W + 13;
        assert!(blurred[edge] != plain[edge] && kids[edge] == plain[edge], "the bottom track's edge is not blurred");
        assert!(kids[H / 2 * W + W / 4] != plain[H / 2 * W + W / 4], "the child's edge is");
        // An Adjustment Event: 2 s from 4 s on an empty top track; nothing before it, the blur at 5 s, half at Opacity 50 %.
        let mut e = p.clone();
        let mut ev = Clip { adjustment: true, fx: vec![blur.clone()], ..Clip::new("Adjustment Event", 4.0, 2.0) };
        e.timeline.video_tracks.insert(0, Track { clips: vec![ev.clone()], ..Track::new("V", TrackKind::Video) });
        assert!(frame(&e, 3.0) == frame(&p, 3.0) && frame(&e, 5.0) == frame(&out, 5.0));
        ev.set_opacity(0.5);
        e.timeline.video_tracks[0].clips = vec![ev];
        let half_blur = frame(&e, 5.0);
        assert!(
            half_blur
                .iter()
                .zip(&plain)
                .zip(&blurred)
                .all(|((m, s), b)| (0..4).all(|i| (m[i] as i32 - ((s[i] as f32 + b[i] as f32) * 0.5).round() as i32).abs() <= 1))
        );
    }

    const W: usize = 192;
    const H: usize = 108;

    fn px(img: &Rgba8Image, x: usize, y: usize) -> [u8; 4] {
        img.pixels[y * img.size[0] + x].to_array()
    }

    #[test]
    fn mul255_rounds_exactly() {
        for a in 0..=255 {
            for b in 0..=255 {
                assert_eq!(mul255(a, b), (a * b + 127) / 255, "{a} {b}");
            }
        }
    }

    #[test]
    fn modes_match_f64_reference() {
        use Composite::*;
        let reference = |mode: Composite, d: f64, s: f64| match mode {
            SourceAlpha => s,
            Add => (d + s).min(1.0),
            Subtract => (d - s).max(0.0),
            Multiply => d * s,
            Screen => d + s - d * s,
            Overlay if d < 0.5 => 2.0 * s * d,
            Overlay => 1.0 - 2.0 * (1.0 - s) * (1.0 - d),
            Darken => d.min(s),
            Lighten => d.max(s),
            Difference => (d - s).abs(),
            _ => unreachable!(),
        };
        for mode in [SourceAlpha, Add, Subtract, Multiply, Screen, Overlay, Darken, Lighten, Difference] {
            for d in (0..=255).step_by(5) {
                for s in (0..=255).step_by(3) {
                    let mut acc = Rgba8Image::new([1, 1], Rgba8::from_gray(d as u8));
                    let layer = Rgba8Image::new([1, 1], Rgba8::from_gray(s as u8));
                    blend(&mut acc, &layer, mode, 1.0, None, false, 1);
                    let want = (reference(mode, d as f64 / 255.0, s as f64 / 255.0) * 255.0).round() as i32;
                    let got = acc.pixels[0].r() as i32;
                    assert!((got - want).abs() <= 1, "{mode:?} d={d} s={s}: {got} vs {want}");
                }
            }
        }
        // Source alpha with a half-transparent source.
        let mut acc = Rgba8Image::new([1, 1], Rgba8::from_gray(200));
        blend(&mut acc, &Rgba8Image::new([1, 1], Rgba8::from_rgba_premultiplied(50, 50, 50, 128)), SourceAlpha, 1.0, None, false, 1);
        assert!((acc.pixels[0].r() as f64 - (50.0 + 200.0 * 127.0 / 255.0)).abs() <= 1.0);
    }

    /// One pixel of `s` blended onto `d` (both opaque) with `mode`.
    fn one(mode: Composite, d: [u8; 3], s: [u8; 3]) -> [u8; 4] {
        let mut acc = Rgba8Image::new([1, 1], Rgba8::from_rgb(d[0], d[1], d[2]));
        blend(&mut acc, &Rgba8Image::new([1, 1], Rgba8::from_rgb(s[0], s[1], s[2])), mode, 1.0, None, false, 1);
        acc.pixels[0].to_array()
    }

    /// R7 acceptance: each new blend mode matches a hand-computed pixel (backdrop 0.6, source 0.4 / 0.8, per W3C).
    #[test]
    fn new_modes_match_hand_computed_pixels() {
        use Composite::*;
        let (d, lo, hi) = ([153; 3], [102; 3], [204; 3]); // 0.6, 0.4, 0.8
        let g = |v: f64| (v * 255.0).round() as u8;
        let cases = [
            (HardLight, lo, g(2.0 * 0.6 * 0.4)),                   // 0.48
            (HardLight, hi, g(1.0 - 2.0 * 0.4 * 0.2)),             // 0.84
            (Dodge, lo, g(0.6 / 0.6)),                             // 1.0
            (Burn, hi, g(1.0 - 0.4 / 0.8)),                        // 0.5
            (DifferenceSquared, lo, g(0.2 * 0.2)),                 // 0.04
            (SoftLight, lo, g(0.6 - 0.2 * 0.6 * 0.4)),             // 0.552
            (SoftLight, hi, g(0.6 + 0.6 * (0.6f64.sqrt() - 0.6))), // D(0.6) = sqrt(0.6)
            (Exclusion, lo, g(0.6 + 0.4 - 2.0 * 0.24)),            // 0.52
            (HardMix, lo, 255),                                    // 0.6 + 0.4 >= 1
            (HardMix, [50; 3], 0),
            (ThreeD, lo, 102), // Source Alpha
            (Cut, lo, 0),      // an opaque source cuts it all out
        ];
        for (mode, s, want) in cases {
            let got = one(mode, d, s);
            assert!(got[..3].iter().all(|&c| c.abs_diff(want) <= 1) && got[3] == 255, "{mode:?} over {s:?}: {got:?} vs {want}");
        }
        // Non-separable (W3C): Luminosity gives the backdrop the source's luminosity, Color its hue and saturation.
        let (red, grey) = ([200, 50, 50], [128, 128, 128]);
        let lum = |c: [u8; 4]| 0.3 * c[0] as f64 + 0.59 * c[1] as f64 + 0.11 * c[2] as f64;
        let l = one(Luminosity, red, grey);
        assert!((lum(l) - 128.0).abs() <= 1.5 && l[0] > l[1], "{l:?}");
        let c = one(Color, grey, red);
        assert!((lum(c) - 128.0).abs() <= 1.5 && c[0] > c[1] && c[1] == c[2], "{c:?}");
        // Saturation of a grey source: the backdrop's luminosity (60 + 29.5 + 5.5 = 95), no colour.
        let s = one(Saturation, red, grey);
        assert!(s[..3].iter().all(|&v| v.abs_diff(95) <= 1) && s[0] == s[2], "{s:?}");
        let h = one(Hue, [200, 100, 100], [40, 40, 200]);
        assert!(h[2] > h[0] && (lum(h) - lum([200, 100, 100, 0])).abs() <= 1.5, "{h:?}");
        // Cut over a transparent backdrop (inside a compositing group) takes the source's alpha out.
        let mut half = Rgba8Image::new([1, 1], Rgba8::from_rgba_premultiplied(100, 100, 100, 200));
        blend(&mut half, &Rgba8Image::new([1, 1], Rgba8::from_rgba_premultiplied(0, 0, 0, 128)), Cut, 1.0, None, true, 1);
        assert_eq!(half.pixels[0].a(), 100); // 200 x (1 - 128 / 255)
        // A transparent backdrop (a group) gets the source as it is for every separable mode where nothing is below.
        let mut empty = Rgba8Image::new([1, 1], Rgba8::TRANSPARENT);
        blend(&mut empty, &Rgba8Image::new([1, 1], Rgba8::from_rgb(10, 20, 30)), Multiply, 1.0, None, false, 1);
        assert_eq!(empty.pixels[0].to_array(), [10, 20, 30, 255]);
    }

    /// R7: parent/child compositing. A white-and-black parent in Multiply (Mask) over its child lets the child through
    /// where it is white; where it is black the tracks below show. The Parent Composite Mode then applies to the group.
    #[test]
    fn compositing_parent_masks_its_child() {
        struct ById;
        impl Sources for ById {
            fn get(&mut self, s: &SrcAt, w: u32, h: u32) -> Option<Arc<Rgba8Image>> {
                let (w, h) = (w as usize, h as usize);
                let px = |i: usize| match &*s.m.id {
                    "bg" => Rgba8::from_rgb(0, 0, 200),
                    "child" => Rgba8::from_rgb(200, 0, 0),
                    // The mask: white left half, black right half.
                    _ => {
                        if i % w < w / 2 {
                            Rgba8::WHITE
                        } else {
                            Rgba8::BLACK
                        }
                    }
                };
                Some(Arc::new(Rgba8Image { size: [w, h], pixels: (0..w * h).map(px).collect() }))
            }
        }
        let track = |id: &str| {
            let mm = Arc::new(MediaRef { id: id.into(), ..(*media(1920, 1080)).clone() });
            layer(vec![Item::Event(event(&mm, PanCrop::default(), 1.0))], Composite::SourceAlpha, 1.0, Motion::default())
        };
        let bg = track("bg");
        let mut child = track("child");
        child.child = true;
        let mut parent = track("mask");
        (parent.mode, parent.parent) = (Composite::Multiply, Some((Composite::SourceAlpha, Affine::scale(1.0, 1.0))));
        let fp = FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![bg, child, parent] };
        let out = compose(&fp, &mut ById, W, H, true, 1);
        assert_eq!((px(&out, 10, 50), px(&out, W - 10, 50)), ([200, 0, 0, 255], [0, 0, 200, 255]));
        // Parent Composite Mode Add: the masked child adds onto the background.
        let mut fp = fp;
        let mask_items = std::mem::take(&mut fp.layers[2].items);
        let out = compose(&fp, &mut ById, W, H, true, 1);
        assert_eq!(px(&out, W - 10, 50), [200, 0, 0, 255], "a parent without an event here masks nothing");
        fp.layers[2].items = mask_items;
        fp.layers[2].parent = Some((Composite::Add, Affine::scale(1.0, 1.0)));
        let out = compose(&fp, &mut ById, W, H, true, 1);
        assert_eq!((px(&out, 10, 50), px(&out, W - 10, 50)), ([200, 0, 200, 255], [0, 0, 200, 255]));
        // Parent Motion moves the whole group: at half size in the middle, the edges show the background alone.
        fp.layers[2].parent = Some((Composite::SourceAlpha, plan::motion(Motion { w: 0.5, h: 0.5, ..Default::default() }, (1920.0, 1080.0))));
        let out = compose(&fp, &mut ById, W, H, true, 1);
        assert_eq!((px(&out, 2, 2), px(&out, W / 2 - 10, H / 2)), ([0, 0, 200, 255], [200, 0, 0, 255]));
    }

    /// R7: a 2D Shadow is the picture's shape, offset and coloured, under it; a mask on the event cuts the picture.
    #[test]
    fn shadow_and_mask() {
        let m = media(1920, 1080);
        let mut l = layer(
            vec![Item::Event(event(&m, PanCrop::default(), 1.0))],
            Composite::SourceAlpha,
            1.0,
            Motion { w: 0.5, h: 0.5, ..Default::default() },
        );
        l.shadow = Some(Halo { x: 0.3, y: 0.0, blur: 0.0, intensity: 1.0, color: [0.0, 1.0, 0.0] });
        let fp = FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![l] };
        let out = compose(&fp, &mut Halves(Rgba8::RED, Rgba8::RED), W, H, true, 1);
        // The picture spans x 48..144; its shadow 30% of 192 (58 px) to the right: green from 144 to 202.
        assert_eq!((px(&out, 100, 54), px(&out, 160, 54), px(&out, 20, 54)), ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 0, 255]));
        let mut e = event(&m, PanCrop::default(), 1.0);
        e.masks = vec![raster::MaskPlan {
            path: vec![
                [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                [0.5, 0.0, 0.0, 0.0, 0.0, 0.0],
                [0.5, 1.0, 0.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
            ],
            negative: false,
            opacity: 1.0,
            feather: 0.0,
            feather_type: Default::default(),
        }];
        let fp = FramePlan {
            alpha: false,
            fade: None,
            samples: Vec::new(),
            around: None,
            out_fx: Vec::new(),
            layers: vec![layer(vec![Item::Event(e)], Composite::SourceAlpha, 1.0, Motion::default())],
        };
        let out = compose(&fp, &mut Halves(Rgba8::WHITE, Rgba8::WHITE), W, H, true, 1);
        assert_eq!((px(&out, 20, 54), px(&out, W - 20, 54)), ([255, 255, 255, 255], [0, 0, 0, 255]));
    }

    /// R7: 3D Source Alpha with no depth or turn is the 2D motion; turned 60° about Y the picture narrows.
    #[test]
    fn three_d_motion() {
        let size = (1920.0, 1080.0);
        assert!(plan::motion3d(Motion::default(), size).is_none());
        let h = plan::motion3d(Motion { ry: 60.0, ..Default::default() }, size).unwrap();
        let at = |u: f64, v: f64| {
            let z = h[6] * u + h[7] * v + h[8];
            ((h[0] * u + h[1] * v + h[2]) / z, (h[3] * u + h[4] * v + h[5]) / z)
        };
        let ((x0, _), (x1, _), (cx, cy)) = (at(0.0, 0.5), at(1.0, 0.5), at(0.5, 0.5));
        // Half as wide seen edge-on at 60° (cos 60°), the near side larger than the far one in perspective.
        assert!((cx - 0.5).abs() < 1e-9 && (cy - 0.5).abs() < 1e-9 && x1 - x0 < 0.75 && x1 - x0 > 0.4, "{x0} {x1}");
        assert!((x1 - 0.5) > (0.5 - x0), "the side turned towards the camera is larger: {x0} {x1}");
        // A small depth matches the 2D motion's centre; through the compositor the turned track is narrower.
        let m = media(1920, 1080);
        let mut l = layer(vec![Item::Event(event(&m, PanCrop::default(), 1.0))], Composite::ThreeD, 1.0, Motion::default());
        l.persp = Some(h);
        let out = compose(
            &FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![l] },
            &mut Halves(Rgba8::RED, Rgba8::RED),
            W,
            H,
            true,
            1,
        );
        assert_eq!((px(&out, W / 2, H / 2), px(&out, 5, H / 2)), ([255, 0, 0, 255], [0, 0, 0, 255]));
    }

    /// R7: the Video Bus Track's motion blur is the weighted mean of its sub-frames.
    #[test]
    fn mean_of_sub_frames() {
        let a = Rgba8Image::new([2, 1], Rgba8::from_gray(0));
        let b = Rgba8Image::new([2, 1], Rgba8::from_gray(200));
        assert_eq!(mean(&[a.clone(), b.clone()], &[1.0, 1.0]).pixels[0].r(), 100);
        assert_eq!(mean(&[a, b], &[3.0, 1.0]).pixels[0].r(), 50);
    }

    #[test]
    fn fast_path_equals_general_path() {
        let m = media(1920, 1080);
        let fp = |mode| FramePlan {
            alpha: false,
            fade: None,
            samples: Vec::new(),
            around: None,
            out_fx: Vec::new(),
            layers: vec![layer(vec![Item::Event(event(&m, PanCrop::default(), 0.8))], mode, 0.5, Motion::default())],
        };
        let fast = compose(&fp(Composite::SourceAlpha), &mut Halves(Rgba8::RED, Rgba8::BLUE), W, H, true, 1);
        // Normal through the scratch layer: blending a layer with the general formula at opacity 0.5.
        let mut general = Rgba8Image::new([W, H], Rgba8::BLACK);
        let mut scratch = Rgba8Image::new([W, H], Rgba8::TRANSPARENT);
        draw_items(&mut scratch, &mut Halves(Rgba8::RED, Rgba8::BLUE), &fp(Composite::SourceAlpha).layers[0], 1.0, true, 1, true);
        blend(&mut general, &scratch, Composite::SourceAlpha, 0.5, None, false, 1);
        for (a, b) in fast.pixels.iter().zip(&general.pixels) {
            for (x, y) in a.to_array().into_iter().zip(b.to_array()) {
                assert!(x.abs_diff(y) <= 1, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn stripes_equal_single_thread_bit_for_bit() {
        let src = Rgba8Image {
            size: [97, 61],
            pixels: (0..97 * 61).map(|i| Rgba8::from_rgba_premultiplied((i * 7) as u8 % 200, (i * 13) as u8 % 200, i as u8 % 200, 200)).collect(),
        };
        let m = Affine::scale(3.3, 4.1).then(Affine::rotate(17.0)).then(Affine::translate(60.0, 10.0));
        let mut one = Rgba8Image::new([400, 300], Rgba8::from_gray(30));
        let mut many = one.clone();
        draw(&mut one, &src, m, 0.7, true, 1);
        draw(&mut many, &src, m, 0.7, true, 5);
        assert!(one.pixels == many.pixels);
        let (mut acc1, mut acc5) = (Rgba8Image::new([400, 300], Rgba8::from_gray(90)), Rgba8Image::new([400, 300], Rgba8::from_gray(90)));
        blend(&mut acc1, &one, Composite::Overlay, 0.6, None, false, 1);
        blend(&mut acc5, &one, Composite::Overlay, 0.6, None, false, 5);
        assert!(acc1.pixels == acc5.pixels);
    }

    #[test]
    fn whole_pixel_fast_path() {
        assert_eq!(whole_pixel(Affine::translate(3.0, -2.0)), Some((3, -2)));
        assert_eq!(whole_pixel(Affine::scale(1.0 / 960.0, 1.0 / 540.0).then(Affine::scale(960.0, 540.0))), Some((0, 0)));
        assert_eq!(whole_pixel(Affine::translate(3.5, 0.0)), None);
        assert_eq!(whole_pixel(Affine::scale(1.01, 1.0)), None);
        assert_eq!(whole_pixel(Affine::rotate(90.0)), None);
        let src = Rgba8Image {
            size: [37, 23],
            pixels: (0..37 * 23).map(|i| Rgba8::from_rgba_premultiplied((i * 7) as u8 % 200, i as u8 % 200, 9, 200)).collect(),
        };
        let bg = Rgba8::from_gray(30);
        // Hanging off the top-left and bottom-right edges both ways.
        for (ox, oy) in [(-5i64, 7i64), (20, -10)] {
            let mut out = Rgba8Image::new([40, 30], bg);
            draw(&mut out, &src, Affine::translate(ox as f64, oy as f64), 0.7, true, 3);
            for y in 0..30i64 {
                for x in 0..40i64 {
                    let (sx, sy) = (x - ox, y - oy);
                    let inside = (0..37).contains(&sx) && (0..23).contains(&sy);
                    let want = if inside { over(bg, src.pixels[(sy * 37 + sx) as usize], (0.7f32 * 255.0).round() as u32) } else { bg };
                    assert_eq!(out.pixels[(y * 40 + x) as usize], want, "{ox},{oy} at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn pillarbox_bars_are_transparent_and_the_right_width() {
        // A 4:3 source in a 16:9 frame: 1440 of 1920 wide, so 240 px bars (24 of 192 here).
        let m = media(640, 480);
        let l = layer(vec![Item::Event(event(&m, PanCrop::default(), 1.0))], Composite::SourceAlpha, 1.0, Motion::default());
        let mut scratch = Rgba8Image::new([W, H], Rgba8::TRANSPARENT);
        draw_items(&mut scratch, &mut Halves(Rgba8::RED, Rgba8::RED), &l, 1.0, true, 1, true);
        for y in [0, H / 2, H - 1] {
            assert_eq!(px(&scratch, 23, y)[3], 0);
            assert_eq!(px(&scratch, 24, y), [255, 0, 0, 255]);
            assert_eq!(px(&scratch, W - 25, y), [255, 0, 0, 255]);
            assert_eq!(px(&scratch, W - 24, y)[3], 0);
        }
    }

    /// R3b: Maintain Aspect Ratio off stretches the 4:3 picture over the whole 16:9 frame (no bars).
    #[test]
    fn stretched_events_fill_the_frame() {
        let m = media(640, 480);
        let mut e = event(&m, PanCrop::default(), 1.0);
        e.place = plan::place(PanCrop::default(), (640.0, 480.0), (1920.0, 1080.0), false);
        let l = layer(vec![Item::Event(e)], Composite::SourceAlpha, 1.0, Motion::default());
        let mut scratch = Rgba8Image::new([W, H], Rgba8::TRANSPARENT);
        draw_items(&mut scratch, &mut Halves(Rgba8::RED, Rgba8::BLUE), &l, 1.0, true, 1, true);
        assert_eq!((px(&scratch, 0, 0), px(&scratch, W - 1, H - 1)), ([255, 0, 0, 255], [0, 0, 255, 255]));
        assert_eq!(px(&scratch, W / 2 - 2, H / 2), [255, 0, 0, 255], "the source's middle lands in the frame's middle");
    }

    /// R3b: resampling mixes two frames by weight; Reduce Interlace Flicker is a vertical 1-2-1 blur.
    #[test]
    fn frame_blend_and_flicker_filter() {
        let mut a = Rgba8Image::new([2, 1], Rgba8::from_gray(0));
        blend_frames(&mut a, &Rgba8Image::new([2, 1], Rgba8::from_gray(200)), 0.25, 1);
        assert_eq!(a.pixels[0].to_array(), [50, 50, 50, 255]);
        // Alternating white and black lines (interlace twitter) become steady grey inside; edge rows repeat.
        let mut img = Rgba8Image { size: [1, 4], pixels: [255, 0, 255, 0].map(Rgba8::from_gray).to_vec() };
        reduce_flicker(&mut img, 1);
        let rows: Vec<u8> = img.pixels.iter().map(|p| p.r()).collect();
        assert_eq!(rows, [191, 128, 128, 64]);
        // Through compose: the event's next frame at weight 0.5, from a source that answers per frame.
        struct PerFrame;
        impl Sources for PerFrame {
            fn get(&mut self, s: &SrcAt, w: u32, h: u32) -> Option<Arc<Rgba8Image>> {
                Some(Arc::new(Rgba8Image::new([w as usize, h as usize], Rgba8::from_gray(if s.sf == Some(0) { 100 } else { 200 }))))
            }
        }
        let m = media(1920, 1080);
        let mut e = event(&m, PanCrop::default(), 1.0);
        e.next = Some((1, 0.5));
        let out = compose(
            &FramePlan {
                alpha: false,
                fade: None,
                samples: Vec::new(),
                around: None,
                out_fx: Vec::new(),
                layers: vec![layer(vec![Item::Event(e)], Composite::SourceAlpha, 1.0, Motion::default())],
            },
            &mut PerFrame,
            W,
            H,
            true,
            1,
        );
        assert_eq!(px(&out, W / 2, H / 2), [150, 150, 150, 255]);
    }

    #[test]
    fn two_layers_at_half_level() {
        let m = media(1920, 1080);
        let l = |c: Rgba8| (layer(vec![Item::Event(event(&m, PanCrop::default(), 1.0))], Composite::SourceAlpha, 0.5, Motion::default()), c);
        let (bottom, top) = (l(Rgba8::from_gray(200)), l(Rgba8::from_gray(100)));
        let mut acc = Rgba8Image::new([W, H], Rgba8::BLACK);
        for (layer, c) in [bottom, top] {
            let fp = FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![layer] };
            let mut s = Halves(c, c);
            for l in &fp.layers {
                draw_items(&mut acc, &mut s, l, l.opacity, true, 1, true);
            }
        }
        // 0.5 * 100 + 0.5 * (0.5 * 200) = 100
        let v = px(&acc, W / 2, H / 2)[0] as i32;
        assert!((v - 100).abs() <= 1, "{v}");
    }

    #[test]
    fn pan_crop_zoom_and_flip() {
        let m = media(1920, 1080);
        let zoom = PanCrop { w: 0.5, h: 0.5, ..Default::default() };
        // 2x zoom on the centre: the left/right boundary stays in the middle, the source's x = 0.25 maps to the left edge.
        let p = event(&m, zoom, 1.0).place;
        let (x, y) = p.apply(0.25, 0.25);
        assert!(x.abs() < 1e-9 && y.abs() < 1e-9);
        let (x, _) = p.apply(0.75, 0.5);
        assert!((x - 1.0).abs() < 1e-9);
        let flip = PanCrop { w: -1.0, ..Default::default() };
        let fp = FramePlan {
            alpha: false,
            fade: None,
            samples: Vec::new(),
            around: None,
            out_fx: Vec::new(),
            layers: vec![layer(vec![Item::Event(event(&m, flip, 1.0))], Composite::SourceAlpha, 1.0, Motion::default())],
        };
        let out = compose(&fp, &mut Halves(Rgba8::RED, Rgba8::BLUE), W, H, true, 1);
        assert_eq!(px(&out, 5, 50), [0, 0, 255, 255]); // the source's right half is now on the left
        assert_eq!(px(&out, W - 5, 50), [255, 0, 0, 255]);
    }

    #[test]
    fn motion_and_rotation() {
        let mo = plan::motion(Motion { x: 0.25, y: 0.0, w: 0.5, h: 0.5, rot: 0.0, ..Default::default() }, (1920.0, 1080.0));
        let (cx, cy) = mo.apply(0.5, 0.5);
        assert!((cx - 0.75).abs() < 1e-9 && (cy - 0.5).abs() < 1e-9);
        let (x, y) = Affine::rotate(90.0).apply(1.0, 0.0);
        assert!(x.abs() < 1e-12 && (y - 1.0).abs() < 1e-12);
        let a = Affine::scale(2.0, 3.0).then(Affine::rotate(30.0)).then(Affine::translate(5.0, -1.0));
        let (x, y) = a.inverse().unwrap().apply(a.apply(0.3, 0.7).0, a.apply(0.3, 0.7).1);
        assert!((x - 0.3).abs() < 1e-12 && (y - 0.7).abs() < 1e-12);
    }

    #[test]
    fn decode_size_follows_the_size_on_screen() {
        let m = media(1920, 1080);
        let e = event(&m, PanCrop::default(), 1.0);
        let to = |w: usize| Affine::scale(w as f64, (w * 9 / 16) as f64);
        assert_eq!(decode_size(&e, to(960)), (960, 540));
        assert_eq!(decode_size(&e, to(1000)), (1920, 1080));
        assert_eq!(decode_size(&e, to(200)), (240, 136));
        let z = event(&m, PanCrop { w: 0.5, h: 0.5, ..Default::default() }, 1.0);
        assert_eq!(decode_size(&z, to(960)), (1920, 1080)); // 2x zoom needs the full source
    }

    /// A push on a picture-in-picture track stays inside the PiP, and adding a track FX does not change that.
    #[test]
    fn transitions_run_before_track_motion() {
        use crate::plugins::{find, preset_eval};
        let m = media(1920, 1080);
        let push = preset_eval(find("milan.tr.push").unwrap(), None);
        let pip = Motion { w: 0.5, h: 0.5, ..Default::default() };
        let mix = || Item::Mix {
            a: Some(event(&m, PanCrop::default(), 1.0)),
            b: Some(event(&m, PanCrop::default(), 1.0)),
            p: 0.5,
            kind: Some(push.clone()),
        };
        let fast = compose(
            &FramePlan {
                alpha: false,
                fade: None,
                samples: Vec::new(),
                around: None,
                out_fx: Vec::new(),
                layers: vec![layer(vec![mix()], Composite::SourceAlpha, 1.0, pip)],
            },
            &mut Halves(Rgba8::RED, Rgba8::BLUE),
            W,
            H,
            true,
            1,
        );
        for y in 0..H {
            for x in 0..W {
                let inside = (W / 4..3 * W / 4).contains(&x) && (H / 4..3 * H / 4).contains(&y);
                assert!(inside || px(&fast, x, y) == [0, 0, 0, 255], "{x},{y}: {:?}", px(&fast, x, y));
            }
        }
        assert_ne!(px(&fast, W / 2, H / 2), [0, 0, 0, 255]);
        let mut l = layer(vec![mix()], Composite::SourceAlpha, 1.0, pip);
        l.fx = vec![preset_eval(find("milan.fx.brightness_contrast").unwrap(), None)]; // identity
        let with_fx = compose(
            &FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![l] },
            &mut Halves(Rgba8::RED, Rgba8::BLUE),
            W,
            H,
            true,
            1,
        );
        for (a, b) in fast.pixels.iter().zip(&with_fx.pixels) {
            assert!(a.to_array().into_iter().zip(b.to_array()).all(|(x, y)| x.abs_diff(y) <= 1), "{a:?} {b:?}");
        }
    }

    #[test]
    fn event_track_and_output_fx() {
        use crate::plugins::{find, preset_eval};
        let m = media(1920, 1080);
        let inv = preset_eval(find("milan.fx.invert").unwrap(), None);
        let mut e = event(&m, PanCrop::default(), 1.0);
        e.fx = vec![inv.clone()];
        let fp = FramePlan {
            alpha: false,
            fade: None,
            samples: Vec::new(),
            around: None,
            out_fx: Vec::new(),
            layers: vec![layer(vec![Item::Event(e)], Composite::SourceAlpha, 1.0, Motion::default())],
        };
        let out = compose(&fp, &mut Halves(Rgba8::RED, Rgba8::BLUE), W, H, true, 1);
        assert_eq!((px(&out, 5, 50), px(&out, W - 5, 50)), ([0, 255, 255, 255], [255, 255, 0, 255]));
        // The same effect as a track FX, through the scratch layer.
        let mut l = layer(vec![Item::Event(event(&m, PanCrop::default(), 1.0))], Composite::SourceAlpha, 1.0, Motion::default());
        l.fx = vec![inv.clone()];
        let track = compose(
            &FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![l] },
            &mut Halves(Rgba8::RED, Rgba8::BLUE),
            W,
            H,
            true,
            1,
        );
        assert!(track.pixels == out.pixels);
        // Video Output FX run on the finished frame, black background included.
        let white = compose(
            &FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: vec![inv], layers: Vec::new() },
            &mut Halves(Rgba8::RED, Rgba8::BLUE),
            W,
            H,
            true,
            1,
        );
        assert!(white.pixels.iter().all(|p| *p == Rgba8::WHITE));
    }

    /// R33 temporal: an OFX plug-in's input at another time is composed from the pictures the sources give at the
    /// quality asked for: kept apart per quality (`Sources::variant`), so after a switch from Good to Best (both
    /// bilinear, at one size) the neighbours are Best's pictures, as the render's are, not Good's kept from before.
    #[test]
    fn temporal_inputs_are_kept_apart_per_quality() {
        use crate::plugins::Val;
        /// A picture of one colour per quality.
        struct AtQuality(u64);
        impl Sources for AtQuality {
            fn get(&mut self, _: &SrcAt, w: u32, h: u32) -> Option<Arc<Rgba8Image>> {
                Some(Arc::new(Rgba8Image::new([w as usize, h as usize], Rgba8::from_gray(self.0 as u8 * 40))))
            }
            fn variant(&self) -> u64 {
                self.0
            }
        }
        let m = Arc::new(MediaRef { id: "temporal-quality".into(), ..(*media(8, 8)).clone() });
        let mut e = event(&m, PanCrop::default(), 1.0);
        e.fx = vec![FxEval { id: "ofx.test.previous", vals: vec![("ofx.inst", Val::T("quality-inst".into()))] }];
        let l = layer(vec![Item::Event(e)], Composite::SourceAlpha, 1.0, Motion::default());
        let fp = FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![l] };
        let around = Arc::new(crate::plan::Around { n: 5, frames: vec![(4, fp)] });
        let previous = |q: u64| {
            with_around(Some(around.clone()), || temporal_input(&mut AtQuality(q), "quality-inst", -1.0, [8, 8], true, 1, false))
                .expect("frame 4's input")
                .pixels[0]
        };
        assert_eq!(previous(2), Rgba8::from_gray(80));
        assert_eq!(previous(3), Rgba8::from_gray(120), "Best's picture, not Good's");
        assert_eq!(previous(2), Rgba8::from_gray(80));
    }
}
