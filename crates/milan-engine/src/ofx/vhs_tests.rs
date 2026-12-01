//! The VHS plug-in bundled with Milan Pro (Milan VHS, `plugins/milan-vhs`: a separate GPL-3.0-only program, never linked
//! into Milan) through Milan's OFX host. The ignored tests build it with cargo, as the OFX tests build
//! tools/ofx-test-plugin, and need the plug-in host built first (`cargo build --release`):
//! `cargo test --release -p milan-engine -- --ignored --test-threads=1 vhs_plugin`.
use super::*;
use crate::plugins;
use crate::{Rgba8, Rgba8Image};
use std::sync::OnceLock;

pub const VHS: &str = "ofx:org.milanpro.vhs@1";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("crates/<crate>").to_path_buf()
}

/// Milan's OpenFX declarations and the plug-in's copy of them (`plugins/milan-vhs/src/ofx.rs`) are the same below
/// their headers.
#[test]
fn ofx_declarations_match_milan() {
    let body = |p: PathBuf| {
        let s = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).replace("\r\n", "\n");
        s[s.find("#![allow(").expect("the declarations")..].to_string()
    };
    let ours = body(repo().join("crates").join("milan-plugin-host").join("src").join("ofx.rs"));
    let theirs = body(repo().join("plugins").join("milan-vhs").join("src").join("ofx.rs"));
    assert!(ours == theirs, "plugins/milan-vhs/src/ofx.rs differs from crates/milan-plugin-host/src/ofx.rs: copy it over (below its header)");
}

/// `cargo <args>` on the plug-in's workspace into target/milan-vhs; its standard output.
fn cargo(args: &[&str]) -> String {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut cmd = std::process::Command::new(cargo);
    cmd.args(args)
        .args(["--release", "--offline", "--quiet", "--manifest-path"])
        .arg(repo().join("plugins").join("milan-vhs").join("Cargo.toml"))
        .arg("--target-dir")
        .arg(repo().join("target").join("milan-vhs"));
    let out = crate::proc::output(&mut cmd).expect("cargo runs");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The plug-in built and bundled (its `bundle` example) once per run, in a folder of its own under
/// %TEMP%\milan-agent\vhs-plugin (a host from an earlier run may still hold the file: then a folder of this run's own).
pub fn bundle() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        assert!(client::host_exe().is_some(), "build milan-plugin-host first: cargo build --release");
        let base = std::env::temp_dir().join("milan-agent").join("vhs-plugin");
        let place = |dir: PathBuf| -> Result<PathBuf, String> {
            let _ = std::fs::remove_dir_all(&dir);
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            // The DLL first: `cargo run --example` builds only the rlib the example links against.
            let mut lib = std::process::Command::new(&cargo);
            lib.args(["build", "--release", "--offline", "--quiet", "--lib", "--manifest-path"])
                .arg(repo().join("plugins").join("milan-vhs").join("Cargo.toml"))
                .arg("--target-dir")
                .arg(repo().join("target").join("milan-vhs"));
            match crate::proc::output(&mut lib) {
                Ok(o) if o.status.success() => {}
                Ok(o) => return Err(format!("cargo build failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr))),
                Err(e) => return Err(format!("cargo did not start: {e}")),
            }
            let mut cmd = std::process::Command::new(&cargo);
            cmd.args(["run", "--release", "--offline", "--quiet", "--example", "bundle", "--manifest-path"])
                .arg(repo().join("plugins").join("milan-vhs").join("Cargo.toml"))
                .arg("--target-dir")
                .arg(repo().join("target").join("milan-vhs"))
                .arg("--")
                .arg(&dir);
            match crate::proc::output(&mut cmd) {
                Ok(o) if o.status.success() => Ok(dir),
                Ok(o) => Err(format!("cargo failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr))),
                Err(e) => Err(format!("cargo did not start: {e}")),
            }
        };
        match place(base.join("bundles")) {
            Ok(dir) => dir,
            Err(first) => place(base.join(format!("bundles-{}", std::process::id()))).unwrap_or_else(|second| {
                panic!(
                    "the plug-in builds and bundles:
{first}
{second}"
                )
            }),
        }
    })
    .clone()
}

/// The bundle scanned through the plug-in host and registered.
pub fn registered() {
    let cache = scan::scan(&[bundle()], &ScanCache::default(), false, &scan::describe_binary);
    assert!(cache.binaries.len() == 1 && cache.binaries[0].errors.is_empty(), "{:?}", cache.binaries);
    set_registry(&cache, &Default::default());
}

/// An instance at preset `preset` with Seed `seed`, evaluated at frame `frame` (30 fps) for pictures `full_h` high.
fn eval(preset: &str, seed: f32, frame: i64, full_h: f64) -> FxEval {
    let info = plugins::find(VHS).expect("registered");
    let mut fx = plugins::new_fx(info, info.presets.iter().find(|p| p.name == preset));
    fx.params.insert("seed".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: seed, curve: Curve::Linear }] });
    let t = frame as f64 / 30.0;
    let mut e = plugins::eval(&fx, t).expect("evaluates");
    add_frame_vals(&mut e, &fx.id, restored(&fx), t, full_h, 30.0, 1.0);
    e
}

/// Colour bars over a gradient with a box, a band of transparency along the top.
fn picture(w: usize, h: usize) -> Rgba8Image {
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let bars = [[235, 235, 16], [16, 235, 235], [16, 235, 16], [235, 16, 235], [235, 16, 16], [16, 16, 235]];
            let c = if v < 0.5 { bars[(u * 6.0) as usize % 6] } else { [(u * 255.0) as u8; 3] };
            let c = if (0.6..0.8).contains(&u) && (0.6..0.8).contains(&v) { [250, 250, 250] } else { c };
            let a = if y < h / 10 { (x * 255 / w) as u32 } else { 255 };
            Rgba8::from_rgba_premultiplied((c[0] as u32 * a / 255) as u8, (c[1] as u32 * a / 255) as u8, (c[2] as u32 * a / 255) as u8, a as u8)
        })
        .collect();
    Rgba8Image { size: [w, h], pixels: px }
}

/// The plug-in's own CPU output for `img` (its `render_raw` example): through its float path as Milan sends floats
/// (each 8-bit value / 255) and back as Milan takes them, or (`byte`) through its 8-bit path.
fn cpu(img: &Rgba8Image, preset: &str, seed: f32, frame: i64, byte: bool) -> Rgba8Image {
    let exe = repo().join("target").join("milan-vhs").join("release").join("examples").join("render_raw.exe");
    let dir = std::env::temp_dir().join("milan-agent").join("vhs-plugin").join(format!("raw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (input, output) = if byte { (dir.join("in.rgba"), dir.join("out.rgba")) } else { (dir.join("in.f32"), dir.join("out.f32")) };
    let bytes: Vec<u8> = if byte {
        img.pixels.iter().flat_map(|p| p.to_array()).collect()
    } else {
        img.pixels.iter().flat_map(|p| p.to_array()).flat_map(|v| (v as f32 / 255.0).to_le_bytes()).collect()
    };
    std::fs::write(&input, bytes).unwrap();
    let [w, h] = img.size;
    let mut cmd = std::process::Command::new(&exe);
    cmd.args([w.to_string(), h.to_string(), frame.to_string(), preset.to_string()]).arg(&input).arg(&output).arg(format!("seed={seed}"));
    let out = crate::proc::output(&mut cmd).expect("render_raw runs");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let raw = std::fs::read(&output).unwrap();
    let mut back = img.clone();
    let depth = if byte { Depth::Byte } else { Depth::Float };
    // Milan's own conversion back from OFX rows, bottom first: the CPU output's rows (top first) turned over.
    let row = w * bpp(depth);
    let flipped: Vec<u8> = (0..h).rev().flat_map(|y| raw[y * row..(y + 1) * row].iter().copied()).collect();
    take(&flipped, depth, &mut back);
    let _ = std::fs::remove_dir_all(&dir);
    back
}

fn max_diff(a: &Rgba8Image, b: &Rgba8Image) -> u8 {
    a.pixels.iter().zip(&b.pixels).flat_map(|(p, q)| (0..4).map(move |i| p.to_array()[i].abs_diff(q.to_array()[i]))).max().unwrap_or(0)
}

/// The bundle is described through the host as the plug-in declares itself: "VHS" in "Milan", 8-bit and float, every
/// parameter with its range and default, and the bundle's presets as tiles after Default.
#[test]
#[ignore]
fn vhs_plugin_describes_through_the_host() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let p = find(VHS).expect("usable");
    assert_eq!((p.desc.label.as_str(), p.desc.group.as_str(), p.depth), ("VHS", "Milan", Depth::Float));
    assert_eq!(p.desc.depths, ["OfxBitDepthByte", "OfxBitDepthFloat"]);
    let info = plugins::find(VHS).unwrap();
    assert_eq!((info.name, info.group, info.kind), ("VHS", "Milan", PluginKind::VideoFx));
    // The only VHS: VHS (Classic) is gone, its projects, presets and packages converted to the plug-in.
    assert!(plugins::find("milan.fx.vhs").is_none());
    let vhs: Vec<&str> = plugins::catalog(PluginKind::VideoFx).filter(|i| i.name.contains("VHS")).map(|i| i.id).collect();
    assert_eq!(vhs, [VHS]);
    let names: Vec<&str> = info.presets.iter().map(|p| p.name).collect();
    assert_eq!(names, ["Default", "Camcorder 2003", "Clean Tape", "Worn Tape", "Noisy S-Video", "Clean S-Video", "Rental Tape", "Noisy Composite"]);
    let cam = &info.presets[1];
    assert!(cam.vals.contains(&("render_height", 480.0)) && cam.text == [("stamp_text", "JUN 14 2003  9:41 PM")]);
    assert_eq!(info.params.len(), 40, "every ntscqt parameter, the stamp, its text and the Seed");
    let spec = |k: &str| info.params.iter().find(|s| s.key == k).unwrap_or_else(|| panic!("{k}")).kind;
    assert!(matches!(spec("video_noise"), ParamKind::Float { min: 0.0, max: 4200.0, default: 2.0 }));
    assert!(matches!(spec("ringing"), ParamKind::Float { min: 0.0, max: 1.0, default: 1.0 }));
    assert!(matches!(spec("output_vhs_tape_speed"), ParamKind::Choice { default: 0, .. }));
    assert!(matches!(spec("emulating_vhs"), ParamKind::Bool { default: true }));
    assert!(matches!(spec("stamp_text"), ParamKind::Text { default: "PLAY", .. }));
    let groups: Vec<&str> = p.desc.params.iter().filter(|d| d.kind == "Group").map(|d| d.label.as_str()).collect();
    assert_eq!(groups, ["Composite", "Ringing", "Color and noise", "VHS", "Head switching", "Picture"]);
    close_hosts();
}

/// A frame through the host equals the plug-in's own CPU output for the same picture, values and frame: in float
/// (what Milan sends it) and in 8-bit, with alpha kept; the same frame again is the same, the next one differs.
#[test]
#[ignore]
fn vhs_plugin_matches_its_own_cpu_output() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    cargo(&["build", "--example", "render_raw"]);
    let src = picture(320, 180);
    for (preset, seed, frame) in [("Camcorder 2003", 5.0, 12), ("Rental Tape", 3.0, 40), ("Default", 0.0, 0)] {
        let e = eval(preset, seed, frame, 180.0);
        let mut host = src.clone();
        crate::vfx::apply(&mut host, &e, 1);
        assert!(failure(VHS).is_none(), "{:?}", failure(VHS));
        assert!(host.pixels != src.pixels, "{preset} changes the picture");
        let want = cpu(&src, preset, seed, frame, false);
        assert!(host.pixels == want.pixels, "{preset}: the host's float frame differs from the plug-in's own by {}", max_diff(&host, &want));
        assert!(host.pixels.iter().zip(&src.pixels).all(|(a, b)| a.to_array()[3] == b.to_array()[3]), "alpha kept");
        let mut again = src.clone();
        crate::vfx::apply(&mut again, &e, 1);
        assert!(again.pixels == host.pixels, "{preset}: the same frame again");
        // 8-bit through the host's shared memory.
        let p = find(VHS).unwrap();
        let r = Render { depth: Depth::Byte, ..request(&p, &e, src.size) };
        let mut byte = src.clone();
        render(&p, r, &mut byte, None, true, &e).unwrap();
        let want8 = cpu(&src, preset, seed, frame, true);
        assert!(byte.pixels == want8.pixels, "{preset}: 8-bit differs by {}", max_diff(&byte, &want8));
    }
    let mut next = src.clone();
    crate::vfx::apply(&mut next, &eval("Camcorder 2003", 5.0, 13, 180.0), 1);
    let mut this = src.clone();
    crate::vfx::apply(&mut this, &eval("Camcorder 2003", 5.0, 12, 180.0), 1);
    assert!(next.pixels != this.pixels, "the next frame has new noise");
    close_hosts();
}

/// Needs ffmpeg: a render runs the plug-in as the preview does. A project with VHS on its event renders (lossless FFV1
/// RGB) to the compositor's frames, frame by frame, in any order, and they show the effect.
#[test]
#[ignore]
fn vhs_plugin_render_matches_preview() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::project::{Clip, Project};
    use crate::{plan, worker::Worker};
    registered();
    let dir = std::env::temp_dir().join("milan-agent").join("vhs-plugin").join(format!("render-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("bars.mp4");
    let ok = crate::proc::ffmpeg()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=30:d=1", "-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
        .arg(&src)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let m = crate::media::probe_media(&src).unwrap();
    let mut p = Project::new("vhs");
    (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
    let mut c = Clip::from_media(&m, 0.0);
    (c.duration, c.out_point) = (1.0, c.in_point + 1.0);
    let info = plugins::find(VHS).unwrap();
    let mut fx = plugins::new_fx(info, info.presets.iter().find(|p| p.name == "Worn Tape"));
    fx.params.insert("seed".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 9.0, curve: Curve::Linear }] });
    c.fx.push(fx);
    let bare = Clip { fx: Vec::new(), ..c.clone() };
    p.timeline.video_tracks[0].clips.push(c);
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
    let mut plain = p.clone();
    plain.timeline.video_tracks[0].clips = vec![bare];
    let mut wk0 = Worker::for_render();
    wk0.set_plan(std::sync::Arc::new(plan::compile(&plain)));
    // Out of order, and frame 15 twice.
    for k in [15i64, 0, 29, 15] {
        let (want, err) = wk.frame(k, 320, 240, p.settings.render_quality, None);
        assert!(err.is_none(), "{err:?}");
        let mut cmd = crate::proc::ffmpeg();
        cmd.args(["-v", "error", "-i"]).arg(&out).args(["-vf", &format!("select=eq(n\\,{k}),format=rgba"), "-frames:v", "1", "-f", "rawvideo", "-"]);
        let got = crate::proc::output(&mut cmd).unwrap().stdout;
        let want: &[u8] = bytemuck::cast_slice(&want.pixels);
        assert_eq!(got.len(), want.len());
        let diff = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(diff <= 1, "frame {k}: the render differs from the preview by {diff}");
        let (raw, _) = wk0.frame(k, 320, 240, p.settings.render_quality, None);
        let changed = got.iter().zip(bytemuck::cast_slice::<_, u8>(&raw.pixels)).filter(|(a, b)| a.abs_diff(**b) > 8).count();
        assert!(changed > got.len() / 10, "frame {k} shows the effect ({changed} values changed)");
    }
    assert!(failure(VHS).is_none());
    drop((wk, wk0));
    close_hosts();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project saved with VHS (Classic) (`tests/fixtures/vhs-classic-format1.mnle`) runs on the plug-in: its converted
/// FX evaluate through the plug-in's own parameters (mapped values and keyframes; what was not mapped at the
/// plug-in's defaults) and render through the host.
#[test]
#[ignore]
fn vhs_plugin_runs_a_vhs_classic_project() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    let o = crate::project::Project::open(&repo().join("tests").join("fixtures").join("vhs-classic-format1.mnle")).unwrap();
    let fx = &o.project.timeline.video_tracks[0].clips[0].fx[0];
    assert_eq!(fx.plugin, VHS);
    let info = plugins::find(VHS).unwrap();
    for k in fx.params.keys() {
        assert!(info.params.iter().any(|s| s.key == k), "{k} is one of the plug-in's parameters");
    }
    let at = |t: f64| plugins::eval(fx, t).expect("evaluates through the plug-in");
    let e = at(2.0);
    assert_eq!((e.f("color_bleed_horiz"), e.f("video_noise"), e.f("video_chroma_noise"), e.f("vhs_edge_wave")), (5.0, 2100.0, 4096.0, 3.0));
    assert!(e.on("vhs_head_switching") && !at(0.0).on("vhs_head_switching") && e.on("stamp"));
    assert_eq!((e.t("stamp_text"), e.f("seed")), ("JUN 14 2003", 7.0));
    assert_eq!((e.f("ringing"), e.f("render_height"), e.i("output_vhs_tape_speed")), (1.0, 600.0, 0), "the plug-in's defaults");
    let src = picture(320, 180);
    let mut e = e;
    add_frame_vals(&mut e, &fx.id, restored(fx), 2.0, 180.0, 30.0, 1.0);
    let mut img = src.clone();
    crate::vfx::apply(&mut img, &e, 1);
    assert!(failure(VHS).is_none(), "{:?}", failure(VHS));
    assert!(img.pixels != src.pixels, "the converted FX changes the picture");
    close_hosts();
}

/// With the plug-in, the Camcorder 2003 FX Package is the plug-in's Camcorder 2003 preset and Add Noise, needing
/// nothing; applied, VHS is on with that preset's values.
#[test]
#[ignore]
fn vhs_plugin_camcorder_package() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::mvfx::packages;
    registered();
    let cam = packages::builtins().into_iter().find(|p| p.name == "Camcorder 2003").unwrap();
    assert!(!cam.desc.contains("needs"), "{}", cam.desc);
    assert_eq!(packages::summary(&cam), "VHS + Add Noise");
    let info = plugins::find(VHS).unwrap();
    let preset = info.presets.iter().find(|p| p.name == "Camcorder 2003").unwrap();
    assert_eq!(cam.fx[0].plugin, VHS);
    assert_eq!(cam.fx[0].params, preset.vals.iter().map(|&(k, v)| (k.to_string(), v)).collect());
    assert_eq!(cam.fx[0].text["stamp_text"], "JUN 14 2003  9:41 PM");
    let chain = packages::instantiate(&cam);
    assert!(chain.iter().all(|f| f.enabled));
    assert_eq!(plugins::eval(&chain[0], 0.0), plugins::eval(&plugins::new_fx(info, Some(preset)), 0.0));
    assert!(packages::thumb(&cam).pixels != crate::thumbs::sample().pixels);
    close_hosts();
}

/// The choosers' tiles of the plug-in render in the background through the host (`thumbs::hosted`): each preset's
/// tile differs from the plain sample and from every other, the Camcorder 2003 package's tile has VHS on top of what
/// the UI thread draws, nothing is reported, and the next run (memory forgotten, as at the next start) reads every
/// tile from disk without asking the host.
#[test]
#[ignore]
fn vhs_plugin_thumbnails_render_in_the_background_and_cache() {
    let _registry = crate::ofx::registry_test_lock();
    use crate::mvfx::packages;
    use crate::thumbs::{self, hosted};
    use std::time::Duration;
    registered();
    let _ = take_events();
    let dir = std::env::temp_dir().join("milan-agent").join("thumbs").join(format!("vhs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    hosted::set_disk(Some(dir.clone()));
    hosted::forget();
    let info = plugins::find(VHS).unwrap();
    let cam = packages::builtins().into_iter().find(|p| p.name == "Camcorder 2003").unwrap();
    let mut jobs: Vec<hosted::Job> =
        info.presets.iter().map(|pr| hosted::job(PluginKind::VideoFx, &[plugins::new_fx(info, Some(pr))], 0.35).expect("hosted")).collect();
    jobs.push(hosted::job(PluginKind::VideoFx, &packages::instantiate(&cam), 0.35).expect("the package has VHS"));
    let run = |jobs: &[hosted::Job]| -> Vec<Arc<Rgba8Image>> {
        jobs.iter()
            .map(|j| match hosted::wait(j, Duration::from_secs(120)) {
                hosted::State::Ready(img) => img,
                s => panic!("{s:?}: {:?}", failure(VHS)),
            })
            .collect()
    };
    let (r0, d0) = hosted::stats();
    let first = run(&jobs);
    let (r1, d1) = hosted::stats();
    assert_eq!((r1 - r0, d1 - d0), (jobs.len() as u64, 0), "rendered through the host");
    let plain = thumbs::sample();
    for (i, a) in first.iter().enumerate() {
        assert_eq!(a.size, [thumbs::W, thumbs::H]);
        assert!(a.pixels != plain.pixels, "tile {i} is not the plain sample");
        for (j, b) in first[..i].iter().enumerate() {
            assert!(a.pixels != b.pixels, "tile {i} differs from tile {j}");
        }
    }
    assert!(first.last().unwrap().pixels != packages::thumb(&cam).pixels, "VHS is on the package's tile");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), jobs.len(), "one file per tile");
    assert!(failure(VHS).is_none() && take_events().is_empty(), "nothing reported");
    // The next run: nothing in memory, every tile from disk, the host not asked.
    close_hosts();
    hosted::forget();
    let second = run(&jobs);
    let (r2, d2) = hosted::stats();
    assert_eq!((r2 - r1, d2 - d1), (0, jobs.len() as u64), "read from disk");
    assert!(first.iter().zip(&second).all(|(a, b)| a.pixels == b.pixels));
    hosted::set_disk(None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Milliseconds per frame through the host at 1080p and at a quarter-size preview (960 x 540), per preset: the
/// frame's trip through shared memory, the float conversions and the plug-in's own work.
/// `cargo test --release -p milan-engine -- --ignored --nocapture --test-threads=1 bench_vhs_plugin`
#[test]
#[ignore]
fn bench_vhs_plugin_1080p() {
    let _registry = crate::ofx::registry_test_lock();
    registered();
    for (w, h) in [(1920, 1080), (960, 540)] {
        let src = picture(w, h);
        for preset in ["Default", "Camcorder 2003", "Noisy S-Video", "Rental Tape", "Noisy Composite"] {
            let e = eval(preset, 0.0, 3, 1080.0);
            let mut img = src.clone();
            crate::vfx::apply(&mut img, &e, 1);
            let n = 10;
            let t = std::time::Instant::now();
            for _ in 0..n {
                let mut img = src.clone();
                crate::vfx::apply(&mut img, &e, 1);
                std::hint::black_box(&img);
            }
            println!("vhs plug-in through the host, {w}x{h} {preset}: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / n as f64);
        }
    }
    assert!(failure(VHS).is_none());
    close_hosts();
}
