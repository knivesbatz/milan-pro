//! OFX 1.5 colour management (`ofxColour.h`, the native config `ofx-native-v1.5_aces-v1.3_ocio-v2.3`): the names of
//! the colourspaces Milan Pro's pictures are in, what a plug-in's requested name resolves to, and the conversions
//! between them. Shared by the engine and the plug-in host (`#[path]`), so it uses nothing but `std`.
//!
//! Milan offers the Core style: it supplies pictures in its working colourspace and converts them, at the float
//! depths, to the first colourspace a plug-in prefers that it can make (and the plug-in's output back). At 8 and 16
//! bits nothing is converted: the plug-in is told the working colourspace and must take it, as the header allows.

pub const CONFIG: &str = "ofx-native-v1.5_aces-v1.3_ocio-v2.3";
pub const STYLE_NONE: &str = "OfxImageEffectColourManagementNone";
pub const STYLE_BASIC: &str = "OfxImageEffectColourManagementBasic";
pub const STYLE_CORE: &str = "OfxImageEffectColourManagementCore";
pub const STYLE_FULL: &str = "OfxImageEffectColourManagementFull";
pub const STYLE_OCIO: &str = "OfxImageEffectColourManagementOCIO";

/// An 8-bit project's pictures, and a float project's at video gamma: Rec.709 primaries, gamma 2.2 (VEGAS's 2.222).
pub const VIDEO: &str = "g22_rec709_tx";
pub const SRGB_TX: &str = "srgb_tx";
pub const LIN_709: &str = "lin_rec709_srgb";
pub const ACES2065: &str = "ACES2065-1";
pub const ACESCG: &str = "ACEScg";
pub const ACESCC: &str = "ACEScc";
pub const ACESCCT: &str = "ACEScct";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Enc {
    G22,
    Srgb,
    Lin,
    Cc,
    Cct,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prim {
    Rec709,
    Ap0,
    Ap1,
}

/// The colourspaces Milan converts between.
const SPACES: [(&str, Enc, Prim); 7] = [
    (VIDEO, Enc::G22, Prim::Rec709),
    (SRGB_TX, Enc::Srgb, Prim::Rec709),
    (LIN_709, Enc::Lin, Prim::Rec709),
    (ACES2065, Enc::Lin, Prim::Ap0),
    (ACESCG, Enc::Lin, Prim::Ap1),
    (ACESCC, Enc::Cc, Prim::Ap1),
    (ACESCCT, Enc::Cct, Prim::Ap1),
];

fn parts(name: &str) -> Option<(&'static str, Enc, Prim)> {
    SPACES.iter().copied().find(|s| s.0 == name)
}

/// The style Milan runs with a plug-in that declared `style` (its describe): Basic for a Basic plug-in, Core for
/// Core and above (Milan has no OCIO), None for one that declared none.
pub fn negotiate(style: &str) -> &'static str {
    match style {
        STYLE_BASIC => STYLE_BASIC,
        STYLE_CORE | STYLE_FULL | STYLE_OCIO => STYLE_CORE,
        _ => STYLE_NONE,
    }
}

/// The Basic-style name of `name` (one of Milan's working colourspaces).
pub fn basic(name: &str) -> &'static str {
    match parts(name).map(|p| p.1) {
        Some(Enc::Lin) => "ofx_scene_linear",
        Some(Enc::Cc | Enc::Cct) => "ofx_scene_log",
        _ => "ofx_display_sdr",
    }
}

/// What the plug-in is told a clip in `name` is under `style`.
pub fn told(name: &str, style: &str) -> String {
    if style == STYLE_BASIC { basic(name).to_string() } else { name.to_string() }
}

/// The colourspace Milan supplies for a plug-in's requested `name` when it works in `working`: the name itself when
/// Milan converts to it, else what a Basic name or a role stands for. Data (raw) is supplied untouched. None: Milan
/// cannot make it.
pub fn resolve(name: &str, working: &str) -> Option<&'static str> {
    let w = parts(working)?;
    if let Some(p) = parts(name) {
        return Some(p.0);
    }
    let linear = w.1 == Enc::Lin;
    let log = matches!(w.1, Enc::Cc | Enc::Cct);
    Some(match name {
        "ofx_raw" | "Raw" | "data" => w.0,
        "ofx_display_sdr" => {
            if linear || log {
                VIDEO
            } else {
                w.0
            }
        }
        "ofx_scene_linear" | "scene_linear" => {
            if linear {
                w.0
            } else if w.2 == Prim::Rec709 {
                LIN_709
            } else {
                ACESCG
            }
        }
        "ofx_scene_log" | "compositing_log" | "color_timing" => {
            if log {
                w.0
            } else {
                ACESCCT
            }
        }
        "aces_interchange" => ACES2065,
        _ => return None,
    })
}

/// The first of a plug-in's preferred colourspaces Milan can supply when it works in `working` (`working` itself
/// when the list is empty or names it, or its Basic name).
pub fn choose(preferred: &[String], working: &'static str) -> &'static str {
    if preferred.is_empty() || preferred.iter().any(|p| p == working || p == basic(working)) {
        return working;
    }
    preferred.iter().find_map(|p| resolve(p, working)).unwrap_or(working)
}

fn decode(e: Enc, v: f32) -> f32 {
    match e {
        Enc::G22 => v.signum() * v.abs().powf(2.2),
        Enc::Srgb => {
            let a = v.abs();
            v.signum() * if a <= 0.040_45 { a / 12.92 } else { ((a + 0.055) / 1.055).powf(2.4) }
        }
        Enc::Lin => v,
        Enc::Cc => {
            if v < (9.72 - 15.0) / 17.52 {
                (2f32.powf(v * 17.52 - 9.72) - 2f32.powi(-16)) * 2.0
            } else {
                2f32.powf(v * 17.52 - 9.72).min(65504.0)
            }
        }
        Enc::Cct => {
            if v <= 0.155_251_14 {
                (v - 0.072_905_53) / 10.540_237
            } else {
                2f32.powf(v * 17.52 - 9.72).min(65504.0)
            }
        }
    }
}

fn encode(e: Enc, v: f32) -> f32 {
    match e {
        Enc::G22 => v.signum() * v.abs().powf(1.0 / 2.2),
        Enc::Srgb => {
            let a = v.abs();
            v.signum() * if a <= 0.003_130_8 { a * 12.92 } else { 1.055 * a.powf(1.0 / 2.4) - 0.055 }
        }
        Enc::Lin => v,
        Enc::Cc => {
            let l = if v <= 0.0 {
                2f32.powi(-16)
            } else if v < 2f32.powi(-15) {
                2f32.powi(-16) + v * 0.5
            } else {
                v
            };
            (l.log2() + 9.72) / 17.52
        }
        Enc::Cct => {
            if v <= 0.007_812_5 {
                10.540_237 * v + 0.072_905_53
            } else {
                (v.log2() + 9.72) / 17.52
            }
        }
    }
}

type M3 = [[f32; 3]; 3];
const IDENTITY: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Linear RGB of `p` -> linear Rec.709, as the engine's working spaces do (`wide::to709`; Bradford D60 -> D65).
fn to709(p: Prim) -> M3 {
    match p {
        Prim::Rec709 => IDENTITY,
        Prim::Ap0 => [[2.521_686, -1.134_131, -0.387_555], [-0.276_479, 1.372_719, -0.096_240], [-0.015_378, -0.152_975, 1.168_353]],
        Prim::Ap1 => [[1.705_051, -0.621_792_1, -0.083_259], [-0.130_256_4, 1.140_804_7, -0.010_548_3], [-0.024_003_4, -0.128_969, 1.152_972_4]],
    }
}

fn mm(a: M3, b: M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] as f64 * b[k][j] as f64).sum::<f64>() as f32))
}

fn inv3(m: M3) -> M3 {
    let [[a, b, c], [d, e, f], [g, h, i]] = m.map(|r| r.map(|v| v as f64));
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    let r =
        [[e * i - f * h, c * h - b * i, b * f - c * e], [f * g - d * i, a * i - c * g, c * d - a * f], [d * h - e * g, b * g - a * h, a * e - b * d]];
    r.map(|row| row.map(|v| (v / det) as f32))
}

/// A conversion from one of Milan's colourspaces to another; None when they are the same or one is unknown.
#[derive(Clone, Copy, Debug)]
pub struct Convert {
    from: Enc,
    to: Enc,
    m: Option<M3>,
}

impl Convert {
    pub fn new(from: &str, to: &str) -> Option<Convert> {
        let (a, b) = (parts(from)?, parts(to)?);
        if a.0 == b.0 {
            return None;
        }
        let m = (a.2 != b.2).then(|| mm(inv3(to709(b.2)), to709(a.2)));
        Some(Convert { from: a.1, to: b.1, m })
    }

    /// One premultiplied RGBA pixel: the transfer functions work on the colour before its alpha.
    pub fn pixel(&self, px: [f32; 4]) -> [f32; 4] {
        let a = px[3];
        if a <= 0.0 {
            return px;
        }
        let un = |v: f32| if self.from == Enc::Lin { v } else { v / a };
        let mut c = [0, 1, 2].map(|i| decode(self.from, un(px[i])));
        if let Some(m) = self.m {
            c = std::array::from_fn(|i| m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2]);
        }
        let re = |v: f32| if self.to == Enc::Lin { v } else { v * a };
        let [r, g, b] = c.map(|v| re(encode(self.to, v)));
        [r, g, b, a]
    }

    /// RGBA pixels in place, as little-endian bytes: 32-bit floats (`half` false, 16 bytes a pixel) or half floats
    /// (8 bytes a pixel). Any alignment; a large picture is split over up to 8 threads.
    pub fn bytes(&self, half: bool, px: &mut [u8]) {
        let bpp = if half { 8 } else { 16 };
        let pixels = px.len() / bpp;
        let threads = if pixels < 65_536 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8) };
        if threads > 1 {
            let per = pixels.div_ceil(threads) * bpp;
            std::thread::scope(|s| {
                for part in px.chunks_mut(per) {
                    s.spawn(move || self.bytes_on(half, part));
                }
            });
        } else {
            self.bytes_on(half, px);
        }
    }

    fn bytes_on(&self, half: bool, px: &mut [u8]) {
        if half {
            for p in px.chunks_exact_mut(8) {
                let q = self.pixel(std::array::from_fn(|i| half_to_f32(u16::from_le_bytes([p[i * 2], p[i * 2 + 1]]))));
                for (i, v) in q.into_iter().enumerate() {
                    p[i * 2..i * 2 + 2].copy_from_slice(&f32_to_half(v).to_le_bytes());
                }
            }
        } else {
            for p in px.chunks_exact_mut(16) {
                let q = self.pixel(std::array::from_fn(|i| f32::from_le_bytes([p[i * 4], p[i * 4 + 1], p[i * 4 + 2], p[i * 4 + 3]])));
                for (i, v) in q.into_iter().enumerate() {
                    p[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
}

pub fn f32_to_half(v: f32) -> u16 {
    let b = v.to_bits();
    let (s, e, m) = (((b >> 16) & 0x8000) as u16, ((b >> 23) & 0xff) as i32 - 112, b & 0x7f_ffff);
    if e >= 31 {
        return s | 0x7c00;
    }
    if e <= 0 {
        // Too small for a normal half: a subnormal, or zero.
        return if e < -10 { s } else { s | ((((m | 0x80_0000) >> (1 - e)) + 0x1000) >> 13) as u16 };
    }
    // Rounded to nearest; a carry out of the mantissa rightly bumps the exponent.
    s | ((((e as u32) << 10) | (m >> 13)) + ((m >> 12) & 1)) as u16
}

pub fn half_to_f32(h: u16) -> f32 {
    let (e, m) = ((h >> 10) & 31, (h & 1023) as u32);
    let v = match e {
        0 => m as f32 * 2f32.powi(-24),
        31 => {
            if m == 0 {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => f32::from_bits(((e as u32 + 112) << 23) | (m << 13)),
    };
    if h & 0x8000 != 0 { -v } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiation_and_names() {
        assert_eq!(negotiate(STYLE_FULL), STYLE_CORE);
        assert_eq!(negotiate(STYLE_BASIC), STYLE_BASIC);
        assert_eq!(negotiate(""), STYLE_NONE);
        assert_eq!(told(ACESCG, STYLE_BASIC), "ofx_scene_linear");
        assert_eq!(told(VIDEO, STYLE_CORE), VIDEO);
        assert_eq!(choose(&[], VIDEO), VIDEO);
        assert_eq!(choose(&["ofx_display_sdr".into()], VIDEO), VIDEO);
        assert_eq!(choose(&["ACEScct".into(), "ofx_display_sdr".into()], ACESCG), ACESCCT);
        assert_eq!(choose(&["p3d65_display".into(), "scene_linear".into()], VIDEO), LIN_709);
        assert_eq!(choose(&["p3d65_display".into()], ACESCG), ACESCG, "nothing Milan makes: the working space");
        assert_eq!(resolve("ofx_raw", ACESCC), Some(ACESCC));
    }

    #[test]
    fn conversions_round_trip() {
        for a in SPACES.map(|s| s.0) {
            for b in SPACES.map(|s| s.0) {
                let (Some(f), Some(g)) = (Convert::new(a, b), Convert::new(b, a)) else { continue };
                let px = [0.18, 0.4, 0.05, 0.5];
                let back = g.pixel(f.pixel(px));
                for i in 0..4 {
                    assert!((back[i] - px[i]).abs() < 2e-3, "{a} -> {b} -> {a}: {back:?}");
                }
            }
        }
        // Linear Rec.709 white is ACEScg white; 0.18 grey in video gamma is darker in linear light.
        let w = Convert::new(LIN_709, ACESCG).unwrap().pixel([1.0, 1.0, 1.0, 1.0]);
        assert!(w.iter().all(|v| (v - 1.0).abs() < 2e-3), "{w:?}");
        let g = Convert::new(VIDEO, LIN_709).unwrap().pixel([0.5, 0.5, 0.5, 1.0]);
        assert!((g[0] - 0.5f32.powf(2.2)).abs() < 1e-5);
        assert!(Convert::new(VIDEO, VIDEO).is_none() && Convert::new(VIDEO, "p3d65_display").is_none());
        let c = Convert::new(VIDEO, ACESCCT).unwrap();
        let mut f: Vec<u8> = [0.3f32, 0.6, 0.9, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        c.bytes(false, &mut f[..]);
        let want = c.pixel([0.3, 0.6, 0.9, 1.0]);
        assert_eq!(f32::from_le_bytes([f[4], f[5], f[6], f[7]]), want[1]);
        let mut b: Vec<u8> = [0.3f32, 0.6, 0.9, 1.0].iter().flat_map(|v| f32_to_half(*v).to_le_bytes()).collect();
        c.bytes(true, &mut b[..]);
        assert!((half_to_f32(u16::from_le_bytes([b[2], b[3]])) - want[1]).abs() < 2e-3);
    }
}
