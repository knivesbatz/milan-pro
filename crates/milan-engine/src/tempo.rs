//! R57: Tempo Detection (VEGAS 23's Project Media command) and Beat Detection (its event command). The sound is decoded
//! to mono at 22.05 kHz and reduced, as it streams in, to an onset envelope: in hops of 128 samples (5.8 ms), the
//! rise in log energy of three bands (below about 200 Hz, the whole signal and its first difference, which leans on
//! the highs), each rectified and summed less its local mean. The envelope's autocorrelation, weighted towards 120 bpm
//! (a log-Gaussian an octave and a half wide, as Ellis's beat tracker weights it) so a pulse is not taken at half or
//! double its tempo, picks the beat period between 50 and 220 bpm; the phase is the one whose comb of beats collects
//! the most onset; each beat is then moved to the strongest onset near it, and the tempo is the least-squares slope of
//! the beats found. A steady pulse is found to a few thousandths of a beat per minute; music without a steady pulse
//! gets the strongest periodicity there is.
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// The rate the sound is analysed at, and the onset envelope's hop.
pub const RATE: u32 = 22_050;
const HOP: usize = 128;
/// The tempo range searched (beats per minute) and the weighting's centre and width (octaves).
const MIN_BPM: f64 = 50.0;
const MAX_BPM: f64 = 220.0;
const CENTRE_BPM: f64 = 120.0;
const WIDTH_OCTAVES: f64 = 1.5;

/// The onset envelope of a sound fed to it in pieces: one value per hop.
#[derive(Default)]
pub struct Onsets {
    /// The one-pole low-pass state, the previous sample (for the difference), and the hop's sums of squares.
    lp: f32,
    prev: f32,
    sums: [f64; 3],
    n: usize,
    last: Option<[f64; 3]>,
    pub env: Vec<f32>,
}

impl Onsets {
    /// Feed mono samples at `RATE`.
    pub fn feed(&mut self, pcm: &[f32]) {
        // About 200 Hz at 22.05 kHz.
        const A: f32 = 0.055;
        for &x in pcm {
            let x = if x.is_finite() { x } else { 0.0 };
            self.lp += A * (x - self.lp);
            let d = x - self.prev;
            self.prev = x;
            for (s, v) in self.sums.iter_mut().zip([self.lp, x, d]) {
                *s += (v * v) as f64;
            }
            self.n += 1;
            if self.n == HOP {
                let e = self.sums.map(|s| (s / HOP as f64 + 1e-10).ln());
                let rise = self.last.map_or(0.0, |l| (0..3).map(|k| (e[k] - l[k]).max(0.0)).sum::<f64>());
                self.env.push(rise as f32);
                (self.last, self.sums, self.n) = (Some(e), [0.0; 3], 0);
            }
        }
    }

    /// The envelope less its local mean (about a second), rectified: what stands out of its surroundings.
    fn finish(&self) -> Vec<f64> {
        let e: Vec<f64> = self.env.iter().map(|&v| v as f64).collect();
        let w = (RATE as usize / HOP).max(1);
        let mut pre = vec![0.0; e.len() + 1];
        for (i, v) in e.iter().enumerate() {
            pre[i + 1] = pre[i] + v;
        }
        (0..e.len())
            .map(|i| {
                let (a, b) = (i.saturating_sub(w / 2), (i + w / 2 + 1).min(e.len()));
                (e[i] - (pre[b] - pre[a]) / (b - a) as f64).max(0.0)
            })
            .collect()
    }
}

/// Envelope frames per second.
fn frame_rate() -> f64 {
    RATE as f64 / HOP as f64
}

/// The tempo (beats per minute) and the beats (seconds from the start) of a sound whose onset envelope is `o`; None
/// when it is too short (under four beats at the slowest tempo) or silent.
pub fn detect(o: &Onsets) -> Option<(f64, Vec<f64>)> {
    let env = o.finish();
    let fr = frame_rate();
    let (lo, hi) = ((fr * 60.0 / MAX_BPM).floor() as usize, (fr * 60.0 / MIN_BPM).ceil() as usize);
    if env.len() < 4 * hi || env.iter().all(|v| *v <= 0.0) {
        return None;
    }
    // Autocorrelation over the lags of the tempo range, each lag's mean product.
    let ac = |l: usize| env.iter().zip(&env[l..]).map(|(a, b)| a * b).sum::<f64>() / (env.len() - l) as f64;
    let r: Vec<f64> = (0..=hi + 1).map(|l| if l >= lo.saturating_sub(1) { ac(l) } else { 0.0 }).collect();
    let centre = fr * 60.0 / CENTRE_BPM;
    let weight = |l: f64| (-0.5 * ((l / centre).log2() / WIDTH_OCTAVES).powi(2)).exp();
    let mut best = (lo..=hi).max_by(|&a, &b| (r[a] * weight(a as f64)).total_cmp(&(r[b] * weight(b as f64))))?;
    if r[best] <= 0.0 {
        return None;
    }
    // A pulse is as periodic at twice its period: when half the period found is about as strong, the pulse is that.
    loop {
        let half = best / 2;
        let Some(h) = (half.saturating_sub(1)..=half + 1).filter(|&l| l >= lo && l > 0).max_by(|&a, &b| r[a].total_cmp(&r[b])) else { break };
        if r[h] < 0.7 * r[best] {
            break;
        }
        best = h;
    }
    // Between lags: the parabola through the peak and its neighbours.
    let (y0, y1, y2) = (r[best - 1], r[best], r[best + 1]);
    let den = y0 - 2.0 * y1 + y2;
    let period = best as f64 + if den.abs() > 1e-12 { (0.5 * (y0 - y2) / den).clamp(-0.5, 0.5) } else { 0.0 };
    // The envelope between frames, linearly.
    let at = |x: f64| {
        let i = x.floor() as usize;
        let f = x - i as f64;
        env.get(i).copied().unwrap_or(0.0) * (1.0 - f) + env.get(i + 1).copied().unwrap_or(0.0) * f
    };
    // The phase whose comb of beats collects the most onset, in quarter frames.
    let combs = (0..(period * 4.0).ceil() as usize).map(|k| k as f64 / 4.0);
    let comb = |ph: f64| (0..).map(|k| ph + k as f64 * period).take_while(|x| *x < env.len() as f64).map(at).sum::<f64>();
    let phase = combs.max_by(|a, b| comb(*a).total_cmp(&comb(*b)))?;
    // Each beat moves to the strongest onset within a tenth of a period (when there is one), between frames by a
    // parabola; frame i is the hop [i, i + 1) and its onset at its middle.
    let reach = (period * 0.1).round().max(1.0) as i64;
    let floor = env.iter().copied().fold(0.0, f64::max) * 0.05;
    // (beat number, time in seconds, found on an onset).
    let mut found: Vec<(f64, f64, bool)> = Vec::new();
    let mut x = phase;
    while x < env.len() as f64 {
        let c = x.round() as i64;
        let (a, b) = ((c - reach).max(0) as usize, ((c + reach) as usize).min(env.len() - 1));
        let peak = (a..=b).max_by(|&p, &q| env[p].total_cmp(&env[q])).filter(|&p| env[p] > floor);
        let t = match peak {
            Some(p) if p > 0 && p + 1 < env.len() => {
                let (y0, y1, y2) = (env[p - 1], env[p], env[p + 1]);
                let den = y0 - 2.0 * y1 + y2;
                p as f64 + if den.abs() > 1e-12 { (0.5 * (y0 - y2) / den).clamp(-0.5, 0.5) } else { 0.0 }
            }
            Some(p) => p as f64,
            None => x,
        };
        found.push((found.len() as f64, (t + 0.5) / fr, peak.is_some()));
        x += period;
    }
    // The tempo: the least-squares line through the beats found on onsets (time over beat number); a beat in a rest
    // goes on that line.
    let on: Vec<(f64, f64)> = found.iter().filter(|b| b.2).map(|b| (b.0, b.1)).collect();
    let n = on.len() as f64;
    let (mk, mt) = (on.iter().map(|b| b.0).sum::<f64>() / n.max(1.0), on.iter().map(|b| b.1).sum::<f64>() / n.max(1.0));
    let (sxy, sxx) = on.iter().fold((0.0, 0.0), |(sxy, sxx), (k, t)| (sxy + (k - mk) * (t - mt), sxx + (k - mk).powi(2)));
    let slope = if n >= 2.0 && sxx > 0.0 && sxy > 0.0 { sxy / sxx } else { period / fr };
    let bpm = 60.0 / slope;
    let beats: Vec<f64> = found.iter().map(|&(k, t, hit)| if hit || n < 2.0 { t } else { mt + (k - mk) * slope }).collect();
    Some(((bpm * 100.0).round() / 100.0, beats))
}

/// Tempo Detection of audio stream `stream` of `path` (or a subclip's `span` of it: start, length): the tempo and the
/// beats in seconds from the file's start. `cancel` stops it.
pub fn detect_file(path: &Path, stream: u32, span: Option<(f64, f64)>, cancel: &AtomicBool) -> Result<(f64, Vec<f64>), String> {
    let mut cmd = crate::proc::ffmpeg();
    cmd.args(["-v", "error"]);
    if let Some((start, len)) = span {
        cmd.args(["-ss", &format!("{start:.6}"), "-t", &format!("{len:.6}")]);
    }
    cmd.arg("-i").arg(path).args(["-vn", "-map", &format!("0:a:{stream}"), "-ac", "1", "-ar", &RATE.to_string(), "-f", "f32le", "-"]);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = crate::proc::spawn(&mut cmd).map_err(|e| crate::proc::tool_error(&e, "ffmpeg"))?;
    crate::proc::below_normal(&child);
    let mut err = child.stderr.take().expect("piped stderr");
    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let mut out = child.stdout.take().expect("piped stdout");
    let mut onsets = Onsets::default();
    let mut bytes = vec![0u8; 16_384];
    let mut have = 0usize;
    loop {
        if cancel.load(Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("cancelled".into());
        }
        let n = match out.read(&mut bytes[have..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        have += n;
        let whole = have - have % 4;
        let pcm: Vec<f32> = bytes[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        onsets.feed(&pcm);
        bytes.copy_within(whole..have, 0);
        have -= whole;
    }
    drop(out);
    let ok = child.wait().is_ok_and(|s| s.success());
    let errors = errors.join().unwrap_or_default();
    if !ok {
        let why = errors.lines().find(|l| !l.trim().is_empty()).unwrap_or("no audio was decoded").trim().to_string();
        return Err(format!("the audio could not be read: {why}"));
    }
    let (bpm, beats) = detect(&onsets).ok_or("no steady beat was found (too short or silent)")?;
    let start = span.map_or(0.0, |s| s.0);
    Ok((bpm, beats.into_iter().map(|b| b + start).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click track: a 2 ms burst of a 3 kHz tone, decaying, at each beat of `bpm` from `first` seconds, over `len`
    /// seconds of quiet noise; every fourth click louder (a downbeat).
    fn clicks(bpm: f64, first: f64, len: f64) -> (Vec<f32>, Vec<f64>) {
        let n = (len * RATE as f64) as usize;
        let mut seed = 0x2545_f491u32;
        let mut pcm: Vec<f32> = (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as f32 / u32::MAX as f32 - 0.5) * 0.002
            })
            .collect();
        let mut times = Vec::new();
        let mut t = first;
        let mut k = 0;
        while t < len - 0.05 {
            times.push(t);
            let at = (t * RATE as f64).round() as usize;
            let amp = if k % 4 == 0 { 0.9 } else { 0.5 };
            for i in 0..(0.03 * RATE as f64) as usize {
                let s = i as f32 / RATE as f32;
                if let Some(v) = pcm.get_mut(at + i) {
                    *v += amp * (s * 3000.0 * std::f32::consts::TAU).sin() * (-s / 0.004).exp();
                }
            }
            t += 60.0 / bpm;
            k += 1;
        }
        (pcm, times)
    }

    fn run(pcm: &[f32]) -> Option<(f64, Vec<f64>)> {
        let mut o = Onsets::default();
        // Fed in uneven pieces, as a pipe delivers it.
        for piece in pcm.chunks(4099) {
            o.feed(piece);
        }
        detect(&o)
    }

    /// A synthetic click track's tempo and beats: 120, 93 and 174 bpm, each within 0.05 bpm, every beat within 12 ms.
    #[test]
    fn a_click_track_gives_its_tempo_and_beats() {
        for (bpm, first) in [(120.0, 0.25), (93.0, 0.61), (174.0, 0.1)] {
            let (pcm, times) = clicks(bpm, first, 30.0);
            let (got, beats) = run(&pcm).expect("a tempo");
            assert!((got - bpm).abs() < 0.05, "{bpm} bpm read as {got}");
            assert!(beats.len().abs_diff(times.len()) <= 1, "{bpm}: {} beats for {} clicks", beats.len(), times.len());
            for t in &times {
                let near = beats.iter().map(|b| (b - t).abs()).fold(f64::INFINITY, f64::min);
                assert!(near < 0.012, "{bpm} bpm: the click at {t:.3} s is {near:.4} s from a beat");
            }
        }
    }

    /// Through FFmpeg: a 16-bit WAV of a 128 bpm click track (a subclip's span of it too, whose beats keep their file
    /// times). cargo test --release -p milan-engine tempo_of_a_file -- --ignored
    #[test]
    #[ignore]
    fn tempo_of_a_file() {
        let (pcm, times) = clicks(128.0, 0.5, 20.0);
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + 2 * pcm.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(RATE.to_le_bytes());
        wav.extend((2 * RATE).to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend((2 * pcm.len() as u32).to_le_bytes());
        wav.extend(pcm.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
        let path = std::env::temp_dir().join(format!("milan-tempo-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        let cancel = AtomicBool::new(false);
        let whole = detect_file(&path, 0, None, &cancel);
        let part = detect_file(&path, 0, Some((5.0, 12.0)), &cancel);
        std::fs::remove_file(&path).unwrap();
        let (bpm, beats) = whole.unwrap();
        assert!((bpm - 128.0).abs() < 0.05 && beats.len().abs_diff(times.len()) <= 1, "{bpm} {}", beats.len());
        let (bpm, beats) = part.unwrap();
        assert!((bpm - 128.0).abs() < 0.1, "{bpm}");
        let near = |b: f64| times.iter().map(|t| (b - t).abs()).fold(f64::INFINITY, f64::min);
        assert!(beats.iter().all(|&b| (5.0..17.1).contains(&b) && near(b) < 0.015), "{beats:?}");
    }

    /// Too short, or silent: no tempo.
    #[test]
    fn silence_and_a_blip_have_no_tempo() {
        assert!(run(&vec![0.0; RATE as usize * 20]).is_none());
        assert!(run(&clicks(120.0, 0.1, 2.0).0).is_none(), "two seconds: under four beats at 50 bpm");
    }
}
