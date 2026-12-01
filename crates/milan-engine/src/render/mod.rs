//! Render through the engine: the same plan, compositor and mixer as preview and playback, piped into one ffmpeg encoder.
//! Audio is mixed first (to a temp file when there is video, straight into the encoder when there is not), then every
//! frame is composed at the template's size, rate and quality and written to the encoder's stdin. The output goes to
//! `<out>.partial` (a folder of frames for an image sequence) and replaces `out` only once the encoder has finished.
//! Every render leaves a log (`render::log_dir`): the command, the ffmpeg version, timings and everything ffmpeg said.
use crate::Rgba8Image;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Stdio};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use crate::audio::RATE;
use crate::loudness::{Log as Loudness, Mode};
use crate::mix::{self, BLOCK, Mixer};
use crate::plan::{self, VideoPlan, compile_audio};
use crate::surround;
use crate::worker::Worker;
use crate::project::{BusMode, FieldOrder, Project, ProjectSettings};
use crate::wide::{Out, WImage, Working};

// R50: the templates and the background `Job` (the app's `crates/milan-engine/src/render/templates.rs` before the workspace split) are part of this
// module: `render::Template`, `render::Job` and the rest as always.
mod templates;
pub use templates::*;

/// Share of the progress bar the audio pass takes before the video pass.
const AUDIO_SHARE: f64 = 0.05;

/// Render `range` (seconds) of a snapshot of `project` to `out` with a copy of `template`. The master gain is
/// `timeline.master.gain`. For an image sequence `out` is the first frame (`<name>_000000.<ext>`).
pub fn start(project: &Project, template: &Template, out: PathBuf, range: (f64, f64), opts: Opts, ctx: crate::Repaint) -> Job {
    let (p, t) = (project.clone(), template.clone());
    Job::start(ctx, move |ctl| render(&p, &t, &out, range, opts, ctl))
}

/// R16c: Tools › Generate Loudness Log: mix `range` (seconds) of a snapshot of `project` as a render does and write its
/// loudness log, in `mode`, to `out` (the job's `log()` once written).
pub fn loudness_log(project: &Project, range: (f64, f64), quickfade: bool, mode: Mode, out: PathBuf, ctx: crate::Repaint) -> Job {
    let p = project.clone();
    Job::start(ctx, move |ctl| {
        if range.1 <= range.0 {
            return Err("Nothing to measure: the timeline is empty".into());
        }
        // R10a: a surround project is measured on its layout's channels (BS.1770's weights).
        let ch = p.settings.layout.channels();
        let mut l = Loudness::with_channels(RATE, ch);
        mix_range(&p, range, quickfade, ctl, 1.0, (ch, false), Some(&mut l), |_| true)?;
        let source = p.path.as_ref().map_or_else(|| p.name.clone(), |x| x.display().to_string());
        let text =
            l.text(&source, &format!("the project's mix, {RATE} Hz {}, after the master", p.settings.layout.name().to_lowercase()), mode, range);
        std::fs::write(&out, text).map_err(|e| format!("Cannot write the loudness log {}: {e}", out.display()))?;
        ctl.set_log(out);
        Ok(())
    })
}

/// `<out>.partial`
fn partial(out: &Path) -> PathBuf {
    let mut s = out.as_os_str().to_owned();
    s.push(".partial");
    s.into()
}

/// `%TEMP%\milan-render-<pid>-<n>.<ext>`, unique per render.
fn temp_file(ext: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!("milan-render-{}-{}.{ext}", std::process::id(), N.fetch_add(1, Relaxed)))
}

/// Delete render temp files (audio, chapters) in `dir` untouched for a day: left by a render that crashed or was
/// killed (Job::drop never ran). A running render's file is newer, or held open by its encoder.
pub fn clean_temp(dir: &Path) {
    let day = std::time::Duration::from_secs(24 * 3600);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > day));
        if name.starts_with("milan-render-") && (name.ends_with(".f32") || name.ends_with(".ffmeta")) && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The image2 pattern of a sequence whose first frame is `first` (`a_000000.png` -> `a_%06d.png`), in `dir`.
fn pattern(first: &Path, dir: &Path) -> PathBuf {
    let name = first.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
    let stem = stem.strip_suffix("_000000").unwrap_or(stem).replace('%', "%%");
    dir.join(format!("{stem}_%06d.{ext}"))
}

/// R40b: how frames go to the encoder: 8-bit RGBA (an 8-bit project into an SDR template, as before R40b), 16-bit
/// RGBA through the view transform (a 32-bit floating point project, or an HDR template), or linear float planes (an
/// OpenEXR render of a float project: scene light, highlights kept).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pipe {
    Rgba8,
    Rgba16,
    /// Planar float, with the alpha plane when the template keeps alpha (no conversion in FFmpeg: its scaler would clip).
    Float {
        alpha: bool,
    },
}

impl Pipe {
    fn pix_fmt(self) -> &'static str {
        match self {
            Pipe::Rgba8 => "rgba",
            Pipe::Rgba16 => "rgba64le",
            Pipe::Float { alpha: true } => "gbrapf32le",
            Pipe::Float { alpha: false } => "gbrpf32le",
        }
    }
}

pub(crate) fn pipe_of(t: &Template, s: &ProjectSettings) -> Pipe {
    let Some(v) = &t.video else { return Pipe::Rgba8 };
    match (s.pixel.float(), v.color != ColorOut::Sdr) {
        (true, false) if v.codec == "exr" => Pipe::Float { alpha: v.alpha() },
        (false, false) => Pipe::Rgba8,
        _ => Pipe::Rgba16,
    }
}

/// The output `-vf`: rotation, letterbox, pixel aspect ratio, the BT.709 conversion of YUV outputs, interlacing.
fn video_filter(t: &Template, s: &ProjectSettings, rot: u16, f: &Fit) -> String {
    let Some(v) = &t.video else { return String::new() };
    let mut parts: Vec<String> = Vec::new();
    match rot {
        90 => parts.push("transpose=clock".into()),
        180 => parts.push("hflip,vflip".into()),
        270 => parts.push("transpose=cclock".into()),
        _ => {}
    }
    if f.inner != f.out {
        let bars = if v.alpha() { "black@0" } else { "black" };
        parts.push(format!("pad={}:{}:{}:{}:color={bars}", f.out.0, f.out.1, f.at.0, f.at.1));
    }
    parts.push(format!("setsar=r={:.6}:max=10000", v.par(s)));
    let pix = v.pix_fmt();
    if !is_rgb(pix) {
        let range = if pix.starts_with("yuvj") { "pc" } else { "tv" };
        // R40b: 16-bit frames convert with exact rounding; HDR goes to Rec.2020's matrix.
        match (v.color, pipe_of(t, s)) {
            (ColorOut::Sdr, Pipe::Rgba8) => parts.push(format!("scale=out_color_matrix=bt709:out_range={range}")),
            (ColorOut::Sdr, _) => parts.push(format!("scale=out_color_matrix=bt709:out_range={range}:flags=accurate_rnd+full_chroma_int")),
            // The frames carry their tags to the encoder (FFmpeg 9 takes them from the frames, not `-color_trc`).
            (c, _) => parts.push(format!("scale=out_color_matrix=bt2020:out_range=tv:flags=accurate_rnd+full_chroma_int,setparams=color_primaries=bt2020:color_trc={}:colorspace=bt2020nc:range=tv", c.trc())),
        }
    }
    match v.field(s) {
        FieldOrder::Progressive => {}
        fo => parts.push(format!("format={pix},interlace=scan={}:lowpass=0", if fo == FieldOrder::Upper { "tff" } else { "bff" })),
    }
    parts.join(",")
}

/// ffmpeg arguments (after `-nostdin`). With video: RGBA frames of `f.compose` on stdin at `fps` (composed frames:
/// twice the output rate when interlaced) plus the mixed audio from `audio`; audio only: the mix on stdin. Chapters
/// from `meta`. Output in the template's format to `out` (an image2 pattern for a sequence).
#[allow(clippy::too_many_arguments)]
pub fn encoder_args(t: &Template, s: &ProjectSettings, rot: u16, f: &Fit, fps: &str, audio: &Path, meta: Option<&Path>, out: &Path) -> Vec<String> {
    let st = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let mut a = st(&["-hide_banner", "-loglevel", "repeat+level+info", "-nostats", "-y"]);
    // R10a: the mix is fed at the template's channel count (a mono template takes the stereo mix: ffmpeg folds it).
    let ch = mix_channels(t);
    let mut pcm = st(&["-f", "f32le", "-ar", &RATE.to_string(), "-ac", &ch.to_string()]);
    if ch > 2 {
        pcm.extend(st(&["-channel_layout", surround::layout_of(ch).ffmpeg()]));
    }
    pcm.push("-i".into());
    let mut inputs = 1;
    if t.video.is_some() {
        a.extend(st(&[
            "-f",
            "rawvideo",
            "-pix_fmt",
            pipe_of(t, s).pix_fmt(),
            "-s",
            &format!("{}x{}", f.compose.0, f.compose.1),
            "-framerate",
            fps,
            "-i",
            "-",
        ]));
        if t.audio.is_some() {
            a.extend(pcm);
            a.push(audio.to_string_lossy().into_owned());
            inputs += 1;
        }
    } else {
        a.extend(pcm);
        a.push("-".into());
    }
    if let Some(m) = meta {
        a.extend(st(&["-f", "ffmetadata", "-i"]));
        a.push(m.to_string_lossy().into_owned());
    }
    if t.video.is_some() {
        a.extend(st(&["-map", "0:v"]));
    }
    if t.audio.is_some() && (t.video.is_some() || meta.is_some()) {
        a.extend(st(&["-map", if t.video.is_some() { "1:a" } else { "0:a" }]));
    }
    if meta.is_some() {
        a.extend(st(&["-map_chapters", &inputs.to_string()]));
    }
    if let Some(v) = &t.video {
        a.extend(st(&["-vf", &video_filter(t, s, rot, f)]));
        if !is_rgb(v.pix_fmt()) {
            match v.color {
                ColorOut::Sdr => a.extend(st(&["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"])),
                c => a.extend(st(&["-colorspace", "bt2020nc", "-color_primaries", "bt2020", "-color_trc", c.trc()])),
            }
        }
        a.extend(t.video_args(s));
    }
    a.extend(t.audio_args(s));
    a.extend(st(&["-f", t.container().map_or("null", |c| c.muxer)]));
    if t.sequence() {
        a.extend(st(&["-start_number", "0"]));
    }
    a.push(out.to_string_lossy().into_owned());
    a
}

/// R10a: the channels the mix is written with for template `t`: its audio channels, the stereo mix for a mono template
/// (ffmpeg folds it to mono, as it did before R10a).
fn mix_channels(t: &Template) -> usize {
    t.audio.as_ref().map_or(2, |a| (a.channels as usize).max(2))
}

/// What a render's log records besides its outcome.
#[derive(Default)]
struct Log {
    args: Vec<String>,
    stderr: Vec<String>,
    frames: i64,
}

/// Encode into `<out>.partial`, then put it in place of `out`. Nothing but `out` (and the log) is left behind,
/// whatever happens.
pub(crate) fn render(p: &Project, t: &Template, out: &Path, range: (f64, f64), opts: Opts, ctl: &Ctl) -> Result<(), String> {
    let (began, clock) = (std::time::SystemTime::now(), std::time::Instant::now());
    // R39: soft subtitles only: the subtitle track is left out of the picture.
    let soft = opts.subs != crate::render::SubsOut::BurnedIn && !opts.subs_burn;
    let unburned;
    let p = match p.timeline.video_tracks.get(opts.subs_track as usize).filter(|_| soft && t.video.is_some()) {
        Some(_) => {
            let mut q = p.clone();
            q.timeline.video_tracks[opts.subs_track as usize].muted = true;
            unburned = q;
            &unburned
        }
        None => p,
    };
    let (part, tmp, meta) = (partial(out), temp_file("f32"), temp_file("ffmeta"));
    ctl.set_temp(vec![part.clone(), tmp.clone(), meta.clone()]);
    let mut log = Log::default();
    // R16c: the loudness of the mix as it goes to the encoder (after the master, before the codec, as VEGAS logs it).
    let mut loud = opts.loudness_log.filter(|_| t.audio.is_some()).map(|_| Loudness::with_channels(RATE, mix_channels(t)));
    let r = t.check().and_then(|()| encode(p, t, range, opts, (&part, &tmp, &meta), ctl, &mut log, loud.as_mut()));
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_file(&meta);
    let r = if r.is_err() || ctl.cancelled() {
        let _ = if part.is_dir() { std::fs::remove_dir_all(&part) } else { std::fs::remove_file(&part) };
        r.and(Err("Cancelled".into()))
    } else if t.sequence() {
        // The frames move next to where `out` names the first; a failed move keeps the rest in the .partial folder.
        let dir = out.parent().unwrap_or(Path::new("."));
        let moved = std::fs::read_dir(&part).and_then(|es| es.flatten().try_for_each(|e| std::fs::rename(e.path(), dir.join(e.file_name()))));
        moved
            .and_then(|()| std::fs::remove_dir(&part))
            .map_err(|e| format!("The frames are rendered in {} but could not be moved to {}: {e}", part.display(), dir.display()))
    } else {
        // A failed rename keeps the finished render under its .partial name rather than losing it.
        std::fs::rename(&part, out).map_err(|e| format!("The render is finished as {} but could not replace {}: {e}", part.display(), out.display()))
    };
    // A loudness log that cannot be written fails the render, so its absence is never silent.
    let r = match (r, loud, opts.loudness_log) {
        (Ok(()), Some(mut l), Some(mode)) => {
            let path = crate::render::loudness_log_path(out);
            let format = format!("{} ({}), measured at {} Hz before the codec", t.name, t.audio_line(&p.settings).unwrap_or_default(), RATE);
            let text = l.text(&out.display().to_string(), &format, mode, range);
            std::fs::write(&path, text).map_err(|e| format!("The render is done, but its loudness log {} could not be written: {e}", path.display()))
        }
        (r, ..) => r,
    };
    // R39: the subtitles beside the file or in it, counted from the start of the range.
    let r = r.and_then(|()| subtitles_out(p, t, out, range, opts));
    let status = match &r {
        Ok(()) => "Done".to_string(),
        Err(_) if ctl.cancelled() => "Cancelled".to_string(),
        Err(e) => format!("Failed: {e}"),
    };
    if let Some(path) = write_log(out, t, range, &log, &status, began, clock.elapsed()) {
        ctl.set_log(path);
    }
    r
}

/// R39: Render As › Subtitles: the cues of `opts.subs_track` over `range` as an SRT / WebVTT file beside `out`, or
/// embedded in it. Nothing for Burned in, an image sequence or a track without Titles & Text events.
fn subtitles_out(p: &Project, t: &Template, out: &Path, range: (f64, f64), opts: Opts) -> Result<(), String> {
    use crate::subtitles::{self, Format};
    use crate::render::SubsOut;
    if opts.subs == SubsOut::BurnedIn || t.sequence() {
        return Ok(());
    }
    let cues = subtitles::cues_of(p, opts.subs_track as usize, range);
    if cues.is_empty() {
        return Ok(());
    }
    let side = |f: Format| {
        let path = out.with_extension(f.ext());
        std::fs::write(&path, subtitles::write(&cues, f))
            .map_err(|e| format!("The render is done, but its subtitles {} could not be written: {e}", path.display()))
    };
    match opts.subs {
        SubsOut::Srt => side(Format::Srt),
        SubsOut::Vtt => side(Format::Vtt),
        SubsOut::Embedded => subtitles::embed(out, &cues, "und"),
        SubsOut::BurnedIn => Ok(()),
    }
}

/// The first line of `ffmpeg -version`, asked once.
fn ffmpeg_version() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let mut cmd = crate::proc::ffmpeg();
        cmd.arg("-version");
        let first = |o: std::process::Output| {
            String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.split(" Copyright").next().unwrap_or(l).to_string())
        };
        crate::proc::output(&mut cmd).ok().and_then(first).unwrap_or_else(|| "unknown".into())
    })
}

/// `<log_dir>\<yyyymmdd-hhmmss>-<n> <out file name>.log`; None when it cannot be written (the render is not failed for it).
fn write_log(
    out: &Path,
    t: &Template,
    range: (f64, f64),
    log: &Log,
    status: &str,
    began: std::time::SystemTime,
    took: std::time::Duration,
) -> Option<PathBuf> {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = crate::render::log_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let stamp: String = utc(began).chars().filter(char::is_ascii_digit).collect();
    let name = out.file_name().map_or("render".into(), |n| n.to_string_lossy().into_owned());
    let path = dir.join(format!("{}-{}-{} {name}.log", &stamp[..8], &stamp[8..], N.fetch_add(1, Relaxed)));
    let quote = |a: &String| if a.contains([' ', '\'', '"']) || a.is_empty() { format!("\"{a}\"") } else { a.clone() };
    let secs = took.as_secs_f64();
    let fps = if secs > 0.0 && log.frames > 0 { format!(" ({:.1} frames/s)", log.frames as f64 / secs) } else { String::new() };
    let text = format!(
        "Milan Pro {} render log\nOutput:   {}\nTemplate: {} ({})\nRange:    {:.3} s to {:.3} s\nStarted:  {} UTC\nTook:     {secs:.2} s; {} frames{fps}\nStatus:   {status}\nFFmpeg:   {}\n\nCommand:\nffmpeg -nostdin {}\n\nFFmpeg output:\n{}\n",
        env!("CARGO_PKG_VERSION"),
        out.display(),
        t.name,
        t.format(),
        range.0,
        range.1,
        utc(began),
        log.frames,
        ffmpeg_version(),
        log.args.iter().map(quote).collect::<Vec<_>>().join(" "),
        log.stderr.join("\n"),
    );
    std::fs::write(&path, text).ok().map(|()| path)
}

#[allow(clippy::too_many_arguments)]
fn encode(
    p: &Project,
    t: &Template,
    (a, b): (f64, f64),
    opts: Opts,
    (part, tmp, meta): (&Path, &Path, &Path),
    ctl: &Ctl,
    log: &mut Log,
    mut loud: Option<&mut Loudness>,
) -> Result<(), String> {
    let s = &p.settings;
    let rot = if opts.rotate { s.rotation % 360 } else { 0 };
    // Frames are composed at the template's rate (twice it, one per field, when interlaced) and quality.
    let vp = t.video.as_ref().map(|v| {
        let mut q = p.clone();
        let fields = if v.field(s) == FieldOrder::Progressive { 1.0 } else { 2.0 };
        q.settings.frame_rate = crate::project::exact_fps(v.fps(s)) * fields;
        let mut vp = plan::compile(&q).without_proxies();
        vp.alpha = v.alpha();
        vp
    });
    let frames = vp.as_ref().map(|vp| plan::frame_range((a, b), vp.fps));
    if b <= a || frames.is_some_and(|(n0, n1)| n1 <= n0) {
        return Err("Nothing to render: the range is empty".into());
    }
    let f = t
        .video
        .as_ref()
        .map_or(Fit { compose: (2, 2), inner: (2, 2), at: (0, 0), out: (2, 2) }, |v| fit(s, rot, v.size(s, opts.rotate), v.par(s), opts.stretch));
    if vp.is_some() && t.audio.is_some() {
        let file = std::fs::File::create(tmp).map_err(|e| format!("Cannot create the render's temp audio {}: {e}", tmp.display()))?;
        let (mut file, mut err) = (BufWriter::new(file), None);
        // A refused write (disk full) leaves its error in `err`.
        mix_range(p, (a, b), opts.quickfade, ctl, AUDIO_SHARE, (mix_channels(t), opts.multichannel), loud.take(), |bytes| {
            file.write_all(bytes).map_err(|e| err = Some(e)).is_ok()
        })?;
        if let Some(e) = err.or_else(|| file.flush().err()) {
            return Err(format!("Cannot write the render's temp audio {}: {e}", tmp.display()));
        }
    }
    let chapters = if opts.markers && t.container().is_some_and(|c| c.chapters) { crate::render::chapters(p, (a, b)) } else { None };
    if let Some(c) = &chapters {
        std::fs::write(meta, c).map_err(|e| format!("Cannot write the render's chapters {}: {e}", meta.display()))?;
    }
    let target = if t.sequence() {
        let _ = std::fs::remove_dir_all(part); // frames of a render that crashed
        std::fs::create_dir_all(part).map_err(|e| format!("Cannot create {}: {e}", part.display()))?;
        pattern(part.with_extension("").as_path(), part)
    } else {
        part.to_path_buf()
    };
    let fps = vp.as_ref().map_or_else(|| crate::render::fps_str(s.frame_rate), |vp| vp.fps_str.clone());
    log.args = encoder_args(t, s, rot, &f, &fps, tmp, chapters.is_some().then_some(meta), &target);
    let mut cmd = crate::proc::ffmpeg();
    cmd.args(&log.args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = crate::proc::spawn(&mut cmd).map_err(|e| format!("{}: cannot render", crate::proc::tool_error(&e, "ffmpeg")))?;
    crate::proc::below_normal(&child);
    let (mut stdin, stderr) = (child.stdin.take().expect("piped stdin"), child.stderr.take().expect("piped stderr"));
    ctl.set_child(child);
    // stderr drained on its own thread so a chatty ffmpeg never blocks on a full pipe.
    let said = std::thread::spawn(move || BufReader::new(stderr).lines().map_while(Result::ok).collect::<Vec<_>>());
    let alpha = vp.as_ref().is_some_and(|vp| vp.alpha);
    let quality = t.quality.unwrap_or(s.render_quality);
    let fed = match (vp, frames) {
        (Some(vp), Some(n)) => {
            log.frames = n.1 - n.0;
            let feed = Feed::of(t, s, vp.working.clone());
            feed_video(vp, n, f.compose, quality, (alpha, feed), stdin, ctl)
        }
        // `move`: stdin closes when the mix ends, which tells the encoder to finish.
        _ => mix_range(p, (a, b), opts.quickfade, ctl, 1.0, (mix_channels(t), opts.multichannel), loud, move |bytes| stdin.write_all(bytes).is_ok()),
    };
    // stdin is closed: the encoder finishes, or is killed when the frames stopped short.
    if !matches!(fed, Ok(true)) {
        ctl.kill();
    }
    log.stderr = said.join().unwrap_or_default();
    // R22: a hardware template that rendered in software says so in the log.
    if let (_, Some(note)) = t.resolved() {
        log.stderr.insert(0, format!("[milan] {note}"));
    }
    let tail = summary(&log.stderr);
    let status = ctl.take_child().map(|mut c| c.wait());
    let complete = fed?;
    match status {
        Some(Ok(s)) if s.success() && complete => Ok(()),
        Some(Ok(s)) => Err(if tail.is_empty() { format!("ffmpeg exited with {s}") } else { tail }),
        Some(Err(e)) => Err(format!("ffmpeg wait failed: {e}")),
        None => Err("ffmpeg process lost".into()),
    }
}

/// What a failed ffmpeg said, at most 12 lines: its errors (level tags removed; info and warnings are in the log). The
/// first lines name the cause; ffmpeg 9 ends an encoder failure with about seven lines of thread shutdown, which are
/// left out.
fn summary(lines: &[String]) -> String {
    const NOISE: [&str; 3] = ["Task finished", "Terminating thread", "Error sending frames"];
    const QUIET: [&str; 5] = ["[info] ", "[warning] ", "[verbose] ", "[debug] ", "[trace] "];
    let v: Vec<String> = lines
        .iter()
        .filter(|l| !l.trim().is_empty() && !NOISE.iter().any(|n| l.contains(n)) && !QUIET.iter().any(|q| l.contains(q)))
        .map(|l| ["[error] ", "[fatal] ", "[panic] "].iter().fold(l.clone(), |l, tag| l.replace(tag, "")))
        .collect();
    if v.len() <= 12 { v.join("\n") } else { [&v[..6], &["...".to_string()][..], &v[v.len() - 5..]].concat().join("\n") }
}

/// Mix seconds `a..b` at RATE through the master FX (Bypass All Audio FX never applies to a render), then the master
/// gain, clamped to [-1, 1], as f32le frames of `out_ch` channels into `write` (a master limiter's output never reaches
/// the clamp while the master gain is at or under 0 dB). Ok(false): `write` refused the data. Progress goes 0..`share`.
/// R16c: `loud` measures what is written. R10a: the project's layout is folded down or spread to `out_ch`
/// (`surround::convert`); in a surround project the left fader gains the left channels, the right the right ones, the
/// centre and LFE their mean. With `stems` ("Enable multichannel mapping", stereo projects) the master takes channels
/// 1 and 2 and each bus that goes to the master the next pair (Bus A on 3 and 4, ...), as far as `out_ch` goes.
fn mix_range(
    p: &Project,
    range: (f64, f64),
    quickfade: bool,
    ctl: &Ctl,
    share: f64,
    out: (usize, bool),
    loud: Option<&mut Loudness>,
    write: impl FnMut(&[u8]) -> bool,
) -> Result<bool, String> {
    mix_range_with(Mixer::ffmpeg(), p, range, quickfade, ctl, share, out, loud, write)
}

/// `mix_range` through `mixer` (tests: one with made-up decoders).
#[allow(clippy::too_many_arguments)]
pub(crate) fn mix_range_with(
    mut mixer: Mixer,
    p: &Project,
    (a, b): (f64, f64),
    quickfade: bool,
    ctl: &Ctl,
    share: f64,
    (out_ch, stems): (usize, bool),
    mut loud: Option<&mut Loudness>,
    mut write: impl FnMut(&[u8]) -> bool,
) -> Result<bool, String> {
    let stems = stems && p.settings.layout == BusMode::Stereo;
    let plan = plan::AudioPlan { quickfade: if quickfade { plan::QUICKFADE } else { 0.0 }, stems, ..compile_audio(p) };
    let gain = p.timeline.master.gain;
    let (ch, out_ch) = (plan.layout.channels(), out_ch.max(1));
    let gains = surround::master_gains(gain, ch);
    // A render waits for every decoder, however slow, so no gap is baked into the file; Cancel still stops it.
    mixer.render = Some(ctl.cancel_flag());
    let (f0, f1, ahead) = (mix::frame(a), mix::frame(b), RATE as i64);
    // Streams open 1 s before they are needed, so their decoders start in parallel.
    mixer.warm(&plan, f0, (f0 + ahead).min(f1));
    let (mut f, mut buf, mut conv, mut bytes) = (f0, Vec::new(), Vec::new(), Vec::new());
    while f < f1 {
        if ctl.cancelled() {
            return Err("Cancelled".into());
        }
        let n = (f1 - f).min(BLOCK as i64) as usize;
        buf.resize(n * ch, 0.0);
        mixer.block(&plan, f, &mut buf);
        if let Some(e) = mixer.error.take() {
            return Err(e);
        }
        if ch == 2 {
            buf.iter_mut().enumerate().for_each(|(i, v)| *v = (*v * gain[i % 2]).clamp(-1.0, 1.0));
        } else {
            buf.iter_mut().enumerate().for_each(|(i, v)| *v = (*v * gains[i % ch]).clamp(-1.0, 1.0));
        }
        let out: &[f32] = if stems {
            conv.clear();
            conv.resize(n * out_ch, 0.0);
            let st = mixer.stems();
            for (i, fr) in conv.chunks_exact_mut(out_ch).enumerate() {
                for (c, o) in fr.iter_mut().enumerate() {
                    *o = if c < 2 { buf[i * 2 + c] } else { st.get(c / 2 - 1).map_or(0.0, |s| s[i * 2 + c % 2].clamp(-1.0, 1.0)) };
                }
            }
            &conv
        } else if out_ch == ch {
            &buf
        } else {
            surround::convert(&buf, ch, out_ch, &mut conv);
            &conv
        };
        if let Some(l) = loud.as_deref_mut() {
            l.feed(out);
        }
        bytes.clear();
        bytes.extend(out.iter().flat_map(|v| v.to_le_bytes()));
        if !write(&bytes) {
            return Ok(false);
        }
        f += n as i64;
        mixer.warm(&plan, f, (f + ahead).min(f1));
        ctl.progress(share * (f - f0) as f64 / (f1 - f0) as f64);
    }
    Ok(true)
}

/// Compose frames `n0..n1` at `w` x `h` and quality `q` and write them to the encoder, which a writer thread feeds so
/// composing and encoding overlap. No deadlines (nothing is dropped), no composite cache, decoders read forward. With
/// `alpha` the premultiplied pixels are written unmultiplied, as ffmpeg's rgba is. Ok(false): the encoder stopped
/// taking frames. Progress goes AUDIO_SHARE..1.
/// R40b: what the writer turns each frame into (Pipe): 8-bit as before, 16 bits through a view transform (None:
/// tone-mapped to SDR, an HDR project into an SDR template), or linear float planes.
enum Feed {
    Rgba8,
    Wide16(Arc<Working>, Option<Out>),
    Float(Arc<Working>, bool),
}

impl Feed {
    /// The feed of template `t` from a project with settings `s` and working space `wk` (None: 8-bit).
    fn of(t: &Template, s: &ProjectSettings, wk: Option<Arc<Working>>) -> Feed {
        let wk = wk.unwrap_or_else(|| Arc::new(Working::sdr(s.color_management)));
        match (pipe_of(t, s), t.video.as_ref().map_or(ColorOut::Sdr, |v| v.color)) {
            (Pipe::Rgba8, _) => Feed::Rgba8,
            (Pipe::Float { alpha }, _) => Feed::Float(wk, alpha),
            (Pipe::Rgba16, ColorOut::Hdr10) => Feed::Wide16(wk, Some(Out::Pq)),
            (Pipe::Rgba16, ColorOut::Hlg) => Feed::Wide16(wk, Some(Out::Hlg)),
            (Pipe::Rgba16, ColorOut::Sdr) => {
                let out = (!wk.out.hdr()).then_some(wk.out);
                Feed::Wide16(wk, out)
            }
        }
    }
}

/// A composed frame on its way to the writer: 8-bit, or float with its working space.
enum Sent {
    B8(Arc<Rgba8Image>),
    Wide(Arc<WImage>, Arc<Working>),
}

#[allow(clippy::too_many_arguments)]
fn feed_video(
    vp: VideoPlan,
    (n0, n1): (i64, i64),
    (w, h): (u32, u32),
    q: crate::decode::Quality,
    (alpha, feed): (bool, Feed),
    mut stdin: ChildStdin,
    ctl: &Ctl,
) -> Result<bool, String> {
    let fps = vp.fps;
    let (tx, rx) = mpsc::sync_channel::<Sent>(3);
    let wide = !matches!(feed, Feed::Rgba8);
    let writer = std::thread::spawn(move || {
        let k = crate::composite::stripes();
        rx.iter().all(|sent| {
            let (base, out) = match &feed {
                Feed::Rgba8 => {
                    let Sent::B8(img) = sent else { return false };
                    return if alpha {
                        let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                        stdin.write_all(&px).is_ok()
                    } else {
                        stdin.write_all(bytemuck::cast_slice(&img.pixels)).is_ok()
                    };
                }
                Feed::Wide16(base, out) => (base, Some(*out)),
                Feed::Float(base, _) => (base, None),
            };
            let (img, wk) = match sent {
                Sent::Wide(i, wk) => (i, wk),
                // An 8-bit project into an HDR template: its frames as SDR.
                Sent::B8(c) => (Arc::new(base.from_sdr8(&c)), base.clone()),
            };
            match out {
                Some(o) => stdin.write_all(bytemuck::cast_slice(&wk.to_out16(&img, o, k))).is_ok(),
                None => stdin.write_all(bytemuck::cast_slice(&wk.to_linear_planes(&img, matches!(feed, Feed::Float(_, true))))).is_ok(),
            }
        })
    });
    let mut wk = Worker::for_render();
    wk.set_plan(Arc::new(vp));
    let mut r = Ok(true);
    for n in n0..n1 {
        if ctl.cancelled() {
            r = Err("Cancelled".into());
            break;
        }
        let (img, err) = wk.frame(n, w, h, q, None);
        if let Some(e) = err {
            r = Err(format!("Frame {} ({:.3} s): {e}", n - n0, n as f64 / fps));
            break;
        }
        // R21c: a frame the GPU composed is read back here, for the encoder (R40b: in float when it is).
        let sent = match img.wide_image().filter(|_| wide) {
            Some((i, wk)) => Sent::Wide(i, wk),
            None => Sent::B8(img.image()),
        };
        if tx.send(sent).is_err() {
            break; // the writer stopped: its result says so
        }
        if (n - n0) % 30 == 29 {
            wk.prune(); // decoders of events already rendered
        }
        ctl.progress(AUDIO_SHARE + (1.0 - AUDIO_SHARE) * (n + 1 - n0) as f64 / (n1 - n0) as f64);
    }
    drop(tx);
    let wrote = writer.join().unwrap_or(false);
    r.map(|ok| ok && wrote)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Clip, MediaItem, Track, TrackKind};
    use crate::render::{BUILTIN, Status, VideoEnc, content_end};
    use std::time::{Duration, Instant};

    fn settings() -> ProjectSettings {
        ProjectSettings { width: 1920, height: 1080, frame_rate: 29.97, sample_rate: 44_100, ..Default::default() }
    }

    fn args(t: &Template, s: &ProjectSettings, out: &Path) -> Vec<String> {
        let f =
            t.video.as_ref().map_or(Fit { compose: (2, 2), inner: (2, 2), at: (0, 0), out: (2, 2) }, |v| fit(s, 0, v.size(s, true), v.par(s), false));
        encoder_args(t, s, 0, &f, "30000/1001", &std::env::temp_dir().join("milan-render-1234-0.f32"), None, out)
    }

    /// An args test per built-in template: each is valid, names its codecs, pixel format and muxer, and maps its streams.
    #[test]
    fn encoder_argv_for_every_template() {
        // A 260-character output path, the most Windows allows without long-path support.
        let out = PathBuf::from(format!(r"C:\{}.mp4", "x".repeat(253)));
        let tmp = std::env::temp_dir().join("milan-render-1234-0.f32");
        let s = settings();
        // R10a: the mix goes in at the template's channels (a mono template takes the stereo mix), with its layout.
        let mix_in = |t: &Template| match mix_channels(t) {
            6 => "6 -channel_layout 5.1".to_string(),
            8 => "8 -channel_layout 7.1".to_string(),
            n => n.to_string(),
        };
        for t in BUILTIN.iter() {
            assert_eq!(t.check(), Ok(()), "{}", t.name);
            let a = args(t, &s, &partial(&out));
            let joined = a.join(" ");
            let muxer = t.container().unwrap().muxer;
            assert!(joined.ends_with(&format!("-f {muxer} {}.partial", out.display())) || t.sequence(), "{}: {joined}", t.name);
            // The command line does not grow with the timeline: events never appear in it.
            // (R40b: HDR10's mastering metadata and frame tags add about 200.)
            assert!(a.iter().map(|x| x.len() + 3).sum::<usize>() < 1300, "{}: {} characters", t.name, joined.len());
            match (&t.video, &t.audio) {
                (Some(v), au) => {
                    // R40b: an HDR template takes 16-bit frames, even from an 8-bit project.
                    let pipe = if v.color == ColorOut::Sdr { "rgba" } else { "rgba64le" };
                    assert!(
                        joined.contains(&format!("-f rawvideo -pix_fmt {pipe} -s 1920x1080 -framerate 30000/1001 -i - ")) || v.size.is_some(),
                        "{joined}"
                    );
                    // R22: a hardware template names the encoder it resolves to (the software one in a test run).
                    let enc = t.resolved().0.video.unwrap().codec;
                    assert!(
                        joined.contains(&format!("-c:v {enc} ")) && joined.contains(&format!("-pix_fmt {}", v.pix_fmt())),
                        "{}: {joined}",
                        t.name
                    );
                    assert_eq!(
                        joined.contains(&format!("-f f32le -ar 48000 -ac {} -i {} -map 0:v -map 1:a", mix_in(t), tmp.display())),
                        au.is_some(),
                        "{joined}"
                    );
                    let (m, tags) = if v.color == ColorOut::Sdr {
                        ("bt709", "-colorspace bt709")
                    } else {
                        ("bt2020", "-colorspace bt2020nc -color_primaries bt2020 -color_trc ")
                    };
                    assert_eq!(
                        joined.contains(&format!("out_color_matrix={m}")) && joined.contains(tags),
                        !crate::render::is_rgb(v.pix_fmt()),
                        "{joined}"
                    );
                }
                (None, _) => {
                    assert!(!joined.contains("rawvideo") && !joined.contains("-map") && !joined.contains(".f32"), "{joined}");
                    assert!(joined.contains(&format!("-f f32le -ar 48000 -ac {} -i - ", mix_in(t))), "{joined}");
                }
            }
            if let Some(au) = &t.audio {
                assert!(joined.contains(" -c:a ") && joined.contains(&format!("-ac {}", au.channels)), "{}: {joined}", t.name);
            }
        }
        let find = |n: &str| BUILTIN.iter().find(|t| t.name == n).unwrap();
        let j = |n: &str| args(find(n), &s, Path::new("o")).join(" ");
        assert!(j("YouTube 1080p").contains("-c:v libx264 -b:v 16000k -maxrate 24000k -bufsize 48000k -preset medium -pix_fmt yuv420p"));
        assert!(j("YouTube 2160p").contains("-s 3840x2160 "));
        assert!(j("ProRes 4444 (alpha)").contains("-profile:v 4 -pix_fmt yuva444p10le -vendor apl0"));
        assert!(j("MP4 H.265 (HEVC)").contains("-tag:v hvc1"));
        assert!(
            j("VP9 WebM").contains("-crf 31 -b:v 0 -deadline good -pix_fmt yuv420p -row-mt 1")
                && j("VP9 WebM").contains("-c:a libopus -b:a 192k -ar 48000")
        );
        assert!(j("FLAC audio").contains("-c:a flac -sample_fmt s16 -ar 44100"));
        assert!(j("AIFF audio").contains("-c:a pcm_s16be") && j("WAV audio only").contains("-c:a pcm_s16le"));
        assert!(j("MXF DNxHR HQ").contains("-profile:v dnxhr_hq") && j("MXF DNxHR HQ").contains("-ar 48000"));
        assert!(j("AVI (MJPEG)").contains("out_range=pc") && j("AVI (MJPEG)").contains("-q:v 3"));
        assert!(j("PNG sequence").contains("-f image2 -start_number 0 o") && !j("PNG sequence").contains("-colorspace"));
        // The project's bit depth reaches PCM and FLAC renders that follow it.
        let s24 = ProjectSettings { bit_depth: 24, ..settings() };
        assert!(args(find("WAV audio only"), &s24, Path::new("o")).join(" ").contains("-c:a pcm_s24le"));
        assert!(args(find("FLAC audio"), &s24, Path::new("o")).join(" ").contains("-sample_fmt s32 -bits_per_raw_sample 24"));
        // R40b: HDR10 carries its static metadata; HLG is tagged; a float project feeds 16-bit frames converted with
        // exact rounding (an OpenEXR render takes linear float); an 8-bit project's SDR renders are as before.
        let hdr10 = j("MP4 HEVC HDR10 (PQ)");
        assert!(hdr10.contains("-pix_fmt yuv420p10le -x265-params hdr10=1:repeat-headers=1:master-display=G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L(10000000,1):max-cll=1000,400"), "{hdr10}");
        assert!(
            hdr10.contains("-colorspace bt2020nc -color_primaries bt2020 -color_trc smpte2084")
                && hdr10.contains("scale=out_color_matrix=bt2020:out_range=tv:flags=accurate_rnd+full_chroma_int"),
            "{hdr10}"
        );
        assert!(j("MP4 HEVC HLG").contains("-color_trc arib-std-b67") && !j("MP4 HEVC HLG").contains("hdr10=1"));
        assert!(j("ProRes 4444 XQ").contains("-profile:v 5 -pix_fmt yuv444p10le") && j("ProRes 4444 XQ HDR10 (PQ)").contains("-color_trc smpte2084"));
        // R40b: Project Properties › Advanced › Master display reaches x265 and SVT-AV1; None writes the signalling
        // alone; ProRes cannot carry it (tagged only).
        use crate::project::MasterDisplay;
        let md = |m: Option<MasterDisplay>, n: &str| {
            let t = find(n);
            args(t, &ProjectSettings { master_display: m, ..settings() }, Path::new("o")).join(" ")
        };
        let p3 = md(Some(MasterDisplay::P3_D65_1000), "MP4 HEVC HDR10 (PQ)");
        assert!(p3.contains("-x265-params hdr10=1:repeat-headers=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400"), "{p3}");
        let custom = MasterDisplay { max_cll: 0, max_fall: 0, ..MasterDisplay::BT2020_4000 };
        assert!(md(Some(custom), "MP4 HEVC HDR10 (PQ)").contains("L(40000000,50) "), "no content light level");
        let none = md(None, "MP4 HEVC HDR10 (PQ)");
        assert!(none.contains("-x265-params hdr10=1:repeat-headers=1 ") && !none.contains("master-display"), "{none}");
        assert!(!md(Some(MasterDisplay::P3_D65_1000), "ProRes 4444 XQ HDR10 (PQ)").contains("master"));
        let av1 = Template {
            video: Some(VideoEnc { color: ColorOut::Hdr10, pix_fmt: "yuv420p10le".into(), ..find("AV1 (SVT)").video.clone().unwrap() }),
            ..find("AV1 (SVT)").clone()
        };
        assert_eq!(av1.check(), Ok(()));
        let a = args(&av1, &ProjectSettings { master_display: Some(MasterDisplay::P3_D65_1000), ..settings() }, Path::new("o")).join(" ");
        assert!(
            a.contains("-svtav1-params mastering-display=G(0.2650,0.6900)B(0.1500,0.0600)R(0.6800,0.3200)WP(0.3127,0.3290)L(1000.0000,0.0001):content-light=1000,400"),
            "{a}"
        );
        assert_eq!(crate::render::mastering_args("prores_ks", Some(&MasterDisplay::P3_D65_1000)), None);
        assert_eq!(crate::render::mastering_args("hevc_nvenc", None), None);
        use crate::project::pixel::{PixelFormat, PixelSettings};
        let float = |f| ProjectSettings { pixel: PixelSettings { format: f, ..Default::default() }, ..settings() };
        let h264 = args(find("MP4 H.264 (AAC)"), &float(PixelFormat::FloatVideo), Path::new("o")).join(" ");
        assert!(h264.contains("-pix_fmt rgba64le -s 1920x1080") && h264.contains("out_range=tv:flags=accurate_rnd+full_chroma_int"), "{h264}");
        assert!(args(find("OpenEXR sequence"), &float(PixelFormat::FloatFull), Path::new("o")).join(" ").contains("-pix_fmt gbrpf32le -s"));
        assert!(j("MP4 H.264 (AAC)").contains("-pix_fmt rgba -s 1920x1080") && !j("MP4 H.264 (AAC)").contains("accurate_rnd"));
        let bad = Template {
            video: Some(VideoEnc { color: ColorOut::Hdr10, ..find("MP4 H.264 (AAC)").video.clone().unwrap() }),
            ..find("MP4 H.264 (AAC)").clone()
        };
        assert!(bad.check().unwrap_err().contains("needs a 10-bit YUV pixel format"));
        // Chapters come in as a third input, mapped.
        let f = fit(&s, 0, (1920, 1080), 1.0, false);
        let a = encoder_args(&BUILTIN[0], &s, 0, &f, "30", Path::new("a.f32"), Some(Path::new("c.ffmeta")), Path::new("o")).join(" ");
        assert!(a.contains("-i a.f32 -f ffmetadata -i c.ffmeta -map 0:v -map 1:a -map_chapters 2 "), "{a}");
    }

    /// MP3 stops at 48 kHz and AAC at 96 kHz; a 96 or 192 kHz project renders at the codec's highest rate.
    #[test]
    fn sample_rate_is_capped_per_codec() {
        let ar = |k: usize, rate| {
            let s = ProjectSettings { sample_rate: rate, ..settings() };
            let a = args(&BUILTIN[k], &s, Path::new("o"));
            a.windows(2).filter(|w| w[0] == "-ar").map(|w| w[1].clone()).next_back().unwrap()
        };
        assert_eq!(ar(4, 96_000), "48000");
        assert_eq!(ar(4, 44_100), "44100");
        assert_eq!(ar(0, 192_000), "96000");
        assert_eq!(ar(1, 88_200), "88200");
        assert_eq!(ar(3, 192_000), "192000");
    }

    /// Interlaced output composes two frames per output frame and weaves them; rotation and letterbox come first.
    #[test]
    fn interlace_rotation_and_letterbox_filters() {
        let mut t = BUILTIN[0].clone();
        let v = t.video.as_mut().unwrap();
        (v.size, v.field) = (Some((1920, 1080)), Some(FieldOrder::Lower));
        let s = ProjectSettings { width: 1080, height: 1920, rotation: 90, ..settings() };
        // Rotation off: a portrait project pillarboxed into 1920x1080.
        let f = fit(&s, 0, (1920, 1080), 1.0, false);
        assert_eq!((f.compose, f.at), ((608, 1080), (656, 0)));
        let vf = video_filter(&t, &s, 0, &f);
        assert_eq!(
            vf,
            "pad=1920:1080:656:0:color=black,setsar=r=1.000000:max=10000,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p,interlace=scan=bff:lowpass=0"
        );
        assert!(t.video_args(&s).join(" ").contains("-flags +ildct+ilme -field_order bb -x264-params bff=1"));
        // Rotation on: the portrait project fills the landscape frame, composed at its own (portrait) shape.
        let f = fit(&s, 90, (1920, 1080), 1.0, false);
        assert_eq!((f.compose, f.inner), ((1080, 1920), (1920, 1080)));
        assert!(video_filter(&t, &s, 90, &f).starts_with("transpose=clock,setsar"));
        // Stretch fills whatever the shape; a 16:9 project in NTSC DV widescreen (1.2121) is nearly full.
        assert_eq!(fit(&s, 0, (1920, 1080), 1.0, true).compose, (1920, 1080));
        let f = fit(&settings(), 0, (720, 480), 1.2121, false);
        assert_eq!((f.compose, f.at), ((704, 480), (8, 0)));
        // A template that cannot be interlaced is refused.
        let mut vp9 = BUILTIN.iter().find(|t| t.name == "VP9 WebM").unwrap().clone();
        vp9.video.as_mut().unwrap().field = Some(FieldOrder::Upper);
        assert_eq!(vp9.check(), Err("VP9 cannot be interlaced.".into()));
    }

    #[test]
    fn sequence_pattern_escapes_percent() {
        assert_eq!(pattern(Path::new(r"C:\v\Shot 100%_000000.png"), Path::new(r"C:\v\x.partial")), Path::new(r"C:\v\x.partial\Shot 100%%_%06d.png"));
    }

    /// The cause (first line) survives ffmpeg 9's list of supported rates and its thread-shutdown lines, with or
    /// without level tags; info lines (kept in the log) are left out.
    #[test]
    fn failure_message_keeps_the_cause() {
        let mut lines = vec!["[aac @ 0x1] Specified sample rate 192000 is not supported by the aac encoder".to_string()];
        lines.extend(
            [
                "[aac @ 0x1] Supported sample rates are:",
                "96000",
                "88200",
                "64000",
                "48000",
                "44100",
                "32000",
                "24000",
                "22050",
                "16000",
                "12000",
                "11025",
                "8000",
                "7350",
            ]
            .map(String::from),
        );
        lines.push("[aost#0:0/aac @ 0x2] Error while opening encoder - maybe incorrect parameters such as bit_rate, rate, width or height.".into());
        lines.extend(
            [
                "[af#0:0 @ 0x3] Error sending frames to consumers: Invalid argument",
                "[af#0:0 @ 0x3] Task finished with error code: -22 (Invalid argument)",
                "[af#0:0 @ 0x3] Terminating thread with return code -22 (Invalid argument)",
            ]
            .map(String::from),
        );
        lines.push("[out#0/mp4 @ 0x4] Nothing was written into output file, because at least one of its streams received no packets.".into());
        let s = summary(&lines);
        assert!(s.starts_with("[aac @ 0x1] Specified sample rate 192000"), "{s}");
        assert!(s.lines().count() <= 12 && s.contains("Error while opening encoder") && !s.contains("Terminating thread"), "{s}");
        assert_eq!(summary(&["a".into(), "".into(), "b".into()]), "a\nb");
        let tagged = ["[info] Input #0, lavfi", "[info] Stream mapping:", "[aac @ 0x1] [error] Specified sample rate 192000 is not supported"]
            .map(String::from);
        assert_eq!(summary(&tagged), "[aac @ 0x1] Specified sample rate 192000 is not supported");
    }

    /// Temp files of a render that crashed (a day old) are swept at start-up; a running render's are left alone.
    #[test]
    fn old_render_temp_files_are_swept() {
        let dir = std::env::temp_dir().join(format!("milan-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, age_h: u64| {
            let p = dir.join(name);
            std::fs::write(&p, b"x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - Duration::from_secs(age_h * 3600))
                .unwrap();
            p
        };
        let (old, meta, fresh, other) =
            (file("milan-render-1-0.f32", 30), file("milan-render-1-1.ffmeta", 30), file("milan-render-2-0.f32", 0), file("other-0.f32", 30));
        clean_temp(&dir);
        assert!(!old.exists() && !meta.exists() && fresh.exists() && other.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn partial_name() {
        assert_eq!(partial(Path::new(r"C:\v\a.b.mp4")), Path::new(r"C:\v\a.b.mp4.partial"));
    }

    fn wait(job: &Job) -> Status {
        while job.status() == Status::Running {
            std::thread::sleep(Duration::from_millis(20));
        }
        job.status()
    }

    /// R10a: a scratch folder of its own under `%TEMP%/milan-agent/r10`.
    fn r10_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join("milan-agent").join("r10").join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// `path`'s first audio stream as f32 frames, `ac` channels when given (FFmpeg's own conversion), its own otherwise.
    fn decode_f32(path: &Path, ac: Option<usize>) -> Vec<f32> {
        let mut cmd = crate::proc::ffmpeg();
        cmd.args(["-v", "error", "-i"]).arg(path).args(["-map", "0:a:0"]);
        if let Some(ac) = ac {
            cmd.args(["-ac", &ac.to_string()]);
        }
        let out = cmd.args(["-f", "f32le", "-"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    }

    /// Needs ffmpeg. `cargo test --release -p milan-engine -- --ignored --test-threads=1 surround_renders`
    /// R10a acceptance, against FFmpeg's own reference: a 5.1 (and a 7.1) source on a track of its layout in a project
    /// of that master bus mode renders to a 5.1 (7.1) WAV equal to the source within 1e-4; the same 5.1 source folded
    /// down by the mixer (a 5.1 track in a stereo project) equals FFmpeg's `-ac 2` downmix within 1e-4; a 5.1 AC-3
    /// render probes as 6 channels with each sine in its own channel (Goertzel); a stereo track in a 5.1 project at
    /// the front-left pan point lands on FL alone.
    #[test]
    #[ignore]
    fn surround_renders_match_ffmpeg() {
        use crate::project::{AudioLayout, BusMode};
        let dir = r10_dir("surround");
        let hz = [300.0, 500.0, 700.0, 80.0, 1300.0, 1700.0, 1900.0, 2300.0];
        let make = |name: &str, layout: &str, n: usize| {
            let expr: Vec<String> = hz[..n].iter().map(|f| format!("0.25*sin(2*PI*{f}*t)")).collect();
            let path = dir.join(name);
            let src = format!("aevalsrc={}:c={layout}:s=48000:d=2", expr.join("|"));
            assert!(
                crate::proc::ffmpeg()
                    .args(["-v", "error", "-y", "-f", "lavfi", "-i", &src, "-c:a", "pcm_f32le"])
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            crate::media::probe_media(&path).unwrap()
        };
        let project = |m: &MediaItem, mode: BusMode, layout: AudioLayout| {
            let mut p = Project::new("surround");
            (p.settings.layout, p.settings.bit_depth) = (mode, 32);
            let mut c = Clip::from_media(m, 0.0);
            (c.duration, c.out_point) = (2.0, c.in_point + 2.0);
            p.timeline.audio_tracks[0].clips.push(c);
            p.timeline.audio_tracks[0].layout = layout;
            p.media_pool = vec![m.clone()];
            p
        };
        let find = |n: &str| BUILTIN.iter().find(|t| t.name == n).unwrap();
        let run = |p: &Project, t: &str, name: &str| {
            let out = dir.join(name);
            let opts = Opts { quickfade: false, ..Opts::default() };
            let job = start(p, find(t), out.clone(), (0.0, 2.0), opts, crate::Repaint::default());
            assert_eq!(wait(&job), Status::Done, "{t}");
            out
        };
        let close = |got: &[f32], want: &[f32], what: &str| {
            assert_eq!(got.len(), want.len(), "{what}: length");
            let worst = got.iter().zip(want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "{what}: off by {worst}");
        };
        let s51 = make("src51.wav", "5.1", 6);
        assert_eq!(crate::audio::channel_count(&s51.path, 0), Some(6));
        let reference = decode_f32(&s51.path, None);
        let out = run(&project(&s51, BusMode::Surround51, AudioLayout::Surround51), "WAV 5.1 Surround", "out51.wav");
        assert_eq!(crate::audio::channel_count(&out, 0), Some(6));
        close(&decode_f32(&out, None), &reference, "5.1 to 5.1");
        let s71 = make("src71.wav", "7.1", 8);
        let out = run(&project(&s71, BusMode::Surround71, AudioLayout::Surround71), "WAV 7.1 Surround", "out71.wav");
        close(&decode_f32(&out, None), &decode_f32(&s71.path, None), "7.1 to 7.1");
        // The mixer's BS.775 fold-down against FFmpeg's -ac 2.
        let out = run(&project(&s51, BusMode::Stereo, AudioLayout::Surround51), "WAV audio only", "down.wav");
        close(&decode_f32(&out, None), &decode_f32(&s51.path, Some(2)), "5.1 folded down to stereo");
        // A stereo track (its decoder folds the source down) gives the same.
        let out = run(&project(&s51, BusMode::Stereo, AudioLayout::Stereo), "WAV audio only", "down2.wav");
        close(&decode_f32(&out, None), &decode_f32(&s51.path, Some(2)), "stereo track of a 5.1 source");
        // AC-3 5.1: six channels, each sine in its own (LFE at 80 Hz, under AC-3's LFE low-pass).
        let out = run(&project(&s51, BusMode::Surround51, AudioLayout::Surround51), "AC-3 5.1 Surround", "out51.ac3");
        assert_eq!(crate::audio::channel_count(&out, 0), Some(6));
        let pcm = decode_f32(&out, None);
        let mid = &pcm[6 * 4800..6 * 91_200];
        for c in 0..6 {
            for (k, f) in hz[..6].iter().enumerate() {
                let a = crate::mix::tests::goertzel(mid, 6, c, *f);
                if k == c {
                    assert!(a > 0.2, "AC-3 channel {c} lacks its {f} Hz sine: {a}");
                } else {
                    assert!(a < 0.02, "AC-3 channel {c} has {f} Hz: {a}");
                }
            }
        }
        // A stereo source panned to the front left of a 5.1 room.
        let st = make("st.wav", "stereo", 2);
        let mut p = project(&st, BusMode::Surround51, AudioLayout::Stereo);
        p.timeline.audio_tracks[0].surround = crate::project::SurroundPan { x: -1.0, y: 1.0, ..Default::default() };
        let pcm = decode_f32(&run(&p, "WAV 5.1 Surround", "fl.wav"), None);
        let src = decode_f32(&st.path, None);
        let fl: Vec<f32> = pcm.chunks_exact(6).map(|f| f[0]).collect();
        let l: Vec<f32> = src.chunks_exact(2).map(|f| f[0]).collect();
        close(&fl, &l, "front-left pan point");
        assert!(pcm.chunks_exact(6).all(|f| f[1..].iter().all(|v| v.abs() < 1e-6)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Needs ffmpeg. `cargo test --release -p milan-engine -- --ignored --test-threads=1 subtitles_render`
    /// R39 acceptance: a track of subtitles (Titles & Text events from an SRT) renders burned in, and also as an SRT beside
    /// the file (equal to File › Export › Subtitles over the range), as a `mov_text` stream in an MP4 and a SubRip stream
    /// in an MKV.
    #[test]
    #[ignore]
    fn subtitles_render_as_a_sidecar_and_a_soft_stream() {
        use crate::subtitles::{self, Format, Target};
        use crate::render::SubsOut;
        let dir = r10_dir("subs");
        let mut p = Project::new("subs");
        (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
        let srt = "1\n00:00:00,500 --> 00:00:01,250\nFirst line\n\n2\n00:00:01,500 --> 00:00:02,750\nSecond, two\nlines ✓\n\n";
        let subs = subtitles::parse(srt, Format::Srt).unwrap();
        subtitles::insert(&mut p, &subs, Target::NewTrack, 0.0, false).unwrap();
        let find = |n: &str| BUILTIN.iter().find(|t| t.name == n).unwrap();
        let run = |t: &str, name: &str, subs: SubsOut| {
            let out = dir.join(name);
            let opts = Opts { subs, subs_track: 0, ..Opts::default() };
            let job = start(&p, find(t), out.clone(), (0.0, 3.0), opts, crate::Repaint::default());
            assert_eq!(wait(&job), Status::Done, "{t}: {:?}", job.log().map(|l| std::fs::read_to_string(l).unwrap_or_default()));
            out
        };
        let codec = |f: &Path| {
            let mut cmd = crate::proc::ffprobe();
            cmd.args(["-v", "error", "-select_streams", "s", "-show_entries", "stream=codec_name", "-of", "csv=p=0"]).arg(f);
            String::from_utf8_lossy(&cmd.output().unwrap().stdout).trim().to_string()
        };
        let mp4 = run("MP4 H.264 (AAC)", "soft.mp4", SubsOut::Embedded);
        assert_eq!(codec(&mp4), "mov_text");
        assert!(crate::media::probe_media(&mp4).unwrap().width == Some(320), "still a video");
        let mkv = run("FFV1 MKV archive", "soft.mkv", SubsOut::Embedded);
        assert_eq!(codec(&mkv), "subrip");
        let side = run("MP4 H.264 (AAC)", "side.mp4", SubsOut::Srt);
        assert_eq!(codec(&side), "");
        let written = std::fs::read_to_string(side.with_extension("srt")).unwrap();
        assert_eq!(written, subtitles::write_srt(&subtitles::cues_of(&p, 0, (0.0, 3.0))));
        assert_eq!(written, srt);
        // The stream reads back as the same cues (FFmpeg's own SubRip out of the MKV).
        let mut cmd = crate::proc::ffmpeg();
        cmd.args(["-v", "error", "-i"]).arg(&mkv).args(["-map", "0:s:0", "-f", "srt", "-"]);
        let back = subtitles::parse(&String::from_utf8_lossy(&cmd.output().unwrap().stdout), Format::Srt).unwrap();
        assert_eq!(back.cues, subs.cues);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// R22: a hardware template with hardware forced unavailable renders with the software encoder and says so in the
    /// Render As details (`resolved`), its arguments and the log; a device's encoder that did not pass likewise.
    #[test]
    fn hardware_templates_fall_back_to_software_with_a_note() {
        use crate::hw;
        let _g = hw::tests::CHOICE.lock().unwrap_or_else(|e| e.into_inner());
        let s = settings();
        let find = |n: &str| BUILTIN.iter().find(|t| t.name == n).unwrap().clone();
        let h264 = find("MP4 H.264 (hardware)");
        hw::set_table(None);
        hw::set_prefs("", "");
        let (t, note) = h264.resolved();
        assert_eq!(t.video.as_ref().unwrap().codec, "libx264");
        assert!(note.as_deref().is_some_and(|n| n.contains("not been tested yet") && n.ends_with("rendering with H.264 in software.")), "{note:?}");
        assert!(h264.video_args(&s).join(" ").starts_with("-c:v libx264 -crf 23 -preset medium -pix_fmt yuv420p"), "{:?}", h264.video_args(&s));
        // With a table: the first device that passed, with its own rate control.
        hw::set_table(Some(hw::tests::amd_table()));
        let (t, note) = h264.resolved();
        assert_eq!((t.video.as_ref().unwrap().codec.as_str(), note), ("h264_amf", None));
        assert_eq!(h264.video_args(&s).join(" "), "-c:v h264_amf -rc cqp -qp_i 23 -qp_p 23 -quality balanced -pix_fmt yuv420p");
        assert!(h264.video_line(&s, false).unwrap().contains("H.264 (AMD AMF)"));
        hw::set_prefs("", "mf");
        let hevc = find("MP4 HEVC (hardware)");
        assert_eq!(hevc.video_args(&s).join(" "), "-c:v hevc_mf -rate_control quality -quality 26 -pix_fmt yuv420p -tag:v hvc1");
        // Forced unavailable (hardware encoding Off has the same effect): software, with the note.
        hw::force_unavailable(true);
        let (t, note) = hevc.resolved();
        assert_eq!(t.video.as_ref().unwrap().codec, "libx265");
        assert!(
            note.as_deref().is_some_and(|n| n.contains("HEVC (hardware) is not available") && n.ends_with("rendering with HEVC in software.")),
            "{note:?}"
        );
        assert!(hevc.check().is_ok(), "a template that falls back still renders");
        // A concrete device encoder in a user template: kept while it passed, software otherwise; its quality scale
        // (Media Foundation's runs upwards) is not carried over.
        hw::force_unavailable(false);
        let mut user = hevc.clone();
        user.video.as_mut().unwrap().codec = "hevc_mf".into();
        user.video.as_mut().unwrap().rate = crate::render::Rate::Quality(80);
        assert_eq!(user.check(), Ok(()));
        assert_eq!(user.resolved().0.video.unwrap().codec, "hevc_mf");
        hw::set_prefs("", hw::OFF);
        let (t, note) = user.resolved();
        assert_eq!((t.video.as_ref().unwrap().codec.as_str(), t.video.as_ref().unwrap().rate), ("libx265", crate::render::Rate::Default));
        assert!(note.is_some());
        // AV1: no AV1 encoder passed on the AMD table, so Automatic falls back; the quality on SVT-AV1's scale is kept.
        hw::set_prefs("", "");
        let (t, note) = find("MP4 AV1 (hardware)").resolved();
        assert_eq!((t.video.as_ref().unwrap().codec.as_str(), t.video.as_ref().unwrap().rate), ("libsvtav1", crate::render::Rate::Quality(30)));
        assert!(note.as_deref().is_some_and(|n| n.contains("no hardware encoder for it passed")), "{note:?}");
        // Software templates are untouched.
        assert_eq!(find("YouTube 1080p").resolved().1, None);
        hw::set_table(None);
    }

    /// Needs ffmpeg and a graphics card with a working encoder (this machine: AMD AMF or Media Foundation). The probe
    /// runs (about 10 s), then a 1 s render with "MP4 H.264 (hardware)" goes through the first encoder that passed, and
    /// its file decodes as H.264. Skips when none passed. `cargo test --release -p milan-engine -- --ignored render_with_hardware_encoder`
    #[test]
    #[ignore]
    fn render_with_hardware_encoder() {
        use crate::hw;
        let _g = hw::tests::CHOICE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join("milan-agent").join(format!("hw-render-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        hw::set_table(Some(hw::probe(&std::env::temp_dir().join("milan-agent").join("hw-probe"), |_| {})));
        hw::set_prefs("", "");
        let Some(enc) = hw::encoder_for("h264") else {
            println!("SKIPPED: no hardware H.264 encoder passed on this computer");
            hw::set_table(None);
            return;
        };
        let path = dir.join("src.mp4");
        assert!(
            crate::proc::ffmpeg()
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=d=1:s=1280x720:r=30", "-pix_fmt", "yuv420p"])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let m = crate::media::probe_media(&path).unwrap();
        let mut p = Project::new("hw");
        (p.settings.width, p.settings.height, p.settings.frame_rate) = (1280, 720, 30.0);
        p.timeline.video_tracks[0].clips.push(Clip::from_media(&m, 0.0));
        p.media_pool.push(m);
        let t = BUILTIN.iter().find(|t| t.name == "MP4 H.264 (hardware)").unwrap();
        let out = dir.join("out.mp4");
        let job = start(&p, t, out.clone(), (0.0, 1.0), Opts::default(), crate::Repaint::default());
        let st = wait(&job);
        let log = std::fs::read_to_string(job.log().expect("a log")).unwrap();
        assert_eq!(st, Status::Done, "{log}");
        assert!(log.contains(&format!("-c:v {enc} ")) && !log.contains("[milan]"), "{log}");
        let m = crate::media::probe_media(&out).unwrap();
        assert_eq!((m.codec.as_deref(), m.width, m.height), (Some("h264"), Some(1280), Some(720)));
        assert!((m.duration - 1.0).abs() < 0.1, "{}", m.duration);
        println!("rendered 30 frames of 1280x720 with {enc}");
        hw::set_table(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// f32 stereo at 48 kHz of a rendered file.
    fn pcm(path: &Path) -> Vec<f32> {
        let mut cmd = crate::proc::ffmpeg();
        cmd.args(["-v", "error", "-i"]).arg(path).args(["-vn", "-ac", "2", "-ar", "48000", "-f", "f32le", "-"]);
        crate::proc::output(&mut cmd).unwrap().stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    }

    /// RGBA of frame `k` of a rendered file, decoded back with its BT.709 limited-range tags.
    fn decoded_frame(path: &Path, k: i64) -> Vec<u8> {
        let mut cmd = crate::proc::ffmpeg();
        cmd.args(["-v", "error", "-i"]).arg(path);
        cmd.args([
            "-vf",
            &format!("select=eq(n\\,{k}),scale=in_color_matrix=bt709:in_range=tv:flags=bicubic+accurate_rnd+full_chroma_int,format=rgba"),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-",
        ]);
        crate::proc::output(&mut cmd).unwrap().stdout
    }

    fn temp_audio_left() -> usize {
        let prefix = format!("milan-render-{}-", std::process::id());
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix) && e.file_name().to_string_lossy().ends_with(".f32"))
            .count()
    }

    /// Needs ffmpeg. `cargo test --release -p milan-engine -- --ignored render_e2e`
    #[test]
    #[ignore]
    fn render_e2e() {
        let dir = std::env::temp_dir().join(format!("milan-render-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, src: &str| {
            let path = dir.join(name);
            let ok = crate::proc::ffmpeg()
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", src, "-f", "lavfi", "-i", "sine=f=440:d=3"])
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p", "-c:a", "aac", "-shortest"])
                .arg(&path)
                .status()
                .unwrap()
                .success();
            assert!(ok);
            crate::media::probe_media(&path).unwrap()
        };
        let clip = |m: &MediaItem, pos: f64, dur: f64| {
            let mut c = Clip::from_media(m, pos);
            (c.duration, c.out_point) = (dur, c.in_point + dur);
            c
        };
        // Three layers: a picture at the bottom, a half-level one above it and a fading one on top; one audio event.
        let a = make("a.mp4", "testsrc2=d=3:s=320x240:r=30");
        let b = make("b.mp4", "smptebars=d=3:s=160x120:r=30");
        let c = make("c.mp4", "mandelbrot=s=320x240:r=30,trim=duration=3");
        let mut p = Project::new("e2e");
        (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
        p.timeline.video_tracks = (0..3).map(|i| Track::new(&format!("Video {i}"), TrackKind::Video)).collect();
        p.timeline.video_tracks[2].clips.push(clip(&a, 0.0, 3.0));
        p.timeline.video_tracks[1].clips.push(clip(&b, 0.5, 2.5));
        p.timeline.video_tracks[1].volume = 0.5;
        let mut top = clip(&c, 1.0, 2.0);
        top.fade_in = 1.0;
        p.timeline.video_tracks[0].clips.push(top);
        p.timeline.audio_tracks[0].clips.push(clip(&a, 0.0, 3.0));
        p.media_pool = vec![a, b, c];
        // R4a, in the parity frames below: a velocity ramp into a freeze on the bottom event, a Fade to Color envelope
        // on the middle track and a transition out to nothing on the top event's fade-out.
        {
            use crate::project::{Curve, EnvKind, Envelope, Keyframe, Keyframes, Transition};
            let env = |kind, keys: &[(f64, f32, Curve)]| Envelope {
                kind,
                points: Keyframes { keys: keys.iter().map(|&(t, v, curve)| Keyframe { t, v, curve }).collect() },
            };
            let vel = env(EnvKind::Velocity, &[(0.0, 1.0, Curve::Linear), (1.5, 0.5, Curve::Hold), (2.0, 0.0, Curve::Hold)]);
            p.timeline.video_tracks[2].clips[0].envelopes.push(vel);
            p.timeline.video_tracks[1].envelopes.push(env(EnvKind::FadeToColor, &[(0.5, 0.0, Curve::Linear), (2.5, -1.0, Curve::Linear)]));
            p.timeline.video_tracks[1].fade_colors[1] = [0, 128, 255];
            let t = &mut p.timeline.video_tracks[0].clips[0];
            (t.fade_out, t.transition_out) = (1.0, Some(Transition { plugin: "milan.tr.linear_wipe".into(), ..Default::default() }));
            // R7: a feathered negative mask on the top event and a 2D Glow on its track; Hard Light on the middle track;
            // the bottom track moving under a Video Bus Track Motion Blur Amount.
            let path =
                vec![[0.0, 0.0, 0.0, 0.0, 0.0, 0.0], [0.4, 0.0, 0.0, 0.0, 0.0, 0.0], [0.3, 1.0, 0.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0, 0.0, 0.0]];
            let mask = crate::project::Mask {
                path: Keyframes { keys: vec![Keyframe { t: 0.0, v: path, curve: Curve::Linear }] },
                mode: crate::project::MaskMode::Negative,
                opacity: 1.0,
                feather: 0.05,
                feather_type: Default::default(),
            };
            p.timeline.video_tracks[0].clips[0].masks = vec![mask];
            p.timeline.video_tracks[0].glow.on = true;
            p.timeline.video_tracks[1].composite = crate::project::Composite::HardLight;
            let m = |x| crate::project::Motion { x, w: 0.8, h: 0.8, ..Default::default() };
            p.timeline.video_tracks[2].motion =
                Keyframes { keys: vec![Keyframe { t: 0.0, v: m(-0.1), curve: Curve::Linear }, Keyframe { t: 3.0, v: m(0.1), curve: Curve::Linear }] };
            p.timeline.master.video_envelopes = vec![env(EnvKind::MotionBlur, &[(0.0, 0.1, Curve::Linear)])];
        }
        assert_eq!(content_end(&p), 3.0);
        let run = |p: &Project, t: &Template, name: &str, range: (f64, f64)| {
            let out = dir.join(name);
            let job = start(p, t, out.clone(), range, Opts::default(), crate::Repaint::default());
            assert_eq!(wait(&job), Status::Done, "{}", t.name);
            // R11: every render leaves its log, with the command and ffmpeg's own words.
            let log = std::fs::read_to_string(job.log().expect("a log")).unwrap();
            assert!(log.contains("Status:   Done") && log.contains("ffmpeg -nostdin -hide_banner") && log.contains("[info]"), "{log}");
            assert!(!partial(&out).exists());
            out
        };

        for (i, t) in BUILTIN[..5].iter().enumerate() {
            let out = run(&p, t, &format!("out{i}.{}", t.ext()), (0.0, 3.0));
            let m = crate::media::probe_media(&out).unwrap();
            assert!((m.duration - 3.0).abs() < 0.1, "{} duration {}", t.name, m.duration);
            assert_eq!(m.sample_rate, Some(48_000), "{}", t.name);
            if t.video.is_some() {
                assert_eq!((m.width, m.height), (Some(320), Some(240)), "{}", t.name);
            }
        }

        // The loop region only.
        let m = crate::media::probe_media(&run(&p, &BUILTIN[0], "loop.mp4", (1.0, 2.0))).unwrap();
        assert!((m.duration - 1.0).abs() < 0.07, "loop render {}", m.duration);

        // Parity: the ProRes render's frames are the compositor's frames at the project's rendering quality (Good, VEGAS's
        // default, for a new project).
        let out = dir.join("out2.mov");
        let mut wk = Worker::for_render();
        wk.set_plan(Arc::new(plan::compile(&p)));
        for k in [0i64, 20, 45, 80] {
            let (want, err) = wk.frame(k, 320, 240, p.settings.render_quality, None);
            assert!(err.is_none());
            let got = decoded_frame(&out, k);
            assert_eq!(got.len(), 320 * 240 * 4);
            let want: &[u8] = bytemuck::cast_slice(&want.pixels);
            // Compared in luma: ProRes 4:2:2 halves the chroma, which costs more than 2/255 on the Mandelbrot's detail
            // by itself; a wrong colour matrix or range still shows in luma.
            let y = |p: &[u8]| 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
            let mae = got.chunks_exact(4).zip(want.chunks_exact(4)).map(|(g, w)| (y(g) - y(w)).abs()).sum::<f64>() / (320.0 * 240.0);
            assert!(mae <= 2.0, "frame {k}: mean absolute luma error {mae:.2}/255");
            // And in RGB over 8x8 block means: the subsampled chroma averages out there, a swapped or mis-scaled Cb/Cr does not.
            let blocks = |p: &[u8]| {
                let mut m = vec![0.0f64; 40 * 30 * 3];
                for (i, px) in p.chunks_exact(4).enumerate() {
                    for c in 0..3 {
                        m[(i / 320 / 8 * 40 + i % 320 / 8) * 3 + c] += px[c] as f64 / 64.0;
                    }
                }
                m
            };
            let (g, w) = (blocks(&got), blocks(want));
            let mae = g.iter().zip(&w).map(|(a, b)| (a - b).abs()).sum::<f64>() / g.len() as f64;
            assert!(mae <= 2.0, "frame {k}: mean absolute RGB error of 8x8 blocks {mae:.2}/255");
        }
        drop(wk);

        // Master gain 0.5 with neutral master FX halves the rendered audio.
        let full = pcm(&dir.join("out3.wav"));
        p.timeline.master.gain = [0.5, 0.5];
        p.timeline.master.audio_fx = vec![crate::afx::test_fx("milan.afx.eq", &[]), crate::afx::test_fx("milan.afx.compressor", &[])];
        let half = pcm(&run(&p, &BUILTIN[3], "half.wav", (0.0, 3.0)));
        let peak = |v: &[f32]| v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak(&full) > 0.05 && (peak(&half) / peak(&full) - 0.5).abs() < 0.01, "{} vs {}", peak(&half), peak(&full));
        // R8a: the audio track through Bus A at -6 dB (plus a pre-volume send to a reverb chain) renders as playback mixes
        // it: the playback mixer over the same range gives the rendered samples (within 16-bit WAV rounding).
        let mut bused = p.clone();
        bused.timeline.master.gain = [1.0, 1.0];
        crate::edit::set_bus_count(&mut bused, 1);
        let bus = bused.timeline.audio.buses[0].id.clone();
        let tid = bused.timeline.audio_tracks[0].id.clone();
        crate::edit::set_track_out(&mut bused, &[tid], &crate::project::Out::Bus(bus.clone()));
        bused.timeline.audio.buses[0].volume = crate::keyframes::db_to_gain(-6.0206);
        let fx = crate::edit::insert_assignable_fx(&mut bused, vec![crate::afx::test_fx("milan.afx.reverb", &[])]).unwrap();
        crate::edit::set_send(&mut bused.timeline.audio_tracks[0], &fx, 0.25, true);
        let parity = |p: &Project, name: &str| {
            let rendered = pcm(&run(p, &BUILTIN[3], name, (0.0, 3.0)));
            let plan = plan::AudioPlan { quickfade: plan::QUICKFADE, ..plan::compile_audio(p) };
            let mut mixer = crate::mix::Mixer::ffmpeg();
            mixer.render = Some(Arc::new(std::sync::atomic::AtomicBool::new(false))); // every decoder waited for
            let mut played = vec![0.0f32; 2 * 3 * 48_000];
            for (i, b) in played.chunks_mut(2 * crate::mix::BLOCK).enumerate() {
                mixer.block(&plan, (i * crate::mix::BLOCK) as i64, b);
            }
            drop(mixer);
            let n = rendered.len().min(played.len());
            assert!(n > 2 * 47_000, "{n}");
            let worst = rendered[..n].iter().zip(&played[..n]).fold(0.0f32, |m, (a, b)| m.max((a - b.clamp(-1.0, 1.0)).abs()));
            assert!(worst < 2.0 / 32768.0, "{name}: render and playback differ by {worst}");
            rendered
        };
        parity(&bused, "bus.wav");
        // R8c: FX automation (a swept EQ band on the track, a bus compressor threshold) and an event Pan envelope render
        // as playback mixes them, and change the sound.
        let mut autod = bused.clone();
        {
            use crate::project::{Curve, EnvKind, Envelope, Keyframe, Keyframes};
            let ramp = |a: f32, b: f32| Keyframes {
                keys: vec![Keyframe { t: 0.0, v: a, curve: Curve::Linear }, Keyframe { t: 3.0, v: b, curve: Curve::Linear }],
            };
            let t = &mut autod.timeline.audio_tracks[0];
            let mut eq = crate::afx::test_fx("milan.afx.eq", &[("b2.freq", 440.0)]);
            eq.auto.insert("b2.gain".into(), ramp(-12.0, 12.0));
            t.fx.push(eq);
            t.clips[0].envelopes.push(Envelope { kind: EnvKind::Pan, points: ramp(-0.5, 0.5) });
            let mut comp = crate::afx::test_fx("milan.afx.compressor", &[("ratio", 4.0)]);
            comp.auto.insert("threshold".into(), ramp(0.0, -40.0));
            autod.timeline.audio.buses[0].fx.push(comp);
        }
        let with_auto = parity(&autod, "auto.wav");
        assert!(with_auto.iter().zip(&pcm(&dir.join("bus.wav"))).any(|(a, b)| (a - b).abs() > 0.01), "the automation is heard");
        bused.timeline.audio.fx.clear(); // the send goes with its chain: then the bus halves the track
        bused.timeline.audio_tracks[0].sends.clear();
        let via_bus = pcm(&run(&bused, &BUILTIN[3], "bus_half.wav", (0.0, 3.0)));
        assert!((peak(&via_bus) / peak(&full) - 0.5).abs() < 0.01, "{} vs {}", peak(&via_bus), peak(&full));
        // A master limiter at -1 dB, driven 24 dB into it, never lets the render past -1 dBFS.
        let mut loud = p.clone();
        loud.timeline.master.gain = [1.0, 1.0];
        loud.timeline.master.audio_fx = vec![crate::afx::test_fx("milan.afx.limiter", &[("input", 24.0), ("ceiling", -1.0)])];
        let limited = peak(&pcm(&run(&loud, &BUILTIN[3], "limited.wav", (0.0, 3.0))));
        assert!(limited <= 10f32.powf(-1.0 / 20.0) + 1e-4 && limited > 0.85, "{limited}");
        // R16c: Save loudness log next to media file writes `<name>_loud.txt` measuring what was rendered, and Tools ›
        // Generate Loudness Log measures the same mix.
        let out = dir.join("loud.wav");
        let job =
            start(&p, &BUILTIN[3], out.clone(), (0.0, 3.0), Opts { loudness_log: Some(Mode::Ebu), ..Opts::default() }, crate::Repaint::default());
        assert_eq!(wait(&job), Status::Done);
        let integrated = |t: &str| {
            t.lines()
                .find(|l| l.starts_with("Integrated loudness:"))
                .and_then(|l| l.split_whitespace().nth(2))
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap()
        };
        let text = std::fs::read_to_string(dir.join("loud_loud.txt")).unwrap();
        let mut m = crate::loudness::Meter::new(48_000, false);
        m.feed(&pcm(&out));
        assert!(
            m.integrated() > -40.0 && (integrated(&text) - m.integrated()).abs() < 0.11 && text.contains("EBU R 128"),
            "{}\n{text}",
            m.integrated()
        );
        let tool = dir.join("timeline_loud.txt");
        assert_eq!(wait(&loudness_log(&p, (0.0, 3.0), true, Mode::Atsc, tool.clone(), crate::Repaint::default())), Status::Done);
        let again = std::fs::read_to_string(&tool).unwrap();
        assert!(integrated(&again) == integrated(&text) && again.contains("ATSC A/85"), "{again}");

        // Cancel mid-render, then drop a running job (Milan closing): no output, no .partial, no temp audio.
        let mut long = p.clone();
        let c = &mut long.timeline.video_tracks[2].clips[0];
        (c.duration, c.out_point) = (600.0, 600.0); // the last frame holds: long enough to still be running
        for (k, drop_it) in [(0, false), (1, true)] {
            let out = dir.join(format!("cancelled{k}.mp4"));
            let job = start(&long, &BUILTIN[1], out.clone(), (0.0, 600.0), Opts::default(), crate::Repaint::default());
            let until = Instant::now() + Duration::from_secs(30);
            while !(job.fraction() > AUDIO_SHARE as f32 && partial(&out).exists()) {
                assert!(job.status() == Status::Running && Instant::now() < until, "{:?}", job.status());
                std::thread::sleep(Duration::from_millis(20));
            }
            if drop_it {
                drop(job);
            } else {
                job.cancel();
                assert_eq!(wait(&job), Status::Cancelled);
            }
            assert!(!out.exists() && !partial(&out).exists(), "cancel {k} left output");
        }
        assert_eq!(temp_audio_left(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// R6a, needs ffmpeg: nested timelines render as their events do flat on the parent's timeline. The picture shows
    /// the parent's track below through the child's transparency; the sound is the child's master bus, also played
    /// reversed (through ffmpeg). `cargo test --release -p milan-engine -- --ignored nested_render_matches_flat`
    #[test]
    #[ignore]
    fn nested_render_matches_flat() {
        let dir = std::env::temp_dir().join(format!("milan-render-nested-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, args: &[&str]| {
            let path = dir.join(name);
            assert!(crate::proc::ffmpeg().args(["-v", "error", "-y"]).args(args).arg(&path).status().unwrap().success());
            crate::media::probe_media(&path).unwrap()
        };
        let a = make(
            "a.mov",
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=d=3:s=320x240:r=30",
                "-f",
                "lavfi",
                "-i",
                "sine=f=440:d=3:r=48000",
                "-c:v",
                "libx264",
                "-qp",
                "0",
                "-pix_fmt",
                "yuv444p",
                "-c:a",
                "pcm_s16le",
                "-shortest",
            ],
        );
        let bars = make("bars.mp4", &["-f", "lavfi", "-i", "smptebars=d=4:s=320x240:r=30", "-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"]);
        let clip = |m: &MediaItem, pos: f64, inp: f64, dur: f64| {
            let mut c = Clip::from_media(m, pos);
            (c.in_point, c.duration, c.out_point) = (inp, dur, inp + dur);
            c
        };
        let new = |name: &str| {
            let mut p = Project::new(name);
            (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
            p
        };
        // Child 1: `a` from 0.5 s in, at 0.5 s for 2 s, fading in; its sound at -6 dB for 1.5 s.
        let mut child = new("child");
        let mut v = clip(&a, 0.5, 0.5, 2.0);
        v.fade_in = 0.5;
        child.timeline.video_tracks[0].clips.push(v);
        let mut s = clip(&a, 0.5, 0.5, 1.5);
        s.gain_db = -6.0;
        child.timeline.audio_tracks[0].clips.push(s);
        child.media_pool.push(a.clone());
        child.save(&dir.join("child.mnle")).unwrap();
        // Child 2 (sound only in the parent): 1 s long (a solid fills it), `a`'s 1.0..1.8 s at 0.1 s, -6 dB.
        let mut child2 = new("child2");
        let solid = crate::plugins::find("milan.gen.solid").unwrap();
        let g = MediaItem {
            id: "g".into(),
            media_type: crate::project::MediaType::Image,
            duration: 86400.0,
            generator: Some(crate::plugins::new_fx(solid, None)),
            ..Default::default()
        };
        child2.timeline.video_tracks[0].clips.push(clip(&g, 0.0, 0.0, 1.0));
        let mut s2 = clip(&a, 0.1, 1.0, 0.8);
        s2.gain_db = -6.0;
        child2.timeline.audio_tracks[0].clips.push(s2.clone());
        child2.media_pool = vec![a.clone(), g];
        child2.save(&dir.join("child2.mnle")).unwrap();
        // Nested: the bars below, child 1 at 0.5 s; child 2 reversed at 0.2 s on a second audio track.
        let (n, n2) = (crate::media::probe_media(&dir.join("child.mnle")).unwrap(), crate::media::probe_media(&dir.join("child2.mnle")).unwrap());
        assert!(n.nested && n.duration == 2.5 && n2.duration == 1.0);
        let mut nested = new("nested");
        nested.timeline.video_tracks = vec![Track::new("Nested", TrackKind::Video), Track::new("Bars", TrackKind::Video)];
        nested.timeline.video_tracks[1].clips.push(clip(&bars, 0.0, 0.0, 3.5));
        nested.timeline.video_tracks[0].clips.push(Clip::from_media(&n, 0.5));
        nested.timeline.audio_tracks[0].clips.push(Clip::from_media(&n, 0.5));
        nested.timeline.add_audio_track();
        nested.timeline.audio_tracks[1].clips.push(Clip { reverse: true, ..Clip::from_media(&n2, 0.2) });
        nested.media_pool = vec![bars.clone(), n, n2];
        // Flat: the same events straight on the parent's tracks.
        let mut flat = nested.clone();
        let later = |c: &Clip, by: f64| Clip { position: c.position + by, ..c.clone() };
        flat.timeline.video_tracks[0].clips = child.timeline.video_tracks[0].clips.iter().map(|c| later(c, 0.5)).collect();
        flat.timeline.audio_tracks[0].clips = child.timeline.audio_tracks[0].clips.iter().map(|c| later(c, 0.5)).collect();
        // Reversed in a 1 s event at 0.2 s, child 2's 0.1..0.9 s lands at 0.3..1.1 s, backwards.
        flat.timeline.audio_tracks[1].clips = vec![Clip { reverse: true, ..later(&s2, 0.2) }];
        flat.media_pool = vec![bars, a];
        let run = |p: &Project, t: &Template, name: &str| {
            let out = dir.join(name);
            let job = start(p, t, out.clone(), (0.0, 3.5), Opts::default(), crate::Repaint::default());
            assert_eq!(wait(&job), Status::Done, "{name}");
            out
        };
        let (pn, pf) = (run(&nested, &BUILTIN[2], "nested.mov"), run(&flat, &BUILTIN[2], "flat.mov"));
        for k in [10i64, 20, 35, 45, 60, 80, 95] {
            let (g, w) = (decoded_frame(&pn, k), decoded_frame(&pf, k));
            assert_eq!(g.len(), 320 * 240 * 4);
            let mae = g.iter().zip(&w).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / g.len() as f64;
            assert!(mae <= 0.5, "frame {k}: nested and flat differ by {mae:.2}/255 on average");
        }
        let (sn, sf) = (pcm(&run(&nested, &BUILTIN[3], "nested.wav")), pcm(&run(&flat, &BUILTIN[3], "flat.wav")));
        assert!(sn.len() == sf.len() && sn.len() >= 2 * 167_000, "{} {}", sn.len(), sf.len());
        let peak = |v: &[f32]| v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak(&sn[2 * 14_400..2 * 52_800]) > 0.03, "the nested sound plays, forward and reversed");
        // Reversed, the child's quickfade ramps land one sample off the flat event's (a fade-out's last sample is a
        // fade-in's first), within 10 ms of the reversed event's edges at 0.3 s and 1.1 s.
        let edge = |i: usize| [14_400usize, 52_800].iter().any(|&e| i / 2 + 480 >= e && i / 2 < e + 480);
        let worst =
            |at_edge: bool| sn.iter().zip(&sf).enumerate().filter(|(i, _)| edge(*i) == at_edge).fold(0.0f32, |m, (_, (a, b))| m.max((a - b).abs()));
        assert!(worst(false) < 2.0 / 32768.0, "nested and flat sound differ by {}", worst(false));
        assert!(worst(true) < 1e-3, "at the quickfades: {}", worst(true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// R17b, needs ffmpeg: a cut multicamera track renders its active takes. Two cameras (red with a 440 Hz tone, blue
    /// with 880 Hz) on two video and two audio tracks are made one multicamera track; take 2 is chosen at 1 s with Edit
    /// Multicamera Audio with Video, so picture and sound both cut there; the grid is only a preview, never rendered.
    /// `cargo test --release -p milan-engine -- --ignored multicam_render_cuts_between_cameras`
    #[test]
    #[ignore]
    fn multicam_render_cuts_between_cameras() {
        let dir = std::env::temp_dir().join(format!("milan-render-multicam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, color: &str, hz: u32| {
            let path = dir.join(name);
            let (v, a) = (format!("color=c={color}:d=3:s=320x240:r=30"), format!("sine=f={hz}:d=3:r=48000"));
            assert!(
                crate::proc::ffmpeg()
                    .args([
                        "-v",
                        "error",
                        "-y",
                        "-f",
                        "lavfi",
                        "-i",
                        &v,
                        "-f",
                        "lavfi",
                        "-i",
                        &a,
                        "-c:v",
                        "libx264",
                        "-qp",
                        "0",
                        "-pix_fmt",
                        "yuv444p",
                        "-c:a",
                        "pcm_s16le",
                        "-shortest"
                    ])
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            crate::media::probe_media(&path).unwrap()
        };
        let (a, b) = (make("a.mov", "red", 440), make("b.mov", "blue", 880));
        let mut p = Project::new("multicam");
        (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
        p.timeline.video_tracks = vec![Track::new("Camera A", TrackKind::Video), Track::new("Camera B", TrackKind::Video)];
        p.timeline.audio_tracks = vec![Track::new("A", TrackKind::Audio), Track::new("B", TrackKind::Audio)];
        for (k, m) in [&a, &b].into_iter().enumerate() {
            let c = Clip { duration: 2.0, ..Clip::from_media(m, 0.0) };
            p.timeline.video_tracks[k].clips.push(c.clone());
            p.timeline.audio_tracks[k].clips.push(Clip { id: format!("audio{k}"), ..c });
        }
        p.media_pool = vec![a, b];
        let ids: Vec<String> =
            p.timeline.video_tracks.iter().chain(&p.timeline.audio_tracks).flat_map(|t| t.clips.iter().map(|c| c.id.clone())).collect();
        crate::edit::create_multicam(&mut p, &ids).unwrap();
        assert!(crate::edit::switch_take(&mut p, true, 1.0, None, 1) && crate::edit::switch_take(&mut p, false, 1.0, None, 1));
        assert_eq!((p.timeline.video_tracks.len(), p.timeline.audio_tracks.len()), (1, 1));
        let run = |t: &Template, name: &str| {
            let out = dir.join(name);
            let job = start(&p, t, out.clone(), (0.0, 2.0), Opts::default(), crate::Repaint::default());
            assert_eq!(wait(&job), Status::Done, "{name}");
            out
        };
        let mov = run(&BUILTIN[2], "cut.mov");
        let rgb = |k: i64| {
            let f = decoded_frame(&mov, k);
            let c = (120 * 320 + 160) * 4;
            (f[c], f[c + 1], f[c + 2])
        };
        let (red, blue) = (|(r, _, b): (u8, u8, u8)| r > 200 && b < 60, |(r, _, b): (u8, u8, u8)| b > 200 && r < 60);
        for k in [0, 15, 29] {
            assert!(red(rgb(k)), "frame {k}: {:?}", rgb(k));
        }
        for k in [30, 45, 59] {
            assert!(blue(rgb(k)), "frame {k}: {:?}", rgb(k));
        }
        // The sound: 440 Hz before the cut, 880 Hz after (zero crossings of the left channel over 0.5 s).
        let s = pcm(&run(&BUILTIN[3], "cut.wav"));
        let hz = |t0: f64| {
            let l: Vec<f32> = s.iter().step_by(2).skip((t0 * 48_000.0) as usize).take(24_000).copied().collect();
            l.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count() as f64
        };
        assert!((hz(0.25) - 440.0).abs() < 4.0 && (hz(1.25) - 880.0).abs() < 4.0, "{} Hz, {} Hz", hz(0.25), hz(1.25));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// R6b, needs ffmpeg: a timeline renders the same before and after Create Nested Timeline. The video events are on
    /// one track with Track Motion (the nested event goes on it); the audio events on two tracks (a new track), the
    /// first one starting where the nested event does, so its edge is quickfaded once, as before. The nested event's
    /// waveform and picture come from the engine. `cargo test --release -p milan-engine -- --ignored create_nested_renders_the_same`
    #[test]
    #[ignore]
    fn create_nested_renders_the_same() {
        let dir = std::env::temp_dir().join(format!("milan-render-create-nested-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, args: &[&str]| {
            let path = dir.join(name);
            assert!(crate::proc::ffmpeg().args(["-v", "error", "-y"]).args(args).arg(&path).status().unwrap().success());
            crate::media::probe_media(&path).unwrap()
        };
        let a = make(
            "a.mov",
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=d=3:s=320x240:r=30",
                "-f",
                "lavfi",
                "-i",
                "sine=f=440:d=3:r=48000",
                "-c:v",
                "libx264",
                "-qp",
                "0",
                "-pix_fmt",
                "yuv444p",
                "-c:a",
                "pcm_s16le",
                "-shortest",
            ],
        );
        let bars = make("bars.mp4", &["-f", "lavfi", "-i", "smptebars=d=4:s=320x240:r=30", "-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"]);
        let clip = |m: &MediaItem, pos: f64, inp: f64, dur: f64| {
            let mut c = Clip::from_media(m, pos);
            (c.in_point, c.duration, c.out_point) = (inp, dur, inp + dur);
            c
        };
        let mut p = Project::new("parent");
        (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
        p.timeline.video_tracks = vec![Track::new("Top", TrackKind::Video), Track::new("Bars", TrackKind::Video)];
        let motion = crate::project::Motion { w: 0.6, h: 0.6, x: 30.0, ..Default::default() };
        p.timeline.video_tracks[0].motion =
            crate::project::Keyframes { keys: vec![crate::project::Keyframe { t: 0.0, v: motion, curve: crate::project::Curve::Linear }] };
        p.timeline.video_tracks[1].clips.push(clip(&bars, 0.0, 0.0, 3.5));
        let mut v = clip(&a, 0.5, 0.5, 1.2);
        v.fade_in = 0.4;
        p.timeline.video_tracks[0].clips.extend([v, clip(&a, 1.9, 0.0, 1.1)]);
        let mut s = clip(&a, 0.5, 0.5, 1.5);
        s.gain_db = -6.0;
        p.timeline.audio_tracks[0].clips.push(s);
        p.timeline.add_audio_track();
        p.timeline.audio_tracks[1].clips.push(clip(&a, 1.2, 1.0, 1.0));
        p.media_pool = vec![a, bars];
        p.save(&dir.join("parent.mnle")).unwrap();
        let run = |p: &Project, t: &Template, name: &str| {
            let out = dir.join(name);
            let job = start(p, t, out.clone(), (0.0, 3.5), Opts::default(), crate::Repaint::default());
            assert_eq!(wait(&job), Status::Done, "{name}");
            out
        };
        let (pf, sf) = (run(&p, &BUILTIN[2], "before.mov"), pcm(&run(&p, &BUILTIN[3], "before.wav")));
        let ids: Vec<String> = [&p.timeline.video_tracks[0], &p.timeline.audio_tracks[0], &p.timeline.audio_tracks[1]]
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
            .collect();
        let child = dir.join("parent_Untitled Timeline.mnle");
        assert_eq!(crate::edit::nested_file_name(&dir.join("parent.mnle")), child);
        let new = crate::edit::create_nested(&mut p, &ids, &child, &[], crate::nested::probe).unwrap();
        // A grouped pair: the video on Top (it keeps its motion), the audio on a new track above the two.
        assert_eq!((new.len(), p.timeline.video_tracks.len(), p.timeline.audio_tracks.len()), (2, 2, 3));
        let (vc, ac) = (&p.timeline.video_tracks[0].clips[0], &p.timeline.audio_tracks[0].clips[0]);
        assert!(vc.group.is_some() && vc.group == ac.group && (vc.position, vc.in_point, vc.duration) == (0.5, 0.5, 2.5));
        assert!(p.timeline.audio_tracks[1].clips.is_empty() && p.timeline.audio_tracks[2].clips.is_empty());
        let (pn, sn) = (run(&p, &BUILTIN[2], "after.mov"), pcm(&run(&p, &BUILTIN[3], "after.wav")));
        for k in [5i64, 15, 20, 30, 45, 60, 70, 90, 100] {
            let (g, w) = (decoded_frame(&pn, k), decoded_frame(&pf, k));
            assert_eq!(g.len(), 320 * 240 * 4);
            let mae = g.iter().zip(&w).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / g.len() as f64;
            assert!(mae <= 0.5, "frame {k}: before and after differ by {mae:.2}/255 on average");
        }
        assert!(sn.len() == sf.len() && sn.len() >= 2 * 167_000, "{} {}", sn.len(), sf.len());
        let peak = |v: &[f32]| v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak(&sn) > 0.1, "the nested sound plays");
        let worst = sn.iter().zip(&sf).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(worst < 2.0 / 32768.0, "before and after differ by {worst}");
        // Thumbnails and waveforms of the nested event: the engine's picture and the child's mix.
        let peaks = crate::nested::peaks(&child, 100.0);
        assert!(peaks.len() == 2 && peaks[0].len() >= 240 && peak(&peaks[0]) > 0.1, "{}", peaks[0].len());
        let at = |t: f64| crate::nested::frame(&child, t, 160, 120, crate::decode::Quality::Good).unwrap();
        assert!(
            at(1.0).pixels.iter().all(|p| p.a() == 255) && at(1.8).pixels.iter().all(|p| p.a() == 0),
            "the child's picture, transparent between its events"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// ffprobe's view of a rendered file: streams, chapters, format duration; video frames counted.
    fn probe(path: &Path) -> serde_json::Value {
        let mut cmd = crate::proc::ffprobe();
        cmd.args(["-v", "error", "-count_frames", "-show_entries", "stream=codec_name,codec_type,width,height,r_frame_rate,channels,sample_rate,field_order,pix_fmt,sample_aspect_ratio,nb_read_frames:format=duration", "-show_chapters", "-of", "json"]).arg(path);
        serde_json::from_slice(&crate::proc::output(&mut cmd).unwrap().stdout).unwrap()
    }

    fn stream<'a>(j: &'a serde_json::Value, kind: &str) -> Option<&'a serde_json::Value> {
        j["streams"].as_array()?.iter().find(|s| s["codec_type"] == kind)
    }

    /// R12: two short renders through the queue, one after the other, from the snapshots taken when they were queued
    /// (the project is emptied right after: both still render it), checked with ffprobe; a queued job cancelled before
    /// its turn never renders, and the encoder runs below normal priority. Needs ffmpeg.
    /// `cargo test --release -p milan-engine -- --ignored render_queue_e2e`
    #[test]
    #[ignore]
    fn render_queue_e2e() {
        let dir = std::env::temp_dir().join(format!("milan-render-queue-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mp4");
        let ok = crate::proc::ffmpeg()
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=d=2:s=320x240:r=30", "-f", "lavfi", "-i", "sine=f=440:d=2"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(&src)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let m = crate::media::probe_media(&src).unwrap();
        let mut p = Project::new("queue");
        (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
        let mut c = Clip::from_media(&m, 0.0);
        (c.duration, c.out_point) = (2.0, c.in_point + 2.0);
        p.timeline.video_tracks[0].clips.push(c.clone());
        p.timeline.audio_tracks[0].clips.push(c);
        p.media_pool = vec![m];
        let ctx = crate::Repaint::default();
        let mut q = crate::render::RenderQueue::load(dir.join("queue.json"));
        let wav = BUILTIN.iter().find(|t| t.name == "WAV audio only").unwrap();
        let a = q.add(&p, &BUILTIN[0], dir.join("a.mp4"), (0.0, 2.0), Opts::default()).unwrap();
        let b = q.add(&p, wav, dir.join("b.wav"), (0.0, 1.5), Opts::default()).unwrap();
        let c = q.add(&p, &BUILTIN[0], dir.join("c.mp4"), (0.0, 2.0), Opts::default()).unwrap();
        p.timeline.video_tracks[0].clips.clear(); // edits after queueing change nothing queued
        p.timeline.audio_tracks[0].clips.clear();
        q.cancel(&c);
        let until = Instant::now() + Duration::from_secs(120);
        let (mut done, mut low) = (Vec::new(), false);
        while q.busy() {
            assert!(Instant::now() < until, "the queue did not finish");
            done.extend(q.tick(&ctx));
            let running: Vec<_> = q.jobs.iter().filter(|j| j.state == crate::render::JobState::Running).collect();
            assert!(running.len() <= 1, "one render at a time");
            if q.job(&a).unwrap().state == crate::render::JobState::Running {
                assert_eq!(q.job(&b).unwrap().state, crate::render::JobState::Queued, "in list order");
            }
            low |= below_normal_ffmpeg();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(done, [a.clone(), b.clone()]);
        assert!(low, "the encoder runs below normal priority");
        let st = |id: &str| q.job(id).unwrap().state.clone();
        assert_eq!((st(&a), st(&b), st(&c)), (crate::render::JobState::Done, crate::render::JobState::Done, crate::render::JobState::Cancelled));
        assert!(!dir.join("c.mp4").exists() && !q.job(&a).unwrap().snapshot.exists());
        let j = probe(&dir.join("a.mp4"));
        let v = stream(&j, "video").unwrap();
        assert_eq!((v["codec_name"].as_str(), v["width"].as_u64(), v["height"].as_u64()), (Some("h264"), Some(320), Some(240)));
        assert_eq!(stream(&j, "audio").unwrap()["codec_name"], "aac");
        let d = |j: &serde_json::Value| j["format"]["duration"].as_str().and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
        assert!((d(&j) - 2.0).abs() < 0.07, "{}", d(&j));
        let j = probe(&dir.join("b.wav"));
        assert!(stream(&j, "video").is_none() && stream(&j, "audio").unwrap()["codec_name"].as_str().unwrap().starts_with("pcm_"));
        assert!((d(&j) - 1.5).abs() < 0.01, "{}", d(&j));
        assert!(q.jobs.iter().take(2).all(|j| j.log.as_ref().is_some_and(|l| l.exists())), "each render leaves its log");
        // The saved queue says the same after a restart.
        q.remove(&c);
        drop(q);
        let back = crate::render::RenderQueue::load(dir.join("queue.json"));
        assert_eq!(
            back.jobs.iter().map(|j| (&j.id, &j.state)).collect::<Vec<_>>(),
            [(&a, &crate::render::JobState::Done), (&b, &crate::render::JobState::Done)]
        );
        drop(back);
        std::fs::remove_dir(dir.join("queue")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An ffmpeg child of this process is running at below-normal priority.
    #[cfg(windows)]
    fn below_normal_ffmpeg() -> bool {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
        use windows_sys::Win32::System::Threading::*;
        let me = std::process::id();
        // SAFETY: a snapshot walked with a correctly sized entry; every handle opened is closed.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut found = false;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                let name = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]);
                if e.th32ParentProcessID == me && name.eq_ignore_ascii_case("ffmpeg.exe") {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                    if !h.is_null() {
                        found |= GetPriorityClass(h) == BELOW_NORMAL_PRIORITY_CLASS;
                        CloseHandle(h);
                    }
                }
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
            found
        }
    }

    #[cfg(not(windows))]
    fn below_normal_ffmpeg() -> bool {
        true
    }

    /// R11: 2 s with every built-in template, each output checked with ffprobe (codec, size, rate, channels, length to
    /// a frame); the results go into docs/FORMAT_SUPPORT.md's render table. Then interlacing, rotation, letterbox,
    /// alpha, chapters, a frame rate conform, and a refused combination. Needs ffmpeg.
    /// `cargo test --release -p milan-engine -- --ignored render_templates_e2e`
    #[test]
    #[ignore]
    fn render_templates_e2e() {
        let dir = std::env::temp_dir().join(format!("milan-render-tpl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mp4");
        let ok = crate::proc::ffmpeg()
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=d=3:s=320x240:r=30", "-f", "lavfi", "-i", "sine=f=440:d=3"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(&src)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let m = crate::media::probe_media(&src).unwrap();
        let mut p = Project::new("tpl");
        (p.settings.width, p.settings.height, p.settings.frame_rate) = (320, 240, 30.0);
        let mut c = Clip::from_media(&m, 0.0);
        (c.duration, c.out_point) = (3.0, c.in_point + 3.0);
        p.timeline.video_tracks[0].clips.push(c.clone());
        p.timeline.audio_tracks[0].clips.push(c);
        p.media_pool = vec![m];
        p.timeline.markers.push(crate::project::Marker { position: 0.5, name: "Intro = start".into(), color: [255, 0, 0] });
        p.timeline.regions.push(crate::project::Region { start: 1.0, end: 1.5, name: "Chorus".into() });
        let render = |p: &Project, t: &Template, name: &str, range: (f64, f64), opts: Opts| {
            let out = dir.join(name);
            let job = start(p, t, out.clone(), range, opts, crate::Repaint::default());
            (wait(&job), out, job.log())
        };
        let mut table = String::from("| Template | Format | Video | Audio | Checked with ffprobe |\n|---|---|---|---|---|\n");
        for t in BUILTIN.iter() {
            let first = if t.sequence() {
                format!("{}_000000.{}", t.name.replace(' ', "_"), t.ext())
            } else {
                format!("{}.{}", t.name.replace([' ', '(', ')'], "_"), t.ext())
            };
            let (status, out, log) = render(&p, t, &first, (0.0, 2.0), Opts::default());
            assert_eq!(status, Status::Done, "{}: {}", t.name, log.map(|l| std::fs::read_to_string(l).unwrap()).unwrap_or_default());
            assert!(!partial(&out).exists(), "{}", t.name);
            let j = probe(&out);
            let s = &p.settings;
            let mut seen = Vec::new();
            if let Some(v) = &t.video {
                let vs = stream(&j, "video").unwrap_or_else(|| panic!("{}: no video {j}", t.name));
                let want = match v.codec.as_str() {
                    "libx264" => "h264",
                    "libx265" => "hevc",
                    "libsvtav1" => "av1",
                    "libvpx-vp9" => "vp9",
                    "libvpx" => "vp8",
                    "mpeg2video" => "mpeg2video",
                    "prores_ks" => "prores",
                    "dnxhd" => "dnxhd",
                    "tiff" => "tiff",
                    // R22: the hardware templates' device encoder, or software when none passed.
                    "h264_hw" => "h264",
                    "hevc_hw" => "hevc",
                    "av1_hw" => "av1",
                    c => c,
                };
                assert_eq!(vs["codec_name"], want, "{}", t.name);
                let (w, h) = v.size(s, true);
                assert_eq!((vs["width"].as_u64(), vs["height"].as_u64()), (Some(w as u64), Some(h as u64)), "{}", t.name);
                if t.sequence() {
                    let n = std::fs::read_dir(&dir)
                        .unwrap()
                        .flatten()
                        .filter(|e| e.file_name().to_string_lossy().starts_with(&t.name.replace(' ', "_")))
                        .count();
                    assert_eq!(n, 60, "{}: frames", t.name);
                    for k in 0..60 {
                        let _ = std::fs::remove_file(dir.join(format!("{}_{k:06}.{}", t.name.replace(' ', "_"), t.ext())));
                    }
                    seen.push(format!("{} {w}x{h}, 60 files", vs["codec_name"].as_str().unwrap()));
                } else {
                    assert_eq!(vs["r_frame_rate"], "30/1", "{}", t.name);
                    let n: i64 = vs["nb_read_frames"].as_str().and_then(|n| n.parse().ok()).unwrap_or(0);
                    assert!((n - 60).abs() <= 1, "{}: {n} frames", t.name);
                    seen.push(format!("{} {} {w}x{h} 30 fps, {n} frames", vs["codec_name"].as_str().unwrap(), vs["pix_fmt"].as_str().unwrap_or("")));
                }
            }
            if let Some(a) = &t.audio {
                let au = stream(&j, "audio").unwrap_or_else(|| panic!("{}: no audio {j}", t.name));
                assert_eq!(au["channels"].as_u64(), Some(a.channels as u64), "{}", t.name);
                let rate = a.sample_rate(s.sample_rate, &t.container);
                assert_eq!(au["sample_rate"].as_str(), Some(rate.to_string().as_str()), "{}", t.name);
                seen.push(format!("{} {rate} Hz {}ch", au["codec_name"].as_str().unwrap(), a.channels));
            }
            if !t.sequence() {
                let d: f64 = j["format"]["duration"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0.0);
                // To a frame; AAC's and Opus's encoder priming adds up to one more audio frame.
                assert!((d - 2.0).abs() <= 1.0 / 30.0 + 0.025, "{}: {d} s", t.name);
                seen.push(format!("{d:.3} s"));
                std::fs::remove_file(&out).unwrap();
            }
            let line = |x: Option<String>| x.unwrap_or_else(|| "-".into());
            table += &format!(
                "| {} | {} | {} | {} | {} |\n",
                t.name,
                t.format(),
                line(t.video_line(&p.settings, true)),
                line(t.audio_line(&p.settings)),
                seen.join("; ")
            );
        }

        // Interlaced MPEG-2 (upper field first) at 29.97 from the 30p project: woven fields, conformed rate.
        let mut ts = BUILTIN.iter().find(|t| t.name == "MPEG-2 TS").unwrap().clone();
        let v = ts.video.as_mut().unwrap();
        (v.field, v.fps, v.size) = (Some(FieldOrder::Upper), Some(29.97), Some((720, 480)));
        let (st, out, _) = render(&p, &ts, "interlaced.m2ts", (0.0, 2.0), Opts::default());
        assert_eq!(st, Status::Done);
        let j = probe(&out);
        let vs = stream(&j, "video").unwrap();
        assert_eq!(
            (vs["field_order"].as_str(), vs["r_frame_rate"].as_str(), vs["width"].as_u64()),
            (Some("tt"), Some("30000/1001"), Some(720)),
            "{j}"
        );
        let mut idet = crate::proc::ffmpeg();
        idet.args(["-hide_banner", "-i"]).arg(&out).args(["-vf", "idet", "-f", "null", "-"]);
        let said = String::from_utf8_lossy(&crate::proc::output(&mut idet).unwrap().stderr).into_owned();
        // ffmpeg reports idet twice (its first, empty report is from probing): the larger count.
        let tff: u32 = said
            .lines()
            .filter(|l| l.contains("Multi frame detection"))
            .filter_map(|l| l.split("TFF:").nth(1)?.split_whitespace().next()?.parse().ok())
            .max()
            .unwrap_or(0);
        assert!(tff > 30, "the fields move (testsrc2 scrolls): {said}");
        table += &format!(
            "| (custom) MPEG-2 TS 720x480 29.97i | MPEG-2 Transport Stream | upper field first | AC-3 | {} {} fields, TFF frames by idet {tff} |\n",
            vs["codec_name"].as_str().unwrap(),
            vs["field_order"].as_str().unwrap()
        );

        // Rotation 90 with a project-size template renders portrait; Stretch off letterboxes into a fixed frame.
        let mut r = p.clone();
        r.settings.rotation = 90;
        let (st, out, _) = render(&r, &BUILTIN[0], "rot.mp4", (0.0, 1.0), Opts::default());
        assert_eq!(st, Status::Done);
        assert_eq!((probe(&out)["streams"][0]["width"].as_u64(), probe(&out)["streams"][0]["height"].as_u64()), (Some(240), Some(320)));
        let (st, out, _) = render(&r, &BUILTIN[0], "unrot.mp4", (0.0, 1.0), Opts { rotate: false, ..Opts::default() });
        assert_eq!(st, Status::Done);
        assert_eq!(probe(&out)["streams"][0]["width"].as_u64(), Some(320));
        let mut wide = BUILTIN[0].clone();
        wide.video.as_mut().unwrap().size = Some((640, 240));
        let (st, out, _) = render(&p, &wide, "letterbox.mp4", (0.0, 1.0), Opts::default());
        assert_eq!(st, Status::Done);
        let px = decoded_frame(&out, 10);
        let at = |x: usize, y: usize| px[(y * 640 + x) * 4..][..3].to_vec();
        assert!(at(20, 120).iter().all(|&c| c < 20) && at(620, 120).iter().all(|&c| c < 20), "black bars");
        assert!(at(320, 120).iter().any(|&c| c > 40), "the picture in the middle");
        let (st, out, _) = render(&p, &wide, "stretch.mp4", (0.0, 1.0), Opts { stretch: true, ..Opts::default() });
        assert_eq!(st, Status::Done);
        let px = decoded_frame(&out, 10);
        assert!(px[(120 * 640 + 20) * 4..][..3].iter().any(|&c| c > 40), "no bars when stretched");

        // ProRes 4444 keeps transparency where no event covers the frame (the event ends at 1 s).
        let mut short = p.clone();
        let c = &mut short.timeline.video_tracks[0].clips[0];
        (c.duration, c.out_point) = (1.0, c.in_point + 1.0);
        let alpha = BUILTIN.iter().find(|t| t.name == "ProRes 4444 (alpha)").unwrap();
        let (st, out, _) = render(&short, alpha, "alpha.mov", (0.0, 2.0), Opts::default());
        assert_eq!(st, Status::Done);
        assert_eq!(stream(&probe(&out), "video").unwrap()["pix_fmt"], "yuva444p12le", "ProRes 4444 decodes as 12-bit with alpha");
        let alpha_of = |k: i64| {
            let mut cmd = crate::proc::ffmpeg();
            cmd.args(["-v", "error", "-i"]).arg(&out).args([
                "-vf",
                &format!("select=eq(n\\,{k}),format=rgba"),
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-",
            ]);
            let px = crate::proc::output(&mut cmd).unwrap().stdout;
            px[(120 * 320 + 160) * 4 + 3]
        };
        assert_eq!((alpha_of(10), alpha_of(45)), (255, 0));

        // Markers and regions become MP4 chapters when asked.
        let (st, out, _) = render(&p, &BUILTIN[0], "chapters.mp4", (0.0, 2.0), Opts { markers: true, ..Opts::default() });
        assert_eq!(st, Status::Done);
        let ch = probe(&out)["chapters"].as_array().cloned().unwrap_or_default();
        let titles: Vec<&str> = ch.iter().filter_map(|c| c["tags"]["title"].as_str()).collect();
        assert_eq!(titles, ["Intro = start", "Chorus"], "{ch:?}");
        assert!(probe(&dir.join("rot.mp4"))["chapters"].as_array().is_none_or(|c| c.is_empty()), "none unless asked");

        // An invalid combination is refused before ffmpeg runs, and the log says why.
        let mut bad = BUILTIN.iter().find(|t| t.name == "VP9 WebM").unwrap().clone();
        bad.container = "mov".into();
        assert_eq!(bad.check(), Err("QuickTime cannot hold VP9 video.".into()));
        let (st, out, log) = render(&p, &bad, "bad.mov", (0.0, 1.0), Opts::default());
        assert_eq!(st, Status::Failed("QuickTime cannot hold VP9 video.".into()));
        assert!(!out.exists() && std::fs::read_to_string(log.unwrap()).unwrap().contains("Status:   Failed: QuickTime cannot hold VP9 video."));

        // The table, between its markers in docs/FORMAT_SUPPORT.md.
        let doc = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("crates/milan-engine").join("docs").join("FORMAT_SUPPORT.md");
        // R40b: the notes on 8-bit-only handling that R40b's float pipeline answers.
        let text = std::fs::read_to_string(&doc)
            .unwrap_or_default()
            .replace("clip) and Radiance HDR is tone-mapped first, until R40b's float pipeline.", "clip) and Radiance HDR is tone-mapped first in an 8-bit project; a 32-bit floating point project keeps OpenEXR in\nfloat (R40b, below the render table).")
            .replace("HDR output (an HDR timeline and HDR render) is R40b.", "An HDR timeline and HDR renders are R40b's (below the render table).");
        let (a, b) = ("<!-- render-table:start -->", "<!-- render-table:end -->");
        const FLOAT: &str = "\n**10-bit, HDR and float (R40b).** In a 32-bit floating point project (Project Properties › Video › Pixel format) 10-bit and wider sources decode at 16 bits and OpenEXR / float TIFF in float (values above 1.0 kept), frames compose in float and go to the encoder at 16 bits (OpenEXR: linear float), so the 10-bit templates (ProRes, DNxHR HQX / 444, CineForm, HEVC Main10, FFV1 10-bit) keep 10 bits; an 8-bit project renders as before. HDR10 (HEVC: Rec.2020, PQ, mastering display and content light level SEI; ProRes 4444 XQ: tagged) and HLG templates write the project's HDR view transform, or an SDR project with SDR white at 203 cd/m². ACES: the AP0 / AP1 color spaces and ACEScc / ACEScct are exact, the ACES SDR output transforms are a fitted curve; OpenColorIO itself is not available (C++ with no Rust port), so an exact OCIO transform is baked into a .cube LUT and chosen as the view transform.\n";
        let body = format!(
            "{a}\nGenerated by `render_templates_e2e` ({}), {} UTC: 2 s of a 320x240 30 fps, {} Hz project.\n\n{table}{FLOAT}{b}",
            ffmpeg_version(),
            utc(std::time::SystemTime::now()),
            p.settings.sample_rate
        );
        let new = match (text.find(a), text.find(b)) {
            (Some(i), Some(k)) => format!("{}{body}{}", &text[..i], &text[k + b.len()..]),
            _ => format!("{text}{body}\n"),
        };
        std::fs::write(&doc, new).unwrap();
        assert_eq!(temp_audio_left(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
