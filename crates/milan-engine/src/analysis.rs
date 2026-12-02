//! 14.14: background analysis of the media in the pool, on one worker thread that never blocks the UI.
//!
//! - **Loudness:** every audio stream of every file in the pool is decoded once by FFmpeg (at 48 kHz, its own channels;
//!   3-5 channels as 5.1 and 7 or more as 7.1, so BS.1770's channel weights apply) and run through the Loudness
//!   Meters' meter (`loudness::Meter`): integrated loudness, loudness range, true peak and sample peak, stored in
//!   `MediaItem::loudness`. It starts by itself after import (Preferences › Audio can turn it off) and stops with the
//!   status bar's Cancel; results are remembered by file, so an undo that takes them away does not measure again.
//! - **Scene detection** (VEGAS 23's Detect Scenes): on request only, FFmpeg's `scdet` filter over a small copy of the
//!   picture; the scene changes are stored in `MediaItem::scenes` and the app does what the command asked with them
//!   (split events, make subclips, add events) as one undo step.
//! - **Tempo** (R57: VEGAS 23's Tempo Detection and Beat Detection): on request only, `tempo::detect_file`; the app
//!   keeps the tempo and beats with the media (`MediaItem::tempo`) as one undo step.
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;
use crate::project::{Loudness, MediaItem, Project};

/// Samples per second the analysis decodes at (the meters' and the mixer's rate).
const RATE: u32 = 48_000;

/// The stretch of its file an item is: a subclip's (start, length), else the whole file.
pub fn span_of(m: &MediaItem) -> Option<(f64, f64)> {
    m.subclip.as_ref().map(|s| (s.start, m.duration))
}

/// Has sound the analysis can read: a file (not generated, nested or a still sequence) with audio, online.
pub fn wants_loudness(m: &MediaItem) -> bool {
    m.sample_rate.is_some() && m.generator.is_none() && !m.nested && m.sequence.is_none() && !m.offline() && !m.path.as_os_str().is_empty()
}

/// Has a picture Detect Scenes can read: a video file (not generated, nested or a still sequence), online.
pub fn wants_scenes(m: &MediaItem) -> bool {
    use crate::project::MediaType;
    m.media_type == MediaType::Video && m.generator.is_none() && !m.nested && m.sequence.is_none() && !m.offline() && !m.path.as_os_str().is_empty()
}

/// Channels the meter is fed for a stream of `ch` channels: mono and stereo as they are, 3-6 as 5.1, more as 7.1
/// (FFmpeg's `-ac` puts each channel where its layout says, so the surround weights fall on the surround channels).
pub fn meter_channels(ch: usize) -> usize {
    match ch {
        0..=2 => ch.max(1),
        3..=6 => 6,
        _ => 8,
    }
}

/// The FFmpeg arguments that decode audio stream `stream` of `path` (or its `span`) as `ch` channels of f32 at 48 kHz.
fn decode_args(path: &Path, stream: u32, span: Option<(f64, f64)>, ch: usize) -> Vec<String> {
    let mut a: Vec<String> = ["-v", "error"].map(String::from).to_vec();
    if let Some((start, len)) = span {
        a.extend(["-ss".into(), format!("{start:.6}"), "-t".into(), format!("{len:.6}")]);
    }
    a.extend(["-i".into(), path.to_string_lossy().into_owned(), "-vn".into(), "-map".into(), format!("0:a:{stream}")]);
    a.extend(["-ac".into(), ch.to_string(), "-ar".into(), RATE.to_string(), "-f".into(), "f32le".into(), "-".into()]);
    a
}

/// Kill `child` (cancelled) and reap it.
fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Measure audio stream `stream` of `path` (a subclip's `span` of it). `cancel` stops it at the next block.
pub fn measure(path: &Path, stream: u32, span: Option<(f64, f64)>, cancel: &AtomicBool) -> Result<Loudness, String> {
    let ch = meter_channels(crate::mix::channels(path, stream).unwrap_or(2));
    let mut cmd = crate::proc::ffmpeg();
    cmd.args(decode_args(path, stream, span, ch)).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = crate::proc::spawn(&mut cmd).map_err(|e| crate::proc::tool_error(&e, "ffmpeg"))?;
    crate::proc::below_normal(&child);
    let mut err = child.stderr.take().expect("piped stderr");
    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let mut out = child.stdout.take().expect("piped stdout");
    let mut meter = crate::loudness::Meter::with_channels(RATE, false, ch);
    let (mut peak, mut frames) = (0.0f32, 0usize);
    // About 85 ms of audio per read: a Cancel is heard at once.
    let mut bytes = vec![0u8; 4096 * ch * 4];
    let mut have = 0usize;
    loop {
        if cancel.load(Relaxed) {
            stop(&mut child);
            return Err("cancelled".into());
        }
        let n = match out.read(&mut bytes[have..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        have += n;
        let whole = have - have % (ch * 4);
        let pcm: Vec<f32> = bytes[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        peak = pcm.iter().filter(|v| v.is_finite()).fold(peak, |m, v| m.max(v.abs()));
        meter.feed(&pcm);
        frames += pcm.len() / ch;
        bytes.copy_within(whole..have, 0);
        have -= whole;
    }
    drop(out);
    let ok = child.wait().is_ok_and(|s| s.success());
    let errors = errors.join().unwrap_or_default();
    if !ok || frames == 0 {
        let why = errors.lines().find(|l| !l.trim().is_empty()).unwrap_or("no audio was decoded").trim().to_string();
        return Err(format!("the audio could not be read: {why}"));
    }
    let r = meter.readings();
    let db = |x: f64| x.is_finite().then_some(x);
    Ok(Loudness {
        integrated: db(r.integrated),
        range: if r.range.is_finite() { r.range } else { 0.0 },
        true_peak: db(r.true_peak_all),
        peak: db(20.0 * (peak as f64).log10()),
    })
}

/// The scene changes of `path`'s first video stream (or of its `span`), in seconds from the file's start: FFmpeg's
/// `scdet` at `threshold` (percent: lower finds more) over a 320-pixel-wide copy of the picture. `done` follows the
/// decode in thousandths; `cancel` stops it.
pub fn detect_scenes(
    path: &Path,
    span: Option<(f64, f64)>,
    length: f64,
    threshold: f32,
    cancel: &AtomicBool,
    done: &AtomicU32,
) -> Result<Vec<f64>, String> {
    let mut a: Vec<String> = ["-hide_banner", "-nostats", "-v", "info"].map(String::from).to_vec();
    let start = span.map_or(0.0, |s| s.0);
    if let Some((s, len)) = span {
        a.extend(["-ss".into(), format!("{s:.6}"), "-t".into(), format!("{len:.6}")]);
    }
    a.extend(["-i".into(), path.to_string_lossy().into_owned(), "-map".into(), "0:v:0".into(), "-an".into(), "-sn".into(), "-dn".into()]);
    let t = threshold.clamp(0.1, 100.0);
    a.extend([
        "-vf".into(),
        format!("scale=320:-2,scdet=threshold={t:.2}"),
        "-progress".into(),
        "pipe:1".into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]);
    let mut cmd = crate::proc::ffmpeg();
    cmd.args(a).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = crate::proc::spawn(&mut cmd).map_err(|e| crate::proc::tool_error(&e, "ffmpeg"))?;
    crate::proc::below_normal(&child);
    let err = child.stderr.take().expect("piped stderr");
    // stderr: `[Parsed_scdet_1 @ ...] lavfi.scd.score: 21.518, lavfi.scd.time: 2`, and FFmpeg's errors.
    let lines = std::thread::spawn(move || {
        let (mut cuts, mut errors) = (Vec::new(), Vec::new());
        for l in BufReader::new(err).lines().map_while(Result::ok) {
            if let Some(t) = l.split("lavfi.scd.time:").nth(1).and_then(|s| s.trim().parse::<f64>().ok()) {
                cuts.push(t);
            } else if l.contains("rror") || l.contains("Invalid") || l.contains("No such") {
                errors.push(l);
            }
        }
        (cuts, errors)
    });
    let out = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::channel::<f64>();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(us) = l.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()) {
                let _ = tx.send(us / 1e6);
            }
        }
    });
    loop {
        if cancel.load(Relaxed) {
            stop(&mut child);
            return Err("cancelled".into());
        }
        while let Ok(t) = rx.try_recv() {
            done.store(((t / length.max(1e-3)).clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
        }
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(30)),
        }
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    let (cuts, errors) = lines.join().unwrap_or_default();
    if !ok {
        return Err(format!("the video could not be read: {}", errors.first().map_or("FFmpeg failed", |s| s.trim())));
    }
    done.store(1000, Relaxed);
    let mut cuts: Vec<f64> = cuts.into_iter().filter(|t| *t > 1e-6).map(|t| t + start).collect();
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    Ok(cuts)
}

// ---- the worker ----

/// What the app does with the scene changes once every file of a request is analysed (one undo step).
#[derive(Clone, Debug, PartialEq)]
pub enum Follow {
    /// Detect Scenes...: keep them as media markers.
    Markers,
    /// Event › Detect Scenes and Split: split these events at the scene changes.
    Split(Vec<String>),
    /// Detect Scenes and Create Subclips.
    Subclips,
    /// Detect Scenes and Add to Timeline (at the end of the timeline, or with Some at this time: "from Cursor").
    AddToTimeline(Option<f64>),
}

/// One file of a Detect Scenes request.
#[derive(Clone, Debug)]
pub struct SceneSource {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub span: Option<(f64, f64)>,
    pub length: f64,
}

/// A finished Detect Scenes request: each file's scene changes (or why not), the threshold and what to do.
#[derive(Debug)]
pub struct ScenesDone {
    pub threshold: f32,
    pub follow: Follow,
    pub results: Vec<(String, PathBuf, Result<Vec<f64>, String>)>,
    pub cancelled: bool,
}

/// R57: a finished Tempo / Beat Detection of media `id` (file `path`): the tempo and beats (file seconds), or why not.
/// `markers`: Beat Detection, whose beats show as media markers.
#[derive(Debug)]
pub struct TempoDone {
    pub id: String,
    pub path: PathBuf,
    pub markers: bool,
    pub r: Result<(f64, Vec<f64>), String>,
}

enum Job {
    Loudness { id: String, name: String, path: PathBuf, streams: u32, span: Option<(f64, f64)> },
    Scenes { threshold: f32, follow: Follow, sources: Vec<SceneSource> },
    Tempo { id: String, name: String, path: PathBuf, span: Option<(f64, f64)>, markers: bool },
}

enum Done {
    Loudness { id: String, path: PathBuf, r: Result<Vec<Loudness>, String> },
    Scenes(ScenesDone),
    Tempo(TempoDone),
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// What runs now ("Measuring loudness: a.wav"), for the status bar.
    running: Option<String>,
    quit: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    /// The running job's Cancel, and its progress in thousandths (scene detection).
    cancel: AtomicBool,
    done: AtomicU32,
}

/// A file as the loudness cache knows it: path, size, modified time and the subclip stretch.
type FileKey = (PathBuf, u64, Option<SystemTime>, Option<(u64, u64)>);

fn file_key(path: &Path, span: Option<(f64, f64)>) -> FileKey {
    let md = std::fs::metadata(path).ok();
    (path.to_path_buf(), md.as_ref().map_or(0, |m| m.len()), md.and_then(|m| m.modified().ok()), span.map(|(a, b)| (a.to_bits(), b.to_bits())))
}

/// The analysis worker and what the UI thread knows of it.
pub struct Analyzer {
    shared: Arc<Shared>,
    rx: Receiver<Done>,
    tx: Sender<Done>,
    /// Pool items being measured (or queued), by id.
    pending: HashSet<String>,
    /// Items not measured again this session: cancelled, or unreadable.
    skip: HashSet<String>,
    /// Loudness already measured, by file: an undo (or a re-import) gets it back without decoding.
    cache: HashMap<FileKey, Vec<Loudness>>,
    /// Loudness measurements finished since the queue was last empty, for "2 of 5".
    finished: usize,
    /// A Detect Scenes request is queued or running.
    scenes: usize,
    /// R57: Tempo Detection requests queued or running, and those done that the app has not taken.
    tempo: usize,
    tempos: Vec<TempoDone>,
    /// Bumped whenever results reach the project (Project Media's search and columns re-evaluate).
    generation: u64,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let shared = Arc::new(Shared { queue: Mutex::default(), wake: Condvar::new(), cancel: AtomicBool::new(false), done: AtomicU32::new(0) });
        let (tx, rx) = mpsc::channel();
        Self {
            shared,
            rx,
            tx,
            pending: HashSet::new(),
            skip: HashSet::new(),
            cache: HashMap::new(),
            finished: 0,
            scenes: 0,
            tempo: 0,
            tempos: Vec::new(),
            generation: 0,
        }
    }

    fn push(&mut self, ctx: &crate::Repaint, job: Job, front: bool) {
        {
            let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            if front { q.jobs.push_front(job) } else { q.jobs.push_back(job) }
        }
        self.shared.wake.notify_one();
        self.ensure_thread(ctx);
    }

    /// The worker starts with the first job (tests and the harness that never analyse start none).
    fn ensure_thread(&mut self, ctx: &crate::Repaint) {
        // The thread holds the other reference.
        if Arc::strong_count(&self.shared) > 1 {
            return;
        }
        let (shared, tx, ctx) = (self.shared.clone(), self.tx.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("milan-analysis".into()).spawn(move || work(&shared, &tx, &ctx));
    }

    /// Once per UI frame: put finished loudness measurements into the pool, start measuring the items that need it
    /// (when `auto`), and return the finished Detect Scenes requests for the app to apply. True in the first value
    /// when the pool changed.
    pub fn tick(&mut self, ctx: &crate::Repaint, project: &mut Project, auto: bool) -> (bool, Vec<ScenesDone>) {
        let mut changed = false;
        let mut scenes = Vec::new();
        while let Ok(d) = self.rx.try_recv() {
            match d {
                Done::Loudness { id, path, r } => {
                    self.pending.remove(&id);
                    self.finished += 1;
                    match r {
                        Ok(v) => {
                            if let Some(m) = project.media_pool.iter_mut().find(|m| m.id == id && m.path == path) {
                                self.cache.insert(file_key(&path, span_of(m)), v.clone());
                                m.loudness = v;
                                changed = true;
                            }
                        }
                        // Cancelled: `cancel` already put it on the skip list, and a Measure Loudness or a New/Open
                        // since may have taken it off again.
                        Err(e) if e == "cancelled" => {}
                        Err(e) => {
                            log::warn!("analysis: loudness of {}: {e}", path.display());
                            self.skip.insert(id);
                        }
                    }
                }
                Done::Scenes(s) => {
                    self.scenes = self.scenes.saturating_sub(1);
                    scenes.push(s);
                }
                Done::Tempo(t) => {
                    self.tempo = self.tempo.saturating_sub(1);
                    self.tempos.push(t);
                }
            }
        }
        if auto {
            let mut queued = Vec::new();
            for m in project.media_pool.iter_mut().filter(|m| m.loudness.is_empty() && wants_loudness(m)) {
                if self.pending.contains(&m.id) || self.skip.contains(&m.id) {
                    continue;
                }
                if let Some(v) = self.cache.get(&file_key(&m.path, span_of(m))) {
                    m.loudness = v.clone();
                    changed = true;
                    continue;
                }
                self.pending.insert(m.id.clone());
                queued.push(Job::Loudness {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    path: m.path.clone(),
                    streams: m.audio_streams.max(1),
                    span: span_of(m),
                });
            }
            for j in queued {
                self.push(ctx, j, false);
            }
        }
        if self.pending.is_empty() {
            self.finished = 0;
        }
        if changed {
            self.generation += 1;
        }
        (changed, scenes)
    }

    /// Detect Scenes on `sources` at `threshold`, ahead of any loudness measurement waiting.
    pub fn detect(&mut self, ctx: &crate::Repaint, sources: Vec<SceneSource>, threshold: f32, follow: Follow) {
        self.scenes += 1;
        self.push(ctx, Job::Scenes { threshold, follow, sources }, true);
    }

    /// R57: Tempo Detection (`markers` false) or Beat Detection of media `m`, ahead of any loudness measurement waiting.
    /// None of a file without sound the analysis can read.
    pub fn detect_tempo(&mut self, ctx: &crate::Repaint, m: &MediaItem, markers: bool) -> bool {
        if !wants_loudness(m) {
            return false;
        }
        self.tempo += 1;
        let job = Job::Tempo { id: m.id.clone(), name: m.name.clone(), path: m.path.clone(), span: span_of(m), markers };
        self.push(ctx, job, true);
        true
    }

    /// R57: the Tempo and Beat Detections finished since the last call.
    pub fn take_tempos(&mut self) -> Vec<TempoDone> {
        std::mem::take(&mut self.tempos)
    }

    /// Measure these items (id, file) again, even if they were cancelled or failed before, and not from the cache
    /// (Project Media › Measure Loudness).
    pub fn retry(&mut self, items: &[(String, PathBuf)]) {
        for (id, path) in items {
            self.skip.remove(id);
            self.cache.retain(|k, _| k.0 != *path);
        }
    }

    /// The status bar's Cancel: the running job stops and those waiting are dropped; the items they were for are not
    /// measured again by themselves this session.
    pub fn cancel(&mut self) {
        let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        for j in q.jobs.drain(..) {
            match j {
                Job::Loudness { id, .. } => {
                    self.pending.remove(&id);
                    self.skip.insert(id);
                }
                Job::Scenes { threshold, follow, sources } => {
                    // Counted off when `tick` takes this result, as every request is.
                    let results = sources.into_iter().map(|s| (s.id, s.path, Err("cancelled".to_string()))).collect();
                    let _ = self.tx.send(Done::Scenes(ScenesDone { threshold, follow, results, cancelled: true }));
                }
                Job::Tempo { id, path, markers, .. } => {
                    let _ = self.tx.send(Done::Tempo(TempoDone { id, path, markers, r: Err("cancelled".into()) }));
                }
            }
        }
        if q.running.is_some() {
            self.shared.cancel.store(true, Relaxed);
        }
        // The one running reports back cancelled; it is skipped then.
        self.skip.extend(self.pending.iter().cloned());
    }

    /// "Measuring loudness 2 of 5: a.wav" or "Detecting scenes: b.mp4 43%" while the worker runs.
    pub fn status(&self) -> Option<String> {
        let q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        let running = q.running.clone()?;
        if running.starts_with("Detecting tempo") {
            return Some(running);
        }
        if running.starts_with("Detecting") {
            return Some(format!("{running} {}%", self.shared.done.load(Relaxed) / 10));
        }
        let n = self.finished + 1;
        Some(format!("Measuring loudness {n} of {}: {running}", (self.finished + self.pending.len()).max(n)))
    }

    /// Something is queued or running.
    pub fn busy(&self) -> bool {
        !self.pending.is_empty() || self.scenes > 0 || self.tempo > 0
    }

    /// Being measured or waiting to be.
    pub fn measuring(&self, id: &str) -> bool {
        self.pending.contains(id)
    }

    /// Bumped each time results reach the pool.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// New/Open: what was queued for the old project is dropped (the cache stays: it is by file).
    pub fn reset(&mut self) {
        self.cancel();
        self.pending.clear();
        self.skip.clear();
        self.finished = 0;
    }
}

impl Drop for Analyzer {
    fn drop(&mut self) {
        let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.quit = true;
        q.jobs.clear();
        self.shared.cancel.store(true, Relaxed);
        drop(q);
        self.shared.wake.notify_all();
    }
}

fn work(shared: &Shared, tx: &Sender<Done>, ctx: &crate::Repaint) {
    crate::proc::below_normal_thread();
    loop {
        let job = {
            let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if q.quit {
                    return;
                }
                if let Some(j) = q.jobs.pop_front() {
                    q.running = Some(match &j {
                        Job::Loudness { name, .. } => name.clone(),
                        Job::Scenes { sources, .. } => format!("Detecting scenes: {}", sources.first().map_or("", |s| s.name.as_str())),
                        Job::Tempo { name, .. } => format!("Detecting tempo: {name}"),
                    });
                    break j;
                }
                q = shared.wake.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        shared.cancel.store(false, Relaxed);
        shared.done.store(0, Relaxed);
        let done = match job {
            Job::Loudness { id, path, streams, span, .. } => {
                let r = (0..streams.clamp(1, 16)).map(|k| measure(&path, k, span, &shared.cancel)).collect::<Result<Vec<_>, _>>();
                Done::Loudness { id, path, r }
            }
            Job::Scenes { threshold, follow, sources } => {
                let mut results = Vec::new();
                for s in sources {
                    if let Ok(mut q) = shared.queue.lock() {
                        q.running = Some(format!("Detecting scenes: {}", s.name));
                    }
                    shared.done.store(0, Relaxed);
                    let r = if shared.cancel.load(Relaxed) {
                        Err("cancelled".to_string())
                    } else {
                        detect_scenes(&s.path, s.span, s.length, threshold, &shared.cancel, &shared.done)
                    };
                    results.push((s.id, s.path, r));
                }
                let cancelled = shared.cancel.load(Relaxed);
                Done::Scenes(ScenesDone { threshold, follow, results, cancelled })
            }
            Job::Tempo { id, path, span, markers, .. } => {
                let r = crate::tempo::detect_file(&path, 0, span, &shared.cancel);
                Done::Tempo(TempoDone { id, path, markers, r })
            }
        };
        if let Ok(mut q) = shared.queue.lock() {
            q.running = None;
        }
        if tx.send(done).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests;
