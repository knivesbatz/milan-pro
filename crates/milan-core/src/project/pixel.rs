//! R40b: Project Properties › Video's pixel format and colour rows, as VEGAS Pro 15-23 has them: Pixel format, HDR
//! Mode, Compositing gamma, ACES version, ACES color space and View transform. An 8-bit project has them all at their
//! defaults and saves none of them (`PixelSettings::is_8bit`), so its file is as before R40b.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Pixel format. VEGAS's "8-bit" (Milan Pro's pipeline until R40b), and its two 32-bit floating point formats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    #[default]
    Bit8,
    /// 32-bit floating point (video levels): the 8-bit project's levels and look at float precision.
    FloatVideo,
    /// 32-bit floating point (full range): linear compositing by default, ACES view transforms and HDR.
    FloatFull,
}

impl PixelFormat {
    pub const ALL: [PixelFormat; 3] = [PixelFormat::Bit8, PixelFormat::FloatVideo, PixelFormat::FloatFull];

    pub fn name(self) -> &'static str {
        match self {
            PixelFormat::Bit8 => "8-bit",
            PixelFormat::FloatVideo => "32-bit floating point (video levels)",
            PixelFormat::FloatFull => "32-bit floating point (full range)",
        }
    }
}

/// Compositing gamma: what blending, resampling, dissolves and motion blur work on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gamma {
    /// 2.222: the pixels as video codes them, as in an 8-bit project.
    #[default]
    Video,
    /// 1.000: linear light.
    Linear,
}

impl Gamma {
    pub const ALL: [Gamma; 2] = [Gamma::Video, Gamma::Linear];

    pub fn name(self) -> &'static str {
        match self {
            Gamma::Video => "2.222 (Video)",
            Gamma::Linear => "1.000 (Linear)",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AcesVersion {
    #[default]
    V10,
    V11,
}

impl AcesVersion {
    pub const ALL: [AcesVersion; 2] = [AcesVersion::V10, AcesVersion::V11];

    pub fn name(self) -> &'static str {
        match self {
            AcesVersion::V10 => "1.0",
            AcesVersion::V11 => "1.1",
        }
    }
}

/// ACES color space: the working space while an ACES view transform is on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AcesSpace {
    /// ACES2065-1: AP0 primaries, linear.
    #[default]
    Aces2065,
    /// ACEScg: AP1 primaries, linear.
    AcesCg,
    /// ACEScc: AP1, logarithmic.
    AcesCc,
    /// ACEScct: AP1, logarithmic with a linear toe.
    AcesCct,
}

impl AcesSpace {
    pub const ALL: [AcesSpace; 4] = [AcesSpace::Aces2065, AcesSpace::AcesCg, AcesSpace::AcesCc, AcesSpace::AcesCct];

    pub fn name(self) -> &'static str {
        match self {
            AcesSpace::Aces2065 => "Default (ACES2065-1)",
            AcesSpace::AcesCg => "ACEScg",
            AcesSpace::AcesCc => "ACEScc",
            AcesSpace::AcesCct => "ACEScct",
        }
    }
}

/// View transform (32-bit floating point full range only): how the working picture reaches the display and the
/// render. Off is VEGAS's own: no ACES, the picture as composited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewTransform {
    #[default]
    Off,
    Srgb,
    Rec709,
    /// HDR10: Rec.2020 primaries, SMPTE ST 2084 (PQ), a 1000 cd/m² display.
    Pq1000,
    /// Rec.2020 HLG for a 1000 cd/m² display.
    Hlg1000,
    /// A .cube LUT from the working picture to Rec.709 (`PixelSettings::view_lut`), for an OpenColorIO transform
    /// baked into one.
    Lut,
}

impl ViewTransform {
    pub const ALL: [ViewTransform; 6] =
        [ViewTransform::Off, ViewTransform::Srgb, ViewTransform::Rec709, ViewTransform::Pq1000, ViewTransform::Hlg1000, ViewTransform::Lut];

    pub fn name(self) -> &'static str {
        match self {
            ViewTransform::Off => "Off",
            ViewTransform::Srgb => "sRGB (ACES)",
            ViewTransform::Rec709 => "Rec.709 (ACES)",
            ViewTransform::Pq1000 => "Rec.2020 ST 2084 1000 nits (ACES)",
            ViewTransform::Hlg1000 => "Rec.2020 HLG 1000 nits (ACES)",
            ViewTransform::Lut => "Custom LUT (.cube)",
        }
    }

    pub fn hdr(self) -> HdrMode {
        match self {
            ViewTransform::Pq1000 => HdrMode::Hdr10,
            ViewTransform::Hlg1000 => HdrMode::Hlg,
            _ => HdrMode::Off,
        }
    }
}

/// HDR Mode (VEGAS 18 and later): a shortcut that sets the pixel format, the compositing gamma and the view transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrMode {
    Off,
    Hdr10,
    Hlg,
}

impl HdrMode {
    pub const ALL: [HdrMode; 3] = [HdrMode::Off, HdrMode::Hdr10, HdrMode::Hlg];

    pub fn name(self) -> &'static str {
        match self {
            HdrMode::Off => "Off",
            HdrMode::Hdr10 => "HDR10",
            HdrMode::Hlg => "HLG",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PixelSettings {
    #[serde(deserialize_with = "lenient")]
    pub format: PixelFormat,
    #[serde(deserialize_with = "lenient")]
    pub gamma: Gamma,
    #[serde(deserialize_with = "lenient")]
    pub aces_version: AcesVersion,
    #[serde(deserialize_with = "lenient")]
    pub aces_space: AcesSpace,
    #[serde(deserialize_with = "lenient")]
    pub view: ViewTransform,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_lut: Option<PathBuf>,
}

/// A value this build does not know (a later version's) reads as the default.
fn lenient<'de, D: serde::Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(T::deserialize(serde_json::Value::deserialize(d)?).unwrap_or_default())
}

impl PixelSettings {
    /// Everything at VEGAS's defaults: the 8-bit pipeline, nothing saved.
    pub fn is_8bit(&self) -> bool {
        *self == PixelSettings::default()
    }

    pub fn float(&self) -> bool {
        self.format != PixelFormat::Bit8
    }

    /// The view transform in effect: only full range has one.
    pub fn view(&self) -> ViewTransform {
        if self.format == PixelFormat::FloatFull { self.view } else { ViewTransform::Off }
    }

    /// An ACES view transform (or a LUT) is on: the working space is the ACES color space.
    pub fn aces(&self) -> bool {
        self.view() != ViewTransform::Off
    }

    pub fn hdr(&self) -> HdrMode {
        self.view().hdr()
    }

    /// Pixel format `f`, with the compositing gamma VEGAS switches to with it (full range: 1.000, else 2.222).
    pub fn set_format(&mut self, f: PixelFormat) {
        if f != self.format {
            self.format = f;
            self.gamma = if f == PixelFormat::FloatFull { Gamma::Linear } else { Gamma::Video };
        }
    }

    /// HDR Mode `m`: HDR10 and HLG need 32-bit floating point (full range) with linear compositing and their view
    /// transform; Off leaves the format and goes back to the SDR view (Rec.709) when an HDR one was on.
    pub fn set_hdr(&mut self, m: HdrMode) {
        match m {
            HdrMode::Off if self.view.hdr() != HdrMode::Off => self.view = ViewTransform::Rec709,
            HdrMode::Off => {}
            _ => {
                self.set_format(PixelFormat::FloatFull);
                self.gamma = Gamma::Linear;
                self.view = if m == HdrMode::Hdr10 { ViewTransform::Pq1000 } else { ViewTransform::Hlg1000 };
            }
        }
    }
}

/// R40b: Project Properties › Advanced › Master display: the mastering display (SMPTE ST 2086: its primaries, white
/// point and luminance range) and content light levels (MaxCLL, MaxFALL) an HDR10 render writes as static metadata.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MasterDisplay {
    /// CIE 1931 xy chromaticities of the red, green and blue primaries and of the white point.
    pub red: [f64; 2],
    pub green: [f64; 2],
    pub blue: [f64; 2],
    pub white: [f64; 2],
    /// The display's maximum and minimum luminance, cd/m².
    pub max_luminance: f64,
    pub min_luminance: f64,
    /// MaxCLL and MaxFALL, cd/m²; 0 and 0 write no content light level.
    pub max_cll: u32,
    pub max_fall: u32,
}

const D65: [f64; 2] = [0.3127, 0.3290];

impl MasterDisplay {
    /// A DCI-P3 (D65) mastering display of 1000 cd/m², the usual HDR10 grading monitor.
    pub const P3_D65_1000: MasterDisplay = MasterDisplay {
        red: [0.680, 0.320],
        green: [0.265, 0.690],
        blue: [0.150, 0.060],
        white: D65,
        max_luminance: 1000.0,
        min_luminance: 0.0001,
        max_cll: 1000,
        max_fall: 400,
    };
    /// A Rec.2020 display of 1000 cd/m²: what the HDR10 templates wrote before the setting (R40b).
    pub const BT2020_1000: MasterDisplay = MasterDisplay {
        red: [0.708, 0.292],
        green: [0.170, 0.797],
        blue: [0.131, 0.046],
        white: D65,
        max_luminance: 1000.0,
        min_luminance: 0.0001,
        max_cll: 1000,
        max_fall: 400,
    };
    pub const BT2020_4000: MasterDisplay =
        MasterDisplay { max_luminance: 4000.0, min_luminance: 0.005, max_cll: 4000, max_fall: 1000, ..MasterDisplay::BT2020_1000 };
    /// The presets of the combo, by name.
    pub const PRESETS: [(&'static str, MasterDisplay); 3] = [
        ("P3-D65 1000 nits", MasterDisplay::P3_D65_1000),
        ("BT.2020 1000 nits", MasterDisplay::BT2020_1000),
        ("BT.2020 4000 nits", MasterDisplay::BT2020_4000),
    ];

    /// The project default: a project saved before the setting renders HDR10 with what it wrote then.
    pub fn default_some() -> Option<MasterDisplay> {
        Some(MasterDisplay::BT2020_1000)
    }

    pub fn is_default_some(v: &Option<MasterDisplay>) -> bool {
        *v == MasterDisplay::default_some()
    }

    /// The combo's text for `v`: "None", a preset's name, or "Custom".
    pub fn name(v: Option<&MasterDisplay>) -> &'static str {
        match v {
            None => "None",
            Some(m) => MasterDisplay::PRESETS.iter().find(|p| p.1 == *m).map_or("Custom", |p| p.0),
        }
    }

    /// x265's `master-display`: G(x,y)B(x,y)R(x,y)WP(x,y)L(max,min), chromaticities in 0.00002 and luminance in
    /// 0.0001 cd/m² units (as the HEVC SEI stores them).
    pub fn x265(&self) -> String {
        let c = |v: [f64; 2]| format!("({},{})", (v[0] / 0.00002).round() as u32, (v[1] / 0.00002).round() as u32);
        let l = |v: f64| (v / 0.0001).round() as u64;
        format!("G{}B{}R{}WP{}L({},{})", c(self.green), c(self.blue), c(self.red), c(self.white), l(self.max_luminance), l(self.min_luminance))
    }

    /// SVT-AV1's `mastering-display`: the same order in plain numbers.
    pub fn svt_av1(&self) -> String {
        let c = |v: [f64; 2]| format!("({:.4},{:.4})", v[0], v[1]);
        format!("G{}B{}R{}WP{}L({:.4},{:.4})", c(self.green), c(self.blue), c(self.red), c(self.white), self.max_luminance, self.min_luminance)
    }

    /// Why the values cannot be written: a chromaticity off the xy diagram, or a luminance range that is not one.
    pub fn check(&self) -> Result<(), String> {
        for (name, v) in [("Red", self.red), ("Green", self.green), ("Blue", self.blue), ("White point", self.white)] {
            if !(v[0] > 0.0 && v[1] > 0.0 && v[0] + v[1] <= 1.0) {
                return Err(format!("{name}: x and y are above 0 and add up to 1 at most."));
            }
        }
        if !(1.0..=10_000.0).contains(&self.max_luminance) {
            return Err("The maximum luminance is 1 to 10,000 cd/m².".into());
        }
        if !(self.min_luminance >= 0.0001 && self.min_luminance < self.max_luminance) {
            return Err("The minimum luminance is at least 0.0001 cd/m² and below the maximum.".into());
        }
        if self.max_fall > self.max_cll {
            return Err("MaxFALL (the brightest frame's average) cannot exceed MaxCLL (the brightest pixel).".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vegas_switches_and_old_files() {
        let mut s = PixelSettings::default();
        assert!(s.is_8bit() && !s.float() && s.view() == ViewTransform::Off);
        s.set_format(PixelFormat::FloatFull);
        assert_eq!(s.gamma, Gamma::Linear);
        s.set_format(PixelFormat::FloatVideo);
        assert_eq!(s.gamma, Gamma::Video);
        // A view transform counts in full range only.
        s.view = ViewTransform::Pq1000;
        assert_eq!((s.view(), s.hdr()), (ViewTransform::Off, HdrMode::Off));
        s.set_hdr(HdrMode::Hlg);
        assert_eq!((s.format, s.gamma, s.view(), s.hdr()), (PixelFormat::FloatFull, Gamma::Linear, ViewTransform::Hlg1000, HdrMode::Hlg));
        s.set_hdr(HdrMode::Off);
        assert_eq!((s.view(), s.format), (ViewTransform::Rec709, PixelFormat::FloatFull));
        // Unknown values (a later version's) read as the defaults; a missing block is 8-bit.
        let v: PixelSettings = serde_json::from_str(r#"{"format":"Float64","view":"Pq4000","aces_space":"AcesCct"}"#).unwrap();
        assert_eq!((v.format, v.view, v.aces_space), (PixelFormat::Bit8, ViewTransform::Off, AcesSpace::AcesCct));
        assert!(serde_json::from_str::<PixelSettings>("{}").unwrap().is_8bit());
    }

    /// R40b: the master display presets in x265's and SVT-AV1's notations (the BT.2020 one is what the HDR10 templates
    /// wrote before the setting), their names, the checks, and the project default for files saved before.
    #[test]
    fn master_display_notations() {
        assert_eq!(MasterDisplay::BT2020_1000.x265(), "G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L(10000000,1)");
        assert_eq!(MasterDisplay::P3_D65_1000.x265(), "G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1)");
        assert_eq!(MasterDisplay::BT2020_4000.x265(), "G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L(40000000,50)");
        assert_eq!(MasterDisplay::P3_D65_1000.svt_av1(), "G(0.2650,0.6900)B(0.1500,0.0600)R(0.6800,0.3200)WP(0.3127,0.3290)L(1000.0000,0.0001)");
        assert_eq!(MasterDisplay::name(None), "None");
        assert_eq!(MasterDisplay::name(Some(&MasterDisplay::BT2020_4000)), "BT.2020 4000 nits");
        let custom = MasterDisplay { max_luminance: 600.0, ..MasterDisplay::P3_D65_1000 };
        assert_eq!(MasterDisplay::name(Some(&custom)), "Custom");
        assert!(MasterDisplay::PRESETS.iter().all(|p| p.1.check().is_ok()) && custom.check().is_ok());
        assert!(MasterDisplay { red: [0.8, 0.3], ..custom }.check().unwrap_err().starts_with("Red"));
        assert!(MasterDisplay { min_luminance: 700.0, ..custom }.check().is_err());
        assert!(MasterDisplay { max_fall: 2000, ..custom }.check().unwrap_err().contains("MaxFALL"));
        assert!(MasterDisplay::is_default_some(&MasterDisplay::default_some()) && !MasterDisplay::is_default_some(&None));
    }
}
