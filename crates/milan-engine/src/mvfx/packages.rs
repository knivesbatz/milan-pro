//! FX Packages: a named chain of video FX with their settings, applied in one step from the Video FX window
//! ("Filter Packages", as VEGAS calls them) or dropped like any FX. Built-in packages carry the era's signature looks;
//! the user's own (saved from the FX window's chain) live in %APPDATA%\MilanPro\fx_packages.json next to the presets.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use crate::plugins::{self, UserPreset};
use crate::project::{Curve, Fx, Keyframe, Keyframes};

/// Words no plug-in, preset or package name may carry: artists, directors, labels and trademarks.
#[cfg(test)]
pub const BANNED: &[&str] = &[
    "vegas",
    "sony",
    "magix",
    "hype w",
    "meyers",
    "kanye",
    "missy",
    "chemical",
    "black parade",
    "fall out",
    "paramore",
    "panic!",
    "lil ",
    "crank that",
    "heartbreak",
    "flashing lights",
    "g-unit",
    "dipset",
    "helena",
    "movie maker",
    "windows",
    "pro-mist",
    "tiffen",
    "premiere",
    "after effects",
    "final cut",
];

/// One FX of a package: a plug-in and its values (as a user preset holds them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackageFx {
    pub plugin: String,
    #[serde(default)]
    pub params: BTreeMap<String, f32>,
    #[serde(default)]
    pub text: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    #[serde(default)]
    pub desc: String,
    pub fx: Vec<PackageFx>,
    /// Built in (not saved to, nor deleted from, the user's file).
    #[serde(skip)]
    pub builtin: bool,
    /// When the user first saved it (seconds since 1970, UTC); 0 for built-in packages and ones saved before this
    /// was kept. Packages list in this order, oldest first.
    #[serde(default)]
    pub created: u64,
}

/// A built-in package: (plug-in id, built-in preset name) in chain order.
struct Builtin {
    name: &'static str,
    desc: &'static str,
    fx: &'static [(&'static str, &'static str)],
}

const BUILTIN: &[Builtin] = &[
    Builtin {
        name: "Emo Bleach 2005",
        desc: "Bleach bypass, fine grain and a vignette: the desaturated, crushed look of mid-decade emo videos",
        fx: &[("milan.fx.bleach_bypass", "Emo 2005 Bleach"), ("milan.fx.film_grain", "Subtle"), ("milan.fx.vignette", "Default")],
    },
    Builtin {
        name: "Scene Kid Sepia",
        desc: "Warm sepia through a diffusion filter with grain",
        fx: &[("milan.fx.sepia", "Light"), ("milan.fx.soft_contrast", "Warm Vignette"), ("milan.fx.film_grain", "Subtle")],
    },
    Builtin {
        name: "Pop-Punk Cross Process",
        desc: "Cross-processed colour, softened, with 16mm grain",
        fx: &[
            ("milan.fx.cross_process", "Pop-Punk Cross Process"),
            ("milan.fx.soft_contrast", "Soft Moderate Contrast"),
            ("milan.fx.film_grain", "16mm"),
        ],
    },
    Builtin {
        name: "Silver Smoke Mono",
        desc: "High-contrast black and white with flicker and a soft glow",
        fx: &[
            ("milan.fx.black_white", "100% Black and White"),
            ("milan.fx.bleach_bypass", "Silver Retention"),
            ("milan.fx.film_effects", "Circa 1980"),
            ("milan.fx.glow", "White Soft Glow"),
        ],
    },
    Builtin {
        name: "Super 8 Memory",
        desc: "Home-movie film: gate weave and dust, heavy grain, a light leak and a dark edge",
        fx: &[
            ("milan.fx.film_effects", "Super 8 Memory"),
            ("milan.fx.film_grain", "Super 8"),
            ("milan.fx.light_leak", "Default"),
            ("milan.fx.vignette", "Strong"),
        ],
    },
    Builtin {
        name: "Camcorder 2003",
        desc: "A consumer camcorder on tape, date stamp and all",
        fx: &[(plugins::mvfx::VHS_PLUGIN, "Camcorder 2003"), ("milan.fx.add_noise", "Default")],
    },
    Builtin {
        name: "Webcam 2007",
        desc: "A bedroom webcam upload: blocky, noisy and choppy",
        fx: &[("milan.fx.webcam", "Webcam 2007"), ("milan.fx.stutter", "Step Print"), ("milan.fx.add_noise", "Default")],
    },
    Builtin {
        name: "Datamosh 2009",
        desc: "Pictures smearing along the motion of the next, with glitches and split colour",
        fx: &[("milan.fx.datamosh", "Datamosh 2009"), ("milan.fx.glitch", "Light"), ("milan.fx.rgb_split", "Default")],
    },
    Builtin {
        name: "Crunk Bling Glow",
        desc: "Saturated colour, a gold glow and star glints on every highlight",
        fx: &[("milan.fx.hsl", "Saturate"), ("milan.fx.glow", "Crunk Bling Glow"), ("milan.fx.starburst", "Bling")],
    },
    Builtin {
        name: "Club Strobe",
        desc: "Strobing white flashes, an intense glow and a shake on the beat",
        fx: &[("milan.fx.camera_shake", "Beat Hit 120 BPM"), ("milan.fx.glow", "White Intense Glow"), ("milan.fx.strobe", "Club Strobe")],
    },
    Builtin {
        name: "Fisheye Widescreen",
        desc: "A fisheye lens, saturated colour and 2.35 letterbox bars",
        fx: &[("milan.fx.spherize", "Fisheye"), ("milan.fx.hsl", "Saturate"), ("milan.fx.letterbox", "Default")],
    },
    Builtin {
        name: "CRT Broadcast",
        desc: "Re-shot off a television: aperture grill, interlace and split colour",
        fx: &[("milan.fx.tv_simulator", "TV Look"), ("milan.fx.rgb_split", "Default")],
    },
    Builtin {
        name: "R&B Soft Glow",
        desc: "Glamour diffusion: a soft, warm, glowing picture",
        fx: &[("milan.fx.soft_contrast", "R&B Soft Glow"), ("milan.fx.glow", "White Soft Glow")],
    },
    Builtin {
        name: "Night Vision Hustle",
        desc: "Green night-vision with grain and a heavy vignette",
        fx: &[("milan.fx.night_vision", "Night Vision Hustle"), ("milan.fx.add_noise", "Grainy"), ("milan.fx.vignette", "Strong")],
    },
    Builtin {
        name: "Step Print Smear",
        desc: "Step-printed motion that smears into itself",
        fx: &[("milan.fx.stutter", "Step Print"), ("milan.fx.echo", "Step Print Smear")],
    },
];

/// Plug-ins a built-in package may name that are not built in, and so may be missing (turned off in the Plug-In
/// Manager, or a build without them): the name a package that needs one shows.
const NOT_BUILT_IN: &[(&str, &str)] = &[(plugins::mvfx::VHS_PLUGIN, "VHS")];

/// The name of plug-in `id`: its own, or for one that is missing, the name `NOT_BUILT_IN` gives (else its id).
fn name_of(id: &str) -> &str {
    plugins::find(id).map(|i| i.name).or_else(|| NOT_BUILT_IN.iter().find(|n| n.0 == id).map(|n| n.1)).unwrap_or(id)
}

/// The built-in packages, resolved to values. One whose plug-in is missing still lists, with "needs <plug-in>" in its
/// description; that FX has no values here and is added bypassed (`instantiate`), as a missing OFX FX in a project
/// is. A built-in plug-in or preset this build lacks would be a bug (`every_builtin_package_loads`).
pub fn builtins() -> Vec<Package> {
    BUILTIN
        .iter()
        .map(|b| {
            let mut needs = Vec::new();
            let fx =
                b.fx.iter()
                    .map(|&(id, preset)| {
                        let info = plugins::find(id);
                        if info.is_none() {
                            needs.push(name_of(id));
                        }
                        let pr = info.and_then(|info| info.presets.iter().find(|p| p.name == preset));
                        PackageFx {
                            plugin: id.into(),
                            params: pr.map(|pr| pr.vals.iter().map(|&(k, v)| (k.to_string(), v)).collect()).unwrap_or_default(),
                            text: pr.map(|pr| pr.text.iter().map(|&(k, v)| (k.to_string(), v.to_string())).collect()).unwrap_or_default(),
                        }
                    })
                    .collect();
            let desc = if needs.is_empty() { b.desc.into() } else { format!("{} (needs {})", b.desc, needs.join(", ")) };
            Package { name: b.name.into(), desc, fx, builtin: true, created: 0 }
        })
        .collect()
}

/// Every package by date created, oldest first: the built-in ones (in their own order), then the user's in the order
/// they were saved (ones saved before dates were kept first, in the file's order).
pub fn all() -> Vec<Package> {
    let mut v = builtins();
    v.extend(sorted(load_user()));
    v
}

/// The user's packages oldest first; a stable sort, so equal dates keep the file's order.
fn sorted(mut v: Vec<Package>) -> Vec<Package> {
    v.sort_by_key(|p| p.created);
    v
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The package's FX as new instances (fresh ids, single keys at 0); FX of a plug-in that is missing stay, bypassed,
/// with the values the package has for them (as a missing OFX FX in a project keeps its settings).
pub fn instantiate(p: &Package) -> Vec<Fx> {
    let key = |v| Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Curve::Linear }] };
    p.fx.iter()
        .map(|f| {
            let u = UserPreset { plugin: f.plugin.clone(), name: String::new(), params: f.params.clone(), text: f.text.clone() };
            match plugins::find(&f.plugin) {
                Some(info) => plugins::new_user_fx(info, &u),
                None => Fx {
                    id: uuid::Uuid::new_v4().to_string(),
                    plugin: f.plugin.clone(),
                    enabled: false,
                    blob: Default::default(),
                    params: f.params.iter().map(|(k, &v)| (k.clone(), key(v))).collect(),
                    text: f.text.clone(),
                    auto: Default::default(),
                },
            }
        })
        .collect()
}

/// A chain's enabled FX at time `t` as a package named `name`.
pub fn of_chain(chain: &[Fx], name: &str, t: f64) -> Package {
    let fx = chain
        .iter()
        .filter(|f| f.enabled)
        .map(|f| {
            let u = plugins::user_preset_of(f, name, t);
            PackageFx { plugin: u.plugin, params: u.params, text: u.text }
        })
        .collect();
    Package { name: name.into(), desc: String::new(), fx, builtin: false, created: now() }
}

/// A package's chooser tile as the UI thread draws it: its chain on the sample picture, hosted FX (OFX) left out. The
/// whole chain renders in the background (`thumbs::hosted`, with `instantiate`'s chain) and replaces it.
pub fn thumb(p: &Package) -> crate::Rgba8Image {
    let mut img = crate::thumbs::sample();
    for f in instantiate(p).into_iter().filter(|f| !crate::ofx::is_hosted(&f.plugin)) {
        if let Some(mut e) = plugins::eval(&f, 0.0) {
            super::frame_vals(&mut e, 0.0, 30.0);
            crate::vfx::apply(&mut img, &e, 1);
        }
    }
    img
}

/// What a package's chain is called in a tile's hover: its plug-ins.
pub fn summary(p: &Package) -> String {
    p.fx.iter().map(|f| name_of(&f.plugin)).collect::<Vec<_>>().join(" + ")
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Moves on every save and delete, and when the OFX plug-ins change (a package may need one): the chooser lists the
/// packages again.
pub fn generation() -> u64 {
    GENERATION.load(Relaxed) + crate::ofx::generation()
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("MilanPro").join("fx_packages.json"))
}

/// The user's packages; none when the file is missing or unreadable.
pub fn load_user() -> Vec<Package> {
    path().and_then(|p| read(&p).ok()).unwrap_or_default()
}

/// Add `p`, replacing a user package of the same name.
pub fn save_user(p: Package) -> io::Result<()> {
    let r = write(&path().ok_or_else(|| io::Error::other("APPDATA is not set"))?, p);
    GENERATION.fetch_add(1, Relaxed);
    r
}

pub fn delete_user(name: &str) -> io::Result<()> {
    let r = rewrite(&path().ok_or_else(|| io::Error::other("APPDATA is not set"))?, |all| all.retain(|q| q.name != name));
    GENERATION.fetch_add(1, Relaxed);
    r
}

/// A missing file is empty; a damaged one is an error, so a save never overwrites packages it could not read.
fn read(path: &Path) -> io::Result<Vec<Package>> {
    match std::fs::read_to_string(path) {
        // Packages saved with VHS (Classic) get the VHS plug-in.
        Ok(s) => {
            let mut v: serde_json::Value = serde_json::from_str(&s)?;
            plugins::mvfx::upgrade_old_vhs(&mut v);
            Ok(serde_json::from_value(v)?)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Saving over a package of the same name keeps its place: its date created stays.
fn write(path: &Path, mut p: Package) -> io::Result<()> {
    rewrite(path, |all| {
        if let Some(old) = all.iter().find(|q| q.name == p.name) {
            p.created = old.created;
        }
        all.retain(|q| q.name != p.name);
        all.push(p);
    })
}

fn rewrite(path: &Path, f: impl FnOnce(&mut Vec<Package>)) -> io::Result<()> {
    let mut all = read(path)?;
    f(&mut all);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&all)?)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::{eval, find, new_fx};

    /// Every built-in package loads: each built-in FX and preset it names exists, the chain renders, and no name
    /// carries an artist or trademark. (A plug-in that is not built in, such as VHS, may be missing here:
    /// `a_package_whose_plugin_is_missing_still_lists`, and `vhs_plugin_camcorder_package` with it.)
    #[test]
    fn every_builtin_package_loads() {
        for b in BUILTIN {
            for &(id, preset) in b.fx.iter().filter(|f| !NOT_BUILT_IN.iter().any(|n| n.0 == f.0)) {
                let info = find(id).unwrap_or_else(|| panic!("{}: {id} is built in", b.name));
                assert!(info.presets.iter().any(|p| p.name == preset), "{}: {id} has the preset {preset}", b.name);
            }
        }
        let b = builtins();
        assert_eq!(b.len(), BUILTIN.len());
        for p in &b {
            assert!(!p.fx.is_empty() && !p.desc.is_empty(), "{}", p.name);
            assert!(BANNED.iter().all(|w| !p.name.to_lowercase().contains(w)), "{}", p.name);
            let chain = instantiate(p);
            assert_eq!(chain.len(), p.fx.len());
            let mut img = crate::thumbs::sample();
            for f in chain.iter().filter(|f| find(&f.plugin).is_some()) {
                let mut e = eval(f, 0.5).unwrap_or_else(|| panic!("{}: {} runs", p.name, f.plugin));
                crate::mvfx::frame_vals(&mut e, 0.5, 30.0);
                crate::vfx::apply(&mut img, &e, 1);
            }
            // A chain of FX that only read earlier frames (Stutter, Echo) leaves a still as it is.
            let timeless = p.fx.iter().all(|f| crate::mvfx::temporal::reads_sources(&f.plugin));
            assert!(timeless || img.pixels != crate::thumbs::sample().pixels, "{} changes the picture", p.name);
        }
    }

    /// Camcorder 2003 without the VHS plug-in (turned off, or a build without it; as in these tests): it still lists,
    /// says it needs VHS, and applies with VHS added bypassed (no values, as the plug-in's presets are not known)
    /// and Add Noise as usual.
    #[test]
    fn a_package_whose_plugin_is_missing_still_lists() {
        use crate::plugins::mvfx::VHS_PLUGIN;
        if find(VHS_PLUGIN).is_some() {
            return; // registered by an earlier test in this process (the ignored `vhs_plugin` ones)
        }
        let all = builtins();
        let cam = all.iter().find(|p| p.name == "Camcorder 2003").expect("listed without the plug-in");
        assert_eq!(cam.desc, "A consumer camcorder on tape, date stamp and all (needs VHS)");
        assert_eq!(summary(cam), "VHS + Add Noise");
        assert!(cam.fx[0].plugin == VHS_PLUGIN && cam.fx[0].params.is_empty() && cam.fx[0].text.is_empty());
        assert!(all.iter().filter(|p| p.name != "Camcorder 2003").all(|p| !p.desc.contains("needs")), "only the one that needs it");
        let chain = instantiate(cam);
        assert_eq!(chain.iter().map(|f| (f.plugin.as_str(), f.enabled)).collect::<Vec<_>>(), [(VHS_PLUGIN, false), ("milan.fx.add_noise", true)]);
        let noise = find("milan.fx.add_noise").unwrap();
        assert_eq!(eval(&chain[1], 0.0), eval(&new_fx(noise, noise.presets.first()), 0.0));
        // Its tile still renders (Add Noise alone).
        assert_ne!(thumb(cam).pixels, crate::thumbs::sample().pixels);
        // A user package naming a missing plug-in keeps that FX's values, bypassed, as a project keeps a missing OFX FX's.
        let mine = Package {
            name: "Mine".into(),
            desc: String::new(),
            fx: vec![PackageFx {
                plugin: VHS_PLUGIN.into(),
                params: [("video_noise".to_string(), 900.0)].into(),
                text: [("stamp_text".to_string(), "REC".to_string())].into(),
            }],
            builtin: false,
            created: 0,
        };
        let f = &instantiate(&mine)[0];
        assert!(!f.enabled && f.params["video_noise"].keys[0].v == 900.0 && f.text["stamp_text"] == "REC");
    }

    /// FX Packages saved with VHS (Classic) read as the VHS plug-in's, values mapped (`plugins::mvfx::upgrade_old_vhs`).
    #[test]
    fn a_saved_vhs_classic_package_reads_as_the_plugin() {
        let dir = std::env::temp_dir().join("milan-agent").join("mvfx").join(format!("old-vhs-packages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("fx_packages.json");
        let old = r#"[{"name": "Tape", "desc": "", "fx": [
            {"plugin": "milan.fx.vhs", "params": {"bleed": 0.5, "tracking": 0.3, "jitter": 0.2, "noise": 0.4, "stamp": 1.0}, "text": {"stamp_text": "REC"}},
            {"plugin": "milan.fx.add_noise", "params": {"level": 0.1}, "text": {}}]}]"#;
        std::fs::write(&file, old).unwrap();
        let back = read(&file).unwrap();
        let vhs = &back[0].fx[0];
        assert_eq!(vhs.plugin, crate::plugins::mvfx::VHS_PLUGIN);
        let want: BTreeMap<String, f32> = [
            ("color_bleed_horiz", 3.0),
            ("vhs_head_switching", 1.0),
            ("vhs_edge_wave", 2.0),
            ("video_noise", 1680.0),
            ("video_chroma_noise", 3277.0),
            ("stamp", 1.0),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .into();
        assert_eq!((&vhs.params, &vhs.text["stamp_text"]), (&want, &"REC".to_string()));
        assert_eq!(back[0].fx[1].params["level"], 0.1, "Add Noise unchanged");
        // Saved again, the file names the plug-in.
        write(&file, Package { name: "Other".into(), ..back[0].clone() }).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains("milan.fx.vhs"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A chain saved as a package, written, read back and applied gives the same FX values; saving again under the
    /// name replaces it; a damaged file is not overwritten.
    #[test]
    fn package_save_apply_round_trip() {
        let dir = std::env::temp_dir().join("milan-agent").join("mvfx").join(format!("packages-{}", std::process::id()));
        let file = dir.join("fx_packages.json");
        let _ = std::fs::remove_dir_all(&dir);
        let glow = find("milan.fx.glow").unwrap();
        let mut chain = vec![
            new_fx(glow, glow.presets.iter().find(|p| p.name == "Crunk Bling Glow")),
            new_fx(find("milan.fx.gradient_map").unwrap(), find("milan.fx.gradient_map").unwrap().presets.get(1)),
        ];
        let mut off = new_fx(find("milan.fx.invert").unwrap(), None);
        off.enabled = false;
        chain.push(off);
        let pkg = of_chain(&chain, "My Look", 0.0);
        assert_eq!(pkg.fx.len(), 2, "bypassed FX stay out");
        write(&file, pkg.clone()).unwrap();
        write(&file, Package { name: "Other".into(), ..pkg.clone() }).unwrap();
        write(&file, pkg.clone()).unwrap();
        let back = read(&file).unwrap();
        assert_eq!(back.len(), 2);
        let mine = back.iter().find(|p| p.name == "My Look").unwrap();
        assert_eq!(mine, &pkg);
        let applied = instantiate(mine);
        for (a, b) in applied.iter().zip(&chain) {
            assert_eq!(eval(a, 0.0), eval(b, 0.0));
            assert_ne!(a.id, b.id, "fresh instances");
        }
        rewrite(&file, |all| all.retain(|p| p.name != "Other")).unwrap();
        assert_eq!(read(&file).unwrap().len(), 1);
        std::fs::write(&file, "{ damaged").unwrap();
        assert!(write(&file, pkg).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ damaged");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Packages list by date created, oldest first: the built-in ones, then the user's as saved; saving over one keeps
    /// its date (and place), and ones without a date (saved before dates were kept) come first in the file's order.
    #[test]
    fn packages_list_by_date_created() {
        let dir = std::env::temp_dir().join("milan-agent").join("mvfx").join(format!("package-dates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("fx_packages.json");
        let _ = std::fs::remove_file(&file);
        let pk = |name: &str, created: u64| Package { name: name.into(), desc: String::new(), fx: Vec::new(), builtin: false, created };
        write(&file, pk("Zebra", 300)).unwrap();
        write(&file, pk("Apple", 500)).unwrap();
        write(&file, pk("Old B", 0)).unwrap();
        write(&file, pk("Mango", 400)).unwrap();
        write(&file, pk("Old A", 0)).unwrap();
        // Saved again later: keeps its date.
        write(&file, pk("Zebra", 900)).unwrap();
        let names: Vec<String> = sorted(read(&file).unwrap()).into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Old B", "Old A", "Zebra", "Mango", "Apple"]);
        std::fs::remove_dir_all(&dir).unwrap();
        // Built-in packages first, in their own order.
        let b: Vec<String> = builtins().into_iter().map(|p| p.name).collect();
        assert_eq!(b, BUILTIN.iter().map(|b| b.name.to_string()).collect::<Vec<_>>());
        assert!(of_chain(&[], "New", 0.0).created > 0);
    }
}
