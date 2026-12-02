use super::*;
use crate::project::{MediaType, Subclip};

/// A folder of its own under the temp folder.
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("milan-analysis-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Make `name` in `d` with FFmpeg from a lavfi source and these output options.
fn make(d: &Path, name: &str, src: &str, opts: &[&str]) -> PathBuf {
    let p = d.join(name);
    let ok = crate::proc::ffmpeg().args(["-v", "error", "-y", "-f", "lavfi", "-i", src]).args(opts).arg(&p).status().unwrap().success();
    assert!(ok, "{name}: {src}");
    p
}

/// FFmpeg's `ebur128` over `path`: (integrated LUFS, loudness range LU, true peak dBTP). The integrated loudness and
/// the range come from the last frame's metadata (three decimals), the true peak from the summary (one decimal).
fn ebur128(path: &Path) -> (f64, f64, f64) {
    let mut cmd = crate::proc::ffmpeg();
    cmd.args(["-hide_banner", "-nostats", "-i"]).arg(path).args(["-af", "ebur128=peak=true:metadata=1,ametadata=mode=print", "-f", "null", "-"]);
    let out = crate::proc::output(&mut cmd).unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    let last = |key: &str| text.lines().rev().find_map(|l| l.split(key).nth(1)?.trim().parse::<f64>().ok()).unwrap_or(f64::NAN);
    let tp =
        text.lines().skip_while(|l| !l.contains("True peak:")).find_map(|l| l.trim().strip_prefix("Peak:")?.trim().split(' ').next()?.parse().ok());
    (last("lavfi.r128.I="), last("lavfi.r128.LRA="), tp.unwrap_or(f64::NAN))
}

#[test]
fn surround_streams_are_metered_in_their_layouts() {
    assert_eq!([0, 1, 2, 3, 4, 5, 6, 7, 8, 12].map(meter_channels), [1, 1, 2, 6, 6, 6, 6, 8, 8, 8]);
    let a = decode_args(Path::new("a.mov"), 1, Some((2.0, 3.5)), 6).join(" ");
    assert!(a.contains("-ss 2.000000 -t 3.500000 -i a.mov") && a.contains("-map 0:a:1 -ac 6 -ar 48000 -f f32le -"), "{a}");
}

#[test]
fn what_is_measured() {
    let m = MediaItem { id: "a".into(), path: "a.wav".into(), sample_rate: Some(48_000), media_type: MediaType::Audio, ..Default::default() };
    assert!(wants_loudness(&m));
    assert!(!wants_loudness(&MediaItem { sample_rate: None, width: Some(1), ..m.clone() }), "no audio");
    assert!(!wants_loudness(&MediaItem { nested: true, ..m.clone() }));
    assert!(!wants_loudness(&MediaItem { missing: true, ..m.clone() }), "offline");
    let sub = MediaItem { subclip: Some(Subclip { parent: "p".into(), start: 1.5 }), duration: 2.0, ..m };
    assert_eq!(span_of(&sub), Some((1.5, 2.0)));
}

/// 14.14 acceptance: Milan's loudness of generated test signals agrees with FFmpeg's `ebur128` within 0.1 LU
/// (integrated and range) and 0.3 dB (true peak: FFmpeg oversamples with its resampler, BS.1770 with its FIR).
#[test]
#[ignore]
fn loudness_matches_ffmpeg_ebur128() {
    let d = dir("ebur128");
    let f32le = ["-c:a", "pcm_f32le"];
    let cases = [
        ("sine_stereo.wav", "aevalsrc=0.1*sin(2*PI*1000*t)|0.1*sin(2*PI*1000*t):s=48000:d=20"),
        ("sine_mono.wav", "aevalsrc=0.25*sin(2*PI*997*t):s=48000:d=20"),
        ("pink.wav", "anoisesrc=color=pink:seed=7:amplitude=0.3:r=48000:d=20,aformat=channel_layouts=stereo"),
        (
            "steps.wav",
            "aevalsrc=if(lt(mod(t\\,10)\\,5)\\,0.03\\,0.4)*sin(2*PI*440*t)|if(lt(mod(t\\,10)\\,5)\\,0.03\\,0.4)*sin(2*PI*440*t):s=48000:d=40",
        ),
        (
            "surround.wav",
            "aevalsrc=0.2*sin(2*PI*500*t)|0.1*sin(2*PI*700*t)|0.15*sin(2*PI*900*t)|0.5*sin(2*PI*60*t)|0.1*sin(2*PI*1100*t)|0.12*sin(2*PI*1300*t):s=48000:d=20:c=5.1",
        ),
        ("near_full_scale.wav", "aevalsrc=0.97*sin(2*PI*11025*t+0.3)|0.97*sin(2*PI*11025*t+0.3):s=48000:d=10"),
    ];
    let mut report = Vec::new();
    for (name, src) in cases {
        let p = make(&d, name, src, &f32le);
        let ours = measure(&p, 0, None, &AtomicBool::new(false)).unwrap();
        let (i, lra, tp) = ebur128(&p);
        let (oi, otp) = (ours.integrated.unwrap(), ours.true_peak.unwrap());
        report.push(format!(
            "{name}: I {oi:.3} vs {i:.3} ({:+.3} LU), LRA {:.3} vs {lra:.3} ({:+.3} LU), TP {otp:.2} vs {tp:.1} ({:+.2} dB)",
            oi - i,
            ours.range,
            ours.range - lra,
            otp - tp
        ));
        assert!((oi - i).abs() <= 0.1, "{}", report.join("\n"));
        assert!((ours.range - lra).abs() <= 0.1, "{}", report.join("\n"));
        assert!((otp - tp).abs() <= 0.3, "{}", report.join("\n"));
        assert!(ours.peak.unwrap() <= otp + 1e-6, "the sample peak is never above the true peak");
    }
    println!("{}", report.join("\n"));
    std::fs::remove_dir_all(&d).unwrap();
}

/// Every audio stream is measured; a subclip measures its stretch of the file; silence has no loudness.
#[test]
#[ignore]
fn streams_subclips_and_silence() {
    let d = dir("streams");
    let p = d.join("two.mka");
    let ok = crate::proc::ffmpeg()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "aevalsrc=0.1*sin(2*PI*1000*t):s=48000:d=6"])
        .args(["-f", "lavfi", "-i", "aevalsrc=if(lt(t\\,3)\\,0\\,0.4*sin(2*PI*1000*t)):s=48000:d=6"])
        .args(["-map", "0", "-map", "1", "-c:a", "flac"])
        .arg(&p)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let no = AtomicBool::new(false);
    let (a, b) = (measure(&p, 0, None, &no).unwrap(), measure(&p, 1, None, &no).unwrap());
    assert!(b.integrated.unwrap() - a.integrated.unwrap() > 10.0, "{a:?} {b:?}");
    let first = measure(&p, 1, Some((0.0, 2.5)), &no).unwrap();
    assert_eq!((first.integrated, first.true_peak, first.peak), (None, None, None), "silence: {first:?}");
    let late = measure(&p, 1, Some((3.5, 2.0)), &no).unwrap();
    // (The whole stream's blocks across the onset pull its integrated value down a little.)
    assert!((late.integrated.unwrap() - b.integrated.unwrap()).abs() < 0.3 && late.range < 0.1, "{late:?} {b:?}");
    assert!(measure(&d.join("none.wav"), 0, None, &no).is_err());
    std::fs::remove_dir_all(&d).unwrap();
}

/// Cancel stops a measurement at once and the analyser does not start it again by itself.
#[test]
#[ignore]
fn cancel_stops_and_is_remembered() {
    let d = dir("cancel");
    let p = make(&d, "long.flac", "anoisesrc=r=8000:d=900:seed=3", &["-c:a", "flac"]);
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let t = std::time::Instant::now();
    let h = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        c2.store(true, Relaxed);
    });
    let r = measure(&p, 0, None, &cancel);
    h.join().unwrap();
    assert_eq!(r, Err("cancelled".to_string()));
    assert!(t.elapsed().as_secs_f64() < 3.0, "{:?}", t.elapsed());

    let mut project = Project::new("t");
    let mut m = crate::media::probe_media(&p).unwrap();
    m.id = "long".into();
    project.media_pool.push(m);
    let (ctx, mut a) = (crate::Repaint::default(), Analyzer::new());
    a.tick(&ctx, &mut project, true);
    assert!(a.busy() && a.measuring("long"));
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(a.status().is_some_and(|s| s.starts_with("Measuring loudness 1 of 1: long.flac")), "{:?}", a.status());
    a.cancel();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while a.busy() && std::time::Instant::now() < until {
        a.tick(&ctx, &mut project, true);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!a.busy() && project.media_pool[0].loudness.is_empty(), "cancelled, and not queued again");
    drop(a);
    std::fs::remove_dir_all(&d).unwrap();
}

/// After import the analyser measures each item once; an undo that takes the result away gets it back from the cache
/// without decoding again; the result survives a save and load.
#[test]
#[ignore]
fn the_analyser_fills_the_pool_and_remembers() {
    let d = dir("pool");
    let p = make(&d, "tone.wav", "aevalsrc=0.1*sin(2*PI*1000*t)|0.1*sin(2*PI*1000*t):s=48000:d=4", &[]);
    let mut project = Project::new("t");
    let mut m = crate::media::probe_media(&p).unwrap();
    m.id = "tone".into();
    project.media_pool.push(m);
    let before = project.clone();
    let (ctx, mut a) = (crate::Repaint::default(), Analyzer::new());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while project.media_pool[0].loudness.is_empty() && std::time::Instant::now() < until {
        a.tick(&ctx, &mut project, true);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let l = project.media_pool[0].loudness.clone();
    assert_eq!(l.len(), 1);
    assert!((l[0].integrated.unwrap() - -20.0).abs() < 0.2, "{l:?}");
    assert!(!a.busy() && a.generation() == 1);
    // Undo: the snapshot has no loudness; it comes back on the next tick, from the cache.
    project = before;
    let (changed, _) = a.tick(&ctx, &mut project, true);
    assert!(changed && project.media_pool[0].loudness == l && !a.busy());
    // Off in the preferences: nothing is measured.
    project.media_pool[0].loudness.clear();
    let mut fresh = Analyzer::new();
    fresh.tick(&ctx, &mut project, false);
    assert!(!fresh.busy());
    // Saved and loaded.
    project.media_pool[0].loudness = l.clone();
    let json = serde_json::to_string(&project).unwrap();
    let back: Project = serde_json::from_str(&json).unwrap();
    assert_eq!(back.media_pool[0].loudness, l);
    std::fs::remove_dir_all(&d).unwrap();
}

/// 14.14 acceptance: Detect Scenes finds the cuts of a generated clip (at 2.00 s and 3.60 s) to the frame, in file time
/// also for a stretch of it, and a request through the analyser comes back whole; Cancel stops it.
#[test]
#[ignore]
fn scene_detection_finds_the_cuts() {
    let d = dir("scenes");
    let p = d.join("cuts.mp4");
    let ok = crate::proc::ffmpeg()
        .args(["-v", "error", "-y"])
        .args(["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=25:duration=2"])
        .args(["-f", "lavfi", "-i", "color=c=red:size=320x240:rate=25:duration=1.6"])
        .args(["-f", "lavfi", "-i", "smptebars=size=320x240:rate=25:duration=2.4"])
        .args(["-filter_complex", "[0][1][2]concat=n=3:v=1:a=0", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(&p)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let (no, done) = (AtomicBool::new(false), AtomicU32::new(0));
    let cuts = detect_scenes(&p, None, 6.0, 10.0, &no, &done).unwrap();
    assert_eq!(cuts.len(), 2, "{cuts:?}");
    assert!((cuts[0] - 2.0).abs() < 0.02 && (cuts[1] - 3.6).abs() < 0.02, "{cuts:?}");
    assert_eq!(done.load(Relaxed), 1000);
    let part = detect_scenes(&p, Some((1.0, 2.0)), 2.0, 10.0, &no, &done).unwrap();
    assert_eq!(part.len(), 1, "{part:?}");
    assert!((part[0] - 2.0).abs() < 0.02, "file time: {part:?}");
    assert!(detect_scenes(&p, None, 6.0, 100.0, &no, &done).unwrap().is_empty(), "nothing at the top threshold");
    assert!(detect_scenes(&d.join("none.mp4"), None, 1.0, 10.0, &no, &done).is_err());

    let (ctx, mut a) = (crate::Repaint::default(), Analyzer::new());
    let src = SceneSource { id: "v".into(), name: "cuts.mp4".into(), path: p.clone(), span: None, length: 6.0 };
    a.detect(&ctx, vec![src.clone()], 10.0, Follow::Split(vec!["e1".into()]));
    let mut project = Project::new("t");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let done = loop {
        let (_, mut s) = a.tick(&ctx, &mut project, false);
        if let Some(s) = s.pop() {
            break s;
        }
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(!done.cancelled && done.follow == Follow::Split(vec!["e1".into()]) && done.threshold == 10.0);
    assert_eq!(done.results[0].2.as_ref().map(Vec::len), Ok(2));
    // Cancelled while it runs: every file says so.
    a.detect(&ctx, vec![src.clone(), src], 10.0, Follow::Markers);
    std::thread::sleep(std::time::Duration::from_millis(30));
    a.cancel();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let done = loop {
        let (_, mut s) = a.tick(&ctx, &mut project, false);
        if let Some(s) = s.pop() {
            break s;
        }
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(done.cancelled && done.results.iter().all(|r| r.2.is_err()), "{done:?}");
    assert!(!a.busy());
    std::fs::remove_dir_all(&d).unwrap();
}

/// Cancel with one Detect Scenes request running and another waiting: the waiting one is counted off once (when its
/// cancelled result is taken), so the analyser stays busy, and the status bar keeps showing the running one, until
/// that one reports back too.
#[test]
fn cancel_counts_each_scenes_request_once() {
    let (ctx, mut a) = (crate::Repaint::default(), Analyzer::new());
    let src = SceneSource { id: "v".into(), name: "a.mp4".into(), path: "a.mp4".into(), span: None, length: 1.0 };
    {
        // No worker thread: the first request is "running", the second waits.
        let mut q = a.shared.queue.lock().unwrap();
        q.running = Some("Detecting scenes: a.mp4".into());
        q.jobs.push_back(Job::Scenes { threshold: 10.0, follow: Follow::Markers, sources: vec![src] });
    }
    a.scenes = 2;
    a.cancel();
    let mut project = Project::new("t");
    let (_, done) = a.tick(&ctx, &mut project, false);
    assert_eq!(done.len(), 1, "the waiting request, cancelled");
    assert!(a.busy(), "the running request has not reported back yet");
    a.tx.send(Done::Scenes(ScenesDone { threshold: 10.0, follow: Follow::Markers, results: Vec::new(), cancelled: true })).unwrap();
    a.tick(&ctx, &mut project, false);
    assert!(!a.busy());
}

/// The cancelled result of a loudness measurement that comes back after the item was released again (Project Media ›
/// Measure Loudness right after Cancel, or the same project opened again) does not put it back on the skip list.
#[test]
fn a_late_cancelled_measurement_does_not_skip_the_item_again() {
    let (ctx, mut a) = (crate::Repaint::default(), Analyzer::new());
    let mut project = Project::new("t");
    let m = MediaItem {
        id: "x".into(),
        path: "Z:/no such folder/x.wav".into(),
        media_type: MediaType::Audio,
        sample_rate: Some(48_000),
        ..Default::default()
    };
    assert!(wants_loudness(&m));
    project.media_pool.push(m.clone());
    // "x" is being measured (no worker thread: it runs nowhere), then cancelled and asked for again.
    a.pending.insert("x".into());
    a.shared.queue.lock().unwrap().running = Some("x.wav".into());
    a.cancel();
    a.retry(&[("x".into(), m.path.clone())]);
    a.tx.send(Done::Loudness { id: "x".into(), path: m.path.clone(), r: Err("cancelled".into()) }).unwrap();
    // The queue is kept from running anything: the item only has to be queued.
    a.shared.queue.lock().unwrap().quit = true;
    a.tick(&ctx, &mut project, true);
    assert!(a.measuring("x"), "measured again as asked");
    // The same after New/Open of the same project.
    let mut b = Analyzer::new();
    b.pending.insert("x".into());
    b.shared.queue.lock().unwrap().running = Some("x.wav".into());
    b.reset();
    b.tx.send(Done::Loudness { id: "x".into(), path: m.path.clone(), r: Err("cancelled".into()) }).unwrap();
    b.shared.queue.lock().unwrap().quit = true;
    b.tick(&ctx, &mut project, true);
    assert!(b.measuring("x"), "measured in the reopened project");
}
