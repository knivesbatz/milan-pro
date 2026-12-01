//! R59: Text to Speech through Windows' SAPI 5. The voices are SAPI's voice category (`SPCAT_VOICES`); a phrase is
//! spoken by `ISpVoice` into an `SpStream` bound to a WAV file (16-bit mono PCM), never through the speakers: the
//! voice's output is set to the file stream before it is given any text, and it is never given the default audio
//! output. Synthesis runs as a job (`render::Job`: a thread of its own, Cancel), so the window stays responsive. What can
//! be worked out without SAPI (the file's name and folder, the rate, reading the WAV back) is pure and tested.
use std::path::{Path, PathBuf};
use crate::render::Job;

/// A SAPI voice: its token id (what `Speech::voice` names) and the name its token gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    pub id: String,
    pub name: String,
}

/// What to say and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Speech {
    pub text: String,
    /// A voice's token id; None: SAPI's default voice.
    pub voice: Option<String>,
    /// SAPI's rate, -10 (slowest) to 10.
    pub rate: i32,
    /// SAPI's volume, 0 to 100.
    pub volume: u16,
    /// The WAV's sample rate (`wav_rate`).
    pub sample_rate: u32,
}

/// The PCM rates SAPI's stream formats have (`SPSF_8kHz16BitMono` ... `SPSF_48kHz16BitMono`).
pub const RATES: [u32; 9] = [8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000];

/// The WAV's rate for a project at `project_rate`: the project's when SAPI has it, else 48 kHz.
pub fn wav_rate(project_rate: u32) -> u32 {
    if RATES.contains(&project_rate) { project_rate } else { 48_000 }
}

/// Where generated speech goes: the project's folder, else (an unsaved project) `documents`\Milan Pro\Text to Speech.
pub fn folder(project: Option<&Path>, documents: &Path) -> PathBuf {
    match project.and_then(Path::parent).filter(|d| !d.as_os_str().is_empty()) {
        Some(d) => d.to_path_buf(),
        None => documents.join("Milan Pro").join("Text to Speech"),
    }
}

/// The file for `text` in `dir`: "Speech - <its first words>.wav" (letters, digits, spaces, `-` and `'` only, at most
/// 40 characters; "Speech.wav" without any), numbered past any file `taken` says exists ("... 2.wav", "... 3.wav").
pub fn file_name(dir: &Path, text: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let mut words = String::new();
    for w in text.split_whitespace().map(|w| w.chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '\'')).collect::<String>()) {
        if w.is_empty() {
            continue;
        }
        if words.chars().count() + w.chars().count() + 1 > 40 {
            if words.is_empty() {
                words = w.chars().take(40).collect();
            }
            break;
        }
        if !words.is_empty() {
            words.push(' ');
        }
        words += &w;
    }
    let stem = if words.is_empty() { "Speech".to_string() } else { format!("Speech - {words}") };
    (1..).map(|n| dir.join(if n == 1 { format!("{stem}.wav") } else { format!("{stem} {n}.wav") })).find(|f| !taken(f)).expect("a free name")
}

/// A PCM WAV read back: (sample rate, channels, 16-bit samples).
pub fn read_wav(bytes: &[u8]) -> Option<(u32, u16, Vec<i16>)> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let (mut at, mut fmt) = (12, None);
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        let body = &bytes[at + 8..(at + 8 + len).min(bytes.len())];
        if id == b"fmt " && body.len() >= 16 {
            let tag = u16::from_le_bytes([body[0], body[1]]);
            let channels = u16::from_le_bytes([body[2], body[3]]);
            let rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            fmt = (tag == 1 && bits == 16).then_some((rate, channels));
        } else if id == b"data" {
            let (rate, channels) = fmt?;
            let samples = body.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]])).collect();
            return Some((rate, channels, samples));
        }
        at += 8 + len + (len & 1);
    }
    None
}

/// The largest sample of a WAV file (0: silent), or None when it is no 16-bit PCM WAV.
pub fn wav_peak(path: &Path) -> Option<u16> {
    let (_, _, s) = read_wav(&std::fs::read(path).ok()?)?;
    Some(s.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0))
}

#[cfg(windows)]
mod win {
    use super::{Speech, Voice};
    use std::path::Path;
    use windows::Win32::Foundation::{BOOL, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::Media::Audio::WAVEFORMATEX;
    use windows::Win32::Media::Speech::*;
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
    use windows::core::{GUID, HSTRING, IUnknown, Interface, PCWSTR, PWSTR};

    /// sapi.h's `SPDFID_WaveFormatEx`: the stream's format is the WAVEFORMATEX given with it.
    const SPDFID_WAVE_FORMAT_EX: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

    fn e(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
        move |x| format!("{what}: {}", x.message())
    }

    /// COM on this thread (the multithreaded apartment) for as long as it lives.
    struct Com(bool);

    impl Com {
        fn init() -> Self {
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// A string SAPI allocated, read and freed.
    unsafe fn take(p: PWSTR) -> String {
        let s = unsafe { p.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
        s
    }

    /// The voice category's tokens with their (id, name).
    fn tokens() -> Result<Vec<(ISpObjectToken, Voice)>, String> {
        unsafe {
            let cat: ISpObjectTokenCategory =
                CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).map_err(e("Windows speech (SAPI) is not available"))?;
            cat.SetId(SPCAT_VOICES, BOOL::from(false)).map_err(e("The voices"))?;
            let list = cat.EnumTokens(PCWSTR::null(), PCWSTR::null()).map_err(e("The voices"))?;
            let mut n = 0u32;
            list.GetCount(&mut n).map_err(e("The voices"))?;
            let mut out = Vec::new();
            for _ in 0..n {
                let mut one = [None];
                if list.Next(1, one.as_mut_ptr(), None).is_err() {
                    break;
                }
                let Some(t) = one[0].take() else { break };
                let id = t.GetId().map(|p| take(p)).unwrap_or_default();
                let name = t.GetStringValue(PCWSTR::null()).map(|p| take(p)).unwrap_or_default();
                if !id.is_empty() {
                    let name = if name.is_empty() { id.rsplit('\\').next().unwrap_or_default().to_string() } else { name };
                    out.push((t, Voice { id, name }));
                }
            }
            Ok(out)
        }
    }

    pub(super) fn voices() -> Result<Vec<Voice>, String> {
        let _com = Com::init();
        Ok(tokens()?.into_iter().map(|(_, v)| v).collect())
    }

    pub(super) fn speak(s: &Speech, out: &Path, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
        let _com = Com::init();
        unsafe {
            // The file first: the voice is only ever given this stream as its output.
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL).map_err(e("Windows speech (SAPI) is not available"))?;
            let block = 2u16;
            let wfx = WAVEFORMATEX {
                wFormatTag: 1, // WAVE_FORMAT_PCM
                nChannels: 1,
                nSamplesPerSec: s.sample_rate,
                nAvgBytesPerSec: s.sample_rate * block as u32,
                nBlockAlign: block,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            stream
                .BindToFile(&HSTRING::from(out.as_os_str()), SPFM_CREATE_ALWAYS, Some(&SPDFID_WAVE_FORMAT_EX), Some(&wfx), 0)
                .map_err(e(&format!("Cannot write {}", out.display())))?;
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).map_err(e("Windows speech (SAPI) is not available"))?;
            let unk: IUnknown = stream.cast().map_err(e("The speech stream"))?;
            voice.SetOutput(&unk, BOOL::from(true)).map_err(e("The speech stream"))?;
            if let Some(id) = &s.voice {
                let (t, _) = tokens()?.into_iter().find(|(_, v)| v.id == *id).ok_or_else(|| "The voice is no longer installed.".to_string())?;
                voice.SetVoice(&t).map_err(e("The voice"))?;
            }
            voice.SetRate(s.rate.clamp(-10, 10)).map_err(e("The rate"))?;
            voice.SetVolume(s.volume.min(100)).map_err(e("The volume"))?;
            let flags = (SPF_ASYNC.0 | SPF_IS_NOT_XML.0 | SPF_PURGEBEFORESPEAK.0) as u32;
            voice.Speak(&HSTRING::from(s.text.as_str()), flags, None).map_err(e("The voice"))?;
            // The voice's "speak complete" event is set once the text is spoken; Cancel is asked between waits.
            let done = voice.SpeakCompleteEvent();
            let mut stopped = false;
            if done.is_invalid() {
                let _ = voice.WaitUntilDone(u32::MAX);
            }
            while !done.is_invalid() && WaitForSingleObject(done, 100) == WAIT_TIMEOUT {
                if cancelled() {
                    let _ = voice.Speak(PCWSTR::null(), SPF_PURGEBEFORESPEAK.0 as u32, None);
                    stopped = true;
                    break;
                }
            }
            drop(voice);
            stream.Close().map_err(e(&format!("Cannot write {}", out.display())))?;
            if stopped { Err("Cancelled".into()) } else { Ok(()) }
        }
    }
}

/// The voices installed (SAPI 5's voice category). An error when SAPI cannot be reached; empty when none is installed.
pub fn voices() -> Result<Vec<Voice>, String> {
    #[cfg(windows)]
    return win::voices();
    #[cfg(not(windows))]
    Ok(Vec::new())
}

/// Speak `s` into the WAV `out` (blocks; `cancelled` stops it). Never plays a sound.
pub fn synthesize(s: &Speech, out: &Path, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    if s.text.trim().is_empty() {
        return Err("There is no text to speak.".into());
    }
    #[cfg(windows)]
    return win::speak(s, out, cancelled);
    #[cfg(not(windows))]
    {
        let _ = (out, cancelled);
        Err("Text to Speech needs Windows.".into())
    }
}

/// Generate `s` into `out` as a job: written beside it as `.partial.wav`, checked (a WAV with sound in it) and renamed;
/// the partial file is deleted when it fails or is cancelled.
pub fn start(s: Speech, out: PathBuf, ctx: crate::Repaint) -> Job {
    Job::start(ctx, move |ctl| {
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Cannot make {}: {e}", dir.display()))?;
        }
        let part = out.with_extension("partial.wav");
        let r = synthesize(&s, &part, &|| ctl.cancelled()).and_then(|()| match wav_peak(&part) {
            Some(p) if p > 0 => std::fs::rename(&part, &out).map_err(|e| format!("Cannot write {}: {e}", out.display())),
            Some(_) => Err("The voice made no sound.".into()),
            None => Err("The voice wrote no WAV file.".into()),
        });
        if r.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        ctl.progress(1.0);
        r
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_follow_the_text_and_count_past_files() {
        let dir = Path::new("C:\\p");
        let none = |_: &Path| false;
        assert_eq!(file_name(dir, "Hello, world!  Welcome to the show.", none), dir.join("Speech - Hello world Welcome to the show.wav"));
        assert_eq!(file_name(dir, "  ?! ", none), dir.join("Speech.wav"));
        // At most 40 characters of whole words; one long word is cut.
        let long = file_name(dir, "one two three four five six seven eight nine ten eleven", none);
        assert_eq!(long, dir.join("Speech - one two three four five six seven eight.wav"));
        assert_eq!(file_name(dir, &"x".repeat(60), none), dir.join(format!("Speech - {}.wav", "x".repeat(40))));
        // Characters Windows forbids in names never get through.
        assert_eq!(file_name(dir, "a/b:c*d \"it's\" <ok>", none), dir.join("Speech - abcd it's ok.wav"));
        let taken = |p: &Path| p.ends_with("Speech - Hi.wav") || p.ends_with("Speech - Hi 2.wav");
        assert_eq!(file_name(dir, "Hi", taken), dir.join("Speech - Hi 3.wav"));
    }

    #[test]
    fn folder_and_rate() {
        let docs = Path::new("C:\\Users\\u\\Documents");
        assert_eq!(folder(None, docs), docs.join("Milan Pro").join("Text to Speech"));
        assert_eq!(folder(Some(Path::new("D:\\Work\\Film.mnle")), docs), Path::new("D:\\Work"));
        assert_eq!(folder(Some(Path::new("Film.mnle")), docs), docs.join("Milan Pro").join("Text to Speech"));
        assert_eq!((wav_rate(44_100), wav_rate(48_000), wav_rate(96_000), wav_rate(0)), (44_100, 48_000, 48_000, 48_000));
    }

    #[test]
    fn wavs_read_back() {
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&0u32.to_le_bytes());
        w.extend_from_slice(b"WAVE");
        w.extend_from_slice(b"fmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        for v in [1u16, 1] {
            w.extend_from_slice(&v.to_le_bytes());
        }
        w.extend_from_slice(&22_050u32.to_le_bytes());
        w.extend_from_slice(&44_100u32.to_le_bytes());
        for v in [2u16, 16] {
            w.extend_from_slice(&v.to_le_bytes());
        }
        // A chunk SAPI or another writer may add before the data (odd length: padded).
        w.extend_from_slice(b"LIST");
        w.extend_from_slice(&3u32.to_le_bytes());
        w.extend_from_slice(&[1, 2, 3, 0]);
        w.extend_from_slice(b"data");
        w.extend_from_slice(&6u32.to_le_bytes());
        for v in [0i16, -300, 120] {
            w.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(read_wav(&w), Some((22_050, 1, vec![0, -300, 120])));
        assert_eq!(read_wav(b"RIFF\0\0\0\0AVI "), None);
        assert!(
            synthesize(&Speech { text: " ".into(), voice: None, rate: 0, volume: 100, sample_rate: 48_000 }, Path::new("x.wav"), &|| false)
                .is_err_and(|e| e.contains("no text"))
        );
    }

    /// SAPI for real: a short phrase in the first installed voice, into a WAV under the temp folder, which must hold
    /// sound. Nothing is played. Skips (passes) when this Windows has no SAPI voice.
    #[test]
    fn a_phrase_is_spoken_into_a_wav_file() {
        let voices = match voices() {
            Ok(v) if !v.is_empty() => v,
            other => {
                println!("no SAPI voice here, skipped: {other:?}");
                return;
            }
        };
        let dir = std::env::temp_dir().join("milan-agent").join("r59b").join(format!("tts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("phrase.wav");
        let s = Speech { text: "Milan Pro speaks.".into(), voice: Some(voices[0].id.clone()), rate: 2, volume: 80, sample_rate: 22_050 };
        synthesize(&s, &out, &|| false).unwrap();
        let (rate, channels, samples) = read_wav(&std::fs::read(&out).unwrap()).expect("a PCM WAV");
        assert_eq!((rate, channels), (22_050, 1));
        assert!(samples.len() > 22_050 / 4, "a quarter second at least: {}", samples.len());
        assert!(samples.iter().any(|v| v.unsigned_abs() > 1000), "not silent");
        // The job: the same through a thread, under its final name only once it is checked.
        let out2 = dir.join("job.wav");
        let job = start(s, out2.clone(), crate::Repaint::default());
        let t0 = std::time::Instant::now();
        while job.status() == crate::render::Status::Running && t0.elapsed().as_secs() < 60 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(job.status(), crate::render::Status::Done);
        assert!(wav_peak(&out2).is_some_and(|p| p > 1000) && !out2.with_extension("partial.wav").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
