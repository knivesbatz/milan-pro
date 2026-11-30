//! Chooser tiles of hosted plug-ins (OFX plug-ins and AE-format effects, `ofx`), rendered off the UI thread. The
//! chooser asks for a tile (`poll`) on every frame the tile is on screen; the "milan-thumbs" thread takes the first one
//! still asked for, reads it from disk or renders it through the plug-in host on the sample picture at tile size
//! (`ofx::thumb`: the host's render watchdog applies as for any frame), and wakes the UI. A tile not asked for within
//! a second of the newest one has scrolled away and leaves the queue.
//!
//! Results are kept in memory and, in the folder the app gives (`set_disk`: %LOCALAPPDATA%\MilanPro\thumbs; none in
//! tests or the screenshot harness unless MILAN_APPDATA is set), on disk, under a key of what the picture depends on
//! (`key`): each FX's plug-in id, its version and binary as scanned, the preset's values, the sample picture and a
//! transition's progress. A plug-in that fails or is missing leaves its tiles as the UI thread drew them (the plain
//! sample), quietly: no status bar message, no bypass, one log line; it is tried again after the next plug-in registry
//! change (`ofx::generation`).
use super::{H, W, negative, sample};
use crate::plugins::{self, PluginKind};
use crate::project::Fx;
use crate::{Repaint, Rgba8, Rgba8Image, ofx};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Moves when what a tile shows changes for the same plug-ins and values: older keys (and files) are not used again.
const FORMAT: u32 = 1;
/// A queued tile not asked for within this of the newest one is off screen.
const STALE: Duration = Duration::from_secs(1);
/// Tiles kept in memory (24 KB each) before they are let go.
const KEEP: usize = 2048;
/// The plug-in instance (in the host) the tiles render with.
const INSTANCE: &str = "milan-thumb";

/// A tile to render: chain `chain` of `kind` (a preset is a chain of one) on the sample, a transition at `p`.
#[derive(Clone, Debug)]
pub struct Job {
    pub key: String,
    kind: PluginKind,
    chain: Vec<Fx>,
    p: f32,
}

#[derive(Clone, Debug)]
pub enum State {
    /// Rendered, or read from disk.
    Ready(Arc<Rgba8Image>),
    /// The plug-in failed or is missing: the tile stays as the UI thread drew it.
    Failed,
    /// Queued or rendering.
    Pending,
}

enum Slot {
    Ready(Arc<Rgba8Image>),
    /// At plug-in registry generation n.
    Failed(u64),
}

struct Queued {
    job: Job,
    asked: Instant,
    order: u64,
}

#[derive(Default)]
struct Shared {
    done: HashMap<String, Slot>,
    queue: HashMap<String, Queued>,
    order: u64,
    running: Option<String>,
    started: bool,
    wake: Repaint,
    disk: Option<PathBuf>,
    /// Plug-ins (ids) that failed a tile at registry generation n: their tiles are not tried again until it moves.
    failed: HashMap<String, u64>,
}

static SHARED: LazyLock<(Mutex<Shared>, Condvar)> = LazyLock::new(Default::default);
static RENDERED: AtomicU64 = AtomicU64::new(0);
static FROM_DISK: AtomicU64 = AtomicU64::new(0);

fn shared() -> MutexGuard<'static, Shared> {
    ofx::client::lock(&SHARED.0)
}

/// Where tiles are kept on disk; None: in memory only.
pub fn set_disk(dir: Option<PathBuf>) {
    shared().disk = dir;
}

/// The job for chain `chain` of `kind` at transition progress `p`; None when no enabled FX of it is hosted (the UI
/// thread draws such a tile itself).
pub fn job(kind: PluginKind, chain: &[Fx], p: f32) -> Option<Job> {
    Some(Job { key: key(kind, chain, p)?, kind, chain: chain.to_vec(), p })
}

/// The cache key of a tile (None when no enabled FX of `chain` is hosted): its FX's plug-ins with their versions and
/// binaries (a built-in one with Milan Pro's version), their values, the sample and the progress.
pub fn key(kind: PluginKind, chain: &[Fx], p: f32) -> Option<String> {
    let on = || chain.iter().filter(|f| f.enabled);
    if !on().any(|f| ofx::is_hosted(&f.plugin)) {
        return None;
    }
    let parts: Vec<String> = on()
        .map(|f| {
            let version = if ofx::is_hosted(&f.plugin) {
                ofx::thumb_identity(&f.plugin).unwrap_or_else(|| "missing".into())
            } else {
                concat!("built in ", env!("CARGO_PKG_VERSION")).into()
            };
            part(f, &version)
        })
        .collect();
    Some(key_of(kind, &parts, p, *SAMPLE))
}

/// One FX of a key: plug-in, version and values (the instance's own id left out).
fn part(f: &Fx, version: &str) -> String {
    format!("{}\u{1}{version}\u{1}{}", f.plugin, serde_json::to_string(&(&f.params, &f.text, &f.blob)).unwrap_or_default())
}

fn key_of(kind: PluginKind, parts: &[String], p: f32, sample: u64) -> String {
    let kind = match kind {
        PluginKind::VideoFx => "fx",
        PluginKind::Transition => "tr",
        PluginKind::Generator => "gen",
        PluginKind::AudioFx => "afx",
        PluginKind::Compositor => "comp",
    };
    let mut h = Fnv::default();
    h.write(&FORMAT.to_le_bytes());
    h.write(kind.as_bytes());
    h.write(&p.to_bits().to_le_bytes());
    h.write(&sample.to_le_bytes());
    for s in parts {
        h.write(&(s.len() as u64).to_le_bytes());
        h.write(s.as_bytes());
    }
    format!("{:016x}", h.0)
}

/// FNV-1a, 64 bits: the same key in every build and run (the disk cache outlives them).
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// The sample picture's own key part: a new sample renders every tile again.
static SAMPLE: LazyLock<u64> = LazyLock::new(|| {
    let s = sample();
    let mut h = Fnv::default();
    h.write(&(s.size[0] as u64).to_le_bytes());
    h.write(&(s.size[1] as u64).to_le_bytes());
    h.write(bytemuck::cast_slice(&s.pixels));
    h.0
});

/// `job`'s tile: Ready once rendered (or read from disk), Failed when its plug-in failed or is missing, else Pending
/// and asked for (again): call it on every frame the tile is on screen. `wake` repaints the UI when it is done.
pub fn poll(job: &Job, wake: &Repaint) -> State {
    let generation = ofx::generation();
    let mut s = shared();
    match s.done.get(&job.key) {
        Some(Slot::Ready(img)) => return State::Ready(img.clone()),
        Some(Slot::Failed(g)) if *g == generation => return State::Failed,
        _ => {}
    }
    if job.chain.iter().any(|f| s.failed.get(&f.plugin) == Some(&generation)) {
        return State::Failed;
    }
    s.wake = wake.clone();
    let now = Instant::now();
    if s.running.as_deref() != Some(job.key.as_str()) {
        s.order += 1;
        let order = s.order;
        s.queue.entry(job.key.clone()).and_modify(|q| q.asked = now).or_insert_with(|| Queued { job: job.clone(), asked: now, order });
    }
    if !s.started {
        s.started = true;
        if let Err(e) = std::thread::Builder::new().name("milan-thumbs".into()).spawn(work) {
            log::warn!("thumbs: cannot start the tile thread: {e}");
            s.started = false;
            s.queue.clear();
            return State::Failed;
        }
    }
    drop(s);
    SHARED.1.notify_one();
    State::Pending
}

/// Tiles queued or rendering (the screenshot harness waits for them).
pub fn pending() -> usize {
    let s = shared();
    s.queue.len() + s.running.is_some() as usize
}

/// The "milan-thumbs" thread.
fn work() {
    loop {
        let (job, disk) = {
            let mut s = shared();
            loop {
                if let Some(newest) = s.queue.values().map(|q| q.asked).max() {
                    s.queue.retain(|_, q| newest.duration_since(q.asked) <= STALE);
                    let key = s.queue.iter().min_by_key(|(_, q)| q.order).map(|(k, _)| k.clone()).expect("not empty");
                    let q = s.queue.remove(&key).expect("queued");
                    s.running = Some(key);
                    break (q.job, s.disk.clone());
                }
                s = SHARED.1.wait(s).unwrap_or_else(|p| p.into_inner());
            }
        };
        let generation = ofx::generation();
        let got = match disk.as_deref().and_then(|d| read(d, &job.key)) {
            Some(img) => {
                FROM_DISK.fetch_add(1, Relaxed);
                Ok(img)
            }
            None => render(&job).inspect(|img| {
                RENDERED.fetch_add(1, Relaxed);
                if let Some(d) = &disk {
                    write(d, &job.key, img);
                }
            }),
        };
        let mut s = shared();
        s.running = None;
        if s.done.len() >= KEEP {
            s.done.clear();
        }
        match got {
            Ok(img) => {
                s.done.insert(job.key.clone(), Slot::Ready(Arc::new(img)));
            }
            Err((plugin, why)) => {
                log::info!("thumbs: no tile from {plugin} (its tiles show the sample): {why}");
                s.failed.insert(plugin, generation);
                s.done.insert(job.key.clone(), Slot::Failed(generation));
            }
        }
        let wake = s.wake.clone();
        drop(s);
        wake.request_repaint();
    }
}

/// The tile, or (the plug-in that failed, why).
fn render(job: &Job) -> Result<Rgba8Image, (String, String)> {
    let mut img = sample();
    let eval = |f: &Fx, hosted: bool| {
        let mut e = plugins::eval(f, 0.0).ok_or_else(|| (f.plugin.clone(), "it does not evaluate".to_string()))?;
        if hosted {
            ofx::add_frame_vals(&mut e, INSTANCE, true, 0.0, H as f64, 30.0, 1.0);
        } else {
            crate::mvfx::frame_vals(&mut e, 0.0, 30.0);
        }
        Ok::<_, (String, String)>(e)
    };
    match job.kind {
        PluginKind::VideoFx => {
            for f in job.chain.iter().filter(|f| f.enabled) {
                let hosted = ofx::is_hosted(&f.plugin);
                let e = eval(f, hosted)?;
                if hosted {
                    img = ofx::thumb(PluginKind::VideoFx, &e, &img, None, 0.0).map_err(|w| (f.plugin.clone(), w))?;
                } else {
                    crate::vfx::apply(&mut img, &e, 1);
                }
            }
            Ok(img)
        }
        kind @ (PluginKind::Transition | PluginKind::Generator) => {
            let f = job.chain.first().ok_or_else(|| (String::new(), "no FX".to_string()))?;
            let e = eval(f, true)?;
            let b = (kind == PluginKind::Transition).then(|| negative(&img));
            ofx::thumb(kind, &e, &img, b.as_ref(), job.p).map_err(|w| (f.plugin.clone(), w))
        }
        _ => Err((String::new(), "no tile for this kind".into())),
    }
}

const MAGIC: &[u8; 4] = b"MLT1";

fn file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.thumb"))
}

/// A tile from disk: "MLT1", width and height (u32 LE), premultiplied RGBA. Anything else is a miss.
fn read(dir: &Path, key: &str) -> Option<Rgba8Image> {
    let b = std::fs::read(file(dir, key)).ok()?;
    let (head, px) = b.split_at_checked(12)?;
    let dim = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().expect("4 bytes")) as usize;
    if &head[..4] != MAGIC || [dim(4), dim(8)] != [W, H] || px.len() != W * H * 4 {
        return None;
    }
    let pixels = px.chunks_exact(4).map(|c| Rgba8::from_rgba_premultiplied(c[0], c[1], c[2], c[3])).collect();
    Some(Rgba8Image { size: [W, H], pixels })
}

/// Written beside, then renamed into place: a reader never sees half a tile.
fn write(dir: &Path, key: &str, img: &Rgba8Image) {
    let to = file(dir, key);
    let tmp = dir.join(format!("{key}.thumb.{}.tmp", std::process::id()));
    let mut b = Vec::with_capacity(12 + img.pixels.len() * 4);
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&(img.size[0] as u32).to_le_bytes());
    b.extend_from_slice(&(img.size[1] as u32).to_le_bytes());
    b.extend_from_slice(bytemuck::cast_slice(&img.pixels));
    let r = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&tmp, &b)).and_then(|_| std::fs::rename(&tmp, &to));
    if let Err(e) = r {
        log::debug!("thumbs: cannot keep {}: {e}", to.display());
        let _ = std::fs::remove_file(&tmp);
    }
}

/// (tiles rendered, tiles read from disk) since the start.
#[cfg(test)]
pub(crate) fn stats() -> (u64, u64) {
    (RENDERED.load(Relaxed), FROM_DISK.load(Relaxed))
}

/// Forget every tile kept in memory and every failure (as a new run would start).
#[cfg(test)]
pub(crate) fn forget() {
    let mut s = shared();
    s.done.clear();
    s.failed.clear();
}

/// `poll` until the tile is no longer pending (a test's wait), at most `limit`.
#[cfg(test)]
pub(crate) fn wait(job: &Job, limit: Duration) -> State {
    let t = Instant::now();
    loop {
        match poll(job, &Repaint::default()) {
            State::Pending if t.elapsed() < limit => std::thread::sleep(Duration::from_millis(5)),
            s => return s,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Curve, Keyframe, Keyframes};

    fn fx(plugin: &str, v: f32) -> Fx {
        let mut f = plugins::new_fx(plugins::find("milan.fx.invert").expect("built in"), None);
        f.plugin = plugin.into();
        f.params.insert("amount".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Curve::Linear }] });
        f
    }

    /// The key is the same for the same plug-in, version, values, sample and progress (whatever the instance's id),
    /// and moves when any of them does: a new plug-in build or version, another preset, another sample or progress
    /// renders the tile again instead of showing a stale one. Built-in FX alone need no key.
    #[test]
    fn tile_key_follows_what_the_picture_depends_on() {
        let a = fx("ofx:org.example.look@1", 0.5);
        let mut again = a.clone();
        again.id = "another instance".into();
        let k = |f: &Fx, version: &str, p: f32, sample: u64| key_of(PluginKind::VideoFx, &[part(f, version)], p, sample);
        let base = k(&a, "1.0 100 7", 0.35, 1);
        assert_eq!(base.len(), 16);
        assert_eq!(base, k(&again, "1.0 100 7", 0.35, 1), "the instance's id is not part of it");
        assert_ne!(base, k(&a, "1.1 100 7", 0.35, 1), "a new version");
        assert_ne!(base, k(&a, "1.0 100 8", 0.35, 1), "a rebuilt binary");
        assert_ne!(base, k(&fx("ofx:org.example.look@1", 0.6), "1.0 100 7", 0.35, 1), "another preset");
        assert_ne!(base, k(&fx("ofx:org.example.other@1", 0.5), "1.0 100 7", 0.35, 1), "another plug-in");
        assert_ne!(base, k(&a, "1.0 100 7", 0.5, 1), "another progress");
        assert_ne!(base, k(&a, "1.0 100 7", 0.35, 2), "another sample");
        assert_ne!(base, key_of(PluginKind::Transition, &[part(&a, "1.0 100 7")], 0.35, 1), "another kind");
        // A chain: order matters.
        let b = fx("milan.fx.invert", 1.0);
        let ab = key_of(PluginKind::VideoFx, &[part(&a, "v"), part(&b, "w")], 0.0, 1);
        assert_ne!(ab, key_of(PluginKind::VideoFx, &[part(&b, "w"), part(&a, "v")], 0.0, 1));
        // Through `key`: built-ins alone, or a hosted FX bypassed, draw on the UI thread.
        assert!(key(PluginKind::VideoFx, std::slice::from_ref(&b), 0.0).is_none());
        let mut off = a.clone();
        off.enabled = false;
        assert!(key(PluginKind::VideoFx, &[off, b.clone()], 0.0).is_none());
        let with = key(PluginKind::VideoFx, &[a.clone(), b.clone()], 0.0).expect("a hosted FX");
        assert_eq!(Some(with), key(PluginKind::VideoFx, &[again, b], 0.0));
    }

    /// A tile kept on disk reads back as it was; a damaged or foreign file is a miss, and another key (a changed
    /// plug-in) never finds the old tile.
    #[test]
    fn tiles_on_disk_round_trip_and_invalidate() {
        let dir = std::env::temp_dir().join("milan-agent").join("thumbs").join(format!("disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let img = super::super::eval_thumb(PluginKind::VideoFx, &plugins::preset_eval(plugins::find("milan.fx.invert").unwrap(), None), 0.0);
        let a = fx("ofx:org.example.look@1", 0.5);
        let k1 = key_of(PluginKind::VideoFx, &[part(&a, "1.0 100 7")], 0.35, *SAMPLE);
        let k2 = key_of(PluginKind::VideoFx, &[part(&a, "1.0 100 8")], 0.35, *SAMPLE);
        assert!(read(&dir, &k1).is_none(), "nothing yet");
        write(&dir, &k1, &img);
        assert!(read(&dir, &k1).is_some_and(|back| back == img));
        assert!(read(&dir, &k2).is_none(), "the rebuilt plug-in's tile is not the old one");
        std::fs::write(file(&dir, &k1), b"MLT1 short").unwrap();
        assert!(read(&dir, &k1).is_none(), "damaged");
        let mut wrong = MAGIC.to_vec();
        wrong.extend_from_slice(&7u32.to_le_bytes());
        wrong.extend_from_slice(&7u32.to_le_bytes());
        wrong.extend(std::iter::repeat_n(0u8, 7 * 7 * 4));
        std::fs::write(file(&dir, &k1), wrong).unwrap();
        assert!(read(&dir, &k1).is_none(), "another size");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 1, "no temporary file left: {left:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A tile of a plug-in that is not installed comes back Failed (the tile keeps the plain sample), is not asked
    /// again, and leaves nothing queued; the plug-in is not marked as failed for the timeline.
    #[test]
    fn a_missing_plugin_keeps_the_sample_quietly() {
        let id = "ofx:org.example.not-installed@3";
        let job = job(PluginKind::VideoFx, &[fx(id, 0.5)], 0.0).expect("hosted");
        assert!(matches!(wait(&job, Duration::from_secs(10)), State::Failed));
        assert!(matches!(poll(&job, &Repaint::default()), State::Failed), "answered at once");
        assert!(ofx::failure(id).is_none());
        let t = Instant::now();
        while pending() > 0 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(pending(), 0);
    }
}
