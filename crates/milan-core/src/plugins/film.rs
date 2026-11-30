//! Film Emulation's registry row (the effect is `milan-engine`'s `film` module, ported from the Fotufilm engine,
//! https://fotufilm.com). The stock names are the film profiles' own: their makers' trademarks, used only to identify
//! which profile is which (docs/research/FILM_EMULATION.md).
use super::{GpuPort, ParamKind, ParamSpec, PluginInfo, PluginKind, Preset};

pub const ID: &str = "milan.fx.film";

/// The film profiles, as (file id, name): colour negatives, motion-picture negatives, transparencies, black and white,
/// instant and creative stocks. The `stock` parameter is an index into this list.
pub static STOCKS: [(&str, &str); 47] = [
    ("portra400", "Portra 400"),
    ("ektar100", "Ektar 100"),
    ("gold200", "Gold 200"),
    ("ultramax400", "UltraMax 400"),
    ("kodacolor100", "Kodacolor 100"),
    ("aerocolor2460", "Aerocolor IV 2460"),
    ("c200", "C200"),
    ("superia200", "Superia 200"),
    ("superia400", "Superia X-TRA 400"),
    ("pro160ns", "PRO 160NS"),
    ("pro400h", "PRO 400H"),
    ("reala100", "Reala 100"),
    ("phoenix200", "Harman Phoenix 200"),
    ("lomocolor100", "Color Negative 100"),
    ("cinestill400d", "CineStill 400D"),
    ("cinestill800t", "CineStill 800T"),
    ("vision250d", "Vision3 250D"),
    ("vision500t", "Vision3 500T"),
    ("verita200d", "VERITA 200D"),
    ("eterna500", "Eterna 500"),
    ("eternavivid500", "Eterna Vivid 500"),
    ("f64d", "F-64D"),
    ("reala500d", "Reala 500D"),
    ("ektachromee100", "Ektachrome E100"),
    ("kodachrome25", "Kodachrome 25"),
    ("kodachrome64", "Kodachrome 64"),
    ("kodachrome200", "Kodachrome 200"),
    ("velvia50", "Velvia 50"),
    ("provia100f", "Provia 100F"),
    ("astia100f", "Astia 100F"),
    ("agfachrome50", "Agfachrome RSX II 50"),
    ("agfachrome100", "Agfachrome RSX II 100"),
    ("agfachrome200", "Agfachrome RSX II 200"),
    ("trix400", "Tri-X 400"),
    ("tmax100", "T-MAX 100"),
    ("doublex5222", "Double-X 5222"),
    ("hp5plus400", "HP5 Plus"),
    ("fp4plus125", "FP4 Plus"),
    ("delta3200", "Delta 3200 Professional"),
    ("acros100", "Acros 100 II"),
    ("instaxmini", "instax mini"),
    ("instaxwide", "instax wide"),
    ("lomochromemetropolis", "LomoChrome Metropolis"),
    ("lomochromepurple", "LomoChrome Purple"),
    ("lomochrometurquoise", "LomoChrome Turquoise"),
    ("aerochrome1443", "Kodak Aerochrome 1443"),
    ("infraredcolor", "Infrared Color"),
];

const fn names() -> [&'static str; 47] {
    let mut out = [""; 47];
    let mut i = 0;
    while i < 47 {
        out[i] = STOCKS[i].1;
        i += 1;
    }
    out
}

static NAMES: [&str; 47] = names();

/// The gauges (fotufilm's `FilmFormat.presets`), after the stock's own.
pub const FORMATS: &[&str] =
    &["Stock's own", "Super 8", "16mm", "Super 35", "35mm still", "120 (6x6)", "4x5", "instax mini", "instax SQUARE", "instax wide"];
pub const SOURCES: &[&str] = &["Stock native", "Daylight (D65)", "Daylight (5500 K)", "Tungsten (3200 K)", "Incandescent (2856 K)", "Custom"];
pub const MEDIA: &[&str] = &[
    "Stock's own",
    "Photo paper (Ektacolor Edge)",
    "Release print (Vision 2383)",
    "Release print (ETERNA-CP 3513DI)",
    "Direct view",
    "Negative",
    "Scan (Cineon Log)",
];
pub const VIEWING: &[&str] = &["Medium reference", "Proofing booth (D50)", "Tungsten (2856 K)", "Daylight (D65)"];

const fn f(key: &'static str, name: &'static str, min: f32, max: f32, default: f32) -> ParamSpec {
    ParamSpec { key, name, section: "", kind: ParamKind::Float { min, max, default } }
}
const fn choice(key: &'static str, name: &'static str, options: &'static [&'static str], default: usize) -> ParamSpec {
    ParamSpec { key, name, section: "", kind: ParamKind::Choice { options, default } }
}

/// Each preset's one value: its stock.
static VALS: [[(&str, f32); 1]; 47] = {
    let mut out = [[("stock", 0.0)]; 47];
    let mut i = 0;
    while i < 47 {
        out[i] = [("stock", i as f32)];
        i += 1;
    }
    out
};

/// "Default", then one preset per film profile, named as the profile.
static PRESETS: [Preset; 48] = {
    const DEFAULT: Preset = Preset { name: "Default", vals: &[], text: &[] };
    let mut out = [DEFAULT; 48];
    let mut i = 0;
    while i < 47 {
        out[i + 1] = Preset { name: STOCKS[i].1, vals: &VALS[i], text: &[] };
        i += 1;
    }
    out
};

pub static PLUGINS: &[PluginInfo] = &[PluginInfo {
    id: ID,
    gpu: Some(GpuPort::Film),
    name: "Film Emulation",
    kind: PluginKind::VideoFx,
    group: "Film",
    category: "Color",
    desc: "Spectral film emulation: exposes a film stock's layers, develops its curves, couplers, grain and halation, \
           and prints, projects, scans or views it. Ported from the Fotufilm engine (fotufilm.com); film names \
           identify the profiles only",
    params: &[
        choice("stock", "Stock", &NAMES, 0).sec("Film"),
        choice("format", "Film format", FORMATS, 0),
        f("coverage", "Frame coverage (%)", 5.0, 100.0, 100.0),
        f("exposure", "Exposure (stops)", -5.0, 5.0, 0.0).sec("Exposure"),
        choice("source", "Source illuminant", SOURCES, 0),
        f("source_kelvin", "Custom illuminant (K)", 1000.0, 25000.0, 6504.0),
        f("highlights", "Highlights", -1.0, 1.0, 0.0),
        f("shadows", "Shadows", -1.0, 1.0, 0.0),
        f("saturation", "Saturation", 0.0, 2.0, 1.0),
        f("vibrance", "Vibrance", -1.0, 1.0, 0.0),
        f("grain", "Grain", 0.0, 2.0, 1.0).sec("Grain"),
        f("grain_size", "Grain size", 0.5, 4.0, 1.0),
        f("seed", "Grain seed", 0.0, 9999.0, 0.0),
        choice("grain_animation", "Grain animation", &["Timeline", "Frozen"], 0),
        f("halation", "Halation", 0.0, 10.0, 1.0).sec("Halation"),
        f("halo_colour", "Halo colour", 0.0, 1.0, 0.0),
        f("couplers", "DIR couplers", 0.0, 2.0, 1.0).sec("Development"),
        f("push", "Push / pull (stops)", -2.0, 4.0, 0.0),
        f("age", "Film age (years)", 0.0, 30.0, 0.0),
        choice("medium", "Output medium", MEDIA, 0).sec("Output"),
        choice("viewing", "Viewing illuminant", VIEWING, 0),
        f("print_exposure", "Print exposure (stops)", -3.0, 3.0, 0.0),
        f("printer_red", "Red light (printer points)", 1.0, 50.0, 25.0),
        f("printer_green", "Green light (printer points)", 1.0, 50.0, 25.0),
        f("printer_blue", "Blue light (printer points)", 1.0, 50.0, 25.0),
    ],
    presets: &PRESETS,
}];

pub fn find(id: &str) -> Option<&'static PluginInfo> {
    PLUGINS.iter().find(|p| p.id == id)
}

/// The profile file id of stock index `i` (out of range: the first).
pub fn stock_id(i: usize) -> &'static str {
    STOCKS.get(i).unwrap_or(&STOCKS[0]).0
}
