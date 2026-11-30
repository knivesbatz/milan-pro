//! Film profiles: reading them, their characteristic curves, development (push/pull) and ageing.
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: `FilmStockPack.swift`'s decoding, `CharacteristicCurve.swift`,
//! `SampledCharacteristicCurve.swift`, `FilmStock.swift` (grain laws, granularity anchor), `PushPull.swift` and
//! `ExpiredFilm.swift` rewritten in Rust over serde_json; only the fields Film Emulation renders are read.
//!
//! The 47 profiles themselves are data files under CC BY-SA 4.0 (`assets/film-profiles/`, installed beside the app);
//! the three synthetic examples (`examples/`) are fotufilm's Apache-2.0 test stocks.
use serde_json::Value;
use super::spectral::{self, N, Spd};

/// One additional emulsion population (`CharacteristicCurveComponent`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Component {
    pub gamma: f32,
    pub toe: f32,
    pub toe_width: f32,
    pub shoulder: f32,
    pub shoulder_width: f32,
}

pub fn softplus(x: f32) -> f32 {
    if x > 20.0 {
        x
    } else if x < -20.0 {
        x.exp()
    } else {
        x.exp().ln_1p()
    }
}

impl Component {
    fn density(&self, x: f32) -> f32 {
        let t = self.toe_width * softplus((x - self.toe) / self.toe_width);
        let s = self.shoulder_width * softplus((x - self.shoulder) / self.shoulder_width);
        self.gamma * (t - s).max(0.0).min(self.shoulder - self.toe)
    }
    fn range(&self) -> f32 {
        self.gamma * (self.shoulder - self.toe)
    }
}

/// A sampled density record, C1 Hermite through every sample (`SampledCharacteristicCurve`).
#[derive(Clone, Debug, PartialEq)]
pub struct Sampled {
    pub x: Vec<f32>,
    pub d: Vec<f32>,
    pub m: Vec<f32>,
    /// The highest density sampled.
    pub max: f32,
}

impl Sampled {
    pub fn new(x: Vec<f32>, d: Vec<f32>) -> Option<Sampled> {
        let n = x.len();
        if n < 2 || d.len() != n || x.windows(2).any(|w| w[0] >= w[1]) || !x.iter().chain(&d).all(|v| v.is_finite()) {
            return None;
        }
        let mut m = vec![0.0f32; n];
        for i in 1..n - 1 {
            let h0 = x[i] as f64 - x[i - 1] as f64;
            let h1 = x[i + 1] as f64 - x[i] as f64;
            let d0 = (d[i] as f64 - d[i - 1] as f64) / h0;
            let d1 = (d[i + 1] as f64 - d[i] as f64) / h1;
            if d0 * d1 > 0.0 {
                let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
                m[i] = ((w0 + w1) / (w0 / d0 + w1 / d1)) as f32;
            }
        }
        let max = d.iter().cloned().fold(f32::MIN, f32::max);
        Some(Sampled { x, d, m, max })
    }

    pub fn value(&self, x: f32) -> f32 {
        let n = self.x.len();
        if x <= self.x[0] {
            return self.d[0];
        }
        if x >= self.x[n - 1] {
            return self.d[n - 1];
        }
        let (mut lo, mut hi) = (0, n - 1);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if self.x[mid] <= x { lo = mid } else { hi = mid }
        }
        let h = self.x[hi] - self.x[lo];
        let t = ((x - self.x[lo]) / h).clamp(0.0, 1.0);
        let delta = self.d[hi] - self.d[lo];
        let (a, b) = (h * self.m[lo], h * self.m[hi]);
        self.d[lo] + t * (a + t * (3.0 * delta - 2.0 * a - b + t * (-2.0 * delta + a + b)))
    }
}

/// A Hurter-Driffield curve: density against log10 exposure, mid-grey at 0 (`CharacteristicCurve`).
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub d_min: f32,
    pub gamma: f32,
    pub toe: f32,
    pub toe_width: f32,
    pub shoulder: f32,
    pub shoulder_width: f32,
    pub secondary: Option<Component>,
    pub sampled: Option<Sampled>,
}

impl Curve {
    pub fn analytic(p: [f32; 6]) -> Curve {
        Curve { d_min: p[0], gamma: p[1], toe: p[2], toe_width: p[3], shoulder: p[4], shoulder_width: p[5], secondary: None, sampled: None }
    }

    pub fn d_max(&self) -> f32 {
        if let Some(s) = &self.sampled {
            return s.max;
        }
        self.d_min + self.gamma * (self.shoulder - self.toe) + self.secondary.map_or(0.0, |c| c.range())
    }

    pub fn range(&self) -> f32 {
        self.d_max() - self.d_min
    }

    pub fn density(&self, x: f32) -> f32 {
        if let Some(s) = &self.sampled {
            return s.value(x);
        }
        let t = self.toe_width * softplus((x - self.toe) / self.toe_width);
        let s = self.shoulder_width * softplus((x - self.shoulder) / self.shoulder_width);
        self.d_min + self.gamma * (t - s).max(0.0).min(self.shoulder - self.toe) + self.secondary.map_or(0.0, |c| c.density(x))
    }

    /// An exposure giving `target` density, by bisection (`CharacteristicCurve.logExposure(density:)`).
    pub fn log_exposure(&self, target: f32) -> f32 {
        let mut lo = self.sampled.as_ref().map_or(self.toe - 6.0, |s| s.x[0]);
        let mut hi = self.sampled.as_ref().map_or(self.shoulder + 6.0, |s| s.x[s.x.len() - 1]);
        if let Some(s) = &self.sampled {
            if target > s.d[s.d.len() - 1] {
                let Some(upper) = s.d.iter().position(|&v| v >= target) else {
                    let peak = (0..s.d.len()).max_by(|&a, &b| s.d[a].total_cmp(&s.d[b])).unwrap_or(0);
                    return s.x[peak];
                };
                if upper == 0 {
                    return s.x[0];
                }
                lo = s.x[upper - 1];
                hi = s.x[upper];
            }
        }
        for _ in 0..60 {
            let mid = (lo + hi) / 2.0;
            if self.density(mid) < target { lo = mid } else { hi = mid }
        }
        (lo + hi) / 2.0
    }

    /// The curve after `lost` log exposure of speed loss and `fog` added density (`ExpiredFilm`).
    fn aged(&mut self, lost: f32, fog: f32) {
        self.toe += lost;
        self.shoulder += lost;
        self.d_min += fog;
        if let Some(s) = &mut self.sampled {
            s.x.iter_mut().for_each(|v| *v += lost);
            s.d.iter_mut().for_each(|v| *v += fog);
            s.max += fog;
        }
    }
}

/// Which granularity-against-density law the emulsion obeys (`GrainDensityLaw`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrainLaw {
    DyeCloud,
    Silver,
    Selwyn,
    Reversal,
}

/// A published development condition (`FilmDevelopmentCondition`): what a push or pull replaces.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub label: String,
    pub stops: f32,
    pub curves: Vec<Curve>,
    pub grain_strength: Option<f32>,
    pub grain_size_mm: Option<f32>,
    pub grain_layer_weights: Option<[f32; 3]>,
    pub grain_fog: Option<f32>,
    pub coupler_scale: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stock {
    pub id: String,
    pub name: String,
    pub schema: u32,
    pub native_format: Option<String>,
    pub native_print: Option<String>,
    pub reference_kelvin: f32,
    pub sensitivity: [Spd; 3],
    pub dyes: [Spd; 3],
    pub minimum_density: Option<Spd>,
    pub curves: [Curve; 3],
    pub emulsion_diffusion_mm: [f32; 3],
    pub inhibition: [[f32; 3]; 3],
    pub release_gamma: [f32; 3],
    pub release_kappa: [f32; 3],
    pub coupler_diffusion_mm: f32,
    pub coupler_scale: f32,
    pub adjacency_strength: f32,
    pub adjacency_radius_mm: f32,
    pub grain_strength: f32,
    pub grain_size_mm: f32,
    pub grain_weights: [f32; 3],
    pub grain_correlation: f32,
    pub grain_size_ratio: [f32; 3],
    pub grain_law: GrainLaw,
    pub grain_profile: [[f32; 6]; 3],
    pub grain_reversal_profile: [f32; 2],
    pub grain_fog: f32,
    pub granularity_gross: bool,
    pub halation_strength: [f32; 3],
    pub halation_look: f32,
    pub halation_haze_mm: f32,
    pub halation_matrix: Option<[[f32; 3]; 3]>,
    pub monochrome: bool,
    pub reversal: bool,
    pub reflection_print: bool,
    pub conditions: Vec<Condition>,
}

/// fotufilm's Vision3-family granularity shape (`FilmStockDefaults.grainDensityRecords`).
#[allow(clippy::approx_constant)] // fitted coefficients, not 1/pi
pub const DEFAULT_GRAIN_PROFILE: [[f32; 6]; 3] =
    [[20.0, 0.3373, 0.2629, 0.8187, 1.1811, 0.3212], [20.0, 0.3583, 0.3183, 1.6514, 1.4856, 0.3631], [20.0, 0.1069, 0.5457, 4.2644, 1.38, 0.3446]];

fn f(v: &Value) -> Option<f32> {
    v.as_f64().map(|x| x as f32)
}

fn vec_f(v: &Value) -> Option<Vec<f32>> {
    v.as_array()?.iter().map(f).collect()
}

fn arr3(v: &Value) -> Option<[f32; 3]> {
    let a = vec_f(v)?;
    (a.len() == 3).then(|| [a[0], a[1], a[2]])
}

fn spd(v: &Value) -> Option<Spd> {
    let a = vec_f(v)?;
    (a.len() == N).then(|| std::array::from_fn(|i| a[i]))
}

fn spd3(v: &Value) -> Option<[Spd; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([spd(&a[0])?, spd(&a[1])?, spd(&a[2])?])
}

fn mat3(v: &Value) -> Option<[[f32; 3]; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([arr3(&a[0])?, arr3(&a[1])?, arr3(&a[2])?])
}

fn curve(v: &Value) -> Option<Curve> {
    let g = |k: &str| f(&v[k]);
    let secondary = v.get("secondary").and_then(|s| {
        Some(Component {
            gamma: f(&s["gamma"])?,
            toe: f(&s["toe"])?,
            toe_width: f(&s["toeWidth"])?,
            shoulder: f(&s["shoulder"])?,
            shoulder_width: f(&s["shoulderWidth"])?,
        })
    });
    let sampled = v.get("sampled").and_then(|s| Sampled::new(vec_f(&s["logExposure"])?, vec_f(&s["density"])?));
    Some(Curve {
        d_min: g("dMin")?,
        gamma: g("gamma")?,
        toe: g("toe")?,
        toe_width: g("toeWidth")?,
        shoulder: g("shoulder")?,
        shoulder_width: g("shoulderWidth")?,
        secondary,
        sampled,
    })
}

fn curves3(v: &Value) -> Option<[Curve; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([curve(&a[0])?, curve(&a[1])?, curve(&a[2])?])
}

impl Stock {
    /// A profile from its JSON (fotufilm's pack schema, or the compact copy Milan ships).
    pub fn parse(text: &str) -> Option<Stock> {
        let v: Value = serde_json::from_str(text).ok()?;
        let sp = &v["spectral"];
        let kind = sp["kind"].as_str()?;
        let family = sp["dyeFamily"].as_str().unwrap_or("kodakNegative");
        let (mut sensitivity, dyes, minimum) = match kind {
            "separatedBase" => (spd3(&sp["layerSensitivity"])?, spd3(&sp["imageDyeDensity"])?, Some(spd(&sp["minimumDensity"])?)),
            "samples" => (spd3(&sp["layerSensitivity"])?, spd3(&sp["imageDyeDensity"])?, None),
            "measured" => {
                let raw = spd3(&sp["layerSensitivity"])?;
                let tailed = raw.map(|l| spectral::continued_tails(&l));
                (spectral::normalize_sensitivities(&tailed), spectral::dyes(family), None)
            }
            "color" => {
                let peaks = arr3(&sp["peaksNM"])?;
                let widths = sp.get("widthsNM").and_then(arr3).unwrap_or([58.0, 46.0, 42.0]);
                let layers: [Spd; 3] = std::array::from_fn(|l| {
                    let w = widths[l];
                    let left = w * if l == 0 { 0.54 } else { 0.62 };
                    let right = w * match l {
                        0 => 0.32,
                        2 => 0.62,
                        _ => 0.78,
                    };
                    spectral::asymmetric_gaussian(peaks[l], left, right)
                });
                (spectral::normalize_sensitivities(&layers), spectral::dyes(family), None)
            }
            "monochrome" => {
                let w = arr3(&sp["rgbWeights"])?;
                let (centres, widths) = ([610.0, 545.0, 445.0], [68.0, 62.0, 58.0]);
                let mut r = [0.0f32; N];
                for c in 0..3 {
                    let band = spectral::asymmetric_gaussian(centres[c], widths[c], widths[c]);
                    for i in 0..N {
                        r[i] += w[c] * band[i];
                    }
                }
                (spectral::normalize_sensitivities(&[r, r, r]), spectral::dyes("monochrome"), None)
            }
            _ => return None,
        };
        if let Some(share) = f(&v["sensitivityFloor"]).filter(|s| *s > 0.0) {
            for l in sensitivity.iter_mut() {
                let floor = share * l.iter().cloned().fold(0.0, f32::max);
                l.iter_mut().for_each(|x| *x = x.max(floor));
            }
        }
        let monochrome = v["isMonochrome"].as_bool().unwrap_or(false);
        let reversal = v["isReversal"].as_bool().unwrap_or(false);
        let law = match v["grainDensityLaw"].as_i64() {
            Some(1) => GrainLaw::Silver,
            Some(2) => GrainLaw::Selwyn,
            Some(3) => GrainLaw::Reversal,
            Some(_) => GrainLaw::DyeCloud,
            None if monochrome => GrainLaw::Silver,
            None if reversal => GrainLaw::Reversal,
            None => GrainLaw::DyeCloud,
        };
        let pad = |r: Vec<f32>| -> Option<[f32; 6]> {
            match r.len() {
                3 => Some([r[0], r[1], r[2], 0.0, 1.0, 0.3]),
                6 => Some([r[0], r[1], r[2], r[3], r[4], r[5]]),
                _ => None,
            }
        };
        let grain_profile = (|| -> Option<[[f32; 6]; 3]> {
            let a = v["grainDensityProfile"].as_array()?;
            if a.first()?.is_array() {
                if a.len() != 3 {
                    return None;
                }
                Some([pad(vec_f(&a[0])?)?, pad(vec_f(&a[1])?)?, pad(vec_f(&a[2])?)?])
            } else {
                let r = pad(vec_f(&v["grainDensityProfile"])?)?;
                Some([r, r, r])
            }
        })()
        .unwrap_or(DEFAULT_GRAIN_PROFILE);
        let conditions = v["development"]["conditions"]
            .as_array()
            .map(|cs| {
                cs.iter()
                    .filter_map(|c| {
                        Some(Condition {
                            label: c["label"].as_str().unwrap_or("").to_string(),
                            stops: f(&c["stops"])?,
                            curves: curves3(&c["curves"])?.to_vec(),
                            grain_strength: f(&c["grainStrength"]),
                            grain_size_mm: f(&c["grainSizeMM"]),
                            grain_layer_weights: arr3(&c["grainLayerWeights"]),
                            grain_fog: f(&c["grainFogDensity"]),
                            coupler_scale: f(&c["couplerScale"]),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Stock {
            id: v["id"].as_str()?.to_string(),
            name: v["name"].as_str()?.to_string(),
            schema: v["schemaVersion"].as_u64().unwrap_or(1) as u32,
            native_format: v["nativeFormatID"].as_str().map(str::to_string),
            native_print: v["nativePrintMedium"].as_str().map(str::to_string),
            reference_kelvin: f(&v["referenceIlluminantKelvin"]).unwrap_or(5500.0),
            sensitivity,
            dyes,
            minimum_density: minimum,
            curves: curves3(&v["curves"])?,
            emulsion_diffusion_mm: arr3(&v["emulsionDiffusionMM"]).unwrap_or([0.0; 3]),
            inhibition: mat3(&v["couplerInhibition"]).unwrap_or([[0.0; 3]; 3]),
            release_gamma: arr3(&v["couplerReleaseGamma"]).unwrap_or([1.0; 3]),
            release_kappa: arr3(&v["couplerReleaseKappa"]).unwrap_or([1.0; 3]),
            coupler_diffusion_mm: f(&v["couplerDiffusionMM"]).unwrap_or(0.0),
            coupler_scale: 1.0,
            adjacency_strength: f(&v["adjacencyStrength"]).unwrap_or(0.0),
            adjacency_radius_mm: f(&v["adjacencyRadiusMM"]).unwrap_or(0.0),
            grain_strength: f(&v["grainStrength"]).unwrap_or(0.0),
            grain_size_mm: f(&v["grainSizeMM"]).unwrap_or(0.005),
            grain_weights: arr3(&v["grainLayerWeights"]).unwrap_or([1.0; 3]),
            grain_correlation: f(&v["grainLumaCorrelation"]).unwrap_or(0.0),
            grain_size_ratio: arr3(&v["grainLayerSizeRatio"]).map(|r| r.map(|x| x.max(0.05))).unwrap_or([1.0; 3]),
            grain_law: law,
            grain_profile,
            grain_reversal_profile: vec_f(&v["grainReversalProfile"]).filter(|r| r.len() == 2).map_or([1.1, 3.0], |r| [r[0], r[1]]),
            grain_fog: f(&v["grainFogDensity"]).unwrap_or(0.03),
            granularity_gross: match v["granularityReadDensity"].as_str() {
                Some("gross") => true,
                Some(_) => false,
                None => reversal,
            },
            halation_strength: arr3(&v["halationStrength"]).unwrap_or([0.0; 3]),
            halation_look: f(&v["halationLookScale"]).unwrap_or(1.0),
            halation_haze_mm: f(&v["halationHazeMM"]).unwrap_or(0.0),
            halation_matrix: mat3(&v["halationReturnMatrix"]),
            monochrome,
            reversal,
            reflection_print: v["isReflectionPrint"].as_bool().unwrap_or(false),
            conditions,
        })
    }

    /// Density this stock develops at `x` in layer `l`, complemented for a reversal (`developedDensity`).
    pub fn developed(&self, l: usize, x: f32) -> f32 {
        let c = &self.curves[l];
        let formed = c.density(x);
        if self.reversal { c.d_min + c.d_max() - formed } else { formed }
    }

    /// The roll after the published development condition nearest `stops` (within half a stop; under a third of a
    /// stop is the reference process). A stock with no published condition there stays as it is: fotufilm offers
    /// only the measured conditions, and never makes one up from the reference curve.
    pub fn pushed(&self, stops: f32) -> Stock {
        let near = |c: &&Condition| (c.stops - stops).abs();
        let found = self.conditions.iter().filter(|c| near(c) <= 0.5).min_by(|a, b| near(a).total_cmp(&near(b)));
        let Some(c) = found.filter(|_| stops.abs() >= 1.0 / 3.0) else {
            return self.clone();
        };
        let mut s = self.clone();
        if let [r, g, b] = &c.curves[..] {
            s.curves = [r.clone(), g.clone(), b.clone()];
        }
        if let Some(v) = c.grain_strength {
            s.grain_strength = v;
        }
        if let Some(v) = c.grain_size_mm {
            s.grain_size_mm = v;
        }
        if let Some(v) = c.grain_layer_weights {
            s.grain_weights = v;
        }
        if let Some(v) = c.grain_fog {
            s.grain_fog = v;
        }
        if let Some(v) = c.coupler_scale {
            s.coupler_scale = v;
        }
        s
    }

    /// The roll after `years` of storage (`FilmStock.expired(years:)`).
    pub fn expired(&self, years: f32) -> Stock {
        if years <= 0.0 {
            return self.clone();
        }
        const WEIGHTS: [f32; 3] = [0.7, 1.0, 1.3];
        const FOG_PER_STOP: f32 = 0.08;
        let mut s = self.clone();
        let decades = years / 10.0;
        let per_stop = 2f32.log10();
        let mut fog_total = 0.0;
        for (l, weight) in WEIGHTS.iter().enumerate() {
            let lost = decades * weight;
            let fog = FOG_PER_STOP * lost;
            fog_total += fog;
            s.curves[l].aged(lost * per_stop, fog);
            if let Some(min) = &mut s.minimum_density {
                let dye = &self.dyes[l];
                let masked = fog.min(FOG_PER_STOP * 3.0 * weight);
                let spent = fog - masked;
                for i in 0..N {
                    min[i] = (min[i] + masked * dye[i] + spent * dye[i].max(0.0)).max(0.0);
                }
            }
        }
        s.grain_strength *= 1.0 + fog_total / 3.0;
        s.grain_fog += fog_total / 3.0;
        s
    }

    /// The density above base the published granularity is read at (`granularityAnchorDensity`).
    pub fn granularity_anchor(&self, l: usize) -> f32 {
        let c = &self.curves[l];
        let net = if self.granularity_gross { 1.0 - c.d_min } else { 1.0 };
        let range = c.range();
        if range <= 0.0 {
            return 0.5;
        }
        net.max(0.05 * range).min(0.9 * range)
    }

    /// Expected dye-cloud clumps per mm^2 (`grainClumpsPerMM2`).
    pub fn clumps_per_mm2(&self) -> f32 {
        let anchor = self.granularity_anchor(1) + self.grain_fog;
        let coverage = (1.0 - 10f32.powf(-anchor.max(1e-3))).clamp(1e-4, 0.99);
        -(1.0 - coverage).ln() / (std::f32::consts::PI * self.grain_size_mm * self.grain_size_mm)
    }

    /// Granularity variance at density `d` under the stock's law, unnormalised.
    fn grain_variance(&self, l: usize, d: f32) -> f32 {
        match self.grain_law {
            GrainLaw::DyeCloud => {
                let r = &self.grain_profile[l];
                let (toe, decay, width) = (r[1].max(1e-4), r[2].max(1e-4), r[5].max(1e-4));
                let off = (d - r[4]) / width;
                (1.0 - (-d / toe).exp()) * (1.0 + r[0] * (-d / decay).exp() + r[3] * (-0.5 * off * off).exp())
            }
            GrainLaw::Silver => d * 10f32.powf(0.21004 * d + 0.06114 * d * d),
            GrainLaw::Selwyn => d,
            GrainLaw::Reversal => {
                let p = (d / self.grain_reversal_profile[1].max(1e-4)).powf(2.0 * self.grain_reversal_profile[0]);
                p / (1.0 + p)
            }
        }
    }

    /// Granularity at `net` density relative to the read density (`grainDensityModulation`).
    pub fn grain_modulation(&self, l: usize, net: f32) -> f32 {
        let anchor = self.granularity_anchor(l) + self.grain_fog;
        let here = net.max(0.0) + self.grain_fog;
        let floor = if self.grain_law == GrainLaw::Reversal { 1e-20 } else { 1e-6 };
        let ratio = if self.grain_law == GrainLaw::Selwyn {
            here / anchor.max(1e-4)
        } else {
            self.grain_variance(l, here) / self.grain_variance(l, anchor).max(floor)
        };
        ratio.max(0.0).sqrt()
    }
}

/// A profile shipped beside the app, or None when the folder or the file is missing.
pub fn load(id: &str) -> Option<Stock> {
    if let Some(e) = EXAMPLES.iter().find(|e| e.0 == id) {
        return Stock::parse(e.1);
    }
    for dir in profile_dirs() {
        if let Ok(text) = std::fs::read_to_string(dir.join(format!("{id}.json"))) {
            return Stock::parse(&text);
        }
    }
    None
}

/// Where the profiles are looked for: `MILAN_FILM_PROFILES`, the `film-profiles` folder beside the executable (the
/// installer puts them there), and the source tree's `assets/film-profiles` (a development build, the tests).
pub fn profile_dirs() -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::var_os("MILAN_FILM_PROFILES") {
        v.push(d.into());
    }
    if let Some(d) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("film-profiles"))) {
        v.push(d);
    }
    v.push(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("film-profiles"));
    v
}

/// fotufilm's synthetic example stocks (Apache-2.0, `examples/NOTICE.txt`), always available.
pub const EXAMPLES: [(&str, &str); 3] = [
    ("example-negative-400", include_str!("examples/example-negative-400.json")),
    ("example-reversal-64", include_str!("examples/example-reversal-64.json")),
    ("example-monochrome-100", include_str!("examples/example-monochrome-100.json")),
];
