// SPDX-License-Identifier: GPL-2.0-only
//
// Milan VHS, an OFX plug-in for NTSC composite and VHS tape emulation. Provenance: joncampbell123/composite-video-
// simulator (GPL-2.0) -> zhuker/ntsc (its Python rewrite) -> JargeZ/ntscqt (a Qt application around that) -> this
// Rust port by the Milan Pro contributors. Licensed under the GNU General Public License version 2 only; see LICENSE
// beside Cargo.toml. This program comes with ABSOLUTELY NO WARRANTY.

//! The plug-in's parameters (ntscqt's, under its names without the leading underscore, with its window's ranges and
//! `Ntsc`'s defaults, except VHS emulating, on here, and Enable ringing2, which ntscqt's window always turns on), the
//! date stamp and the Seed; the presets (ntscqt's four built-in templates, renamed because their names are people's,
//! and three tape looks); and what a frame's values make of them (`settings`, `frame_seed`).
//!
//! Values are kept as the 32-bit floats a host such as Milan Pro stores (`f32` in the tables), so a frame rendered
//! here and one rendered through a host from the same preset get the same numbers.
use crate::ntsc::{Ntsc, VhsSpeed};

/// What kind of OFX parameter, with its range and default.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Double { min: f32, max: f32, default: f32 },
    Int { min: i32, max: i32, default: i32 },
    Bool(bool),
    Choice(&'static [&'static str], usize),
    Text(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Param {
    /// The OFX parameter name (ntscqt's), which hosts store values under.
    pub key: &'static str,
    pub label: &'static str,
    /// The group (`GROUPS`) it is shown in.
    pub group: &'static str,
    pub kind: Kind,
}

/// The OFX groups: (name, label), in order.
pub const GROUPS: &[(&str, &str)] = &[
    ("grp_composite", "Composite"),
    ("grp_ringing", "Ringing"),
    ("grp_color", "Color and noise"),
    ("grp_vhs", "VHS"),
    ("grp_head", "Head switching"),
    ("grp_picture", "Picture"),
];

const fn d(key: &'static str, label: &'static str, group: &'static str, min: f32, max: f32, default: f32) -> Param {
    Param { key, label, group, kind: Kind::Double { min, max, default } }
}
const fn i(key: &'static str, label: &'static str, group: &'static str, min: i32, max: i32, default: i32) -> Param {
    Param { key, label, group, kind: Kind::Int { min, max, default } }
}
const fn b(key: &'static str, label: &'static str, group: &'static str, default: bool) -> Param {
    Param { key, label, group, kind: Kind::Bool(default) }
}
const fn c(key: &'static str, label: &'static str, group: &'static str, options: &'static [&'static str], default: usize) -> Param {
    Param { key, label, group, kind: Kind::Choice(options, default) }
}

const COMPOSITE: &str = "grp_composite";
const RINGING: &str = "grp_ringing";
const COLOR: &str = "grp_color";
const VHS: &str = "grp_vhs";
const HEAD: &str = "grp_head";
const PICTURE: &str = "grp_picture";

/// Every parameter, in the order the plug-in defines them (Video chroma loss: `Ntsc`'s 0..100000, which ntscqt's demo
/// uses, rather than its window's slider).
pub const PARAMS: &[Param] = &[
    d("composite_preemphasis", "Composite preemphasis", COMPOSITE, 0.0, 10.0, 0.0),
    d("composite_preemphasis_cut", "Composite preemphasis cut (Hz)", COMPOSITE, 10_000.0, 10_000_000.0, 1_000_000.0),
    b("composite_in_chroma_lowpass", "Composite in chroma lowpass", COMPOSITE, true),
    b("composite_out_chroma_lowpass", "Composite out chroma lowpass", COMPOSITE, true),
    b("composite_out_chroma_lowpass_lite", "Composite out chroma lowpass lite", COMPOSITE, true),
    i("subcarrier_amplitude", "Subcarrier amplitude", COMPOSITE, 1, 100, 50),
    i("subcarrier_amplitude_back", "Subcarrier amplitude back", COMPOSITE, 1, 100, 50),
    b("nocolor_subcarrier", "Nocolor subcarrier", COMPOSITE, false),
    c("video_scanline_phase_shift", "Video scanline phase shift", COMPOSITE, &["0", "90", "180", "270"], 2),
    i("video_scanline_phase_shift_offset", "Video scanline phase shift offset", COMPOSITE, 0, 3, 0),
    b("output_ntsc", "NTSC output", COMPOSITE, true),
    d("ringing", "Ringing", RINGING, 0.0, 1.0, 1.0),
    b("enable_ringing2", "Enable ringing2", RINGING, true),
    i("ringing_power", "Ringing power", RINGING, 0, 10, 2),
    d("ringing_shift", "Ringing shift", RINGING, 0.0, 3.0, 0.0),
    d("freq_noise_size", "Freq noise size", RINGING, 0.0, 2.0, 0.0),
    d("freq_noise_amplitude", "Freq noise amplitude", RINGING, 0.0, 5.0, 2.0),
    b("color_bleed_before", "Color bleed before", COLOR, true),
    i("color_bleed_horiz", "Color bleed horiz", COLOR, 0, 10, 0),
    i("color_bleed_vert", "Color bleed vert", COLOR, 0, 10, 0),
    i("video_chroma_noise", "Video chroma noise", COLOR, 0, 16384, 0),
    i("video_chroma_phase_noise", "Video chroma phase noise", COLOR, 0, 50, 0),
    i("video_chroma_loss", "Video chroma loss", COLOR, 0, 100_000, 0),
    i("video_noise", "Video noise", COLOR, 0, 4200, 2),
    b("emulating_vhs", "VHS emulating", VHS, true),
    c("output_vhs_tape_speed", "VHS tape speed", VHS, &["SP", "LP", "EP"], 0),
    d("vhs_out_sharpen", "VHS out sharpen", VHS, 1.0, 5.0, 1.5),
    i("vhs_edge_wave", "Edge wave", VHS, 0, 10, 0),
    b("vhs_chroma_vert_blend", "VHS chroma vert blend", VHS, true),
    b("vhs_svideo_out", "VHS svideo out", VHS, false),
    b("vhs_head_switching", "Head switching", HEAD, false),
    i("head_switching_speed", "Head switch move speed", HEAD, 0, 100, 0),
    d("vhs_head_switching_point", "Head switching point", HEAD, 0.0, 1.0, 1.0 - 4.51 / 262.5),
    d("vhs_head_switching_phase", "Head switching phase", HEAD, 0.0, 1.0, 0.99 / 262.5),
    d("vhs_head_switching_phase_noise", "Head switching phase noise", HEAD, 0.0, 0.001, 1.0 / 500.0 / 262.5),
    i("render_height", "Render height", PICTURE, 120, 1080, 600),
    b("black_line_cut", "Cut 2% black line", PICTURE, false),
    b("stamp", "Date stamp", PICTURE, false),
    Param { key: "stamp_text", label: "Stamp text", group: PICTURE, kind: Kind::Text("PLAY") },
    i("seed", "Seed", PICTURE, 0, 1000, 0),
];

/// One frame's values: a number for every parameter (`PARAMS` order; booleans 0 or 1, choices their index) and the
/// stamp text.
#[derive(Clone, Debug, PartialEq)]
pub struct Values {
    pub nums: Vec<f64>,
    pub text: String,
}

impl Default for Values {
    /// Every parameter at its default.
    fn default() -> Values {
        let nums = PARAMS
            .iter()
            .map(|p| match p.kind {
                Kind::Double { default, .. } => default as f64,
                Kind::Int { default, .. } => default as f64,
                Kind::Bool(on) => on as u8 as f64,
                Kind::Choice(_, k) => k as f64,
                Kind::Text(_) => 0.0,
            })
            .collect();
        let text = PARAMS.iter().find_map(|p| if let Kind::Text(t) = p.kind { Some(t) } else { None }).unwrap_or_default();
        Values { nums, text: text.to_string() }
    }
}

/// Where parameter `key` is in `PARAMS`.
pub fn index(key: &str) -> Option<usize> {
    PARAMS.iter().position(|p| p.key == key)
}

impl Values {
    /// Parameter `key`'s number (0 for an unknown key).
    pub fn get(&self, key: &str) -> f64 {
        index(key).map_or(0.0, |i| self.nums[i])
    }

    pub fn on(&self, key: &str) -> bool {
        self.get(key) != 0.0
    }

    /// Set a number (ignored for an unknown key).
    pub fn set(&mut self, key: &str, v: f64) {
        if let Some(i) = index(key) {
            self.nums[i] = v;
        }
    }

    /// The defaults with preset `name`'s values; None for a name that is not a preset ("Default" is the defaults).
    pub fn preset(name: &str) -> Option<Values> {
        if name == "Default" {
            return Some(Values::default());
        }
        let p = PRESETS.iter().find(|p| p.name == name)?;
        let mut v = Values::default();
        for &(k, x) in p.vals {
            v.set(k, x as f64);
        }
        if let Some(&(_, t)) = p.text.iter().find(|t| t.0 == "stamp_text") {
            v.text = t.to_string();
        }
        Some(v)
    }
}

/// The frame's seed: the Seed parameter and the frame number.
pub fn frame_seed(v: &Values, frame: i64) -> u64 {
    let seed = v.get("seed").round() as u64;
    let n = frame as u64;
    seed.wrapping_mul(0x2545_f491_4f6c_dd1d) ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x0076_6873
}

/// The `Ntsc` settings of `v` at frame `frame`.
pub fn settings(v: &Values, frame: i64) -> Ntsc {
    let int = |k: &str| v.get(k).round() as i64;
    let speed = [VhsSpeed::Sp, VhsSpeed::Lp, VhsSpeed::Ep][(v.get("output_vhs_tape_speed").max(0.0) as usize).min(2)];
    let n = frame as f64;
    Ntsc {
        composite_preemphasis_cut: v.get("composite_preemphasis_cut"),
        composite_preemphasis: v.get("composite_preemphasis"),
        vhs_out_sharpen: v.get("vhs_out_sharpen"),
        vhs_edge_wave: int("vhs_edge_wave"),
        vhs_head_switching: v.on("vhs_head_switching"),
        head_switching_speed: v.get("head_switching_speed"),
        // ntscqt adds the speed / 1000 after each frame.
        vhs_head_switching_point: v.get("vhs_head_switching_point") + n * v.get("head_switching_speed").round() / 1000.0,
        vhs_head_switching_phase: v.get("vhs_head_switching_phase"),
        vhs_head_switching_phase_noise: v.get("vhs_head_switching_phase_noise"),
        color_bleed_before: v.on("color_bleed_before"),
        color_bleed_horiz: int("color_bleed_horiz").max(0) as usize,
        color_bleed_vert: int("color_bleed_vert").max(0) as usize,
        ringing: v.get("ringing"),
        enable_ringing2: v.on("enable_ringing2"),
        ringing_power: int("ringing_power") as i32,
        ringing_shift: v.get("ringing_shift"),
        freq_noise_size: v.get("freq_noise_size"),
        freq_noise_amplitude: v.get("freq_noise_amplitude"),
        composite_in_chroma_lowpass: v.on("composite_in_chroma_lowpass"),
        composite_out_chroma_lowpass: v.on("composite_out_chroma_lowpass"),
        composite_out_chroma_lowpass_lite: v.on("composite_out_chroma_lowpass_lite"),
        video_chroma_noise: int("video_chroma_noise"),
        video_chroma_phase_noise: int("video_chroma_phase_noise"),
        video_chroma_loss: int("video_chroma_loss"),
        video_noise: int("video_noise"),
        subcarrier_amplitude: int("subcarrier_amplitude").max(1) as i32,
        subcarrier_amplitude_back: int("subcarrier_amplitude_back").max(1) as i32,
        emulating_vhs: v.on("emulating_vhs"),
        nocolor_subcarrier: v.on("nocolor_subcarrier"),
        vhs_chroma_vert_blend: v.on("vhs_chroma_vert_blend"),
        vhs_svideo_out: v.on("vhs_svideo_out"),
        output_ntsc: v.on("output_ntsc"),
        video_scanline_phase_shift: [0, 90, 180, 270][(v.get("video_scanline_phase_shift").max(0.0) as usize).min(3)],
        video_scanline_phase_shift_offset: int("video_scanline_phase_shift_offset") as i32,
        output_vhs_tape_speed: speed,
        black_line_cut: v.on("black_line_cut"),
    }
}

/// A preset: values that differ from the defaults.
pub struct Preset {
    pub name: &'static str,
    pub vals: &'static [(&'static str, f32)],
    pub text: &'static [(&'static str, &'static str)],
}

/// The presets after "Default" (the defaults), in order: Milan's three tape looks, then ntscqt's built-in templates.
pub const PRESETS: &[Preset] = &[
    Preset {
        name: "Camcorder 2003",
        vals: &[
            ("stamp", 1.0),
            // At NTSC's 480 lines ntscqt's head switch falls at the bottom of the picture (at 600, three quarters down).
            ("render_height", 480.0),
            ("ringing", 0.7),
            ("ringing_power", 2.0),
            ("color_bleed_horiz", 1.0),
            ("video_chroma_noise", 4000.0),
            ("video_chroma_phase_noise", 3.0),
            ("video_noise", 1200.0),
            ("vhs_edge_wave", 2.0),
            ("vhs_head_switching", 1.0),
        ],
        text: &[("stamp_text", "JUN 14 2003  9:41 PM")],
    },
    Preset {
        name: "Clean Tape",
        vals: &[("ringing", 0.85), ("ringing_power", 2.0), ("video_chroma_noise", 800.0), ("video_chroma_phase_noise", 1.0), ("video_noise", 400.0)],
        text: &[],
    },
    Preset {
        name: "Worn Tape",
        vals: &[
            ("render_height", 480.0),
            ("output_vhs_tape_speed", 2.0),
            ("vhs_out_sharpen", 2.0),
            ("vhs_edge_wave", 3.0),
            ("ringing", 0.6),
            ("ringing_power", 3.0),
            ("video_chroma_noise", 9000.0),
            ("video_chroma_phase_noise", 5.0),
            ("video_chroma_loss", 120.0),
            ("video_noise", 3000.0),
            ("vhs_head_switching", 1.0),
        ],
        text: &[],
    },
    // ntscqt's built-in template 1.
    Preset {
        name: "Noisy S-Video",
        vals: &[
            ("vhs_out_sharpen", 1.0),
            ("vhs_edge_wave", 2.0),
            ("ringing", 0.9375),
            ("ringing_power", 1.0),
            ("ringing_shift", 0.9375),
            ("freq_noise_size", 0.88806),
            ("freq_noise_amplitude", 1.0),
            ("color_bleed_horiz", 2.0),
            ("video_chroma_noise", 12335.0),
            ("video_chroma_phase_noise", 6.0),
            ("video_noise", 3907.0),
            ("video_scanline_phase_shift", 0.0),
            ("video_scanline_phase_shift_offset", 2.0),
            ("head_switching_speed", 37.0),
            ("color_bleed_before", 0.0),
            ("vhs_svideo_out", 1.0),
        ],
        text: &[],
    },
    // ntscqt's built-in template 2.
    Preset {
        name: "Clean S-Video",
        vals: &[
            ("composite_preemphasis", 0.0492),
            ("vhs_out_sharpen", 2.0),
            ("vhs_edge_wave", 1.0),
            ("ringing", 0.05523),
            ("ringing_power", 1.0),
            ("ringing_shift", 0.37425),
            ("freq_noise_size", 0.7906),
            ("freq_noise_amplitude", 0.0),
            ("video_chroma_noise", 949.0),
            ("video_chroma_phase_noise", 6.0),
            ("video_noise", 1114.0),
            ("video_scanline_phase_shift", 1.0),
            ("video_scanline_phase_shift_offset", 1.0),
            ("vhs_svideo_out", 1.0),
        ],
        text: &[],
    },
    // ntscqt's built-in template 3.
    Preset {
        name: "Rental Tape",
        vals: &[
            ("composite_preemphasis", 0.9434),
            ("vhs_out_sharpen", 1.0),
            ("ringing", 0.40541),
            ("ringing_power", 1.0),
            ("video_chroma_noise", 6892.0),
            ("video_chroma_phase_noise", 4.0),
            ("video_chroma_loss", 65.0),
            ("video_noise", 2743.0),
            ("video_scanline_phase_shift", 1.0),
            ("vhs_head_switching", 1.0),
            ("composite_out_chroma_lowpass_lite", 0.0),
            ("vhs_svideo_out", 1.0),
        ],
        text: &[],
    },
    // ntscqt's built-in template 4.
    Preset {
        name: "Noisy Composite",
        vals: &[
            ("composite_preemphasis", 0.5344),
            ("vhs_out_sharpen", 2.0),
            ("vhs_edge_wave", 1.0),
            ("ringing", 0.51042),
            ("ringing_power", 0.0),
            ("freq_noise_size", 0.7906),
            ("freq_noise_amplitude", 0.0),
            ("color_bleed_horiz", 1.0),
            ("color_bleed_vert", 2.0),
            ("video_chroma_noise", 15591.0),
            ("video_chroma_phase_noise", 2.0),
            ("video_noise", 4163.0),
            ("video_scanline_phase_shift", 1.0),
            ("video_scanline_phase_shift_offset", 1.0),
        ],
        text: &[],
    },
];

/// Where hosts that read presets from the bundle find them, relative to `Contents\Resources` (Milan Pro reads
/// `<plug-in identifier>.presets.json` there).
pub const PRESETS_FILE: &str = "org.milanpro.vhs.presets.json";

/// `PRESETS` as the bundle's JSON: `[{"name": ..., "params": {key: number}, "text": {key: string}}]`.
pub fn presets_json() -> String {
    let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut out = String::from("[\n");
    for (n, p) in PRESETS.iter().enumerate() {
        let vals: Vec<String> = p.vals.iter().map(|(k, v)| format!("{}: {v}", q(k))).collect();
        let text: Vec<String> = p.text.iter().map(|(k, v)| format!("{}: {}", q(k), q(v))).collect();
        out += &format!("  {{\"name\": {}, \"params\": {{{}}}, \"text\": {{{}}}}}", q(p.name), vals.join(", "), text.join(", "));
        out += if n + 1 < PRESETS.len() { ",\n" } else { "\n" };
    }
    out + "]\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique keys; every default within its range; every preset key a parameter and in range.
    #[test]
    fn params_and_presets_are_valid() {
        let mut keys: Vec<&str> = PARAMS.iter().map(|p| p.key).chain(GROUPS.iter().map(|g| g.0)).collect();
        keys.sort();
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n, "unique names");
        assert!(PARAMS.iter().all(|p| GROUPS.iter().any(|g| g.0 == p.group)));
        let ok = |p: &Param, v: f64| match p.kind {
            Kind::Double { min, max, .. } => (min as f64..=max as f64).contains(&v),
            Kind::Int { min, max, .. } => (min as f64..=max as f64).contains(&v) && v.fract() == 0.0,
            Kind::Bool(_) => v == 0.0 || v == 1.0,
            Kind::Choice(o, _) => v.fract() == 0.0 && (0.0..o.len() as f64).contains(&v),
            Kind::Text(_) => false,
        };
        let d = Values::default();
        for (p, v) in PARAMS.iter().zip(&d.nums) {
            assert!(matches!(p.kind, Kind::Text(_)) || ok(p, *v), "{} default {v}", p.key);
        }
        for pr in PRESETS {
            for (k, v) in pr.vals {
                let p = &PARAMS[index(k).unwrap_or_else(|| panic!("{}: {k}", pr.name))];
                assert!(ok(p, *v as f64), "{}: {k} = {v}", pr.name);
            }
        }
        assert_eq!(Values::preset("Camcorder 2003").unwrap().text, "JUN 14 2003  9:41 PM");
        assert_eq!(Values::preset("Default"), Some(Values::default()));
    }

    /// The bundle's presets file is `PRESETS` (`MILAN_VHS_WRITE_PRESETS=1 cargo test` writes it).
    #[test]
    fn presets_file_is_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources").join(PRESETS_FILE);
        if std::env::var_os("MILAN_VHS_WRITE_PRESETS").is_some() {
            std::fs::write(&path, presets_json()).unwrap();
        }
        let file = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        assert_eq!(file, presets_json(), "resources/{PRESETS_FILE} is stale: MILAN_VHS_WRITE_PRESETS=1 cargo test");
    }
}
