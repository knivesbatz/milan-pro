//! GPU upload: decoded pictures as planar YUV. A source the GPU compositor draws at its own size, from an 8-bit 4:2:0
//! or 4:2:2 picture, comes out of its decoder as the decoder's planes (`yuv420p`, `yuv422p`: 1.5 or 2 bytes a pixel
//! instead of 4), is uploaded as they are and becomes RGBA in WGSL (`gpu/yuv.wgsl`). Everywhere else the decoders give
//! RGBA as before.
//!
//! The conversion is the one the RGBA decoders get from FFmpeg, bit for bit: an even-sized 8-bit 4:2:0 or 4:2:2
//! picture converted to RGBA at its own size goes through swscale's unscaled `yuv2rgb` converter (its x86 SIMD form),
//! which takes each chroma sample for its 2x2 (4:2:0) or 2x1 (4:2:2) pixels as it is and works in 16-bit fixed point:
//! `pmulhw` (`(a * b) >> 16`, rounded down) of `Y << 3` less the offset and of `U << 3`, `V << 3` less 1024 by the
//! matrix's coefficients in 2.13, summed and clamped. `Yuv::coefficients` makes those coefficients as
//! `ff_yuv2rgb_c_init_tables` does, from swscale's own tables (`ff_yuv2rgb_coeffs`) for the matrix the RGBA decoder is
//! told (`in_color_matrix`) and the picture's range. Scaled pictures, odd sizes, other depths and layouts take
//! swscale's filtered paths (chroma interpolated, other rounding), which planes cannot reproduce within the parity
//! tolerance: those stay RGBA (`MediaRef::planes`), for renders and at Good and Best.
//!
//! The preview's Draft and Preview pictures (scaled, or read from a proxy) need not be exact: there the decoder scales
//! the planes with the quality's scaler into 4:2:2 at the picture's size (`Yuv::preview`, `MediaRef::preview_planes_at`,
//! 2 bytes a pixel), which `gpu/yuv.wgsl` converts as above. swscale's scaled RGBA conversion keeps its intermediate
//! samples at 15 bits where the planes are rounded to 8, so the picture is within 6 in 255 of the RGBA decoder's (mean
//! under 1 in 255: `preview_planes_stay_close_to_rgba_decoding`). Those frames never reach a render (`Worker::for_render`
//! leaves `DecoderPool::scaled` off) and are cached apart from RGBA ones (`worker::src_key`).
//!
//! A frame decoded as planes that a CPU step needs (an FX without a GPU port, a mask, the CPU compositor after a
//! switch, a disk-cache write) is converted once, by `YuvImage::to_rgba` (the same maths), and kept with its planes.
use crate::{Rgba8, Rgba8Image};
use std::sync::{Arc, OnceLock};

/// Chroma subsampling of the planes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sub {
    /// 4:2:0: chroma at half the width and half the height (`yuv420p`).
    S420,
    /// 4:2:2: chroma at half the width (`yuv422p`).
    S422,
}

/// The YUV to RGB matrix, as swscale names its coefficient tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
    Smpte240m,
    Fcc,
}

impl Matrix {
    /// The matrix ffmpeg's `in_color_matrix` option names (`plan::matrix`'s values).
    pub fn of(name: &str) -> Option<Matrix> {
        Some(match name {
            "bt709" => Matrix::Bt709,
            "bt470" | "bt601" | "smpte170m" => Matrix::Bt601,
            "bt2020" => Matrix::Bt2020,
            "smpte240m" => Matrix::Smpte240m,
            "fcc" => Matrix::Fcc,
            _ => return None,
        })
    }

    /// swscale's `ff_yuv2rgb_coeffs` row: crv, cbu, cgu, cgv in 16.16.
    fn table(self) -> [i64; 4] {
        match self {
            Matrix::Bt709 => [117489, 138438, 13975, 34925],
            Matrix::Bt601 => [104597, 132201, 25675, 53279],
            Matrix::Bt2020 => [110013, 140363, 12277, 42626],
            Matrix::Smpte240m => [117579, 136230, 16907, 35559],
            Matrix::Fcc => [104448, 132798, 24759, 53109],
        }
    }
}

/// How a picture's planes are laid out and what they mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Yuv {
    pub sub: Sub,
    /// Full range (0-255, `pc`, the `yuvj` formats); else limited (16-235 luma, 16-240 chroma).
    pub full: bool,
    pub matrix: Matrix,
}

/// swscale's `roundToInt16`.
fn round16(f: i64) -> i32 {
    ((f + (1 << 15)) >> 16).clamp(-32768, 32767) as i32
}

impl Yuv {
    /// The layout a scaled preview picture of a source laid out as `self` is decoded to (`MediaRef::preview_planes_at`):
    /// 4:2:2, whatever the source's subsampling, with its range and matrix. swscale's scaled RGBA conversion makes a
    /// chroma sample for each output row (and one for two pixels across), so 4:2:2 planes scaled by the same scaler hold
    /// the chroma it would use; 4:2:0 ones, a sample for two rows, were up to 255 off at colour edges.
    pub fn preview(self) -> Yuv {
        Yuv { sub: Sub::S422, ..self }
    }

    /// The pixel format the decoder is asked for.
    pub fn pix_fmt(self) -> &'static str {
        match self.sub {
            Sub::S420 => "yuv420p",
            Sub::S422 => "yuv422p",
        }
    }

    /// Chroma planes' size for a `w` x `h` picture.
    pub fn chroma(self, w: usize, h: usize) -> [usize; 2] {
        match self.sub {
            Sub::S420 => [w.div_ceil(2), h.div_ceil(2)],
            Sub::S422 => [w.div_ceil(2), h],
        }
    }

    /// Bytes of a `w` x `h` picture's three planes.
    pub fn len(self, w: usize, h: usize) -> usize {
        let [cw, ch] = self.chroma(w, h);
        w * h + 2 * cw * ch
    }

    /// The layout as a number (the disk cache's files): subsampling, range, matrix a byte each.
    pub fn code(self) -> u32 {
        let m = [Matrix::Bt601, Matrix::Bt709, Matrix::Bt2020, Matrix::Smpte240m, Matrix::Fcc].iter().position(|&m| m == self.matrix).unwrap_or(0);
        (self.sub == Sub::S422) as u32 | (self.full as u32) << 8 | (m as u32) << 16
    }

    pub fn from_code(c: u32) -> Option<Yuv> {
        let sub = [Sub::S420, Sub::S422].get((c & 0xFF) as usize)?;
        let full = [false, true].get((c >> 8 & 0xFF) as usize)?;
        let matrix = [Matrix::Bt601, Matrix::Bt709, Matrix::Bt2020, Matrix::Smpte240m, Matrix::Fcc].get((c >> 16) as usize)?;
        Some(Yuv { sub: *sub, full: *full, matrix: *matrix })
    }

    /// The SIMD converter's coefficients, as `ff_yuv2rgb_c_init_tables` makes them (contrast and saturation 1,
    /// brightness 0): luma gain, V to R, U to B, U to G, V to G (2.13) and the luma offset (`<< 3`).
    pub fn coefficients(self) -> [i32; 6] {
        let [crv, cbu, cgu, cgv] = self.matrix.table();
        let (mut crv, mut cbu, mut cgu, mut cgv) = (crv, cbu, -cgu, -cgv);
        let (mut cy, mut oy) = (1i64 << 16, 0i64);
        if self.full {
            // C's integer division truncates toward zero, as Rust's does.
            (crv, cbu, cgu, cgv) = (crv * 224 / 255, cbu * 224 / 255, cgu * 224 / 255, cgv * 224 / 255);
        } else {
            cy = cy * 255 / 219;
            oy = 16 << 16;
        }
        [round16(cy << 13), round16(crv << 13), round16(cbu << 13), round16(cgu << 13), round16(cgv << 13), round16(oy << 3)]
    }
}

/// `pmulhw`: the high half of a 16 x 16 bit product.
#[inline]
fn mulhi(a: i32, b: i32) -> i32 {
    (a * b) >> 16
}

/// One pixel's RGB from its Y, U, V (`k`: `Yuv::coefficients`), as swscale's SIMD converter and `gpu/yuv.wgsl`.
#[inline]
pub fn rgb(y: u8, u: u8, v: u8, k: &[i32; 6]) -> [u8; 3] {
    let yy = mulhi(((y as i32) << 3) - k[5], k[0]);
    let (u, v) = (((u as i32) << 3) - 1024, ((v as i32) << 3) - 1024);
    let c = |x: i32| x.clamp(0, 255) as u8;
    [c(yy + mulhi(v, k[1])), c(yy + mulhi(u, k[3]) + mulhi(v, k[4])), c(yy + mulhi(u, k[2]))]
}

/// A picture as planar YUV: the Y plane, then U, then V, each row by row.
#[derive(Clone, PartialEq, Eq)]
pub struct YuvImage {
    pub size: [usize; 2],
    pub yuv: Yuv,
    pub data: Vec<u8>,
}

impl YuvImage {
    /// The RGBA picture (opaque), on up to `k` threads.
    pub fn to_rgba(&self, k: usize) -> Rgba8Image {
        let [w, h] = self.size;
        let [cw, ch] = self.yuv.chroma(w, h);
        let coef = self.yuv.coefficients();
        let (luma, chroma) = self.data.split_at(w * h);
        let (us, vs) = chroma.split_at(cw * ch);
        let sy = (self.yuv.sub == Sub::S420) as usize;
        let mut out = Rgba8Image::new(self.size, Rgba8::BLACK);
        crate::composite::par_rows(&mut out.pixels, w, k, |y, row| {
            let (yr, c) = (&luma[y * w..y * w + w], (y >> sy) * cw);
            let (ur, vr) = (&us[c..c + cw], &vs[c..c + cw]);
            for (x, p) in row.iter_mut().enumerate() {
                let [r, g, b] = rgb(yr[x], ur[x >> 1], vr[x >> 1], &coef);
                *p = Rgba8::from_rgb(r, g, b);
            }
        });
        out
    }
}

impl std::fmt::Debug for YuvImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YuvImage").field("size", &self.size).field("yuv", &self.yuv).finish_non_exhaustive()
    }
}

/// A picture decoded as planes, with its RGBA once a CPU step has asked for it.
pub struct YuvFrame {
    pub img: YuvImage,
    rgba: OnceLock<Arc<Rgba8Image>>,
}

/// A decoded source picture: RGBA (premultiplied), or planar YUV for the GPU compositor to upload.
#[derive(Clone)]
pub enum Decoded {
    Rgba(Arc<Rgba8Image>),
    Yuv(Arc<YuvFrame>),
}

impl Decoded {
    pub fn yuv(img: YuvImage) -> Decoded {
        Decoded::Yuv(Arc::new(YuvFrame { img, rgba: OnceLock::new() }))
    }

    pub fn size(&self) -> [usize; 2] {
        match self {
            Decoded::Rgba(i) => i.size,
            Decoded::Yuv(y) => y.img.size,
        }
    }

    /// The RGBA picture: a YUV one converted the first time (and kept).
    pub fn rgba(&self) -> Arc<Rgba8Image> {
        match self {
            Decoded::Rgba(i) => i.clone(),
            Decoded::Yuv(y) => y.rgba.get_or_init(|| Arc::new(y.img.to_rgba(crate::composite::stripes()))).clone(),
        }
    }

    /// Planes whose RGBA has not been made yet (asking for it adds `size` x 4 bytes).
    pub fn unconverted(&self) -> bool {
        matches!(self, Decoded::Yuv(y) if y.rgba.get().is_none())
    }

    /// Bytes it holds: the pixels, or the planes and their RGBA once made (for the caches' budgets).
    pub fn bytes(&self) -> usize {
        match self {
            Decoded::Rgba(i) => i.pixels.len() * 4,
            Decoded::Yuv(y) => y.img.data.len() + y.rgba.get().map_or(0, |i| i.pixels.len() * 4),
        }
    }
}

impl From<Arc<Rgba8Image>> for Decoded {
    fn from(i: Arc<Rgba8Image>) -> Decoded {
        Decoded::Rgba(i)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The coefficients swscale makes (`ff_yuv2rgb_c_init_tables`, read off an x86 build's tables).
    #[test]
    fn coefficients_are_swscale_s() {
        let k = |matrix, full| Yuv { sub: Sub::S420, full, matrix }.coefficients();
        assert_eq!(k(Matrix::Bt709, false), [9539, 14686, 17305, -1747, -4366, 128]);
        assert_eq!(k(Matrix::Bt601, false), [9539, 13075, 16525, -3209, -6660, 128]);
        // Full range: unit luma gain, chroma scaled by 224/255, no offset.
        assert_eq!(k(Matrix::Bt709, true)[0], 8192);
        assert_eq!(k(Matrix::Bt709, true)[5], 0);
        // Grey stays grey; limited-range white and black are 255 and 0.
        let lim = k(Matrix::Bt709, false);
        assert_eq!(rgb(235, 128, 128, &lim), [255, 255, 255]);
        assert_eq!(rgb(16, 128, 128, &lim), [0, 0, 0]);
        assert_eq!(rgb(217, 16, 138, &lim), [251, 251, 0]);
    }

    /// Planes to RGBA: 4:2:0 chroma for 2x2 pixels, 4:2:2 for 2x1, any row count of threads.
    #[test]
    fn chroma_is_shared_by_its_pixels() {
        for sub in [Sub::S420, Sub::S422] {
            let yuv = Yuv { sub, full: true, matrix: Matrix::Bt709 };
            let (w, h) = (6, 4);
            let [cw, ch] = yuv.chroma(w, h);
            let mut data = vec![128u8; yuv.len(w, h)];
            // Luma a ramp; one red-ish chroma sample at (1, 1).
            for (i, y) in data[..w * h].iter_mut().enumerate() {
                *y = (i * 10) as u8;
            }
            data[w * h + 2 * cw * ch - cw * ch + cw + 1] = 255;
            let img = YuvImage { size: [w, h], yuv, data };
            let k = yuv.coefficients();
            let one = img.to_rgba(1);
            assert_eq!(one, img.to_rgba(3));
            for y in 0..h {
                for x in 0..w {
                    let red = x / 2 == 1 && if sub == Sub::S420 { y / 2 == 1 } else { y == 1 };
                    let want = rgb(((y * w + x) * 10) as u8, 128, if red { 255 } else { 128 }, &k);
                    assert_eq!(one.pixels[y * w + x].to_array()[..3], want, "{sub:?} {x},{y}");
                }
            }
        }
    }

    /// Needs ffmpeg (and a Vulkan adapter for the GPU half). GPU upload's parity on generated media: testsrc2 and
    /// smptebars at several sizes (odd ones too), 4:2:0 and 4:2:2, limited and full range, BT.601, BT.709, BT.2020,
    /// SMPTE 240M and FCC. Each source is imported as the editor imports it (`media::probe_media`, `plan::source_ref`):
    /// an eligible one streams planes once the GPU composes (`DecoderPool::planes`) and an odd-sized or 4:4:4 one stays
    /// RGBA. The planes converted on the CPU (`YuvImage::to_rgba`) and on the GPU (drawn straight from them, and
    /// converted first as resampling or FX need) give the RGBA decoder's picture within 2 in 255 (in practice exactly).
    /// `cargo test --release -p milan-engine -- --ignored --nocapture yuv_upload_matches_rgba_decoding`
    #[test]
    #[ignore]
    fn yuv_upload_matches_rgba_decoding() {
        use crate::composite::tests::{event, layer};
        use crate::composite::{Compositor, Sources};
        use crate::decode::Quality;
        use crate::plan::{FramePlan, Item, SrcAt};
        use crate::project::{Composite, Motion, PanCrop, ProjectSettings};
        use crate::vdecode::{DecoderPool, Pull};

        /// The RGBA decoder's picture for the CPU, the planes for the GPU, as `worker::Live` hands them out.
        struct One(Arc<Rgba8Image>, Decoded);
        impl Sources for One {
            fn get(&mut self, _: &SrcAt, _: u32, _: u32) -> Option<Arc<Rgba8Image>> {
                Some(self.0.clone())
            }
            fn get_upload(&mut self, _: &SrcAt, _: u32, _: u32) -> Option<Decoded> {
                Some(self.1.clone())
            }
        }
        let diff =
            |a: &Rgba8Image, b: &Rgba8Image| a.pixels.iter().zip(&b.pixels).flat_map(|(x, y)| (0..4).map(|c| x[c].abs_diff(y[c]))).max().unwrap_or(0);
        let dir = std::env::temp_dir().join("milan-agent").join("upload").join(format!("yuvparity-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let gpu = crate::gpu::tests::gpu_or_skip("yuv_upload_matches_rgba_decoding (its GPU half)");
        // (source, size, pix_fmt, range, colorspace tag, codec, streams planes)
        let cases = [
            ("testsrc2", "1920x1080", "yuv420p", "tv", "bt709", "libx264", true),
            ("smptebars", "1280x720", "yuv422p", "tv", "bt709", "ffv1", true),
            ("testsrc2", "640x480", "yuv420p", "tv", "smpte170m", "ffv1", true),
            ("smptebars", "720x576", "yuv420p", "tv", "bt470bg", "ffv1", true),
            ("testsrc2", "1280x720", "yuv420p", "pc", "bt709", "ffv1", true),
            ("testsrc2", "960x540", "yuvj420p", "pc", "bt709", "mjpeg", true),
            ("smptebars", "1920x1080", "yuv422p", "pc", "bt2020nc", "ffv1", true),
            ("testsrc2", "3840x2160", "yuv420p", "tv", "bt2020nc", "libx264", true),
            ("testsrc2", "854x480", "yuv422p", "tv", "smpte240m", "ffv1", true),
            ("smptebars", "640x360", "yuv420p", "pc", "fcc", "ffv1", true),
            // Odd sizes (testsrc2 makes only even ones) take swscale's filtered path, 4:4:4 another converter: RGBA as before.
            ("smptebars", "1279x720", "yuv420p", "tv", "bt709", "ffv1", false),
            ("smptebars", "641x361", "yuv422p", "tv", "bt709", "ffv1", false),
            ("testsrc2", "640x360", "yuv444p", "tv", "bt709", "ffv1", false),
        ];
        let ps = ProjectSettings { frame_rate: 25.0, ..Default::default() };
        let mut worst = 0;
        for (n, (src, size, pix, range, cs, codec, eligible)) in cases.into_iter().enumerate() {
            let path = dir.join(format!("{n}-{src}-{size}-{pix}-{range}-{cs}.mkv"));
            let matrix = match cs {
                "smpte170m" | "bt470bg" => "bt601",
                "bt2020nc" => "bt2020",
                m => m,
            };
            let mut cmd = crate::proc::ffmpeg();
            cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("{src}=s={size}:r=25:d=0.4")]);
            cmd.args(["-vf", &format!("scale=w=iw:h=ih:out_color_matrix={matrix}:out_range={range},format={pix}"), "-c:v", codec]);
            if codec == "libx264" {
                cmd.args(["-qp", "0"]);
            }
            cmd.args(["-colorspace", cs, "-color_range", range]).arg(&path);
            assert!(cmd.status().unwrap().success(), "{path:?}");
            let item = crate::media::probe_media(&path).unwrap();
            let r = crate::plan::source_ref(&item, &ps).unwrap();
            let (w, h) = (r.w, r.h);
            assert_eq!(r.planes_at(w, h, Quality::Best).is_some(), eligible, "{path:?}: {:?}", item.planes);
            let pull = |planes: bool| {
                let mut pool = DecoderPool::default();
                pool.planes = planes;
                pool.set_rate(25.0, "25");
                match pool.frame(&r, 5, w, h, Quality::Best, None) {
                    Pull::Exact(d) => d,
                    _ => panic!("{path:?}: no frame"),
                }
            };
            let (rgba, decoded) = (pull(false).rgba(), pull(true));
            assert_eq!(matches!(decoded, Decoded::Yuv(_)), eligible, "{path:?}");
            let cpu = diff(&rgba, &decoded.rgba());
            let mut line = format!("{src} {size} {pix} {range} {cs}: planes {eligible}, CPU conversion {cpu}");
            worst = worst.max(cpu);
            if let Some(g) = &gpu {
                let m = Arc::new(r.clone());
                for (what, flicker) in [("drawn", false), ("through the flicker filter", true)] {
                    let mut e = event(&m, PanCrop::default(), 1.0);
                    e.place = crate::plan::place(PanCrop::default(), (w as f64, h as f64), (w as f64, h as f64), true);
                    e.flicker = flicker;
                    let l = layer(vec![Item::Event(e)], Composite::SourceAlpha, 1.0, Motion::default());
                    let fp = FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![l] };
                    let mut one = One(rgba.clone(), decoded.clone());
                    let want = crate::composite::compose(&fp, &mut one, w as usize, h as usize, true, 2);
                    let got = g.compose(&fp, &mut one, w as usize, h as usize, true, 2).expect("composed").image();
                    let d = diff(&want, &got);
                    if !flicker {
                        assert_eq!(want, *rgba, "the frame is the picture");
                    }
                    line += &format!(", GPU {what} {d}");
                    worst = worst.max(d);
                }
            }
            println!("{line}");
            assert!(worst <= 2, "{line}");
        }
        println!("yuv_upload_matches_rgba_decoding: largest difference {worst}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Largest and mean difference of the colour channels of two pictures, in 255ths.
    pub(crate) fn lsb(a: &Rgba8Image, b: &Rgba8Image) -> (u8, f64) {
        assert_eq!(a.size, b.size);
        let (mut max, mut sum) = (0u8, 0u64);
        for (x, y) in a.pixels.iter().zip(&b.pixels) {
            for c in 0..3 {
                let d = x[c].abs_diff(y[c]);
                (max, sum) = (max.max(d), sum + d as u64);
            }
        }
        (max, sum as f64 / (3 * a.pixels.len()).max(1) as f64)
    }

    /// The preview planes' tolerance against the RGBA decoder's picture (`preview_planes_stay_close_to_rgba_decoding`
    /// measures it): the largest difference and the mean.
    pub(crate) const PREVIEW_MAX: u8 = 6;
    pub(crate) const PREVIEW_MEAN: f64 = 1.0;

    /// Needs ffmpeg (and a Vulkan adapter for the GPU half). GPU upload at the preview sizes: testsrc2 and smptebars,
    /// 4:2:0 and 4:2:2, limited and full range, BT.601 and BT.709, imported as the editor imports them, decoded at
    /// Preview (half and a picture-in-picture with an odd height) and Draft (a quarter) sizes, and read from a proxy at
    /// Preview: the preview's pool (`DecoderPool::scaled`) streams 4:2:2 planes at the picture's size, whose picture
    /// (converted on the CPU, and drawn from them on the GPU) is within `PREVIEW_MAX` of the RGBA decoder's, mean under
    /// `PREVIEW_MEAN`. A render's pool, Good and Best decode those sizes as RGBA, and the picture at its own size still
    /// streams its exact planes at Preview.
    /// `cargo test --release -p milan-engine -- --ignored --nocapture preview_planes_stay_close_to_rgba_decoding`
    #[test]
    #[ignore]
    fn preview_planes_stay_close_to_rgba_decoding() {
        use crate::composite::tests::{event, layer};
        use crate::composite::{Compositor, Sources};
        use crate::decode::Quality;
        use crate::plan::{FramePlan, Item, MediaRef, SrcAt};
        use crate::project::{Composite, Motion, PanCrop, ProjectSettings};
        use crate::vdecode::{DecoderPool, Pull};

        struct One(Arc<Rgba8Image>, Decoded);
        impl Sources for One {
            fn get(&mut self, _: &SrcAt, _: u32, _: u32) -> Option<Arc<Rgba8Image>> {
                Some(self.0.clone())
            }
            fn get_upload(&mut self, _: &SrcAt, _: u32, _: u32) -> Option<Decoded> {
                Some(self.1.clone())
            }
        }
        let dir = std::env::temp_dir().join("milan-agent").join("planes").join(format!("previewplanes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let gpu = crate::gpu::tests::gpu_or_skip("preview_planes_stay_close_to_rgba_decoding (its GPU half)");
        // (source, size, pix_fmt, range, colorspace tag, codec)
        let cases = [
            ("testsrc2", "1920x1080", "yuv420p", "tv", "bt709", "libx264"),
            ("smptebars", "1920x1080", "yuv420p", "tv", "bt709", "ffv1"),
            ("testsrc2", "1920x1080", "yuv420p", "pc", "bt709", "ffv1"),
            ("smptebars", "1920x1080", "yuv420p", "pc", "bt470bg", "ffv1"),
            ("testsrc2", "1280x720", "yuv420p", "tv", "smpte170m", "ffv1"),
            ("smptebars", "1280x720", "yuv422p", "tv", "smpte170m", "ffv1"),
            ("testsrc2", "1920x1080", "yuv422p", "pc", "bt470bg", "ffv1"),
            ("smptebars", "1920x1080", "yuv422p", "tv", "bt709", "ffv1"),
            ("testsrc2", "960x540", "yuvj420p", "pc", "bt709", "mjpeg"),
        ];
        let ps = ProjectSettings { frame_rate: 25.0, ..Default::default() };
        let (mut worst, mut worst_mean) = (0u8, 0f64);
        let pull = |r: &MediaRef, w: u32, h: u32, q: Quality, planes: bool, scaled: bool| {
            let mut pool = DecoderPool::default();
            (pool.planes, pool.scaled) = (planes, scaled);
            pool.set_rate(25.0, "25");
            match pool.frame(r, 5, w, h, q, None) {
                Pull::Exact(d) => d,
                _ => panic!("{}: no frame at {w}x{h}", r.path.display()),
            }
        };
        let mut check = |what: &str, r: &MediaRef, w: u32, h: u32, q: Quality| {
            let (rgba, planes) = (pull(r, w, h, q, false, false).rgba(), pull(r, w, h, q, true, true));
            let Decoded::Yuv(y) = &planes else { panic!("{what} {w}x{h} {q:?}: RGBA, not planes") };
            assert_eq!((y.img.size, y.img.yuv), ([w as usize, h as usize], r.planes.unwrap().preview()), "{what}");
            let (m, mean) = lsb(&rgba, &planes.rgba());
            let mut line = format!("{what} at {w}x{h} {q:?}: CPU conversion max {m} mean {mean:.3}");
            (worst, worst_mean) = (worst.max(m), worst_mean.max(mean));
            assert!(m <= PREVIEW_MAX && mean < PREVIEW_MEAN, "{line}");
            if let Some(g) = &gpu {
                let media = Arc::new(r.clone());
                let mut e = event(&media, PanCrop::default(), 1.0);
                e.place = crate::plan::place(PanCrop::default(), (w as f64, h as f64), (w as f64, h as f64), true);
                let l = layer(vec![Item::Event(e)], Composite::SourceAlpha, 1.0, Motion::default());
                let fp = FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers: vec![l] };
                let mut one = One(rgba.clone(), planes.clone());
                let want = crate::composite::compose(&fp, &mut one, w as usize, h as usize, true, 2);
                assert_eq!(want, *rgba, "the frame is the picture");
                let got = g.compose(&fp, &mut one, w as usize, h as usize, true, 2).expect("composed").image();
                let (gm, gmean) = lsb(&want, &got);
                line += &format!(", GPU drawn max {gm} mean {gmean:.3}");
                assert!(lsb(&planes.rgba(), &got).0 <= 2, "{line}: the GPU draws the planes as the CPU converts them");
                assert!(gm <= PREVIEW_MAX && gmean < PREVIEW_MEAN, "{line}");
                (worst, worst_mean) = (worst.max(gm), worst_mean.max(gmean));
            }
            println!("{line}");
            // A render's pool, and Good and Best, decode the same picture as RGBA.
            assert!(matches!(pull(r, w, h, q, true, false), Decoded::Rgba(_)), "{what}: a render's pool");
            for best in [Quality::Good, Quality::Best] {
                assert!(matches!(pull(r, w, h, best, true, true), Decoded::Rgba(_)), "{what}: {best:?}");
            }
        };
        for (n, (src, size, pix, range, cs, codec)) in cases.into_iter().enumerate() {
            let path = dir.join(format!("{n}-{src}-{size}-{pix}-{range}-{cs}.mkv"));
            let matrix = if matches!(cs, "smpte170m" | "bt470bg") { "bt601" } else { cs };
            let mut cmd = crate::proc::ffmpeg();
            cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("{src}=s={size}:r=25:d=0.4")]);
            cmd.args(["-vf", &format!("scale=w=iw:h=ih:out_color_matrix={matrix}:out_range={range},format={pix}"), "-c:v", codec]);
            if codec == "libx264" {
                cmd.args(["-qp", "0"]);
            }
            cmd.args(["-colorspace", cs, "-color_range", range]).arg(&path);
            assert!(cmd.status().unwrap().success(), "{path:?}");
            let item = crate::media::probe_media(&path).unwrap();
            let r = crate::plan::source_ref(&item, &ps).unwrap();
            let (w, h) = (r.w, r.h);
            let what = format!("{src} {size} {pix} {range} {cs}");
            // Preview (Half), a picture-in-picture at Preview with an odd height, Draft (Quarter).
            check(&what, &r, w / 2, h / 2, Quality::Preview);
            check(&what, &r, w * 9 / 20 / 2 * 2, (h * 9 / 20) | 1, Quality::Preview);
            check(&what, &r, w / 4, h / 4, Quality::Draft);
            // At its own size, Preview streams the exact planes, as before.
            assert_eq!(pull(&r, w, h, Quality::Preview, true, true).rgba(), pull(&r, w, h, Quality::Preview, false, false).rgba(), "{what}");
            if n < 3 {
                // Read from its proxy (`proxy::args`, 1280x720, the source's layout and range) at Preview.
                let proxy = dir.join(format!("{n}.proxy.mp4"));
                let mut cmd = crate::proc::ffmpeg();
                cmd.arg("-nostdin").args(crate::proxy::args(&item, &proxy)).stdout(std::process::Stdio::null());
                assert!(cmd.status().unwrap().success(), "{proxy:?}");
                let pr = MediaRef { proxy: Some(proxy), ..r.clone() };
                check(&format!("{what} proxy"), &pr, w / 2, h / 2, Quality::Preview);
                check(&format!("{what} proxy"), &pr, w / 4, h / 4, Quality::Draft);
                // At the proxy's own size its picture is converted unscaled: RGBA.
                assert!(matches!(pull(&pr, 1280, 720, Quality::Preview, true, true), Decoded::Rgba(_)), "{what}: the proxy at its size");
            }
        }
        println!("preview_planes_stay_close_to_rgba_decoding: largest difference {worst}, largest mean {worst_mean:.3}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
