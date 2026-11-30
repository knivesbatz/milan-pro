//! MVFX's registry rows: the music-video looks, optics, temporal effects and transitions (their kernels, CPU and GPU,
//! are in `milan-engine`'s `mvfx`). R50: here so that `plugins::find` knows them without the engine.
use super::{GpuPort, ParamKind, ParamSpec, PluginInfo, PluginKind, Preset};

/// The registry rows, by category.
pub static SETS: [&[PluginInfo]; 4] = [looks::PLUGINS, optics::PLUGINS, temporal::PLUGINS, trans::PLUGINS];

/// Every MVFX plug-in.
pub fn all() -> impl Iterator<Item = &'static PluginInfo> {
    SETS.iter().flat_map(|s| s.iter())
}

pub fn find(id: &str) -> Option<&'static PluginInfo> {
    all().find(|p| p.id == id)
}

// ---- registry helpers (as `plugins/mod.rs`'s own) ----
const fn f(key: &'static str, name: &'static str, min: f32, max: f32, default: f32) -> ParamSpec {
    ParamSpec { key, name, section: "", kind: ParamKind::Float { min, max, default } }
}
const fn color(key: &'static str, name: &'static str, default: [f32; 4]) -> ParamSpec {
    ParamSpec { key, name, section: "", kind: ParamKind::Color { default } }
}
const fn choice(key: &'static str, name: &'static str, options: &'static [&'static str], default: usize) -> ParamSpec {
    ParamSpec { key, name, section: "", kind: ParamKind::Choice { options, default } }
}
const fn flag(key: &'static str, name: &'static str, default: bool) -> ParamSpec {
    ParamSpec { key, name, section: "", kind: ParamKind::Bool { default } }
}
const fn text(key: &'static str, name: &'static str, default: &'static str) -> ParamSpec {
    ParamSpec { key, name, section: "", kind: ParamKind::Text { multiline: false, default } }
}
const fn preset(name: &'static str, vals: &'static [(&'static str, f32)]) -> Preset {
    Preset { name, vals, text: &[] }
}
const DEFAULT: Preset = preset("Default", &[]);
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// Also the engine's kernels' white.
pub const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
/// A video FX row.
const fn fx_row(
    id: &'static str,
    name: &'static str,
    group: &'static str,
    category: &'static str,
    desc: &'static str,
    gpu: GpuPort,
    params: &'static [ParamSpec],
    presets: &'static [Preset],
) -> PluginInfo {
    PluginInfo { id, gpu: Some(gpu), name, kind: PluginKind::VideoFx, group, category, desc, params, presets }
}
/// A transition row.
const fn tr_row(
    id: &'static str,
    name: &'static str,
    group: &'static str,
    category: &'static str,
    desc: &'static str,
    params: &'static [ParamSpec],
    presets: &'static [Preset],
) -> PluginInfo {
    PluginInfo { id, gpu: Some(GpuPort::Mvfx), name, kind: PluginKind::Transition, group, category, desc, params, presets }
}

pub mod looks {
    use super::{BLACK, DEFAULT, WHITE, choice, color, f, flag, preset, text, fx_row as row};
    use super::super::{GpuPort, PluginInfo, Preset};

    const POSITIONS: &[&str] = &["Left", "Right", "Top", "Bottom", "Center"];

    pub static PLUGINS: &[PluginInfo] = &[
        row(
            "milan.fx.bleach_bypass",
            "Bleach Bypass",
            "Film",
            "Color",
            "Skips the bleach: desaturated, high-contrast, crushed blacks",
            GpuPort::ColorOp,
            &[
                f("amount", "Amount", 0.0, 1.0, 1.0),
                f("contrast", "Contrast", 0.0, 1.0, 0.5),
                f("saturation", "Saturation", 0.0, 1.0, 0.35),
                f("crush", "Black crush", 0.0, 0.3, 0.06),
            ],
            &[
                DEFAULT,
                preset("Emo 2005 Bleach", &[("contrast", 0.75), ("saturation", 0.25), ("crush", 0.1)]),
                preset("Silver Retention", &[("contrast", 0.6), ("saturation", 0.1)]),
                preset("Light Skip", &[("amount", 0.5)]),
            ],
        ),
        row(
            "milan.fx.cross_process",
            "Cross Process",
            "Film",
            "Color",
            "Slide film in negative chemistry: cyan shadows, yellow highlights, hard colour",
            GpuPort::ColorOp,
            &[f("amount", "Amount", 0.0, 1.0, 1.0), f("strength", "Strength", 0.0, 1.0, 0.7), f("saturation", "Saturation", 0.0, 2.0, 1.25)],
            &[
                DEFAULT,
                preset("Pop-Punk Cross Process", &[("strength", 0.9), ("saturation", 1.4)]),
                preset("Subtle", &[("strength", 0.4), ("saturation", 1.1)]),
            ],
        ),
        row(
            "milan.fx.posterize",
            "Posterize",
            "Stylize",
            "Creative",
            "Reduces each colour channel to a few levels",
            GpuPort::ColorOp,
            &[f("levels", "Levels", 2.0, 32.0, 6.0)],
            &[DEFAULT, preset("Poster", &[("levels", 4.0)]), preset("Comic", &[("levels", 3.0)])],
        ),
        row(
            "milan.fx.threshold",
            "Threshold",
            "Stylize",
            "Creative",
            "Turns the picture black and white at a brightness threshold",
            GpuPort::ColorOp,
            &[f("threshold", "Threshold", 0.0, 1.0, 0.5)],
            &[DEFAULT, preset("25%", &[("threshold", 0.25)]), preset("75%", &[("threshold", 0.75)])],
        ),
        row(
            "milan.fx.gradient_map",
            "Gradient Map",
            "Adjust",
            "Color",
            "Maps brightness onto a gradient (duotones, cross-processed tints)",
            GpuPort::Mvfx,
            &[
                f("amount", "Amount", 0.0, 1.0, 1.0),
                choice("mode", "Mode", &["Blend", "Add"], 0),
                text("stops", "Gradient", "0:#000000ff;1:#ffffffff"),
            ],
            &[
                DEFAULT,
                Preset { name: "Teal and Orange", vals: &[("amount", 0.6)], text: &[("stops", "0:#0b2a33ff;0.5:#6f8f8aff;1:#ffc27aff")] },
                Preset { name: "Cyan Night", vals: &[("amount", 0.8)], text: &[("stops", "0:#000814ff;0.6:#1d6f8cff;1:#d8fbffff")] },
                Preset { name: "Sepia Tone", vals: &[], text: &[("stops", "0:#1a0e05ff;0.5:#8a5a32ff;1:#f6e3c1ff")] },
            ],
        ),
        row(
            "milan.fx.glow",
            "Glow",
            "Light",
            "Light",
            "Makes the bright parts of the picture glow",
            GpuPort::Mvfx,
            &[
                f("glow_percent", "Glow percent", 0.0, 1.0, 0.25),
                f("intensity", "Intensity", 0.0, 5.0, 1.0),
                f("suppression", "Suppression", 0.0, 1.0, 0.0),
                color("color", "Color", WHITE),
            ],
            &[
                DEFAULT,
                preset("White Soft Glow", &[("glow_percent", 0.5), ("intensity", 1.0), ("suppression", 0.25)]),
                preset("White Intense Glow", &[("glow_percent", 0.8), ("intensity", 3.0)]),
                preset("Crunk Bling Glow", &[("glow_percent", 0.35), ("intensity", 2.2), ("color.r", 1.0), ("color.g", 0.85), ("color.b", 0.55)]),
                preset("Red Glow", &[("glow_percent", 0.4), ("intensity", 1.5), ("color.g", 0.15), ("color.b", 0.1)]),
            ],
        ),
        row(
            "milan.fx.soft_contrast",
            "Soft Contrast",
            "Light",
            "Light",
            "Diffusion-filter softness: blooming highlights, gentler contrast, a tint and a vignette",
            GpuPort::Mvfx,
            &[
                f("contrast", "Contrast", 0.0, 100.0, 80.0),
                f("diffusion", "Diffusion", 0.0, 100.0, 25.0),
                f("tint", "Tint", 0.0, 100.0, 0.0),
                f("hue", "Correction hue", 0.0, 360.0, 35.0),
                f("vignette", "Vignette strength", 0.0, 1.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Soft Moderate Contrast", &[("contrast", 66.0), ("diffusion", 15.0)]),
                preset("Heavy Contrast", &[("contrast", 100.0), ("diffusion", 5.0)]),
                preset("Warm Vignette", &[("tint", 30.0), ("vignette", 0.6)]),
                preset("R&B Soft Glow", &[("contrast", 70.0), ("diffusion", 60.0), ("tint", 25.0), ("hue", 30.0)]),
            ],
        ),
        row(
            "milan.fx.film_grain",
            "Film Grain",
            "Film",
            "Creative",
            "Animated film grain, strongest in the mid-tones",
            GpuPort::Mvfx,
            &[
                f("amount", "Amount", 0.0, 1.0, 0.4),
                f("granularity", "Granularity", 0.0, 1.0, 0.3),
                f("chroma", "Chromaticity", 0.0, 1.0, 0.0),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Subtle", &[("amount", 0.2), ("granularity", 0.15)]),
                preset("16mm", &[("amount", 0.55), ("granularity", 0.5), ("chroma", 0.3)]),
                preset("Super 8", &[("amount", 0.75), ("granularity", 0.8), ("chroma", 0.5)]),
            ],
        ),
        row(
            "milan.fx.add_noise",
            "Add Noise",
            "Film",
            "Creative",
            "Adds random noise",
            GpuPort::Mvfx,
            &[
                f("level", "Noise level", 0.0, 1.0, 0.2),
                flag("mono", "Monochromatic", true),
                flag("gaussian", "Gaussian noise", false),
                flag("animate", "Animate", true),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Grainy", &[("level", 0.35), ("gaussian", 1.0)]),
                preset("Color", &[("level", 0.3), ("mono", 0.0)]),
                preset("Extreme", &[("level", 0.8)]),
            ],
        ),
        row(
            "milan.fx.film_effects",
            "Film Effects",
            "Film",
            "Creative",
            "Old film: grain, tint, dust, hair, scratches, flicker and gate weave",
            GpuPort::Mvfx,
            &[
                f("grain", "Grain", 0.0, 1.0, 0.1),
                f("tint", "Tint", 0.0, 1.0, 0.25),
                color("color", "Color", [0.85, 0.7, 0.45, 1.0]),
                flag("grey", "Convert to grayscale", false),
                flag("particles", "Enable particles", true),
                choice("type", "Type", &["Dust", "Flicker", "Hair", "Jitter", "Scratches"], 0),
                f("amount", "Amount", 0.0, 1.0, 0.3),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Very Old Film", &[("grain", 0.25), ("tint", 0.35), ("grey", 1.0), ("type", 4.0), ("amount", 0.5)]),
                preset("Circa 1980", &[("grain", 0.15), ("tint", 0.2), ("type", 1.0), ("amount", 0.25)]),
                preset("Gate Weave", &[("grain", 0.12), ("tint", 0.1), ("type", 3.0), ("amount", 0.4)]),
                preset("Super 8 Memory", &[("grain", 0.2), ("tint", 0.3), ("type", 0.0), ("amount", 0.45)]),
            ],
        ),
        row(
            "milan.fx.light_leak",
            "Light Leak",
            "Film",
            "Light",
            "Drifting blooms of warm light, as from a camera that lets light in",
            GpuPort::Mvfx,
            &[
                f("intensity", "Intensity", 0.0, 1.0, 0.6),
                f("size", "Size", 0.2, 2.0, 0.9),
                f("speed", "Speed", 0.0, 2.0, 0.5),
                color("color1", "Color 1", [1.0, 0.55, 0.15, 1.0]),
                color("color2", "Color 2", [0.95, 0.2, 0.35, 1.0]),
                choice("position", "Position", POSITIONS, 0),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Warm Corner", &[("intensity", 0.75), ("position", 2.0)]),
                preset("Magenta Flare", &[("color1.r", 1.0), ("color1.g", 0.25), ("color1.b", 0.6), ("position", 1.0)]),
                preset("Slow Drift", &[("speed", 0.15), ("size", 1.4)]),
            ],
        ),
        row(
            "milan.fx.film_burn",
            "Film Burn",
            "Film",
            "Light",
            "A frame of film burning through from an edge",
            GpuPort::Mvfx,
            &[
                f("amount", "Amount", 0.0, 1.0, 0.45),
                color("color", "Color", [1.0, 0.45, 0.1, 1.0]),
                f("speed", "Speed", 0.0, 2.0, 0.6),
                f("scale", "Scale", 0.1, 2.0, 0.6),
                choice("position", "Position", POSITIONS, 0),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[DEFAULT, preset("Hot Edge", &[("amount", 0.3)]), preset("Burn Through", &[("amount", 0.8), ("position", 4.0)])],
        ),
        row(
            "milan.fx.rgb_split",
            "RGB Split",
            "Stylize",
            "Creative",
            "Shifts the red and blue channels apart (chromatic aberration)",
            GpuPort::Mvfx,
            &[f("amount", "Amount", 0.0, 0.1, 0.01), f("angle", "Angle", 0.0, 360.0, 0.0), choice("mode", "Mode", &["Linear", "Radial"], 0)],
            &[
                DEFAULT,
                preset("Heavy", &[("amount", 0.03)]),
                preset("Lens Fringe", &[("amount", 0.015), ("mode", 1.0)]),
                preset("Vertical", &[("amount", 0.012), ("angle", 90.0)]),
            ],
        ),
        row(
            "milan.fx.glitch",
            "Glitch",
            "Stylize",
            "Creative",
            "Digital break-up: displaced bands, broken blocks and split colour on random frames",
            GpuPort::Mvfx,
            &[
                f("amount", "Amount", 0.0, 1.0, 0.5),
                f("block", "Block size", 0.01, 0.25, 0.06),
                f("rate", "Rate", 0.0, 1.0, 0.5),
                f("shift", "RGB shift", 0.0, 1.0, 0.5),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Every Frame", &[("rate", 1.0)]),
                preset("Light", &[("amount", 0.25), ("rate", 0.3)]),
                preset("Heavy", &[("amount", 0.9), ("rate", 0.8), ("shift", 0.9)]),
            ],
        ),
        row(
            "milan.fx.vhs",
            // "VHS" is the bundled OFX plug-in (Milan VHS, ntscqt's emulation, a separate GPL-3.0-only program); this is Milan
            // Pro's own (MIT), kept for its projects, presets and the Camcorder 2003 package.
            "VHS (Classic)",
            "Video",
            "Creative",
            "Camcorder tape: chroma bleed, scan lines, tracking noise, line jitter and a date stamp",
            GpuPort::Mvfx,
            &[
                f("bleed", "Chroma bleed", 0.0, 1.0, 0.5),
                f("scanlines", "Scan lines", 0.0, 1.0, 0.3),
                f("tracking", "Tracking noise", 0.0, 1.0, 0.3),
                f("jitter", "Line jitter", 0.0, 1.0, 0.2),
                f("color", "Color shift", 0.0, 1.0, 0.3),
                f("noise", "Noise", 0.0, 1.0, 0.2),
                flag("stamp", "Date stamp", false),
                text("stamp_text", "Stamp text", "PLAY"),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                Preset { name: "Camcorder 2003", vals: &[("stamp", 1.0), ("tracking", 0.15)], text: &[("stamp_text", "JUN 14 2003  9:41 PM")] },
                preset("Worn Tape", &[("bleed", 0.8), ("tracking", 0.7), ("jitter", 0.5), ("noise", 0.4)]),
                preset("Clean Tape", &[("bleed", 0.3), ("tracking", 0.0), ("jitter", 0.05), ("noise", 0.08)]),
            ],
        ),
        row(
            "milan.fx.webcam",
            "Webcam",
            "Video",
            "Creative",
            "A late-2000s webcam: low resolution, blocky compression, colour cast and noise",
            GpuPort::Mvfx,
            &[
                f("resolution", "Resolution", 0.0, 1.0, 0.6),
                f("compression", "Compression", 0.0, 1.0, 0.5),
                f("noise", "Noise", 0.0, 1.0, 0.3),
                f("cast", "Color cast", 0.0, 1.0, 0.4),
                f("lowlight", "Low light", 0.0, 1.0, 0.3),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Webcam 2007", &[("resolution", 0.45), ("compression", 0.7), ("lowlight", 0.45)]),
                preset("Bedroom Night", &[("lowlight", 0.8), ("noise", 0.6)]),
            ],
        ),
        row(
            "milan.fx.night_vision",
            "Night Vision",
            "Video",
            "Creative",
            "Green image-intensifier look with noise, scan lines and a vignette",
            GpuPort::Mvfx,
            &[
                f("gain", "Gain", 0.0, 4.0, 2.0),
                f("noise", "Noise", 0.0, 1.0, 0.35),
                f("scanlines", "Scan lines", 0.0, 1.0, 0.3),
                f("vignette", "Vignette", 0.0, 1.0, 0.6),
                color("color", "Color", [0.3, 1.0, 0.35, 1.0]),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Night Vision Hustle", &[("gain", 2.6), ("noise", 0.5), ("vignette", 0.8)]),
                preset("Infrared", &[("color.r", 1.0), ("color.g", 0.35), ("color.b", 0.3)]),
            ],
        ),
        row(
            "milan.fx.letterbox",
            "Letterbox",
            "Utility",
            "Utility",
            "Widescreen bars for a 2.35, 1.85 or other aspect ratio",
            GpuPort::Mvfx,
            &[
                f("aspect", "Aspect ratio", 1.0, 3.0, 2.35),
                color("color", "Color", BLACK),
                f("offset", "Vertical offset", -1.0, 1.0, 0.0),
                f("feather", "Feather", 0.0, 0.05, 0.0),
            ],
            &[
                DEFAULT,
                preset("2.39:1", &[("aspect", 2.39)]),
                preset("1.85:1", &[("aspect", 1.85)]),
                preset("4:3 Pillarbox", &[("aspect", 1.3333334)]),
            ],
        ),
        row(
            "milan.fx.tv_simulator",
            "TV Simulator",
            "Video",
            "Creative",
            "A CRT television: aperture grill, interlacing, sync faults, phosphor and static",
            GpuPort::Mvfx,
            &[
                f("detail", "Detail zoom", 0.0, 1.0, 0.0),
                f("aperture", "Aperture grill", 0.0, 1.0, 0.32),
                f("interlacing", "Interlacing", 0.0, 1.0, 0.7),
                f("line_sync", "Line sync", 0.0, 1.0, 0.0),
                f("vsync", "Vertical sync", 0.0, 1.0, 0.0),
                f("phasing", "Scan phasing", 0.0, 1.0, 0.15),
                f("phosphor", "Phosphorescence", 0.0, 1.0, 0.5),
                f("static", "Static", 0.0, 1.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("TV Look", &[("interlacing", 0.66), ("phosphor", 0.9)]),
                preset("Bad Sync", &[("line_sync", 0.32), ("vsync", 0.25), ("phasing", 0.2), ("interlacing", 0.78)]),
                preset("Static", &[("static", 0.5)]),
            ],
        ),
        row(
            "milan.fx.newsprint",
            "Newsprint",
            "Stylize",
            "Creative",
            "A halftone print of dots",
            GpuPort::Mvfx,
            &[f("dot", "Dot size", 0.0, 1.0, 0.25), choice("type", "Type", &["Color", "Monochrome", "Offset color"], 0)],
            &[
                DEFAULT,
                preset("Monochrome", &[("type", 1.0)]),
                preset("Offset Color", &[("type", 2.0), ("dot", 0.4)]),
                preset("Large Dots", &[("dot", 0.8)]),
            ],
        ),
        row(
            "milan.fx.pixelate",
            "Pixelate",
            "Stylize",
            "Creative",
            "Blocks of solid colour",
            GpuPort::Mvfx,
            &[f("h", "Horizontal pixelization", 0.0, 1.0, 0.1), f("v", "Vertical pixelization", 0.0, 1.0, 0.1)],
            &[
                DEFAULT,
                preset("Small", &[("h", 0.05), ("v", 0.05)]),
                preset("Large", &[("h", 0.75), ("v", 0.75)]),
                preset("Medium Horizontal", &[("h", 0.3), ("v", 0.02)]),
            ],
        ),
        row(
            "milan.fx.starburst",
            "Starburst",
            "Light",
            "Light",
            "Star-shaped glints on the brightest highlights",
            GpuPort::Mvfx,
            &[
                f("threshold", "Threshold", 0.0, 100.0, 72.5),
                f("brilliance", "Brilliance", 0.0, 2000.0, 1000.0),
                f("strength", "Strength", 0.0, 1.0, 0.5),
                f("radius", "Radius", 0.0, 1.0, 0.25),
                f("points", "Points", 2.0, 16.0, 4.0),
                f("orientation", "Orientation", 0.0, 360.0, 45.0),
                flag("effect_only", "Effect only", false),
            ],
            &[
                DEFAULT,
                preset("Simple 4 Point", &[("points", 4.0), ("orientation", 0.0)]),
                preset("Bling", &[("threshold", 65.0), ("brilliance", 1600.0), ("strength", 0.7), ("points", 6.0), ("radius", 0.2)]),
                preset("Bright Center", &[("threshold", 85.0), ("brilliance", 1800.0), ("radius", 0.4)]),
            ],
        ),
        row(
            "milan.fx.light_rays",
            "Light Rays",
            "Light",
            "Light",
            "Rays of light streaming from the bright parts towards a light source",
            GpuPort::Mvfx,
            &[
                f("x", "Light source X", 0.0, 1.0, 0.5),
                f("y", "Light source Y", 0.0, 1.0, 0.3),
                color("tint", "Tint color", WHITE),
                f("sensitivity", "Sensitivity", 0.0, 1.0, 0.5),
                f("strength", "Strength", 0.0, 1.0, 0.5),
                f("radius", "Radius", 0.0, 1.0, 0.5),
            ],
            &[
                DEFAULT,
                preset("Golden Rays", &[("tint.b", 0.6), ("tint.g", 0.85), ("strength", 0.7)]),
                preset("Spotlight", &[("y", 0.0), ("radius", 0.8), ("sensitivity", 0.35)]),
            ],
        ),
    ];
}

pub mod optics {
    use super::{DEFAULT, choice, f, flag, preset, fx_row as row};
    use super::super::{GpuPort, PluginInfo};

    pub static PLUGINS: &[PluginInfo] = &[
        row(
            "milan.fx.spherize",
            "Spherize",
            "Deform",
            "Creative",
            "Bulges the picture as through a sphere or fisheye lens (negative: inward)",
            GpuPort::Mvfx,
            &[
                f("x", "Center X", 0.0, 1.0, 0.5),
                f("y", "Center Y", 0.0, 1.0, 0.5),
                f("amount", "Amount", -1.0, 1.0, 0.5),
                f("sh", "Horizontal", 0.05, 2.0, 1.0),
                f("sv", "Vertical", 0.05, 2.0, 1.0),
                flag("proportional", "Proportional", false),
            ],
            &[
                DEFAULT,
                preset("Maximum Sphere Out", &[("amount", 1.0)]),
                preset("Medium Sphere In", &[("amount", -0.5)]),
                preset("Fisheye", &[("amount", 0.8), ("sh", 1.15), ("sv", 1.15)]),
                preset("Half Scale", &[("sh", 0.5), ("proportional", 1.0)]),
            ],
        ),
        row(
            "milan.fx.pinch_punch",
            "Pinch/Punch",
            "Deform",
            "Creative",
            "Punches the centre out towards the viewer, or pinches it in (negative)",
            GpuPort::Mvfx,
            &[
                f("x", "Center X", 0.0, 1.0, 0.5),
                f("y", "Center Y", 0.0, 1.0, 0.5),
                f("amount", "Amount", -1.0, 1.0, 0.5),
                f("sh", "Horizontal", 0.05, 2.0, 1.0),
                f("sv", "Vertical", 0.05, 2.0, 1.0),
                flag("proportional", "Proportional", false),
            ],
            &[
                DEFAULT,
                preset("Maximum Punch", &[("amount", 1.0)]),
                preset("Medium Pinch", &[("amount", -0.5)]),
                preset("Maximum Pinch", &[("amount", -1.0)]),
            ],
        ),
        row(
            "milan.fx.radial_blur",
            "Radial Blur",
            "Blur",
            "Blur",
            "Blurs outward from a centre, as a zoom during the exposure",
            GpuPort::Mvfx,
            &[
                f("x", "Center X", 0.0, 1.0, 0.5),
                f("y", "Center Y", 0.0, 1.0, 0.5),
                choice("type", "Type", &["Proportional", "Fixed radius", "Gaussian"], 0),
                f("strength", "Strength", 0.0, 1.0, 0.5),
            ],
            &[
                DEFAULT,
                preset("Weak Proportional", &[("strength", 0.2)]),
                preset("Strong Proportional", &[("strength", 0.8)]),
                preset("Moderate Fixed Radius", &[("type", 1.0), ("strength", 0.6)]),
                preset("Crash Zoom", &[("type", 2.0), ("strength", 1.0)]),
            ],
        ),
        row(
            "milan.fx.linear_blur",
            "Linear Blur",
            "Blur",
            "Blur",
            "Blurs along one direction, as motion during the exposure",
            GpuPort::Mvfx,
            &[f("angle", "Angle", 0.0, 360.0, 0.0), f("amount", "Amount", 0.0, 1.0, 0.1)],
            &[
                DEFAULT,
                preset("Horizontal Streak", &[("amount", 0.3)]),
                preset("Vertical", &[("angle", 90.0), ("amount", 0.15)]),
                preset("Diagonal", &[("angle", 45.0), ("amount", 0.2)]),
            ],
        ),
        row(
            "milan.fx.camera_shake",
            "Camera Shake",
            "Deform",
            "Creative",
            "Hand-held shake, steady or hit on every beat and dying away",
            GpuPort::Mvfx,
            &[
                f("amount", "Amount", 0.0, 0.2, 0.03),
                f("frequency", "Frequency", 0.0, 30.0, 8.0),
                f("rotation", "Rotation", 0.0, 10.0, 1.0),
                f("zoom", "Zoom", 1.0, 1.5, 1.08),
                f("beat", "Beat interval", 0.0, 2.0, 0.0),
                f("decay", "Beat decay", 0.0, 20.0, 6.0),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Hand-Held", &[("amount", 0.01), ("frequency", 2.0), ("rotation", 0.3), ("zoom", 1.03)]),
                preset("Beat Hit 120 BPM", &[("amount", 0.06), ("frequency", 14.0), ("beat", 0.5), ("decay", 8.0), ("zoom", 1.12)]),
                preset("Earthquake", &[("amount", 0.08), ("frequency", 18.0), ("rotation", 3.0), ("zoom", 1.2)]),
            ],
        ),
    ];
}

pub mod temporal {
    use super::{BLACK, DEFAULT, choice, color, f, preset, fx_row as row};
    use super::super::{GpuPort, PluginInfo};

    pub static PLUGINS: &[PluginInfo] = &[
        row(
            "milan.fx.strobe",
            "Strobe",
            "Time",
            "Creative",
            "Blinks the picture off for some frames out of every few",
            GpuPort::Mvfx,
            &[
                f("on", "Frames on", 1.0, 30.0, 2.0),
                f("off", "Frames off", 1.0, 30.0, 2.0),
                choice("mode", "Off frames", &["Color", "Transparent", "Invert"], 0),
                color("color", "Color", BLACK),
                f("offset", "Offset", 0.0, 30.0, 0.0),
            ],
            &[
                DEFAULT,
                preset("Club Strobe", &[("on", 1.0), ("off", 1.0), ("color.r", 1.0), ("color.g", 1.0), ("color.b", 1.0)]),
                preset("Slow Blink", &[("on", 6.0), ("off", 3.0)]),
                preset("Negative Flash", &[("on", 3.0), ("off", 1.0), ("mode", 2.0)]),
            ],
        ),
        row(
            "milan.fx.echo",
            "Echo",
            "Time",
            "Creative",
            "Trails of earlier frames: the low-shutter smear and ghosting of the era",
            GpuPort::Mvfx,
            &[
                f("frames", "Echoes", 1.0, 16.0, 4.0),
                f("spacing", "Spacing (frames)", 1.0, 8.0, 1.0),
                f("decay", "Decay", 0.0, 1.0, 0.6),
                choice("mode", "Mode", &["Blend", "Lighten", "Add"], 0),
            ],
            &[
                DEFAULT,
                preset("Step Print Smear", &[("frames", 3.0), ("decay", 0.8)]),
                preset("Ghost Trail", &[("frames", 8.0), ("spacing", 2.0), ("decay", 0.7), ("mode", 1.0)]),
                preset("Light Trails", &[("frames", 6.0), ("decay", 0.55), ("mode", 2.0)]),
            ],
        ),
        row(
            "milan.fx.stutter",
            "Stutter",
            "Time",
            "Creative",
            "Holds or repeats frames in a rhythm: step-printed motion and stutter edits",
            GpuPort::Mvfx,
            &[
                f("hold", "Hold (frames)", 1.0, 30.0, 3.0),
                choice("mode", "Mode", &["Hold", "Repeat"], 0),
                f("slice", "Repeat length (frames)", 1.0, 30.0, 2.0),
            ],
            &[
                DEFAULT,
                preset("Step Print", &[("hold", 2.0)]),
                preset("Stutter Edit", &[("hold", 8.0), ("mode", 1.0), ("slice", 2.0)]),
                preset("Choppy", &[("hold", 4.0)]),
            ],
        ),
        row(
            "milan.fx.datamosh",
            "Datamosh",
            "Time",
            "Creative",
            "Smears a held picture along the motion of the frames that follow, then lets them bleed through",
            GpuPort::Mvfx,
            &[
                f("interval", "Keyframe interval", 2.0, 120.0, 24.0),
                f("length", "Smear length", 1.0, 30.0, 12.0),
                f("bleed", "Bleed", 0.0, 1.0, 0.08),
                f("block", "Block size", 0.005, 0.1, 0.02),
                f("search", "Motion search", 0.005, 0.08, 0.02),
            ],
            &[
                DEFAULT,
                preset("Datamosh 2009", &[("interval", 48.0), ("length", 24.0), ("bleed", 0.04)]),
                preset("Quick Smear", &[("interval", 12.0), ("length", 6.0), ("bleed", 0.15)]),
                preset("Big Blocks", &[("block", 0.05), ("search", 0.04)]),
            ],
        ),
    ];
}

pub mod trans {
    use super::{DEFAULT, WHITE, choice, color, f, flag, preset, tr_row as row};
    use super::super::PluginInfo;

    const POSITIONS: &[&str] = &["Left", "Right", "Top", "Bottom", "Center"];
    const SIDES: &[&str] = &["Left", "Right", "Up", "Down"];

    pub static PLUGINS: &[PluginInfo] = &[
        row(
            "milan.tr.flash",
            "Flash",
            "Flash",
            "Light",
            "A bright flash through the cut, the picture diffusing into it",
            &[f("h_diff", "Horizontal diffusion", 0.0, 1.0, 0.25), f("v_diff", "Vertical diffusion", 0.0, 1.0, 0.25), color("tint", "Tint", WHITE)],
            &[
                DEFAULT,
                preset("Hard Flash", &[("h_diff", 0.0), ("v_diff", 0.0)]),
                preset("Soft Flash", &[("h_diff", 0.6), ("v_diff", 0.6)]),
                preset("Yellow Flash", &[("tint.b", 0.3)]),
            ],
        ),
        row(
            "milan.tr.cross_effect",
            "Cross Effect",
            "Dissolve",
            "Blur",
            "Zooms, pixelates or blurs the outgoing and incoming pictures as they cross",
            &[
                choice("effect", "Effect", &["None", "Zoom", "Pixelate", "Blur"], 1),
                choice("apply_to", "Apply to", &["Source", "Destination", "Both"], 2),
                f("fade", "Fade range", 0.0, 1.0, 0.5),
                f("max_zoom", "Max zoom", 1.0, 64.0, 4.0),
                f("max_x", "Max X", 0.0, 1.0, 0.1),
                f("max_y", "Max Y", 0.0, 1.0, 0.1),
                f("max_blur", "Max blur", 0.0, 1.0, 0.1),
            ],
            &[
                DEFAULT,
                preset("Cross Pixelate", &[("effect", 2.0)]),
                preset("Cross Blur", &[("effect", 3.0)]),
                preset("Cross Zoom A Only", &[("apply_to", 0.0)]),
                preset("Blur Dissolve", &[("effect", 3.0), ("fade", 1.0), ("max_blur", 0.05)]),
            ],
        ),
        row(
            "milan.tr.zoom_blur",
            "Zoom Blur",
            "Zoom",
            "Blur",
            "Crash-zooms into the cut with a radial blur and out of it on the other side",
            &[
                f("strength", "Strength", 0.0, 1.0, 0.7),
                f("zoom", "Zoom", 0.0, 1.0, 0.4),
                f("x", "Center X", 0.0, 1.0, 0.5),
                f("y", "Center Y", 0.0, 1.0, 0.5),
                f("crossfade", "Crossfade", 0.0, 0.5, 0.1),
            ],
            &[
                DEFAULT,
                preset("Crash Zoom", &[("strength", 1.0), ("zoom", 0.8), ("crossfade", 0.02)]),
                preset("Gentle", &[("strength", 0.4), ("zoom", 0.2), ("crossfade", 0.3)]),
            ],
        ),
        row(
            "milan.tr.whip_pan",
            "Whip Pan",
            "Push",
            "Blur",
            "A fast pan with motion blur from one shot to the next",
            &[choice("direction", "Direction", SIDES, 0), f("blur", "Blur", 0.0, 1.0, 0.7)],
            &[
                DEFAULT,
                preset("Whip Right", &[("direction", 1.0)]),
                preset("Whip Up", &[("direction", 2.0)]),
                preset("Whip Down", &[("direction", 3.0)]),
            ],
        ),
        row(
            "milan.tr.film_burn",
            "Film Burn",
            "Film",
            "Light",
            "The outgoing frame burns through to white and the incoming one appears from the burn",
            &[
                color("color", "Color", [1.0, 0.45, 0.1, 1.0]),
                f("speed", "Speed", 0.0, 2.0, 0.6),
                f("scale", "Scale", 0.1, 2.0, 0.6),
                choice("position", "Position", POSITIONS, 4),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[DEFAULT, preset("From the Left", &[("position", 0.0)]), preset("Fine Burn", &[("scale", 0.25)])],
        ),
        row(
            "milan.tr.light_leak",
            "Light Leak",
            "Film",
            "Light",
            "A dissolve washed with a bloom of warm leaking light",
            &[
                f("intensity", "Intensity", 0.0, 1.0, 0.8),
                f("size", "Size", 0.2, 2.0, 1.1),
                f("speed", "Speed", 0.0, 2.0, 1.0),
                color("color1", "Color 1", [1.0, 0.55, 0.15, 1.0]),
                color("color2", "Color 2", [0.95, 0.2, 0.35, 1.0]),
                choice("position", "Position", POSITIONS, 0),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[DEFAULT, preset("Golden", &[("color2.r", 1.0), ("color2.g", 0.8), ("color2.b", 0.3)]), preset("From Above", &[("position", 2.0)])],
        ),
        row(
            "milan.tr.glitch",
            "Glitch",
            "Stylize",
            "Creative",
            "The picture breaks into displaced bands and split colour and comes back as the next shot",
            &[
                f("amount", "Amount", 0.0, 1.0, 0.7),
                f("block", "Block size", 0.01, 0.25, 0.06),
                f("shift", "RGB shift", 0.0, 1.0, 0.6),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[DEFAULT, preset("Datamosh Cut", &[("amount", 1.0), ("block", 0.12), ("shift", 0.3)]), preset("Light", &[("amount", 0.35)])],
        ),
        row(
            "milan.tr.shake_cut",
            "Shake Cut",
            "Push",
            "Creative",
            "The camera jolts into the cut and settles on the next shot, with a flash",
            &[
                f("amount", "Amount", 0.0, 0.2, 0.05),
                f("frequency", "Frequency", 0.0, 30.0, 12.0),
                f("rotation", "Rotation", 0.0, 10.0, 2.0),
                f("zoom", "Zoom", 1.0, 1.5, 1.1),
                f("flash", "Flash", 0.0, 1.0, 0.3),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[DEFAULT, preset("Hard Hit", &[("amount", 0.1), ("flash", 0.6)]), preset("No Flash", &[("flash", 0.0)])],
        ),
        row(
            "milan.tr.strobe_cut",
            "Strobe Cut",
            "Flash",
            "Light",
            "Flash frames strobing between the two shots",
            &[f("flashes", "Flashes", 1.0, 12.0, 3.0), color("color", "Color", WHITE)],
            &[
                DEFAULT,
                preset("Single Flash Frame", &[("flashes", 1.0)]),
                preset("Black Strobe", &[("color.r", 0.0), ("color.g", 0.0), ("color.b", 0.0)]),
            ],
        ),
        row(
            "milan.tr.page_peel",
            "Page Peel",
            "Page Peel",
            "Creative",
            "Peels the outgoing picture away like a page, its back folded over",
            &[
                f("angle", "Peel angle", 0.0, 360.0, 45.0),
                f("fold", "Fold radius", 0.0, 1.0, 0.3),
                f("opacity", "Peel opacity", 0.0, 1.0, 1.0),
                color("light", "Light color", WHITE),
            ],
            &[DEFAULT, preset("Peel Up", &[("angle", 270.0)]), preset("Tight Fold", &[("fold", 0.1)]), preset("See-Through", &[("opacity", 0.6)])],
        ),
        row(
            "milan.tr.page_roll",
            "Page Roll",
            "Page Peel",
            "Creative",
            "Rolls the outgoing picture up like a page",
            &[
                f("angle", "Roll angle", 0.0, 360.0, 0.0),
                f("fold", "Fold radius", 0.0, 1.0, 0.12),
                f("opacity", "Roll opacity", 0.0, 1.0, 1.0),
                color("light", "Light color", WHITE),
            ],
            &[DEFAULT, preset("Roll Down", &[("angle", 90.0)]), preset("Fat Roll", &[("fold", 0.3)])],
        ),
        row(
            "milan.tr.cube_spin",
            "3D Cube Spin",
            "3D",
            "Creative",
            "The two pictures on two faces of a turning cube",
            &[choice("direction", "Direction", SIDES, 0), f("perspective", "Perspective", 0.0, 1.0, 0.5), f("shading", "Shading", 0.0, 1.0, 0.4)],
            &[
                DEFAULT,
                preset("Spin Right", &[("direction", 1.0)]),
                preset("Spin Up", &[("direction", 2.0)]),
                preset("Flat", &[("perspective", 0.1), ("shading", 0.0)]),
            ],
        ),
        row(
            "milan.tr.barn_door",
            "Barn Door",
            "Barn Door",
            "Utility",
            "Opens like two barn doors, or closes",
            &[
                choice("orientation", "Orientation", &["Horizontal", "Vertical"], 0),
                choice("direction", "Direction", &["In", "Out"], 1),
                f("border", "Size", 0.0, 0.1, 0.0),
                f("feather", "Feather", 0.0, 0.3, 0.02),
                color("border_color", "Color", WHITE),
            ],
            &[
                DEFAULT,
                preset("Horizontal In", &[("direction", 0.0)]),
                preset("Vertical Out", &[("orientation", 1.0)]),
                preset("White Border", &[("border", 0.01), ("feather", 0.0)]),
            ],
        ),
        row(
            "milan.tr.venetian_blinds",
            "Venetian Blinds",
            "Venetian Blinds",
            "Utility",
            "Turns slats like a venetian blind",
            &[f("angle", "Angle", 0.0, 360.0, 0.0), f("feather", "Feather", 0.0, 1.0, 0.1), f("blinds", "Number of blinds", 1.0, 50.0, 10.0)],
            &[
                DEFAULT,
                preset("Vertical", &[("angle", 90.0)]),
                preset("Many Blinds", &[("blinds", 30.0)]),
                preset("Diagonal", &[("angle", 45.0), ("blinds", 14.0)]),
            ],
        ),
        row(
            "milan.tr.spiral",
            "Spiral",
            "Spiral",
            "Creative",
            "The incoming picture spirals in from an edge, turning and growing (or the outgoing one spirals out)",
            &[
                f("turns", "Turns", 0.0, 5.0, 1.0),
                f("zoom", "Zoom (%)", 0.0, 100.0, 50.0),
                choice("orientation", "Orientation", &["Left", "Top", "Right", "Bottom"], 0),
                choice("motion", "Motion", &["Clockwise", "Counterclockwise"], 0),
                choice("direction", "Direction", &["Spiral in", "Spiral out"], 0),
            ],
            &[
                DEFAULT,
                preset("Spiral Out", &[("direction", 1.0)]),
                preset("Two Turns", &[("turns", 2.0), ("zoom", 10.0)]),
                preset("From the Top", &[("orientation", 1.0), ("motion", 1.0)]),
            ],
        ),
        row(
            "milan.tr.squeeze",
            "Squeeze",
            "Squeeze",
            "Utility",
            "The incoming picture squeezes in from an edge, pushing the outgoing one flat",
            &[
                choice("start", "Start", &["Top", "Bottom", "Left", "Right", "Lateral", "Vertical"], 2),
                flag("squeeze_previous", "Squeeze previous image", true),
            ],
            &[
                DEFAULT,
                preset("From the Top", &[("start", 0.0)]),
                preset("Lateral", &[("start", 4.0)]),
                preset("Over the Previous", &[("squeeze_previous", 0.0)]),
            ],
        ),
        row(
            "milan.tr.star_wipe",
            "Star Wipe",
            "Iris",
            "Creative",
            "A star opening from the centre",
            &[
                f("arms", "Arms", 2.0, 32.0, 5.0),
                f("ratio", "Ratio", 0.05, 1.0, 0.45),
                f("angle", "Angle", 0.0, 360.0, 0.0),
                f("feather", "Feather", 0.0, 0.5, 0.02),
                f("border", "Border", 0.0, 0.1, 0.0),
                color("border_color", "Border color", WHITE),
                f("x", "Center X", 0.0, 1.0, 0.5),
                f("y", "Center Y", 0.0, 1.0, 0.5),
                choice("waveform", "Waveform", &["Seesaw", "Tooth"], 0),
            ],
            &[
                DEFAULT,
                preset("Gear", &[("arms", 16.0), ("ratio", 0.8)]),
                preset("Sun Rays", &[("arms", 24.0), ("ratio", 0.2), ("waveform", 1.0)]),
                preset("Gold Border", &[("border", 0.01), ("border_color.b", 0.2), ("border_color.g", 0.8)]),
            ],
        ),
        row(
            "milan.tr.portals",
            "Portals",
            "Portals",
            "Creative",
            "The incoming picture opens in squares that appear one by one",
            &[
                f("seed", "Random pattern seed", 0.0, 1000.0, 0.0),
                f("squares", "Squares", 2.0, 20.0, 8.0),
                f("transparency", "Max transparency", 0.0, 1.0, 0.5),
                f("offset", "Max offset", 0.0, 1.0, 0.3),
                f("scale", "Max scale", 0.0, 1.0, 0.5),
                f("border", "Border size", 0.0, 0.05, 0.0),
                color("border_color", "Border color", WHITE),
            ],
            &[
                DEFAULT,
                preset("White Wash", &[("border", 0.01), ("squares", 6.0)]),
                preset(
                    "Mondrian",
                    &[("squares", 12.0), ("border", 0.006), ("border_color.r", 0.0), ("border_color.g", 0.0), ("border_color.b", 0.0)],
                ),
            ],
        ),
        row(
            "milan.tr.explosion",
            "Explosion",
            "3D",
            "Creative",
            "The outgoing picture shatters into pieces that fly at the viewer",
            &[
                f("pieces", "Pieces across", 4.0, 24.0, 10.0),
                f("force", "Force", 0.0, 2.0, 1.0),
                f("spin", "Spin", 0.0, 2.0, 1.0),
                f("seed", "Seed", 0.0, 1000.0, 0.0),
            ],
            &[DEFAULT, preset("Big Pieces", &[("pieces", 5.0)]), preset("Shatter", &[("pieces", 18.0), ("force", 1.4), ("spin", 1.6)])],
        ),
    ];
}
