//! R59: View › Device Explorer (VEGAS's import from cameras and phones). The devices are Windows' removable drives (a
//! camera card in a reader, a camera or phone that mounts as a drive) and its portable devices (phones and cameras over
//! MTP/PTP, through Windows Portable Devices, `win.rs`); a portable device that is a mass-storage drive is listed once,
//! as its drive. Each device's media files are found (a drive walked, a portable device's objects enumerated; at most
//! `MAX_FILES`), and recognised as clips by their folders (`camera::LAYOUTS`: AVCHD, XDCAM, XAVC, P2, Canon XF, GoPro /
//! DCIM; AVCHD parts whose timestamps run on and GoPro chapters are one clip). Import copies the chosen clips into a
//! folder (`plan_copy`: one file per part, a name already used numbered, a file imported before reused) on a job with
//! progress and Cancel, then the app adds them to Project Media (a spanned clip through a `.ffconcat` list beside its
//! copied parts). Nothing is ever written to a device. The pure parts (layouts, clips, the copy plan) are tested on
//! temp folders; `win.rs` runs only with devices on, never in tests or the screenshot harness.
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use crate::camera;
use crate::project::MediaType;
use crate::render::Job;

mod win;

/// Files looked at on one device before the listing stops (it says so).
pub const MAX_FILES: usize = 20_000;
/// Folder depth walked below a drive's root or a portable device's storage.
pub const MAX_DEPTH: usize = 12;

/// Where a file is: a normal path (a drive), or an object of a portable device.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Path(PathBuf),
    Portable { device: String, object: String },
}

/// A media file on a device: where it is, its path below the device's root (`/`-separated) and its size.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceFile {
    pub source: Source,
    pub rel: String,
    pub size: u64,
}

impl DeviceFile {
    pub fn name(&self) -> &str {
        self.rel.rsplit('/').next().unwrap_or_default()
    }

    /// Its folder below the root ("" at the root).
    pub fn dir(&self) -> &str {
        self.rel.rsplit_once('/').map_or("", |(d, _)| d)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    /// A removable drive (`id` is its letter, "E:").
    Drive,
    /// A Windows Portable Device (`id` is its PnP id).
    Portable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
}

/// A clip: its files in play order (one, or the parts of a spanned recording), the layout it was found in and its kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub layout: &'static str,
    pub files: Vec<DeviceFile>,
    pub media_type: MediaType,
}

impl Clip {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The first file's path when it is a normal file (a thumbnail can be read from it).
    pub fn path(&self) -> Option<&Path> {
        match &self.files.first()?.source {
            Source::Path(p) => Some(p),
            Source::Portable { .. } => None,
        }
    }
}

/// A device and what was found on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    pub device: Device,
    pub clips: Vec<Clip>,
    /// Why nothing could be read from it.
    pub error: Option<String>,
    /// More than `MAX_FILES` files: the clips of the first ones only.
    pub truncated: bool,
}

fn ext_of(name: &str) -> String {
    name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase())
}

/// A media file Milan Pro imports, by its name (not the `.ffconcat` lists a camera folder import may have written).
pub fn is_media(name: &str) -> bool {
    let ext = ext_of(name);
    ext != "ffconcat" && !crate::media::PROJECT_EXTS.contains(&ext.as_str()) && crate::media::classify_extension(&ext) != MediaType::Unknown
}

/// The camera layout folder `dir` (`/`-separated, below a device's root) is, by its last folders
/// (`camera::LAYOUTS`, case-insensitive, `*` any folder); "folder" when it is none.
pub fn layout_of(dir: &str) -> &'static str {
    let comps: Vec<&str> = dir.split('/').filter(|c| !c.is_empty()).collect();
    for (name, pattern) in camera::LAYOUTS {
        if comps.len() >= pattern.len()
            && comps[comps.len() - pattern.len()..].iter().zip(pattern.iter()).all(|(c, p)| *p == "*" || c.eq_ignore_ascii_case(p))
        {
            return name;
        }
    }
    "folder"
}

/// The clips of `files` (a device's media files): by folder (in name order), each folder's files in name order, the
/// spanned ones joined (`camera::spans`: AVCHD parts whose timestamps run on, read by `bounds`, and GoPro chapters).
pub fn recognise(files: Vec<DeviceFile>, bounds: &dyn Fn(&DeviceFile) -> Option<(f64, f64)>) -> Vec<Clip> {
    let mut dirs: BTreeMap<String, Vec<DeviceFile>> = BTreeMap::new();
    for f in files.into_iter().filter(|f| is_media(f.name())) {
        dirs.entry(f.dir().to_string()).or_default().push(f);
    }
    let mut out = Vec::new();
    for (dir, mut files) in dirs {
        files.sort_by_key(|f| f.name().to_uppercase());
        let layout = layout_of(&dir);
        let names: Vec<PathBuf> = files.iter().map(|f| PathBuf::from(f.name())).collect();
        let by_name = |p: &Path| files.iter().find(|f| Path::new(f.name()) == p);
        for group in camera::spans(&names, &|p| by_name(p).and_then(bounds), 0.1) {
            let parts: Vec<DeviceFile> = group.iter().filter_map(|(p, _)| by_name(p).cloned()).collect();
            let Some(first) = parts.first() else { continue };
            let name = match parts.len() {
                1 => first.name().to_string(),
                n => format!("{} (+{} spanned)", first.name(), n - 1),
            };
            let media_type = crate::media::classify_extension(&ext_of(first.name()));
            out.push(Clip { name, layout, files: parts, media_type });
        }
    }
    out
}

/// The media files below drive or folder `root`, as device files (at most `limit` entries looked at, `MAX_DEPTH`
/// folders down; hidden, `$`-prefixed and System Volume Information folders skipped), and whether it stopped short.
pub fn walk(root: &Path, limit: usize) -> (Vec<DeviceFile>, bool) {
    let (mut out, mut seen) = (Vec::new(), 0usize);
    let mut stack = vec![(root.to_path_buf(), String::new(), 0usize)];
    while let Some((dir, rel, depth)) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name().to_string_lossy().to_uppercase());
        let mut subdirs = Vec::new();
        for e in entries {
            seen += 1;
            if seen > limit {
                return (out, true);
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let Ok(kind) = e.file_type() else { continue };
            let here = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if kind.is_dir() {
                let skip = name.starts_with('.') || name.starts_with('$') || name.eq_ignore_ascii_case("System Volume Information");
                if !skip && depth < MAX_DEPTH {
                    subdirs.push((path, here, depth + 1));
                }
            } else if kind.is_file() && is_media(&name) {
                let size = e.metadata().map_or(0, |m| m.len());
                out.push(DeviceFile { source: Source::Path(path), rel: here, size });
            }
        }
        // Depth first, in name order.
        stack.extend(subdirs.into_iter().rev());
    }
    (out, false)
}

/// A folder name from a device's name: what Windows allows, "Device" when nothing is left.
pub fn folder_name(device: &str) -> String {
    let s: String = device.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')')).collect();
    let s = s.trim().trim_end_matches('.').trim().to_string();
    if s.is_empty() { "Device".into() } else { s }
}

/// `name` numbered `n` ("GX010001.MP4", "GX010001_2.MP4"...: names a concat list can join).
fn numbered(name: &str, n: usize) -> String {
    if n == 1 {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}_{n}.{ext}"),
        None => format!("{name}_{n}"),
    }
}

/// One file of an import: from where, to which file, its size, and whether it is copied (false: the same file, by
/// name and size, is already there from an earlier import, and is used as it is).
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub from: Source,
    pub to: PathBuf,
    pub size: u64,
    pub copy: bool,
}

/// A clip's import: its name and its parts' steps in play order.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipCopy {
    pub name: String,
    pub steps: Vec<Step>,
}

/// The import of `clips` into folder `dest`: each part under its own name; a name another file of the import or a
/// different file in `dest` has (`on_disk` gives a file's size there) is numbered (`_2`, `_3`...); a file already in
/// `dest` under that name with the same size is not copied again.
pub fn plan_copy(clips: &[&Clip], dest: &Path, on_disk: &dyn Fn(&Path) -> Option<u64>) -> Vec<ClipCopy> {
    let mut planned: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for c in clips {
        let mut steps = Vec::new();
        for f in &c.files {
            let step = (1..)
                .find_map(|n| {
                    let to = dest.join(numbered(f.name(), n));
                    if planned.iter().any(|p| p.as_os_str().eq_ignore_ascii_case(to.as_os_str())) {
                        return None;
                    }
                    match on_disk(&to) {
                        None => Some(Step { from: f.source.clone(), to, size: f.size, copy: true }),
                        Some(s) if s == f.size => Some(Step { from: f.source.clone(), to, size: f.size, copy: false }),
                        Some(_) => None,
                    }
                })
                .expect("a free name");
            planned.push(step.to.clone());
            steps.push(step);
        }
        out.push(ClipCopy { name: c.name.clone(), steps });
    }
    out
}

/// The files to import for a copied clip: its `.ffconcat` list when its parts can be joined (written beside them,
/// with the parts' durations from `bounds`), else the parts.
pub fn import_paths(parts: &[PathBuf], bounds: &dyn Fn(&Path) -> Option<(f64, f64)>) -> Vec<PathBuf> {
    if parts.len() < 2 || !parts.iter().all(|p| camera::safe_name(p)) {
        return parts.to_vec();
    }
    let with: Vec<(PathBuf, f64)> = parts.iter().map(|p| (p.clone(), bounds(p).map_or(0.0, |b| b.1))).collect();
    camera::write_span(&with).map_or_else(|| parts.to_vec(), |l| vec![l])
}

/// Copy `r` into `w` a megabyte at a time; `tick(bytes so far)` returns false to stop (an error then).
pub fn copy_stream(r: &mut dyn Read, w: &mut dyn Write, tick: &mut dyn FnMut(u64) -> bool) -> std::io::Result<u64> {
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        if !tick(done) {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "Cancelled"));
        }
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        w.write_all(&buf[..n])?;
        done += n as u64;
    }
    w.flush()?;
    Ok(done)
}

/// The file being copied, beside its destination until it is complete.
fn partial(to: &Path) -> PathBuf {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    to.with_file_name(format!("{name}.partial"))
}

/// Copy one step (its partial file deleted when it fails or is cancelled).
fn copy_step(s: &Step, tick: &mut dyn FnMut(u64) -> bool) -> Result<(), String> {
    let tmp = partial(&s.to);
    let run = |tick: &mut dyn FnMut(u64) -> bool| -> Result<(), String> {
        let mut r: Box<dyn Read> = match &s.from {
            Source::Path(p) => Box::new(std::fs::File::open(p).map_err(|e| format!("Cannot read {}: {e}", p.display()))?),
            Source::Portable { device, object } => win::reader(device, object)?,
        };
        let mut w = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?);
        copy_stream(&mut r, &mut w, tick)
            .map_err(|e| if e.kind() == std::io::ErrorKind::Interrupted { "Cancelled".into() } else { e.to_string() })?;
        drop(w);
        std::fs::rename(&tmp, &s.to).map_err(|e| format!("Cannot write {}: {e}", s.to.display()))
    };
    let r = run(tick);
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// An import running: the job (progress, Cancel), what it is copying, and the files to import so far (each clip's as
/// soon as it is complete, so a cancelled import still brings in what was copied).
pub struct ImportJob {
    pub job: Job,
    stage: Arc<Mutex<String>>,
    files: Arc<Mutex<Vec<PathBuf>>>,
}

impl ImportJob {
    pub fn stage(&self) -> String {
        self.stage.lock().unwrap().clone()
    }

    pub fn files(&self) -> Vec<PathBuf> {
        self.files.lock().unwrap().clone()
    }
}

/// Run the import `plan` (folders made as needed). `bounds` reads a copied part's (start, duration) for a span list.
pub fn start_import(plan: Vec<ClipCopy>, bounds: fn(&Path) -> Option<(f64, f64)>, ctx: crate::Repaint) -> ImportJob {
    let (stage, files) = (Arc::new(Mutex::new(String::new())), Arc::new(Mutex::new(Vec::new())));
    let (st, fl) = (stage.clone(), files.clone());
    let job = Job::start(ctx, move |ctl| {
        let total = plan.iter().flat_map(|c| &c.steps).filter(|s| s.copy).map(|s| s.size).sum::<u64>().max(1);
        let mut before = 0u64;
        for c in &plan {
            *st.lock().unwrap() = format!("Copying {}", c.name);
            for s in c.steps.iter().filter(|s| s.copy) {
                if let Some(d) = s.to.parent() {
                    std::fs::create_dir_all(d).map_err(|e| format!("Cannot make {}: {e}", d.display()))?;
                }
                copy_step(s, &mut |n| {
                    ctl.progress((before + n.min(s.size)) as f64 / total as f64);
                    !ctl.cancelled()
                })?;
                before += s.size;
            }
            let parts: Vec<PathBuf> = c.steps.iter().map(|s| s.to.clone()).collect();
            fl.lock().unwrap().extend(import_paths(&parts, &bounds));
        }
        ctl.progress(1.0);
        Ok(())
    });
    ImportJob { job, stage, files }
}

/// The devices plugged in: removable drives, then portable devices (not those that are drives). An error says why
/// portable devices could not be listed (the drives are still there).
pub fn devices() -> (Vec<Device>, Option<String>) {
    let mut out = win::removable_drives();
    match win::portable_devices() {
        Ok(p) => {
            out.extend(p);
            (out, None)
        }
        Err(e) => (out, Some(e)),
    }
}

/// What is on `d` (walked or enumerated, then recognised; AVCHD spans on a drive read with ffprobe).
pub fn list(d: &Device) -> Listing {
    let found = match d.kind {
        DeviceKind::Drive => Ok(walk(&PathBuf::from(format!("{}\\", d.id)), MAX_FILES)),
        DeviceKind::Portable => win::portable_files(&d.id, MAX_FILES),
    };
    match found {
        Ok((files, truncated)) => {
            let bounds = |f: &DeviceFile| match &f.source {
                Source::Path(p) => camera::ts_bounds(p),
                Source::Portable { .. } => None,
            };
            Listing { device: d.clone(), clips: recognise(files, &bounds), error: None, truncated }
        }
        Err(e) => Listing { device: d.clone(), clips: Vec::new(), error: Some(e), truncated: false },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join("milan-agent").join("r59b").join(format!("{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(root: &Path, rel: &str, bytes: usize) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![7u8; bytes]).unwrap();
    }

    fn virt(rel: &str, size: u64) -> DeviceFile {
        DeviceFile { source: Source::Portable { device: "phone".into(), object: format!("o:{rel}") }, rel: rel.into(), size }
    }

    #[test]
    fn layouts_by_their_last_folders() {
        assert_eq!(layout_of("PRIVATE/AVCHD/BDMV/STREAM"), "AVCHD");
        assert_eq!(layout_of("Card/private/avchd/bdmv/stream"), "AVCHD");
        assert_eq!(layout_of("XDROOT/Clip"), "XDCAM HD / XAVC");
        assert_eq!(layout_of("PRIVATE/M4ROOT/CLIP"), "XDCAM HD / XAVC");
        assert_eq!(layout_of("BPAV/CLPR/431_0001_01"), "XDCAM EX");
        assert_eq!(layout_of("CONTENTS/VIDEO"), "P2");
        assert_eq!(layout_of("Internal shared storage/DCIM/Camera"), "GoPro / DCIM");
        assert_eq!((layout_of("DCIM"), layout_of(""), layout_of("Music/Albums")), ("folder", "folder", "folder"));
        assert!(is_media("A.MTS") && is_media("b.jpg") && is_media("c.wav") && !is_media("d.CLPI") && !is_media("e-span.ffconcat"));
    }

    /// A card in a temp folder: AVCHD parts whose timestamps run on are one clip (the others their own), GoPro chapters
    /// are one clip, a phone's DCIM pictures and a loose WAV are clips, sidecar files are not.
    #[test]
    fn a_card_folder_is_recognised_as_clips() {
        let root = tmp("card");
        for (rel, n) in [
            ("PRIVATE/AVCHD/BDMV/STREAM/00000.MTS", 10),
            ("PRIVATE/AVCHD/BDMV/STREAM/00001.MTS", 20),
            ("PRIVATE/AVCHD/BDMV/STREAM/00002.MTS", 30),
            ("PRIVATE/AVCHD/BDMV/CLIPINF/00000.CPI", 1),
            ("DCIM/100GOPRO/GX010042.MP4", 40),
            ("DCIM/100GOPRO/GX020042.MP4", 50),
            ("DCIM/100GOPRO/GX010043.MP4", 60),
            ("DCIM/100GOPRO/GX010042.THM", 1),
            ("DCIM/Camera/IMG_0001.JPG", 70),
            ("voice.wav", 80),
            ("$RECYCLE.BIN/old.mp4", 1),
            (".hidden/x.mp4", 1),
        ] {
            touch(&root, rel, n);
        }
        let (files, truncated) = walk(&root, MAX_FILES);
        assert!(!truncated && files.len() == 8, "{files:?}");
        assert_eq!(files.iter().find(|f| f.name() == "00001.MTS").map(|f| f.size), Some(20));
        // 00000 runs 0-10 s, 00001 continues at 10 s (the 2 GB split), 00002 is a new recording.
        let bounds = |f: &DeviceFile| match f.name() {
            "00000.MTS" => Some((1.4, 8.6)),
            "00001.MTS" => Some((10.0, 5.0)),
            "00002.MTS" => Some((1.4, 3.0)),
            _ => None,
        };
        let clips = recognise(files, &bounds);
        let got: Vec<(&str, &str, usize, MediaType)> = clips.iter().map(|c| (c.name.as_str(), c.layout, c.files.len(), c.media_type)).collect();
        assert_eq!(
            got,
            vec![
                ("voice.wav", "folder", 1, MediaType::Audio),
                ("GX010042.MP4 (+1 spanned)", "GoPro / DCIM", 2, MediaType::Video),
                ("GX010043.MP4", "GoPro / DCIM", 1, MediaType::Video),
                ("IMG_0001.JPG", "GoPro / DCIM", 1, MediaType::Image),
                ("00000.MTS (+1 spanned)", "AVCHD", 2, MediaType::Video),
                ("00002.MTS", "AVCHD", 1, MediaType::Video),
            ]
        );
        assert_eq!((clips[4].size(), clips[4].path().map(|p| p.ends_with("00000.MTS"))), (30, Some(true)));
        // The walk stops at its limit and says so.
        let (few, cut) = walk(&root, 3);
        assert!(cut && few.len() < 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A portable device's objects (no paths, no timestamps): the same layouts; AVCHD parts stay apart without their
    /// timestamps, GoPro chapters still join by name.
    #[test]
    fn portable_objects_are_recognised_by_their_paths() {
        let files = vec![
            virt("Card/PRIVATE/AVCHD/BDMV/STREAM/00001.MTS", 5),
            virt("Card/PRIVATE/AVCHD/BDMV/STREAM/00000.MTS", 5),
            virt("Internal storage/DCIM/100GOPRO/GX020007.MP4", 9),
            virt("Internal storage/DCIM/100GOPRO/GX010007.MP4", 9),
            virt("Internal storage/Documents/notes.txt", 1),
        ];
        let clips = recognise(files, &|_| None);
        let names: Vec<&str> = clips.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["00000.MTS", "00001.MTS", "GX010007.MP4 (+1 spanned)"]);
        assert!(clips.iter().all(|c| c.path().is_none()));
        assert_eq!(clips[2].files[1].name(), "GX020007.MP4");
    }

    /// The copy plan: parts under their names in the device's folder; a name taken by another file of the import or a
    /// different file there is numbered; a file imported before (same name, same size) is not copied again.
    #[test]
    fn copy_plans_number_collisions_and_reuse_earlier_imports() {
        let dest = tmp("plan");
        touch(&dest, "GX010007.MP4", 9); // imported before: same size
        touch(&dest, "IMG_0001.JPG", 3); // another file of that name
        let a = Clip {
            name: "GX010007.MP4 (+1 spanned)".into(),
            layout: "GoPro / DCIM",
            files: vec![virt("D/GX010007.MP4", 9), virt("D/GX020007.MP4", 9)],
            media_type: MediaType::Video,
        };
        let b = Clip { name: "IMG_0001.JPG".into(), layout: "folder", files: vec![virt("D/IMG_0001.JPG", 70)], media_type: MediaType::Image };
        let c = Clip { name: "IMG_0001.JPG".into(), layout: "folder", files: vec![virt("E/IMG_0001.JPG", 71)], media_type: MediaType::Image };
        let on_disk = |p: &Path| std::fs::metadata(p).ok().map(|m| m.len());
        let plan = plan_copy(&[&a, &b, &c], &dest, &on_disk);
        let got: Vec<Vec<(String, bool)>> =
            plan.iter().map(|c| c.steps.iter().map(|s| (s.to.file_name().unwrap().to_string_lossy().into_owned(), s.copy)).collect()).collect();
        assert_eq!(
            got,
            vec![
                vec![("GX010007.MP4".to_string(), false), ("GX020007.MP4".to_string(), true)],
                vec![("IMG_0001_2.JPG".to_string(), true)],
                vec![("IMG_0001_3.JPG".to_string(), true)],
            ]
        );
        assert!(plan.iter().flat_map(|c| &c.steps).all(|s| s.to.parent() == Some(dest.as_path())));
        assert_eq!(
            (folder_name("Canon EOS R6: \"Card 1\"."), folder_name("<>?"), folder_name("E: (CANON)")),
            ("Canon EOS R6 Card 1".to_string(), "Device".to_string(), "E (CANON)".to_string())
        );
        let _ = std::fs::remove_dir_all(&dest);
    }

    /// An import from a folder standing in for a drive: the parts are copied (a spanned clip comes back as its concat
    /// list beside them), the source is untouched, and a cancelled copy leaves no partial file.
    #[test]
    fn an_import_copies_and_cancels_cleanly() {
        let src = tmp("src");
        let dest = tmp("dest").join("Card");
        touch(&src, "DCIM/100GOPRO/GX010001.MP4", 3000);
        touch(&src, "DCIM/100GOPRO/GX020001.MP4", 2000);
        touch(&src, "DCIM/100GOPRO/GX010002.MP4", 1000);
        let clips = recognise(walk(&src, MAX_FILES).0, &|_| None);
        assert_eq!(clips.len(), 2);
        let plan = plan_copy(&clips.iter().collect::<Vec<_>>(), &dest, &|p| std::fs::metadata(p).ok().map(|m| m.len()));
        let job = start_import(plan.clone(), |_| Some((0.0, 1.0)), crate::Repaint::default());
        let t0 = std::time::Instant::now();
        while job.job.status() == crate::render::Status::Running && t0.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(job.job.status(), crate::render::Status::Done);
        let files = job.files();
        assert_eq!(files, vec![dest.join("GX010001-span.ffconcat"), dest.join("GX010002.MP4")]);
        assert_eq!(std::fs::metadata(dest.join("GX020001.MP4")).unwrap().len(), 2000);
        assert!(std::fs::read_to_string(&files[0]).unwrap().contains("file GX020001.MP4\nduration 1.000000"));
        assert_eq!(std::fs::read_dir(src.join("DCIM/100GOPRO")).unwrap().count(), 3, "nothing written to the source");
        // Imported again: nothing to copy.
        let again = plan_copy(&clips.iter().collect::<Vec<_>>(), &dest, &|p| std::fs::metadata(p).ok().map(|m| m.len()));
        assert!(again.iter().flat_map(|c| &c.steps).all(|s| !s.copy));
        // Cancelled mid-file: an error, and no partial file.
        let s = Step { from: Source::Path(src.join("DCIM/100GOPRO/GX010002.MP4")), to: dest.join("x.MP4"), size: 1000, copy: true };
        assert_eq!(copy_step(&s, &mut |_| false), Err("Cancelled".into()));
        assert!(!dest.join("x.MP4").exists() && !dest.join("x.MP4.partial").exists());
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());
    }

    #[test]
    fn copy_stream_reports_and_stops() {
        let data = vec![1u8; (1 << 20) + 5];
        let mut out = Vec::new();
        let mut seen = Vec::new();
        assert_eq!(
            copy_stream(&mut data.as_slice(), &mut out, &mut |n| {
                seen.push(n);
                true
            })
            .unwrap(),
            data.len() as u64
        );
        assert_eq!((out.len(), seen), (data.len(), vec![0, 1 << 20, (1 << 20) + 5]));
        let mut out = Vec::new();
        assert!(copy_stream(&mut data.as_slice(), &mut out, &mut |n| n == 0).is_err() && out.len() == 1 << 20);
    }
}
