//! R59: Audio CD. Burning: `plan` turns the project's Audio CD Track Regions and Indexes (the CD layout bar) into the
//! disc's tracks, in CD sectors (1/75 s, 2352 bytes of 44.1 kHz 16-bit stereo each); the app renders the layout's span
//! to a 44.1 kHz/16-bit stereo WAV through the render path, `write_images` cuts that into one sector-padded PCM image
//! per track, and `drive::burn` hands them to Windows IMAPI2 (Track-at-Once: `IDiscFormat2TrackAtOnce`; Disc-at-Once:
//! `IRawCDImageCreator` + `IDiscFormat2RawCD`). Extracting: `drive::read_toc` reads a disc's table of contents
//! (IOCTL_CDROM_READ_TOC_EX), `parse_toc` turns it into tracks, and `drive::rip` reads a track's sectors
//! (IOCTL_CDROM_RAW_READ) into a WAV (`wav_header`). Everything here but `drive` is pure and tested; `drive` is the thin
//! Windows layer, which no test calls (tests never open a drive).
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use crate::project::{AudioCdSettings, Timeline};

pub mod drive;
mod job;
pub use job::*;

/// Bytes of one CD-DA sector: 588 stereo 16-bit frames at 44.1 kHz.
pub const SECTOR_BYTES: usize = 2352;
pub const SECTORS_PER_SECOND: u32 = 75;
/// The disc's sample rate.
pub const RATE: u32 = 44_100;
/// Red Book: a track lasts 4 s at least, a disc holds 99 tracks and a track 99 indexes.
pub const MIN_TRACK_SECTORS: u32 = 4 * SECTORS_PER_SECOND;
pub const MAX_TRACKS: usize = 99;
pub const MAX_INDEXES: usize = 98;
/// The 2 s of silence before track 1 (and, Track-at-Once, before every track): the drive writes them.
pub const PREGAP_SECTORS: u32 = 2 * SECTORS_PER_SECOND;
/// An 80-minute CD-R.
pub const DISC_SECTORS: u32 = 80 * 60 * SECTORS_PER_SECOND;

/// The sector nearest time `t` (seconds).
pub fn sector_at(t: f64) -> i64 {
    (t * SECTORS_PER_SECOND as f64).round() as i64
}

/// `s` sectors as m:ss.ff (minutes, seconds, CD frames), as CD tools show times.
pub fn msf(s: u32) -> String {
    let f = s % SECTORS_PER_SECOND;
    let secs = s / SECTORS_PER_SECOND;
    format!("{}:{:02}.{:02}", secs / 60, secs % 60, f)
}

/// Tools › Burn Disc's two audio CD modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BurnMode {
    /// Each track written on its own; the drive puts 2 s of silence before each; the disc can stay open for more.
    TrackAtOnce,
    /// The whole disc in one pass: the layout's own gaps, indexes, ISRCs, emphasis, copy protection and UPC.
    DiscAtOnce,
}

impl BurnMode {
    pub fn title(self) -> &'static str {
        match self {
            BurnMode::TrackAtOnce => "Burn Track-at-Once Audio CD",
            BurnMode::DiscAtOnce => "Burn Disc-at-Once Audio CD",
        }
    }
}

/// One track of a `BurnPlan`.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanTrack {
    /// The number the disc shows (Disc-at-Once: from Project Properties › Audio CD's first track number).
    pub number: u8,
    pub name: String,
    /// Where its audio starts in the rendered span, and how long it is, in sectors. Disc-at-Once: up to the next
    /// track's start (the gap after a region belongs to it, so the disc plays the layout's silence between tracks).
    pub first: u32,
    pub sectors: u32,
    /// Index 2, 3... as sectors from the track's start (Disc-at-Once).
    pub indexes: Vec<u32>,
    pub isrc: String,
    /// Copy protection (the copy-prohibited flag) and pre-emphasis.
    pub protect: bool,
    pub emphasis: bool,
}

/// What a burn writes: the span of the timeline to render (seconds) and the tracks in it.
#[derive(Clone, Debug, PartialEq)]
pub struct BurnPlan {
    pub mode: BurnMode,
    pub range: (f64, f64),
    pub tracks: Vec<PlanTrack>,
    /// Disc-at-Once: the UPC / Media Catalog Number (13 digits) or empty.
    pub upc: String,
    /// What the layout has that this mode cannot write (shown in the dialog).
    pub notes: Vec<String>,
}

impl BurnPlan {
    /// Sectors of audio in the rendered span.
    pub fn span_sectors(&self) -> u32 {
        self.tracks.last().map_or(0, |t| t.first + t.sectors)
    }

    /// Sectors the disc needs: the audio, the 2 s before track 1, and Track-at-Once the 2 s before each later track.
    pub fn disc_sectors(&self) -> u32 {
        let gaps = match self.mode {
            BurnMode::TrackAtOnce => self.tracks.len() as u32,
            BurnMode::DiscAtOnce => 1,
        };
        self.tracks.iter().map(|t| t.sectors).sum::<u32>() + PREGAP_SECTORS * gaps
    }
}

/// A valid ISRC: 12 letters and digits once its dashes are taken out (CC-XXX-YY-NNNNN).
pub fn isrc_code(s: &str) -> Option<String> {
    let c: String = s.chars().filter(|c| *c != '-' && !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
    (c.len() == 12 && c.chars().all(|c| c.is_ascii_alphanumeric())).then_some(c)
}

/// The disc `mode` writes from the CD layout of `tl` (`Timeline::cd_tracks`, `cd_indexes`) and Project Properties ›
/// Audio CD (`cd`), or why it cannot: no regions, more than 99, regions that overlap, a track under 4 s, a first track
/// number past 99, a bad UPC or ISRC, or more than 80 minutes.
pub fn plan(tl: &Timeline, cd: &AudioCdSettings, mode: BurnMode) -> Result<BurnPlan, String> {
    let mut regions = tl.cd_tracks.clone();
    if regions.is_empty() {
        return Err("The project has no Audio CD track regions. Tools › Lay Out Audio CD from Events, or Insert › Audio CD Track Region over a time selection, makes them.".into());
    }
    if regions.len() > MAX_TRACKS {
        return Err(format!("The layout has {} CD tracks; a CD holds {MAX_TRACKS}.", regions.len()));
    }
    regions.sort_by(|a, b| a.start.total_cmp(&b.start));
    let spans: Vec<(i64, i64)> = regions.iter().map(|r| (sector_at(r.start.max(0.0)), sector_at(r.end.max(0.0)))).collect();
    for (k, w) in spans.windows(2).enumerate() {
        if w[1].0 < w[0].1 {
            return Err(format!("CD tracks {} and {} overlap: a track region must end before the next one starts.", k + 1, k + 2));
        }
    }
    for (k, &(a, b)) in spans.iter().enumerate() {
        if b - a < MIN_TRACK_SECTORS as i64 {
            return Err(format!("CD track {} lasts {:.2} s; a CD track lasts 4 seconds at least.", k + 1, (b - a).max(0) as f64 / 75.0));
        }
    }
    let first_number = match mode {
        BurnMode::DiscAtOnce => cd.first_track.max(1),
        BurnMode::TrackAtOnce => 1,
    };
    if first_number as usize + regions.len() - 1 > MAX_TRACKS {
        return Err(format!("Starting at track {first_number}, {} tracks would go past track 99.", regions.len()));
    }
    let upc: String = cd.upc.chars().filter(|c| !c.is_whitespace()).collect();
    if !upc.is_empty() && (upc.len() != 13 || !upc.chars().all(|c| c.is_ascii_digit())) {
        return Err("Project Properties › Audio CD: the UPC / Media Catalog Number has 13 digits (or is left empty).".into());
    }
    let mut notes = Vec::new();
    let origin = spans[0].0;
    let mut tracks = Vec::new();
    for (k, r) in regions.iter().enumerate() {
        let (a, b) = spans[k];
        let end = match (mode, spans.get(k + 1)) {
            (BurnMode::DiscAtOnce, Some(next)) => next.0,
            _ => b,
        };
        let isrc = match r.isrc.trim() {
            "" => String::new(),
            s => isrc_code(s).ok_or_else(|| format!("CD track {}'s ISRC \"{s}\" is not 12 letters and digits (CC-XXX-YY-NNNNN).", k + 1))?,
        };
        let mut indexes: Vec<u32> = tl.cd_indexes.iter().map(|&t| sector_at(t)).filter(|&s| s > a && s < end).map(|s| (s - a) as u32).collect();
        indexes.sort_unstable();
        indexes.dedup();
        if indexes.len() > MAX_INDEXES {
            return Err(format!("CD track {} has {} indexes; a track holds {MAX_INDEXES}.", k + 1, indexes.len()));
        }
        tracks.push(PlanTrack {
            number: first_number + k as u8,
            name: r.name.clone(),
            first: (a - origin) as u32,
            sectors: (end - a) as u32,
            indexes,
            isrc,
            protect: r.protect,
            emphasis: r.emphasis,
        });
    }
    if mode == BurnMode::TrackAtOnce {
        let gaps = spans.windows(2).any(|w| w[1].0 > w[0].1);
        if gaps {
            notes.push("Track-at-Once leaves out the layout's gaps: the drive writes 2 seconds of silence before each track.".into());
        }
        if tracks.iter().any(|t| !t.indexes.is_empty()) {
            notes.push("Track-at-Once writes no CD track indexes (Disc-at-Once does).".into());
        }
        if tracks.iter().any(|t| !t.isrc.is_empty() || t.protect || t.emphasis) || !upc.is_empty() {
            notes.push("Track-at-Once writes no ISRC, UPC, copy protection or emphasis (Disc-at-Once does).".into());
        }
        if cd.first_track > 1 {
            notes.push("Track-at-Once numbers the tracks from 1 (Disc-at-Once starts at Project Properties' first track number).".into());
        }
        for t in &mut tracks {
            t.indexes.clear();
            (t.isrc, t.protect, t.emphasis) = (String::new(), false, false);
        }
    }
    let span = tracks.last().map_or(0, |t| t.first + t.sectors);
    let range = (origin as f64 / 75.0, (origin + span as i64) as f64 / 75.0);
    let plan = BurnPlan { mode, range, tracks, upc: if mode == BurnMode::DiscAtOnce { upc } else { String::new() }, notes };
    if plan.disc_sectors() > DISC_SECTORS {
        return Err(format!("The layout needs {} of disc; an 80-minute CD holds {}.", msf(plan.disc_sectors()), msf(DISC_SECTORS)));
    }
    Ok(plan)
}

// ---- WAV in and out ----

/// Where the samples of a WAV are: (byte offset of the `data` chunk's contents, its length), once its `fmt ` says
/// 44.1 kHz 16-bit stereo PCM. A `data` size of 0 or 0xFFFFFFFF (written while streaming) runs to the end of the file.
pub fn cd_wav_data(r: &mut (impl Read + Seek)) -> Result<(u64, u64), String> {
    let len = r.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    r.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut head = [0u8; 12];
    r.read_exact(&mut head).map_err(|_| "not a WAV file".to_string())?;
    if &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let mut fmt_ok = None;
    for _ in 0..512 {
        let mut ch = [0u8; 8];
        if r.read_exact(&mut ch).is_err() {
            break;
        }
        let size = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as u64;
        let at = r.stream_position().map_err(|e| e.to_string())?;
        match &ch[..4] {
            b"fmt " => {
                let mut f = [0u8; 16];
                r.read_exact(&mut f).map_err(|_| "a short fmt chunk".to_string())?;
                let tag = u16::from_le_bytes([f[0], f[1]]);
                let channels = u16::from_le_bytes([f[2], f[3]]);
                let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                let bits = u16::from_le_bytes([f[14], f[15]]);
                fmt_ok = Some(matches!(tag, 1 | 0xFFFE) && channels == 2 && rate == RATE && bits == 16);
            }
            b"data" => {
                if fmt_ok != Some(true) {
                    return Err("the audio is not 44.1 kHz 16-bit stereo PCM".into());
                }
                let size = if size == 0 || size == 0xFFFF_FFFF { len.saturating_sub(at) } else { size.min(len.saturating_sub(at)) };
                return Ok((at, size));
            }
            _ => {}
        }
        r.seek(SeekFrom::Start(at + size + (size & 1))).map_err(|e| e.to_string())?;
    }
    Err("the WAV file has no audio data".into())
}

/// Cut the rendered `wav` (44.1 kHz 16-bit stereo, the plan's range) into one raw PCM image per track of `plan` in
/// `dir` (`track01.pcm`...): each exactly its sectors long, padded with silence where the render is short. The images.
pub fn write_images(wav: &Path, plan: &BurnPlan, dir: &Path, cancelled: &dyn Fn() -> bool) -> Result<Vec<PathBuf>, String> {
    let mut f = std::fs::File::open(wav).map_err(|e| format!("Cannot read the rendered audio {}: {e}", wav.display()))?;
    let (data, len) = cd_wav_data(&mut f).map_err(|e| format!("The rendered audio {}: {e}", wav.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot make {}: {e}", dir.display()))?;
    let mut out = Vec::new();
    let mut buf = vec![0u8; SECTOR_BYTES * 256];
    for t in &plan.tracks {
        let path = dir.join(format!("track{:02}.pcm", t.number));
        let mut w = std::io::BufWriter::new(std::fs::File::create(&path).map_err(|e| format!("Cannot write {}: {e}", path.display()))?);
        let start = t.first as u64 * SECTOR_BYTES as u64;
        let want = t.sectors as u64 * SECTOR_BYTES as u64;
        let have = len.saturating_sub(start).min(want);
        f.seek(SeekFrom::Start(data + start)).map_err(|e| e.to_string())?;
        let mut left = have;
        while left > 0 {
            if cancelled() {
                return Err("Cancelled".into());
            }
            let n = left.min(buf.len() as u64) as usize;
            f.read_exact(&mut buf[..n]).map_err(|e| format!("Cannot read the rendered audio: {e}"))?;
            w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            left -= n as u64;
        }
        // Silence to the track's end (a render a little short, or an odd last frame).
        let mut pad = want - have;
        buf.fill(0);
        while pad > 0 {
            let n = pad.min(buf.len() as u64) as usize;
            w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            pad -= n as u64;
        }
        w.flush().map_err(|e| e.to_string())?;
        out.push(path);
    }
    Ok(out)
}

/// The 44-byte header of a 44.1 kHz 16-bit stereo PCM WAV holding `data_len` bytes of samples (a ripped track).
pub fn wav_header(data_len: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data_len).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&2u16.to_le_bytes());
    h[24..28].copy_from_slice(&RATE.to_le_bytes());
    h[28..32].copy_from_slice(&(RATE * 4).to_le_bytes());
    h[32..34].copy_from_slice(&4u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_len.to_le_bytes());
    h
}

// ---- A disc's table of contents ----

/// A track of an inserted disc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscTrack {
    pub number: u8,
    /// Its first sector (LBA) and length in sectors.
    pub start: u32,
    pub sectors: u32,
    /// Audio (CD-DA), not data.
    pub audio: bool,
    pub emphasis: bool,
}

impl DiscTrack {
    pub fn seconds(&self) -> f64 {
        self.sectors as f64 / SECTORS_PER_SECOND as f64
    }
}

/// An Enhanced CD's data session starts this many sectors after the audio session's last track ends (its lead-out,
/// lead-in and pregap), so the last audio track is that much shorter than the next start says.
const SESSION_GAP: u32 = 11_400;

/// The tracks of a CDROM_TOC as IOCTL_CDROM_READ_TOC_EX (format TOC, LBA addresses) returns it: a 4-byte header
/// (data length, big-endian, then the first and last track numbers) and 8-byte descriptors (reserved, ADR/Control:
/// Control in the low nibble, bit 2 = data, bit 0 = pre-emphasis; track number; reserved; LBA, big-endian), the
/// lead-out (track 0xAA) last. Each track lasts to the next one's start (the lead-out's for the last).
pub fn parse_toc(buf: &[u8]) -> Result<Vec<DiscTrack>, String> {
    if buf.len() < 4 {
        return Err("the table of contents is empty".into());
    }
    let len = (u16::from_be_bytes([buf[0], buf[1]]) as usize + 2).clamp(4, buf.len());
    let descs: Vec<(u8, u8, u32)> = buf[4..len].chunks_exact(8).map(|d| (d[2], d[1] & 0x0F, u32::from_be_bytes([d[4], d[5], d[6], d[7]]))).collect();
    let Some(&(_, _, lead_out)) = descs.iter().find(|d| d.0 == 0xAA) else {
        return Err("the table of contents has no lead-out".into());
    };
    let mut tracks: Vec<(u8, u8, u32)> = descs.into_iter().filter(|d| (1..=99).contains(&d.0)).collect();
    tracks.sort_by_key(|d| d.2);
    let mut out = Vec::new();
    for (k, &(number, control, start)) in tracks.iter().enumerate() {
        let audio = control & 0x04 == 0;
        let next = tracks.get(k + 1);
        let mut end = next.map_or(lead_out, |n| n.2);
        // The last audio track before a data track of the next session.
        if audio && next.is_some_and(|n| n.1 & 0x04 != 0) && end.saturating_sub(start) > SESSION_GAP {
            end -= SESSION_GAP;
        }
        if end <= start {
            return Err(format!("track {number} of the table of contents has no length"));
        }
        out.push(DiscTrack { number, start, sectors: end - start, audio, emphasis: control & 0x01 != 0 });
    }
    if out.is_empty() {
        return Err("the disc has no tracks".into());
    }
    Ok(out)
}

/// `<dir>\<stem> Track NN.wav`, numbered past the files there (` (2)`, ` (3)`...).
pub fn rip_name(dir: &Path, stem: &str, track: u8, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let base = format!("{stem} Track {track:02}");
    let mut p = dir.join(format!("{base}.wav"));
    let mut n = 2;
    while taken(&p) {
        p = dir.join(format!("{base} ({n}).wav"));
        n += 1;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::CdTrack;

    fn tl(regions: &[(f64, f64)], indexes: &[f64]) -> Timeline {
        let mut tl = crate::project::Project::new("t").timeline;
        tl.cd_tracks =
            regions.iter().enumerate().map(|(k, &(start, end))| CdTrack { start, end, name: format!("T{}", k + 1), ..Default::default() }).collect();
        tl.cd_indexes = indexes.to_vec();
        tl
    }

    /// Disc-at-Once: tracks in sectors from the first region, each running to the next one's start (its gap belongs to
    /// it), indexes inside a track as offsets, the first track number and UPC from Project Properties; ISRC, protection
    /// and emphasis carried.
    #[test]
    fn disc_at_once_plan() {
        let mut t = tl(&[(12.0, 20.0), (2.0, 10.0), (21.5, 30.0)], &[5.0, 25.0, 12.0, 1.0]);
        t.cd_tracks[0].isrc = "us-rc1-76-07839".into();
        (t.cd_tracks[2].protect, t.cd_tracks[2].emphasis) = (true, true);
        let cd = AudioCdSettings { upc: "0123456789012".into(), first_track: 3 };
        let p = plan(&t, &cd, BurnMode::DiscAtOnce).unwrap();
        assert_eq!(p.range, (2.0, 30.0));
        let rows: Vec<_> = p.tracks.iter().map(|t| (t.number, t.first, t.sectors, t.indexes.clone())).collect();
        // 2-10 (+ the gap to 12), 12-20 (+ the gap to 21.5), 21.5-30; the index at 12 is a track start, at 1 outside.
        // 21.5 s is sector 1612.5, rounded to 1613.
        assert_eq!(rows, [(3, 0, 750, vec![225]), (4, 750, 713, vec![]), (5, 1463, 637, vec![262])]);
        assert_eq!((p.tracks[1].isrc.as_str(), p.tracks[2].protect, p.tracks[2].emphasis), ("USRC17607839", true, true));
        assert_eq!((p.upc.as_str(), p.span_sectors(), p.disc_sectors()), ("0123456789012", 2100, 2100 + 150));
        assert!(p.notes.is_empty());
    }

    /// Track-at-Once: each region alone (no gaps, indexes, ISRC, UPC, flags), numbered from 1, and the plan says what
    /// it leaves out; the drive's 2 s per track count against the disc.
    #[test]
    fn track_at_once_plan() {
        let mut t = tl(&[(2.0, 10.0), (12.0, 20.0)], &[5.0]);
        t.cd_tracks[1].isrc = "USRC17607839".into();
        let cd = AudioCdSettings { upc: String::new(), first_track: 3 };
        let p = plan(&t, &cd, BurnMode::TrackAtOnce).unwrap();
        let rows: Vec<_> = p.tracks.iter().map(|t| (t.number, t.first, t.sectors, t.indexes.len(), t.isrc.is_empty())).collect();
        assert_eq!(rows, [(1, 0, 600, 0, true), (2, 750, 600, 0, true)]);
        assert_eq!((p.range, p.disc_sectors()), ((2.0, 20.0), 1200 + 300));
        assert_eq!(p.notes.len(), 4, "{:?}", p.notes);
    }

    /// What a layout cannot burn says why.
    #[test]
    fn plans_that_cannot_burn() {
        let cd = AudioCdSettings::default();
        let err = |t: &Timeline, cd: &AudioCdSettings| plan(t, cd, BurnMode::DiscAtOnce).unwrap_err();
        assert!(err(&tl(&[], &[]), &cd).contains("no Audio CD track regions"));
        assert!(err(&tl(&[(0.0, 10.0), (9.0, 20.0)], &[]), &cd).contains("tracks 1 and 2 overlap"));
        assert!(err(&tl(&[(0.0, 10.0), (11.0, 14.0)], &[]), &cd).contains("track 2 lasts 3.00 s"));
        assert!(err(&tl(&[(0.0, 4.0 * 3600.0)], &[]), &cd).contains("80-minute CD"));
        let mut t = tl(&[(0.0, 10.0)], &[]);
        t.cd_tracks[0].isrc = "SHORT".into();
        assert!(err(&t, &cd).contains("ISRC \"SHORT\""));
        assert!(err(&tl(&[(0.0, 10.0)], &[]), &AudioCdSettings { upc: "12345".into(), first_track: 1 }).contains("13 digits"));
        let many: Vec<(f64, f64)> = (0..100).map(|k| (k as f64 * 5.0, k as f64 * 5.0 + 4.0)).collect();
        assert!(err(&tl(&many, &[]), &cd).contains("a CD holds 99"));
        assert!(err(&tl(&many[..10], &[]), &AudioCdSettings { upc: String::new(), first_track: 95 }).contains("past track 99"));
        assert!(plan(&tl(&many[..10], &[]), &cd, BurnMode::DiscAtOnce).is_ok());
    }

    /// The render cut into per-track images: sector-exact, from each track's first sector, padded with silence where the
    /// render is short; a WAV that is not 44.1 kHz 16-bit stereo is refused.
    #[test]
    fn images_cut_from_the_render() {
        let dir = std::env::temp_dir().join("milan-agent").join("r59").join(format!("images-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = plan(&tl(&[(0.0, 4.0), (6.0, 10.0)], &[]), &AudioCdSettings::default(), BurnMode::TrackAtOnce).unwrap();
        // 9.9 s of audio (short of 10), a ramp of bytes so every place is recognisable; a LIST chunk before the data.
        let samples: Vec<u8> = (0..(9.9 * 44_100.0) as usize * 4).map(|i| (i % 251) as u8).collect();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF\0\0\0\0WAVE");
        wav.extend_from_slice(&wav_header(0)[12..36]);
        wav.extend_from_slice(b"LIST\x05\0\0\0abcde\0");
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples.len() as u32).to_le_bytes());
        wav.extend_from_slice(&samples);
        let src = dir.join("disc.wav");
        std::fs::write(&src, &wav).unwrap();
        let images = write_images(&src, &p, &dir, &|| false).unwrap();
        let a = std::fs::read(&images[0]).unwrap();
        let b = std::fs::read(&images[1]).unwrap();
        assert_eq!((a.len(), b.len()), (300 * SECTOR_BYTES, 300 * SECTOR_BYTES));
        assert_eq!(a[..], samples[..a.len()]);
        let at = 450 * SECTOR_BYTES;
        let have = samples.len() - at;
        assert_eq!(b[..have], samples[at..]);
        assert!(b[have..].iter().all(|&x| x == 0), "padded with silence");
        // 48 kHz is refused.
        let mut bad = wav.clone();
        bad[24..28].copy_from_slice(&48_000u32.to_le_bytes());
        std::fs::write(&src, &bad).unwrap();
        assert!(write_images(&src, &p, &dir, &|| false).unwrap_err().contains("44.1 kHz"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A ripped track's header: 44.1 kHz 16-bit stereo, sizes from the data length; `cd_wav_data` reads it back.
    #[test]
    fn wav_header_round_trips() {
        let mut w = wav_header(2352 * 2).to_vec();
        w.extend(std::iter::repeat_n(7u8, 2352 * 2));
        assert_eq!((&w[..4], u32::from_le_bytes([w[4], w[5], w[6], w[7]])), (&b"RIFF"[..], 36 + 4704));
        assert_eq!(cd_wav_data(&mut std::io::Cursor::new(&w)).unwrap(), (44, 4704));
        assert_eq!((msf(0), msf(75 * 61 + 74)), ("0:00.00".to_string(), "1:01.74".to_string()));
    }

    fn toc(entries: &[(u8, u8, u32)]) -> Vec<u8> {
        let mut b = vec![0, 0, entries[0].0, entries[entries.len() - 2].0];
        for &(n, control, lba) in entries {
            b.extend_from_slice(&[0, 0x10 | control, n, 0]);
            b.extend_from_slice(&lba.to_be_bytes());
        }
        let len = (b.len() - 2) as u16;
        b[..2].copy_from_slice(&len.to_be_bytes());
        b
    }

    /// A table of contents: lengths to the next track (the lead-out for the last), data tracks and pre-emphasis
    /// flagged, an Enhanced CD's last audio track short of the data session; empty or broken ones are refused.
    #[test]
    fn toc_parses_into_tracks() {
        let t = parse_toc(&toc(&[(1, 0, 0), (2, 1, 15_000), (3, 0, 30_000), (0xAA, 0, 45_000)])).unwrap();
        let rows: Vec<_> = t.iter().map(|t| (t.number, t.start, t.sectors, t.audio, t.emphasis)).collect();
        assert_eq!(rows, [(1, 0, 15_000, true, false), (2, 15_000, 15_000, true, true), (3, 30_000, 15_000, true, false)]);
        assert_eq!(t[0].seconds(), 200.0);
        let enhanced = parse_toc(&toc(&[(1, 0, 0), (2, 4, 30_000), (0xAA, 4, 40_000)])).unwrap();
        assert_eq!((enhanced[0].sectors, enhanced[1].audio), (30_000 - 11_400, false));
        assert!(parse_toc(&[]).is_err() && parse_toc(&toc(&[(1, 0, 0), (2, 0, 10)])).is_err());
        // Trailing bytes past the stated length are ignored.
        let mut padded = toc(&[(1, 0, 0), (0xAA, 0, 900)]);
        padded.extend_from_slice(&[0xFF; 16]);
        assert_eq!(parse_toc(&padded).unwrap()[0].sectors, 900);
    }

    /// A drive that answers with a header whose data length is under the header's own (0 or 1: no descriptors) gets an
    /// error, not a panic.
    #[test]
    fn toc_with_a_short_data_length_is_refused() {
        for head in [[0u8, 0, 1, 1], [0, 1, 1, 1]] {
            let mut b = head.to_vec();
            b.extend_from_slice(&[0, 0x10, 0xAA, 0, 0, 0, 3, 0x84]);
            assert!(parse_toc(&b).is_err(), "{head:?}");
        }
    }

    #[test]
    fn rip_names_count_past_files() {
        let dir = Path::new(r"C:\Music");
        let taken = |p: &Path| p.file_name().is_some_and(|n| n == "Audio CD Track 03.wav" || n == "Audio CD Track 03 (2).wav");
        assert_eq!(rip_name(dir, "Audio CD", 3, taken), dir.join("Audio CD Track 03 (3).wav"));
        assert_eq!(rip_name(dir, "Audio CD", 4, taken), dir.join("Audio CD Track 04.wav"));
    }
}
