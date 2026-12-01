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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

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
