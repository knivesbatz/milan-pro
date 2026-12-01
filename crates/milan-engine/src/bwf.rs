//! R57: File › Import › Broadcast Wave Format: the time reference of a Broadcast Wave file (EBU Tech 3285), read from
//! its `bext` chunk. `TimeReference` counts samples since midnight at the file's sample rate (its `fmt ` chunk), so a
//! file recorded at 01:00:10 has 3610 x rate there; `edit::place_broadcast_wave` puts the file at that time of the
//! ruler. RIFF and RF64 files are read chunk by chunk (the data is skipped, never read).
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Where `TimeReference` (two little-endian u32s, low first) sits in the `bext` chunk: after Description (256 bytes),
/// Originator (32), OriginatorReference (32), OriginationDate (10) and OriginationTime (8).
const TIME_REFERENCE: usize = 338;

/// The `bext` time reference of the WAV `r` reads, in seconds since midnight; None for a file that is not a RIFF/RF64
/// WAVE, or has no `bext` chunk or `fmt ` sample rate.
pub fn time_reference_of(r: &mut (impl Read + Seek)) -> Option<f64> {
    let mut head = [0u8; 12];
    r.read_exact(&mut head).ok()?;
    if !matches!(&head[..4], b"RIFF" | b"RF64" | b"BW64") || &head[8..12] != b"WAVE" {
        return None;
    }
    let (mut rate, mut samples) = (None, None);
    // A few hundred chunks at most: a damaged size cannot loop for ever.
    for _ in 0..512 {
        let mut ch = [0u8; 8];
        if r.read_exact(&mut ch).is_err() {
            break;
        }
        let size = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as u64;
        match &ch[..4] {
            b"fmt " if size >= 8 => {
                let mut f = [0u8; 8];
                r.read_exact(&mut f).ok()?;
                rate = Some(u32::from_le_bytes([f[4], f[5], f[6], f[7]])).filter(|r| *r > 0);
                r.seek(SeekFrom::Current(size as i64 - 8)).ok()?;
            }
            b"bext" if size >= (TIME_REFERENCE + 8) as u64 => {
                let mut b = vec![0u8; TIME_REFERENCE + 8];
                r.read_exact(&mut b).ok()?;
                let lo = u32::from_le_bytes(b[TIME_REFERENCE..TIME_REFERENCE + 4].try_into().ok()?) as u64;
                let hi = u32::from_le_bytes(b[TIME_REFERENCE + 4..TIME_REFERENCE + 8].try_into().ok()?) as u64;
                samples = Some(hi << 32 | lo);
                r.seek(SeekFrom::Current(size as i64 - b.len() as i64)).ok()?;
            }
            // RF64's data chunk says 0xFFFFFFFF (its size is in ds64): nothing after it is needed then.
            b"data" if size == u32::MAX as u64 => break,
            _ => {
                r.seek(SeekFrom::Current(size as i64)).ok()?;
            }
        }
        if size % 2 == 1 {
            r.seek(SeekFrom::Current(1)).ok()?;
        }
        if let (Some(rate), Some(s)) = (rate, samples) {
            return Some(s as f64 / rate as f64);
        }
    }
    Some(samples? as f64 / rate? as f64)
}

/// The `bext` time reference of the file at `path`, in seconds since midnight (see `time_reference_of`).
pub fn time_reference(path: &Path) -> Option<f64> {
    let mut f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    time_reference_of(&mut f)
}

/// A WAV file's media markers and regions (VEGAS's media markers and regions; FFmpeg reads the cue points as chapters
/// but not the regions' lengths): cue points
/// from its `cue ` chunk, named by the `labl` notes of its `LIST adtl` chunk; a cue point an `ltxt` note gives a sample
/// length is a region. Markers are (seconds, name) and regions (start, end, name), each in time order.
pub type Cues = (Vec<(f64, String)>, Vec<(f64, f64, String)>);

/// The cue points of the WAV `r` reads (see `Cues`); None for a file that is not a RIFF/RF64 WAVE or has no `fmt `
/// sample rate. A cue point's position is its `dwSampleOffset` (the sample in the data chunk, as Sound Forge and
/// VEGAS write it); RF64's data size comes from its `ds64` chunk.
pub fn cues_of(r: &mut (impl Read + Seek)) -> Option<Cues> {
    let mut head = [0u8; 12];
    r.read_exact(&mut head).ok()?;
    if !matches!(&head[..4], b"RIFF" | b"RF64" | b"BW64") || &head[8..12] != b"WAVE" {
        return None;
    }
    let u32_at = |b: &[u8], i: usize| b.get(i..i + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let text = |b: &[u8]| String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or_default()).trim().to_string();
    let (mut rate, mut data64) = (None, None);
    let mut points: Vec<(u32, u64)> = Vec::new(); // (id, sample)
    let (mut labels, mut lengths): (Vec<(u32, String)>, Vec<(u32, u64, String)>) = (Vec::new(), Vec::new());
    for _ in 0..512 {
        let mut ch = [0u8; 8];
        if r.read_exact(&mut ch).is_err() {
            break;
        }
        let mut size = u32_at(&ch, 4) as u64;
        match &ch[..4] {
            b"fmt " => rate = read(r, size).map(|b| u32_at(&b, 4)).filter(|r| *r > 0),
            b"ds64" => data64 = read(r, size).and_then(|b| Some(u64::from_le_bytes(b.get(8..16)?.try_into().ok()?))),
            b"cue " => {
                let b = read(r, size)?;
                let n = u32_at(&b, 0) as usize;
                points =
                    (0..n).filter(|k| 4 + 24 * (k + 1) <= b.len()).map(|k| (u32_at(&b, 4 + 24 * k), u32_at(&b, 4 + 24 * k + 20) as u64)).collect();
            }
            b"LIST" => {
                let b = read(r, size)?;
                if b.get(..4) == Some(b"adtl") {
                    let mut i = 4;
                    while i + 8 <= b.len() {
                        let (id, len) = (&b[i..i + 4], u32_at(&b, i + 4) as usize);
                        let body = &b[i + 8..(i + 8 + len).min(b.len())];
                        match id {
                            b"labl" if body.len() >= 4 => labels.push((u32_at(body, 0), text(&body[4..]))),
                            b"ltxt" if body.len() >= 8 => {
                                lengths.push((u32_at(body, 0), u32_at(body, 4) as u64, text(body.get(20..).unwrap_or_default())))
                            }
                            _ => {}
                        }
                        i += 8 + len + len % 2;
                    }
                }
            }
            id => {
                if id == b"data" && size == u32::MAX as u64 {
                    size = data64?;
                }
                r.seek(SeekFrom::Current(size as i64)).ok()?;
            }
        }
        if size % 2 == 1 {
            r.seek(SeekFrom::Current(1)).ok()?;
        }
    }
    let rate = rate? as f64;
    let (mut markers, mut regions) = (Vec::new(), Vec::new());
    for (id, at) in points {
        let name = labels.iter().find(|l| l.0 == id).map(|l| l.1.clone());
        match lengths.iter().find(|l| l.0 == id && l.1 > 0) {
            Some((_, len, txt)) => regions.push((at as f64 / rate, (at + len) as f64 / rate, name.unwrap_or_else(|| txt.clone()))),
            None => markers.push((at as f64 / rate, name.unwrap_or_default())),
        }
    }
    markers.sort_by(|a, b| a.0.total_cmp(&b.0));
    regions.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some((markers, regions))
}

/// A chunk's body (small ones only: a damaged size cannot ask for gigabytes).
fn read(r: &mut impl Read, size: u64) -> Option<Vec<u8>> {
    if size > 1 << 24 {
        return None;
    }
    let mut b = vec![0u8; size as usize];
    r.read_exact(&mut b).ok()?;
    Some(b)
}

/// The cue points of the WAV file at `path` (see `cues_of`); None when it cannot be read as one.
pub fn cues(path: &Path) -> Option<Cues> {
    let mut f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    cues_of(&mut f)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// A RIFF chunk: id, little-endian size, body and its pad byte.
    fn chunk(id: &[u8], body: Vec<u8>) -> Vec<u8> {
        let mut c = id.to_vec();
        c.extend((body.len() as u32).to_le_bytes());
        let odd = body.len() % 2 == 1;
        c.extend(body);
        if odd {
            c.push(0);
        }
        c
    }

    /// A 48 kHz stereo WAV of 1 s with cue points 1 (0.25 s, "Verse"), 2 (0.5 s, a 0.25 s region "Chorus") and 3
    /// (0.75 s, unnamed), the cue list after the data (as Sound Forge writes it) or before it.
    pub(crate) fn cue_wav(after: bool) -> Vec<u8> {
        let mut fmt = vec![1, 0, 2, 0];
        fmt.extend(48_000u32.to_le_bytes());
        fmt.extend((48_000u32 * 4).to_le_bytes());
        fmt.extend([4, 0, 16, 0]);
        let mut cue = 3u32.to_le_bytes().to_vec();
        for (id, at) in [(1u32, 12_000u32), (2, 24_000), (3, 36_000)] {
            cue.extend(id.to_le_bytes());
            cue.extend(at.to_le_bytes()); // dwPosition
            cue.extend(b"data");
            cue.extend([0u8; 8]); // chunk and block start
            cue.extend(at.to_le_bytes()); // dwSampleOffset
        }
        let mut adtl = b"adtl".to_vec();
        let mut labl = |id: u32, name: &str| {
            let mut b = id.to_le_bytes().to_vec();
            b.extend(name.as_bytes());
            b.push(0);
            adtl.extend(chunk(b"labl", b));
        };
        labl(1, "Verse");
        labl(2, "Chorus");
        let mut ltxt = 2u32.to_le_bytes().to_vec();
        ltxt.extend(12_000u32.to_le_bytes());
        ltxt.extend(b"rgn ");
        ltxt.extend([0u8; 8]);
        adtl.extend(chunk(b"ltxt", ltxt));
        let mut body = b"WAVE".to_vec();
        body.extend(chunk(b"fmt ", fmt));
        let tail = [chunk(b"cue ", cue), chunk(b"LIST", adtl)].concat();
        if !after {
            body.extend(&tail);
        }
        body.extend(chunk(b"data", vec![0u8; 4 * 48_000]));
        if after {
            body.extend(&tail);
        }
        let mut f = b"RIFF".to_vec();
        f.extend((body.len() as u32).to_le_bytes());
        f.extend(body);
        f
    }

    /// Cue points are markers named by their labels; one with a length is a region; before or after the data.
    #[test]
    fn wav_cue_points_are_markers_and_regions() {
        for after in [true, false] {
            let (markers, regions) = cues_of(&mut Cursor::new(cue_wav(after))).expect("a WAV");
            assert_eq!(markers, [(0.25, "Verse".to_string()), (0.75, String::new())]);
            assert_eq!(regions, [(0.5, 0.75, "Chorus".to_string())]);
        }
        assert_eq!(cues_of(&mut Cursor::new(b"OggS\0\0\0\0WAVE".to_vec())), None);
        assert_eq!(cues(Path::new("no such file.wav")), None);
    }

    /// A WAVE file: `bext` before or after the data, with `samples` as its time reference.
    fn wav(rate: u32, samples: u64, bext_first: bool, odd_chunk: bool) -> Vec<u8> {
        let chunk = |id: &[u8], body: Vec<u8>| {
            let mut c = id.to_vec();
            c.extend((body.len() as u32).to_le_bytes());
            let odd = body.len() % 2 == 1;
            c.extend(body);
            if odd {
                c.push(0);
            }
            c
        };
        let mut fmt = vec![1, 0, 2, 0];
        fmt.extend(rate.to_le_bytes());
        fmt.extend((rate * 4).to_le_bytes());
        fmt.extend([4, 0, 16, 0]);
        let mut bext = vec![0u8; 602];
        bext[..9].copy_from_slice(b"Scene 12A");
        bext[TIME_REFERENCE..TIME_REFERENCE + 8].copy_from_slice(&samples.to_le_bytes());
        let data = chunk(b"data", vec![0u8; 4 * 100]);
        let mut body = b"WAVE".to_vec();
        body.extend(chunk(b"fmt ", fmt));
        if odd_chunk {
            body.extend(chunk(b"iXML", b"<x/>\n".to_vec())); // 5 bytes and its pad
        }
        let bext = chunk(b"bext", bext);
        if bext_first {
            body.extend(bext);
            body.extend(data);
        } else {
            body.extend(data);
            body.extend(bext);
        }
        let mut f = b"RIFF".to_vec();
        f.extend((body.len() as u32).to_le_bytes());
        f.extend(body);
        f
    }

    /// The time reference wherever the chunk is, past an odd-sized chunk; none without `bext` or in another format.
    #[test]
    fn reads_the_bext_time_reference() {
        let at = |b: Vec<u8>| time_reference_of(&mut Cursor::new(b));
        // 01:00:10 at 48 kHz.
        assert_eq!(at(wav(48_000, 3610 * 48_000, true, false)), Some(3610.0));
        assert_eq!(at(wav(44_100, 44_100 * 7 / 2, false, true)), Some(3.5));
        // Past 2^32 samples (a day at 48 kHz is 4.1e9): the high word counts.
        assert_eq!(at(wav(96_000, 86_000 * 96_000, true, true)), Some(86_000.0));
        let mut plain = wav(48_000, 0, true, false);
        plain[12 + 24..12 + 28].copy_from_slice(b"junk"); // bext renamed
        assert_eq!(at(plain), None);
        assert_eq!(at(b"OggS\0\0\0\0WAVE".to_vec()), None);
        assert_eq!(time_reference(Path::new("no such file.wav")), None);
    }
}
