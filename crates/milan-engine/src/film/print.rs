//! The output media: how developed film becomes a picture (a print, the slide itself, the negative, a log scan).
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: `SpectralRuntime.buildTables` (the print, direct-view, negative and Cineon branches),
//! `transmission`, `paperExposure`, `printingIllumination`, `releasePrinterLamp`, `PrintReceiver`, `printReceiver`,
//! `solveReflectionPrintSetup`, `reversalBalance`, `neutralDensityBasis`, `negativeViewing` (`SpectralModel.swift`,
//! `PrintIllumination.swift`, `FilmAbsorption.swift`), `StatusADyeUnmix.swift`, `PrintStock(Catalogue).swift`,
//! `PrintPaper(Tables).swift`, `PrinterLights.swift` and `CineonLog.swift` rewritten in Rust for three print media
//! (Kodak Ektacolor Edge paper, Kodak Vision 2383 and Fujifilm ETERNA-CP 3513DI release print film), direct viewing,
//! the light-box negative and the Cineon log scan. fotufilm's Digital Reference, Lab Scan and Telecine receivers,
//! its other papers and its print-surface, bleach and enlarger options are not ported.
use super::data;
use super::lut::{DIM, Lut3};
use super::spectral::{self, N, Spd, V3};
use super::stock::{Curve, Stock};

/// A print medium (`PrintStock`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Paper {
    /// Kodak Ektacolor Edge paper (E-7020), viewed under D50.
    EktacolorEdge,
    /// Kodak Vision Color Print Film 2383 (H-1-2383), projected.
    Vision2383,
    /// Fujifilm ETERNA-CP 3513DI, projected.
    EternaCp,
}

/// The finished image a render makes of the developed film.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Medium {
    Print(Paper),
    /// A transparency viewed directly (a slide on a light table, an instant print as it is).
    Direct,
    /// The developed negative on a light box, its base just under white.
    Negative,
    /// A flat scan for grading: printing density as Cineon code values, a normal grey at 445.
    Cineon,
}

/// A print medium's data.
pub struct PaperData {
    pub curves: [Curve; 3],
    pub analytical: [Spd; 3],
    pub dyes: [Spd; 3],
    pub sensitivity: [Spd; 3],
    pub projected: bool,
    pub lad: Option<V3>,
    pub above_minimum: bool,
}

impl Paper {
    pub fn data(self) -> PaperData {
        let tails = |s: &[Spd; 3]| s.map(|l| spectral::continued_tails(&l));
        match self {
            Paper::EktacolorEdge => {
                let analytical: [Spd; 3] = std::array::from_fn(|l| data::EDGE_DYES[l].map(|v| v * data::EDGE_NEUTRAL[l]));
                let curves = [
                    Curve::analytic([0.089, 9.5, -1.480, 0.142, -1.253, 0.153]),
                    Curve::analytic([0.094, 8.5, -1.493, 0.154, -1.234, 0.184]),
                    Curve::analytic([0.051, 5.851, -1.541, 0.145, -1.182, 0.152]),
                ];
                PaperData {
                    curves,
                    dyes: spectral::partition(&analytical),
                    analytical,
                    sensitivity: spectral::normalize_sensitivities(&tails(&data::EDGE_SENSITIVITY)),
                    projected: false,
                    lad: None,
                    above_minimum: false,
                }
            }
            Paper::Vision2383 => PaperData {
                curves: data::V2383_CURVES.map(Curve::analytic),
                analytical: data::V2383_DYES,
                dyes: spectral::partition(&data::V2383_DYES),
                sensitivity: tails(&data::V2383_SENSITIVITY),
                projected: true,
                lad: Some([1.09, 1.06, 1.03]),
                above_minimum: false,
            },
            Paper::EternaCp => PaperData {
                curves: data::ETERNA_CP_CURVES.map(Curve::analytic),
                analytical: data::ETERNA_CP_DYES,
                dyes: spectral::partition(&data::ETERNA_CP_DYES),
                sensitivity: tails(&data::ETERNA_CP_SENSITIVITY),
                projected: true,
                lad: Some([1.10, 1.05, 1.05]),
                above_minimum: true,
            },
        }
    }
}

impl PaperData {
    /// The density mid-grey prints at: 0.744 on paper (18%), 1.0 on print film.
    pub fn mid_density(&self) -> f32 {
        if self.projected { 1.0 } else { 0.744 }
    }
}

// ---- spectral transmission ----

/// The film's base and mask beyond what its records' D-min already count (`filmDensityOffset`).
pub fn film_offset(stock: &Stock) -> Option<Spd> {
    let base = stock.minimum_density?;
    let m = [stock.curves[0].d_min, stock.curves[1].d_min, stock.curves[2].d_min];
    Some(std::array::from_fn(|i| base[i] - m[0] * stock.dyes[0][i] - m[1] * stock.dyes[1][i] - m[2] * stock.dyes[2][i]))
}

/// The spectral transmittance of `density` through `dyes`.
pub fn transmission(density: V3, dyes: &[Spd; 3], neutral: f32, offset: Option<&Spd>) -> Spd {
    std::array::from_fn(|i| {
        let d = neutral + density[0] * dyes[0][i] + density[1] * dyes[1][i] + density[2] * dyes[2][i] + offset.map_or(0.0, |o| o[i]);
        10f32.powf(-d)
    })
}

/// Each receiver record's energy through `density` under `lamp` (`paperExposure`).
pub fn paper_exposure(density: V3, dyes: &[Spd; 3], lamp: &Spd, sens: &[Spd; 3], neutral: f32, offset: Option<&Spd>) -> V3 {
    let t = transmission(density, dyes, neutral, offset);
    let mut e = [0.0f32; 3];
    for i in 0..N {
        let through = lamp[i] * t[i];
        for c in 0..3 {
            e[c] += through * sens[c][i];
        }
    }
    e
}

// ---- Status A dye unmixing ----

/// The dye amounts that read a Status A density triple (`StatusADyeUnmix`).
pub struct Unmix {
    dye: Vec<[f32; 3]>,
    band: Vec<[f32; 3]>,
    zero_j: [[f32; 3]; 3],
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Unmix {
    pub fn new(dyes: &[Spd; 3]) -> Unmix {
        let sa = spectral::status_a();
        let integral: V3 = std::array::from_fn(|b| sa[b].iter().sum());
        let dye: Vec<[f32; 3]> = (0..N).map(|i| [dyes[0][i], dyes[1][i], dyes[2][i]]).collect();
        let band: Vec<[f32; 3]> = (0..N).map(|i| std::array::from_fn(|b| sa[b][i] / integral[b])).collect();
        let mut j = [[0.0f32; 3]; 3];
        for i in 0..N {
            for (r, jr) in j.iter_mut().enumerate() {
                for c in 0..3 {
                    jr[c] += dye[i][c] * band[i][r];
                }
            }
        }
        Unmix { dye, band, zero_j: j }
    }

    fn measure(&self, a: [f32; 3]) -> ([f32; 3], [[f32; 3]; 3]) {
        if a == [0.0; 3] {
            return ([0.0; 3], self.zero_j);
        }
        let mut sum = [0.0f32; 3];
        let mut m = [[0.0f32; 3]; 3];
        for i in 0..N {
            let d = self.dye[i];
            let t = (-(a[0] * d[0] + a[1] * d[1] + a[2] * d[2]) * std::f32::consts::LOG2_10).exp2();
            for r in 0..3 {
                let w = self.band[i][r] * t;
                sum[r] += w;
                for c in 0..3 {
                    m[r][c] += d[c] * w;
                }
            }
        }
        let s = sum.map(|v| v.max(1e-20));
        (s.map(|v| -v.log10()), std::array::from_fn(|r| m[r].map(|v| v / s[r])))
    }

    /// Status A density of dye amounts `a`.
    pub fn read(&self, a: [f32; 3]) -> V3 {
        self.measure(a).0
    }

    pub fn amounts(&self, target: V3) -> [f32; 3] {
        if target[0].max(target[1]).max(target[2]) <= 0.0 {
            return [0.0; 3];
        }
        let (mut a, mut density, mut j) = ([0.0f32; 3], [0.0f32; 3], self.zero_j);
        for _ in 0..24 {
            let res: V3 = std::array::from_fn(|k| density[k] - target[k]);
            if res.iter().all(|v| v.abs() < 1e-6) {
                break;
            }
            let b: V3 = std::array::from_fn(|k| dot(j[k], a) - res[k]);
            let reg = 1e-7f32;
            let col = |c: usize| [j[0][c], j[1][c], j[2][c]];
            let (c0, c1, c2) = (col(0), col(1), col(2));
            let n = [[dot(c0, c0) + reg, dot(c0, c1), dot(c0, c2)], [0.0, dot(c1, c1) + reg, dot(c1, c2)], [0.0, 0.0, dot(c2, c2) + reg]];
            let rhs = [dot(c0, b) + reg * a[0], dot(c1, b) + reg * a[1], dot(c2, b) + reg * a[2]];
            let best = match solve3(&n, rhs) {
                Some(f) if f.iter().all(|&v| v >= 0.0) => f,
                _ => boundary(&j, b, a, reg, &n, rhs),
            };
            let step: [f32; 3] = std::array::from_fn(|k| best[k] - a[k]);
            if step.iter().all(|v| v.abs() < 2e-7) {
                break;
            }
            let err = dot(res, res);
            let mut scale = 1.0f32;
            let mut accepted = false;
            for _ in 0..12 {
                let cand: [f32; 3] = std::array::from_fn(|k| (a[k] + scale * step[k]).max(0.0));
                let (nd, nj) = self.measure(cand);
                let next: V3 = std::array::from_fn(|k| nd[k] - target[k]);
                if dot(next, next) < err {
                    (a, density, j) = (cand, nd, nj);
                    accepted = true;
                    break;
                }
                scale *= 0.5;
            }
            if !accepted {
                break;
            }
        }
        a
    }
}

/// The symmetric 3x3 normal equations (upper triangle of `n`).
fn solve3(n: &[[f32; 3]; 3], rhs: [f32; 3]) -> Option<[f32; 3]> {
    let (n00, n01, n02, n11, n12, n22) = (n[0][0], n[0][1], n[0][2], n[1][1], n[1][2], n[2][2]);
    if n00 <= 1e-10 {
        return None;
    }
    let (f10, f20) = (n01 / n00, n02 / n00);
    let a11 = n11 - f10 * n01;
    let a12 = n12 - f10 * n02;
    let b1 = rhs[1] - f10 * rhs[0];
    if a11 <= 1e-10 {
        return None;
    }
    let f21 = a12 / a11;
    let a22 = n22 - f20 * n02 - f21 * a12;
    if a22 <= 1e-10 {
        return None;
    }
    let z = (rhs[2] - f20 * rhs[0] - f21 * b1) / a22;
    let y = (b1 - a12 * z) / a11;
    let x = (rhs[0] - n01 * y - n02 * z) / n00;
    Some([x, y, z])
}

fn solve2(a00: f32, a01: f32, a11: f32, b0: f32, b1: f32) -> Option<(f32, f32)> {
    let det = a00 * a11 - a01 * a01;
    if det <= 1e-12 || a00 <= 1e-10 {
        return None;
    }
    Some(((a11 * b0 - a01 * b1) / det, (a00 * b1 - a01 * b0) / det))
}

fn boundary(j: &[[f32; 3]; 3], b: V3, a: [f32; 3], reg: f32, n: &[[f32; 3]; 3], rhs: [f32; 3]) -> [f32; 3] {
    let mut best = [0.0f32; 3];
    let mut best_e = dot(b, b) + reg * dot(a, a);
    let mut consider = |c: [f32; 3]| {
        if c.iter().any(|&v| v < 0.0) {
            return;
        }
        let e: V3 = std::array::from_fn(|k| dot(j[k], c) - b[k]);
        let d: V3 = std::array::from_fn(|k| c[k] - a[k]);
        let score = dot(e, e) + reg * dot(d, d);
        if score < best_e {
            best_e = score;
            best = c;
        }
    };
    let (n00, n01, n02, n11, n12, n22) = (n[0][0], n[0][1], n[0][2], n[1][1], n[1][2], n[2][2]);
    if n00 > 1e-10 {
        consider([rhs[0] / n00, 0.0, 0.0]);
    }
    if n11 > 1e-10 {
        consider([0.0, rhs[1] / n11, 0.0]);
    }
    if n22 > 1e-10 {
        consider([0.0, 0.0, rhs[2] / n22]);
    }
    if let Some((x, y)) = solve2(n00, n01, n11, rhs[0], rhs[1]) {
        consider([x, y, 0.0]);
    }
    if let Some((x, z)) = solve2(n00, n02, n22, rhs[0], rhs[2]) {
        consider([x, 0.0, z]);
    }
    if let Some((y, z)) = solve2(n11, n12, n22, rhs[1], rhs[2]) {
        consider([0.0, y, z]);
    }
    best
}

// ---- the receiver: a finished print as display light ----

/// The density-to-display step of a finished print (`PrintReceiver`): linear Display P3.
pub struct Receiver {
    dyes: [Spd; 3],
    light: Spd,
    unmix: Option<Unmix>,
    adapted: Option<V3>,
    gain: f32,
}

impl Receiver {
    pub fn rgb(&self, density: V3) -> V3 {
        let a = self.unmix.as_ref().map_or(density, |u| u.amounts(density));
        let t = transmission(a, &self.dyes, 0.0, None);
        spectral::to_p3_under(&t, &self.light, self.adapted).map(|v| v * self.gain)
    }
}

/// The lamp a print is judged under by default: D50 for paper, the filtered xenon projector for print film.
pub fn reference_light(p: &PaperData) -> Spd {
    if p.projected { spectral::xenon_projection() } else { spectral::d50() }
}

pub fn receiver(p: &PaperData, mono: bool, light: Spd) -> Receiver {
    if mono {
        return Receiver { dyes: p.dyes, light, unmix: None, adapted: None, gain: 1.0 };
    }
    let mut r = Receiver { dyes: p.analytical, light, unmix: Some(Unmix::new(&p.analytical)), adapted: None, gain: 1.0 };
    if let Some(aim) = p.lad {
        let patch = r.unmix.as_ref().map_or([0.0; 3], |u| u.amounts(std::array::from_fn(|c| aim[c] - p.curves[c].d_min)));
        let t = transmission(patch, &p.analytical, 0.0, None);
        let lit: Spd = std::array::from_fn(|i| light[i] * t[i]);
        r.adapted = Some(spectral::xyz(&lit));
        let white = r.rgb([0.0; 3]);
        r.gain = 1.0 / white[0].max(white[1]).max(white[2]).max(1e-6);
    }
    r
}

/// A reflection paper's visual setup under D50: the density offsets that print the anchor as an 18% grey
/// (`solveReflectionPrintSetup`).
pub fn reflection_trim(p: &PaperData) -> V3 {
    let unmix = Unmix::new(&p.analytical);
    let anchor = p.mid_density();
    let target = 10f32.powf(-anchor);
    let light = spectral::d50();
    let printed = |o: V3| -> V3 {
        let a = unmix.amounts(std::array::from_fn(|c| anchor + o[c]));
        spectral::to_p3_under(&transmission(a, &p.analytical, 0.0, None), &light, None)
    };
    let cross = |a: V3, b: V3| -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] };
    let mut o = [0.0f32; 3];
    for _ in 0..24 {
        let base = printed(o);
        let res: V3 = std::array::from_fn(|c| base[c] - target);
        if res.iter().all(|v| v.abs() < 1e-7) {
            break;
        }
        let eps = 1e-3;
        let cols: [V3; 3] = std::array::from_fn(|c| {
            let mut s = o;
            s[c] += eps;
            let p = printed(s);
            std::array::from_fn(|k| (p[k] - base[k]) / eps)
        });
        let det = dot(cols[0], cross(cols[1], cols[2]));
        if det.abs() <= 1e-12 {
            break;
        }
        o[0] -= dot(res, cross(cols[1], cols[2])) / det;
        o[1] -= dot(cols[0], cross(res, cols[2])) / det;
        o[2] -= dot(cols[0], cross(cols[1], res)) / det;
    }
    o
}

/// Each paper record's log exposure at the stock's mid-grey (`printExposureMidpoints`).
pub fn midpoints(p: &PaperData, mono: bool) -> V3 {
    let curves = print_curves(p, mono);
    if let Some(aim) = p.lad.filter(|_| !mono) {
        return std::array::from_fn(|c| curves[c].log_exposure(aim[c]));
    }
    let trim = if !p.projected && !mono { reflection_trim(p) } else { [0.0; 3] };
    std::array::from_fn(|c| curves[c].log_exposure(curves[c].d_min + p.mid_density() + trim[c]))
}

/// The paper's records as a stock prints through them: a monochrome negative times all three on the green one.
pub fn print_curves(p: &PaperData, mono: bool) -> [Curve; 3] {
    if mono { [p.curves[1].clone(), p.curves[1].clone(), p.curves[1].clone()] } else { p.curves.clone() }
}

fn release_beams() -> [Spd; 3] {
    let lamp = spectral::enlarger_3200k();
    let band = |(lo, rise, fall, hi): (f32, f32, f32, f32)| -> Spd {
        std::array::from_fn(|i| {
            let w = spectral::nm(i);
            lamp[i] * ((w - lo) / (rise - lo)).min((hi - w) / (hi - fall)).clamp(0.0, 1.0)
        })
    };
    [band((590.0, 610.0, 700.0, 730.0)), band((490.0, 510.0, 580.0, 610.0)), band((400.0, 410.0, 480.0, 500.0))]
}

/// The additive release printer's lamp that exposes `density` to `target` (`releasePrinterLamp`).
fn release_lamp(density: V3, stock: &Stock, sens: &[Spd; 3], target: V3, gain: V3) -> Spd {
    let beams = release_beams();
    let off = film_offset(stock);
    let resp: [V3; 3] = std::array::from_fn(|b| paper_exposure(density, &stock.dyes, &beams[b], sens, 0.0, off.as_ref()));
    let norms: V3 = std::array::from_fn(|b| resp[b][0].max(resp[b][1]).max(resp[b][2]).max(1e-12));
    let cols: [V3; 3] = std::array::from_fn(|b| resp[b].map(|v| v / norms[b]));
    let mut lights = [1.0f32; 3];
    let mut res: V3 = std::array::from_fn(|k| cols[0][k] + cols[1][k] + cols[2][k] - target[k]);
    for _ in 0..64 {
        for c in 0..3 {
            let next = (lights[c] - dot(cols[c], res) / dot(cols[c], cols[c]).max(1e-12)).max(0.0);
            for (k, r) in res.iter_mut().enumerate() {
                *r += cols[c][k] * (next - lights[c]);
            }
            lights[c] = next;
        }
    }
    let w: V3 = std::array::from_fn(|c| lights[c] / norms[c] * gain[c]);
    std::array::from_fn(|i| beams[0][i] * w[0] + beams[1][i] * w[1] + beams[2][i] * w[2])
}

/// The print side of a stock on a medium: what the develop kernel's density turns into.
pub struct Output {
    /// Film activation (0..1 of each record's density range) to: the relative log paper exposure (a print), linear
    /// Display P3 (direct view, negative) or the scan's relative printing density (Cineon).
    pub film: Lut3,
    /// The paper stage of a print or scan.
    pub paper: Option<PaperStage>,
    /// Monochrome: the three channels averaged.
    pub mono: bool,
    /// Code values rather than light (Cineon).
    pub code_values: bool,
    /// A transparency's SDR highlight shoulder knee (fotufilm's `transparencyShoulderKnee`).
    pub knee: Option<f32>,
}

pub struct PaperStage {
    pub curves: [Curve; 3],
    /// The curves tabulated (`develop::Table`).
    pub tables: [super::develop::Table; 3],
    pub mid: V3,
    pub ranges: V3,
    /// Paper activation to linear Display P3 (or Cineon signal).
    pub lut: std::sync::Arc<Lut3>,
}

/// The printer-light gains of `points` (25 = the aim; each point is 0.025 log exposure on its beam).
pub fn beam_gain(points: V3) -> V3 {
    points.map(|p| 10f32.powf((p.clamp(1.0, 50.0) - 25.0) * 0.025))
}

/// A print's paper-activation table, shared by every stock on that paper and light.
pub fn paper_lut(paper: Paper, mono: bool, light: Option<Spd>) -> Lut3 {
    let p = paper.data();
    let r = receiver(&p, mono, light.unwrap_or_else(|| reference_light(&p)));
    let ranges: V3 = std::array::from_fn(|c| print_curves(&p, mono)[c].range());
    Lut3::build(DIM, |a| r.rgb(std::array::from_fn(|c| a[c] * ranges[c])))
}

fn density_lut(stock: &Stock, f: impl Fn(V3) -> V3 + Sync) -> Lut3 {
    let lo: V3 = std::array::from_fn(|l| stock.curves[l].d_min);
    let range: V3 = std::array::from_fn(|l| stock.curves[l].range());
    Lut3::build(DIM, |p| f(std::array::from_fn(|l| lo[l] + p[l] * range[l])))
}

/// The film table of `stock` printed on `paper` (`buildTables`' printing branch, a negative): the relative log energy
/// each paper record receives against the stock's mid-grey.
pub fn print_film_lut(stock: &Stock, paper: Paper, lights: V3) -> Lut3 {
    let p = paper.data();
    let off = film_offset(stock);
    let mid: V3 = std::array::from_fn(|l| stock.developed(l, 0.0));
    let (lamp, mid_energy) = if p.projected {
        let mids = midpoints(&p, stock.monochrome);
        let curves = print_curves(&p, stock.monochrome);
        let reference: V3 = std::array::from_fn(|c| curves[c].log_exposure(if p.above_minimum { curves[c].d_min + 1.0 } else { 1.0 }));
        let aim: V3 = std::array::from_fn(|c| 10f32.powf(mids[c] - reference[c]));
        let raw = release_lamp(mid, stock, &p.sensitivity, aim, [1.0; 3]);
        let peak = raw.iter().cloned().fold(0.0f32, f32::max).max(1e-12);
        let gain = beam_gain(lights);
        let lamp = if gain == [1.0; 3] { raw } else { release_lamp(mid, stock, &p.sensitivity, aim, gain) };
        (lamp.map(|v| v / peak), aim.map(|v| v / peak))
    } else {
        let lamp = spectral::enlarger_3200k();
        let e = paper_exposure(mid, &stock.dyes, &lamp, &p.sensitivity, 0.0, off.as_ref());
        (lamp, e)
    };
    density_lut(stock, |d| {
        let e = paper_exposure(d, &stock.dyes, &lamp, &p.sensitivity, 0.0, off.as_ref());
        std::array::from_fn(|c| (e[c].max(1e-12) / mid_energy[c].max(1e-12)).log10())
    })
}

/// A transparency viewed directly (`buildTables`' direct-view branch), `ev` stops brighter.
pub fn direct_film_lut(stock: &Stock, ev: f32) -> Lut3 {
    let basis = Basis::new(stock);
    let off = film_offset(stock);
    let rgb = |d: V3| spectral::to_p3(&transmission(basis.apply(d), &stock.dyes, 0.0, off.as_ref()));
    let balance = reversal_balance(stock, &basis).map(|b| b * ev.exp2());
    density_lut(stock, |d| {
        let v = rgb(d);
        std::array::from_fn(|c| (v[c] * balance[c]).max(0.0))
    })
}

/// The developed negative on a light box, its clear base at 0.9 in its brightest channel (`negativeViewing`).
pub fn negative_film_lut(stock: &Stock) -> Lut3 {
    let off = film_offset(stock);
    let rgb = |d: V3| spectral::to_p3(&transmission(d, &stock.dyes, 0.0, off.as_ref()));
    let base = rgb(std::array::from_fn(|l| stock.curves[l].d_min));
    let divisor = base[0].max(base[1]).max(base[2]).max(1e-6) / 0.9;
    density_lut(stock, |d| rgb(d).map(|v| (v / divisor).max(0.0)))
}

/// SMPTE RP 180 printing-density bands of a telecine scanner (`SpectralGrid.telecineSensitivity`).
fn telecine_bands() -> [Spd; 3] {
    let place = |at: usize, v: &[f32]| -> Spd {
        let mut s = [0.0f32; N];
        s[at..at + v.len()].copy_from_slice(v);
        s
    };
    spectral::normalize_sensitivities(&[
        place(
            45,
            &[
                0.0005, 0.0010, 0.0094, 0.0177, 0.0545, 0.0913, 0.1568, 0.2223, 0.3570, 0.4917, 0.6592, 0.8267, 0.9133, 1.0000, 0.8969, 0.7937,
                0.6212, 0.4487, 0.3197, 0.1907, 0.1330, 0.0752, 0.0425, 0.0097, 0.0049,
            ],
        ),
        place(
            17,
            &[
                0.0003, 0.0005, 0.0008, 0.0012, 0.0030, 0.0049, 0.0208, 0.0366, 0.1540, 0.2714, 0.4933, 0.7152, 0.8576, 1.0000, 0.9389, 0.8779,
                0.6682, 0.4584, 0.2950, 0.1317, 0.0698, 0.0079, 0.0052, 0.0025, 0.0019, 0.0013, 0.0006,
            ],
        ),
        place(
            0,
            &[
                0.0052, 0.0340, 0.0628, 0.1160, 0.1692, 0.2917, 0.4141, 0.5883, 0.7625, 0.8812, 1.0000, 0.9377, 0.8754, 0.7133, 0.5512, 0.4066,
                0.2619, 0.1847, 0.1075, 0.0668, 0.0262, 0.0140, 0.0018, 0.0009,
            ],
        ),
    ])
}

/// The Cineon scan's film table: printing density relative to the stock's mid-grey, under an equal-energy lamp.
pub fn cineon_film_lut(stock: &Stock) -> Lut3 {
    let bands = telecine_bands();
    let lamp = spectral::equal_energy();
    let off = film_offset(stock);
    let mid: V3 = std::array::from_fn(|l| stock.developed(l, 0.0));
    let me = paper_exposure(mid, &stock.dyes, &lamp, &bands, 0.0, off.as_ref());
    density_lut(stock, |d| {
        let e = paper_exposure(d, &stock.dyes, &lamp, &bands, 0.0, off.as_ref());
        std::array::from_fn(|c| (e[c].max(1e-12) / me[c].max(1e-12)).log10())
    })
}

/// Cineon's straight "curve" and its code values (`PrintPaper.cineonLine`, `CineonLog.signal`).
pub fn cineon_line() -> Curve {
    Curve::analytic([0.0, 1.0, -9.0, 0.01, 9.0, 0.01])
}

pub fn cineon_lut() -> Lut3 {
    let range = cineon_line().range();
    Lut3::build(DIM, |a| a.map(|v| (445.0 + -(v * range - 9.0) / 0.002) / 1023.0))
}

/// The density basis a directly viewed stock's records are aligned to (`neutralDensityBasis`).
pub enum Basis {
    Identity,
    Unmix(Unmix),
    Poly([[f32; 4]; 3]),
}

impl Basis {
    pub fn new(stock: &Stock) -> Basis {
        if stock.minimum_density.is_some() {
            return Basis::Identity;
        }
        if stock.reversal && !stock.reflection_print {
            return Basis::Unmix(Unmix::new(&stock.dyes));
        }
        let terms = if stock.reflection_print { 4 } else { 3 };
        let mut normal = [[0.0f64; 16]; 3];
        let mut moment = [[0.0f64; 4]; 3];
        let mut x = -1.5f32;
        while x <= 0.75 + 1e-6 {
            let d: V3 = std::array::from_fn(|l| stock.developed(l, x));
            let neutral = (d[0] + d[1] + d[2]) as f64 / 3.0;
            let w = 10f64.powf(-neutral);
            for l in 0..3 {
                let v = d[l] as f64;
                let t = [1.0, v, v * v, v * v * v];
                for r in 0..terms {
                    for c in 0..terms {
                        normal[l][r * 4 + c] += w * t[r] * t[c];
                    }
                    moment[l][r] += w * t[r] * neutral;
                }
            }
            x += 0.025;
        }
        Basis::Poly(std::array::from_fn(|l| gauss(normal[l], moment[l], terms).unwrap_or([0.0, 1.0, 0.0, 0.0])))
    }

    pub fn apply(&self, d: V3) -> V3 {
        match self {
            Basis::Identity => d,
            Basis::Unmix(u) => u.amounts(d),
            Basis::Poly(c) => std::array::from_fn(|l| {
                let v = d[l];
                (c[l][0] + c[l][1] * v + c[l][2] * v * v + c[l][3] * v * v * v).max(0.0)
            }),
        }
    }
}

fn gauss(mut a: [f64; 16], mut b: [f64; 4], n: usize) -> Option<[f32; 4]> {
    for col in 0..n {
        let mut pivot = col;
        for row in col + 1..n {
            if a[row * 4 + col].abs() > a[pivot * 4 + col].abs() {
                pivot = row;
            }
        }
        if a[pivot * 4 + col].abs() <= 1e-12 {
            return None;
        }
        if pivot != col {
            for k in 0..n {
                a.swap(col * 4 + k, pivot * 4 + k);
            }
            b.swap(col, pivot);
        }
        for row in col + 1..n {
            let f = a[row * 4 + col] / a[col * 4 + col];
            for k in col..n {
                a[row * 4 + k] -= f * a[col * 4 + k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = [0.0f64; 4];
    for row in (0..n).rev() {
        let mut s = b[row];
        for k in row + 1..n {
            s -= a[row * 4 + k] * x[k];
        }
        x[row] = s / a[row * 4 + row];
    }
    Some(x.map(|v| v as f32))
}

/// The gains that show a directly viewed stock's mid-grey at 18% (`reversalBalance`).
pub fn reversal_balance(stock: &Stock, basis: &Basis) -> V3 {
    let off = film_offset(stock);
    let rgb = |d: V3| spectral::to_p3(&transmission(basis.apply(d), &stock.dyes, 0.0, off.as_ref()));
    let mid_d: V3 = std::array::from_fn(|l| stock.developed(l, 0.0));
    let mut raw = rgb(mid_d);
    if !stock.reflection_print {
        // What the 33^3 table interpolates at mid-grey, so the balance holds through the table.
        let ranges: V3 = std::array::from_fn(|l| stock.curves[l].range().max(1e-6));
        let q: V3 = std::array::from_fn(|l| ((mid_d[l] - stock.curves[l].d_min) / ranges[l]).clamp(0.0, 1.0) * (DIM - 1) as f32);
        let o: [usize; 3] = std::array::from_fn(|l| (q[l] as usize).min(DIM - 2));
        let mut v = Vec::with_capacity(8);
        for z in 0..2 {
            for y in 0..2 {
                for x in 0..2 {
                    let off3 = [x, y, z];
                    let d: V3 = std::array::from_fn(|l| stock.curves[l].d_min + (o[l] + off3[l]) as f32 / (DIM - 1) as f32 * ranges[l]);
                    v.push(rgb(d).map(|c| c.max(0.0)));
                }
            }
        }
        raw = Lut3 { d: 2, v }.sample(std::array::from_fn(|l| q[l] - o[l] as f32));
    }
    let balance: V3 = raw.map(|c| 0.18 / c.max(1e-6));
    if !stock.reflection_print {
        return balance;
    }
    let white = rgb(std::array::from_fn(|l| stock.curves[l].d_min));
    let w = spectral::LUMA_P3;
    let level = w[0] * white[0] * balance[0] + w[1] * white[1] * balance[1] + w[2] * white[2] * balance[2];
    balance.map(|b| b / level.max(1e-6))
}
