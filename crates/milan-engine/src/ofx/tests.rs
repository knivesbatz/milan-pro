use super::*;
use crate::plugins::{self, preset_eval};
use crate::vfx;
use crate::project::{Curve, Fx, Keyframe, Keyframes};
use proto::ParamDesc;
use std::sync::OnceLock;

fn param(name: &str, kind: &str, default: &[f64]) -> ParamDesc {
    ParamDesc {
        name: name.into(),
        label: name.to_uppercase(),
        kind: kind.into(),
        default: default.to_vec(),
        min: -f64::MAX,
        max: f64::MAX,
        ..Default::default()
    }
}

fn desc() -> PluginDesc {
    PluginDesc {
        id: "com.example.all".into(),
        major: 2,
        label: "All Kinds".into(),
        group: "Example".into(),
        contexts: vec!["OfxImageEffectContextFilter".into()],
        depths: vec!["OfxBitDepthFloat".into()],
        context: "OfxImageEffectContextFilter".into(),
        params: vec![
            param("page", "Page", &[]),
            param("grp", "Group", &[]),
            ParamDesc { parent: "grp".into(), min: 0.0, max: 4.0, vmin: 0.0, vmax: 4.0, ..param("amount", "Double", &[1.5]) },
            ParamDesc { parent: "grp".into(), ..param("count", "Integer", &[3.0]) },
            param("flag", "Boolean", &[1.0]),
            ParamDesc { options: vec!["A".into(), "B".into(), "C".into()], ..param("mode", "Choice", &[2.0]) },
            param("tint", "RGB", &[0.2, 0.4, 0.6]),
            param("pos", "Double2D", &[0.5, 0.25]),
            param("idx", "Integer3D", &[1.0, 2.0, 3.0]),
            ParamDesc { text: "hello".into(), ..param("note", "String", &[]) },
            ParamDesc { secret: true, ..param("hidden", "Double", &[9.0]) },
            param("go", "PushButton", &[]),
            param("blob", "Custom", &[]),
            param("empty", "Choice", &[0.0]),
        ],
        ..Default::default()
    }
}

/// R33a: every OFX parameter with a value maps onto a control (hidden and custom ones too: `layout` decides what shows;
/// pages, groups and buttons have no value), and an evaluated instance maps back to the values the host sets, defaults
/// included.
#[test]
fn parameters_map_both_ways() {
    let d = desc();
    let info = leak_info(&d);
    assert_eq!((info.id, info.name, info.group, info.kind), ("ofx:com.example.all@2", "All Kinds", "Example", PluginKind::VideoFx));
    let keys: Vec<&str> = info.params.iter().map(|p| p.key).collect();
    assert_eq!(keys, ["amount", "count", "flag", "mode", "tint", "pos.x", "pos.y", "idx.x", "idx.y", "idx.z", "note", "hidden", "blob", "empty"]);
    assert!(info.params.iter().all(|p| p.section.is_empty()), "the OFX layout places them, not sections");
    assert!(matches!(info.params[0].kind, ParamKind::Float { min: 0.0, max: 4.0, default: 1.5 }));
    // A parameter with no hard range keeps any value (the slider shows a range around the default: `Row::Param::slider`).
    assert!(matches!(info.params[1].kind, ParamKind::Float { min, max, default: 3.0 } if min == -f32::MAX && max == f32::MAX));

    assert!(matches!(info.params[3].kind, ParamKind::Choice { default: 2, .. }));
    assert!(std::ptr::eq(info, leak_info(&d)), "an unchanged description is leaked once");
    let vals = values(&d, &preset_eval(info, None));
    let get = |k: &str| vals.iter().find(|v| v.0 == k).map(|v| v.1.clone());
    assert_eq!(get("amount"), Some(PVal::N(vec![1.5])));
    assert_eq!(get("count"), Some(PVal::N(vec![3.0])));
    assert_eq!(get("flag"), Some(PVal::N(vec![1.0])));
    assert_eq!(get("mode"), Some(PVal::N(vec![2.0])));
    assert_eq!(get("tint"), Some(PVal::N(vec![0.2f32 as f64, 0.4f32 as f64, 0.6f32 as f64])));
    assert_eq!(get("pos"), Some(PVal::N(vec![0.5, 0.25])));
    assert_eq!(get("idx"), Some(PVal::N(vec![1.0, 2.0, 3.0])));
    assert_eq!(get("note"), Some(PVal::S("hello".into())));
    assert_eq!((get("hidden"), get("blob"), get("empty")), (Some(PVal::N(vec![9.0])), Some(PVal::S(String::new())), Some(PVal::N(vec![0.0]))));
    assert!(get("go").is_none() && get("page").is_none() && get("grp").is_none());
    // A plug-in for Generators only, or 16-bit only, is listed and not run.
    assert!(
        unsupported(&PluginDesc { context: String::new(), contexts: vec!["OfxImageEffectContextGenerator".into()], ..d.clone() })
            .unwrap()
            .contains("Generator")
    );
    assert!(unsupported(&PluginDesc { depths: vec!["OfxBitDepthWeird".into()], ..d.clone() }).unwrap().contains("OfxBitDepthWeird"));
    assert!(unsupported(&PluginDesc { depths: vec!["OfxBitDepthHalf".into()], ..d.clone() }).is_none(), "half is given");
    assert!(unsupported(&d).is_none());
}

/// Frames go to the host bottom row first and come back clamped to valid premultiplied colours, 8-bit exactly.
#[test]
fn frames_flip_and_convert() {
    let img = Rgba8Image { size: [3, 2], pixels: (0..6).map(|i| Rgba8::from_rgba_premultiplied(i * 10, i * 20, i * 30, 200)).collect() };
    for depth in [Depth::Byte, Depth::Short, Depth::Half, Depth::Float] {
        let mut buf = vec![0u8; 6 * bpp(depth)];
        put(&img, depth, &mut buf);
        let mut back = Rgba8Image::new([3, 2], Rgba8::TRANSPARENT);
        take(&buf, depth, &mut back);
        assert_eq!(back.pixels, img.pixels, "{depth:?}");
        if depth == Depth::Float {
            let first = f32::from_le_bytes(buf[0..4].try_into().unwrap());
            assert_eq!(first, 30.0 / 255.0, "the bottom row (pixel 3) comes first");
        }
        if depth == Depth::Short {
            assert_eq!(u16::from_le_bytes([buf[0], buf[1]]), 30 * 257);
        }
    }
    // Half floats round-trip 8-bit values exactly and keep sign, infinity and small numbers.
    for v in [0.0f32, 1.0, 0.5, 30.0 / 255.0, -2.0, 65504.0, 1e-5] {
        assert!((half_to_f32(f32_to_half(v)) - v).abs() <= v.abs() / 1024.0 + 1e-7, "{v}");
    }
    assert!(half_to_f32(f32_to_half(1e6)).is_infinite());
    // Out of range floats are clamped; colour never exceeds alpha.
    let mut buf = Vec::new();
    for v in [2.0f32, -1.0, 0.9, 0.5] {
        buf.extend(v.to_le_bytes());
    }
    let mut one = Rgba8Image::new([1, 1], Rgba8::TRANSPARENT);
    take(&buf, Depth::Float, &mut one);
    assert_eq!(one.pixels[0].to_array(), [128, 0, 128, 128]);
}

// ---- With the plug-in host and the test plug-in (tools/ofx-test-plugin). Run after `cargo build --release`:
// cargo test --release -p milan-engine -- --ignored --test-threads=1 ofx::

/// The test bundle, built once, in a folder of its own under %TEMP%\milan-agent\ofx.
fn test_bundle() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        assert!(client::host_exe().is_some(), "build milan-plugin-host first: cargo build --release");
        // R50: the repository root (this crate is crates/milan-engine).
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("crates/<crate>").to_path_buf();
        let target = repo.join("target").join("ofx-test-plugin");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let mut cmd = std::process::Command::new(cargo);
        cmd.args(["build", "--release", "--offline", "--quiet", "--manifest-path"])
            .arg(repo.join("tools").join("ofx-test-plugin").join("Cargo.toml"))
            .arg("--target-dir")
            .arg(&target);
        let st = crate::proc::output(&mut cmd).expect("cargo runs");
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        // One folder for every test run (a host from an earlier run may still hold the file: then a folder of this run's own).
        let built = target.join("release").join("milan_ofx_test.dll");
        let place = |dir: PathBuf| {
            let win64 = dir.join("MilanTest.ofx.bundle").join("Contents").join("Win64");
            std::fs::create_dir_all(&win64)?;
            std::fs::copy(&built, win64.join("MilanTest.ofx")).map(|_| dir)
        };
        let base = std::env::temp_dir().join("milan-agent").join("ofx");
        place(base.join("bundles")).or_else(|_| place(base.join(format!("bundles-{}", std::process::id())))).unwrap()
    })
    .clone()
}

fn registered() -> ScanCache {
    let cache = scan::scan(&[test_bundle()], &ScanCache::default(), false, &scan::describe_binary);
    set_registry(&cache, &Default::default());
    cache
}

const INVERT: &str = "ofx:com.meridiannle.test.invert@1";
const GAIN: &str = "ofx:com.meridiannle.test.gain@1";
const CRASH: &str = "ofx:com.meridiannle.test.crash@1";
const HANG: &str = "ofx:com.meridiannle.test.hang@1";
const DISSOLVE: &str = "ofx:com.meridiannle.test.dissolve@1";
const SOLID: &str = "ofx:com.meridiannle.test.solid@1";
const PARAMS: &str = "ofx:com.meridiannle.test.params@1";
const PREVIOUS: &str = "ofx:com.meridiannle.test.previous@1";
const AVERAGE: &str = "ofx:com.meridiannle.test.average@1";
const GAIN_AHEAD: &str = "ofx:com.meridiannle.test.gain_ahead@1";
const CROSSHAIR: &str = "ofx:com.meridiannle.test.crosshair@1";
const CURVES: &str = "ofx:com.meridiannle.test.curves@1";
const COLOUR: &str = "ofx:com.meridiannle.test.colour@1";
const OPENGL: &str = "ofx:com.meridiannle.test.opengl@1";

fn picture() -> Rgba8Image {
    let (w, h) = (64usize, 36usize);
    let pixels = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let a = if y < 4 { 64 + x as u8 * 2 } else { 255 };
            let c = |v: usize| ((v % 256) as u32 * a as u32 / 255) as u8;
            Rgba8::from_rgba_premultiplied(c(x * 4), c(y * 7), c(x + y * 3), a)
        })
        .collect();
    Rgba8Image { size: [w, h], pixels }
}

fn eval_at(id: &str, fx: Option<Fx>, t: f64, full_h: f64) -> FxEval {
    let fx = fx.unwrap_or_else(|| plugins::new_fx(plugins::find(id).expect("registered"), None));
    let mut e = plugins::eval(&fx, t).expect("evaluates");
    add_frame_vals(&mut e, &fx.id, restored(&fx), t, full_h, 30.0, 1.0);
    add_curves(&mut e, &fx);
    e
}

fn max_diff(a: &Rgba8Image, b: &Rgba8Image) -> u8 {
    a.pixels.iter().zip(&b.pixels).flat_map(|(p, q)| (0..4).map(move |i| p.to_array()[i].abs_diff(q.to_array()[i]))).max().unwrap_or(0)
}

/// R33a acceptance: the test bundle is described through the plug-in host: four filters, their grouping, depths and
/// the gain parameter.
#[test]
#[ignore]
fn describe_through_the_host() {
    let _registry = crate::ofx::registry_test_lock();
    let cache = registered();
    let b = &cache.binaries[0];
    assert!(b.errors.is_empty(), "{:?}", b.errors);
    let ids: Vec<String> = b.plugins.iter().map(id_of).collect();
    assert_eq!(ids, [INVERT, GAIN, CRASH, HANG, DISSOLVE, SOLID, PARAMS, PREVIOUS, AVERAGE, GAIN_AHEAD, CROSSHAIR, CURVES, COLOUR, OPENGL]);
    // OFX 1.5: the colour management style it declared.
    assert_eq!((b.plugins[12].colour.as_str(), b.plugins[0].colour.as_str()), (colour::STYLE_CORE, ""));
    // R33 temporal and 10.24: what the describe actions said of temporal access and overlays.
    assert!(b.plugins[7].temporal && b.plugins[8].temporal && !b.plugins[0].temporal);
    assert!(is_temporal(PREVIOUS) && !is_temporal(GAIN));
    assert_eq!((b.plugins[10].overlay, overlay_kind(CROSSHAIR), overlay_kind(INVERT)), (2, 2, 0));
    assert_eq!(b.plugins[4].context, "OfxImageEffectContextTransition");
    assert_eq!(
        (b.plugins[5].context.as_str(), b.plugins[5].depths.as_slice()),
        ("OfxImageEffectContextGenerator", &["OfxBitDepthShort".to_string()][..])
    );
    assert!(plugins::catalog(PluginKind::Transition).any(|i| i.id == DISSOLVE) && plugins::catalog(PluginKind::Generator).any(|i| i.id == SOLID));
    let params = &b.plugins[6].params;
    assert_eq!(
        params.iter().map(|p| p.kind.as_str()).collect::<Vec<_>>(),
        ["Group", "Choice", "Double", "Double", "Double", "Integer", "Choice", "String", "Double", "PushButton", "PushButton", "PushButton"]
    );
    assert!(params[3].secret && params[1].parent == "grp" && params[0].open);
    let gain = &b.plugins[1];
    assert_eq!((gain.label.as_str(), gain.group.as_str(), gain.context.as_str()), ("Test Gain", "Milan Test", "OfxImageEffectContextFilter"));
    assert_eq!(gain.depths, ["OfxBitDepthByte", "OfxBitDepthFloat"]);
    assert_eq!(gain.params.len(), 1);
    assert_eq!(
        (gain.params[0].name.as_str(), gain.params[0].kind.as_str(), gain.params[0].default.as_slice(), gain.params[0].min, gain.params[0].max),
        ("gain", "Double", &[1.0][..], 0.0, 4.0)
    );
    let info = plugins::find(GAIN).unwrap();
    assert!(plugins::catalog(PluginKind::VideoFx).any(|i| i.id == GAIN), "offered in the Video FX chooser");
    assert_eq!((info.name, info.group, info.params[0].key), ("Test Gain", "Milan Test", "gain"));
    assert!(entries().iter().filter(|e| e.status == Status::Ok).count() >= 12);
    assert_eq!(entries().iter().find(|e| e.id == DISSOLVE).unwrap().kind, "OFX Transition");
    close_hosts();
}

/// OFX 1.5 colour management: a Core plug-in that asks for ACEScct gets its Source in ACEScct (it passes it through
/// only then, else it leaves black) and its output comes back in Milan's colourspace: in a float scene-linear project
/// and in an 8-bit one, whose pictures go to it at its float depth.
#[test]
#[ignore]
fn colour_managed_plugin_gets_the_colourspace_it_asks_for() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let mut e = eval_at(COLOUR, None, 0.0, 36.0);
    e.vals.push(("ofx.cs", Val::T(colour::LIN_709.into())));
    let src = crate::wide::WImage { size: [8, 4], px: (0..32).map(|i| [0.02 * i as f32, 0.5, 2.5, 1.0]).collect() };
    let mut img = src.clone();
    apply_wide(&mut img, &e);
    assert!(failure(COLOUR).is_none(), "{:?}", failure(COLOUR));
    for (a, b) in img.px.iter().zip(&src.px) {
        for i in 0..4 {
            assert!((a[i] - b[i]).abs() <= 2e-3 * b[i].abs().max(1.0), "linear {a:?} != {b:?}");
        }
    }
    // An 8-bit picture is video, whatever the frame's values say.
    let src8 = picture();
    let mut img8 = src8.clone();
    apply(&mut img8, &e);
    assert!(max_diff(&img8, &src8) <= 1, "8-bit: {}", max_diff(&img8, &src8));
    close_hosts();
}

/// ofxGPURender.h: a plug-in that renders only with OpenGL gets Milan's context (attached), its Source as a texture and
/// an output texture read back: "Test OpenGL" inverts as the built-in invert does, in 8-bit and 32-bit float.
#[test]
#[ignore]
fn opengl_plugin_renders_through_textures() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let src = picture();
    let mut builtin = src.clone();
    vfx::apply(&mut builtin, &plugins::eval(&plugins::new_fx(plugins::find("milan.fx.invert").unwrap(), None), 0.0).unwrap(), 1);
    let mut byte = src.clone();
    apply(&mut byte, &eval_at(OPENGL, None, 0.0, 36.0));
    assert!(failure(OPENGL).is_none(), "{:?}", failure(OPENGL));
    assert!(max_diff(&byte, &builtin) <= 1, "8-bit: {}", max_diff(&byte, &builtin));
    let wsrc = crate::wide::WImage { size: [8, 4], px: (0..32).map(|i| [0.02 * i as f32, 0.5, 0.25, 1.0]).collect() };
    let mut wide = wsrc.clone();
    apply_wide(&mut wide, &eval_at(OPENGL, None, 0.0, 36.0));
    assert!(failure(OPENGL).is_none(), "{:?}", failure(OPENGL));
    for (a, b) in wide.px.iter().zip(&wsrc.px) {
        assert!((0..3).all(|i| (a[i] - (b[3] - b[i])).abs() < 1e-6) && a[3] == b[3], "float: {a:?} from {b:?}");
    }
    close_hosts();
}

/// R33b acceptance: the OFX invert matches the built-in invert within 1 LSB, in 32-bit float and 8-bit, through the
/// shared-memory render path; a preview-sized picture gets its render scale.
#[test]
#[ignore]
fn invert_matches_the_builtin_invert() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let src = picture();
    let mut builtin = src.clone();
    vfx::apply(&mut builtin, &plugins::eval(&plugins::new_fx(plugins::find("milan.fx.invert").unwrap(), None), 0.0).unwrap(), 1);
    let mut float = src.clone();
    vfx::apply(&mut float, &eval_at(INVERT, None, 0.0, 72.0), 1);
    assert!(failure(INVERT).is_none(), "{:?}", failure(INVERT));
    assert!(max_diff(&float, &builtin) <= 1, "float: {}", max_diff(&float, &builtin));
    let p = find(INVERT).unwrap();
    assert_eq!(p.depth, Depth::Float);
    let mut byte = src.clone();
    let r = Render {
        index: p.desc.index,
        instance: "byte".into(),
        w: 64,
        h: 36,
        depth: Depth::Byte,
        scale: 1.0,
        par: 1.0,
        fps: 30.0,
        restored: true,
        ..Default::default()
    };
    render(&p, r, &mut byte, None, true, &eval_at(INVERT, None, 0.0, 36.0)).unwrap();
    assert!(max_diff(&byte, &builtin) <= 1, "8-bit: {}", max_diff(&byte, &builtin));
    close_hosts();
}

/// R33b acceptance: a keyframed OFX parameter is sent at the frame's time (gain 1 at 0 s to 3 at 2 s: 2 at 1 s).
#[test]
#[ignore]
fn gain_is_keyframed_at_t() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let mut fx = plugins::new_fx(plugins::find(GAIN).unwrap(), None);
    fx.params.insert(
        "gain".into(),
        Keyframes { keys: vec![Keyframe { t: 0.0, v: 1.0, curve: Curve::Linear }, Keyframe { t: 2.0, v: 3.0, curve: Curve::Linear }] },
    );
    for (t, want) in [(0.0, 50), (1.0, 100), (2.0, 150)] {
        let mut img = Rgba8Image::new([8, 8], Rgba8::from_gray(50));
        vfx::apply(&mut img, &eval_at(GAIN, Some(fx.clone()), t, 8.0), 1);
        assert_eq!(img.pixels[0].to_array(), [want, want, want, 255], "t = {t}");
    }
    assert!(failure(GAIN).is_none());
    close_hosts();
}

// ---- R33 temporal access

/// A 64x36, 30 fps, 2 s clip whose every frame differs (ffmpeg's testsrc2, lossless), in `dir`.
fn moving_media(dir: &std::path::Path) -> crate::project::MediaItem {
    let src = dir.join("moving.mp4");
    let ok = crate::proc::ffmpeg()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=64x36:r=30:d=2", "-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
        .arg(&src)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg makes the test clip");
    crate::media::probe_media(&src).unwrap()
}

/// A 64x36 project with `m` as one 2 s event at 0, and `fx` on the event, the track or the Video Output (0, 1, 2).
fn temporal_project(m: &crate::project::MediaItem, fx: &[(usize, &str)]) -> crate::project::Project {
    use crate::project::{Clip, Project};
    let mut p = Project::new("temporal");
    (p.settings.width, p.settings.height, p.settings.frame_rate) = (64, 36, 30.0);
    let mut c = Clip::from_media(m, 0.0);
    (c.duration, c.out_point) = (2.0, c.in_point + 2.0);
    for &(level, id) in fx.iter().filter(|f| f.0 == 0) {
        let _ = level;
        c.fx.push(plugins::new_fx(plugins::find(id).unwrap(), None));
    }
    p.timeline.video_tracks[0].clips.push(c);
    for &(_, id) in fx.iter().filter(|f| f.0 == 1) {
        p.timeline.video_tracks[0].fx.push(plugins::new_fx(plugins::find(id).unwrap(), None));
    }
    for &(_, id) in fx.iter().filter(|f| f.0 == 2) {
        p.timeline.master.video_fx.push(plugins::new_fx(plugins::find(id).unwrap(), None));
    }
    p.media_pool = vec![m.clone()];
    p
}

/// Frames `ns` of `p` as Milan composes them for a render (a worker of their own: nothing cached from before).
fn frames(p: &crate::project::Project, ns: &[i64]) -> Vec<Rgba8Image> {
    let mut wk = crate::worker::Worker::for_render();
    wk.set_plan(Arc::new(crate::plan::compile(p)));
    ns.iter()
        .map(|&n| {
            let (pic, err) = wk.frame(n, 64, 36, p.settings.render_quality, None);
            assert!(err.is_none(), "{err:?}");
            (*pic.image()).clone()
        })
        .collect()
}

/// R33 temporal acceptance: an OFX plug-in that reads its Source at other times gets Milan's own frames there, on an
/// event, a track and the Video Output: "Test Previous" shows frame n - 1 exactly, holding the first frame at the
/// start; "Test Average" is the mean of frames n - 2 ..= n + 2 (within 1 in 255), the frames its frames needed action
/// asked for fetched first and once; going frame by frame, the inputs are composed once each, not five times.
#[test]
#[ignore]
fn temporal_plugins_get_milans_own_frames() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let dir = scan::tests::temp("temporal");
    let m = moving_media(&dir);
    let plain = frames(&temporal_project(&m, &[]), &(0..16).collect::<Vec<_>>());
    assert!(plain[4].pixels != plain[5].pixels, "the clip moves");
    for level in [0, 1, 2] {
        let got = frames(&temporal_project(&m, &[(level, PREVIOUS)]), &[0, 1, 5, 12]);
        assert!(failure(PREVIOUS).is_none(), "{:?}", failure(PREVIOUS));
        assert!(got[0].pixels == plain[0].pixels, "level {level}: frame 0 holds the first frame");
        for (g, n) in got[1..].iter().zip([1, 5, 12]) {
            assert_eq!(max_diff(g, &plain[n - 1]), 0, "level {level}: frame {n} shows frame {}", n - 1);
        }
    }
    let p = temporal_project(&m, &[(0, AVERAGE)]);
    let inst = p.timeline.video_tracks[0].clips[0].fx[0].id.clone();
    let before = crate::composite::INPUTS_MADE.load(Ordering::Relaxed);
    let got = frames(&p, &[10, 11, 12]);
    let made = crate::composite::INPUTS_MADE.load(Ordering::Relaxed) - before;
    assert!(failure(AVERAGE).is_none(), "{:?}", failure(AVERAGE));
    for (g, n) in got.iter().zip(10usize..) {
        let mut want = plain[n].clone();
        for (i, px) in want.pixels.iter_mut().enumerate() {
            let sum = |c: usize| (n - 2..=n + 2).map(|k| plain[k].pixels[i].to_array()[c] as u32).sum::<u32>();
            *px = Rgba8::from_rgba_premultiplied(
                ((sum(0) + 2) / 5) as u8,
                ((sum(1) + 2) / 5) as u8,
                ((sum(2) + 2) / 5) as u8,
                ((sum(3) + 2) / 5) as u8,
            );
        }
        assert!(max_diff(g, &want) <= 1, "frame {n}: the mean of its neighbours (off by {})", max_diff(g, &want));
    }
    // Frame 12 asked for 10, 11, 13, 14: its frames needed, in order, each once.
    assert_eq!(fetched(&inst), [10.0, 11.0, 13.0, 14.0]);
    // 4 inputs for frame 10, then 2 new ones for each next frame (12 without the cache).
    assert!(made <= 8, "{made} inputs composed for three frames");
    close_hosts();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// R33 temporal in a 32-bit float project (linear light): a temporal plug-in's other frames are composed in float, in
/// the working space, so "Test Previous" on the event, the track and the Video Output shows frame n - 1 as the project
/// shows it. Before 2026-12-23 they reached it as 8-bit video, which a linear project read as linear light.
#[test]
#[ignore]
fn temporal_plugins_get_float_frames_in_a_float_project() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let dir = scan::tests::temp("temporal-float");
    let m = moving_media(&dir);
    let float = |fx: &[(usize, &str)]| {
        let mut p = temporal_project(&m, fx);
        p.settings.pixel.set_format(crate::project::pixel::PixelFormat::FloatFull);
        p
    };
    let plain = frames(&float(&[]), &(0..8).collect::<Vec<_>>());
    assert!(plain[4].pixels != plain[5].pixels, "the clip moves");
    for level in [0, 1, 2] {
        let got = frames(&float(&[(level, PREVIOUS)]), &[3, 6]);
        assert!(failure(PREVIOUS).is_none(), "{:?}", failure(PREVIOUS));
        for (g, n) in got.iter().zip([3usize, 6]) {
            let d = max_diff(g, &plain[n - 1]);
            assert!(d <= 1, "level {level}: frame {n} shows frame {} (off by {d})", n - 1);
        }
    }
    close_hosts();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// R33 temporal acceptance, needs ffmpeg: a render of temporal plug-ins (Average on the event, Previous on the track and
/// on the Video Output) is exactly the preview's frames, seeking and frame by frame.
#[test]
#[ignore]
fn temporal_render_matches_preview() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let dir = scan::tests::temp("temporal-render");
    let m = moving_media(&dir);
    let p = temporal_project(&m, &[(0, AVERAGE), (1, PREVIOUS), (2, PREVIOUS)]);
    let t = crate::render::BUILTIN.iter().find(|t| t.name == "FFV1 MKV archive").unwrap();
    let out = dir.join("out.mkv");
    let job = crate::render::start(&p, t, out.clone(), (0.0, 1.0), Default::default(), crate::Repaint::default());
    while job.status() == crate::render::Status::Running {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.status(), crate::render::Status::Done);
    // The preview seeks: frames out of order, each from a worker that has composed others before.
    let order = [20i64, 3, 0, 29, 12];
    let seen = frames(&p, &order);
    for (k, want) in order.iter().zip(&seen) {
        let mut cmd = crate::proc::ffmpeg();
        cmd.args(["-v", "error", "-i"]).arg(&out).args(["-vf", &format!("select=eq(n\\,{k}),format=rgba"), "-frames:v", "1", "-f", "rawvideo", "-"]);
        let got = crate::proc::output(&mut cmd).unwrap().stdout;
        let want: &[u8] = bytemuck::cast_slice(&want.pixels);
        assert_eq!(got.len(), want.len());
        let diff = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(diff <= 1, "frame {k}: the render differs from the preview by {diff}");
    }
    assert!(failure(AVERAGE).is_none() && failure(PREVIOUS).is_none());
    close_hosts();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// R33 temporal acceptance: a parameter read at another time (paramGetValueAtTime, five frames ahead) is its keyframes
/// evaluated there exactly as that frame evaluates them (a Smooth and a Hold key), and a parameter that does not
/// animate reads the same at every time.
#[test]
#[ignore]
fn parameter_values_at_other_times_follow_the_keyframes() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let mut fx = plugins::new_fx(plugins::find(GAIN_AHEAD).unwrap(), None);
    fx.params.insert(
        "gain".into(),
        Keyframes {
            keys: vec![
                Keyframe { t: 0.0, v: 1.0, curve: Curve::Smooth },
                Keyframe { t: 2.0, v: 3.0, curve: Curve::Hold },
                Keyframe { t: 3.0, v: 0.5, curve: Curve::Linear },
            ],
        },
    );
    for t in [0.0, 1.0, 1.9, 2.5] {
        let ahead = plugins::eval(&fx, t + 5.0 / 30.0).unwrap().f("gain");
        let want = (50.0 / 255.0 * ahead * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        let mut img = Rgba8Image::new([8, 8], Rgba8::from_gray(50));
        vfx::apply(&mut img, &eval_at(GAIN_AHEAD, Some(fx.clone()), t, 8.0), 1);
        assert!(failure(GAIN_AHEAD).is_none(), "{:?}", failure(GAIN_AHEAD));
        assert!(img.pixels[0].r().abs_diff(want) <= 1, "t = {t}: gain {ahead} five frames on gives {want}, got {}", img.pixels[0].r());
    }
    // Not keyframed: the frame's own value at every time.
    fx.params.insert("gain".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 2.0, curve: Curve::Linear }] });
    let mut img = Rgba8Image::new([8, 8], Rgba8::from_gray(50));
    vfx::apply(&mut img, &eval_at(GAIN_AHEAD, Some(fx), 1.0, 8.0), 1);
    assert_eq!(img.pixels[0].r(), 100);
    close_hosts();
}

// ---- 10.24 overlays

/// 10.24 acceptance: "Test Crosshair"'s overlay runs in the host and draws through the OFX 1.5 draw suite (a crosshair
/// at its Center, a ring, a label); a pen drag from the centre moves Center, the edits coming back as one gesture of the
/// user's, keyed at the frame's time when Center animates.
#[test]
#[ignore]
fn overlay_draws_and_a_pen_drag_moves_the_center() {
    let _registry = crate::ofx::registry_test_lock();
    use overlay::{OverlayOp, OverlayView, PenPhase, Target};
    registered();
    let _ = take_edits();
    let fx = plugins::new_fx(plugins::find(CROSSHAIR).unwrap(), None);
    let target = Target { fx: fx.clone(), at: 1.0, size: (64, 36), fps: 30.0, par: 1.0 };
    let view = OverlayView { pixel_scale: [0.5, 0.5], viewport: [128.0, 72.0], background: [0.0; 3] };
    overlay::post(None, target.clone(), view.clone(), OverlayOp::Draw, 7);
    assert!(overlay::settle(std::time::Duration::from_secs(20)));
    let s = overlay::shown(&fx.id).expect("drawn");
    assert!(s.error.is_none(), "{:?}", s.error);
    assert!(s.drawing.draw_suite, "it drew through the draw suite");
    assert_eq!(s.key, 7);
    // At the centre (32, 18) canonical, 20 screen pixels (10 canonical units) each way.
    let lines = s.drawing.cmds.iter().find_map(|c| match c {
        overlay::DrawCmd::Shape { kind: 0, pts } => Some(pts.clone()),
        _ => None,
    });
    assert_eq!(lines.unwrap(), [[22.0, 18.0], [42.0, 18.0], [32.0, 8.0], [32.0, 28.0]]);
    assert!(s.drawing.cmds.iter().any(|c| matches!(c, overlay::DrawCmd::Shape { kind: 5, .. })));
    assert!(s.drawing.cmds.iter().any(|c| matches!(c, overlay::DrawCmd::Text { text, .. } if text == "Center")));
    // A drag from the centre to (48, 27).
    for (phase, x, y) in [(PenPhase::Down, 32.0, 18.0), (PenPhase::Motion, 40.0, 22.0), (PenPhase::Motion, 48.0, 27.0), (PenPhase::Up, 48.0, 27.0)] {
        overlay::post(None, target.clone(), view.clone(), overlay::pen(phase, [x, y], [x * 2.0, y * 2.0]), 8);
    }
    assert!(overlay::settle(std::time::Duration::from_secs(20)));
    // (The new instance's starting values come first, as for any instance.)
    let edits: Vec<Edit> = take_edits().into_iter().filter(|e| !e.initial).collect();
    assert!(!edits.is_empty() && edits.iter().all(|e| e.by_user && e.instance == fx.id && e.at == Some((1.0, 30.0))));
    assert!(edits.windows(2).all(|w| w[0].gesture == w[1].gesture) && edits[0].gesture != 0, "one gesture");
    let mut f = fx.clone();
    for e in &edits {
        overlay::apply_edits_keyed(&mut f, &e.edits, e.at.unwrap());
    }
    let e = plugins::eval(&f, 1.0).unwrap();
    assert_eq!((e.f("center.x"), e.f("center.y")), (0.75, 0.75));
    assert_eq!(f.params["center.x"].keys.len(), 1, "not animated: one value");
    // Animated, the drag keys the frame's time.
    let mut f = fx.clone();
    f.params.insert(
        "center.x".into(),
        Keyframes { keys: vec![Keyframe { t: 0.0, v: 0.5, curve: Curve::Linear }, Keyframe { t: 2.0, v: 0.5, curve: Curve::Linear }] },
    );
    for e in &edits {
        overlay::apply_edits_keyed(&mut f, &e.edits, e.at.unwrap());
    }
    assert_eq!(f.params["center.x"].keys.iter().map(|k| (k.t, k.v)).collect::<Vec<_>>(), [(0.0, 0.5), (1.0, 0.75), (2.0, 0.5)]);
    // Drawn again, the crosshair is where it went (the host holds the new value).
    overlay::post(None, target, view, OverlayOp::Draw, 9);
    assert!(overlay::settle(std::time::Duration::from_secs(20)));
    let s = overlay::shown(&fx.id).unwrap();
    assert!(s.drawing.cmds.iter().any(|c| matches!(c, overlay::DrawCmd::Shape { kind: 0, pts } if pts[0] == [38.0, 27.0])));
    close_hosts();
}

// ---- Parametric parameters and parameter interacts

/// What "Test Curves" makes of `src`: each colour (straight) through its curve, times `level`, premultiplied again.
fn curves_expect(src: &Rgba8Image, curves: &proto::Curves, level: f64) -> Rgba8Image {
    let mut out = src.clone();
    for p in &mut out.pixels {
        let [r, g, b, a] = p.to_array();
        let af = a as f64 / 255.0;
        let c = |k: usize, v: u8| {
            if a == 0 {
                return 0;
            }
            let s = v as f64 / 255.0 / af;
            (proto::curve_value(&curves[k], s.clamp(0.0, 1.0)).clamp(0.0, 1.0) * af * level * 255.0).round().min(a as f64) as u8
        };
        *p = Rgba8::from_rgba_premultiplied(c(0, r), c(1, g), c(2, b), a);
    }
    out
}

/// Parametric parameters through the host: "Test Curves" describes three curves (labels, colours, range, a
/// background interact; its defaults added through the parametric suite on its descriptor), renders each colour
/// through its curve read with parametricParamGetValue at the frame's time (Milan's curves, keyed curves halfway
/// between keys, and at another time through Milan's whole-curve keys); its buttons change the curves through the
/// suite (set, delete one, delete all, add) and the new curves come back to the project as the user's edit.
#[test]
#[ignore]
fn parametric_curves_through_the_host() {
    let _registry = crate::ofx::registry_test_lock();
    let cache = registered();
    let _ = take_edits();
    let d = cache.binaries[0].plugins.iter().find(|p| id_of(p) == CURVES).expect("described").clone();
    assert_eq!(d.params.iter().map(|p| p.kind.as_str()).collect::<Vec<_>>(), ["Parametric", "Double", "PushButton", "PushButton"]);
    let curve = &d.params[0];
    let c = curve.parametric.as_ref().expect("its curves");
    assert_eq!((c.dim, c.range, c.labels.as_slice(), c.background), (3, [0.0, 1.0], &["Red".to_string(), "Green".into(), "Blue".into()][..], true));
    assert_eq!(c.colours.len(), 9);
    assert_eq!(curve.text, "0:0;1:1|0:0;0.5:0.7;1:1|0:1;1:0", "the defaults it added on its descriptor");
    assert!(curve.animates && curve.interact.is_none());
    let level = &d.params[1];
    let size = level.interact.as_ref().expect("Level has its own interact");
    assert_eq!((size.preferred, size.min, size.aspect), ([240.0, 40.0], [80.0, 20.0], 6.0));
    let rows = layout(CURVES, "x", &|_, d| d).unwrap();
    assert!(matches!(&rows[0], Row::Curve { name, curves, .. } if name == "curve" && curves.dim == 3));
    assert!(matches!(&rows[1], Row::Interact { name, .. } if name == "level"));
    // The defaults: green lifted in the middle, blue inverted.
    let src = picture();
    let defaults = proto::parse_curves(&curve.text, 3);
    let mut img = src.clone();
    vfx::apply(&mut img, &eval_at(CURVES, None, 0.0, 36.0), 1);
    assert!(failure(CURVES).is_none(), "{:?}", failure(CURVES));
    assert!(max_diff(&img, &curves_expect(&src, &defaults, 1.0)) <= 1);
    // The project's curves and level.
    let info = plugins::find(CURVES).unwrap();
    let mut fx = plugins::new_fx(info, None);
    let mine = "0:0.2;1:0.8|0:0;0.25:0.6;1:1|0:0;1:1";
    fx.text.insert("curve".into(), mine.into());
    fx.params.insert("level".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 0.5, curve: Curve::Linear }] });
    let mut img = src.clone();
    vfx::apply(&mut img, &eval_at(CURVES, Some(fx.clone()), 0.0, 36.0), 1);
    assert!(max_diff(&img, &curves_expect(&src, &proto::parse_curves(mine, 3), 0.5)) <= 1);
    // Keyed as a whole at 0 and 2 s: at 1 s each point is halfway.
    let mut keyed = fx.clone();
    let flat = vec![vec![[0.0, 0.0], [1.0, 1.0]], vec![[0.0, 0.0], [0.25, 0.2], [1.0, 1.0]], vec![[0.0, 1.0], [1.0, 1.0]]];
    assert!(set_curves(&mut keyed, "curve", flat, Some(2.0), 30.0));
    let mut img = src.clone();
    vfx::apply(&mut img, &eval_at(CURVES, Some(keyed.clone()), 1.0, 36.0), 1);
    let half = parametric::at(&keyed.text["curve"], 3, 1.0);
    assert!(half[1].len() == 3 && (half[1][1][1] - 0.4).abs() < 1e-6, "{half:?}");
    assert!(max_diff(&img, &curves_expect(&src, &half, 0.5)) <= 1);
    // The buttons: Lift Red (set a point), then Reset Curves (delete one by one, delete all, add).
    let mut fx = plugins::new_fx(info, None);
    fx.text.insert("curve".into(), mine.into());
    for (button, want) in [("lift", "0:0.25;1:0.8|0:0;0.25:0.6;1:1|0:0;1:1"), ("reset", "0:0;1:1|0:0;0.5:0.7;1:1|0:1;1:0")] {
        press(None, &fx, 0.0, button, (64, 36), 30.0, 1.0);
        wait_idle(&fx.id);
        let eds: Vec<Edit> = take_edits().into_iter().filter(|e| !e.initial).collect();
        assert_eq!(eds.len(), 1, "{button}: {eds:?}");
        assert!(eds[0].by_user);
        assert!(apply_edits(&mut fx, &eds[0].edits, false), "{button}");
        assert_eq!(fx.text["curve"], want, "{button}");
    }
    assert!(note(&fx.id).is_none_or(|n| !n.starts_with("Error")), "{:?}", note(&fx.id));
    close_hosts();
}

/// Parameter interacts through the host: "Test Curves"'s Level draws its own control in its pixels (a bar filled to
/// the value, its value as text) at the size Milan gives it, and its pen drag, arrow keys and focus reach it; what it
/// sets comes back as one gesture of the user's, and it draws the new value. The curves' background draws in curve
/// units (a dashed diagonal, red's points from getNthControlPoint). A crash in an interact is contained like any
/// other: the host dies, the plug-in is bypassed with a message.
#[test]
#[ignore]
fn param_interacts_draw_take_the_pen_and_crash_contained() {
    let _registry = crate::ofx::registry_test_lock();
    use overlay::{DrawCmd, OverlayOp, OverlayView, PenPhase, Target};
    registered();
    let _ = take_edits();
    let _ = take_events();
    let fx = plugins::new_fx(plugins::find(CURVES).unwrap(), None);
    let target = Target { fx: fx.clone(), at: 1.0, size: (64, 36), fps: 30.0, par: 1.0 };
    let view = OverlayView { pixel_scale: [1.0, 1.0], viewport: [204.0, 34.0], background: [0.2; 3] };
    let settle = || assert!(overlay::settle(std::time::Duration::from_secs(20)));
    let drawn = |param: &str| {
        let s = overlay::shown_param(&fx.id, param).expect("drawn");
        assert!(s.error.is_none(), "{:?}", s.error);
        assert!(s.drawing.draw_suite);
        s
    };
    let bar = |s: &overlay::Shown| {
        s.drawing
            .cmds
            .iter()
            .filter_map(|c| if let DrawCmd::Shape { kind: 3, pts } = c { Some(pts[1][0]) } else { None })
            .nth(1)
            .expect("the filled bar")
    };
    overlay::post_param(None, target.clone(), "level", view.clone(), OverlayOp::Draw, 1);
    settle();
    let s = drawn("level");
    assert_eq!(s.key, 1);
    // Its background is the whole control, the bar full (Level 1) at 2 pixels from the right.
    assert!(s.drawing.cmds.iter().any(|c| matches!(c, DrawCmd::Shape { kind: 3, pts } if pts[1] == [204.0, 34.0])));
    assert_eq!(bar(&s), 202.0);
    assert!(s.drawing.cmds.iter().any(|c| matches!(c, DrawCmd::Text { text, at, .. } if text == "Level 100%" && *at == [102.0, 17.0])));
    // The overlay of the Video Preview is another thing: nothing shown for it.
    assert!(overlay::shown(&fx.id).is_none());
    // A drag from x 52 to x 102: Level 0.25, then 0.5.
    for (phase, x) in [(PenPhase::Down, 52.0), (PenPhase::Motion, 80.0), (PenPhase::Up, 102.0)] {
        overlay::post_param(None, target.clone(), "level", view.clone(), overlay::pen(phase, [x, 10.0], [x, 10.0]), 2);
    }
    settle();
    let edits: Vec<Edit> = take_edits().into_iter().filter(|e| !e.initial).collect();
    assert!(!edits.is_empty() && edits.iter().all(|e| e.by_user && e.instance == fx.id && e.at == Some((1.0, 30.0))), "{edits:?}");
    assert!(edits.windows(2).all(|w| w[0].gesture == w[1].gesture) && edits[0].gesture != 0, "one gesture");
    let mut f = fx.clone();
    for e in &edits {
        overlay::apply_edits_keyed(&mut f, &e.edits, e.at.unwrap());
    }
    assert_eq!(plugins::eval(&f, 1.0).unwrap().f("level"), 0.5);
    let s = drawn("level");
    assert_eq!(bar(&s), 102.0, "drawn at its new value");
    // Focus and keys: a dotted edge while it has the keyboard; the right arrow adds a tenth.
    overlay::post_param(None, target.clone(), "level", view.clone(), OverlayOp::Focus(true), 3);
    settle();
    assert!(drawn("level").drawing.cmds.iter().any(|c| matches!(c, DrawCmd::Stipple(1))));
    overlay::post_param(
        None,
        target.clone(),
        "level",
        view.clone(),
        OverlayOp::Key { down: true, repeat: false, sym: 0xff53, text: String::new() },
        4,
    );
    settle();
    let edits: Vec<Edit> = take_edits().into_iter().filter(|e| !e.initial).collect();
    assert_eq!(edits.last().map(|e| e.edits.clone()), Some(vec![("level".to_string(), PVal::N(vec![0.6f32 as f64]))]));
    // The curves' background: in curve units, the half below the diagonal shaded, a dashed diagonal and a square on each
    // of red's two points.
    let bg = OverlayView { pixel_scale: [1.0 / 128.0, 1.0 / 128.0], viewport: [128.0, 128.0], background: [0.0; 3] };
    overlay::post_param(None, target.clone(), "curve", bg, OverlayOp::Draw, 5);
    settle();
    let s = drawn("curve");
    assert!(s.drawing.cmds.contains(&DrawCmd::Stipple(2)));
    assert!(s.drawing.cmds.iter().any(|c| matches!(c, DrawCmd::Shape { kind: 4, pts } if *pts == [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]])));
    assert!(s.drawing.cmds.iter().any(|c| matches!(c, DrawCmd::Shape { kind: 0, pts } if *pts == [[0.0, 0.0], [1.0, 1.0]])));
    let squares: Vec<[f64; 2]> =
        s.drawing.cmds.iter().filter_map(|c| if let DrawCmd::Shape { kind: 3, pts } = c { Some(pts[0]) } else { None }).collect();
    assert_eq!(squares, [[-5.0 / 128.0, -5.0 / 128.0], [1.0 - 5.0 / 128.0, 1.0 - 5.0 / 128.0]]);
    // A parameter without an interact says so.
    overlay::post_param(None, target.clone(), "reset", view.clone(), OverlayOp::Draw, 6);
    settle();
    assert!(overlay::shown_param(&fx.id, "reset").unwrap().error.as_deref().is_some_and(|e| e.contains("no interact")));
    // The X key crashes the plug-in in its interact: contained, bypassed with a message.
    overlay::post_param(None, target.clone(), "level", view.clone(), OverlayOp::Key { down: true, repeat: false, sym: 0x78, text: "x".into() }, 7);
    settle();
    let why = failure(CURVES).expect("bypassed");
    assert!(why.contains("crashed"), "{why}");
    assert!(overlay::shown_param(&fx.id, "level").unwrap().error.is_some());
    assert!(take_events().iter().any(|m| m.contains("bypassed")));
    assert!(is_bypassed(CURVES));
    clear_failures();
    close_hosts();
}

/// R32/R33b acceptance: a plug-in that crashes or hangs is contained: the host is killed, the FX is bypassed with a
/// message, and the rest of the chain (another plug-in of the same binary in a new host, the built-ins) keeps
/// rendering.
#[test]
#[ignore]
fn crash_and_hang_are_contained() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    client::RENDER_TIMEOUT_MS.store(3000, Ordering::Relaxed);
    let _ = take_events();
    let src = picture();
    let mut expect = src.clone();
    vfx::apply(&mut expect, &plugins::eval(&plugins::new_fx(plugins::find("milan.fx.invert").unwrap(), None), 0.0).unwrap(), 1);
    for (bad, word) in [(CRASH, "crashed"), (HANG, "did not answer")] {
        let started = std::time::Instant::now();
        let mut img = src.clone();
        // The chain: the bad plug-in, then the OFX invert.
        for e in [eval_at(bad, None, 0.0, 36.0), eval_at(INVERT, None, 0.0, 36.0)] {
            vfx::apply(&mut img, &e, 1);
        }
        assert!(max_diff(&img, &expect) <= 1, "{bad} is bypassed, the invert still runs");
        let why = failure(bad).expect("recorded");
        assert!(why.contains(word), "{why}");
        assert!(take_events().iter().any(|m| m.contains("bypassed")));
        assert!(bypassed_because(bad).unwrap().contains("kept"));
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        // Bypassed from now on: no new host, no wait.
        let t = std::time::Instant::now();
        vfx::apply(&mut img, &eval_at(bad, None, 1.0, 36.0), 1);
        assert!(t.elapsed() < std::time::Duration::from_millis(200));
    }
    client::RENDER_TIMEOUT_MS.store(30_000, Ordering::Relaxed);
    clear_failures();
    close_hosts();
}

/// R32: a host that panics on request is reported as crashed; Milan carries on.
#[test]
#[ignore]
fn a_panicking_host_is_reported() {
    let bin = test_bundle().join("MilanTest.ofx.bundle").join("Contents").join("Win64").join("MilanTest.ofx");
    let (mut c, n) = Conn::start(&bin).unwrap();
    assert_eq!(n, 14);
    assert!(matches!(c.request(&Req::Panic, Some(std::time::Duration::from_secs(5))), Err(client::Fail::Crashed(_))));
}

/// R33b acceptance, needs ffmpeg: a render runs OFX plug-ins as the preview does. A project with an OFX invert on its
/// event and an OFX gain on its track renders (lossless FFV1 RGB) to exactly the compositor's frames, and those show
/// both effects.
#[test]
#[ignore]
fn render_matches_preview_with_ofx_plugins() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::{plan, worker::Worker};
    use crate::project::{Clip, Project};
    registered();
    let dir = scan::tests::temp("render");
    let src = dir.join("color.mp4");
    let ok = crate::proc::ffmpeg()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x406080:s=320x240:r=30:d=1", "-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
        .arg(&src)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let m = crate::media::probe_media(&src).unwrap();
    let mut p = Project::new("ofx");
    (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
    let mut c = Clip::from_media(&m, 0.0);
    (c.duration, c.out_point) = (1.0, c.in_point + 1.0);
    c.fx.push(plugins::new_fx(plugins::find(INVERT).unwrap(), None));
    p.timeline.video_tracks[0].clips.push(c);
    let mut gain = plugins::new_fx(plugins::find(GAIN).unwrap(), None);
    gain.params.insert("gain".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 1.5, curve: Curve::Linear }] });
    p.timeline.video_tracks[0].fx.push(gain);
    p.media_pool = vec![m];
    let t = crate::render::BUILTIN.iter().find(|t| t.name == "FFV1 MKV archive").unwrap();
    let out = dir.join("out.mkv");
    let job = crate::render::start(&p, t, out.clone(), (0.0, 1.0), Default::default(), crate::Repaint::default());
    while job.status() == crate::render::Status::Running {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.status(), crate::render::Status::Done);
    let mut wk = Worker::for_render();
    wk.set_plan(std::sync::Arc::new(plan::compile(&p)));
    for k in [0i64, 15] {
        let (want, err) = wk.frame(k, 320, 240, p.settings.render_quality, None);
        assert!(err.is_none(), "{err:?}");
        let mut cmd = crate::proc::ffmpeg();
        cmd.args(["-v", "error", "-i"]).arg(&out).args(["-vf", &format!("select=eq(n\\,{k}),format=rgba"), "-frames:v", "1", "-f", "rawvideo", "-"]);
        let got = crate::proc::output(&mut cmd).unwrap().stdout;
        let want: &[u8] = bytemuck::cast_slice(&want.pixels);
        assert_eq!(got.len(), want.len());
        let diff = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(diff <= 1, "frame {k}: the render differs from the preview by {diff}");
        // Inverted (0x40, 0x60, 0x80 -> 0xBF, 0x9F, 0x7F), then 1.5x, clamped.
        let mid = &want[(120 * 320 + 160) * 4..][..4];
        let expect = [255u8, (0x9F as f32 * 1.5).round() as u8, (0x7F as f32 * 1.5).round() as u8];
        assert!(mid[..3].iter().zip(expect).all(|(a, b)| a.abs_diff(b) <= 4), "{mid:?} vs {expect:?}");
    }
    assert!(failure(INVERT).is_none() && failure(GAIN).is_none());
    drop(wk);
    close_hosts();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// R33a: the FX window's rows follow the plug-in's layout (pages in order, groups with their members, hidden
/// parameters left out, a transition's own progress parameter never shown) and the run-time state when there is one.
#[test]
fn layout_follows_pages_groups_and_state() {
    let _registry = crate::ofx::registry_test_lock();
    let mut d = desc();
    d.params[0].children = vec!["tint".into(), "grp".into(), "nope".into()];
    d.params.push(ParamDesc { children: vec!["flag".into()], ..param("page2", "Page", &[]) });
    let mut p = Plugin { info: leak_info(&d), binary: PathBuf::new(), desc: d.clone(), depth: Depth::Float, specs: HashMap::new(), stamp: (0, 0) };
    for (i, s) in p.info.params.iter().enumerate() {
        p.specs.entry(param_of(&d, s.key).to_string()).or_default().push(i);
    }
    let names = |rows: &[Row]| {
        rows.iter()
            .map(|r| match r {
                Row::Group { label, open, .. } => format!("G:{label}{}", if *open { "" } else { "(closed)" }),
                Row::Heading(h) => format!("H:{h}"),
                Row::Param { label, enabled, options, .. } => format!(
                    "{label}{}{}",
                    if *enabled { "" } else { "(off)" },
                    options.as_ref().map_or(String::new(), |o| format!("[{}]", o.join(",")))
                ),
                Row::Button { label, .. } => format!("B:{label}"),
                Row::Interact { label, .. } => format!("I:{label}"),
                Row::Curve { label, .. } => format!("C:{label}"),
            })
            .collect::<Vec<_>>()
    };
    let rows = layout_of(&p, None, &|_, d| d);
    assert_eq!(
        names(&rows),
        [
            "H:PAGE",
            "TINT",
            "G:GRP",
            "AMOUNT",
            "COUNT",
            "H:PAGE2",
            "FLAG",
            "MODE[A,B,C]",
            "POS X",
            "POS Y",
            "IDX X",
            "IDX Y",
            "IDX Z",
            "NOTE",
            "B:GO",
            "EMPTY[]"
        ]
    );
    assert!(rows.iter().any(|r| matches!(r, Row::Param { label, slider: Some((0.0, 4.0)), .. } if label == "AMOUNT")));
    assert!(rows.iter().any(|r| matches!(r, Row::Param { label, slider: Some((lo, hi)), .. } if label == "COUNT" && *lo == -100.0 && *hi == 103.0)));
    // A closed group hides its members; the plug-in's run-time state hides, greys, relabels and refills options.
    let rows = layout_of(&p, None, &|g, _| g != "grp");
    assert!(names(&rows).contains(&"G:GRP(closed)".to_string()) && !names(&rows).iter().any(|n| n == "AMOUNT"));
    let st: HashMap<String, ParamState> = [
        ("tint", ParamState { name: "tint".into(), secret: true, enabled: true, label: "TINT".into(), options: vec![] }),
        ("count", ParamState { name: "count".into(), secret: false, enabled: false, label: "Count!".into(), options: vec![] }),
        ("empty", ParamState { name: "empty".into(), secret: false, enabled: true, label: "EMPTY".into(), options: vec!["X".into(), "Y".into()] }),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let rows = layout_of(&p, Some(&st), &|_, d| d);
    let n = names(&rows);
    assert!(!n.iter().any(|x| x == "TINT") && n.contains(&"Count!(off)".to_string()) && n.contains(&"EMPTY[X,Y]".to_string()), "{n:?}");
    // The colour hint: a camera log default on an input colour space choice, once.
    let mut c = desc();
    c.id = "com.example.log".into();
    c.params.push(ParamDesc {
        options: ["ARRI LogC4", "sRGB", "Rec.709 Gamma 2.4"].iter().map(|s| s.to_string()).collect(),
        ..param("inputColorSpace", "Choice", &[0.0])
    });
    c.params.last_mut().unwrap().label = "Input Color Space".into();
    let info = leak_info(&c);
    let id = info.id;
    {
        let mut r = Registry::default();
        r.usable.insert(
            id.to_string(),
            Arc::new(Plugin { info, binary: PathBuf::new(), desc: c.clone(), depth: Depth::Float, specs: HashMap::new(), stamp: (0, 0) }),
        );
        install(r);
    }
    let fx = plugins::new_fx(info, None);
    let e = plugins::eval(&fx, 0.0).unwrap();
    let hint = colour_hint(id, &fx.id, &e).expect("a hint");
    assert!(hint.contains("Rec.709") && hint.contains("ARRI LogC4") && hint.contains("Input Color Space"), "{hint}");
    let mut srgb = fx.clone();
    srgb.params.insert("inputColorSpace".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 1.0, curve: Curve::Linear }] });
    assert!(colour_hint(id, &fx.id, &plugins::eval(&srgb, 0.0).unwrap()).is_none(), "set to sRGB: no hint");
    dismiss_hint(id);
    assert!(colour_hint(id, &fx.id, &e).is_none() && hints_changed().unwrap().contains(id) && hints_changed().is_none());
    assert!(is_bypassed("ofx:nope@1") && !is_bypassed(id) && !is_bypassed("milan.fx.invert"));
    set_registry(&ScanCache::default(), &OfxPrefs::default());
}

/// A parametric parameter is stored as text (its default curves the default), shown as a curve editor with what the
/// plug-in said of its curves, and sent at the frame's time (keyed curves interpolated); a parameter with its own
/// interact is shown as that interact at its size. The plug-in's curve edits are written as plain curves, or keyed at
/// the time of an interact's gesture when the curves are keyed; keys show in the lane and Animate off flattens them.
#[test]
fn curves_and_interacts_map_to_the_project_and_the_fx_window() {
    let _registry = crate::ofx::registry_test_lock();
    let mut d = desc();
    d.params.clear();
    let par = Parametric { dim: 2, range: [0.0, 2.0], colours: vec![1.0, 0.0, 0.0], labels: vec!["Lo".into(), "Hi".into()], background: true };
    d.params.push(ParamDesc { text: "0:0;2:2|0:1;2:1".into(), parametric: Some(par.clone()), ..param("curve", "Parametric", &[]) });
    let size = InteractSize { size: [0.0, 0.0], aspect: 6.0, min: [80.0, 20.0], preferred: [240.0, 40.0] };
    d.params.push(ParamDesc { interact: Some(size.clone()), ..param("level", "Double", &[1.0]) });
    d.params.push(ParamDesc { animates: false, parametric: Some(Parametric::default()), ..param("still", "Parametric", &[]) });
    let info = leak_info(&d);
    assert!(matches!(info.params[0].kind, ParamKind::Text { default: "0:0;2:2|0:1;2:1", .. }));
    let mut p = Plugin { info, binary: PathBuf::new(), desc: d.clone(), depth: Depth::Float, specs: HashMap::new(), stamp: (0, 0) };
    for (i, s) in p.info.params.iter().enumerate() {
        p.specs.entry(param_of(&d, s.key).to_string()).or_default().push(i);
    }
    let rows = layout_of(&p, None, &|_, d| d);
    assert_eq!(
        rows[0],
        Row::Curve {
            index: 0,
            name: "curve".into(),
            label: "CURVE".into(),
            depth: 0,
            enabled: true,
            hint: String::new(),
            curves: par.clone(),
            animates: true
        }
    );
    assert_eq!(rows[1], Row::Interact { name: "level".into(), label: "LEVEL".into(), depth: 0, enabled: true, hint: String::new(), size });
    assert!(matches!(&rows[2], Row::Curve { animates: false, .. }));
    {
        let mut r = Registry::default();
        r.usable.insert(info.id.to_string(), Arc::new(p));
        install(r);
    }
    // The default curves go to the plug-in as they are.
    let fx = plugins::new_fx(info, None);
    let vals = values(&d, &plugins::eval(&fx, 0.0).unwrap());
    assert_eq!(vals[0], ("curve".to_string(), PVal::S("0:0;2:2|0:1;2:1".into())));
    // Keyed at 1 s (the second curve lowered), the frame halfway at 0.5 s gets the curves halfway.
    let mut f = fx.clone();
    assert!(set_curves(&mut f, "curve", vec![vec![[0.0, 0.0], [2.0, 2.0]], vec![[0.0, 0.0], [2.0, 0.0]]], Some(1.0), 30.0));
    assert!(curves_animated(&f) && curve_key_times(&f) == [0.0, 1.0]);
    let mut e = plugins::eval(&f, 0.5).unwrap();
    add_frame_vals(&mut e, &f.id, true, 0.5, 36.0, 30.0, 1.0);
    assert_eq!(values(&d, &e)[0].1, PVal::S("0:0;2:2|0:0.5;2:0.5".into()));
    // It animates: the plug-in may read it at other times (`add_curves`, `values_at`).
    add_curves(&mut e, &f);
    assert_eq!(animated_names(&d, &f), ["curve"]);
    let pl = find(info.id).unwrap();
    assert_eq!(values_at(&pl, &e, 30.0).unwrap()[0].1, PVal::S("0:0;2:2|0:0;2:0".into()), "at frame 30 (1 s)");
    // The keyframe controller: a key of every curve at 2 s, then moved to 3 s, then deleted; Animate off flattens.
    key_curves(&mut f, 2.0, 30.0);
    assert_eq!(curve_key_times(&f), [0.0, 1.0, 2.0], "the curve that does not animate is not keyed");
    edit_curve_keys(&mut f, 2.0, Some(3.0), 0.01);
    assert_eq!(curve_key_times(&f), [0.0, 1.0, 3.0]);
    edit_curve_keys(&mut f, 3.0, None, 0.01);
    assert_eq!(curve_key_times(&f), [0.0, 1.0]);
    let mut flat = f.clone();
    flatten_curves(&mut flat, 0.5);
    assert_eq!(flat.text["curve"], "0:0;2:2|0:0.5;2:0.5");
    assert!(!curves_animated(&flat));
    // Not Animate: plain curves; a parameter that does not animate is never keyed.
    let mut g = fx.clone();
    assert!(set_curves(&mut g, "still", vec![vec![[0.0, 0.5]]], Some(1.0), 30.0));
    assert_eq!(g.text["still"], "0:0.5");
    // The plug-in's own edits: plain curves are written; keyed curves keep the user's keys (a button), or get a key at
    // the gesture's time (an interact).
    let edit = [("curve".to_string(), PVal::S("0:0.25;2:2|0:1;2:1".into()))];
    assert!(apply_edits(&mut g, &edit, false));
    assert_eq!(g.text["curve"], "0:0.25;2:2|0:1;2:1");
    let mut k = f.clone();
    assert!(!apply_edits(&mut k, &edit, false));
    assert!(overlay::apply_edits_keyed(&mut k, &edit, (0.5, 30.0)));
    assert_eq!(curve_key_times(&k), [0.0, 0.5, 1.0]);
    set_registry(&ScanCache::default(), &OfxPrefs::default());
}

/// R33b: an OFX transition and generator render through the host: the dissolve at p = 0.5 is the mean of A and B
/// (Swap turns it round); the 16-bit solid colour generator fills the frame with its (premultiplied) colour.
#[test]
#[ignore]
fn transition_and_generator_render_through_the_host() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let a = Rgba8Image::new([16, 8], Rgba8::from_rgba_premultiplied(200, 100, 0, 255));
    let b = Rgba8Image::new([16, 8], Rgba8::from_rgba_premultiplied(0, 100, 200, 255));
    let mut tr = crate::project::Transition { plugin: DISSOLVE.into(), ..Default::default() };
    let mut e = plugins::eval_transition(&tr).expect("an OFX transition evaluates");
    add_frame_vals(&mut e, "ev.tr", true, 0.0, 8.0, 30.0, 1.0);
    let mid = crate::transition::mix(&e, &a, &b, 0.5, 1);
    assert_eq!(mid.pixels[0].to_array(), [100, 100, 100, 255], "{:?}", failure(DISSOLVE));
    assert_eq!(crate::transition::mix(&e, &a, &b, 0.25, 1).pixels[5].to_array(), [150, 100, 50, 255]);
    tr.params.insert("swap".into(), 1.0);
    let mut e = plugins::eval_transition(&tr).unwrap();
    add_frame_vals(&mut e, "ev.tr", true, 0.0, 8.0, 30.0, 1.0);
    assert_eq!(crate::transition::mix(&e, &a, &b, 0.25, 1).pixels[5].to_array(), [50, 100, 150, 255]);
    assert!(failure(DISSOLVE).is_none());
    // The generator, with and without a frame plan (a thumbnail).
    let info = plugins::find(SOLID).unwrap();
    assert_eq!((info.kind, find(SOLID).unwrap().depth), (PluginKind::Generator, Depth::Short));
    let fx = plugins::new_fx(info, None);
    let g = plugins::eval(&fx, 0.0).unwrap();
    assert!(crate::generate::animated(&g));
    let img = crate::generate::render(&g, 8, 4, 0.0);
    assert_eq!(img.pixels[0].to_array(), [255, 128, 64, 255], "{:?}", failure(SOLID));
    let mut half = fx.clone();
    half.params.insert("color.a".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 0.5, curve: Curve::Linear }] });
    let mut g = plugins::eval(&half, 0.0).unwrap();
    add_frame_vals(&mut g, &half.id, restored(&half), 0.0, 4.0, 30.0, 1.0);
    assert_eq!(crate::generate::render(&g, 8, 4, 0.0).pixels[31].to_array(), [128, 64, 32, 128]);
    assert!(failure(SOLID).is_none());
    close_hosts();
}

fn wait_idle(id: &str) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while busy(id).is_some() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(busy(id).is_none(), "the button never returned");
}

/// R33a: what a plug-in does to its own parameters reaches Milan: a new instance's starting values (the seed), a
/// value set while rendering (the render scale it saw), hidden and greyed parameters, labels and choice options
/// changed at run time, push buttons (with the plug-in's message, as the user's own edit), and a plug-in error shown
/// as the plug-in worded it.
#[test]
#[ignore]
fn plug_in_edits_buttons_state_and_messages() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let _ = take_edits();
    let info = plugins::find(PARAMS).unwrap();
    let mut fx = plugins::new_fx(info, None);
    assert!(!restored(&fx), "a new instance holds no values yet");
    let gray = || Rgba8Image::new([8, 8], Rgba8::from_gray(100));
    let mut img = gray();
    vfx::apply(&mut img, &eval_at(PARAMS, Some(fx.clone()), 0.0, 8.0), 1);
    assert!(failure(PARAMS).is_none(), "{:?}", failure(PARAMS));
    assert_eq!(img.pixels[0].to_array(), [100, 100, 100, 255], "amount 1: unchanged");
    let eds = take_edits();
    assert_eq!(eds.len(), 1);
    let ed = &eds[0];
    assert!(ed.initial && !ed.by_user && ed.instance == fx.id && ed.plugin == PARAMS);
    // Milan stores 32-bit floats: a large integer is rounded to one (on both sides, so they agree).
    let seed = 123_456_789f32 as f64;
    assert!(ed.edits.iter().any(|e| e.0 == "seed" && e.1 == PVal::N(vec![seed])), "{:?}", ed.edits);
    assert!(ed.edits.iter().any(|e| e.0 == "note" && e.1 == PVal::S("hi".into())));
    // Values the user set first stand; the seed fills in.
    fx.params.insert("amount".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 2.0, curve: Curve::Linear }] });
    assert!(apply_edits(&mut fx, &ed.edits, ed.initial));
    assert_eq!((fx.params["seed"].keys[0].v, fx.params["amount"].keys[0].v, fx.text["note"].as_str()), (seed as f32, 2.0, "hi"));
    assert!(!apply_edits(&mut fx, &ed.edits, true), "applied once");
    // The run-time state: Extra is hidden in Simple mode, shown in Advanced; the layout follows it.
    let rows = |fx: &Fx| layout(PARAMS, &fx.id, &|_, d| d).unwrap();
    let labels =
        |rows: &[Row]| rows.iter().filter_map(|r| if let Row::Param { label, .. } = r { Some(label.clone()) } else { None }).collect::<Vec<_>>();
    let st = state(&fx.id).expect("reported with the first frame");
    assert!(st["extra"].secret && st["sawScale"].secret);
    assert!(!labels(&rows(&fx)).contains(&"Extra".to_string()));
    assert!(matches!(&rows(&fx)[0], Row::Group { label, open: true, .. } if label == "Controls"));
    // The seed's slider spans a range around its default, the stored value stands outside it.
    assert!(rows(&fx).iter().any(|r| matches!(r, Row::Param { label, slider: Some((lo, hi)), .. } if label == "Seed" && *lo <= 0.0 && *hi <= 100.0)));
    assert_eq!(plugins::eval(&fx, 0.0).unwrap().f("seed"), seed as f32, "not clamped to the slider's range");
    assert_eq!(rows(&fx).iter().filter(|r| matches!(r, Row::Button { .. })).count(), 3);
    // Amount 2 now (restored): the picture doubles. The plug-in writes the render scale it saw (0.5: a preview-size
    // picture) into a parameter during the render: that stays its own, or every differently sized frame would change
    // the project (and render it again).
    let mut img = gray();
    vfx::apply(&mut img, &eval_at(PARAMS, Some(fx.clone()), 0.0, 16.0), 1);
    assert_eq!(img.pixels[0].to_array(), [200, 200, 200, 255]);
    let eds = take_edits();
    assert!(eds.iter().flat_map(|e| &e.edits).all(|e| e.0 != "sawScale"), "{eds:?}");
    for ed in &eds {
        apply_edits(&mut fx, &ed.edits, ed.initial);
    }
    assert!(!fx.params.contains_key("sawScale"));
    vfx::apply(&mut gray(), &eval_at(PARAMS, Some(fx.clone()), 0.0, 8.0), 1);
    assert!(take_edits().iter().flat_map(|e| &e.edits).all(|e| e.0 != "sawScale"), "nor set back and reported again");
    fx.params.insert("mode".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 1.0, curve: Curve::Linear }] });
    vfx::apply(&mut gray(), &eval_at(PARAMS, Some(fx.clone()), 0.0, 8.0), 1);
    assert!(!state(&fx.id).unwrap()["extra"].secret, "Advanced shows Extra");
    assert!(labels(&rows(&fx)).contains(&"Extra".to_string()));
    let _ = take_edits();
    // Push buttons: Bump adds one to Amount with a message; Refresh refills the list, relabels it, greys Note and picks
    // "Three"; Broken fails with the plug-in's own error and does not bypass the plug-in.
    press(None, &fx, 0.0, "bump", (8, 8), 30.0, 1.0);
    wait_idle(&fx.id);
    let eds = take_edits();
    assert_eq!(eds.len(), 1);
    assert!(eds[0].by_user && !eds[0].initial);
    assert!(eds[0].edits.contains(&("amount".to_string(), PVal::N(vec![3.0]))), "{:?}", eds[0].edits);
    assert!(apply_edits(&mut fx, &eds[0].edits, false));
    assert_eq!(fx.params["amount"].keys[0].v, 3.0);
    assert_eq!(note(&fx.id).as_deref(), Some("Message: [bump] bumped to 3"));
    press(None, &fx, 0.0, "refresh", (8, 8), 30.0, 1.0);
    wait_idle(&fx.id);
    let eds = take_edits();
    assert!(eds[0].edits.contains(&("list".to_string(), PVal::N(vec![2.0]))));
    let st = state(&fx.id).unwrap();
    assert_eq!(
        (st["list"].options.clone(), st["list"].label.as_str(), st["note"].enabled),
        (vec!["One".to_string(), "Two".into(), "Three".into()], "List (3)", false)
    );
    let r = rows(&fx);
    assert!(r.iter().any(|r| matches!(r, Row::Param { label, options: Some(o), .. } if label == "List (3)" && o.len() == 3)));
    assert!(r.iter().any(|r| matches!(r, Row::Param { label, enabled: false, .. } if label == "Note")));
    assert!(note(&fx.id).is_none(), "a button without messages clears the last ones");
    press(None, &fx, 0.0, "broken", (8, 8), 30.0, 1.0);
    wait_idle(&fx.id);
    assert_eq!(note(&fx.id).as_deref(), Some("Error: [broken] Could not do that."));
    assert!(failure(PARAMS).is_none() && take_edits().is_empty());
    // A render error carries the plug-in's words, verbatim, into the failure the FX window and Plug-In Manager show.
    fx.params.insert("mode".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 2.0, curve: Curve::Linear }] });
    vfx::apply(&mut gray(), &eval_at(PARAMS, Some(fx.clone()), 0.0, 8.0), 1);
    let why = failure(PARAMS).expect("bypassed");
    assert!(why.contains("Error: [renderer] No Vulkan physical device is available. (7)"), "{why}");
    assert!(bypassed_because(PARAMS).unwrap().contains("No Vulkan physical device is available."));
    assert!(entries().iter().any(|e| e.id == PARAMS && matches!(&e.status, Status::Failed(w) if w.contains("No Vulkan"))));
    clear_failures();
    close_hosts();
}

/// R33b bench: the plug-in host round trip at 1080p (shared memory both ways, the OFX invert) against the built-in
/// invert on the same picture. Prints BENCH lines for tools/bench.ps1.
#[test]
#[ignore]
fn bench_ofx_roundtrip_1080p() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let (w, h) = (1920usize, 1080usize);
    let src = Rgba8Image {
        size: [w, h],
        pixels: (0..w * h).map(|i| Rgba8::from_rgba_premultiplied((i % 251) as u8, (i / w % 253) as u8, (i % 97) as u8, 255)).collect(),
    };
    let builtin = plugins::eval(&plugins::new_fx(plugins::find("milan.fx.invert").unwrap(), None), 0.0).unwrap();
    let k = std::thread::available_parallelism().map_or(1, |n| n.get());
    let time = |e: &FxEval, k: usize| {
        let mut img = src.clone();
        vfx::apply(&mut img, e, k); // warm: the host starts, the instance is made
        let t = std::time::Instant::now();
        for _ in 0..20 {
            img = src.clone();
            vfx::apply(&mut img, e, k);
        }
        (t.elapsed().as_secs_f64() * 1000.0 / 20.0, img)
    };
    let (base, want) = time(&builtin, k);
    let (float, got) = time(&eval_at(INVERT, None, 0.0, h as f64), 1);
    assert!(max_diff(&got, &want) <= 1 && failure(INVERT).is_none());
    let p = find(INVERT).unwrap();
    let byte = {
        let r = Render {
            index: p.desc.index,
            instance: "bench8".into(),
            w: w as u32,
            h: h as u32,
            depth: Depth::Byte,
            scale: 1.0,
            par: 1.0,
            fps: 30.0,
            restored: true,
            ..Default::default()
        };
        let mut img = src.clone();
        let e = eval_at(INVERT, None, 0.0, h as f64);
        render(&p, r.clone(), &mut img, None, true, &e).unwrap();
        let t = std::time::Instant::now();
        for _ in 0..20 {
            render(&p, r.clone(), &mut img, None, true, &e).unwrap();
        }
        t.elapsed().as_secs_f64() * 1000.0 / 20.0
    };
    println!("BENCH ofx_roundtrip_1080p float_ms={float:.2} byte_ms={byte:.2} builtin_invert_ms={base:.2} float_overhead_ms={:.2}", float - base);
    close_hosts();
}

/// A5: the plug-in host, started as Milan starts it (Job Object, no window), can make a Vulkan device of its own, as
/// Spektrafilm does. Strict where the system has a Vulkan loader; elsewhere it only has to answer.
#[test]
#[ignore]
fn the_host_can_make_a_vulkan_device() {
    let bin = test_bundle().join("MilanTest.ofx.bundle").join("Contents").join("Win64").join("MilanTest.ofx");
    let (mut c, _) = Conn::start(&bin).unwrap();
    let reply = c.request(&Req::GpuCheck, Some(std::time::Duration::from_secs(20))).expect("the host answers");
    println!("{reply:?}");
    let loader = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32").join("vulkan-1.dll")).is_some_and(|p| p.is_file());
    match reply {
        Reply::Rendered(o) => assert!(o.messages[0].contains("compute queue)") && !o.messages[0].contains(" 0 physical"), "{:?}", o.messages),
        Reply::Error(e) => assert!(!loader, "a Vulkan loader is installed but the host could not use it: {e}"),
        r => panic!("{r:?}"),
    }
    c.quit();
}

/// R33c: every OFX plug-in in the VEGAS Pro 15 bundles (`MILAN_VEGAS_OFX`, default `C:\Program Files\VEGAS\VEGAS Pro
/// 15.0\OFX Video Plug-Ins`; read only, never copied) is loaded, described and rendered once (96x54) in probe hosts:
/// background flag on, a hidden desktop, dialogs noted, a hang killed. Writes `ofx-vegas15.csv` and the dialog log to
/// `MILAN_COMPAT_OUT` (default %TEMP%\milan-agent\ofx2\compat). Nothing is asserted about the plug-ins: the CSV is the
/// result; the test only checks that the probe itself ran every binary and wrote a row per plug-in.
#[test]
#[ignore]
fn vegas15_compat_report() {
    let _registry = crate::ofx::registry_test_lock();
    let dir =
        std::env::var_os("MILAN_VEGAS_OFX").map_or_else(|| PathBuf::from(r"C:\Program Files\VEGAS\VEGAS Pro 15.0\OFX Video Plug-Ins"), PathBuf::from);
    if !dir.is_dir() {
        println!("{} is not there: nothing to test", dir.display());
        return;
    }
    let out_dir =
        std::env::var_os("MILAN_COMPAT_OUT").map_or_else(|| std::env::temp_dir().join("milan-agent").join("ofx2").join("compat"), PathBuf::from);
    std::fs::create_dir_all(&out_dir).unwrap();
    let log = out_dir.join("host-dialogs.log");
    let _ = std::fs::remove_file(&log);
    *lock(&client::PROBE_LOG) = Some(log.clone());
    // `MILAN_COMPAT_DLL_DIRS` (;-separated): folders the probe hosts may load a plug-in's imports from (the VEGAS folder
    // holds ErrorReport.dll, OpenColorIO.dll and proDADMercalli20.dll); Milan Pro itself never adds them.
    let dll_dirs: Vec<PathBuf> = std::env::var_os("MILAN_COMPAT_DLL_DIRS")
        .map(|v| std::env::split_paths(&v).filter(|p| !p.as_os_str().is_empty()).collect())
        .unwrap_or_default();
    *lock(&client::PROBE_DLL_DIRS) = dll_dirs.clone();
    client::DESCRIBE_TIMEOUT_MS.store(10_000, Ordering::Relaxed);
    client::RENDER_TIMEOUT_MS.store(20_000, Ordering::Relaxed);
    let started = std::time::Instant::now();
    let cache = scan::scan(std::slice::from_ref(&dir), &ScanCache::default(), true, &scan::describe_binary);
    set_registry(&cache, &OfxPrefs::default());
    let describe_ms = started.elapsed().as_millis();
    let (w, h) = (96usize, 54usize);
    let src = Rgba8Image {
        size: [w, h],
        pixels: (0..w * h).map(|i| Rgba8::from_rgba_premultiplied((i % w * 255 / w) as u8, (i / w * 255 / h) as u8, 128, 255)).collect(),
    };
    let b_img = Rgba8Image::new([w, h], Rgba8::from_rgba_premultiplied(20, 200, 40, 255));
    let csv_cell = |s: &str| {
        let s = s.replace('\n', " ");
        if s.contains([',', '"']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut binaries = 0;
    for b in &cache.binaries {
        binaries += 1;
        let file = b.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        for (i, e) in &b.errors {
            let idx = i.map_or(String::new(), |i| i.to_string());
            rows.push(vec![
                file.clone(),
                idx,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                "0".into(),
                if i.is_none() { "no".into() } else { "yes".into() },
                "no".into(),
                "no".into(),
                String::new(),
                e.clone(),
            ]);
        }
        for d in &b.plugins {
            let id = id_of(d);
            let base = vec![
                file.clone(),
                d.index.to_string(),
                d.id.clone(),
                d.label.clone(),
                d.group.clone(),
                d.contexts.iter().map(|c| c.trim_start_matches("OfxImageEffectContext")).collect::<Vec<_>>().join(" "),
                d.context.trim_start_matches("OfxImageEffectContext").to_string(),
                d.depths.iter().map(|x| x.trim_start_matches("OfxBitDepth")).collect::<Vec<_>>().join(" "),
                d.params.len().to_string(),
                "yes".into(),
                "yes".into(),
            ];
            let mut row = base;
            if let Some(why) = unsupported(d) {
                row.extend(["no".into(), String::new(), why]);
                rows.push(row);
                continue;
            }
            let Some(info) = plugins::find(&id) else {
                row.extend(["no".into(), String::new(), "not registered".into()]);
                rows.push(row);
                continue;
            };
            let fx = plugins::new_fx(info, None);
            let mut e = plugins::eval(&fx, 0.0).expect("evaluates");
            add_frame_vals(&mut e, &fx.id, false, 0.0, h as f64, 30.0, 1.0);
            let t = std::time::Instant::now();
            let what = match info.kind {
                PluginKind::Transition => {
                    transition(&e, &src, &b_img, 0.5).map(|o| if o.pixels == src.pixels { "renders (SourceFrom passed through)" } else { "renders" })
                }
                PluginKind::Generator => {
                    let o = generate(&e, w as u32, h as u32, 0.0);
                    failure(&id).is_none().then(|| if o.pixels.iter().all(|p| p.a() == 0) { "renders (transparent)" } else { "renders" })
                }
                _ => {
                    let mut img = src.clone();
                    apply(&mut img, &e);
                    failure(&id).is_none().then(|| if img.pixels == src.pixels { "renders (identity at defaults)" } else { "renders" })
                }
            };
            let ms = t.elapsed().as_millis().to_string();
            match (what, failure(&id)) {
                (Some(w), None) => row.extend([w.to_string(), ms, String::new()]),
                (_, why) => row.extend(["no".into(), ms, why.unwrap_or_default()]),
            }
            rows.push(row);
        }
    }
    // Dialogs the hosts' window watcher saw.
    let dialogs = std::fs::read_to_string(&log).unwrap_or_default();
    let mut csv =
        String::from("binary,index,identifier,label,grouping,contexts,context_used,depths,params,loads,describes,renders,render_ms,error\n");
    for r in &rows {
        csv.push_str(&r.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","));
        csv.push('\n');
    }
    std::fs::write(out_dir.join("ofx-vegas15.csv"), &csv).unwrap();
    let plugins_n = rows.iter().filter(|r| !r[2].is_empty()).count();
    let rendered = rows.iter().filter(|r| r[11].starts_with("renders")).count();
    println!(
        "COMPAT binaries={binaries} rows={} plugins={plugins_n} rendered={rendered} describe_ms={describe_ms} total_ms={} dll_dirs={dll_dirs:?} dialogs={:?}",
        rows.len(),
        started.elapsed().as_millis(),
        dialogs.lines().collect::<Vec<_>>()
    );
    println!("{}", out_dir.join("ofx-vegas15.csv").display());
    *lock(&client::PROBE_LOG) = None;
    lock(&client::PROBE_DLL_DIRS).clear();
    client::DESCRIBE_TIMEOUT_MS.store(2_000, Ordering::Relaxed);
    client::RENDER_TIMEOUT_MS.store(30_000, Ordering::Relaxed);
    clear_failures();
    close_hosts();
    set_registry(&ScanCache::default(), &OfxPrefs::default());
    assert!(binaries > 0 && !rows.is_empty());
}

/// A curve read at a NaN x (a plug-in's `parametricParamGetValue` with a bad number) gives its first point's value
/// rather than panicking, which aborted the plug-in host.
#[test]
fn curve_value_at_nan_does_not_panic() {
    let pts = [[0.0, 0.25], [0.5, 0.5], [1.0, 1.0]];
    assert_eq!(proto::curve_value(&pts, f64::NAN), 0.25);
    assert_eq!(proto::curve_value(&pts, 0.5), 0.5);
}
