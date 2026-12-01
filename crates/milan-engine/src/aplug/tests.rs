//! R34a/R34b/R35 tests. The ones marked `#[ignore]` need the built host (`cargo build --release`) and build the test
//! plug-ins (tools/vst3-test-plugin, tools/clap-test-plugin); run them one at a time:
//! cargo test --release -p milan-engine -- --ignored --test-threads=1 aplug::
use super::*;
use crate::ofx::proto::EditorOp;
use crate::ofx::scan;
use crate::project::{Curve, Keyframe, Keyframes};
use std::sync::OnceLock;

fn desc() -> AudioDesc {
    AudioDesc {
        format: "vst3".into(),
        id: "ABCDEF0123456789ABCDEF0123456789".into(),
        name: "Thing".into(),
        vendor: "Acme".into(),
        params: vec![
            AParam { id: 7, name: "Gain".into(), max: 1.0, default: 0.5, automatable: true, ..Default::default() },
            AParam { id: 8, name: "Mode".into(), steps: 2, max: 1.0, options: vec!["A".into(), "B".into(), "C".into()], ..Default::default() },
            AParam { id: 9, name: "On".into(), steps: 1, max: 1.0, default: 1.0, ..Default::default() },
            AParam { id: 10, name: "Secret".into(), max: 1.0, hidden: true, ..Default::default() },
            AParam { id: 11, name: "Bypass".into(), steps: 1, max: 1.0, bypass: true, ..Default::default() },
        ],
        latency: 64,
        ..Default::default()
    }
}

/// VST3 values are normalized, stepped ones step indices; hidden and bypass parameters are not controls; CLAP values
/// are plain.
#[test]
fn parameters_map_both_ways() {
    let _registry = crate::ofx::registry_test_lock();
    let d = desc();
    let sp = specs(&d);
    assert_eq!(sp.iter().map(|s| s.1.key).collect::<Vec<_>>(), ["p7", "p8", "p9"]);
    assert!(matches!(sp[0].1.kind, ParamKind::Float { min, max, default } if min == 0.0 && max == 1.0 && default == 0.5));
    assert!(matches!(sp[1].1.kind, ParamKind::Choice { options, default: 0 } if options == ["A", "B", "C"]));
    assert!(matches!(sp[2].1.kind, ParamKind::Bool { default: true }));
    assert_eq!((to_milan(&d.params[1], 0.5), to_plug(&d.params[1], 2.0)), (1.0, 1.0));
    assert_eq!((to_milan(&d.params[2], 1.0), to_plug(&d.params[2], 0.0)), (1.0, 0.0));
    let clap = AParam { id: 1, steps: 3, min: 2.0, max: 5.0, options: vec!["2".into(), "3".into(), "4".into(), "5".into()], ..Default::default() };
    assert_eq!((to_milan(&clap, 4.0), to_plug(&clap, 3.0)), (2.0, 5.0));
    let plain = AParam { id: 2, min: -24.0, max: 24.0, default: 0.0, ..Default::default() };
    assert_eq!((to_milan(&plain, -6.0), to_plug(&plain, 30.0)), (-6.0, 24.0));
    // The registry entry.
    let cache = ScanCache {
        version: 2,
        binaries: vec![scan::Binary { path: PathBuf::from(r"C:\x\Thing.vst3"), audio: vec![d.clone()], ..Default::default() }],
    };
    set_registry(&cache, &OfxPrefs::default());
    let id = id_of(&d);
    assert_eq!(id, "vst3:ABCDEF0123456789ABCDEF0123456789");
    let info = crate::plugins::find(&id).expect("registered");
    assert_eq!((info.name, info.group, info.kind), ("Thing", "Acme", PluginKind::AudioFx));
    assert!(crate::plugins::catalog(PluginKind::AudioFx).any(|i| i.id == id));
    assert_eq!(latency(&id), 64);
    assert_eq!(entries().len(), 1);
    assert!(!is_bypassed(&id) && is_bypassed("clap:nope") && !is_bypassed("milan.afx.eq"));
    assert!(bypassed_because(&id).is_none());
    assert!(bypassed_because("clap:com.example.gone").unwrap().contains("not installed"));
    // A bypassed plug-in (failed, or turned off) passes the sound through undelayed: PDC delays nothing for it.
    lock(&FAILED).insert(id.clone(), "crashed".into());
    assert_eq!(latency(&id), 0, "failed");
    lock(&FAILED).remove(&id);
    let mut off = OfxPrefs::default();
    off.disabled.insert(id.clone());
    set_registry(&cache, &off);
    assert!(crate::plugins::find(&id).is_none() && label(&id) == Some("Thing (off)".into()) && bypassed_because(&id).unwrap().contains("turned off"));
    assert_eq!(latency(&id), 0, "turned off");
    set_registry(&ScanCache::default(), &OfxPrefs::default());
    assert_eq!(label(&id), Some("ABCDEF0123456789ABCDEF0123456789 (missing)".into()));
}

/// Buses: the channel-order mapping, explicit both ways. Milan's (FFmpeg's) order is L R C LFE BL BR SL SR (5.1:
/// L R C LFE Ls Rs). VST3 channels are the arrangement's speakers in bit order: k51 is L R C Lfe Ls Rs, k71Music
/// (= k71CineSideFill) L R C Lfe Ls Rs Sl Sr with Ls Rs the rear pair; CLAP channels follow the plug-in's surround
/// channel map, whatever its order.
#[test]
fn layouts_map_channels_to_milans_order() {
    use layout::*;
    // The arrangements asked for are the SDK's constants (kMono, kStereo, k51, k71Music).
    assert_eq!([1, 2, 6, 8].map(vst3_arrangement), [Some(1 << 19), Some(3), Some(63), Some(1599)]);
    assert_eq!(vst3_arrangement(4), None);
    assert_eq!(vst3_order(1 << 19, 1), Some(vec![0]));
    assert_eq!(vst3_order(3, 2), Some(vec![0, 1]));
    assert_eq!(vst3_order(63, 6), Some(vec![0, 1, 2, 3, 4, 5]));
    assert_eq!(vst3_order(1599, 8), Some(vec![0, 1, 2, 3, 4, 5, 6, 7]), "k71Music: Ls Rs are Milan's BL BR, Sl Sr its SL SR");
    // A 5.1 with side surrounds (L R C Lfe Sl Sr) lands on the same channels; k71CineFullFront (Lc Rc) has no place.
    assert_eq!(vst3_order(0b11000001111, 6), Some(vec![0, 1, 2, 3, 4, 5]));
    assert_eq!(vst3_order(255, 8), None, "k71CineFullFront");
    assert_eq!(vst3_order(63, 8), None, "too few channels");
    // CLAP: FFmpeg's order is the identity; a plug-in's own order (sides before backs) is mapped by id.
    use clap_ch::*;
    assert_eq!(clap_order(clap_map(6).unwrap(), 6), Some(vec![0, 1, 2, 3, 4, 5]));
    assert_eq!(clap_order(clap_map(8).unwrap(), 8), Some(vec![0, 1, 2, 3, 4, 5, 6, 7]));
    assert_eq!(clap_order(&[FL, FR, FC, LFE, SL, SR, BL, BR], 8), Some(vec![0, 1, 2, 3, 6, 7, 4, 5]));
    assert_eq!(clap_order(&[FL, FR, LFE, FC, SL, SR], 6), Some(vec![0, 1, 3, 2, 4, 5]));
    assert_eq!(clap_order(&[FL, FR, FC, LFE, BL, BL], 6), None, "a channel twice");
    assert_eq!(clap_mask(clap_map(6).unwrap()), 0b111111);
    // Fallbacks: the node's layout, else the front pair (stereo), else one per channel; stereo on a mono node.
    let takes = |l: &'static [u32]| move |w| l.contains(&w);
    assert_eq!(fit(takes(&[1, 2, 6, 8]), 6), Some(Fit::Exact));
    assert_eq!(fit(takes(&[1, 2]), 6), Some(Fit::Front));
    assert_eq!(fit(takes(&[2]), 8), Some(Fit::Front));
    assert_eq!(fit(takes(&[1]), 8), Some(Fit::PerChannel));
    assert_eq!(fit(takes(&[1]), 2), Some(Fit::PerChannel));
    assert_eq!(fit(takes(&[2]), 1), Some(Fit::StereoOnMono));
    assert_eq!(fit(takes(&[6]), 8), None);
    assert_eq!(fit(takes(&[6]), 2), None);
    assert_eq!(
        [Fit::Exact, Fit::Front, Fit::PerChannel, Fit::StereoOnMono].map(|f| f.shape(if f == Fit::StereoOnMono { 1 } else { 6 })),
        [(6, 1), (2, 1), (1, 6), (2, 1)]
    );
    for (f, node) in [(Fit::Exact, 8), (Fit::Front, 6), (Fit::PerChannel, 2), (Fit::StereoOnMono, 1), (Fit::Exact, 1)] {
        let (bus, copies) = f.shape(node);
        assert_eq!(Fit::of_run((node, bus, copies)), Some(f), "{f:?} on {node}");
    }
    assert_eq!(list(&[]), "stereo");
    assert_eq!(list(&[1, 2, 6, 8]), "mono, stereo, 5.1, 7.1");
    // Blocks: gathered by the order, scattered back, the rest passed through, two onto one averaged.
    let node: Vec<f32> = (0..12).map(|k| k as f32).collect(); // two 6-channel frames
    let mut bufs = vec![Vec::new(); 2];
    gather(&node, 6, &[0, 1], &mut bufs);
    assert_eq!(bufs, [vec![0.0, 6.0], vec![1.0, 7.0]]);
    let mut sc = Scatter::new(2, 6);
    sc.add(&[0, 1], &[vec![10.0, 16.0], vec![11.0, 17.0]]);
    let mut out = vec![0.0; 12];
    let mut through = Through::default();
    sc.finish(&node, &mut out, &mut through, 0);
    assert_eq!(out, [10.0, 11.0, 2.0, 3.0, 4.0, 5.0, 16.0, 17.0, 8.0, 9.0, 10.0, 11.0]);
    // With a latency the channels it does not process are delayed as long, across blocks.
    let mut through = Through::default();
    let mut outs = Vec::new();
    for b in 0..2 {
        let mut sc = Scatter::new(2, 6);
        sc.add(&[0, 1], &[vec![0.0; 2], vec![0.0; 2]]);
        let block: Vec<f32> = node.iter().map(|v| v + 100.0 * b as f32).collect();
        let mut out = vec![0.0; 12];
        sc.finish(&block, &mut out, &mut through, 3);
        outs.extend(out.chunks(6).map(|f| f[2]));
    }
    assert_eq!(outs, [0.0, 0.0, 0.0, 2.0], "channel 2 (2, 8, 102, 108) three frames late");
    let mut sc = Scatter::new(1, 1);
    sc.add(&[0, 0], &[vec![1.0], vec![3.0]]);
    let mut out = vec![0.0; 1];
    sc.finish(&[5.0], &mut out, &mut Through::default(), 0);
    assert_eq!(out, [2.0]);
}

/// Ramps: a moving parameter gets a point every `RAMP` frames, at each key and the frame before it (a Hold key steps
/// on its own frame) and on the block's last frame; a block where it does not move gets none.
#[test]
fn ramps_have_a_point_every_32_frames_and_at_keys() {
    let key = |t: f64, v: f32, curve| Keyframe { t, v, curve };
    let lin = Keyframes { keys: vec![key(0.0, 0.0, Curve::Linear), key(0.1, 1.0, Curve::Linear)] };
    let pts = ramp_points(&lin, 0.0, BLOCK, |v| v).expect("it moves");
    assert_eq!(pts.iter().map(|p| p.0).collect::<Vec<_>>(), (0..BLOCK as u32).step_by(RAMP).chain([1023]).collect::<Vec<_>>());
    assert!(pts.iter().all(|&(f, v)| (v - f as f32 / 4800.0).abs() < 1e-6), "{pts:?}");
    // The values go through the control's resolution (a clamp here).
    let clamped = ramp_points(&lin, 0.0, BLOCK, |v| v.min(0.1)).unwrap();
    assert!(clamped.iter().all(|p| p.1 <= 0.1));
    // A Hold key at 0.05 s, frame 352 of the block from frame 2048.
    let hold = Keyframes { keys: vec![key(0.0, 0.25, Curve::Hold), key(0.05, 0.75, Curve::Hold)] };
    let pts = ramp_points(&hold, 2048.0 / 48_000.0, BLOCK, |v| v).expect("it steps");
    assert!(pts.contains(&(351, 0.25)) && pts.contains(&(352, 0.75)), "{pts:?}");
    assert!(ramp_points(&hold, 0.0, BLOCK, |v| v).is_none(), "before the step");
    assert!(ramp_points(&hold, 0.2, BLOCK, |v| v).is_none(), "after it");
    assert!(ramp_points(&Keyframes { keys: vec![key(0.0, 1.0, Curve::Linear)] }, 0.0, BLOCK, |v| v).is_none(), "one key");
}

// ---- With the plug-in host and the test plug-ins. Run after `cargo build --release`.

/// The test modules, built once, in a folder of their own under %TEMP%\milan-agent\r34\plugins.
fn test_modules() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        assert!(client::host_exe().is_some(), "build milan-plugin-host first: cargo build --release");
        // R50: the repository root (this crate is crates/milan-engine).
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("crates/<crate>").to_path_buf();
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let build = |tool: &str| {
            let target = repo.join("target").join(tool);
            let mut cmd = std::process::Command::new(&cargo);
            cmd.args(["build", "--release", "--offline", "--quiet", "--manifest-path"])
                .arg(repo.join("tools").join(tool).join("Cargo.toml"))
                .arg("--target-dir")
                .arg(&target);
            let st = crate::proc::output(&mut cmd).expect("cargo runs");
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
            target.join("release")
        };
        let vst3 = build("vst3-test-plugin").join("milan_vst3_test.dll");
        let clap = build("clap-test-plugin").join("milan_clap_test.dll");
        let place = |dir: PathBuf| -> std::io::Result<PathBuf> {
            let bin = dir.join("MilanTest.vst3").join("Contents").join("x86_64-win");
            std::fs::create_dir_all(&bin)?;
            std::fs::copy(&vst3, bin.join("MilanTest.vst3"))?;
            let res = dir.join("MilanTest.vst3").join("Contents").join("Resources");
            std::fs::create_dir_all(&res)?;
            std::fs::write(res.join("moduleinfo.json"), MODULEINFO)?;
            std::fs::copy(&clap, dir.join("MilanTestGain.clap"))?;
            Ok(dir)
        };
        let base = std::env::temp_dir().join("milan-agent").join("r34").join("plugins");
        place(base.clone()).or_else(|_| place(base.join(format!("run-{}", std::process::id())))).unwrap()
    })
    .clone()
}

/// What the VST3 SDK's moduleinfotool would write for the test module (its class ids as the host spells them).
const MODULEINFO: &str = r#"{
  "Name": "MilanTest",
  "Version": "1.0.0",
  "Factory Info": {
    "Vendor": "Milan Test",
    "URL": "https://github.com/MeridianNLE",
    "E-Mail": "",
    "Flags": {
      "Unicode": true,
      "Classes Discardable": false,
      "Component Non Discardable": false,
    },
  },
  "Classes": [
    {
      "CID": "614C694D546E7365744761696E000001",
      "Category": "Audio Module Class",
      "Name": "Milan Test Gain",
      "Vendor": "Milan Test",
      "Version": "1.0.0",
      "SDKVersion": "VST 3.7.9",
      "Sub Categories": [
        "Fx",
        "Tools",
      ],
      "Class Flags": 1,
      "Cardinality": 2147483647,
      "Snapshots": [],
    },
  ],
}
"#;

fn registered() -> ScanCache {
    let cache = scan::scan(&[test_modules()], &ScanCache::default(), false, &scan::describe_binary);
    crate::ofx::set_registry(&cache, &Default::default());
    cache
}

/// The registered test effects: (gain, crash, hang, clap gain).
fn ids() -> [String; 4] {
    let find = |name: &str| {
        entries().into_iter().find(|e| e.name == name).map(|e| e.id).unwrap_or_else(|| panic!("{name} is not registered: {:?}", entries()))
    };
    [find("Milan Test Gain"), find("Milan Test Crash"), find("Milan Test Hang"), find("Milan Test CLAP Gain")]
}

fn sine(hz: f64, amp: f32, n: usize) -> Vec<f32> {
    (0..n).map(|k| amp * (std::f64::consts::TAU * hz * k as f64 / crate::audio::RATE as f64).sin() as f32).collect()
}

fn stereo(v: &[f32]) -> Vec<f32> {
    v.iter().flat_map(|&x| [x, x]).collect()
}

fn left(v: &[f32]) -> Vec<f32> {
    v.iter().step_by(2).copied().collect()
}

fn fx_of(id: &str, vals: &[(&str, f32)]) -> Fx {
    let mut f = crate::plugins::new_fx(crate::plugins::find(id).expect("registered"), None);
    for &(k, v) in vals {
        f.params.insert(k.into(), Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Curve::Linear }] });
    }
    f
}

/// R34a acceptance: the test module is scanned through the host (its three effects, their parameters, the program
/// list, the vendor grouping, moduleinfo.json agreeing) and the CLAP module too.
#[test]
#[ignore]
fn vst3_and_clap_modules_are_scanned() {
    let _registry = crate::ofx::registry_test_lock();
    let cache = registered();
    let vst3 = cache.binaries.iter().find(|b| scan::kind_of(&b.path) == "vst3").expect("the VST3 module");
    assert!(vst3.errors.is_empty(), "{:?}", vst3.errors);
    assert_eq!(
        vst3.audio.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
        ["Milan Test Gain", "Milan Test Crash", "Milan Test Hang", "Milan Test Surround", "Milan Test Mono", "Milan Test Ducker"]
    );
    // Buses: the layouts each one's main bus takes.
    assert_eq!(vst3.audio.iter().map(|a| a.layouts.clone()).collect::<Vec<_>>(), [vec![2], vec![2], vec![2], vec![1, 2, 6, 8], vec![1], vec![2]]);
    // Side-chain: the ducker's aux input bus, stereo.
    assert_eq!(vst3.audio.iter().map(|a| a.sidechain).collect::<Vec<_>>(), [0, 0, 0, 0, 0, 2]);
    let gain = &vst3.audio[0];
    assert_eq!(
        (gain.vendor.as_str(), gain.category.as_str(), gain.latency, gain.has_editor, gain.error.as_str()),
        ("Milan Test", "Fx|Tools", 64, true, "")
    );
    assert_eq!(gain.params.iter().map(|p| (p.id, p.name.as_str(), p.steps)).collect::<Vec<_>>(), [(0, "Gain", 0), (1, "Wet", 0), (2, "Program", 2)]);
    assert_eq!(gain.params[2].options, ["Unity", "Half", "Double"]);
    assert!(gain.params[2].program);
    let clap = cache.binaries.iter().find(|b| scan::kind_of(&b.path) == "clap").expect("the CLAP module");
    assert!(clap.errors.is_empty(), "{:?}", clap.errors);
    assert_eq!(
        clap.audio.iter().map(|a| (a.name.as_str(), a.layouts.clone())).collect::<Vec<_>>(),
        [
            ("Milan Test CLAP Gain", vec![2]),
            ("Milan Test CLAP Surround", vec![1, 2, 6, 8]),
            ("Milan Test CLAP Configs", vec![1, 2, 6, 8]),
            ("Milan Test CLAP Mono", vec![1]),
            ("Milan Test CLAP Ducker", vec![2])
        ]
    );
    assert_eq!(clap.audio.iter().map(|a| a.sidechain).collect::<Vec<_>>(), [0, 0, 0, 0, 2], "the CLAP ducker's side-chain port");
    assert_eq!(layouts(&by_name("Milan Test Surround")).as_deref(), Some("mono, stereo, 5.1, 7.1"));
    assert_eq!(layouts(&by_name("Milan Test CLAP Gain")).as_deref(), Some("stereo"));
    let cg = &clap.audio[0];
    assert_eq!((cg.name.as_str(), cg.vendor.as_str(), cg.latency, cg.error.as_str()), ("Milan Test CLAP Gain", "Milan Test", 32, ""));
    assert_eq!(
        cg.params.iter().map(|p| (p.id, p.name.as_str(), p.min, p.max, p.default)).collect::<Vec<_>>(),
        [(0, "Gain", 0.0, 2.0, 1.0), (1, "Mute", 0.0, 1.0, 0.0)]
    );
    let [g, c, h, cl] = ids();
    assert!(g.starts_with(VST3) && c.starts_with(VST3) && h.starts_with(VST3) && cl.starts_with(CLAP));
    let info = crate::plugins::find(&g).unwrap();
    assert_eq!((info.group, info.kind), ("Milan Test", PluginKind::AudioFx));
    assert!(matches!(info.params[2].kind, ParamKind::Choice { options, .. } if options == ["Unity", "Half", "Double"]));
    assert!(crate::plugins::catalog(PluginKind::AudioFx).filter(|i| is_ext(i.id)).count() >= 4);
    assert_eq!(latency(&g), 64);
    assert_eq!(latency(&cl), 32);
    close_hosts();
}

/// R34a acceptance: the VST3 test gain applies its gain to a sine within 1e-5 (wet 0: no delay); the chain keeps the
/// instance across blocks; a parameter change is heard in the next block.
#[test]
#[ignore]
fn vst3_gain_applies_to_a_sine() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let [g, ..] = ids();
    // Gain 0.75 (normalized) is 1.5x; Wet 0 means the dry path.
    let fx = fx_of(&g, &[("p0", 0.75), ("p1", 0.0)]);
    let x = sine(440.0, 0.4, 4096);
    let mut buf = stereo(&x);
    let mut chain = crate::afx::Chain::default();
    for (k, b) in buf.chunks_mut(2 * BLOCK).enumerate() {
        chain.run(std::slice::from_ref(&fx), k as f64 * BLOCK as f64 / 48_000.0, b);
    }
    assert!(failure(&g).is_none(), "{:?}", failure(&g));
    let y = left(&buf);
    let err = x.iter().zip(&y).map(|(a, b)| (a * 1.5 - b).abs()).fold(0.0f32, f32::max);
    assert!(err < 1e-5, "gain error {err}");
    // Now 2x, and the right channel follows too.
    let fx2 = fx_of(&g, &[("p0", 1.0), ("p1", 0.0)]);
    let mut b2 = stereo(&x[..BLOCK]);
    chain.run(std::slice::from_ref(&fx2), 1.0, &mut b2);
    assert!(b2.iter().zip(stereo(&x[..BLOCK])).all(|(a, b)| (a - b * 2.0).abs() < 1e-5));
    close_hosts();
}

/// R34a acceptance: the 64-sample-latency plug-in (Wet 1: the delayed path) on one track is aligned with a dry track
/// sample-exactly by plug-in delay compensation, in the mixer; a CLAP effect (32 samples) on a third track too.
#[test]
#[ignore]
fn pdc_aligns_a_latent_plug_in_with_a_dry_track() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::mix::tests::{fake_mixer, mix_frames, two_tracks};
    registered();
    let [g, _, _, cl] = ids();
    let (mut p, wet) = two_tracks();
    let n = 4 * BLOCK;
    // Track 1 gets the VST3 delay (gain 1x: p0 0.5, fully wet), track 2 stays dry, track 3 the CLAP delay (gain 1).
    p.timeline.audio_tracks[0].fx = vec![fx_of(&g, &[("p0", 0.5), ("p1", 1.0)])];
    p.timeline.audio_tracks[2].fx = vec![fx_of(&cl, &[("p0", 1.0)])];
    let plan = crate::plan::compile_audio(&p);
    assert_eq!(crate::mix::tests::plan_latency(&plan), 64, "the plan's total latency is the VST3 delay's");
    let mut m = fake_mixer(wet);
    let out = mix_frames(&plan, &mut m, 0, n);
    assert!(failure(&g).is_none() && failure(&cl).is_none(), "{:?} {:?}", failure(&g), failure(&cl));
    // The dry track alone is wet(k); every track plays the same sawtooth, so an aligned sum is 3 * wet(k).
    let want: Vec<f32> = (0..n as i64).map(|k| 3.0 * wet(k)).collect();
    let got = left(&out);
    let first_bad = got.iter().zip(&want).position(|(a, b)| (a - b).abs() > 1e-5);
    assert_eq!(
        first_bad,
        None,
        "misaligned at {first_bad:?}: got {:?}, want {:?}",
        &got[first_bad.unwrap_or(0)..(first_bad.unwrap_or(0) + 4).min(n)],
        &want[first_bad.unwrap_or(0)..(first_bad.unwrap_or(0) + 4).min(n)]
    );
    close_hosts();
}

/// R34b acceptance: a `.vstpreset` written from one instance restores the parameters in another; the state
/// round-trips through the project's text keys; a program change (the program list) sets the plug-in's values and
/// comes back as the plug-in's own edit; a preset of another class is refused.
#[test]
#[ignore]
fn preset_round_trip_restores_parameters() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let [g, ..] = ids();
    let dir = scan::tests::temp("preset");
    let fx = fx_of(&g, &[("p0", 0.9), ("p1", 0.25)]);
    let file = dir.join("mine.vstpreset");
    save_preset(&fx, &file).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let pre = preset::decode(&bytes).unwrap();
    assert!(pre.class_id.eq_ignore_ascii_case(&g[VST3.len()..]) && pre.component.len() == 20);
    assert_eq!(pre.component[..8], (0.9f32 as f64).to_le_bytes(), "the values Milan set reached the processor before its state was read");
    let _ = take_edits();
    let other = fx_of(&g, &[]);
    load_preset(&other, &file).unwrap();
    let ed = take_edits().into_iter().find(|e| e.instance == other.id).expect("an edit with the values");
    let v = |k: &str| ed.values.iter().rev().find(|x| x.0 == k).map(|x| x.1);
    assert_eq!((v("p0"), v("p1"), v("p2")), (Some(0.9), Some(0.25), Some(0.0)));
    // Program 3, "Double", sets the gain to 1.0 (normalized) in the controller (reported as the plug-in's own edit) and
    // in the processor (its state).
    let prog = fx_of(&g, &[("p2", 2.0)]);
    let st = fetch_state(&prog).unwrap();
    let bytes = unb64(&st[STATE_KEY]);
    assert_eq!((bytes[..8].to_vec(), bytes[16..20].to_vec()), (1.0f64.to_le_bytes().to_vec(), 2i32.to_le_bytes().to_vec()));
    // (The controller's edit comes with the next reply that carries edits: a poll, as the FX window makes.)
    editor(&prog, EditorOp::Poll).unwrap();
    let edits = take_edits();
    assert!(edits.iter().any(|e| e.instance == prog.id && e.values.contains(&("p0".to_string(), 1.0))), "{edits:?}");
    let (state, cstate) = ed.state.clone().expect("the state travels with it");
    assert_eq!(unb64(&state).len(), 20);
    assert!(cstate.is_empty());
    // The project keeps the state: a third instance made from it starts there.
    let mut third = fx_of(&g, &[]);
    third.text.insert(STATE_KEY.into(), state);
    let st = fetch_state(&third).unwrap();
    assert_eq!(unb64(&st[STATE_KEY])[..8], (0.9f32 as f64).to_le_bytes(), "a parameter without a stored value stays as the state has it");
    let bad = fx_of(&ids()[1], &[]);
    assert!(load_preset(&bad, &file).unwrap_err().contains("another plug-in"));
    close_hosts();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// R32/R34a acceptance: a crashing and a hanging VST3 effect are contained: the host is killed, the effect is
/// bypassed with a message, and the rest of the chain (the gain of the same module, in a new host) keeps running.
#[test]
#[ignore]
fn crash_and_hang_are_contained() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    client::RENDER_TIMEOUT_MS.store(3000, Ordering::Relaxed);
    let _ = take_events();
    let [g, c, h, _] = ids();
    let x = sine(220.0, 0.5, BLOCK);
    for (bad, word) in [(&c, "crashed"), (&h, "did not answer")] {
        let started = std::time::Instant::now();
        let mut buf = stereo(&x);
        let chain_fx = [fx_of(bad, &[]), fx_of(&g, &[("p0", 1.0), ("p1", 0.0)])];
        let mut chain = crate::afx::Chain::default();
        chain.run(&chain_fx, 0.0, &mut buf);
        let why = failure(bad).expect("recorded");
        assert!(why.contains(word), "{why}");
        assert!(take_events().iter().any(|m| m.contains("bypassed")));
        assert!(bypassed_because(bad).unwrap().contains("kept"));
        assert!(buf.iter().zip(stereo(&x)).all(|(a, b)| (a - b * 2.0).abs() < 1e-5), "{bad} is bypassed, the gain still runs (in a new host)");
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        // Bypassed from now on: no new host, no wait.
        let t = std::time::Instant::now();
        let mut again = stereo(&x);
        chain.run(&chain_fx[..1], 1.0, &mut again);
        assert_eq!(again, stereo(&x));
        assert!(t.elapsed() < std::time::Duration::from_millis(200));
    }
    client::RENDER_TIMEOUT_MS.store(30_000, Ordering::Relaxed);
    clear_failures();
    close_hosts();
}

/// R35 acceptance: the CLAP test plug-in processes audio (gain 1.5 after its 32-sample delay) and keeps its state.
#[test]
#[ignore]
fn clap_plug_in_processes_audio() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let [_, _, _, cl] = ids();
    let fx = fx_of(&cl, &[("p0", 1.5)]);
    let x = sine(1000.0, 0.3, 2 * BLOCK);
    let mut buf = stereo(&x);
    let mut chain = crate::afx::Chain::default();
    for (k, b) in buf.chunks_mut(2 * BLOCK).enumerate() {
        chain.run(std::slice::from_ref(&fx), k as f64 * BLOCK as f64 / 48_000.0, b);
    }
    assert!(failure(&cl).is_none(), "{:?}", failure(&cl));
    let y = left(&buf);
    assert!(y[..32].iter().all(|v| *v == 0.0), "the first 32 samples are the delay line");
    let err = (32..y.len()).map(|k| (y[k] - 1.5 * x[k - 32]).abs()).fold(0.0f32, f32::max);
    assert!(err < 1e-5, "{err}");
    // Mute is a stepped parameter; the state holds both values.
    let muted = fx_of(&cl, &[("p0", 1.5), ("p1", 1.0)]);
    let mut b2 = stereo(&x[..BLOCK]);
    chain.run(std::slice::from_ref(&muted), 1.0, &mut b2);
    assert!(b2.iter().all(|v| *v == 0.0));
    let st = fetch_state(&muted).unwrap();
    assert_eq!(unb64(&st[STATE_KEY]).len(), 16);
    close_hosts();
}

// ---- Buses: multichannel tracks and busses

/// The registered effect named `name`.
fn by_name(name: &str) -> String {
    entries().into_iter().find(|e| e.name == name).map(|e| e.id).unwrap_or_else(|| panic!("{name} is not registered: {:?}", entries()))
}

/// Sample k of channel c of the test signal: a sawtooth, its level different on each channel.
fn saw(k: usize, c: usize) -> f32 {
    ((k % 89) as f32 / 89.0 - 0.5) * (1.0 + c as f32 * 0.25)
}

/// `frames` frames of `saw` (channel 0 on both sides of a mono node) through `fx` on a node of `ch` channels, in
/// mixer-sized blocks: (input, output).
fn through_node(fx: &Fx, ch: usize, mono: bool, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let input: Vec<f32> = (0..frames).flat_map(|k| (0..ch).map(move |c| saw(k, if mono { 0 } else { c }))).collect();
    let mut buf = input.clone();
    let mut chain = crate::afx::Chain::default();
    let mut scratch = Vec::new();
    for (b, chunk) in buf.chunks_mut(ch * BLOCK).enumerate() {
        chain.run_on(std::slice::from_ref(fx), (b * BLOCK) as f64 / 48_000.0, chunk, ch, mono, &mut scratch);
    }
    (input, buf)
}

/// Each channel c of `out` is `gain(c)` times channel c of `input`, `delay` frames late (silence before).
fn assert_channels(what: &str, input: &[f32], out: &[f32], ch: usize, delay: usize, gain: impl Fn(usize) -> f32) {
    let frames = input.len() / ch;
    for c in 0..ch {
        for k in 0..frames {
            let want = if k < delay { 0.0 } else { gain(c) * input[(k - delay) * ch + c] };
            let got = out[k * ch + c];
            assert!((got - want).abs() < 1e-5, "{what}: channel {c} frame {k}: got {got}, want {want} (gain {})", gain(c));
        }
    }
}

/// Buses acceptance: a VST3 and two CLAP plug-ins that take mono, stereo, 5.1 and 7.1 run in each layout on a node of
/// it and process every channel with its own speaker's gain in Milan's channel order (L R C LFE BL BR SL SR: gains 0.1
/// to 0.8; mono 0.9), after their latency: VST3 k51 / k71Music by speaker, CLAP through configurable-audio-ports (the
/// map Milan asks for) and through audio-ports-config with a 7.1 in the plug-in's own order (sides first), mapped by
/// its surround channel map. The FX window says it runs in the node's layout.
#[test]
#[ignore]
fn every_layout_processes_each_channel_in_milans_order() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    for (name, delay) in [("Milan Test Surround", 32), ("Milan Test CLAP Surround", 16), ("Milan Test CLAP Configs", 16)] {
        let id = by_name(name);
        for (ch, mono) in [(2, true), (2, false), (6, false), (8, false)] {
            let fx = fx_of(&id, &[]);
            let (input, out) = through_node(&fx, ch, mono, 3 * BLOCK);
            assert!(failure(&id).is_none(), "{name}: {:?}", failure(&id));
            let what = format!("{name} on {}", layout::name(if mono { 1 } else { ch as u32 }));
            assert_channels(&what, &input, &out, ch, delay, |c| if mono { 0.9 } else { 0.1 * (c + 1) as f32 });
            let node = if mono { 1 } else { ch as u32 };
            assert_eq!(run_line(&fx, node), Some(layout::Fit::Exact.describe(node)), "{what}");
        }
    }
    close_hosts();
}

/// Buses acceptance: a stereo-only plug-in on a 5.1 / 7.1 node runs on the front pair and the other channels pass
/// through, delayed by its latency so they stay aligned (VST3 gain 1.5 after 64 samples on 5.1, CLAP gain 1.5 after 32
/// on 7.1); on a mono node it takes the mono signal on both inputs. The FX window says so.
#[test]
#[ignore]
fn a_stereo_only_plug_in_on_surround_takes_the_front_pair() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let [g, _, _, cl] = ids();
    for (id, vals, ch, delay) in [(&g, [("p0", 0.75), ("p1", 1.0)], 6, 64), (&cl, [("p0", 1.5), ("p1", 0.0)], 8, 32)] {
        let fx = fx_of(id, &vals);
        let (input, out) = through_node(&fx, ch, false, 3 * BLOCK);
        assert!(failure(id).is_none(), "{:?}", failure(id));
        assert_channels(id, &input, &out, ch, delay, |c| if c < 2 { 1.5 } else { 1.0 });
        let line = run_line(&fx, ch as u32).unwrap();
        assert_eq!(line, layout::Fit::Front.describe(ch as u32));
        assert!(line.contains("front pair") && line.contains("pass through"), "{line}");
    }
    let fx = fx_of(&g, &[("p0", 0.75), ("p1", 1.0)]);
    let (input, out) = through_node(&fx, 2, true, 2 * BLOCK);
    assert_channels("stereo on mono", &input, &out, 2, 64, |_| 1.5);
    assert_eq!(run_line(&fx, 1), Some(layout::Fit::StereoOnMono.describe(1)));
    close_hosts();
}

/// Buses acceptance: a mono-only plug-in runs once per channel on a stereo and a 5.1 node (each channel its own, none
/// swapped: gain 0.9 on every one), a parameter reaches every instance, and the CLAP one keeps its latency.
#[test]
#[ignore]
fn a_mono_only_plug_in_runs_once_per_channel() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let (mono, cmono) = (by_name("Milan Test Mono"), by_name("Milan Test CLAP Mono"));
    for ch in [2, 6] {
        let fx = fx_of(&mono, &[]);
        let (input, out) = through_node(&fx, ch, false, 2 * BLOCK);
        assert!(failure(&mono).is_none(), "{:?}", failure(&mono));
        assert_channels("VST3 mono", &input, &out, ch, 0, |_| 0.9);
        assert_eq!(run_line(&fx, ch as u32), Some(layout::Fit::PerChannel.describe(ch as u32)));
    }
    // Gain 1 (normalized: 2x) on every instance.
    let fx = fx_of(&mono, &[("p0", 1.0)]);
    let (input, out) = through_node(&fx, 6, false, BLOCK);
    assert_channels("VST3 mono, gain 2x", &input, &out, 6, 0, |_| 1.8);
    let fx = fx_of(&cmono, &[("p0", 0.5)]);
    let (input, out) = through_node(&fx, 2, false, 2 * BLOCK);
    assert!(failure(&cmono).is_none(), "{:?}", failure(&cmono));
    assert_channels("CLAP mono", &input, &out, 2, 16, |_| 0.45);
    close_hosts();
}

/// Buses acceptance: plug-in delay compensation stays sample-exact in a 5.1 project: a 5.1 track with the latent
/// surround VST3 (32 samples, its gains per channel), a dry 5.1 track and a 5.1 track with the stereo-only VST3 gain
/// (64 samples, its other channels passed through as late) sum on every channel of the master to
/// (g(c) + 2) times the source, aligned.
#[test]
#[ignore]
fn pdc_with_a_latent_surround_plug_in_is_sample_exact() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::mix::tests::{fake_wide, mix_frames_wide, two_tracks};
    use crate::project::{AudioLayout, BusMode};
    registered();
    let [g, ..] = ids();
    let sur = by_name("Milan Test Surround");
    let (mut p, _) = two_tracks();
    p.settings.layout = BusMode::Surround51;
    for t in &mut p.timeline.audio_tracks {
        t.layout = AudioLayout::Surround51;
    }
    p.timeline.audio_tracks[0].fx = vec![fx_of(&sur, &[])];
    p.timeline.audio_tracks[2].fx = vec![fx_of(&g, &[("p0", 0.5), ("p1", 1.0)])];
    let plan = crate::plan::compile_audio(&p);
    assert_eq!(crate::mix::tests::plan_latency(&plan), 64, "the longest path: the stereo VST3");
    let value = |k: i64, c: usize| ((k % 97) as f32 / 97.0 - 0.5) * (1.0 + c as f32 * 0.25);
    let mut m = fake_wide(value);
    let n = 4 * BLOCK;
    let out = mix_frames_wide(&plan, &mut m, 0, n);
    assert!(failure(&sur).is_none() && failure(&g).is_none(), "{:?} {:?}", failure(&sur), failure(&g));
    for c in 0..6 {
        let gain = 0.1 * (c + 1) as f32 + 2.0;
        let bad = (0..n).find(|&k| (out[k * 6 + c] - gain * value(k as i64, c)).abs() > 1e-5);
        assert_eq!(bad, None, "channel {c} misaligned at {bad:?}: got {:?}", bad.map(|k| out[k * 6 + c]));
    }
    close_hosts();
}

/// Buses acceptance, needs ffmpeg: a 5.1 project with the surround VST3 on its 5.1 track renders (WAV 5.1) to exactly
/// the mixer's blocks, each channel at its speaker's gain.
#[test]
#[ignore]
fn render_matches_preview_with_a_5_1_vst3_fx() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::mix::{BLOCK as MB, Mixer};
    use crate::project::{AudioLayout, BusMode, Clip, Project};
    registered();
    let sur = by_name("Milan Test Surround");
    let dir = scan::tests::temp("render-vst3-51");
    let src = dir.join("tone51.wav");
    let expr: Vec<String> = [300.0, 500.0, 700.0, 80.0, 1300.0, 1700.0].iter().map(|f| format!("0.25*sin(2*PI*{f}*t)")).collect();
    let ok = crate::proc::ffmpeg()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("aevalsrc={}:c=5.1:s=48000:d=1", expr.join("|")), "-c:a", "pcm_f32le"])
        .arg(&src)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let m = crate::media::probe_media(&src).unwrap();
    let mut p = Project::new("vst3-51");
    (p.settings.layout, p.settings.bit_depth) = (BusMode::Surround51, 32);
    let mut c = Clip::from_media(&m, 0.0);
    (c.duration, c.out_point) = (1.0, c.in_point + 1.0);
    p.timeline.audio_tracks[0].clips.push(c);
    p.timeline.audio_tracks[0].layout = AudioLayout::Surround51;
    p.timeline.audio_tracks[0].fx.push(fx_of(&sur, &[]));
    p.media_pool = vec![m];
    let t = crate::render::BUILTIN.iter().find(|t| t.name == "WAV 5.1 Surround").expect("the WAV 5.1 template");
    let out = dir.join("out51.wav");
    let job = crate::render::start(&p, t, out.clone(), (0.0, 1.0), Default::default(), crate::Repaint::default());
    while job.status() == crate::render::Status::Running {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.status(), crate::render::Status::Done);
    let plan = std::sync::Arc::new(crate::plan::AudioPlan {
        quickfade: if crate::render::Opts::default().quickfade { crate::plan::QUICKFADE } else { 0.0 },
        ..crate::plan::compile_audio(&p)
    });
    let mut mixer = Mixer::ffmpeg();
    let mut want = vec![0f32; 6 * 48_000];
    for (i, b) in want.chunks_mut(6 * MB).enumerate() {
        mixer.block(&plan, (i * MB) as i64, b);
    }
    let mut cmd = crate::proc::ffmpeg();
    cmd.args(["-v", "error", "-i"]).arg(&out).args(["-f", "f32le", "-ac", "6", "-ar", "48000", "-"]);
    let got = crate::proc::output(&mut cmd).unwrap().stdout;
    let got: &[f32] = bytemuck::cast_slice(&got[..got.len() / 4 * 4]);
    assert!(got.len() >= want.len() - 6 * MB, "{} vs {}", got.len(), want.len());
    let n = got.len().min(want.len());
    let diff = got[..n].iter().zip(&want[..n]).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    let first = got[..n].iter().zip(&want[..n]).position(|(a, b)| (a - b).abs() > 2e-4);
    assert!(diff < 2e-4, "the render differs from the preview by {diff}, first at {first:?} of {n}");
    // Each channel carries its sine at 0.25 times its speaker's gain.
    for (c, hz) in [300.0, 500.0, 700.0, 80.0, 1300.0, 1700.0].into_iter().enumerate() {
        let a = crate::mix::tests::goertzel(&want[6 * 4800..6 * 43_200], 6, c, hz);
        let g = 0.25 * 0.1 * (c + 1) as f64;
        assert!((a - g).abs() < 3e-3, "channel {c}: {a} (want {g})");
    }
    assert!(failure(&sur).is_none());
    drop(mixer);
    close_hosts();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// R34b acceptance: the plug-in's editor opens in a host-owned window (off-screen, inactive), reports its size, is
/// polled, and closes with the host.
#[test]
#[ignore]
fn editor_opens_off_screen_and_closes_with_the_host() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let [g, ..] = ids();
    let fx = fx_of(&g, &[]);
    let st = editor(&fx, EditorOp::Open { x: 100, y: 100, offscreen: true, title: "Milan Test Gain".into() }).unwrap();
    // 10.24: 320 x 200 at the window's content scale (its DPI).
    let at = |v: f64| (v * st.scale as f64 / 100.0).round() as u32;
    assert!(st.open && st.scale >= 100 && st.w == at(320.0) && st.h == at(200.0) && st.hwnd != 0, "{st:?}");
    assert_eq!(editor_state(&fx.id).map(|e| e.open), Some(true));
    // The window exists in the host process and is not the foreground window.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow};
        assert_ne!(IsWindow(st.hwnd as usize as _), 0);
        assert_ne!(GetForegroundWindow() as usize as u64, st.hwnd);
    }
    let polled = editor(&fx, EditorOp::Poll).unwrap();
    assert!(polled.open);
    // Closing the hosts ends the window with them.
    close_hosts();
    std::thread::sleep(std::time::Duration::from_millis(300));
    #[cfg(windows)]
    unsafe {
        assert_eq!(windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(st.hwnd as usize as _), 0, "the editor window died with its host");
    }
    assert!(editor_state(&fx.id).is_none());
    // Open again, and close it explicitly: the state comes back as an edit.
    let st = editor(&fx, EditorOp::Open { x: 0, y: 0, offscreen: true, title: "x".into() }).unwrap();
    assert!(st.open);
    let _ = take_edits();
    let closed = editor(&fx, EditorOp::Close).unwrap();
    assert!(!closed.open);
    assert!(take_edits().iter().any(|e| e.instance == fx.id && e.state.is_some()));
    close_hosts();
}

/// Poll `fx`'s editor until an edit of `key` arrives (3 s at most); its value and the gestures seen.
fn await_edit(fx: &Fx, key: &str) -> (Option<f32>, Vec<(String, bool)>) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut gestures = Vec::new();
    while std::time::Instant::now() < until {
        let _ = editor(fx, EditorOp::Poll);
        for e in take_edits().into_iter().filter(|e| e.instance == fx.id) {
            gestures.extend(e.gestures);
            if let Some(v) = e.values.iter().find(|v| v.0 == key) {
                return (Some(v.1), gestures);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    (None, gestures)
}

/// Run the next hosts with `MILAN_EDITOR_SCALE` set (or not): their editors take that content scale.
fn editor_scale(scale: Option<&str>) {
    close_hosts();
    // SAFETY: the editor tests run alone (`--test-threads=1`); nothing else reads the environment meanwhile.
    unsafe {
        match scale {
            Some(s) => std::env::set_var("MILAN_EDITOR_SCALE", s),
            None => std::env::remove_var("MILAN_EDITOR_SCALE"),
        }
    }
}

/// 10.24: a VST3 editor is given the window's content scale (IPlugViewContentScaleSupport: the test view is 320 x 200
/// times it) and the keys pressed in its window (onKeyDown: W sets Wet to 0.25, with its gesture); a key the plug-in
/// does not take makes no edit.
#[test]
#[ignore]
fn vst3_editor_scales_and_takes_keys() {
    let _registry = crate::ofx::registry_test_lock();
    editor_scale(Some("1.5"));
    registered();
    let [g, ..] = ids();
    let fx = fx_of(&g, &[]);
    let st = editor(&fx, EditorOp::Open { x: 0, y: 0, offscreen: true, title: "scaled".into() }).unwrap();
    assert_eq!((st.scale, st.w, st.h), (150, 480, 300), "{st:?}");
    let _ = take_edits();
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN};
        PostMessageW(st.hwnd as usize as _, WM_KEYDOWN, b'Q' as usize, 0);
        assert_eq!(await_edit(&fx, "p1").0, None, "Q is not the plug-in's");
        PostMessageW(st.hwnd as usize as _, WM_KEYDOWN, b'W' as usize, 0);
    }
    let (v, gestures) = await_edit(&fx, "p1");
    assert_eq!(v, Some(0.25));
    assert_eq!(gestures, [("p1".to_string(), true), ("p1".to_string(), false)]);
    editor_scale(None);
}

/// 10.24 acceptance: a CLAP plug-in's GUI (`clap.gui`, embedded Win32) opens in a host-owned window, off-screen and
/// inactive, at the content scale; it resizes with the window; a click in it (the test GUI sets Gain to 0.25) comes
/// back as an edit with its gesture while nothing plays; it closes with Close and with the host.
#[test]
#[ignore]
fn clap_editor_opens_resizes_and_reports_its_edits() {
    let _registry = crate::ofx::registry_test_lock();
    editor_scale(Some("1.25"));
    registered();
    let [_, _, _, cl] = ids();
    assert!(find(&cl).is_some_and(|p| p.desc.has_editor), "the CLAP GUI is offered");
    let fx = fx_of(&cl, &[("p0", 1.0)]);
    let st = editor(&fx, EditorOp::Open { x: 0, y: 0, offscreen: true, title: "Milan Test CLAP Gain".into() }).unwrap();
    assert_eq!((st.open, st.scale, st.w, st.h), (true, 125, 375, 250), "{st:?}");
    assert_eq!(editor_state(&fx.id).map(|e| e.open), Some(true));
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let top = st.hwnd as usize as _;
        assert_ne!(IsWindow(top), 0);
        assert_ne!(GetForegroundWindow() as usize as u64, st.hwnd, "never activated");
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(top, &mut r);
        assert!(r.right < 0 && r.bottom < 0, "off every monitor: {:?}", (r.left, r.top, r.right, r.bottom));
        // The plug-in's own child window, at the size it asked for.
        let child = GetWindow(top, GW_CHILD);
        assert!(!child.is_null());
        let size = |h| {
            let mut c: RECT = std::mem::zeroed();
            GetClientRect(h, &mut c);
            (c.right - c.left, c.bottom - c.top)
        };
        assert_eq!(size(child), (375, 250));
        // Resized (as the user drags its border): the GUI follows; under its minimum it is held at 100 x 60.
        SetWindowPos(top, std::ptr::null_mut(), 0, 0, 700, 500, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(size(child), size(top));
        let polled = editor(&fx, EditorOp::Poll).unwrap();
        assert_eq!((polled.w as i32, polled.h as i32), size(top));
        SetWindowPos(top, std::ptr::null_mut(), 0, 0, 40, 40, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (w, h) = size(child);
        assert!(w >= 100 && h >= 60, "{:?}", (w, h));
        let _ = take_edits();
        PostMessageW(child, WM_LBUTTONDOWN, 1, 0);
    }
    let (v, gestures) = await_edit(&fx, "p0");
    assert_eq!(v, Some(0.25), "the click's gain");
    assert_eq!(gestures, [("p0".to_string(), true), ("p0".to_string(), false)]);
    // The state the GUI left is kept when it closes.
    let closed = editor(&fx, EditorOp::Close).unwrap();
    assert!(!closed.open && editor_state(&fx.id).is_none());
    assert!(take_edits().iter().any(|e| e.instance == fx.id && e.state.is_some()));
    #[cfg(windows)]
    unsafe {
        assert_eq!(windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(st.hwnd as usize as _), 0, "closed");
    }
    // Open again; the host going away takes the window with it.
    let st = editor(&fx, EditorOp::Open { x: 0, y: 0, offscreen: true, title: "x".into() }).unwrap();
    assert!(st.open);
    editor_scale(None);
    std::thread::sleep(std::time::Duration::from_millis(300));
    #[cfg(windows)]
    unsafe {
        assert_eq!(windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(st.hwnd as usize as _), 0, "died with its host");
    }
}

/// R33b/R34a acceptance, needs ffmpeg: a render runs VST3 effects as the preview does. A project with the VST3 gain
/// on its audio track renders (PCM WAV) to exactly the mixer's blocks.
#[test]
#[ignore]
fn render_matches_preview_with_a_vst3_fx() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::mix::{BLOCK as MB, Mixer};
    use crate::project::{Clip, Project};
    registered();
    let [g, ..] = ids();
    let dir = scan::tests::temp("render-vst3");
    let src = dir.join("tone.wav");
    let ok = crate::proc::ffmpeg()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1", "-ac", "2", "-c:a", "pcm_f32le"])
        .arg(&src)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let m = crate::media::probe_media(&src).unwrap();
    let mut p = Project::new("vst3");
    let mut c = Clip::from_media(&m, 0.0);
    (c.duration, c.out_point) = (1.0, c.in_point + 1.0);
    p.timeline.audio_tracks[0].clips.push(c);
    p.timeline.audio_tracks[0].fx.push(fx_of(&g, &[("p0", 0.75), ("p1", 1.0)]));
    p.media_pool = vec![m];
    let t = crate::render::BUILTIN
        .iter()
        .find(|t| t.name.contains("WAV") || t.name.contains("Wave"))
        .unwrap_or_else(|| panic!("a WAV template: {:?}", crate::render::BUILTIN.iter().map(|t| t.name.clone()).collect::<Vec<_>>()));
    let out = dir.join("out.wav");
    let job = crate::render::start(&p, t, out.clone(), (0.0, 1.0), Default::default(), crate::Repaint::default());
    while job.status() == crate::render::Status::Running {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.status(), crate::render::Status::Done);
    // The preview: the same plan through a mixer.
    // The render's default options quickfade the edges (10 ms): the preview plan the same, as playback does with the option on.
    let plan = std::sync::Arc::new(crate::plan::AudioPlan {
        quickfade: if crate::render::Opts::default().quickfade { crate::plan::QUICKFADE } else { 0.0 },
        ..crate::plan::compile_audio(&p)
    });
    let mut mixer = Mixer::ffmpeg();
    let mut want = vec![0f32; 2 * 48_000];
    for (i, b) in want.chunks_mut(2 * MB).enumerate() {
        mixer.block(&plan, (i * MB) as i64, b);
    }
    let mut cmd = crate::proc::ffmpeg();
    cmd.args(["-v", "error", "-i"]).arg(&out).args(["-f", "f32le", "-ac", "2", "-ar", "48000", "-"]);
    let got = crate::proc::output(&mut cmd).unwrap().stdout;
    let got: &[f32] = bytemuck::cast_slice(&got[..got.len() / 4 * 4]);
    assert!(got.len() >= want.len() - 2 * MB, "{} vs {}", got.len(), want.len());
    let n = got.len().min(want.len());
    let diff = got[..n].iter().zip(&want[..n]).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    let first = got[..n].iter().zip(&want[..n]).position(|(a, b)| (a - b).abs() > 2e-4);
    assert!(
        diff < 2e-4,
        "the render differs from the preview by {diff}, first at {first:?} of {n}: got {:?} want {:?}",
        first.map(|i| &got[i..(i + 6).min(n)]),
        first.map(|i| &want[i..(i + 6).min(n)])
    );
    // And something is heard (the whole tone goes through the delayed, compensated path).
    let peak = want.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.05, "peak {peak}");
    assert!(failure(&g).is_none());
    drop(mixer);
    close_hosts();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// R34a: the VST3 process overhead per 1024-frame stereo block against the built-in gain (`docs/PERFORMANCE.md`).
#[test]
#[ignore]
fn bench_vst3_block_overhead() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let [g, ..] = ids();
    let fx = fx_of(&g, &[("p0", 0.75), ("p1", 0.0)]);
    let builtin = crate::afx::test_fx("milan.afx.compressor", &[("ratio", 1.0), ("output", 3.5)]);
    let x = stereo(&sine(440.0, 0.4, BLOCK));
    let time = |fx: &Fx| {
        let mut chain = crate::afx::Chain::default();
        let mut buf = x.clone();
        for _ in 0..20 {
            chain.run(std::slice::from_ref(fx), 0.0, &mut buf);
        }
        let n = 500;
        let t = std::time::Instant::now();
        for _ in 0..n {
            buf.copy_from_slice(&x);
            chain.run(std::slice::from_ref(fx), 0.0, &mut buf);
        }
        t.elapsed().as_secs_f64() * 1e3 / n as f64
    };
    let (ext, bi) = (time(&fx), time(&builtin));
    assert!(failure(&g).is_none());
    let over = ext - bi;
    println!("BENCH vst3_block ext_ms={ext:.4} builtin_ms={bi:.4} overhead_ms={over:.4} gate_ms=0.2 pass={}", over < 0.2);
    assert!(over < 0.2, "VST3 block overhead {over:.3} ms exceeds 0.2 ms");
    close_hosts();
}

/// R35 research spike: the DMO findings, written to docs/compat/dx-audio.md by hand from this output.
#[test]
#[ignore]
fn dmo_probe_runs_in_the_host() {
    let bin = test_modules().join("MilanTestGain.clap");
    let lines = dmo_probe(&bin).unwrap();
    for l in &lines {
        println!("DMO {l}");
    }
    assert!(lines.iter().any(|l| l.contains("DMO audio effects registered")), "{lines:?}");
}

/// Side-chain: the main signal (media "a.wav") and the key (media "b.wav", 0.5 in alternate 700-frame stretches).
fn main_and_key(path: &str, k: i64, _c: usize) -> f32 {
    if path.contains("b.wav") { if (k / 700) % 2 == 1 { 0.5 } else { 0.0 } } else { 0.25 + 0.2 * (k % 97) as f32 / 97.0 }
}

/// Side-chain acceptance: the VST3 and CLAP duckers hear a track or a bus on their side-chain input (the VST3 aux bus
/// activated, the CLAP aux port passed), taken after its FX and before its fader (the source is muted), wherever they
/// are (track, bus or master FX), and plug-in delay compensation lines the key up with the sound it ducks
/// sample-exactly whatever is latent (the source's FX, FX before the ducker, the source bus's FX). Without a
/// side-chain the ducker hears none.
#[test]
#[ignore]
fn side_chain_feeds_the_aux_input_lined_up_by_pdc() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::mix::tests::{fake_by_path, mix_frames, two_media};
    use crate::project::{Bus, Out};
    registered();
    let [g, _, _, cg] = ids();
    let (vd, cd) = (by_name("Milan Test Ducker"), by_name("Milan Test CLAP Ducker"));
    assert_eq!((find(&vd).unwrap().desc.sidechain, find(&cd).unwrap().desc.sidechain), (2, 2));
    let base = || {
        let mut p = two_media();
        for t in &mut p.timeline.audio_tracks {
            (t.volume, t.pan, t.muted) = (1.0, 0.0, true);
        }
        p.timeline.audio_tracks[0].muted = false;
        p.timeline.audio_tracks[1].clips[0].media_id = Some("b".into());
        p
    };
    let ids_of = |p: &crate::project::Project| (p.timeline.audio_tracks[0].id.clone(), p.timeline.audio_tracks[1].id.clone());
    let n = 4 * BLOCK;
    let check = |what: &str, p: &crate::project::Project, ducked: bool| {
        let plan = crate::plan::compile_audio(p);
        let mut m = fake_by_path(main_and_key);
        let out = mix_frames(&plan, &mut m, 0, n);
        for id in [&g, &cg, &vd, &cd] {
            assert!(failure(id).is_none(), "{what}: {id} failed: {:?}", failure(id));
        }
        let want: Vec<f32> =
            (0..n as i64).map(|k| main_and_key("a.wav", k, 0) * if ducked { 1.0 - main_and_key("b.wav", k, 0) } else { 1.0 }).collect();
        let got = left(&out);
        let bad = got.iter().zip(&want).position(|(a, b)| (a - b).abs() > 1e-5);
        let at = bad.unwrap_or(0);
        assert_eq!(bad, None, "{what}: got {:?}, want {:?}", &got[at..(at + 4).min(n)], &want[at..(at + 4).min(n)]);
    };
    // (a) A track with the 64-sample VST3 gain (wet, 1x) keys the VST3 ducker on a dry track.
    let mut p = base();
    let (_, t1) = ids_of(&p);
    p.timeline.audio_tracks[1].fx = vec![fx_of(&g, &[("p0", 0.5), ("p1", 1.0)])];
    p.timeline.audio_tracks[0].fx = vec![fx_of(&vd, &[])];
    let duck = p.timeline.audio_tracks[0].fx[0].id.clone();
    crate::edit::set_sidechain(&mut p, &duck, Some(&t1)).unwrap();
    check("VST3, latent source track", &p, true);
    // Without the side-chain its aux bus is off and the ducker passes the sound.
    crate::edit::set_sidechain(&mut p, &duck, None).unwrap();
    check("VST3, no side-chain", &p, false);
    // (b) The CLAP ducker after the 32-sample CLAP gain on its track, keyed by the same latent track.
    let mut p = base();
    let (_, t1) = ids_of(&p);
    p.timeline.audio_tracks[1].fx = vec![fx_of(&g, &[("p0", 0.5), ("p1", 1.0)])];
    p.timeline.audio_tracks[0].fx = vec![fx_of(&cg, &[("p0", 1.0)]), fx_of(&cd, &[])];
    let duck = p.timeline.audio_tracks[0].fx[1].id.clone();
    crate::edit::set_sidechain(&mut p, &duck, Some(&t1)).unwrap();
    check("CLAP, after a latent FX", &p, true);
    // (c) A muted bus with the 64-sample VST3 gain, fed by the key track, keys the VST3 ducker.
    let mut p = base();
    let mut bus = Bus::new("Bus A".into(), vec![fx_of(&g, &[("p0", 0.5), ("p1", 1.0)])]);
    bus.muted = true;
    let a = bus.id.clone();
    p.timeline.audio.buses.push(bus);
    p.timeline.audio_tracks[1].muted = false;
    p.timeline.audio_tracks[1].out = Out::Bus(a.clone());
    p.timeline.audio_tracks[0].fx = vec![fx_of(&vd, &[])];
    let duck = p.timeline.audio_tracks[0].fx[0].id.clone();
    crate::edit::set_sidechain(&mut p, &duck, Some(&a)).unwrap();
    check("VST3, latent source bus", &p, true);
    // (d) The CLAP ducker on a bus the main track goes to, keyed by the latent track.
    let mut p = base();
    let (_, t1) = ids_of(&p);
    let b = Bus::new("Bus B".into(), vec![fx_of(&cd, &[])]);
    let (bid, duck) = (b.id.clone(), b.fx[0].id.clone());
    p.timeline.audio.buses.push(b);
    p.timeline.audio_tracks[0].out = Out::Bus(bid);
    p.timeline.audio_tracks[1].fx = vec![fx_of(&g, &[("p0", 0.5), ("p1", 1.0)])];
    crate::edit::set_sidechain(&mut p, &duck, Some(&t1)).unwrap();
    check("CLAP on a bus", &p, true);
    // (e) The VST3 ducker on the master, keyed by the latent track.
    let mut p = base();
    let (_, t1) = ids_of(&p);
    p.timeline.audio_tracks[1].fx = vec![fx_of(&g, &[("p0", 0.5), ("p1", 1.0)])];
    p.timeline.master.audio_fx = vec![fx_of(&vd, &[])];
    let duck = p.timeline.master.audio_fx[0].id.clone();
    crate::edit::set_sidechain(&mut p, &duck, Some(&t1)).unwrap();
    check("VST3 on the master", &p, true);
    // A loop is refused: a bus cannot key the FX of a track that goes into it.
    let mut p = base();
    let b = Bus::new("Bus B".into(), Vec::new());
    let bid = b.id.clone();
    p.timeline.audio.buses.push(b);
    p.timeline.audio_tracks[0].out = Out::Bus(bid.clone());
    p.timeline.audio_tracks[0].fx = vec![fx_of(&vd, &[])];
    let duck = p.timeline.audio_tracks[0].fx[0].id.clone();
    assert!(crate::edit::set_sidechain(&mut p, &duck, Some(&bid)).unwrap_err().contains("loop"));
    close_hosts();
}

/// Ramps acceptance: a parameter's keyframes move it within a block, sample-accurately: the VST3 ducker's Level
/// (its queue's points, interpolated linearly by the plug-in) follows a linear ramp on every sample, and steps on the
/// frame of a Hold key; the CLAP ducker's (its value events) steps every 32 frames onto the curve.
#[test]
#[ignore]
fn parameter_ramps_reach_vst3_and_clap_within_a_block() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let (vd, cd) = (by_name("Milan Test Ducker"), by_name("Milan Test CLAP Ducker"));
    let frames = 3 * BLOCK;
    let run = |fx: &Fx| {
        let mut buf = vec![0.25f32; frames * 2];
        let mut chain = crate::afx::Chain::default();
        let mut scratch = Vec::new();
        for (b, chunk) in buf.chunks_mut(2 * BLOCK).enumerate() {
            chain.run_on(std::slice::from_ref(fx), (b * BLOCK) as f64 / 48_000.0, chunk, 2, false, &mut scratch);
        }
        assert!(failure(&fx.plugin).is_none(), "{:?}", failure(&fx.plugin));
        left(&buf)
    };
    let keyed = |id: &str, keys: Vec<Keyframe<f32>>| {
        let mut f = fx_of(id, &[]);
        f.params.insert("p0".into(), Keyframes { keys });
        f
    };
    let key = |t: f64, v: f32, curve| Keyframe { t, v, curve };
    let assert_close = |what: &str, got: &[f32], want: &dyn Fn(usize) -> f32| {
        let bad = (0..got.len()).find(|&k| (got[k] - want(k)).abs() > 1e-5);
        assert_eq!(bad, None, "{what}: frame {bad:?}: got {:?}, want {:?}", bad.map(|k| got[k]), bad.map(want));
    };
    // VST3: Level 0 -> 1 (normalized; the gain is twice it) over 0.1 s: every sample on the line.
    let got = run(&keyed(&vd, vec![key(0.0, 0.0, Curve::Linear), key(0.1, 1.0, Curve::Linear)]));
    assert_close("VST3 linear", &got, &|k| 0.25 * 2.0 * k as f32 / 4800.0);
    let distinct = |s: &[f32]| s.windows(2).filter(|w| w[0] != w[1]).count();
    assert!(distinct(&got[BLOCK..2 * BLOCK]) > 1000, "the gain moves on every sample of a block, not once per block");
    // VST3: a Hold step at 0.05 s (frame 2400, inside the third block) lands on its frame.
    let got = run(&keyed(&vd, vec![key(0.0, 0.25, Curve::Hold), key(0.05, 0.75, Curve::Hold)]));
    assert_close("VST3 hold", &got, &|k| 0.25 * 2.0 * if k < 2400 { 0.25 } else { 0.75 });
    // CLAP: Level 0 -> 2 (plain) over 0.1 s: a value event every 32 frames and on each block's last frame.
    let got = run(&keyed(&cd, vec![key(0.0, 0.0, Curve::Linear), key(0.1, 2.0, Curve::Linear)]));
    let at = |k: usize| if k % BLOCK == BLOCK - 1 { k } else { k / RAMP * RAMP };
    assert_close("CLAP linear", &got, &|k| 0.25 * 2.0 * at(k) as f32 / 4800.0);
    assert!(distinct(&got[BLOCK..2 * BLOCK]) >= 32, "32 steps within a block");
    let got = run(&keyed(&cd, vec![key(0.0, 0.5, Curve::Hold), key(0.05, 1.5, Curve::Hold)]));
    assert_close("CLAP hold", &got, &|k| 0.25 * if k < 2400 { 0.5 } else { 1.5 });
    close_hosts();
}
