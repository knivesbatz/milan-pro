//! R23: a disk cache for decoded frames of heavy sources (HEVC, AV1, 2560 px and up), Milan Pro's own (off by default;
//! Preferences › Video sets its size). A paused seek into such a source costs a decode from the keyframe before it,
//! hundreds of milliseconds on long-GOP media; a frame seen once comes back from `%LOCALAPPDATA%\MilanPro\framecache`
//! instead. Raw RGBA files (8 bytes of size, then the pixels), one per frame, or (GPU upload) a frame decoded as planes
//! as those (`.yuv`: 12 bytes of size and layout, then the planes), with an `index.json` of what is there, kept under
//! the cap least recently used first. Writes go through a thread, so the worker never waits on the disk.
use crate::yuv::{Decoded, Yuv, YuvImage};
use crate::{Rgba8, Rgba8Image};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    bytes: u64,
    used: u64,
    /// GPU upload: the frame is planes (a `.yuv` file).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    planes: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    /// Entries by key (hex), with the tick they were last used at.
    entries: HashMap<String, Entry>,
}

enum Job {
    Write(PathBuf, Decoded),
    Remove(PathBuf),
    Index(PathBuf, String),
}

pub struct DiskCache {
    dir: PathBuf,
    cap: u64,
    used: u64,
    tick: u64,
    index: HashMap<u64, Entry>,
    writer: Sender<Job>,
    /// Lookups that found / missed a frame (the playback statistics count them with the RAM caches).
    pub hits: u64,
    pub misses: u64,
}

/// FNV-1a of a frame's identity, stable across builds (`DefaultHasher` is not).
/// `look` is how the file is decoded (`MediaRef::look`): another deinterlace or view transform is another frame.
#[allow(clippy::too_many_arguments)] // a frame's identity, one part each
pub fn key(media: &str, sf: i64, w: u32, h: u32, scaler: &str, proxy: bool, grid: u64, look: u64) -> u64 {
    let s = format!("{media}\n{sf}\n{w}x{h}\n{scaler}\n{proxy}\n{grid}\n{look:x}");
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn frame_path(dir: &Path, key: u64, planes: bool) -> PathBuf {
    dir.join(format!("{key:016x}.{}", if planes { "yuv" } else { "rgba" }))
}

fn index_path(dir: &Path) -> PathBuf {
    dir.join("index.json")
}

fn load_index(dir: &Path) -> Index {
    std::fs::read_to_string(index_path(dir)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

impl DiskCache {
    /// Open the cache in `dir` with `cap` bytes: the index is read (entries whose file is gone are dropped) and the
    /// writer thread started.
    pub fn open(dir: PathBuf, cap: u64) -> DiskCache {
        let _ = std::fs::create_dir_all(&dir);
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("milan-framecache".into())
            .spawn(move || {
                for job in rx {
                    match job {
                        Job::Write(path, img) => {
                            let tmp = path.with_extension("tmp");
                            let write = || -> std::io::Result<()> {
                                let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
                                f.write_all(&(img.size()[0] as u32).to_le_bytes())?;
                                f.write_all(&(img.size()[1] as u32).to_le_bytes())?;
                                match &img {
                                    Decoded::Rgba(img) => f.write_all(bytemuck::cast_slice(&img.pixels))?,
                                    Decoded::Yuv(y) => {
                                        f.write_all(&y.img.yuv.code().to_le_bytes())?;
                                        f.write_all(&y.img.data)?;
                                    }
                                }
                                f.flush()?;
                                drop(f);
                                std::fs::rename(&tmp, &path)
                            };
                            if write().is_err() {
                                let _ = std::fs::remove_file(&tmp);
                            }
                        }
                        Job::Remove(path) => {
                            let _ = std::fs::remove_file(path);
                        }
                        Job::Index(path, text) => {
                            let _ = std::fs::write(path, text);
                        }
                    }
                }
            })
            .expect("spawn milan-framecache");
        let mut c = DiskCache { dir, cap, used: 0, tick: 0, index: HashMap::new(), writer: tx, hits: 0, misses: 0 };
        for (k, e) in load_index(&c.dir).entries {
            let Ok(key) = u64::from_str_radix(&k, 16) else { continue };
            if frame_path(&c.dir, key, e.planes).exists() {
                c.tick = c.tick.max(e.used);
                c.used += e.bytes;
                c.index.insert(key, e);
            }
        }
        c.evict();
        c
    }

    pub fn set_cap(&mut self, cap: u64) {
        if cap != self.cap {
            self.cap = cap;
            self.evict();
            self.save_index();
        }
    }

    /// The frame under `key`, read from disk (None: not there, or the file is bad, which drops it).
    pub fn get(&mut self, key: u64) -> Option<Decoded> {
        let Some(e) = self.index.get_mut(&key) else {
            self.misses += 1;
            return None;
        };
        self.tick += 1;
        e.used = self.tick;
        let (path, bytes, planes) = (frame_path(&self.dir, key, e.planes), e.bytes, e.planes);
        let read = || -> std::io::Result<Decoded> {
            let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "bad frame header");
            let mut f = std::io::BufReader::new(std::fs::File::open(&path)?);
            let mut word = || -> std::io::Result<u32> {
                let mut b = [0u8; 4];
                f.read_exact(&mut b)?;
                Ok(u32::from_le_bytes(b))
            };
            let (w, h) = (word()? as u64, word()? as u64);
            // A damaged file: its header must give the size the index wrote down (and not an empty frame).
            if w * h == 0 {
                return Err(bad());
            }
            if planes {
                let yuv = Yuv::from_code(word()?).ok_or_else(bad)?;
                let (w, h) = (w as usize, h as usize);
                if (yuv.len(w, h) as u64).saturating_add(12) != bytes {
                    return Err(bad());
                }
                let mut data = vec![0u8; yuv.len(w, h)];
                f.read_exact(&mut data)?;
                return Ok(Decoded::yuv(YuvImage { size: [w, h], yuv, data }));
            }
            if (w * h).saturating_mul(4).saturating_add(8) != bytes {
                return Err(bad());
            }
            let (w, h) = (w as usize, h as usize);
            let mut px = vec![Rgba8::TRANSPARENT; w * h];
            f.read_exact(bytemuck::cast_slice_mut(&mut px))?;
            Ok(Decoded::Rgba(Arc::new(Rgba8Image { size: [w, h], pixels: px })))
        };
        match read() {
            Ok(img) => {
                self.hits += 1;
                Some(img)
            }
            Err(_) => {
                self.misses += 1;
                self.remove(key);
                self.save_index();
                None
            }
        }
    }

    /// Keep `img` under `key` (the write happens on the writer thread), dropping the least recently used frames over the
    /// cap. A frame decoded as planes is kept as its planes (and counted at their size).
    pub fn put(&mut self, key: u64, img: Decoded) {
        let (bytes, planes) = match &img {
            Decoded::Rgba(i) => (8 + i.pixels.len() as u64 * 4, false),
            Decoded::Yuv(y) => (12 + y.img.data.len() as u64, true),
        };
        if self.cap == 0 || bytes > self.cap {
            return;
        }
        self.tick += 1;
        if let Some(old) = self.index.insert(key, Entry { bytes, used: self.tick, planes }) {
            self.used -= old.bytes;
            if old.planes != planes {
                let _ = self.writer.send(Job::Remove(frame_path(&self.dir, key, old.planes)));
            }
        }
        self.used += bytes;
        let _ = self.writer.send(Job::Write(frame_path(&self.dir, key, planes), img));
        self.evict();
        self.save_index();
    }

    fn remove(&mut self, key: u64) {
        if let Some(e) = self.index.remove(&key) {
            self.used -= e.bytes;
            let _ = self.writer.send(Job::Remove(frame_path(&self.dir, key, e.planes)));
        }
    }

    fn evict(&mut self) {
        while self.used > self.cap {
            // O(n) scan: a few thousand entries at most.
            let Some(&old) = self.index.iter().min_by_key(|e| e.1.used).map(|e| e.0) else { break };
            self.remove(old);
        }
    }

    fn save_index(&self) {
        let ix = Index { entries: self.index.iter().map(|(k, e)| (format!("{k:016x}"), e.clone())).collect() };
        if let Ok(text) = serde_json::to_string(&ix) {
            let _ = self.writer.send(Job::Index(index_path(&self.dir), text));
        }
    }

    /// Bytes the index holds.
    #[cfg(test)]
    pub fn used(&self) -> u64 {
        self.used
    }

    /// Tests: wait until the writer has written everything sent so far.
    #[cfg(test)]
    pub fn flush(&self) {
        let marker = self.dir.join("flush.tmp");
        let _ = self.writer.send(Job::Index(marker.clone(), String::new()));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !marker.exists() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let _ = std::fs::remove_file(marker);
    }
}

/// Preferences › Video › Clear: delete the cached frames the index lists (never anything else in the folder) and the
/// index. A cache open in the worker finds its files gone and drops them one by one.
pub fn clear() {
    let Some(dir) = crate::caches::disk_dir() else { return };
    for (k, e) in load_index(&dir).entries {
        if let Ok(key) = u64::from_str_radix(&k, 16) {
            let _ = std::fs::remove_file(frame_path(&dir, key, e.planes));
        }
    }
    let _ = std::fs::remove_file(index_path(&dir));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: usize, h: usize, c: u8) -> Decoded {
        Decoded::Rgba(Arc::new(Rgba8Image { size: [w, h], pixels: vec![Rgba8::from_gray(c); w * h] }))
    }

    /// Frames go to disk and come back equal; over the cap the least recently used go first (their files too); a get
    /// refreshes an entry; the index survives a reopen; Clear deletes only what the index lists.
    #[test]
    fn lru_on_disk() {
        let dir = std::env::temp_dir().join("milan-agent").join(format!("framecache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let frame = 8 + 16 * 16 * 4; // bytes of a 16x16 frame
        let mut c = DiskCache::open(dir.clone(), frame * 3);
        let keys: Vec<u64> = (0..5).map(|i| key("m.mp4", i, 16, 16, "bilinear", false, 0, 0)).collect();
        assert!(keys.iter().all(|k| keys.iter().filter(|x| *x == k).count() == 1), "distinct keys");
        for (i, k) in keys.iter().enumerate().take(3) {
            c.put(*k, img(16, 16, i as u8 * 50));
        }
        c.flush();
        assert_eq!(c.used(), frame * 3);
        assert_eq!(c.get(keys[1]).unwrap().rgba().pixels[0], Rgba8::from_gray(50)); // refreshes 1: 0 is now the oldest
        c.put(keys[3], img(16, 16, 150));
        c.flush();
        assert!(c.get(keys[0]).is_none() && c.get(keys[1]).is_some() && c.get(keys[2]).is_some() && c.get(keys[3]).is_some());
        assert!(!frame_path(&dir, keys[0], false).exists() && frame_path(&dir, keys[3], false).exists());
        assert!(c.used() <= frame * 3);
        // A frame bigger than the cap is not kept; a zero cap keeps nothing.
        c.put(keys[4], img(64, 64, 1));
        assert!(c.get(keys[4]).is_none());
        let (hits, misses) = (c.hits, c.misses);
        assert!(hits >= 4 && misses >= 2, "{hits} {misses}");
        c.flush();
        drop(c);
        // Reopened: the index and files are what was left; a smaller cap evicts on open.
        let mut c = DiskCache::open(dir.clone(), frame * 3);
        assert_eq!(c.used(), frame * 3);
        assert_eq!(c.get(keys[3]).unwrap().rgba().pixels[5], Rgba8::from_gray(150));
        c.set_cap(frame);
        c.flush();
        assert_eq!(c.used(), frame);
        assert!(c.get(keys[3]).is_some(), "the most recently used stays");
        // Clear: the listed files and the index go, a stray file does not.
        std::fs::write(dir.join("keep.txt"), "x").unwrap();
        crate::caches::set_disk(Some(dir.clone()), frame);
        drop(c);
        clear();
        crate::caches::set_disk(None, 0);
        assert!(!frame_path(&dir, keys[3], false).exists() && !index_path(&dir).exists() && dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A damaged frame file (zeroed, or a header claiming a huge size) is a miss and is dropped, not an empty 0x0
    /// frame counted as a hit nor an allocation of gigabytes.
    #[test]
    fn a_damaged_frame_file_is_a_miss() {
        let dir = std::env::temp_dir().join("milan-agent").join(format!("framecache-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut c = DiskCache::open(dir.clone(), 1 << 20);
        let (a, b) = (key("m.mp4", 0, 16, 16, "bilinear", false, 0, 0), key("m.mp4", 1, 16, 16, "bilinear", false, 0, 0));
        c.put(a, img(16, 16, 9));
        c.put(b, img(16, 16, 9));
        c.flush();
        std::fs::write(frame_path(&dir, a, false), [0u8; 8]).unwrap();
        let mut huge = vec![0xFFu8; 8];
        huge.extend(vec![0u8; 16 * 16 * 4]);
        std::fs::write(frame_path(&dir, b, false), huge).unwrap();
        let (ga, gb) = (c.get(a), c.get(b));
        c.flush();
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ga.is_none(), "{:?}", ga.map(|i| i.size()));
        assert!(gb.is_none());
    }

    /// GPU upload: a frame decoded as planes is kept as its planes (a `.yuv` file, counted at its size) and comes back
    /// equal; the same frame kept again as RGBA replaces the planes' file.
    #[test]
    fn planes_go_to_disk_as_planes() {
        use crate::yuv::{Matrix, Sub};
        let dir = std::env::temp_dir().join("milan-agent").join(format!("framecache-yuv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut c = DiskCache::open(dir.clone(), 1 << 20);
        let yuv = Yuv { sub: Sub::S420, full: false, matrix: Matrix::Bt709 };
        let planes = YuvImage { size: [16, 8], yuv, data: (0..yuv.len(16, 8)).map(|i| (i * 7) as u8).collect() };
        let k = key("m.mp4", 0, 16, 8, "bilinear", false, 0, 0);
        c.put(k, Decoded::yuv(planes.clone()));
        c.flush();
        assert_eq!(c.used(), 12 + 16 * 8 * 3 / 2);
        assert!(frame_path(&dir, k, true).exists());
        match c.get(k) {
            Some(Decoded::Yuv(y)) => assert!(y.img == planes),
            _ => panic!("the planes back"),
        }
        drop(c);
        let mut c = DiskCache::open(dir.clone(), 1 << 20);
        assert!(matches!(c.get(k), Some(Decoded::Yuv(_))), "after a reopen");
        c.put(k, img(16, 8, 3));
        c.flush();
        assert!(!frame_path(&dir, k, true).exists() && frame_path(&dir, k, false).exists());
        assert_eq!(c.used(), 8 + 16 * 8 * 4);
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
