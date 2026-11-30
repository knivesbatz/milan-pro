//! The wavelength grid, observer, illuminants and colour bases of the film model.
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: Swift (`SpectralModel.swift`'s `SpectralGrid`, `Illuminant.swift`, `ColorScience.swift`,
//! `Densitometry.swift`, `WhiteBalance.daylightXY`) rewritten in Rust on fixed-size arrays; the arithmetic is the
//! same expression for expression.
#![allow(clippy::excessive_precision)] // fotufilm's constants, digit for digit
use super::data::{D65, S0, S1, S2, X_BAR, Y_BAR, Z_BAR};

/// 380-780 nm in 5 nm steps.
pub const N: usize = 81;
pub type Spd = [f32; N];
pub type V3 = [f32; 3];

pub fn nm(i: usize) -> f32 {
    380.0 + 5.0 * i as f32
}

pub fn d65() -> Spd {
    D65
}

/// CIE 1931 tristimulus of `s` on the grid.
pub fn xyz(s: &Spd) -> V3 {
    let mut r = [0.0f32; 3];
    for i in 0..N {
        r[0] += s[i] * X_BAR[i];
        r[1] += s[i] * Y_BAR[i];
        r[2] += s[i] * Z_BAR[i];
    }
    r
}

/// Photometric Y of `s` (accumulated in f64, as fotufilm's `Illuminant.luminance`).
pub fn luminance(s: &Spd) -> f32 {
    s.iter().zip(Y_BAR.iter()).map(|(a, b)| *a as f64 * *b as f64).sum::<f64>() as f32
}

pub fn y_bar(i: usize) -> f32 {
    Y_BAR[i]
}

pub fn chromaticity(s: &Spd) -> [f32; 2] {
    let v = xyz(s);
    let sum = v[0] + v[1] + v[2];
    [v[0] / sum, v[1] / sum]
}

/// Planck's law on the grid, normalised to its own peak.
pub fn blackbody(kelvin: f32) -> Spd {
    let c2 = 14_387_769.0f32;
    let t = kelvin.max(1.0);
    let mut v: Spd = std::array::from_fn(|i| {
        let w = nm(i);
        1.0 / (w.powi(5) * ((c2 / (w * t)).exp() - 1.0))
    });
    let peak = v.iter().cloned().fold(f32::MIN, f32::max);
    v.iter_mut().for_each(|x| *x /= peak);
    v
}

const ANCHOR: usize = 36; // 560 nm

pub fn planckian(kelvin: f32) -> Spd {
    let mut v = blackbody(kelvin);
    let a = v[ANCHOR];
    if a > 0.0 {
        v.iter_mut().for_each(|x| *x /= a);
    }
    v
}

fn daylight_xy(kelvin: f32) -> [f32; 2] {
    let t = kelvin.clamp(4000.0, 25000.0) as f64;
    let x = if t <= 7000.0 {
        0.244063 + 0.09911e3 / t + 2.9678e6 / (t * t) - 4.6070e9 / (t * t * t)
    } else {
        0.237040 + 0.24748e3 / t + 1.9018e6 / (t * t) - 2.0064e9 / (t * t * t)
    };
    let y = -3.000 * x * x + 2.870 * x - 0.275;
    [x as f32, y as f32]
}

/// The CIE daylight series at `kelvin` (4000-25000 K), 1 at 560 nm.
pub fn daylight(kelvin: f32) -> Spd {
    let [x, y] = daylight_xy(kelvin).map(|v| v as f64);
    let m = 0.0241 + 0.2562 * x - 0.7341 * y;
    let m1 = ((-1.3515 - 1.7703 * x + 5.9114 * y) / m) as f32;
    let m2 = ((0.0300 - 31.4424 * x + 30.0717 * y) / m) as f32;
    let mut v: Spd = std::array::from_fn(|i| S0[i] + m1 * S1[i] + m2 * S2[i]);
    let a = v[ANCHOR];
    v.iter_mut().for_each(|x| *x /= a);
    v
}

/// Planckian to 4000 K, daylight from 5000 K, a smoothstep between.
pub fn at_locus(kelvin: f32) -> Spd {
    let t = kelvin.clamp(1000.0, 25000.0);
    if t <= 4000.0 {
        return planckian(t);
    }
    if t >= 5000.0 {
        return daylight(t);
    }
    let s = (t - 4000.0) / 1000.0;
    let mix = s * s * (3.0 - 2.0 * s);
    let (warm, cool) = (planckian(t), daylight(t));
    std::array::from_fn(|i| (1.0 - mix) * warm[i] + mix * cool[i])
}

/// CIE illuminant A.
pub fn illuminant_a() -> Spd {
    planckian(2856.0)
}

pub fn d50() -> Spd {
    daylight(5003.0)
}

/// The representative filtered 5400 K xenon screen light a release print is judged under.
pub fn xenon_projection() -> Spd {
    let (a, b) = (0.136_207_23f32, -0.023_110_08f32);
    let mut v: Spd = std::array::from_fn(|i| {
        let q = (nm(i) - 560.0) / 100.0;
        super::xenon::XENON_MEASURED[i] * (a * q + b * q * q).exp()
    });
    let anchor = v[ANCHOR];
    v.iter_mut().for_each(|x| *x /= anchor);
    v
}

/// A print-viewing lamp at `kelvin`: daylight from 4000 K, Planckian below.
pub fn print_light(kelvin: f32) -> Spd {
    if kelvin >= 4000.0 { daylight(kelvin) } else { planckian(kelvin) }
}

pub fn equal_energy() -> Spd {
    [1.0; N]
}

/// The enlarger's 3200 K tungsten lamp (peak-normalised).
pub fn enlarger_3200k() -> Spd {
    blackbody(3200.0)
}

// ---- colour bases ----

pub type M3 = [[f32; 3]; 3];

pub fn mul(m: &M3, v: V3) -> V3 {
    std::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

pub const XYZ_TO_P3: M3 = [[2.4934969, -0.9313836, -0.4027108], [-0.8294890, 1.7626641, 0.0236247], [0.0358458, -0.0761724, 0.9568845]];
pub const P3_TO_2020: M3 =
    [[0.753833034, 0.198597369, 0.047569597], [0.045743849, 0.941777220, 0.012478931], [-0.001210340, 0.017601717, 0.983608623]];
pub const REC2020_TO_P3: M3 =
    [[1.343578253, -0.282179671, -0.061398582], [-0.065297453, 1.075787916, -0.010490463], [0.002821787, -0.019598495, 1.016776707]];
pub const SRGB_TO_2020: M3 =
    [[0.627403896, 0.329283038, 0.043313066], [0.069097289, 0.919540395, 0.011362316], [0.016391439, 0.088013308, 0.895595253]];
pub const P3_TO_SRGB: M3 = [[1.22494018, -0.224940176, 0.0], [-0.042056955, 1.04205695, 0.0], [-0.019637555, -0.078636046, 1.09827360]];
pub const REC2020_TO_DOMAIN: M3 = [[0.670231843, 0.152168745, 0.177599412], [0.044501114, 0.854482372, 0.101016514], [0.0, 0.025777047, 0.974222953]];
pub const DOMAIN_TO_REC2020: M3 =
    [[1.509371119, -0.261310044, -0.248061075], [-0.078854123, 1.187622946, -0.108768823], [0.002086408, -0.031423416, 1.029337008]];
/// BT.2020 luminance weights.
pub const LUMA_2020: V3 = [0.2627002, 0.6779981, 0.0593017];
/// Display P3 luminance weights.
pub const LUMA_P3: V3 = [0.2289746, 0.6917385, 0.0792869];

pub fn rec2020_from_xyz(v: V3) -> V3 {
    mul(&P3_TO_2020, mul(&XYZ_TO_P3, v))
}

const BRADFORD: M3 = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
const BRADFORD_INV: M3 = [[0.9869929, -0.1470543, 0.1599627], [0.4323053, 0.5183603, 0.0492912], [-0.0085287, 0.0400428, 0.9684867]];

/// Linear Display P3 of `reflectance` seen under `light`, the eye adapted to `adapted` (XYZ; None: the light itself),
/// Bradford-adapted to D65 (`SpectralGrid.toLinearDisplayP3(reflectance:under:adaptedTo:)`).
pub fn to_p3_under(reflectance: &Spd, light: &Spd, adapted: Option<V3>) -> V3 {
    let reflected: Spd = std::array::from_fn(|i| light[i] * reflectance[i]);
    let light_xyz = xyz(light);
    let ly = light_xyz[1].max(1e-12);
    let r_xyz = xyz(&reflected).map(|v| v / ly);
    let mut white = adapted.unwrap_or(light_xyz);
    let wy = white[1].max(1e-12);
    white = white.map(|v| v / wy);
    let d65w = d65_white_xyz();
    let src = mul(&BRADFORD, white);
    let dst = mul(&BRADFORD, d65w);
    let lms = mul(&BRADFORD, r_xyz);
    let adapted_lms: V3 = std::array::from_fn(|i| lms[i] * dst[i] / src[i].max(1e-12));
    let rgb = mul(&XYZ_TO_P3, mul(&BRADFORD_INV, adapted_lms));
    let w = mul(&XYZ_TO_P3, d65w);
    std::array::from_fn(|i| rgb[i] / w[i])
}

/// `to_p3_under` with D65 and no adaptation step needed (`toLinearDisplayP3(reflectance:)`).
pub fn to_p3(reflectance: &Spd) -> V3 {
    to_p3_under(reflectance, &D65, None)
}

fn d65_white_xyz() -> V3 {
    let w = xyz(&D65);
    w.map(|v| v / w[1].max(1e-12))
}

// ---- spectral helpers ----

pub fn asymmetric_gaussian(peak: f32, left: f32, right: f32) -> Spd {
    std::array::from_fn(|i| {
        let w = nm(i);
        let s = if w < peak { left } else { right };
        let x = (w - peak) / s.max(1.0);
        (-0.5 * x * x).exp()
    })
}

/// Continues a measured sensitivity record past the span its publication printed (`SpectralGrid.continuedTails`).
pub fn continued_tails(layer: &Spd) -> Spd {
    let peak = layer.iter().cloned().fold(0.0f32, f32::max);
    if peak <= 0.0 {
        return *layer;
    }
    let support: Vec<usize> = (0..N).filter(|&i| layer[i] > 0.0).collect();
    let (low, high) = (support[0], *support.last().unwrap_or(&0));
    if high <= low {
        return *layer;
    }
    const MIN_DECAY: f32 = 0.05;
    let cutoff = peak.log10() - 3.0;
    let mut r = *layer;
    let decay = |edge: usize, inward: isize| -> f32 {
        let reach = 6isize; // 30 nm
        let anchor = if inward > 0 { (edge as isize + reach).min(high as isize) } else { (edge as isize - reach).max(low as isize) } as usize;
        if anchor == edge {
            return MIN_DECAY;
        }
        let rise = layer[edge].log10() - layer[anchor].log10();
        let span = (edge as isize - anchor as isize).unsigned_abs() as f32 * 5.0;
        (-rise / span).max(MIN_DECAY)
    };
    if high < N - 1 {
        let rate = decay(high, -1);
        let mut v = layer[high].log10();
        for x in r.iter_mut().skip(high + 1) {
            v -= rate * 5.0;
            *x = if v > cutoff { 10f32.powf(v) } else { 0.0 };
        }
    }
    if low > 0 {
        let rate = decay(low, 1);
        let mut v = layer[low].log10();
        for i in (0..low).rev() {
            v -= rate * 5.0;
            r[i] = if v > cutoff { 10f32.powf(v) } else { 0.0 };
        }
    }
    r
}

/// Each layer divided by its integral against D65.
pub fn normalize_sensitivities(layers: &[Spd; 3]) -> [Spd; 3] {
    std::array::from_fn(|c| {
        let integral: f32 = layers[c].iter().zip(D65.iter()).map(|(a, b)| a * b).sum();
        layers[c].map(|v| v / integral.max(1e-12))
    })
}

/// Normalises the dye sum at every wavelength.
pub fn partition(d: &[Spd; 3]) -> [Spd; 3] {
    let mut r = *d;
    for i in 0..N {
        let sum = (d[0][i] + d[1][i] + d[2][i]).max(1e-12);
        for l in r.iter_mut() {
            l[i] /= sum;
        }
    }
    r
}

/// Image dyes of a process family (`SpectralGrid.dyes(family:)`).
pub fn dyes(family: &str) -> [Spd; 3] {
    let (centers, widths, floor) = match family {
        "monochrome" => return [[1.0 / 3.0; N]; 3],
        "fujiNegative" => ([675.0, 545.0, 445.0], [58.0, 46.0, 42.0], 0.025),
        "motionNegative" => ([670.0, 550.0, 445.0], [56.0, 45.0, 40.0], 0.018),
        "kodachrome" => ([650.0, 535.0, 440.0], [50.0, 42.0, 38.0], 0.012),
        _ => ([665.0, 548.0, 445.0], [64.0, 50.0, 45.0], 0.035),
    };
    let r: [Spd; 3] = std::array::from_fn(|c| asymmetric_gaussian(centers[c], widths[c], widths[c]).map(|v| (v + floor).powf(6.0)));
    partition(&r)
}

/// Status A densitometer bands on the grid, each peak-normalised (`Densitometry.statusA`).
pub fn status_a() -> [Spd; 3] {
    const BANDS: [&[(f32, f32)]; 3] = [
        &[
            (600.0, 2.568),
            (610.0, 4.638),
            (620.0, 5.000),
            (630.0, 4.871),
            (640.0, 4.604),
            (650.0, 4.286),
            (660.0, 3.900),
            (670.0, 3.551),
            (680.0, 3.165),
            (690.0, 2.776),
            (700.0, 2.383),
            (710.0, 1.970),
            (720.0, 1.551),
            (730.0, 1.141),
            (740.0, 0.741),
            (750.0, 0.341),
        ],
        &[
            (500.0, 1.650),
            (510.0, 3.822),
            (520.0, 4.782),
            (530.0, 5.000),
            (540.0, 4.906),
            (550.0, 4.644),
            (560.0, 4.221),
            (570.0, 3.609),
            (580.0, 2.766),
            (590.0, 1.579),
        ],
        &[
            (420.0, 3.602),
            (430.0, 4.819),
            (440.0, 5.000),
            (450.0, 4.912),
            (460.0, 4.620),
            (470.0, 4.040),
            (480.0, 2.989),
            (490.0, 1.566),
            (500.0, 0.165),
        ],
    ];
    std::array::from_fn(|b| {
        let band = BANDS[b];
        std::array::from_fn(|i| {
            let w = nm(i);
            let (first, last) = (band[0], band[band.len() - 1]);
            if w < first.0 || w > last.0 {
                return 0.0;
            }
            for k in 0..band.len() - 1 {
                if w <= band[k + 1].0 {
                    let (lo, hi) = (band[k], band[k + 1]);
                    let t = (w - lo.0) / (hi.0 - lo.0);
                    let (a, b) = (10f32.powf(lo.1 - 5.0), 10f32.powf(hi.1 - 5.0));
                    return a + t * (b - a);
                }
            }
            10f32.powf(last.1 - 5.0)
        })
    })
}
