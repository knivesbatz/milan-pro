//! Review material: contact sheets of the MVFX looks, optics, temporal FX, transitions (at p = 0.25, 0.5 and 0.75)
//! and FX Packages, each rendered through the real render path (a PNG sequence from `engine::render`, titles by
//! Milan's own Titles & Text) on FFmpeg-generated footage, into %TEMP%\milan-review\mvfx\. Needs ffmpeg:
//! `cargo test --release -p milan-engine -- --ignored mvfx_contact_sheets` (`MILAN_TEST_GPU=1` renders on the GPU).
use crate::{Rgba8, Rgba8Image};
use std::path::{Path, PathBuf};
use crate::plugins::{PluginKind, find, new_fx};
use crate::project::{Clip, MediaItem, Project, Track, TrackKind};
use crate::render::{BUILTIN, Template};

const W: u32 = 480;
const H: u32 = 270;
const FPS: f64 = 24.0;

fn footage(dir: &Path, name: &str, src: &str) -> MediaItem {
    let path = dir.join(name);
    if !path.exists() {
        let ok = crate::proc::ffmpeg()
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", src])
            .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
            .arg(&path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "ffmpeg made {name}");
    }
    crate::media::probe_media(&path).expect("probed")
}

fn clip(m: &MediaItem, at: f64, len: f64, from: f64) -> Clip {
    let mut c = Clip::from_media(m, at);
    (c.in_point, c.duration, c.out_point) = (from, len, from + len);
    c
}

fn project() -> Project {
    let mut p = Project::new("mvfx review");
    (p.settings.width, p.settings.height, p.settings.frame_rate) = (W, H, FPS);
    p.timeline.video_tracks = vec![Track::new("Titles", TrackKind::Video), Track::new("Video", TrackKind::Video)];
    p
}

/// A caption on the title track over `at..at + len`.
fn caption(p: &mut Project, at: f64, len: f64, text: &str) {
    let info = find("milan.gen.text").expect("built in");
    let mut fx = new_fx(info, info.presets.iter().find(|pr| pr.name == "Subtitle"));
    fx.text.insert("text".into(), text.into());
    let key = |v| crate::project::Keyframes { keys: vec![crate::project::Keyframe { t: 0.0, v, curve: crate::project::Curve::Linear }] };
    fx.params.insert("size".into(), key(0.075));
    fx.params.insert("shadow".into(), key(1.0));
    crate::edit::insert_generated(p, Some(0), at, fx, text, len).expect("a caption");
}

/// The project rendered as a PNG sequence over `0..end`, its frames by number.
fn render(p: &Project, dir: &Path, stem: &str, end: f64) -> Vec<PathBuf> {
    let t: &Template = BUILTIN.iter().find(|t| t.name == "PNG sequence").expect("a PNG sequence template");
    let out = dir.join(format!("{stem}_000000.png"));
    let job = crate::render::start(p, t, out, (0.0, end), Default::default(), crate::Repaint::default());
    while job.status() == crate::render::Status::Running {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(job.status(), crate::render::Status::Done, "{stem} rendered");
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&format!("{stem}_"))))
        .collect();
    v.sort();
    v
}

fn load(path: &Path) -> Rgba8Image {
    let d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut r = d.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().expect("a PNG size")];
    let info = r.next_frame(&mut buf).unwrap();
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = info.line_size / w;
    Rgba8Image { size: [w, h], pixels: (0..w * h).map(|i| Rgba8::from_rgb(buf[i * ch], buf[i * ch + 1], buf[i * ch + 2])).collect() }
}

/// Tiles in rows of `cols`, 6 px apart on dark grey.
fn sheet(tiles: &[Rgba8Image], cols: usize) -> Rgba8Image {
    let [tw, th] = tiles[0].size;
    let rows = tiles.len().div_ceil(cols);
    let (w, h) = (6 + cols * (tw + 6), 6 + rows * (th + 6));
    let mut out = Rgba8Image::new([w, h], Rgba8::from_gray(40));
    for (i, t) in tiles.iter().enumerate() {
        let (ox, oy) = (6 + (i % cols) * (tw + 6), 6 + (i / cols) * (th + 6));
        for y in 0..th {
            out.pixels[(oy + y) * w + ox..(oy + y) * w + ox + tw].copy_from_slice(&t.pixels[y * tw..(y + 1) * tw]);
        }
    }
    out
}

fn frame_at(frames: &[PathBuf], t: f64) -> Rgba8Image {
    load(&frames[((t * FPS).round() as usize).min(frames.len() - 1)])
}

/// Each FX (plug-in, preset) on its own `seg`-second event of `src`; the frames at `picks` seconds into each.
fn fx_sheet(dir: &Path, stem: &str, src: &MediaItem, items: &[(&str, &str)], seg: f64, picks: &[f64], cols: usize) -> PathBuf {
    let mut p = project();
    p.media_pool.push(src.clone());
    for (i, (id, preset)) in items.iter().enumerate() {
        let info = find(id).unwrap_or_else(|| panic!("{id}"));
        let at = i as f64 * seg;
        let mut c = clip(src, at, seg, at % 8.0);
        c.fx = vec![new_fx(info, info.presets.iter().find(|p| p.name == *preset))];
        p.timeline.video_tracks[1].clips.push(c);
        caption(&mut p, at, seg, &if *preset == "Default" { info.name.to_string() } else { format!("{} / {preset}", info.name) });
    }
    let frames = render(&p, dir, stem, items.len() as f64 * seg);
    let tiles: Vec<Rgba8Image> = (0..items.len()).flat_map(|i| picks.iter().map(move |t| i as f64 * seg + t)).map(|t| frame_at(&frames, t)).collect();
    let out = dir.join(format!("{stem}.png"));
    crate::rgba::save_png(&out, &sheet(&tiles, cols)).unwrap();
    out
}

/// The plug-ins of `set` with their most telling preset (the second, else Default).
fn pick(set: &'static [crate::plugins::PluginInfo], kind: PluginKind) -> Vec<(&'static str, &'static str)> {
    set.iter().filter(|i| i.kind == kind).map(|i| (i.id, i.presets.get(1).unwrap_or(&i.presets[0]).name)).collect()
}

#[test]
#[ignore]
fn mvfx_contact_sheets() {
    let dir = std::env::temp_dir().join("milan-review").join("mvfx");
    let work = std::env::temp_dir().join("milan-agent").join("mvfx").join("sheets");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let a = footage(&work, "a.mp4", "testsrc2=s=480x270:r=24:d=12");
    let b = footage(&work, "b.mp4", "mandelbrot=s=480x270:r=24,trim=duration=12");
    let mut made = Vec::new();
    // Looks: every look at its era preset.
    let looks = pick(super::looks::PLUGINS, PluginKind::VideoFx);
    made.push(fx_sheet(&work, "looks", &a, &looks, 1.0, &[0.5], 5));
    // Optics and motion: each lens and blur at two presets, the shake at three moments.
    let optics: Vec<(&str, &str)> =
        super::optics::PLUGINS.iter().flat_map(|i| i.presets.iter().take(3).skip(1).map(move |p| (i.id, p.name))).collect();
    made.push(fx_sheet(&work, "optics", &a, &optics, 1.0, &[0.5], 4));
    // Temporal: four consecutive moments of each (a quarter second apart).
    let temporal: Vec<(&str, &str)> = super::temporal::PLUGINS
        .iter()
        .flat_map(|i| i.presets.iter().skip(1).take(2).map(move |p| (i.id, p.name)))
        .chain([("milan.fx.camera_shake", "Beat Hit 120 BPM"), ("milan.fx.glitch", "Every Frame")])
        .collect();
    made.push(fx_sheet(&work, "temporal", &a, &temporal, 2.0, &[0.25, 0.5, 0.75, 1.0], 4));
    // Transitions at p = 0.25, 0.5 and 0.75: A for 1.5 s, B from 0.5 s in, a 1 s overlap.
    {
        let mut p = project();
        p.media_pool = vec![a.clone(), b.clone()];
        let trs: Vec<&crate::plugins::PluginInfo> = super::trans::PLUGINS.iter().collect();
        for (i, info) in trs.iter().enumerate() {
            let at = i as f64 * 2.0;
            let mut cb = clip(&b, at + 0.5, 1.5, (at % 8.0) + 0.5);
            cb.transition = Some(crate::edit::transition_of(&new_fx(info, None)));
            p.timeline.video_tracks[1].clips.push(clip(&a, at, 1.5, at % 8.0));
            p.timeline.video_tracks[1].clips.push(cb);
            caption(&mut p, at, 2.0, info.name);
        }
        let frames = render(&p, &work, "transitions", trs.len() as f64 * 2.0);
        let tiles: Vec<Rgba8Image> = (0..trs.len()).flat_map(|i| [0.75, 1.0, 1.25].map(|t| frame_at(&frames, i as f64 * 2.0 + t))).collect();
        let out = work.join("transitions.png");
        crate::rgba::save_png(&out, &sheet(&tiles, 3)).unwrap();
        made.push(out);
    }
    // FX Packages: each built-in package on its own event.
    {
        let mut p = project();
        p.media_pool.push(a.clone());
        let pk = super::packages::builtins();
        for (i, k) in pk.iter().enumerate() {
            let at = i as f64;
            let mut c = clip(&a, at, 1.0, at % 8.0);
            c.fx = super::packages::instantiate(k);
            p.timeline.video_tracks[1].clips.push(c);
            caption(&mut p, at, 1.0, &k.name);
        }
        let frames = render(&p, &work, "packages", pk.len() as f64);
        let tiles: Vec<Rgba8Image> = (0..pk.len()).map(|i| frame_at(&frames, i as f64 + 0.5)).collect();
        let out = work.join("packages.png");
        crate::rgba::save_png(&out, &sheet(&tiles, 5)).unwrap();
        made.push(out);
    }
    for f in &made {
        let to = dir.join(f.file_name().unwrap());
        std::fs::copy(f, &to).unwrap();
        println!("contact sheet: {}", to.display());
    }
    let _ = std::fs::remove_dir_all(&work);
}

/// The bundled VHS plug-in (Milan VHS, `plugins/milan-vhs`, through Milan's OFX host) at each of its presets on Milan's
/// demo footage (testsrc2 and SMPTE HD bars at 1920 x 1080), rendered through the real render path at 1080p, laid out
/// as the in-engine port's sheets were (`vhs_contact_sheets` on wip-ntsc, captions "new: <preset>"): an overview (each
/// frame at a third of its size) and a detail sheet (a 1:1 crop of each), into %TEMP%\milan-review\vhs-plugin\ as
/// `plugin_overview.png` and `plugin_detail.png`. When the port's sheets are in %TEMP%\milan-review\vhs\
/// (`new_overview.png`, `new_detail.png`), `port_vs_plugin_*.png` stacks the two and the difference is printed.
/// Needs ffmpeg and the plug-in host: `cargo test --release -p milan-engine -- --ignored --nocapture vhs_plugin_contact_sheets`.
#[test]
#[ignore]
fn vhs_plugin_contact_sheets() {
    let _registry = crate::ofx::registry_test_lock();
    crate::ofx::vhs_tests::registered();
    let dir = std::env::temp_dir().join("milan-review").join("vhs-plugin");
    let work = std::env::temp_dir().join("milan-agent").join("vhs-plugin").join("sheets");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let a = footage(&work, "testsrc2.mp4", "testsrc2=size=1920x1080:rate=30:duration=4");
    let b = footage(&work, "smptebars.mp4", "smptehdbars=size=1920x1080:rate=30:duration=4");
    let info = find(crate::ofx::vhs_tests::VHS).expect("the VHS plug-in");
    let mut p = Project::new("vhs plug-in review");
    (p.settings.width, p.settings.height, p.settings.frame_rate) = (1920, 1080, 30.0);
    p.timeline.video_tracks = vec![Track::new("Titles", TrackKind::Video), Track::new("Video", TrackKind::Video)];
    p.media_pool = vec![a.clone(), b.clone()];
    let presets: Vec<&str> = info.presets.iter().map(|p| p.name).collect();
    let mut items: Vec<(&MediaItem, Option<&str>)> = vec![(&a, None), (&b, None)];
    items.extend(presets.iter().map(|n| (&a, Some(*n))));
    items.extend(presets.iter().map(|n| (&b, Some(*n))));
    let seg = 0.5;
    for (i, (m, preset)) in items.iter().enumerate() {
        let at = i as f64 * seg;
        let mut c = clip(m, at, seg, 1.0 + (i % 4) as f64 * 0.5);
        if let Some(name) = preset {
            c.fx = vec![new_fx(info, info.presets.iter().find(|p| p.name == *name))];
        }
        p.timeline.video_tracks[1].clips.push(c);
        caption(&mut p, at, seg, &format!("new: {}", preset.unwrap_or("source")));
    }
    let frames = render(&p, &work, "vhs", items.len() as f64 * seg);
    assert!(crate::ofx::failure(info.id).is_none(), "{:?}", crate::ofx::failure(info.id));
    let pick = |i: usize| load(&frames[((i as f64 * seg + 0.25) * 30.0).round() as usize]);
    let third = |img: &Rgba8Image| -> Rgba8Image {
        let (w, h) = (img.size[0] / 3, img.size[1] / 3);
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w * 3, i / w * 3);
                let mut s = [0u32; 3];
                for dy in 0..3 {
                    for dx in 0..3 {
                        let p = img.pixels[(y + dy) * img.size[0] + x + dx].to_array();
                        (0..3).for_each(|c| s[c] += p[c] as u32);
                    }
                }
                Rgba8::from_rgb((s[0] / 9) as u8, (s[1] / 9) as u8, (s[2] / 9) as u8)
            })
            .collect();
        Rgba8Image { size: [w, h], pixels: px }
    };
    let crop = |img: &Rgba8Image, x0: usize, y0: usize| -> Rgba8Image {
        let (w, h) = (640, 360);
        Rgba8Image { size: [w, h], pixels: (0..w * h).map(|i| img.pixels[(y0 + i / w) * img.size[0] + x0 + i % w]).collect() }
    };
    let tiles: Vec<Rgba8Image> = (0..items.len()).map(|i| third(&pick(i))).collect();
    let testsrc = |i: usize| i == 0 || (2..2 + presets.len()).contains(&i);
    let details: Vec<Rgba8Image> = (0..items.len()).map(|i| if testsrc(i) { crop(&pick(i), 520, 300) } else { crop(&pick(i), 640, 600) }).collect();
    let cols = presets.len() + 1;
    let order: Vec<usize> = std::iter::once(0).chain(2..2 + presets.len()).chain(std::iter::once(1)).chain(2 + presets.len()..items.len()).collect();
    for (kind, set) in [("overview", &tiles), ("detail", &details)] {
        let ours = sheet(&order.iter().map(|&i| set[i].clone()).collect::<Vec<_>>(), cols);
        let path = dir.join(format!("plugin_{kind}.png"));
        crate::rgba::save_png(&path, &ours).unwrap();
        println!("contact sheet: {}", path.display());
        let port = std::env::temp_dir().join("milan-review").join("vhs").join(format!("new_{kind}.png"));
        if !port.exists() {
            continue;
        }
        let old = load(&port);
        if old.size != ours.size {
            println!("the port's {kind} sheet is {:?}, this one {:?}: not compared", old.size, ours.size);
            continue;
        }
        let diffs: Vec<u8> =
            old.pixels.iter().zip(&ours.pixels).flat_map(|(a, b)| (0..3).map(move |c| a.to_array()[c].abs_diff(b.to_array()[c]))).collect();
        let mean = diffs.iter().map(|&d| d as f64).sum::<f64>() / diffs.len() as f64;
        let over = diffs.iter().filter(|&&d| d > 8).count() as f64 / diffs.len() as f64 * 100.0;
        let same = diffs.iter().filter(|&&d| d == 0).count() as f64 / diffs.len() as f64 * 100.0;
        println!(
            "{kind}: against the in-engine port's sheet, mean difference {mean:.3}, {same:.2} % of values equal, {over:.3} % differ by more than 8"
        );
        let w = old.size[0];
        let mut both = Rgba8Image::new([w, old.size[1] * 2], Rgba8::from_gray(40));
        both.pixels[..old.pixels.len()].copy_from_slice(&old.pixels);
        both.pixels[old.pixels.len()..].copy_from_slice(&ours.pixels);
        let ba = dir.join(format!("port_vs_plugin_{kind}.png"));
        crate::rgba::save_png(&ba, &both).unwrap();
        println!("port (top) and plug-in (bottom): {}", ba.display());
        assert!(mean < 1.0, "{kind}: the plug-in's sheet differs from the port's by {mean:.3} on average");
    }
    crate::ofx::close_hosts();
    let _ = std::fs::remove_dir_all(&work);
}
