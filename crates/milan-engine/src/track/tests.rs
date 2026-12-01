//! R59: the motion tracker on synthetic sequences made in memory (a textured square moving, growing and turning over
//! a textured background, rendered 2 x 2 supersampled at sub-pixel poses), on a generated event through the engine's
//! own frames, and (needs FFmpeg) on an encoded clip through the decoders.
use std::sync::Arc;
use std::time::{Duration, Instant};
use crate::edit::{self, TrackTarget};
use crate::project::{Clip, Curve, Keyframe, Keyframes, MediaItem, MediaType, MotionTrack, Project, TrackShape};
use crate::render::Status;
use super::klt::Gray;
use super::*;

/// A smooth random field: values on a grid `cell` pixels apart, bilinear in between.
struct Field {
    cell: f64,
    gw: usize,
    gh: usize,
    vals: Vec<f32>,
}

impl Field {
    fn new(w: f64, h: f64, cell: f64, lo: f32, hi: f32, seed: u64) -> Field {
        let (gw, gh) = ((w / cell) as usize + 3, (h / cell) as usize + 3);
        let mut s = seed | 1;
        let vals = (0..gw * gh)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                lo + (s % 10_000) as f32 / 10_000.0 * (hi - lo)
            })
            .collect();
        Field { cell, gw, gh, vals }
    }

    fn at(&self, x: f64, y: f64) -> f32 {
        let (u, v) = ((x / self.cell).clamp(0.0, (self.gw - 2) as f64), (y / self.cell).clamp(0.0, (self.gh - 2) as f64));
        let (i, j) = ((u as usize).min(self.gw - 2), (v as usize).min(self.gh - 2));
        let (a, b) = ((u - i as f64) as f32, (v - j as f64) as f32);
        let g = |i: usize, j: usize| self.vals[j * self.gw + i];
        (g(i, j) * (1.0 - a) + g(i + 1, j) * a) * (1.0 - b) + (g(i, j + 1) * (1.0 - a) + g(i + 1, j + 1) * a) * b
    }
}

/// Where the square is: its centre, scale and rotation (degrees, clockwise on screen).
#[derive(Clone, Copy, Debug)]
struct Pose {
    c: [f64; 2],
    s: f64,
    deg: f64,
}

/// A `w` x `h` frame: a square `2 half` pixels wide, textured, over a static textured background.
struct Scene {
    w: usize,
    h: usize,
    half: f64,
    bg: Gray,
    tex: Field,
}

impl Scene {
    fn new(w: usize, h: usize, half: f64) -> Scene {
        let back = Field::new(w as f64, h as f64, 3.0, 80.0, 170.0, 99);
        let bg = Gray { w, h, px: (0..w * h).map(|i| back.at((i % w) as f64, (i / w) as f64)).collect() };
        Scene { w, h, half, bg, tex: Field::new(2.0 * half, 2.0 * half, 5.0, 20.0, 235.0, 7) }
    }

    fn render(&self, p: Pose) -> Gray {
        let mut g = self.bg.clone();
        let reach = self.half * p.s * std::f64::consts::SQRT_2 + 2.0;
        let (x0, x1) = ((p.c[0] - reach).max(0.0) as usize, ((p.c[0] + reach).ceil().max(0.0) as usize).min(self.w));
        let (y0, y1) = ((p.c[1] - reach).max(0.0) as usize, ((p.c[1] + reach).ceil().max(0.0) as usize).min(self.h));
        let (sn, cs) = p.deg.to_radians().sin_cos();
        for y in y0..y1 {
            for x in x0..x1 {
                let mut acc = 0.0;
                for (sx, sy) in [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
                    let (qx, qy) = (x as f64 + sx - p.c[0], y as f64 + sy - p.c[1]);
                    // The inverse of p = c + s R o (R clockwise on screen).
                    let (ox, oy) = ((cs * qx + sn * qy) / p.s, (-sn * qx + cs * qy) / p.s);
                    acc +=
                        if ox.abs() <= self.half && oy.abs() <= self.half { self.tex.at(ox + self.half, oy + self.half) } else { self.bg.at(x, y) };
                }
                g.px[y * self.w + x] = acc / 4.0;
            }
        }
        g
    }
}

/// The scene's frames at `poses`, rendered when asked for (`delay` each: a slow decoder).
struct Synth {
    scene: Arc<Scene>,
    poses: Vec<Pose>,
    delay: Duration,
}

impl FrameSource for Synth {
    fn size(&self) -> (usize, usize) {
        (self.scene.w, self.scene.h)
    }

    fn frames(&self) -> i64 {
        self.poses.len() as i64
    }

    fn frame(&mut self, k: i64) -> Result<Frame, String> {
        std::thread::sleep(self.delay);
        Ok(Frame::Gray(Arc::new(self.scene.render(self.poses[k as usize]))))
    }
}

/// A region `r` pixels each way around `c` on a `size` frame (normalised), position only or with `sim`.
fn region(c: [f64; 2], r: f64, size: (usize, usize), sim: bool) -> MotionTrack {
    let (w, h) = (size.0 as f64, size.1 as f64);
    MotionTrack::new(
        TrackShape::Rectangle,
        [((c[0] - r) / w) as f32, ((c[1] - r) / h) as f32, ((c[0] + r) / w) as f32, ((c[1] + r) / h) as f32],
        0.0,
        sim,
    )
}

fn wait(j: &TrackJob, secs: u64) -> Status {
    let until = Instant::now() + Duration::from_secs(secs);
    while j.job.status() == Status::Running && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    j.job.status()
}

/// The run's keys against the poses: RMS position error (pixels), worst scale error (relative) and rotation error
/// (degrees).
fn errors(keys: &[(i64, crate::project::TrackPoint)], poses: &[Pose], size: (usize, usize)) -> (f64, f64, f64) {
    let p0 = poses[0];
    let (mut se, mut ds, mut dr) = (0.0, 0.0f64, 0.0f64);
    for (k, tp) in keys {
        let p = poses[*k as usize];
        let (x, y) = (tp.x as f64 * size.0 as f64, tp.y as f64 * size.1 as f64);
        se += (x - p.c[0]).powi(2) + (y - p.c[1]).powi(2);
        ds = ds.max((tp.scale as f64 / (p.s / p0.s) - 1.0).abs());
        dr = dr.max((tp.rot as f64 - (p.deg - p0.deg)).abs());
    }
    ((se / keys.len() as f64).sqrt(), ds, dr)
}

fn run(scene: Scene, poses: Vec<Pose>, r: f64, sim: bool) -> (TrackJob, (usize, usize)) {
    let size = (scene.w, scene.h);
    let track = region(poses[0].c, r, size, sim);
    let from = track.point_at(0.0);
    let n = poses.len() as i64;
    let src = Synth { scene: Arc::new(scene), poses, delay: Duration::ZERO };
    (start(Run { start: 0, dir: 1, frames: n, track, from }, Box::new(src), crate::Repaint::default()), size)
}

/// A square moving 2.37, -1.13 pixels a frame (sub-pixel poses) is followed to within half a pixel RMS over 40
/// frames, position only.
#[test]
fn tracks_a_translation_within_half_a_pixel() {
    let poses: Vec<Pose> = (0..40).map(|k| Pose { c: [260.0 + 2.37 * k as f64, 300.0 - 1.13 * k as f64], s: 1.0, deg: 0.0 }).collect();
    let (j, size) = run(Scene::new(960, 540, 90.0), poses.clone(), 70.0, false);
    assert_eq!(wait(&j, 60), Status::Done, "{:?}", j.stopped());
    let keys = j.keys();
    assert_eq!((keys.len(), j.stopped()), (40, None));
    let (rms, ds, dr) = errors(&keys, &poses, size);
    println!("motion tracking, translation: {rms:.3} px RMS");
    assert!(rms < 0.5 && ds < 1e-6 && dr < 1e-6, "rms {rms} px, scale {ds}, rotation {dr}");
}

/// Position, scale and rotation: a square moving, growing 0.6 % and turning 0.35 degrees a frame (to 1.26x and 13.7
/// degrees) is followed to within half a pixel RMS, 1 % of its scale and half a degree.
#[test]
fn tracks_scale_and_rotation() {
    let poses: Vec<Pose> =
        (0..40).map(|k| Pose { c: [300.0 + 1.6 * k as f64, 260.0 + 0.7 * k as f64], s: 1.006f64.powi(k), deg: 0.35 * k as f64 }).collect();
    let (j, size) = run(Scene::new(960, 540, 100.0), poses.clone(), 70.0, true);
    assert_eq!(wait(&j, 60), Status::Done, "{:?}", j.stopped());
    let keys = j.keys();
    assert_eq!(keys.len(), 40, "{:?}", j.stopped());
    let (rms, ds, dr) = errors(&keys, &poses, size);
    println!("motion tracking, similarity: {rms:.3} px RMS, scale within {:.3} %, rotation within {dr:.3} deg", ds * 100.0);
    assert!(rms < 0.5 && ds < 0.01 && dr < 0.5, "rms {rms} px, scale {ds}, rotation {dr} deg");
}

/// A target leaving the picture in part: its corners off the edge are lost, new ones are found on what is left, and
/// the track stays within a pixel.
#[test]
fn finds_corners_again_when_the_target_leaves_in_part() {
    let scene = Scene::new(480, 270, 50.0);
    let poses: Vec<Pose> = (0..41).map(|k| Pose { c: [330.0 + 3.75 * k as f64, 135.0 + 0.4 * k as f64], s: 1.0, deg: 0.0 }).collect();
    let size = (scene.w as f64, scene.h as f64);
    let track = region(poses[0].c, 45.0, (scene.w, scene.h), false);
    let outline = track.outline(size);
    let mut t = Tracker::new(&Frame::Gray(Arc::new(scene.render(poses[0]))), &outline, false).unwrap();
    let start = t.features();
    let mut se = 0.0;
    for p in &poses[1..] {
        let e = t.step(&Frame::Gray(Arc::new(scene.render(*p)))).expect("still tracked");
        let c = e.apply(poses[0].c);
        se += (c[0] - p.c[0]).powi(2) + (c[1] - p.c[1]).powi(2);
    }
    let rms = (se / 40.0).sqrt();
    // At the end half the square is out of the picture (its centre on the edge).
    assert!(t.redetections() > 0 && rms < 1.0, "{} re-detections, {rms} px ({start} corners at the start, {} now)", t.redetections(), t.features());
}

/// A region on a flat part of the picture has nothing to follow: the run fails and says why.
#[test]
fn a_flat_region_cannot_be_tracked() {
    let scene =
        Scene { w: 200, h: 200, half: 20.0, bg: Gray { w: 200, h: 200, px: vec![128.0; 40_000] }, tex: Field::new(40.0, 40.0, 5.0, 128.0, 128.0, 3) };
    let poses = vec![Pose { c: [100.0, 100.0], s: 1.0, deg: 0.0 }; 3];
    let (j, _) = run(scene, poses, 30.0, false);
    match wait(&j, 10) {
        Status::Failed(e) => assert!(e.contains("too little detail"), "{e}"),
        s => panic!("{s:?}"),
    }
}

/// Cancel stops the worker between frames: the keys made so far stay, no more come.
#[test]
fn cancel_stops_the_worker() {
    let scene = Scene::new(240, 160, 40.0);
    let poses: Vec<Pose> = (0..500).map(|k| Pose { c: [120.0 + (k % 20) as f64, 80.0], s: 1.0, deg: 0.0 }).collect();
    let size = (scene.w, scene.h);
    let track = region(poses[0].c, 30.0, size, false);
    let from = track.point_at(0.0);
    let src = Synth { scene: Arc::new(scene), poses, delay: Duration::from_millis(10) };
    let j = start(Run { start: 0, dir: 1, frames: 500, track, from }, Box::new(src), crate::Repaint::default());
    let until = Instant::now() + Duration::from_secs(20);
    while j.keys().len() < 3 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    j.job.cancel();
    assert_eq!(wait(&j, 5), Status::Cancelled);
    let n = j.keys().len();
    std::thread::sleep(Duration::from_millis(50));
    assert!((3..100).contains(&n) && j.keys().len() == n, "{n}");
}

/// Backward from the last frame: the same track, read the other way.
#[test]
fn tracks_backward() {
    let poses: Vec<Pose> = (0..20).map(|k| Pose { c: [200.0 + 2.2 * k as f64, 150.0 + 0.9 * k as f64], s: 1.0, deg: 0.0 }).collect();
    let scene = Scene::new(480, 320, 70.0);
    let size = (scene.w, scene.h);
    let track = region(poses[19].c, 50.0, size, false);
    let from = track.point_at(0.0);
    let src = Synth { scene: Arc::new(scene), poses: poses.clone(), delay: Duration::ZERO };
    let j = start(Run { start: 19, dir: -1, frames: 100, track, from }, Box::new(src), crate::Repaint::default());
    assert_eq!(wait(&j, 30), Status::Done);
    let keys = j.keys();
    assert_eq!((keys.len(), keys[0].0, keys[19].0), (20, 19, 0));
    let se: f64 = keys
        .iter()
        .map(|(k, tp)| (tp.x as f64 * 480.0 - poses[*k as usize].c[0]).powi(2) + (tp.y as f64 * 320.0 - poses[*k as usize].c[1]).powi(2))
        .sum();
    assert!((se / 20.0).sqrt() < 0.5, "{}", (se / 20.0).sqrt());
}

/// Speed: a 1080p sequence (the tracker's own time, frames made beforehand), position only. The goal is 30 frames
/// a second or more; under the whole suite's load the floor here is lower.
#[test]
fn tracks_1080p_fast() {
    let scene = Scene::new(1920, 1080, 150.0);
    let poses: Vec<Pose> = (0..31).map(|k| Pose { c: [700.0 + 3.7 * k as f64, 500.0 + 1.9 * k as f64], s: 1.0, deg: 0.0 }).collect();
    let frames: Vec<Frame> = poses.iter().map(|p| Frame::Gray(Arc::new(scene.render(*p)))).collect();
    let track = region(poses[0].c, 110.0, (1920, 1080), false);
    let outline = track.outline((1920.0, 1080.0));
    let t0 = Instant::now();
    let mut t = Tracker::new(&frames[0], &outline, false).unwrap();
    for f in &frames[1..] {
        t.step(f).unwrap();
    }
    let fps = 30.0 / t0.elapsed().as_secs_f64();
    println!("motion tracking, 1080p, position only: {fps:.0} frames/s ({} corners)", t.features());
    assert!(fps >= 20.0, "{fps:.1} frames/s");
}

/// The core's pixel geometry (`edit::place_px`, `motion_px`, `picture_size`) is the plan's.
#[test]
fn core_geometry_is_the_plans() {
    let (src, frame) = ((1280.0, 720.0), (1920.0, 1080.0));
    for keep in [true, false] {
        for pc in [crate::project::PanCrop::default(), crate::project::PanCrop { cx: 0.3, cy: 0.6, w: -0.5, h: 0.7, rot: 17.0 }] {
            let (a, b) = (crate::plan::place(pc, src, frame, keep), edit::place_px(pc, src, frame, keep));
            for (u, v) in [(0.0, 0.0), (0.25, 0.9), (1.0, 0.5)] {
                let (x, y) = a.apply(u, v);
                let q = b.apply([u * src.0, v * src.1]);
                assert!((x * frame.0 - q[0]).abs() < 1e-6 && (y * frame.1 - q[1]).abs() < 1e-6, "{pc:?} {keep}");
            }
        }
    }
    let m = crate::project::Motion { x: 0.1, y: -0.2, w: 0.5, h: 0.4, rot: 30.0, ..Default::default() };
    let (a, b) = (crate::plan::motion(m, frame), edit::motion_px(m, frame));
    let (x, y) = a.apply(0.2, 0.7);
    let q = b.apply([0.2 * frame.0, 0.7 * frame.1]);
    assert!((x * frame.0 - q[0]).abs() < 1e-6 && (y * frame.1 - q[1]).abs() < 1e-6);
    let mut p = Project::new("g");
    (p.settings.par, p.settings.adjust_media) = (1.2121, true);
    let item = MediaItem { id: "m".into(), media_type: MediaType::Video, width: Some(720), height: Some(480), duration: 1.0, ..Default::default() };
    let r = crate::plan::source_ref(&item, &p.settings).unwrap();
    assert_eq!(edit::picture_size(&p, &item), (r.w as f64, r.h as f64));
}

/// End to end without FFmpeg: a generated title moving across the frame (its Location X keyed) is tracked through
/// the engine's own frames of the event (`EventFrames`), the run goes into the event as its track, and Apply writes
/// it onto another track's Track Motion: the frame plan the preview and the render both compose from moves that
/// track's picture with the title.
#[test]
fn a_generated_title_is_tracked_and_applied() {
    let mut p = Project::new("t");
    (p.settings.width, p.settings.height, p.settings.frame_rate) = (640, 360, 30.0);
    while p.timeline.video_tracks.len() < 2 {
        p.timeline.add_video_track();
    }
    let info = crate::plugins::find("milan.gen.text").unwrap();
    let mut fx = crate::plugins::new_fx(info, None);
    fx.text.insert("text".into(), "MILAN".into());
    let key = |t: f64, v: f32| Keyframe { t, v, curve: Curve::Linear };
    fx.params.insert("x".into(), Keyframes { keys: vec![key(0.0, 0.4), key(1.0, 0.55)] });
    fx.params.insert("size".into(), Keyframes { keys: vec![key(0.0, 0.2)] });
    let title = MediaItem {
        id: "title".into(),
        name: "Title".into(),
        duration: 1.0,
        media_type: MediaType::Video,
        generator: Some(fx),
        width: Some(640),
        height: Some(360),
        ..Default::default()
    };
    let solid = crate::plugins::new_fx(crate::plugins::find("milan.gen.solid").unwrap(), None);
    let pip = MediaItem {
        id: "pip".into(),
        name: "Solid".into(),
        duration: 1.0,
        media_type: MediaType::Video,
        generator: Some(solid),
        width: Some(640),
        height: Some(360),
        ..Default::default()
    };
    p.media_pool.extend([title.clone(), pip.clone()]);
    let c = Clip::from_media(&title, 0.0);
    let id = c.id.clone();
    p.timeline.video_tracks[0].clips.push(c);
    p.timeline.video_tracks[1].clips.push(Clip::from_media(&pip, 0.0));
    assert!(edit::set_motion_region(&mut p, &id, TrackShape::Rectangle, [(256.0 - 60.0) / 640.0, 0.3, (256.0 + 60.0) / 640.0, 0.7], 0.0));
    let src = EventFrames::open(&p, &id).unwrap();
    assert_eq!((src.size(), src.frames()), ((640, 360), 30));
    let track = p.clip(&id).unwrap().motion_track.clone().unwrap();
    let from = track.point_at(0.0);
    let j = start(Run { start: 0, dir: 1, frames: 29, track, from }, Box::new(src), crate::Repaint::default());
    assert_eq!(wait(&j, 60), Status::Done, "{:?}", j.stopped());
    let keys = j.keys();
    assert_eq!(keys.len(), 30, "{:?}", j.stopped());
    let c = p.clip(&id).unwrap().clone();
    let worst = keys.iter().map(|(k, tp)| (tp.x as f64 * 640.0 - (256.0 + 96.0 * *k as f64 / 30.0)).abs()).fold(0.0, f64::max);
    assert!(worst < 0.75, "{worst} px");
    let timed: Vec<_> = keys.iter().map(|(k, tp)| (edit::frame_local(&c, *k, 30.0), *tp)).collect();
    assert!(edit::merge_motion_keys(&mut p, &id, &timed));
    let target = TrackTarget::TrackMotion(p.timeline.video_tracks[1].id.clone());
    assert!(edit::apply_motion_track(&mut p, &id, &target, 0.0));
    let plan = crate::plan::compile(&p);
    for n in [0i64, 12, 29] {
        let fp = crate::plan::frame_plan_alone(&plan, n, 0.0);
        // Bottom first: the solid's track, then the title's.
        let (x, y) = fp.layers[0].motion.apply(0.5, 0.5);
        let want = 0.5 + keys[n as usize].1.x as f64 - keys[0].1.x as f64;
        assert!((x - want).abs() < 1e-5 && (y - 0.5).abs() < 1e-3, "frame {n}: {x}, {y} (want {want})");
    }
}

/// End to end (needs FFmpeg): a 1080p H.264 clip of a texture moving 4, 2 pixels a frame over a flat background
/// (even steps: ffmpeg's overlay places a 4:2:0 picture on even pixels), tracked through the decoders: within half a
/// pixel RMS; the speed (decoding included) is printed.
/// `cargo test --release -p milan-engine -- --ignored --test-threads=1 tracks_an_encoded_clip`
#[test]
#[ignore]
fn tracks_an_encoded_clip() {
    let dir = std::env::temp_dir().join("milan-agent").join("track").join(format!("clip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tex = Field::new(300.0, 300.0, 5.0, 20.0, 235.0, 11);
    let img = crate::Rgba8Image {
        size: [300, 300],
        pixels: (0..90_000).map(|i| crate::Rgba8::from_gray(tex.at((i % 300) as f64, (i / 300) as f64) as u8)).collect(),
    };
    let png = dir.join("tex.png");
    crate::rgba::save_png(&png, &img).unwrap();
    let clip = dir.join("moving.mp4");
    let ok = crate::proc::ffmpeg()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x506070:s=1920x1080:r=30:d=4", "-loop", "1", "-i"])
        .arg(&png)
        .args([
            "-filter_complex",
            "[0][1]overlay=x='600+4*n':y='400+2*n':shortest=1,format=yuv420p",
            "-c:v",
            "libx264",
            "-crf",
            "12",
            "-preset",
            "veryfast",
        ])
        .arg(&clip)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let m = crate::media::probe_media(&clip).unwrap();
    let mut p = Project::new("e");
    (p.settings.width, p.settings.height, p.settings.frame_rate) = (1920, 1080, 30.0);
    p.media_pool.push(m.clone());
    let c = Clip::from_media(&m, 0.0);
    let id = c.id.clone();
    p.timeline.video_tracks[0].clips.push(c);
    let c0 = [750.0f64, 550.0];
    let r = [(c0[0] - 100.0) / 1920.0, (c0[1] - 100.0) / 1080.0, (c0[0] + 100.0) / 1920.0, (c0[1] + 100.0) / 1080.0].map(|v| v as f32);
    assert!(edit::set_motion_region(&mut p, &id, TrackShape::Rectangle, r, 0.0));
    let src = EventFrames::open(&p, &id).unwrap();
    let n = src.frames();
    let track = p.clip(&id).unwrap().motion_track.clone().unwrap();
    let from = track.point_at(0.0);
    let t0 = Instant::now();
    let j = start(Run { start: 0, dir: 1, frames: n, track, from }, Box::new(src), crate::Repaint::default());
    assert_eq!(wait(&j, 300), Status::Done, "{:?}", j.stopped());
    let secs = t0.elapsed().as_secs_f64();
    let keys = j.keys();
    assert_eq!(keys.len() as i64, n);
    let se: f64 = keys
        .iter()
        .map(|(k, tp)| (tp.x as f64 * 1920.0 - c0[0] - 4.0 * *k as f64).powi(2) + (tp.y as f64 * 1080.0 - c0[1] - 2.0 * *k as f64).powi(2))
        .sum();
    let rms = (se / n as f64).sqrt();
    println!("motion tracking through the decoders, 1080p H.264: {n} frames in {secs:.2} s = {:.0} frames/s, {rms:.3} px RMS", n as f64 / secs);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(rms < 0.5, "{rms} px");
}
