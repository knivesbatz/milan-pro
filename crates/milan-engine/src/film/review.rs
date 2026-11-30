//! Review material: contact sheets of Film Emulation across stocks and output media, rendered through the real render
//! path (a PNG sequence from `engine::render`, captions by Milan's own Titles & Text) on FFmpeg-generated demo footage
//! and on a generated chart (a ColorChecker-like patch set, skin tones, grey and hue ramps, a bright light), into
//! %TEMP%\milan-review\film\ (with `MILAN_TEST_GPU=1`, composed on the GPU, into %TEMP%\milan-review\filmgpu\). Needs
//! ffmpeg: `cargo test --release -p milan-engine -- --ignored film_contact_sheets`.
use crate::{Rgba8, Rgba8Image};
use std::path::{Path, PathBuf};
use crate::plugins::{find, new_fx};
use crate::project::{Clip, Curve, Keyframe, Keyframes, MediaItem, Project, Track, TrackKind};
use crate::render::{BUILTIN, Template};

const W: u32 = 480;
const H: u32 = 270;
const FPS: f64 = 24.0;

/// The 24 patches of a ColorChecker Classic in sRGB (the published average reflectances' sRGB coordinates, rounded).
const CHECKER: [[u8; 3]; 24] = [
    [115, 82, 68],
    [194, 150, 130],
    [98, 122, 157],
    [87, 108, 67],
    [133, 128, 177],
    [103, 189, 170],
    [214, 126, 44],
    [80, 91, 166],
    [193, 90, 99],
    [94, 60, 108],
    [157, 188, 64],
    [224, 163, 46],
    [56, 61, 150],
    [70, 148, 73],
    [175, 54, 60],
    [231, 199, 31],
    [187, 86, 149],
    [8, 133, 161],
    [243, 243, 242],
    [200, 200, 200],
    [160, 160, 160],
    [122, 122, 121],
    [85, 85, 85],
    [52, 52, 52],
];

/// Skin tones from light to deep.
const SKIN: [[u8; 3]; 6] = [[255, 224, 196], [234, 192, 160], [214, 164, 128], [181, 128, 92], [140, 94, 66], [92, 60, 44]];

fn hue(h: f32) -> [u8; 3] {
    let f = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        (255.0 * (1.0 - (k.min(4.0 - k).clamp(0.0, 1.0)))) as u8
    };
    [f(5.0), f(3.0), f(1.0)]
}

/// The chart, `W` x `H`.
pub fn chart() -> Rgba8Image {
    let (w, h) = (W as usize, H as usize);
    let mut img = Rgba8Image::new([w, h], Rgba8::from_gray(30));
    let mut rect = |x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 3]| {
        for y in y0..y1.min(h) {
            for x in x0..x1.min(w) {
                img.pixels[y * w + x] = Rgba8::from_rgb(c[0], c[1], c[2]);
            }
        }
    };
    // ColorChecker: 6 x 4 patches on the left two thirds.
    for (i, c) in CHECKER.iter().enumerate() {
        let (cx, cy) = (i % 6, i / 6);
        rect(8 + cx * 50, 8 + cy * 50, 8 + cx * 50 + 44, 8 + cy * 50 + 44, *c);
    }
    // Skin tones.
    for (i, c) in SKIN.iter().enumerate() {
        rect(316 + (i % 3) * 52, 8 + (i / 3) * 52, 316 + (i % 3) * 52 + 46, 8 + (i / 3) * 52 + 46, *c);
    }
    // A black frame with a bright light in it (for halation).
    rect(316, 112, 470, 200, [4, 4, 6]);
    rect(380, 146, 398, 164, [255, 255, 255]);
    // Grey ramp and hue sweep across the bottom.
    for x in 8..w - 8 {
        let t = (x - 8) as f32 / (w - 17) as f32;
        let g = (t * 255.0).round() as u8;
        rect(x, 212, x + 1, 236, [g, g, g]);
        rect(x, 240, x + 1, 262, hue(t));
    }
    img
}

fn footage(dir: &Path, name: &str, src: &str) -> MediaItem {
    let path = dir.join(name);
    if !path.exists() {
        let ok = crate::proc::ffmpeg()
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", src])
            .args(["-vf", "format=rgb24,scale=out_color_matrix=bt709:out_range=tv,format=yuv444p", "-colorspace", "bt709"])
            .args(["-color_primaries", "bt709", "-color_trc", "bt709", "-c:v", "libx264", "-qp", "0"])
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

fn key(v: f32) -> Keyframes<f32> {
    Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Curve::Linear }] }
}

fn caption(p: &mut Project, at: f64, len: f64, text: &str) {
    let info = find("milan.gen.text").expect("built in");
    let mut fx = new_fx(info, info.presets.iter().find(|pr| pr.name == "Subtitle"));
    fx.text.insert("text".into(), text.into());
    fx.params.insert("size".into(), key(0.06));
    fx.params.insert("shadow".into(), key(1.0));
    crate::edit::insert_generated(p, Some(0), at, fx, text, len).expect("a caption");
}

fn render(p: &Project, dir: &Path, stem: &str, end: f64) -> Vec<PathBuf> {
    let t: &Template = BUILTIN.iter().find(|t| t.name == "PNG sequence").expect("a PNG sequence template");
    let out = dir.join(format!("{stem}_000000.png"));
    let job = crate::render::start(p, t, out, (0.0, end), Default::default(), crate::Repaint::default());
    while job.status() == crate::render::Status::Running {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(job.status(), crate::render::Status::Done, "{stem} rendered");
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("listed")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&format!("{stem}_"))))
        .collect();
    v.sort();
    v
}

fn load(path: &Path) -> Rgba8Image {
    let d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).expect("frame")));
    let mut r = d.read_info().expect("png");
    let mut buf = vec![0; r.output_buffer_size().expect("a PNG size")];
    let info = r.next_frame(&mut buf).expect("png frame");
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = info.line_size / w;
    Rgba8Image { size: [w, h], pixels: (0..w * h).map(|i| Rgba8::from_rgb(buf[i * ch], buf[i * ch + 1], buf[i * ch + 2])).collect() }
}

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

/// (caption, stock id, medium index; "" = no FX).
const ITEMS: [(&str, &str, f32); 18] = [
    ("Source", "", 0.0),
    ("Portra 400 / paper", "portra400", 1.0),
    ("Ektar 100 / paper", "ektar100", 1.0),
    ("Gold 200 / paper", "gold200", 1.0),
    ("Superia X-TRA 400 / paper", "superia400", 1.0),
    ("CineStill 800T / 2383", "cinestill800t", 2.0),
    ("Vision3 250D / 2383", "vision250d", 2.0),
    ("Vision3 500T / 2383", "vision500t", 2.0),
    ("Eterna 500 / ETERNA-CP", "eterna500", 3.0),
    ("Ektachrome E100 / slide", "ektachromee100", 4.0),
    ("Velvia 50 / slide", "velvia50", 4.0),
    ("Kodachrome 64 / slide", "kodachrome64", 4.0),
    ("Tri-X 400 / paper", "trix400", 1.0),
    ("CineStill 800T / paper, halation x8", "cinestill800t", 1.0),
    ("instax mini", "instaxmini", 0.0),
    ("LomoChrome Purple / paper", "lomochromepurple", 1.0),
    ("Portra 400 / negative", "portra400", 5.0),
    ("Portra 400 / Cineon scan", "portra400", 6.0),
];

fn film_sheet(dir: &Path, stem: &str, src: &MediaItem) -> PathBuf {
    let mut p = Project::new("film review");
    (p.settings.width, p.settings.height, p.settings.frame_rate) = (W, H, FPS);
    p.timeline.video_tracks = vec![Track::new("Titles", TrackKind::Video), Track::new("Video", TrackKind::Video)];
    p.media_pool.push(src.clone());
    let info = find(super::ID).expect("registered");
    for (i, (name, id, medium)) in ITEMS.iter().enumerate() {
        let at = i as f64;
        let mut c = clip(src, at, 1.0, if src.duration > 2.0 { (at * 0.4) % (src.duration - 1.0) } else { 0.0 });
        if !id.is_empty() {
            let idx = super::STOCKS.iter().position(|s| s.0 == *id).expect("listed");
            let mut fx = new_fx(info, None);
            fx.params.insert("stock".into(), key(idx as f32));
            fx.params.insert("medium".into(), key(*medium));
            if name.contains("halation x8") {
                fx.params.insert("halation".into(), key(8.0));
            }
            c.fx = vec![fx];
        }
        p.timeline.video_tracks[1].clips.push(c);
        caption(&mut p, at, 1.0, name);
    }
    let frames = render(&p, dir, stem, ITEMS.len() as f64);
    let tiles: Vec<Rgba8Image> = (0..ITEMS.len()).map(|i| load(&frames[((i as f64 + 0.5) * FPS) as usize])).collect();
    let out = dir.join(format!("{stem}.png"));
    crate::rgba::save_png(&out, &sheet(&tiles, 6)).expect("saved");
    out
}

#[test]
#[ignore]
fn film_contact_sheets() {
    // Composed on the GPU (`MILAN_TEST_GPU=1`), the sheets go beside the CPU's.
    let name = if crate::gpu::current().is_some() { "filmgpu" } else { "film" };
    let dir = std::env::temp_dir().join("milan-review").join(name);
    let work = std::env::temp_dir().join("milan-agent").join(name).join("sheets");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).expect("work folder");
    std::fs::create_dir_all(&dir).expect("review folder");
    let chart_png = work.join("chart.png");
    crate::rgba::save_png(&chart_png, &chart()).expect("chart");
    let chart = crate::media::probe_media(&chart_png).expect("chart probed");
    let demo = footage(&work, "testsrc2.mp4", "testsrc2=size=480x270:rate=24:duration=12");
    let made = [film_sheet(&work, "film_chart", &chart), film_sheet(&work, "film_demo", &demo)];
    for f in &made {
        let to = dir.join(f.file_name().expect("named"));
        std::fs::copy(f, &to).expect("copied");
        println!("contact sheet: {}", to.display());
    }
    let _ = std::fs::remove_dir_all(&work);
}
