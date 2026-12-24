//! Timeline -> video and audio plans (pure). The only code that interprets the timeline for preview and playback:
//! `compile` once per edit, `frame_plan` once per frame, resolving everything to plain numbers;
//! `compile_audio` once per edit for the mixer.
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use crate::decode::Quality;
use crate::edit::src_time;
use crate::composite::Affine;
use crate::nested::{self, NestedMix};
use crate::{generate, lut};
use crate::plugins::{self, FxEval, PluginKind};
use crate::raster::MaskPlan;
use crate::project::{
    AudioSettings, AutoMode, BlurType, Bus, ChannelMap, Clip, Composite, Curve, EnvKind, Envelope, Fx, Halo, Keyframes, MaskMode, MediaItem,
    MediaType, Motion, Out, PanCrop, PanType, Project, Resample, BusMode, AudioLayout, SurroundPan,
};

/// A picture source as the decoders need it.
#[derive(Clone)]
pub struct MediaRef {
    pub id: Arc<str>,
    pub path: PathBuf,
    /// Display size (already swapped for 90/270 rotation; ffmpeg autorotates).
    pub w: u32,
    pub h: u32,
    pub duration: f64,
    /// Source frame rate, 0 if unknown.
    pub fps: f64,
    pub still: bool,
    pub has_alpha: bool,
    /// ffmpeg `in_color_matrix`, None = auto.
    pub matrix: Option<&'static str>,
    pub codec: Option<String>,
    /// The deinterlace filter (Project Properties › Deinterlace method) for an interlaced source, else "".
    pub deint: &'static str,
    /// A ready video proxy (`proxy::ready`), decoded instead of `path` at Draft and Preview quality.
    pub proxy: Option<PathBuf>,
    /// The frame rate `SrcAt::sf` counts in: 0 for the project's; the source's own when a higher-rate source plays
    /// slower or faster, so slow motion reaches every source frame.
    pub grid: f64,
    /// Where a subclip starts in its file (0 for a whole file): `sf` counts from the file's start.
    pub offset: f64,
    /// The file's video stream decoded (`-map 0:v:N`, Stream ▸).
    pub stream: u32,
    /// Optical Flow: frames are motion-interpolated onto the grid (ffmpeg minterpolate) instead of repeated.
    pub flow: bool,
    /// R40a: the view transform filters ahead of the scaler (`color::view_transform`; "" for an SDR source). A proxy
    /// was made through it already, so it is not applied again when the proxy is read.
    pub pre: String,
    /// R38: input options before `-i` (an image sequence's `-f image2 -start_number N -framerate R`).
    pub input: Vec<String>,
    /// R40b: in a 32-bit floating point project, how the source decodes (8, 16 bits or float) and comes into the
    /// working space (`wide::Working::source`); None in an 8-bit project.
    pub wide: Option<Arc<crate::wide::Input>>,
    /// GPU upload: the planes this source's decoder can give instead of RGBA (`yuv`), when a picture `w` x `h` of it
    /// converts to the RGBA the decoder would give exactly: 8-bit 4:2:0 or 4:2:2, even-sized, opaque, no view transform,
    /// a known matrix, in an 8-bit project. None: always RGBA.
    pub planes: Option<crate::yuv::Yuv>,
}

/// Every field but `planes` (how its pictures travel to the GPU, not what they are), as `derive(Debug)` writes them:
/// a frame plan's Debug text is what a prerendered section's hash is made of (`range_hash`).
impl std::fmt::Debug for MediaRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaRef")
            .field("id", &self.id)
            .field("path", &self.path)
            .field("w", &self.w)
            .field("h", &self.h)
            .field("duration", &self.duration)
            .field("fps", &self.fps)
            .field("still", &self.still)
            .field("has_alpha", &self.has_alpha)
            .field("matrix", &self.matrix)
            .field("codec", &self.codec)
            .field("deint", &self.deint)
            .field("proxy", &self.proxy)
            .field("grid", &self.grid)
            .field("offset", &self.offset)
            .field("stream", &self.stream)
            .field("flow", &self.flow)
            .field("pre", &self.pre)
            .field("input", &self.input)
            .field("wide", &self.wide)
            .finish()
    }
}

impl MediaRef {
    /// The file `q` decodes instead of the source: the proxy at Draft and Preview; Good, Best and render never use it.
    pub fn proxy_for(&self, q: Quality) -> Option<&Path> {
        self.proxy.as_deref().filter(|_| matches!(q, Quality::Draft | Quality::Preview))
    }

    /// GPU upload: the planes a `w` x `h` picture of this source decodes to for the GPU compositor (`planes`, at the
    /// source's own size and read from the source, not its proxy).
    pub fn planes_at(&self, w: u32, h: u32, q: Quality) -> Option<crate::yuv::Yuv> {
        self.planes.filter(|_| (w, h) == (self.w, self.h) && self.proxy_for(q).is_none())
    }

    /// GPU upload, preview only: the planes a scaled Draft or Preview picture of this source (`w` x `h` other than the
    /// size of the file read: the source, or at those qualities its proxy, which keeps the source's layout, range and
    /// matrix) decodes to: 4:2:2 at the picture's size (`yuv::Yuv::preview`), scaled by the quality's scaler, which
    /// converts within a few in 255 of the RGBA decoder's picture, not exactly. None: RGBA, or `planes_at`'s exact
    /// planes. Never for a render (`DecoderPool::scaled`).
    pub fn preview_planes_at(&self, w: u32, h: u32, q: Quality) -> Option<crate::yuv::Yuv> {
        let read = match self.proxy_for(q) {
            // `proxy::args`: at most 1280 wide; a source with planes is shown at its coded size.
            Some(_) => self.w.min(1280),
            None => self.w,
        };
        let scaled = w != read || (self.proxy_for(q).is_none() && h != self.h);
        let y = self.planes.filter(|_| matches!(q, Quality::Draft | Quality::Preview) && scaled && w >= 2 && w % 2 == 0 && h >= 1)?;
        Some(y.preview())
    }

    /// How the file is decoded besides its id (the file, deinterlace filter, view transform, colour matrix and input
    /// options), which change in an 8-bit project without the id: decoders and cached frames are told apart by it.
    /// FNV-1a, stable across builds (the disk cache keeps it).
    pub fn look(&self) -> u64 {
        let s = format!("{}\n{}\n{}\n{:?}\n{}", self.path.display(), self.deint, self.pre, self.matrix, self.input.join(" "));
        s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
    }
}

#[derive(Debug, Clone)]
pub struct VideoPlan {
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub fps_str: String,
    /// Bottom track first.
    pub tracks: Vec<VTrack>,
    /// Video Output FX.
    out_fx: Vec<Fx>,
    /// The Video Bus Track's envelopes and Fade Colors; Project Properties › Motion blur type.
    bus_envs: Vec<Envelope>,
    bus_colors: [[u8; 3]; 2],
    blur_type: BlurType,
    /// Content end (seconds).
    pub end: f64,
    /// R11: frames keep their transparency (a render template with an alpha channel); preview is over black.
    pub alpha: bool,
    /// R33b: the project's pixel aspect ratio (OFX plug-ins are told it).
    pub par: f64,
    /// R40b: the working space of a 32-bit floating point project (None: 8-bit).
    pub working: Option<Arc<crate::wide::Working>>,
}

impl VideoPlan {
    /// R11: a render decodes the sources themselves, whatever its quality (VEGAS never renders from proxies).
    pub fn without_proxies(mut self) -> Self {
        for e in self.tracks.iter_mut().flat_map(|t| t.events.iter_mut()) {
            if e.m.proxy.is_some() {
                e.m = Arc::new(MediaRef { proxy: None, ..(*e.m).clone() });
            }
            // R6a: nor inside a nested timeline.
            if let Some(Ok(child)) = &mut e.nested {
                *child = Arc::new((**child).clone().without_proxies());
            }
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct VTrack {
    composite: Composite,
    compositor: Option<Fx>,
    /// A compositing child (composited into the parent above), and a parent (the track below is its child) with its
    /// Parent Composite Mode and Parent Motion.
    child: bool,
    parent: Option<(Composite, Keyframes<Motion>)>,
    shadow: Option<Keyframes<Halo>>,
    glow: Option<Keyframes<Halo>>,
    bypass_blur: bool,
    level: f32,
    level_env: Option<Envelope>,
    /// Track Mute envelope (1 shown, 0 hidden) and Fade to Color envelope with the [top, bottom] Fade Colors.
    mute_env: Option<Envelope>,
    fade_env: Option<Envelope>,
    fade_colors: [[u8; 3]; 2],
    motion: Keyframes<Motion>,
    fx: Vec<Fx>,
    /// Stable-sorted by position: on ties the later Vec entry is on top.
    events: Vec<VEvent>,
    /// R18b: an Adjustment Track (its FX adjust what is below), and the track's Adjustment Events by position.
    adjust: bool,
    adjust_events: Vec<Clip>,
}

#[derive(Debug, Clone)]
struct VEvent {
    c: Clip,
    m: Arc<MediaRef>,
    /// The media's generator (generated media only).
    generator: Option<Fx>,
    /// The media length the event repeats (`edit::loop_len`).
    looped: Option<f64>,
    /// Resampled: the two source frames around each frame's time are blended (`m.grid` is the source's rate).
    blend: bool,
    /// R6a: a nested timeline's plan, or why it is offline.
    nested: Option<Result<Arc<VideoPlan>, Arc<str>>>,
    /// R57: the media's Media FX, run before the Event FX.
    media_fx: Vec<Fx>,
}

/// One frame, resolved: tracks bottom to top.
#[derive(Debug, Clone)]
pub struct FramePlan {
    /// R11: composed over transparency (a render with an alpha channel), not black.
    pub alpha: bool,
    pub layers: Vec<TrackPlan>,
    pub out_fx: Vec<FxEval>,
    /// The Video Bus Track's Fade to Color, after the Video Output FX.
    pub fade: Option<([u8; 3], f32)>,
    /// Motion blur and supersampling: the frame is the weighted mean of the frame planned at these time offsets
    /// (`frame_plan_at`); empty = this plan alone.
    pub samples: Vec<(f64, f32)>,
    /// R33 temporal: the plans of the frames around this one, when an OFX plug-in on it reads other frames.
    pub around: Option<Arc<Around>>,
}

#[derive(Debug, Clone)]
pub struct TrackPlan {
    pub mode: Composite,
    pub opacity: f32,
    /// Track Motion in normalised frame coordinates.
    pub motion: Affine,
    /// 3D Source Alpha with depth or X / Y rotation: the track's frame (0..1) to the output frame (0..1), projective
    /// (row-major 3x3). It replaces `motion` for drawing.
    pub persp: Option<[f64; 9]>,
    /// Track FX, applied before Track Motion.
    pub fx: Vec<FxEval>,
    /// Fade to Color: the track's picture (after its FX and Track Motion) goes this far (0..=1) to this colour.
    pub fade: Option<([u8; 3], f32)>,
    /// The Custom mode's compositor.
    pub compositor: Option<FxEval>,
    /// Composited into the group of the parent above it, not onto the tracks below.
    pub child: bool,
    /// A compositing parent: its children are composited first, then this track over them with `mode`; the group
    /// then goes through Parent Motion onto the tracks below with the Parent Composite Mode.
    pub parent: Option<(Composite, Affine)>,
    /// Track Motion 2D Shadow and 2D Glow.
    pub shadow: Option<Halo>,
    pub glow: Option<Halo>,
    pub items: Vec<Item>,
    /// R18b: effect chains run on what is below this track (the frame so far, or its compositing group), each mixed in at
    /// its strength: an Adjustment Track's FX at its level, then each Adjustment Event's FX at its alpha.
    pub adjust: Vec<(Vec<FxEval>, f32)>,
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // a frame plan's layers hold a few items; boxing every event would cost an allocation each
pub enum Item {
    Event(EventPlan),
    /// A transition from `a` into `b` at progress `p` (None = transparent: a lone fade-in, or a fade-out to nothing);
    /// `kind` None (an unknown plug-in) dissolves.
    Mix {
        a: Option<EventPlan>,
        b: Option<EventPlan>,
        p: f32,
        kind: Option<FxEval>,
    },
}

#[derive(Debug, Clone)]
pub struct EventPlan {
    pub src: SrcAt,
    /// Normalised source (0..1) to normalised frame (0..1): Pan/Crop, then fit to the project frame.
    pub place: Affine,
    pub alpha: f32,
    /// Event FX, applied to the source before Pan/Crop.
    pub fx: Vec<FxEval>,
    /// Resampling: the next source frame and its weight, blended into `src` before the FX.
    pub next: Option<(i64, f32)>,
    /// Switches › Reduce Interlace Flicker: a vertical 1-2-1 blur of the source, before the FX.
    pub flicker: bool,
    /// Pan/Crop masks, applied to the source after its FX.
    pub masks: Vec<MaskPlan>,
}

#[derive(Debug, Clone)]
pub struct SrcAt {
    pub m: Arc<MediaRef>,
    /// Source frame on the project-fps grid (or `m.grid`); None for a still.
    pub sf: Option<i64>,
    /// Generated media: the generator and its time (0 unless it animates, so a static one renders once).
    pub generator: Option<(FxEval, f64)>,
    /// R6a: a nested timeline: its frame, composed instead of decoding `m`.
    pub nested: Option<Box<Nested>>,
}

/// R6a: a nested timeline's frame, or why it is offline (the preview says so, as for a missing file).
#[derive(Debug, Clone)]
pub enum Nested {
    /// The child's frame plan; several with their weights when its own Video Bus Track blurs motion.
    Frame(Vec<(FramePlan, f32)>),
    Offline(Arc<str>),
}

impl FramePlan {
    /// Identity of the composited picture: equal keys give equal frames.
    // shortcut: hashes the Debug text (shortest round-trip floats, so every value counts); a few µs per frame.
    pub fn key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        format!("{self:?}").hash(&mut h);
        // A LUT re-exported or edited in place changes the picture but not the plan.
        for p in self.fx().into_iter().flat_map(lut::paths) {
            std::fs::metadata(p).and_then(|m| m.modified()).ok().hash(&mut h);
        }
        h.finish()
    }

    /// Every effect this frame runs: Video Output, track and event FX, and those of its nested timelines.
    pub fn fx(&self) -> Vec<&FxEval> {
        let mut v: Vec<&FxEval> = self.out_fx.iter().collect();
        for l in &self.layers {
            v.extend(&l.fx);
            v.extend(l.adjust.iter().flat_map(|a| &a.0));
            v.extend(&l.compositor);
            for i in &l.items {
                let evs: Vec<&EventPlan> = match i {
                    Item::Event(e) => vec![e],
                    Item::Mix { a, b, .. } => a.iter().chain(b).collect(),
                };
                for e in evs {
                    v.extend(&e.fx);
                    if let Some(Nested::Frame(fs)) = e.src.nested.as_deref() {
                        v.extend(fs.iter().flat_map(|f| f.0.fx()));
                    }
                }
            }
        }
        v
    }
}

/// ffmpeg colour matrix for a probed `color_space`; untagged HD video is bt709 (images keep ffmpeg's choice: JPEG is BT.601).
/// Shared with the Trimmer and thumbnails so a clip looks the same everywhere.
pub fn matrix(m: &MediaItem) -> Option<&'static str> {
    match m.color_matrix.as_deref() {
        Some("bt709") => Some("bt709"),
        Some("bt470bg") => Some("bt470"),
        Some("smpte170m") => Some("smpte170m"),
        Some("smpte240m") => Some("smpte240m"),
        Some("fcc") => Some("fcc"),
        Some("bt2020nc" | "bt2020c") => Some("bt2020"),
        _ if m.media_type == MediaType::Video && m.height.unwrap_or(1080) >= 720 => Some("bt709"),
        _ => None,
    }
}

/// R38: the `-i` input of `m` as every ffmpeg reader opens it: a still image sequence through the image2 demuxer at its
/// rate (`-ss` then seeks by frame number), anything else by path.
pub fn input_args(input: &[String], path: &Path) -> Vec<String> {
    let mut a: Vec<String> = input.to_vec();
    a.extend(["-i".to_string(), path.to_string_lossy().into_owned()]);
    a
}

/// R41: how far ahead of a seek the readers start in a file without a seek index (MPEG transport and program streams,
/// a spanned clip's concat list). ffmpeg seeks those by byte position and then waits for the next keyframe, so an
/// input `-ss` alone lands up to a GOP late; starting this much earlier and dropping the frames before the target is
/// exact for GOPs up to this long.
pub const PREROLL: f64 = 3.0;

/// R41/R38: how much earlier than a seek the readers of `path` must start: `PREROLL` for a stream ffmpeg cannot seek
/// to a keyframe before a time, all of it for an animation (GIF, animated WebP, APNG: a seek lands between frames that
/// depend on the ones before), 0 for the rest.
pub fn preroll(path: &Path) -> f64 {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    match ext.as_str() {
        "ts" | "m2ts" | "mts" | "m2t" | "mpg" | "mpeg" | "vob" | "m2v" | "ffconcat" => PREROLL,
        "gif" | "webp" | "png" | "apng" => f64::INFINITY,
        _ => 0.0,
    }
}

/// R38: the input options of `m` (`MediaRef::input`), and the path ffmpeg reads (a sequence's pattern).
pub fn source_input(m: &MediaItem) -> (Vec<String>, PathBuf) {
    match &m.sequence {
        Some(seq) => (
            ["-f", "image2", "-pattern_type", "sequence", "-start_number", &seq.start.to_string(), "-framerate", &crate::render::fps_str(seq.fps)]
                .map(String::from)
                .to_vec(),
            seq.input_path(&m.path),
        ),
        None => (Vec::new(), m.path.clone()),
    }
}

/// The picture source of `m` as the decoders read it in a project with settings `s` (None for sound, offline media
/// and unknown generators); R37's corpus test decodes through this.
#[cfg(test)]
pub fn source_ref(m: &MediaItem, s: &crate::project::ProjectSettings) -> Option<MediaRef> {
    media_ref(m, (s.width.max(2) & !1, s.height.max(2) & !1), s)
}

/// `project` is the project frame size, which generated media without a size of its own render at.
/// R11: with Adjust source media on, a source keeps its shape in a project of non-square pixels (its square-pixel
/// width counts `par` times fewer project pixels) and an interlaced one is deinterlaced; off, it is used as it is.
/// R37: an offline item (an unsupported codec) draws nothing rather than something else.
fn media_ref(m: &MediaItem, project: (u32, u32), s: &crate::project::ProjectSettings) -> Option<MediaRef> {
    if m.unsupported.is_some() {
        return None;
    }
    let generator = m.generator.as_ref();
    match generator {
        // A generator this build does not know draws nothing.
        Some(g) if plugins::find(&g.plugin).is_none_or(|i| i.kind != PluginKind::Generator) => return None,
        None if !matches!(m.media_type, MediaType::Video | MediaType::Image) => return None,
        _ => {}
    }
    // R18b: generated media keeps the size it was made at (Tools › Scripting › Resize Generated Media sets it to the
    // project's); generated media from before R18b has none and follows the project.
    let (w, h) = match (m.width, m.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
        _ if generator.is_some() => project,
        _ => (1920, 1080),
    };
    let par = if s.adjust_media && s.par > 0.0 { s.par } else { 1.0 };
    let w = if generator.is_some() { w } else { ((w as f64 / par).round() as u32).max(1) };
    let (input, path) = source_input(m);
    // R40a: an HDR or wide-gamut source reaches the Rec.709 timeline through the view transform; R38: a linear still
    // through its transfer. The scaler's matrix is left to the transform's RGB output then.
    let pre = if generator.is_some() { String::new() } else { crate::color::view_transform(m, s.color_management) };
    let matrix8 = if pre.is_empty() { matrix(m) } else { None };
    let mut proxy = crate::proxy::is_video(m).then(|| crate::proxy::ready(&m.path)).flatten();
    // R40b: a float project decodes 10-bit and wider sources at 16 bits (or in float) and brings each into its working
    // space; such a source is another picture of the file, under an id of its own (its own decoders and cache).
    let (id, pre, matrix, wide) = match crate::wide::Working::of(s).filter(|_| generator.is_none()) {
        Some(wk) => {
            let (input, pre_w, matrix_w) = wk.source(m, &pre, matrix8);
            let same = input.depth == crate::wide::Depth::B8 && pre_w == pre && matrix_w == matrix8;
            let id: Arc<str> =
                if same { m.id.as_str().into() } else { format!("{}@{:?}{}", m.id, input.depth, if wk.hdr_in { "a" } else { "" }).into() };
            // A proxy is SDR as the 8-bit transform made it: not for a source that comes in as HDR scene light.
            if wk.hdr_in && m.hdr().is_some() {
                proxy = None;
            }
            (id, pre_w, matrix_w, Some(Arc::new(input)))
        }
        None => (m.id.as_str().into(), pre, matrix8, None),
    };
    // R57: Rotate 90° turns the picture as it is decoded, after the view transform (no proxy: `proxy::is_video`; no
    // planes: a turn is a filter, so the picture comes as RGBA); a file Refresh read again is another picture (its own
    // decoders and frames).
    let pre = format!("{pre}{}", crate::edit::turn_filter(m.turn));
    let id: Arc<str> = if m.reread > 0 { format!("{id}~{}", m.reread).into() } else { id };
    let planes = (generator.is_none() && wide.is_none() && pre.is_empty() && !m.has_alpha && m.width == Some(w) && w % 2 == 0 && h % 2 == 0)
        .then(|| yuv_of(m.planes.as_deref()?, matrix?))
        .flatten();
    Some(MediaRef {
        id,
        path,
        w,
        h,
        duration: m.duration,
        fps: m.frame_rate.unwrap_or(0.0),
        still: m.media_type == MediaType::Image || generator.is_some(),
        has_alpha: m.has_alpha || generator.is_some(),
        matrix,
        codec: m.codec.clone(),
        deint: if m.interlaced && s.adjust_media { s.deinterlace.filter() } else { "" },
        proxy,
        grid: 0.0,
        offset: m.file_time(0.0),
        stream: 0,
        flow: false,
        pre,
        input,
        wide,
        planes,
    })
}

/// GPU upload: `MediaItem::planes` ("yuv420p tv") with the matrix the RGBA decoder is told.
fn yuv_of(planes: &str, matrix: &str) -> Option<crate::yuv::Yuv> {
    use crate::yuv::{Matrix, Sub, Yuv};
    let (fmt, range) = planes.split_once(' ')?;
    let sub = match fmt {
        "yuv420p" | "yuvj420p" => Sub::S420,
        "yuv422p" | "yuvj422p" => Sub::S422,
        _ => return None,
    };
    Some(Yuv { sub, full: range == "pc", matrix: Matrix::of(matrix)? })
}

/// How event `c` shows source `m` in a project at `fps`: the source variant to decode (its grid, stream and Optical
/// Flow) and whether neighbouring source frames are blended (Switches › resample radios, Project Properties › Resample
/// mode). Smart (and Optical Flow) act when the source rate differs from the project's or the event plays off speed.
fn event_source(m: &Arc<MediaRef>, item: &MediaItem, c: &Clip, mode: Resample, fps: f64) -> (Arc<MediaRef>, bool) {
    let off_speed = (c.rate - 1.0).abs() > 1e-9 || crate::velocity::of(c).is_some();
    let moving = !m.still && m.fps > 0.0;
    let off_rate = moving && ((m.fps - fps).abs() > fps * 1e-3 || off_speed);
    let flow = mode == Resample::OpticalFlow && off_rate;
    // A 60p source at normal speed in a 30p project lands on whole source frames: there is nothing between to blend.
    let ratio = m.fps / fps;
    let aligned = !off_speed && ratio >= 1.0 - 1e-6 && (ratio - ratio.round()).abs() < 1e-6;
    let blend = !flow
        && moving
        && !aligned
        && match mode {
            Resample::Force => true,
            Resample::Smart => off_rate,
            _ => false,
        };
    // Off normal speed, a source with more frames than the project is read on its own frame grid, as is a blended one;
    // Optical Flow makes the frames slow motion shows (the project rate over the playback rate).
    let fine = moving && m.fps > fps * 1.001 && off_speed;
    let grid = if flow {
        if off_speed { fps / c.rate } else { 0.0 }
    } else if blend || fine {
        m.fps
    } else {
        0.0
    };
    // A stream or Optical Flow is another picture of the file: its own id keeps its decoders and cached frames apart.
    let stream = if m.still { 0 } else { c.stream.min(item.streams(true) - 1) };
    let m = if grid == m.grid && stream == 0 && !flow {
        m.clone()
    } else {
        let id: Arc<str> = if stream > 0 || flow { format!("{}#{stream}{}", m.id, if flow { "f" } else { "" }).into() } else { m.id.clone() };
        // A proxy is made from the first video stream.
        let proxy = m.proxy.clone().filter(|_| stream == 0);
        // The planes were probed on the first video stream too.
        let planes = m.planes.filter(|_| stream == 0);
        Arc::new(MediaRef { id, grid, stream, flow, proxy, planes, ..(**m).clone() })
    };
    (m, blend)
}

/// R57: the Media FX events of `item` run (looked up in `p`'s own pool: a nested timeline's item is rebuilt from its
/// child): Video FX for a picture, Audio FX for sound-only media.
fn media_fx(p: &Project, item: &MediaItem) -> Vec<Fx> {
    p.media_pool.iter().find(|m| m.id == item.id).map_or(Vec::new(), |m| m.fx.clone())
}

pub fn compile(p: &Project) -> VideoPlan {
    compile_in(p, &nested::stack_of(p))
}

/// R6a: `p` compiled inside the projects of `stack` (its own file last, when it has one): a nested timeline that is one
/// of them is offline.
pub fn compile_in(p: &Project, stack: &[PathBuf]) -> VideoPlan {
    let s = &p.settings;
    // 30000/1001, not 29.97: frame n is at n × 1001 / 30000 s, on the same grid as the ruler and the mixer.
    let fps = crate::project::exact_fps(s.frame_rate.max(1.0));
    // Even: an odd size (an imported VEGAS project) cannot be encoded 4:2:0.
    let (w, h) = (s.width.max(2) & !1, s.height.max(2) & !1);
    let kids = nested::children(p, stack);
    // A nested timeline as its child is now (length, size, rate).
    let refs: HashMap<&str, (Arc<MediaRef>, &MediaItem)> = p
        .media_pool
        .iter()
        .map(|m| kids.get(m.id.as_str()).map_or(m, |k| &k.0))
        .filter_map(|m| Some((m.id.as_str(), (Arc::new(media_ref(m, (w, h), s)?), m))))
        .collect();
    // Parent / child in the whole list (a muted parent leaves its children to composite on their own); the top track
    // cannot be a child.
    // shortcut: one level of compositing children (VEGAS nests further); add a parent stack if nested groups are asked for.
    let all = &p.timeline.video_tracks;
    let is_child = |i: usize| all[i].child && all[..i].iter().any(|t| !t.child);
    let is_parent = |i: usize| !is_child(i) && all.get(i + 1).is_some_and(|_| is_child(i + 1));
    let tracks = p
        .timeline
        .shown_video_tracks()
        .rev()
        .map(|t| {
            let i = all.iter().position(|x| x.id == t.id).unwrap_or(0);
            let mut events: Vec<VEvent> = t
                .clips
                .iter()
                .filter(|c| !c.muted && c.duration > 0.0 && !c.adjustment)
                .filter_map(|c| {
                    let (m, item) = refs.get(c.media_id.as_deref()?)?;
                    let nested = kids.get(item.id.as_str()).map(|k| k.1.as_ref().map(|c| c.video.clone()).map_err(|e| e.as_str().into()));
                    // shortcut: a nested timeline shows its own frames, never blended or flowed to another rate; resample
                    // it like footage if mixed-rate nesting asks for it.
                    let (m, blend) =
                        if nested.is_some() { (m.clone(), false) } else { event_source(m, item, c, c.resample.unwrap_or(s.resample), fps) };
                    let media_fx = media_fx(p, item);
                    Some(VEvent {
                        m,
                        blend,
                        generator: item.generator.clone(),
                        looped: crate::edit::loop_len(c, item),
                        c: c.clone(),
                        nested,
                        media_fx,
                    })
                })
                .collect();
            events.sort_by(|a, b| a.c.position.total_cmp(&b.c.position));
            let env = |kind| t.envelopes.iter().find(|e| e.kind == kind && !e.points.keys.is_empty()).cloned();
            let halo = |h: &crate::project::Halo2D| h.on.then(|| h.keys.clone());
            VTrack {
                composite: t.composite,
                compositor: t.compositor.clone().filter(|_| t.composite == Composite::Custom),
                child: is_child(i),
                parent: is_parent(i).then(|| (t.parent_mode, t.parent_motion.clone())),
                shadow: halo(&t.shadow),
                glow: halo(&t.glow),
                bypass_blur: t.bypass_blur,
                level: t.volume.clamp(0.0, 1.0),
                level_env: t.envelopes.iter().find(|e| e.kind == EnvKind::CompositeLevel).cloned(),
                mute_env: env(EnvKind::Mute),
                fade_env: env(EnvKind::FadeToColor),
                fade_colors: t.fade_colors,
                motion: t.motion.clone(),
                fx: t.fx.clone(),
                events,
                adjust: t.adjustment,
                adjust_events: t.clips.iter().filter(|c| c.adjustment && !c.muted && c.duration > 0.0).cloned().collect(),
            }
        })
        .collect();
    VideoPlan {
        w,
        h,
        fps,
        fps_str: crate::render::fps_str(fps),
        tracks,
        out_fx: p.timeline.master.video_fx.clone(),
        bus_envs: p.timeline.master.video_envelopes.iter().filter(|e| !e.points.keys.is_empty()).cloned().collect(),
        bus_colors: p.timeline.master.fade_colors,
        blur_type: s.motion_blur,
        end: crate::render::content_end(p),
        alpha: false,
        par: if s.par > 0.0 { s.par } else { 1.0 },
        working: crate::wide::Working::of(s).map(Arc::new),
    }
}

/// The enabled, known plug-ins of a chain at `t`; OFX ones also get their frame (R33b: `full_h` is the height of the
/// pictures they get at full quality, which sets their render scale).
/// `len`: how long the chain's input runs (seconds: an event's length, else the timeline's), its OFX frame range.
fn evals(chain: &[Fx], t: f64, full_h: u32, p: &VideoPlan, len: f64) -> Vec<FxEval> {
    let frame = |f: &Fx, mut e: FxEval| {
        crate::aex::note_blob(f);
        crate::ofx::add_frame_vals(&mut e, &f.id, crate::ofx::restored(f), t, full_h as f64, p.fps, p.par);
        crate::ofx::add_colourspace(&mut e, p.working.as_deref());
        // R33 temporal: its keyframes (parameters at other times) and its input's frame range.
        crate::ofx::add_curves(&mut e, f);
        crate::ofx::add_range(&mut e, 0.0, ((len * p.fps).ceil() - 1.0).max(0.0));
        crate::mvfx::frame_vals(&mut e, t, p.fps);
        e
    };
    chain.iter().filter(|f| f.enabled).filter_map(|f| plugins::eval(f, t).map(|e| frame(f, e))).collect()
}

/// Frame shown at time `t` (the cursor's frame).
pub fn frame_at(t: f64, fps: f64) -> i64 {
    (t * fps + 1e-6).floor() as i64
}

/// Loop region in frames: [first frame, one past the last frame shown before the wrap).
pub fn loop_frames((a, b): (f64, f64), fps: f64) -> (i64, i64) {
    (frame_at(a, fps), (b * fps - 1e-6).ceil() as i64)
}

/// Where playback ends: the content end, or the loop end when looping past it.
pub fn effective_end(content_end: f64, loop_: Option<(f64, f64)>) -> f64 {
    loop_.map_or(content_end, |(_, b)| content_end.max(b))
}

/// Gain through a fade of `len` seconds, `x` seconds from its silent end.
pub fn fade(curve: Curve, x: f64, len: f64) -> f32 {
    if len > 0.0 { curve.shape(x / len) as f32 } else { 1.0 }
}

fn env_at(envs: &[Envelope], kind: EnvKind, t: f64) -> f32 {
    envs.iter().find(|e| e.kind == kind).map_or(1.0, |e| e.at(t).clamp(0.0, 1.0))
}

/// Pan/Crop: the crop rectangle (normalised to the source, negative size = flip, `rot` degrees) fitted into the frame;
/// with `keep_aspect` off (Switches › Maintain Aspect Ratio) stretched to fill it.
pub fn place(pc: PanCrop, (sw, sh): (f64, f64), (w, h): (f64, f64), keep_aspect: bool) -> Affine {
    let (cw, ch) = ((pc.w.abs() as f64 * sw).max(1e-6), (pc.h.abs() as f64 * sh).max(1e-6));
    let (sx, sy) = if keep_aspect { ((w / cw).min(h / ch), (w / cw).min(h / ch)) } else { (w / cw, h / ch) };
    Affine::scale(sw, sh)
        .then(Affine::translate(-pc.cx as f64 * sw, -pc.cy as f64 * sh))
        // The crop frame turns one way, so the picture turns the other.
        .then(Affine::rotate(-pc.rot as f64))
        .then(Affine::scale(sx * pc.w.signum() as f64, sy * pc.h.signum() as f64))
        .then(Affine::translate(w / 2.0, h / 2.0))
        .then(Affine::scale(1.0 / w, 1.0 / h))
}

/// Track Motion: size about the frame centre, rotate, then move the centre by (x, y) frame sizes.
pub fn motion(m: Motion, (w, h): (f64, f64)) -> Affine {
    Affine::scale(w, h)
        .then(Affine::translate(-w / 2.0, -h / 2.0))
        .then(Affine::scale(m.w as f64, m.h as f64))
        .then(Affine::rotate(m.rot as f64))
        .then(Affine::translate((0.5 + m.x as f64) * w, (0.5 + m.y as f64) * h))
        .then(Affine::scale(1.0 / w, 1.0 / h))
}

/// 3D Track Motion (3D Source Alpha): the track's frame (0..1) to the output frame (0..1) through a camera `w` (one
/// frame width) in front of the frame, as a row-major projective 3x3; None when there is no depth or X / Y rotation
/// (`motion` is exact then).
// shortcut: the camera distance is one frame width (VEGAS's is not documented); measure it against VEGAS if it matters.
pub fn motion3d(m: Motion, (w, h): (f64, f64)) -> Option<[f64; 9]> {
    if m.z == 0.0 && m.rx == 0.0 && m.ry == 0.0 {
        return None;
    }
    let d = w;
    let (sz, cz) = (m.rot as f64).to_radians().sin_cos();
    let (sy, cy) = (m.ry as f64).to_radians().sin_cos();
    let (sx, cx) = (m.rx as f64).to_radians().sin_cos();
    // Rx · Ry · Rz applied to a point in the track's plane (z = 0).
    let rot = |x: f64, y: f64| {
        let (x, y) = (cz * x - sz * y, sz * x + cz * y);
        let (x, z) = (cy * x, -sy * x);
        let (y, z) = (cx * y - sx * z, sx * y + cx * z);
        [x, y, z]
    };
    let (pw, ph) = (w * m.w as f64, h * m.h as f64);
    let (c0, c1) = (rot(pw, 0.0), rot(0.0, ph));
    let o = rot(-pw / 2.0, -ph / 2.0);
    let c2 = [o[0] + m.x as f64 * w, o[1] + m.y as f64 * h, o[2] - m.z as f64 * w];
    // Screen: (d X + w/2 (d + Z), d Y + h/2 (d + Z), d + Z), in output frames.
    let col = |c: [f64; 3], one: f64| [(d * c[0] + w / 2.0 * (c[2] + d * one)) / w, (d * c[1] + h / 2.0 * (c[2] + d * one)) / h, c[2] + d * one];
    let (a, b, c) = (col(c0, 0.0), col(c1, 0.0), col(c2, 1.0));
    Some([a[0], b[0], c[0], a[1], b[1], c[1], a[2], b[2], c[2]])
}

/// The motion blur and supersampling sub-frames at time `t`: (offset in seconds, weight), or none. Motion Blur Amount
/// is the blur's length in seconds, centred on the frame (trailing it for the asymmetric types); Video Supersampling
/// adds that many sub-frames per frame (alone, they spread over the frame's own time).
pub fn blur_samples(p: &VideoPlan, t: f64) -> Vec<(f64, f32)> {
    let env = |k| p.bus_envs.iter().find(|e| e.kind == k).map_or(0.0, |e| e.at(t));
    let (amount, ss) = (env(EnvKind::MotionBlur).clamp(0.0, 1.0) as f64, env(EnvKind::Supersampling).clamp(0.0, 8.0).round() as usize);
    let frame = 1.0 / p.fps;
    if amount * p.fps < 0.05 && ss == 0 {
        return Vec::new();
    }
    let (len, kind) = if amount * p.fps < 0.05 { (frame, BlurType::Box) } else { (amount, p.blur_type) };
    let n = ((len * p.fps - 1e-6).ceil() as usize * (ss + 1)).clamp(2, 32);
    let asym = matches!(kind, BlurType::AsymmetricGaussian | BlurType::AsymmetricPyramid | BlurType::AsymmetricBox);
    (0..n)
        .map(|i| {
            let u = (i as f64 + 0.5) / n as f64; // 0..1 across the window
            // x: distance from the frame's own time, 0..1 of the half window (of the whole one when asymmetric).
            let (dt, x) = if asym { (-len * u, u) } else { (len * (u - 0.5), (2.0 * u - 1.0).abs()) };
            let w = match kind {
                BlurType::Gaussian | BlurType::AsymmetricGaussian => (-0.5 * (x * 2.5).powi(2)).exp(),
                BlurType::Pyramid | BlurType::AsymmetricPyramid => 1.0 - x,
                BlurType::Box | BlurType::AsymmetricBox => 1.0,
            };
            (dt, w as f32)
        })
        .collect()
}

/// Frames `a..b` seconds cover, to render: [round(a), round(b)) on the exact grid.
pub fn frame_range((a, b): (f64, f64), fps: f64) -> (i64, i64) {
    let fps = crate::project::exact_fps(fps);
    ((a * fps).round() as i64, (b * fps).round() as i64)
}

/// Frame `n`, with its motion blur / supersampling sub-frames (`samples`) when the Video Bus Track asks for them.
pub fn frame_plan(p: &VideoPlan, n: i64) -> FramePlan {
    let mut fp = frame_plan_at(p, n, 0.0);
    fp.samples = blur_samples(p, crate::project::frame_time(n, p.fps));
    fp
}

/// R33 temporal: how many frames either side of a frame an OFX plug-in that reads other frames can reach. A frame
/// with such a plug-in carries the plans of these frames (`FramePlan::around`), so what it shows depends on them in
/// its identity too (an edit a few frames away renders it again), and the plug-in's input at another time is composed
/// from them exactly as that frame composes it. Further than this the plug-in gets the farthest of them.
pub const REACH: i64 = 8;

/// R33 temporal: the frames around frame `n` (without `n`; none before frame 0), for the OFX plug-ins on it that read
/// other frames (`composite::temporal_input`).
#[derive(Debug, Clone)]
pub struct Around {
    pub n: i64,
    pub frames: Vec<(i64, FramePlan)>,
}

impl Around {
    /// The plan of frame `k` (n - REACH ..= n + REACH, not n).
    pub fn at(&self, k: i64) -> Option<&FramePlan> {
        self.frames.iter().find(|f| f.0 == k).map(|f| &f.1)
    }
}

/// Frame `n` with everything that animates (Track Motion, Pan/Crop, envelopes, FX, generated media) taken `dt`
/// seconds from the frame's time: the events and source frames stay the frame's own (VEGAS blurs motion made in the
/// project, not motion inside the footage). Tracks with Bypass Motion Blur ignore `dt`. With an OFX plug-in that reads
/// other frames, the plans of the frames around it come along (`Around`).
pub fn frame_plan_at(p: &VideoPlan, n: i64, dt: f64) -> FramePlan {
    let mut fp = frame_plan_alone(p, n, dt);
    if fp.fx().iter().any(|f| crate::ofx::is_temporal(f.id)) {
        let frames = (n - REACH..=n + REACH).filter(|&k| k != n && k >= 0).map(|k| (k, frame_plan_alone(p, k, dt))).collect();
        fp.around = Some(Arc::new(Around { n, frames }));
    }
    fp
}

/// `frame_plan_at` without the frames around it (what an overlay needs to know where its FX is).
pub fn frame_plan_alone(p: &VideoPlan, n: i64, dt: f64) -> FramePlan {
    let t = crate::project::frame_time(n, p.fps);
    let te = t + 1e-6; // positions snapped to frames sit on, not after, the frame time
    let size = (p.w as f64, p.h as f64);
    let tb = t + dt;
    let layers = p
        .tracks
        .iter()
        .filter_map(|tr| {
            // Animated values are taken at `ta`; which events show and their source frames at `t`.
            let ta = if tr.bypass_blur { t } else { tb };
            let dt = ta - t;
            let shown = tr.mute_env.as_ref().is_none_or(|e| e.at(ta) >= 0.5);
            let opacity = if shown { tr.level * tr.level_env.as_ref().map_or(1.0, |e| e.at(ta).clamp(0.0, 1.0)) } else { 0.0 };
            let live: Vec<&VEvent> = tr.events.iter().filter(|e| e.c.position <= te && te < e.c.position + e.c.duration).collect();
            let adjust = if opacity > 0.0 { adjustments(p, tr, t, dt, opacity) } else { Vec::new() };
            // A parent stays even without a picture of its own: its children's group goes through it.
            if tr.parent.is_none() && (opacity <= 0.0 || (live.is_empty() && adjust.is_empty())) {
                return None;
            }
            let mut items: Vec<Item> = Vec::new();
            for (i, e) in live.iter().enumerate().filter(|_| opacity > 0.0) {
                let c = &e.c;
                let local = t - c.position;
                // Animated values inside the event: Pan/Crop, masks, envelopes, FX, fades.
                let la = local + dt;
                // Decision 0.9: an event overlapped by a later one stays at full alpha (a dissolve, not a dip).
                let last = i + 1 == live.len();
                let fade_out = if !last { 1.0 } else { fade(c.fade_out_curve, c.duration - local, c.fade_out) };
                let level = env_at(&c.envelopes, EnvKind::Opacity, la);
                let alpha = fade_out * level;
                // Undersample rate: the event shows a new frame every 1 / r project frames, holding each in between.
                let tq = match c.undersample.filter(|r| *r > 0.0 && *r < 1.0) {
                    Some(r) => c.position + ((local * p.fps * r + 1e-6).floor() / (p.fps * r)).min(local),
                    None => t,
                };
                // Reversed, a frame samples where it ends (its start, mirrored), so it shows exactly the forward frames backwards.
                let mut st = src_time(c, if c.reverse { tq + 1.0 / p.fps } else { tq });
                // A looping event repeats its media past the end; otherwise the last frame holds.
                if let Some(len) = e.looped {
                    st = crate::edit::loop_time(st, len);
                }
                if e.m.duration > 0.0 {
                    st = st.clamp(0.0, (e.m.duration - 0.5 / p.fps).max(0.0));
                }
                let ft = st + e.m.offset;
                let sf = (!e.m.still && e.nested.is_none())
                    .then(|| if e.m.grid > 0.0 { (ft * e.m.grid + 1e-6).floor() as i64 } else { (ft * p.fps).round() as i64 });
                // Resampled: the frame after `sf` too, weighted by how far between the two this frame's time falls.
                let next = sf.filter(|_| e.blend).map(|n| (n + 1, (ft * e.m.grid - n as f64).clamp(0.0, 1.0) as f32)).filter(|n| n.1 >= 1.0 / 512.0);
                // A generator is evaluated at its media time; one that does not animate always at 0.
                let generator = e.generator.as_ref().and_then(|g| plugins::eval(g, st)).map(|mut g| {
                    // R18a: the Credit Roll scrolls over its media's length.
                    if g.id == generate::CREDITS {
                        g.vals.push((generate::LENGTH, plugins::Val::F(e.m.duration as f32)));
                    }
                    // R33b: an OFX generator is an instance of its own, at its media time, drawn at the project size.
                    if let Some(gf) = &e.generator {
                        crate::ofx::add_frame_vals(&mut g, &gf.id, crate::ofx::restored(gf), st, p.h as f64, p.fps, p.par);
                        crate::ofx::add_colourspace(&mut g, p.working.as_deref());
                        crate::ofx::add_curves(&mut g, gf);
                    }
                    let gt = if generate::animated(&g) { st + dt } else { 0.0 };
                    (g, gt)
                });
                // R57: the Media FX first (keyed in media time, over the media's length), then the Event FX.
                let mut fx = evals(&e.media_fx, st + dt, e.m.h, p, e.m.duration.max(c.duration));
                fx.extend(evals(&c.fx, la, e.m.h, p, c.duration));
                let masks: Vec<MaskPlan> = c
                    .masks
                    .iter()
                    .filter(|m| m.mode != MaskMode::Disabled)
                    .map(|m| MaskPlan {
                        path: m.path.at(la),
                        negative: m.mode == MaskMode::Negative,
                        opacity: m.opacity,
                        feather: m.feather,
                        feather_type: m.feather_type,
                    })
                    .filter(|m| m.path.len() >= 3)
                    .collect();
                let plan = |alpha| EventPlan {
                    src: SrcAt { m: e.m.clone(), sf, generator: generator.clone(), nested: nested_at(e, ft) },
                    place: place(c.pan_crop.at(la), (e.m.w as f64, e.m.h as f64), size, c.keep_aspect),
                    alpha,
                    fx: fx.clone(),
                    next,
                    flicker: c.reduce_flicker,
                    masks: masks.clone(),
                };
                // R33b: an OFX transition is an instance per event (its settings are not keyframed: Milan's values stand).
                let kind = |tr: &crate::project::Transition| {
                    plugins::eval_transition(tr).map(|mut k| {
                        crate::ofx::add_frame_vals(&mut k, &format!("{}.tr", c.id), true, la, p.h as f64, p.fps, p.par);
                        crate::ofx::add_colourspace(&mut k, p.working.as_deref());
                        k
                    })
                };
                // Progress through a transition `x` (0..1) of the way along: its Transition Progress envelope, else x.
                let progress = |tr: &crate::project::Transition, x: f64| {
                    let x = x.clamp(0.0, 1.0);
                    (if tr.progress.is_empty() { x as f32 } else { tr.progress.at(x) }).clamp(0.0, 1.0)
                };
                let out_from = c.duration - c.fade_out;
                match (&c.transition, &c.transition_out) {
                    (Some(tr), _) if i > 0 => {
                        let prev = &live[i - 1].c;
                        let len = (prev.position + prev.duration).min(c.position + c.duration) - c.position;
                        let a = match items.pop() {
                            Some(Item::Event(a)) => Some(a),
                            other => {
                                items.extend(other);
                                None
                            }
                        };
                        items.push(Item::Mix { a, b: Some(plan(alpha)), p: progress(tr, local / len.max(1e-9)), kind: kind(tr) });
                    }
                    (Some(tr), _) if local < c.fade_in => {
                        items.push(Item::Mix { a: None, b: Some(plan(alpha)), p: progress(tr, local / c.fade_in), kind: kind(tr) })
                    }
                    // A transition on a fade-out with nothing after it: the event goes out to transparent through it.
                    (_, Some(tr)) if last && c.fade_out > 0.0 && local >= out_from => {
                        items.push(Item::Mix { a: Some(plan(level)), b: None, p: progress(tr, (local - out_from) / c.fade_out), kind: kind(tr) });
                    }
                    _ => items.push(Item::Event(plan(alpha * fade(c.fade_in_curve, local, c.fade_in)))),
                }
            }
            // Fade to Color: towards the top colour above 0, the bottom colour below.
            let fade = fade_to(tr.fade_env.as_ref(), tr.fade_colors, ta);
            let m = tr.motion.at(ta);
            // No keys yet: the 2D Shadow's or 2D Glow's own defaults.
            let halo = |h: &Option<Keyframes<Halo>>, d: Halo| h.as_ref().map(|k| if k.is_empty() { d } else { k.at(ta) });
            Some(TrackPlan {
                mode: tr.composite,
                opacity,
                motion: motion(m, size),
                persp: if tr.composite == Composite::ThreeD { motion3d(m, size) } else { None },
                // An Adjustment Track's FX adjust what is below it (`adjust`), not its own events.
                fx: if tr.adjust { Vec::new() } else { evals(&tr.fx, ta, p.h, p, p.end) },
                fade,
                compositor: tr.compositor.as_ref().and_then(|f| plugins::eval(f, ta)),
                child: tr.child,
                parent: tr.parent.as_ref().map(|(mode, keys)| (*mode, motion(keys.at(ta), size))),
                shadow: halo(&tr.shadow, Halo::default()),
                glow: halo(&tr.glow, Halo::glow()),
                items,
                adjust,
            })
        })
        .collect();
    let bus_fade = p.bus_envs.iter().find(|e| e.kind == EnvKind::FadeToColor);
    FramePlan {
        alpha: p.alpha,
        layers,
        out_fx: evals(&p.out_fx, tb, p.h, p, p.end),
        fade: fade_to(bus_fade, p.bus_colors, tb),
        samples: Vec::new(),
        around: None,
    }
}

/// R18b: what track `tr` (at level `opacity`) adjusts below it at frame time `t` (animated values `dt` later): an
/// Adjustment Track's FX at the level, then each Adjustment Event playing at `t` with its FX at its fades and Opacity
/// envelope times the level. Overlapping events crossfade as their fades say (the earlier stays whole, as video
/// events do; a transition between them acts as a dissolve). Chains with no enabled FX are left out.
fn adjustments(p: &VideoPlan, tr: &VTrack, t: f64, dt: f64, opacity: f32) -> Vec<(Vec<FxEval>, f32)> {
    let te = t + 1e-6;
    let mut out = Vec::new();
    if tr.adjust {
        out.push((evals(&tr.fx, t + dt, p.h, p, p.end), opacity));
    }
    let live: Vec<&Clip> = tr.adjust_events.iter().filter(|c| c.position <= te && te < c.position + c.duration).collect();
    for (i, c) in live.iter().enumerate() {
        let (local, last) = (t - c.position, i + 1 == live.len());
        let fade_out = if last { fade(c.fade_out_curve, c.duration - local, c.fade_out) } else { 1.0 };
        let a = fade(c.fade_in_curve, local, c.fade_in) * fade_out * env_at(&c.envelopes, EnvKind::Opacity, local + dt);
        out.push((evals(&c.fx, local + dt, p.h, p, c.duration), a * opacity));
    }
    out.retain(|(fx, a)| !fx.is_empty() && *a > 0.0);
    out
}

/// R6a: the frame of nested timeline event `e` at its media time `ft`: the child's own frame there (on its own frame
/// grid), with its own motion blur sub-frames. The parent's motion blur leaves it alone, as it does footage.
fn nested_at(e: &VEvent, ft: f64) -> Option<Box<Nested>> {
    Some(Box::new(match e.nested.as_ref()? {
        Ok(v) => {
            let n = frame_at(ft, v.fps);
            let fp = frame_plan(v, n);
            Nested::Frame(if fp.samples.is_empty() {
                vec![(fp, 1.0)]
            } else {
                fp.samples.iter().map(|&(dt, w)| (frame_plan_at(v, n, dt), w)).collect()
            })
        }
        Err(why) => Nested::Offline(why.clone()),
    }))
}

/// Fade to Color at `t`: towards the top colour above 0, the bottom colour below; None at 0.
fn fade_to(env: Option<&Envelope>, colors: [[u8; 3]; 2], t: f64) -> Option<([u8; 3], f32)> {
    env.map(|e| e.at(t).clamp(-1.0, 1.0)).filter(|v| v.abs() >= 1.0 / 512.0).map(|v| (colors[(v < 0.0) as usize], v.abs()))
}

/// First frames of events that start in (n0, n1], for decoder pre-warming.
pub fn upcoming(p: &VideoPlan, n0: i64, n1: i64) -> Vec<i64> {
    let mut v: Vec<i64> =
        p.tracks.iter().flat_map(|t| &t.events).map(|e| (e.c.position * p.fps - 1e-6).ceil() as i64).filter(|&s| s > n0 && s <= n1).collect();
    v.sort();
    v.dedup();
    v
}

/// Frames to pre-warm from frame `n`: event starts in the next `ahead` frames and, when the loop end `b` of `lp` (frames)
/// is that close, the loop start `a` (usually mid-event) and the starts just after it.
pub fn warm_frames(p: &VideoPlan, n: i64, ahead: i64, lp: Option<(i64, i64)>) -> Vec<i64> {
    match lp {
        Some((a, b)) if n + ahead >= b => {
            let mut v = upcoming(p, n, b - 1);
            v.push(a);
            v.extend(upcoming(p, a, a + n + ahead - b));
            v
        }
        _ => upcoming(p, n, n + ahead),
    }
}

// ---- R23: frame identity, prerender sections ----

/// Identity of frame `n`'s picture: its plan's key with its motion blur / supersampling sub-frames' (the worker's
/// composite cache and the Dynamic RAM Preview are keyed by this; a prerendered section's hash is made of these).
pub fn frame_key(p: &VideoPlan, n: i64) -> u64 {
    let fp = frame_plan(p, n);
    key_with_subs(p, n, &fp)
}

/// `fp`'s key (frame `n`'s plan) folded with those of its sub-frames.
pub fn key_with_subs(p: &VideoPlan, n: i64, fp: &FramePlan) -> u64 {
    let mut fk = fp.key();
    // R40b: a float project's working space and view are part of the picture (an 8-bit key is as before).
    if let Some(wk) = &p.working {
        let mut hs = DefaultHasher::new();
        (fk, format!("{wk:?}")).hash(&mut hs);
        fk = hs.finish();
    }
    for s in &fp.samples {
        let mut hs = DefaultHasher::new();
        (fk, frame_plan_at(p, n, s.0).key()).hash(&mut hs);
        fk = hs.finish();
    }
    fk
}

/// FNV-1a, 64 bits: the same in every build and on every run, unlike std's `DefaultHasher` (whose algorithm may change
/// between Rust releases) and `RandomState` (seeded per run). What a hash kept on disk is taken with.
pub struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
    }
}

/// The version of what a prerendered section's hash is made of (`range_hash`): bumped when that changes, so sections
/// made under another scheme are inactive instead of matching by chance.
pub const SECTION_HASH_VERSION: u32 = 4;

/// Nanoseconds since 1970 of `p`'s modification time (0 when it cannot be read).
fn mtime_ns(md: &std::fs::Metadata) -> u64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64)
}

impl FramePlan {
    /// The frame's description for a key kept on disk: its whole plan, and the LUT files it reads as they are now.
    fn write_stable(&self, h: &mut Fnv) {
        h.write(format!("{self:?}").as_bytes());
        for p in self.fx().into_iter().flat_map(lut::paths) {
            h.write(&std::fs::metadata(p).map_or(0, |m| mtime_ns(&m)).to_le_bytes());
        }
    }

    /// The media files this frame reads, its nested timelines' and (R33 temporal) the frames around it too.
    pub fn sources(&self, out: &mut std::collections::BTreeSet<PathBuf>) {
        for f in self.around.iter().flat_map(|a| &a.frames) {
            f.1.sources(out);
        }
        for i in self.layers.iter().flat_map(|l| &l.items) {
            let evs: Vec<&EventPlan> = match i {
                Item::Event(e) => vec![e],
                Item::Mix { a, b, .. } => a.iter().chain(b).collect(),
            };
            for e in evs {
                if !e.src.m.path.as_os_str().is_empty() && e.src.generator.is_none() {
                    out.insert(e.src.m.path.clone());
                }
                if let Some(Nested::Frame(fs)) = e.src.nested.as_deref() {
                    fs.iter().for_each(|f| f.0.sources(out));
                }
            }
        }
    }
}

/// What a prerendered file of frames `a..b` must have been made from: the size, rate and every frame's plan (with its
/// motion blur and supersampling sub-frames, its source paths and a float project's working space), hashed the same way
/// in every build (`Fnv`, `SECTION_HASH_VERSION`). An edit inside the range changes it; one outside does not. The source
/// files' contents are checked apart (`range_files`, `file_identity`, `prerender::Entry::valid`), so a source that is
/// offline keeps its section while one changed on disk does not.
pub fn range_hash(p: &VideoPlan, a: i64, b: i64) -> u64 {
    let mut h = Fnv::default();
    h.write(format!("milan-prerender {SECTION_HASH_VERSION}\n{}x{} {} alpha {} frames {a}..{b}\n", p.w, p.h, p.fps_str, p.alpha).as_bytes());
    for n in a..b {
        let fp = frame_plan(p, n);
        fp.write_stable(&mut h);
        if let Some(wk) = &p.working {
            h.write(format!("{wk:?}").as_bytes());
        }
        for s in &fp.samples {
            frame_plan_at(p, n, s.0).write_stable(&mut h);
        }
    }
    h.finish()
}

/// The media files frames `a..b` read (their nested timelines' and blur sub-frames' too).
pub fn range_files(p: &VideoPlan, a: i64, b: i64) -> std::collections::BTreeSet<PathBuf> {
    let mut files = std::collections::BTreeSet::new();
    for n in a..b {
        let fp = frame_plan(p, n);
        fp.sources(&mut files);
        for s in &fp.samples {
            frame_plan_at(p, n, s.0).sources(&mut files);
        }
    }
    files
}

/// A file's size and modification time (nanoseconds since 1970), or None when it cannot be read (offline).
pub fn file_identity(path: &std::path::Path) -> Option<(u64, u64)> {
    std::fs::metadata(path).ok().map(|md| (md.len(), mtime_ns(&md)))
}

/// Selectively Prerender Video: the frame is more than one plain event (FX, a transition, more than one layer, Track
/// Motion, compositing, generated or nested media, blur, fades), so it is worth prerendering; a single event shown as
/// it is plays from its file in real time.
pub fn needs_work(fp: &FramePlan) -> bool {
    if !fp.out_fx.is_empty() || fp.fade.is_some() || !fp.samples.is_empty() || fp.layers.len() != 1 {
        return !fp.layers.is_empty();
    }
    let l = &fp.layers[0];
    let identity = |m: &Affine| (m.a, m.b, m.c, m.d, m.tx, m.ty) == (1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
    if l.mode != Composite::SourceAlpha
        || l.opacity < 1.0
        || !identity(&l.motion)
        || l.persp.is_some()
        || !l.fx.is_empty()
        || l.fade.is_some()
        || l.compositor.is_some()
        || l.child
        || l.parent.is_some()
        || l.shadow.is_some()
        || l.glow.is_some()
        || !l.adjust.is_empty()
        || l.items.len() != 1
    {
        return true;
    }
    match &l.items[0] {
        Item::Mix { .. } => true,
        Item::Event(e) => {
            e.alpha < 1.0
                || !e.fx.is_empty()
                || e.next.is_some()
                || e.flicker
                || !e.masks.is_empty()
                || e.src.generator.is_some()
                || e.src.nested.is_some()
                || e.src.m.flow
        }
    }
}

/// The runs of frames in `a..b` that `needs_work`: what Selectively Prerender Video renders.
pub fn work_sections(p: &VideoPlan, a: i64, b: i64) -> Vec<(i64, i64)> {
    let mut v: Vec<(i64, i64)> = Vec::new();
    for n in a..b {
        if needs_work(&frame_plan(p, n)) {
            match v.last_mut() {
                Some(s) if s.1 == n => s.1 = n + 1,
                _ => v.push((n, n + 1)),
            }
        }
    }
    v
}

// ---- Audio ----

/// What an audio decoder streams: an event's source span and where it sits on the timeline.
/// A forward stream is reused while it is at the source time the event needs; a reversed one only for an identical span.
#[derive(Debug, Clone, PartialEq)]
pub struct ASrc {
    pub path: PathBuf,
    pub pos: f64,
    pub dur: f64,
    pub in_point: f64,
    /// Source seconds per timeline second.
    pub rate: f64,
    pub reverse: bool,
    /// The file's audio stream (`-map 0:a:N`, Stream ▸).
    pub stream: u32,
    /// Pitch change in cents, at the same length.
    pub pitch: f32,
    /// R6a: a nested timeline (`path` is its project): its sound is mixed from this, not decoded from `path`.
    pub nested: Option<Arc<NestedMix>>,
    /// R10a: the stereo pair of a multichannel source (Channels ▸), None for its downmix (`Clip::pair`). Stereo
    /// decodes only.
    pub pair: Option<u32>,
    /// R10a: interleaved channels decoded: 2, or a 5.1 / 7.1 track's 6 / 8 (the media converted to that layout by
    /// FFmpeg, channel for channel when it already is).
    pub ch: u8,
}

/// R4b: how an audio event with a Velocity envelope reads its media (varispeed, `mix::Mixer::block`).
#[derive(Debug)]
pub struct Varispeed {
    /// The event as `edit::src_time` needs it: place, length, in point, rate, direction and the envelope.
    pub clip: Clip,
    /// The media length it repeats past its end (Switches › Loop), and its length: past it the event is silent.
    pub looped: Option<f64>,
    pub len: f64,
    /// Where the media starts in its file (a subclip's start).
    pub offset: f64,
}

impl Varispeed {
    /// Media seconds heard `local` seconds into the event, unwrapped (a looping event runs on past the media end).
    pub fn time(&self, local: f64) -> f64 {
        src_time(&self.clip, self.clip.position + local)
    }

    /// Where unwrapped time `s` is in the media, or None where the event is silent (before the media, or past its
    /// end without Loop).
    pub fn at(&self, s: f64) -> Option<f64> {
        match self.looped {
            Some(len) => Some(crate::edit::loop_time(s, len)),
            None => (0.0..self.len).contains(&s).then_some(s),
        }
    }

    /// The earliest media time heard from `local` seconds in to the event's end (every 10 ms and at each envelope
    /// point), so a decoder opened there has all the rest.
    pub fn earliest(&self, local: f64) -> f64 {
        let d = self.clip.duration;
        let n = ((d - local) / 0.01).ceil().clamp(1.0, 100_000.0) as usize;
        let keys = crate::velocity::of(&self.clip).into_iter().flat_map(|e| e.points.keys.iter().map(|k| k.t));
        let ts = (0..=n).map(|i| local + (d - local) * i as f64 / n as f64).chain(keys.filter(|t| *t > local && *t < d));
        let (lo, hi) = ts.map(|t| self.time(t)).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), s| (a.min(s), b.max(s)));
        match self.looped {
            // A wrap ahead brings the media start back.
            Some(len) if lo < 0.0 || hi >= len => 0.0,
            Some(len) => crate::edit::loop_time(lo, len),
            None => lo.max(0.0),
        }
    }
}

#[derive(Debug)]
pub struct AEvent {
    /// The clip id: keys its FX state.
    pub id: String,
    /// The whole event (its place and length: fades, envelopes and FX are event-relative).
    pub src: ASrc,
    /// What is read: the event, or for a looping event one stream per pass through its media (`edit::loop_passes`).
    pub passes: Vec<ASrc>,
    /// R4b: a Velocity envelope (the one its video event's has, `edit::sync_velocity`): read varispeed instead.
    pub vel: Option<Varispeed>,
    /// Event gain with the Normalize gain, linear.
    pub gain: f32,
    /// Channels ▸ and Switches › Invert Phase, applied to the PCM as it is read.
    pub channels: ChannelMap,
    pub invert: bool,
    pub fade_in: f64,
    pub fade_out: f64,
    pub fade_in_curve: Curve,
    pub fade_out_curve: Curve,
    /// R58: the gain (linear) the fade-in starts from and the fade-out ends at: 0 (-Inf dB) unless the fade menu set
    /// Fade In from 6.0 dB / 0 dB (`edit::fade_floor`).
    pub fade_in_from: f32,
    pub fade_out_to: f32,
    /// Event volume envelope (dB), event-relative; R8c: its Pan (Balance 0 dB) and Mute envelopes.
    pub vol_env: Option<Envelope>,
    pub pan_env: Option<Envelope>,
    pub mute_env: Option<Envelope>,
    /// Audio Event FX, keyed event-relative; they run on the PCM before gain, fades and envelope.
    pub fx: Vec<Fx>,
    /// R17b: a multicamera event's other takes (not empty), each as the event would read it: decoded along while
    /// `AudioPlan::standby`, so a take switched to while playing goes on from a running decoder.
    pub standby: Vec<ASrc>,
}

#[derive(Debug)]
pub struct ATrack {
    /// The track id: keys its FX state.
    pub id: String,
    /// Audio Track FX, run before the track's envelopes, Volume and Pan.
    pub fx: Vec<Fx>,
    /// Static Volume (linear) and Pan (-1 left .. 1 right). With a pan envelope, Pan is added to it as a trim, as in VEGAS.
    pub volume: f32,
    pub pan: f32,
    pub pan_type: PanType,
    pub vol_env: Option<Envelope>,
    pub pan_env: Option<Envelope>,
    pub mute_env: Option<Envelope>,
    /// Track Switches › Invert Phase.
    pub invert: bool,
    /// R8a: muted (or not soloed) but kept for its pre-volume sends, which are pre-mute (VEGAS): nothing else is heard.
    pub muted: bool,
    /// Its output: a bus (index in `AudioPlan::buses`) or the master (None).
    pub out: Option<usize>,
    pub sends: Vec<ASend>,
    pub events: Vec<AEvent>,
    /// R10a: the surround pan that places a stereo track's output in a 5.1 / 7.1 bus or master, and its Surround Panner
    /// keyframes (timeline time), which move the pan point.
    pub surround: Option<SurroundPan>,
    pub x_env: Option<Envelope>,
    pub y_env: Option<Envelope>,
    /// R10a: interleaved channels the track carries (`AudioLayout::width`), and a mono track (its events summed to mono).
    pub ch: usize,
    pub mono: bool,
}

/// R8a: a send to bus `to` (index in `AudioPlan::buses`; `id` keys its glide) at `level`, pre- or post-volume.
#[derive(Debug)]
pub struct ASend {
    pub to: usize,
    pub id: String,
    pub level: f32,
    pub pre: bool,
}

/// R8a: a bus or assignable FX chain: its FX, then Volume, Pan (Balance 0 dB) and its envelopes, into `out`.
#[derive(Debug)]
pub struct ABus {
    pub id: String,
    pub fx: Vec<Fx>,
    /// Linear; 0 when muted (it glides there, as a fader does).
    pub volume: f32,
    pub pan: f32,
    pub vol_env: Option<Envelope>,
    pub pan_env: Option<Envelope>,
    pub mute_env: Option<Envelope>,
    /// A later bus (always a higher index: busses are in the order they mix) or the master (None).
    pub out: Option<usize>,
    /// R10a: interleaved channels the bus carries (its layout's, or the master's), and a mono bus.
    pub ch: usize,
    pub mono: bool,
}

/// Side-chain: a track (index in `AudioPlan::tracks`) or bus (index in `AudioPlan::buses`) of the mix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PNode {
    Track(usize),
    Bus(usize),
}

/// Side-chain: FX `fx` in the chain of `owner` (None: the master) hears node `from`, taken after its FX and before its
/// fader (Volume, Pan, Mute and their envelopes), in its side-chain input.
#[derive(Clone, Debug, PartialEq)]
pub struct ASide {
    pub fx: String,
    pub from: PNode,
    pub owner: Option<PNode>,
}

#[derive(Debug)]
pub struct AudioPlan {
    /// Audible tracks only (muted and un-soloed tracks are left out, unless they feed a pre-volume send).
    pub tracks: Vec<ATrack>,
    /// R8a: busses and assignable FX chains, each after every bus that feeds it.
    pub buses: Vec<ABus>,
    /// Audio Master FX, run before the master gain.
    pub master_fx: Vec<Fx>,
    /// Options › Bypass All Audio FX (playback only; a render never sets it).
    pub bypass_fx: bool,
    /// Options › Quickfade Audio Edits: seconds of linear fade at each event edge that has no fade of its own (0 = off).
    /// Playback and render both set it from the option.
    pub quickfade: f64,
    /// R8a: playback's level meters by track and bus id (None in a render).
    pub meters: Option<Arc<crate::mix::Meters>>,
    /// R17b: read the events' `standby` takes along (playback in multicamera editing with Edit Multicamera Audio with
    /// Video; never a render).
    pub standby: bool,
    /// R18a: Options › Metronome (playback only; never a render).
    pub metronome: Option<crate::mix::Metronome>,
    /// R10a: the master bus mode: busses and the master carry `layout.channels()` interleaved channels.
    pub layout: BusMode,
    /// R10a: taps of the varispeed resampler (Project Properties › Audio › Resample and stretch quality).
    pub taps: usize,
    /// R10a: playback in a surround project pushes the master's channels here for the Loudness Meters (None in a render).
    pub loud: Option<Arc<crate::audio::Ring>>,
    /// R10a: Render As "Enable multichannel mapping": busses that go to the master are kept apart as stems
    /// (`Mixer::stems`) instead of being mixed into it.
    pub stems: bool,
    /// R10a: playback's master fader, so a surround project's master meter and loudness tap are post-fader as the
    /// stereo device tap is (None in a render).
    pub master: Option<Arc<crate::audio::Master>>,
    /// R10c: the master's Volume and Mute envelopes (None without points, or with its automation Off), applied after
    /// the master FX in playback and render alike.
    pub master_vol_env: Option<Envelope>,
    pub master_mute_env: Option<Envelope>,
    /// Side-chain inputs that play (their FX, source and chain all in the plan; no loops: `edit::live_sidechains`).
    pub side: Vec<ASide>,
    /// Side-chain: the order the mixer renders the tracks and busses in, each after what feeds it (outputs, sends and
    /// side-chains); empty without side-chains: every track, then every bus, in plan order.
    pub order: Vec<PNode>,
}

/// Side-chain: the tracks and busses of a plan of `tracks` tracks and `outs` busses (each bus's output) in rendering
/// order: every node after the nodes that feed it (a track's output and sends, a bus's output, a side-chain's source
/// before its chain), the earliest in plan order first, so without side-chains it is every track and then every bus
/// as before. None when there is a loop.
pub fn render_order(tracks: &[(Option<usize>, Vec<usize>)], outs: &[Option<usize>], side: &[ASide]) -> Option<Vec<PNode>> {
    let nt = tracks.len();
    let key = |n: PNode| match n {
        PNode::Track(i) => i,
        PNode::Bus(k) => nt + k,
    };
    let all = nt + outs.len();
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); all];
    for (i, (out, sends)) in tracks.iter().enumerate() {
        edges[i].extend(out.iter().chain(sends).map(|&b| nt + b));
    }
    for (k, out) in outs.iter().enumerate() {
        edges[nt + k].extend(out.map(|o| nt + o));
    }
    for s in side {
        if let Some(o) = s.owner {
            edges[key(s.from)].push(key(o));
        }
    }
    let mut indeg = vec![0usize; all];
    for e in edges.iter().flatten() {
        indeg[*e] += 1;
    }
    let mut done = vec![false; all];
    let mut order = Vec::with_capacity(all);
    while order.len() < all {
        let next = (0..all).find(|&i| !done[i] && indeg[i] == 0)?;
        done[next] = true;
        for &e in &edges[next] {
            indeg[e] -= 1;
        }
        order.push(if next < nt { PNode::Track(next) } else { PNode::Bus(next - nt) });
    }
    Some(order)
}

/// R8a: the busses and assignable FX chains in mixing order (each before the bus it goes to), each one's output as an
/// index into that order, and the order index by id. A loop (only a hand-edited project has one: `edit::set_bus_out`
/// refuses them) is cut by sending the bus where it closes to the master.
#[allow(clippy::needless_range_loop)] // the index addresses several lists in step
fn bus_order(a: &AudioSettings) -> (Vec<&Bus>, Vec<Option<usize>>, HashMap<&str, usize>) {
    let all: Vec<&Bus> = a.buses.iter().chain(&a.fx).collect();
    let at: HashMap<&str, usize> = all.iter().enumerate().map(|(i, b)| (b.id.as_str(), i)).collect();
    // Only busses are outputs (an assignable FX chain is sent to); a missing one is the master.
    let mut out: Vec<Option<usize>> = all
        .iter()
        .map(|b| match &b.out {
            Out::Bus(id) => at.get(id.as_str()).copied().filter(|&j| j < a.buses.len()),
            Out::Master => None,
        })
        .collect();
    let mut depth = vec![0usize; all.len()];
    for i in 0..all.len() {
        let (mut j, mut seen) = (i, vec![i]);
        while let Some(k) = out[j] {
            if seen.contains(&k) {
                out[j] = None;
                break;
            }
            seen.push(k);
            j = k;
        }
        depth[i] = seen.len();
    }
    // Longest path to the master first: a bus mixes after everything that feeds it.
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(depth[i]));
    let mut pos = vec![0; all.len()];
    for (k, &i) in order.iter().enumerate() {
        pos[i] = k;
    }
    let index = all.iter().enumerate().map(|(i, b)| (b.id.as_str(), pos[i])).collect();
    (order.iter().map(|&i| all[i]).collect(), order.iter().map(|&i| out[i].map(|o| pos[o])).collect(), index)
}

/// R8c: a track's or bus's FX as they play: with automation Off, without their FX automation.
fn played_fx(fx: &[Fx], mode: AutoMode) -> Vec<Fx> {
    fx.iter().map(|f| if mode.plays() || f.auto.is_empty() { f.clone() } else { Fx { auto: Default::default(), ..f.clone() } }).collect()
}

/// The quickfade length (VEGAS's Preferences › Editing default, 10 ms).
pub const QUICKFADE: f64 = 0.010;

pub fn compile_audio(p: &Project) -> AudioPlan {
    compile_audio_in(p, &nested::stack_of(p))
}

/// R6a: the sound of a nested timeline, or why it is offline.
fn nested_mix(k: &(MediaItem, Result<Arc<nested::Child>, String>)) -> Arc<NestedMix> {
    match &k.1 {
        Ok(c) => c.audio.clone(),
        Err(e) => Arc::new(NestedMix { plan: Err(e.clone()), end: 0.0, gain: [1.0; 2] }),
    }
}

/// R6a: `p`'s sound compiled inside the projects of `stack` (see `compile_in`).
pub fn compile_audio_in(p: &Project, stack: &[PathBuf]) -> AudioPlan {
    let kids = nested::children(p, stack);
    let media: HashMap<&str, &MediaItem> = p
        .media_pool
        .iter()
        .map(|m| kids.get(m.id.as_str()).map_or(m, |k| &k.0))
        .filter(|m| m.sample_rate.is_some() && m.generator.is_none())
        .map(|m| (m.id.as_str(), m))
        .collect();
    let env = |envs: &[Envelope], kind| envs.iter().find(|e| e.kind == kind && !e.points.keys.is_empty()).cloned();
    let any_solo = p.timeline.any_solo(false);
    // R8b: a soloed bus silences the other busses and the tracks that do not go through a soloed one.
    let (solo_silenced, solo_silences_track) = crate::edit::bus_solo_silences(&p.timeline.audio);
    let (order, outs, index) = bus_order(&p.timeline.audio);
    // Side-chain: the side-chains that play, and their sources (a muted track still feeds one: it is taken before
    // the fader).
    let live = crate::edit::live_sidechains(&p.timeline);
    let sources: std::collections::HashSet<&str> = live.iter().map(|s| s.1.as_str()).collect();
    let tracks: Vec<ATrack> = p
        .timeline
        .audio_tracks
        .iter()
        .filter_map(|t| {
            let sends: Vec<ASend> = t
                .sends
                .iter()
                .filter(|s| s.level > 0.0)
                .filter_map(|s| Some(ASend { to: *index.get(s.to.as_str())?, id: s.to.clone(), level: s.level, pre: s.pre }))
                .collect();
            // A track a bus solo silences plays only its pre-volume sends, as a muted one does.
            let muted = !p.timeline.plays(t, any_solo) || solo_silences_track(&t.out);
            if muted && !sends.iter().any(|s| s.pre) && !sources.contains(t.id.as_str()) {
                return None; // muted or un-soloed: left out
            }
            // R10a: a 5.1 / 7.1 track decodes its media to its layout; Channels ▸ picks a stereo pair on a stereo track.
            let ch = t.layout.width() as u8;
            let pair = |c: &Clip| c.pair.filter(|_| ch == 2);
            let events: Vec<AEvent> = t
                .clips
                .iter()
                .filter(|c| !c.muted && c.duration > 0.0 && c.rate > 0.0)
                .filter_map(|c| {
                    let m = media.get(c.media_id.as_deref()?)?;
                    // In the file: a subclip starts part way in.
                    let stream = c.stream.min(m.streams(false) - 1);
                    let pitch = crate::edit::played_pitch(c); // R4a: with Method None, the rate's pitch too
                    let nested = kids.get(m.id.as_str()).map(nested_mix);
                    let src = |pos, dur, in_point| ASrc {
                        path: m.path.clone(),
                        pos,
                        dur,
                        in_point: m.file_time(in_point),
                        rate: c.rate,
                        reverse: c.reverse,
                        stream,
                        pitch,
                        nested: nested.clone(),
                        pair: pair(c),
                        ch,
                    };
                    let vel = crate::velocity::of(c).map(|_| Varispeed {
                        clip: Clip { fx: Vec::new(), takes: Vec::new(), pan_crop: Default::default(), ..c.clone() },
                        looped: crate::edit::loop_len(c, m),
                        len: m.duration,
                        offset: m.file_time(0.0),
                    });
                    // R57: sound-only media's Media FX run before the Audio Event FX.
                    let mfx = if crate::edit::media_fx_audio(m) { media_fx(p, m) } else { Vec::new() };
                    Some(AEvent {
                        id: c.id.clone(),
                        fx: mfx.into_iter().chain(c.fx.iter().cloned()).collect(),
                        passes: crate::edit::loop_passes(c, crate::edit::loop_len(c, m))
                            .into_iter()
                            .map(|(pos, dur, in_point)| src(pos, dur, in_point))
                            .collect(),
                        vel,
                        src: src(c.position, c.duration, c.in_point),
                        gain: crate::keyframes::db_to_gain(c.gain_db + crate::edit::normalize_gain(c)),
                        channels: c.channels,
                        invert: c.invert,
                        fade_in: c.fade_in,
                        fade_out: c.fade_out,
                        fade_in_curve: c.fade_in_curve,
                        fade_out_curve: c.fade_out_curve,
                        fade_in_from: crate::edit::fade_floor(c.fade_in_db),
                        fade_out_to: crate::edit::fade_floor(c.fade_out_db),
                        vol_env: env(&c.envelopes, EnvKind::Volume),
                        pan_env: env(&c.envelopes, EnvKind::Pan),
                        mute_env: env(&c.envelopes, EnvKind::Mute),
                        standby: c
                            .takes
                            .iter()
                            .filter_map(|t| media.get(t.media_id.as_str()).filter(|m| !m.nested).map(|m| (m, t)))
                            .map(|(m, t)| ASrc {
                                path: m.path.clone(),
                                pos: c.position,
                                dur: c.duration,
                                in_point: m.file_time(t.in_point),
                                rate: c.rate,
                                reverse: c.reverse,
                                stream: c.stream.min(m.streams(false) - 1),
                                pitch: crate::edit::played_pitch(c),
                                nested: None,
                                pair: pair(c),
                                ch,
                            })
                            .collect(),
                    })
                })
                .collect();
            // R8c: automation Off leaves the track's envelopes and FX automation out.
            let e: &[Envelope] = if t.automation.plays() { &t.envelopes } else { &[] };
            (!events.is_empty()).then(|| ATrack {
                id: t.id.clone(),
                fx: played_fx(&t.fx, t.automation),
                volume: t.volume,
                pan: t.pan.clamp(-1.0, 1.0),
                pan_type: t.pan_type,
                vol_env: env(e, EnvKind::Volume),
                pan_env: env(e, EnvKind::Pan),
                mute_env: env(e, EnvKind::Mute),
                invert: t.invert,
                muted,
                // A track goes to a bus, never to an assignable FX chain (it sends to those).
                out: match &t.out {
                    Out::Bus(id) => p.timeline.audio.buses.iter().any(|b| b.id == *id).then(|| index.get(id.as_str()).copied()).flatten(),
                    Out::Master => None,
                },
                sends,
                events,
                surround: Some(t.surround),
                x_env: env(e, EnvKind::SurroundX),
                y_env: env(e, EnvKind::SurroundY),
                ch: ch as usize,
                mono: t.layout == AudioLayout::Mono,
            })
        })
        .collect();
    // Side-chain: each live side-chain whose source and chain are in the plan, and the order that renders sources
    // first (none: a loop the bus order made, which plays without its side-chains).
    let node_of = |id: &str| tracks.iter().position(|t| t.id == id).map(PNode::Track).or_else(|| index.get(id).map(|&k| PNode::Bus(k)));
    let mut side: Vec<ASide> = live
        .iter()
        .filter_map(|(fx, src)| {
            let owner = match crate::edit::fx_node(&p.timeline, fx)? {
                crate::edit::AudioNode::Master => None,
                crate::edit::AudioNode::Track(id) | crate::edit::AudioNode::Bus(id) => Some(node_of(&id)?),
            };
            Some(ASide { fx: fx.clone(), from: node_of(src)?, owner })
        })
        .collect();
    let mut render = Vec::new();
    if !side.is_empty() {
        let edges: Vec<(Option<usize>, Vec<usize>)> = tracks.iter().map(|t| (t.out, t.sends.iter().map(|s| s.to).collect())).collect();
        match render_order(&edges, &outs, &side) {
            Some(o) => render = o,
            None => {
                log::warn!("plan: the side-chains make a loop with the bus routing; they are left out");
                side.clear();
            }
        }
    }
    let buses = order
        .iter()
        .zip(outs)
        .map(|(b, out)| {
            let e: &[Envelope] = if b.automation.plays() { &b.envelopes } else { &[] };
            ABus {
                id: b.id.clone(),
                fx: played_fx(&b.fx, b.automation),
                volume: if b.muted || solo_silenced.contains(&b.id) { 0.0 } else { b.volume },
                pan: b.pan.clamp(-1.0, 1.0),
                vol_env: env(e, EnvKind::Volume),
                pan_env: env(e, EnvKind::Pan),
                mute_env: env(e, EnvKind::Mute),
                out,
                ch: b.layout.unwrap_or(AudioLayout::of(p.settings.layout)).width(),
                mono: b.layout == Some(AudioLayout::Mono),
            }
        })
        .collect();
    let m = &p.timeline.master;
    let master_envs: &[Envelope] = if m.automation.plays() { &m.audio_envelopes } else { &[] };
    AudioPlan {
        tracks,
        buses,
        master_fx: p.timeline.master.audio_fx.clone(),
        bypass_fx: false,
        quickfade: 0.0,
        meters: None,
        standby: false,
        metronome: None,
        layout: p.settings.layout,
        taps: p.settings.resample_quality.taps(),
        loud: None,
        stems: false,
        master: None,
        master_vol_env: env(master_envs, EnvKind::Volume),
        master_mute_env: env(master_envs, EnvKind::Mute),
        side,
        order: render,
    }
}

/// What a Normalize scan of audio event `c` reads (`mix::peak`): its media's stream from its in point for the span it
/// plays, or the whole file when it loops past the end; None without audio media.
pub fn norm_source(p: &Project, c: &Clip) -> Option<(ASrc, f64)> {
    let m = p.media_pool.iter().find(|m| Some(&m.id) == c.media_id.as_ref())?;
    // R6a: a nested timeline is measured as it is now.
    let kid = m.nested.then(|| nested::children(p, &nested::stack_of(p)).remove(m.id.as_str())).flatten();
    let m = kid.as_ref().map_or(m, |k| &k.0);
    if m.sample_rate.is_none() || m.generator.is_some() {
        return None;
    }
    let span = c.duration * c.rate;
    let (from, len) = match crate::edit::loop_len(c, m) {
        Some(l) if c.in_point + span > l => (0.0, l),
        _ => (c.in_point, span.min(m.duration - c.in_point).max(0.0)),
    };
    let stream = c.stream.min(m.streams(false) - 1);
    let nested = kid.as_ref().map(nested_mix);
    Some((
        ASrc {
            path: m.path.clone(),
            pos: 0.0,
            dur: len,
            in_point: m.file_time(from),
            rate: 1.0,
            reverse: false,
            stream,
            pitch: 0.0,
            nested,
            pair: c.pair,
            ch: 2,
        },
        len,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Keyframe, Track, TrackKind, Transition};
    use crate::plugins;

    fn media(id: &str, kind: MediaType) -> MediaItem {
        MediaItem {
            id: id.into(),
            path: format!("{id}.bin").into(),
            name: id.into(),
            media_type: kind,
            duration: 100.0,
            width: Some(1920),
            height: Some(1080),
            frame_rate: Some(30.0),
            ..Default::default()
        }
    }

    fn clip(m: &MediaItem, pos: f64, dur: f64, inp: f64) -> Clip {
        let mut c = Clip::from_media(m, pos);
        (c.duration, c.in_point, c.out_point) = (dur, inp, inp + dur);
        c
    }

    /// (media id, source frame, alpha) of every drawn event, bottom first.
    fn drawn(p: &Project, t: f64) -> Vec<(String, Option<i64>, f32)> {
        let vp = compile(p);
        let fp = frame_plan(&vp, frame_at(t, vp.fps));
        let ev = |e: &EventPlan| (e.src.m.id.to_string(), e.src.sf, e.alpha);
        fp.layers
            .iter()
            .flat_map(|l| &l.items)
            .flat_map(|i| match i {
                Item::Event(e) => vec![ev(e)],
                Item::Mix { a, b, .. } => a.iter().chain(b).map(ev).collect(),
            })
            .collect()
    }

    fn ids(p: &Project, t: f64) -> Vec<String> {
        drawn(p, t).into_iter().map(|d| d.0).collect()
    }

    fn project() -> Project {
        let mut p = Project::new("t");
        p.settings.frame_rate = 30.0;
        // Source frames as decoded, unblended (the resample tests turn it on).
        p.settings.resample = Resample::Disable;
        let (a, b, img) = (media("a", MediaType::Video), media("b", MediaType::Video), media("i", MediaType::Image));
        p.timeline.video_tracks[0].clips.push(clip(&a, 10.0, 5.0, 2.0));
        p.timeline.video_tracks.push(Track::new("Video 2", TrackKind::Video));
        p.timeline.video_tracks[1].clips.push(clip(&b, 0.0, 20.0, 0.0));
        p.timeline.video_tracks[1].clips.push(clip(&img, 30.0, 5.0, 0.0));
        p.media_pool = vec![a, b, img];
        p
    }

    #[test]
    fn track_order_and_hidden_muted_solo() {
        let mut p = project();
        assert_eq!(ids(&p, 11.5), ["b", "a"]); // bottom (track 2) first, top track drawn last
        assert_eq!(drawn(&p, 11.5)[1].1, Some(105)); // a: 2.0 + (11.5 - 10) = 3.5 s
        assert_eq!(ids(&p, 16.0), ["b"]);
        p.timeline.video_tracks[0].visible = false;
        assert_eq!(ids(&p, 11.5), ["b"]);
        p.timeline.video_tracks[0].visible = true;
        p.timeline.video_tracks[0].muted = true;
        assert_eq!(ids(&p, 11.5), ["b"]);
        p.timeline.video_tracks[0].muted = false;
        p.timeline.video_tracks[1].solo = true;
        assert_eq!(ids(&p, 11.5), ["b"]);
        p.timeline.video_tracks[1].solo = false;
        assert_eq!(drawn(&p, 32.0), [("i".to_string(), None, 1.0)]); // a still has no source frame
        assert!(ids(&p, 25.0).is_empty()); // gap: black
    }

    /// R5: a collapsed (or hidden) group still renders; group Mute and Solo reach the plan.
    #[test]
    fn track_groups_render_and_switch() {
        let mut p = project();
        let tracks: Vec<String> = p.timeline.video_tracks.iter().map(|t| t.id.clone()).collect();
        assert!(crate::edit::group_tracks(&mut p, &tracks[..1]));
        p.timeline.track_groups[0].collapsed = true;
        p.timeline.video_tracks[0].hidden = true;
        assert_eq!(ids(&p, 11.5), ["b", "a"]);
        p.timeline.track_groups[0].muted = true;
        assert_eq!(ids(&p, 11.5), ["b"]);
        (p.timeline.track_groups[0].muted, p.timeline.track_groups[0].solo, p.timeline.video_tracks[0].muted) = (false, true, true);
        assert_eq!(ids(&p, 11.5), ["a"], "a soloed group plays its muted track and solos the others out");
    }

    #[test]
    fn later_event_wins_and_muted_event_is_skipped() {
        let mut p = project();
        let a = p.media_pool[0].clone();
        let tr = &mut p.timeline.video_tracks[1].clips;
        tr.insert(0, clip(&a, 5.0, 2.0, 0.0)); // earlier in the Vec, later position: drawn on top of b
        assert_eq!(ids(&p, 6.0), ["b", "a"]);
        p.timeline.video_tracks[1].clips[1].position = 5.0; // a tie: the later Vec entry (b) is on top
        assert_eq!(ids(&p, 6.0), ["a", "b"]);
        p.timeline.video_tracks[1].clips[0].muted = true;
        assert_eq!(ids(&p, 6.0), ["b"]);
    }

    #[test]
    fn source_frame_rounding_rate_and_reverse() {
        let mut p = project();
        for fps in [29.97, 23.976] {
            p.settings.frame_rate = fps;
            let c = &mut p.timeline.video_tracks[0].clips[0];
            c.in_point = 2.0 + 0.4 / fps; // off the frame grid by 0.4 frame
            for n in [300i64, 301, 350] {
                let t = n as f64 / fps;
                let sf = drawn(&p, t)[1].1.unwrap();
                assert_eq!(sf, ((2.0 + 0.4 / fps + t - 10.0) * fps).round() as i64, "{fps} {n}");
            }
        }
        p.settings.frame_rate = 30.0;
        let c = &mut p.timeline.video_tracks[0].clips[0];
        c.in_point = 2.0;
        c.rate = 2.0;
        assert_eq!(drawn(&p, 11.0)[1].1, Some(120)); // 2 + 1 s x 2 = 4 s
        assert_eq!(drawn(&p, 12.0)[1].1, Some(180));
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.rate, c.reverse) = (1.0, true);
        assert_eq!(src_time(c, 15.0), 2.0); // the event end shows in_point
        assert_eq!(src_time(c, 10.0), 7.0);
        // Reversed frames are the forward frames 60..=209 mirrored: frame k shows forward frame N - 1 - k.
        let fwd: Vec<_> = {
            let mut q = p.clone();
            q.timeline.video_tracks[0].clips[0].reverse = false;
            (300..450).map(|n| drawn(&q, n as f64 / 30.0)[1].1.unwrap()).collect()
        };
        assert_eq!((fwd[0], fwd[149]), (60, 209));
        for k in 0..150 {
            assert_eq!(drawn(&p, (300 + k) as f64 / 30.0)[1].1, Some(fwd[149 - k]), "frame {k}");
        }
    }

    /// 60p in a 30p project at half speed (shoot 60, conform to 30): every output frame is the next source frame.
    #[test]
    fn slow_motion_reaches_every_source_frame() {
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        let m = &mut p.media_pool[0];
        m.frame_rate = Some(60.0);
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.in_point, c.rate) = (0.0, 0.5);
        let sfs: Vec<i64> = (300..306).map(|n| drawn(&p, n as f64 / 30.0)[0].1.unwrap()).collect();
        assert_eq!(sfs, [0, 1, 2, 3, 4, 5]);
        // At normal speed the project grid is exact and stays (no extra frames read).
        p.timeline.video_tracks[0].clips[0].rate = 1.0;
        assert_eq!(drawn(&p, 301.0 / 30.0)[0].1, Some(1));
    }

    /// R3a: an 8 s clip extended to 20 s shows source 0..8, 0..8, 0..4; with Loop off the last frame holds. Its sound
    /// is read in the same three passes.
    #[test]
    fn a_looping_event_repeats_its_media() {
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        p.media_pool[0].duration = 8.0;
        p.media_pool[0].sample_rate = Some(48_000);
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.position, c.in_point, c.duration) = (0.0, 0.0, 20.0);
        let sf = |p: &Project, t: f64| drawn(p, t)[0].1.unwrap();
        assert_eq!([0.0, 7.9, 8.0, 15.0, 16.0, 19.9].map(|t| sf(&p, t)), [0, 237, 0, 210, 0, 117]);
        p.timeline.video_tracks[0].clips[0].looping = false;
        assert!((239..=240).contains(&sf(&p, 19.9)), "the last frame holds (as before R3a)");
        // A reversed loop runs back through each pass.
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.looping, c.reverse) = (true, true);
        assert_eq!([0.0, 3.9, 4.0, 19.9, 599.0 / 30.0].map(|t| sf(&p, t)), [119, 2, 239, 2, 0]);
        // Audio: one stream per pass.
        let mut c = p.timeline.video_tracks[0].clips[0].clone();
        c.reverse = false;
        p.timeline.audio_tracks[0].clips.push(c);
        let a = compile_audio(&p);
        let passes: Vec<(f64, f64, f64)> = a.tracks[0].events[0].passes.iter().map(|s| (s.pos, s.dur, s.in_point)).collect();
        assert_eq!(passes, [(0.0, 8.0, 0.0), (8.0, 8.0, 0.0), (16.0, 4.0, 0.0)]);
        assert_eq!((a.tracks[0].events[0].src.pos, a.tracks[0].events[0].src.dur), (0.0, 20.0), "fades span the whole event");
    }

    /// The video event of `drawn` at `t`, as planned.
    fn event_at(p: &Project, t: f64) -> EventPlan {
        let vp = compile(p);
        let mut fp = frame_plan(&vp, frame_at(t, vp.fps));
        match fp.layers.pop().and_then(|mut l| l.items.pop()) {
            Some(Item::Event(e)) => e,
            other => panic!("{other:?}"),
        }
    }

    /// R3b: a 25p source in a 30p project is resampled (Smart): each frame blends the two source frames around its
    /// time, read on the source's own grid. Disable shows the latest frame; Force blends whenever frames fall between
    /// source frames, and Optical Flow interpolates instead.
    #[test]
    fn resample_blends_neighbouring_source_frames() {
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        p.media_pool[0].frame_rate = Some(25.0);
        p.settings.resample = Resample::Smart;
        let c = &mut p.timeline.video_tracks[0].clips[0];
        c.in_point = 0.0; // a: 10..15 s, source 0..5 s
        // Frame 301 is 10.0333 s, source 1/30 s: 25p frame 0.8333.
        let e = event_at(&p, 301.0 / 30.0);
        assert_eq!((e.src.m.grid, e.src.sf), (25.0, Some(0)));
        let (n, w) = e.next.unwrap();
        assert!(n == 1 && (w - 5.0 / 6.0).abs() < 1e-4, "{n} {w}");
        p.timeline.video_tracks[0].clips[0].resample = Some(Resample::Disable);
        let e = event_at(&p, 301.0 / 30.0);
        assert!(e.next.is_none() && e.src.m.grid == 0.0 && e.src.sf == Some(1), "the project grid, the frame at or before");
        // A 30p source at normal speed: Smart leaves it, Force blends (on frame times: nothing to blend).
        p.media_pool[0].frame_rate = Some(30.0);
        p.timeline.video_tracks[0].clips[0].resample = None;
        assert!(event_at(&p, 10.5).next.is_none() && event_at(&p, 10.5).src.m.grid == 0.0);
        p.media_pool[0].frame_rate = Some(60.0); // every project frame is a whole 60p frame: read as before
        assert!(event_at(&p, 301.0 / 30.0).next.is_none() && event_at(&p, 301.0 / 30.0).src.m.grid == 0.0);
        p.media_pool[0].frame_rate = Some(30.0);
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.resample, c.rate) = (Some(Resample::Force), 0.5);
        let e = event_at(&p, 301.0 / 30.0); // half speed: source 1/60 s, between frames 0 and 1
        assert_eq!(e.src.sf, Some(0));
        assert!(e.next.is_some_and(|(n, w)| n == 1 && (w - 0.5).abs() < 1e-4), "{:?}", e.next);
        // Optical Flow: the slow motion is interpolated onto a 60 fps grid of its own (another decoder), not blended.
        p.timeline.video_tracks[0].clips[0].resample = Some(Resample::OpticalFlow);
        let e = event_at(&p, 301.0 / 30.0);
        assert!(e.next.is_none() && e.src.m.flow && e.src.m.grid == 60.0 && &*e.src.m.id == "a#0f", "{:?}", e.src.m);
        assert_eq!(e.src.sf, Some(1));
        // An old project opens with resampling off.
        let old: Project = serde_json::from_str(&serde_json::to_string(&Project::new("o")).unwrap().replace(r#","resample":"Smart""#, "")).unwrap();
        assert_eq!(old.settings.resample, Resample::Disable);
    }

    /// R3b: Stream ▸ decodes another video stream under its own id; the Undersample rate holds frames; Maintain Aspect
    /// Ratio off stretches; Reduce Interlace Flicker reaches the compositor.
    #[test]
    fn stream_undersample_aspect_and_flicker() {
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        p.media_pool[0].video_streams = 2;
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.stream, c.reduce_flicker) = (1, true);
        let e = event_at(&p, 11.0);
        assert_eq!((&*e.src.m.id, e.src.m.stream, e.src.m.proxy.is_none(), e.flicker), ("a#1", 1, true, true));
        // Half the frame rate: each source frame shows for two project frames.
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.stream, c.undersample) = (0, Some(0.5));
        let sfs: Vec<_> = (300..306).map(|n| event_at(&p, n as f64 / 30.0).src.sf.unwrap()).collect();
        assert_eq!(sfs, [60, 60, 62, 62, 64, 64]);
        // 1920x1080 media in a 4:3 project: fitted (letterboxed) or stretched to the full frame.
        (p.settings.width, p.settings.height) = (1440, 1080);
        let fit = event_at(&p, 11.0).place;
        p.timeline.video_tracks[0].clips[0].keep_aspect = false;
        let stretch = event_at(&p, 11.0).place;
        assert_eq!((fit.apply(0.0, 0.0).1 > 0.1, stretch.apply(0.0, 0.0), stretch.apply(1.0, 1.0)), (true, (0.0, 0.0), (1.0, 1.0)));
    }

    /// An odd size (an imported VEGAS project) is composed one pixel smaller, as 4:2:0 encoders need.
    #[test]
    fn odd_frame_sizes_compose_even() {
        let mut p = project();
        (p.settings.width, p.settings.height) = (1279, 719);
        let vp = compile(&p);
        assert_eq!((vp.w, vp.h), (1278, 718));
    }

    #[test]
    fn warm_frames_cross_the_loop_wrap() {
        let vp = compile(&project()); // event starts at frames 0, 300 and 900
        assert_eq!(warm_frames(&vp, 280, 45, None), [300]);
        assert_eq!(warm_frames(&vp, 280, 45, Some((150, 360))), [300]); // the loop end is not near yet
        assert_eq!(warm_frames(&vp, 340, 45, Some((150, 360))), [150]); // the loop start, mid-event
        assert_eq!(warm_frames(&vp, 890, 45, Some((360, 930))), [900, 360]);
        assert_eq!(warm_frames(&vp, 590, 45, Some((297, 600))), [297, 300]); // and a start just after the wrap
    }

    #[test]
    fn colour_matrix() {
        let mut m = media("a", MediaType::Video);
        assert_eq!(matrix(&m), Some("bt709")); // untagged HD
        m.height = Some(480);
        assert_eq!(matrix(&m), None);
        m.color_matrix = Some("bt470bg".into());
        assert_eq!(matrix(&m), Some("bt470"));
        assert_eq!(matrix(&media("i", MediaType::Image)), None); // an untagged JPEG stays BT.601
    }

    #[test]
    fn effective_end_and_loop_frames() {
        assert_eq!(effective_end(10.0, None), 10.0);
        assert_eq!(effective_end(10.0, Some((12.0, 14.0))), 14.0);
        assert_eq!(effective_end(10.0, Some((2.0, 4.0))), 10.0);
        assert_eq!(loop_frames((1.0, 2.0), 30.0), (30, 60));
        assert_eq!(loop_frames((1.01, 2.01), 30.0), (30, 61));
    }

    #[test]
    fn dissolve_rule_and_transition_progress() {
        let mut p = project();
        let b = p.media_pool[1].clone();
        let tr = &mut p.timeline.video_tracks[0].clips;
        tr[0].fade_out = 2.0; // a: 10..15, crossfades into b2 over 13..15
        let mut b2 = clip(&b, 13.0, 5.0, 0.0);
        b2.fade_in = 2.0;
        tr.push(b2);
        p.timeline.video_tracks[1].visible = false;
        let d = drawn(&p, 14.0);
        assert_eq!((d[0].0.as_str(), d[0].2), ("a", 1.0)); // outgoing stays opaque inside the overlap
        assert_eq!(d[1].0, "b");
        assert!((d[1].2 - 0.5).abs() < 1e-3); // incoming at its (smooth) fade-in midpoint

        p.timeline.video_tracks[0].clips[1].transition = Some(Transition { plugin: "milan.tr.dissolve".into(), ..Default::default() });
        let vp = compile(&p);
        let mix_p = |vp: &VideoPlan, n| match &frame_plan(vp, n).layers[0].items[..] {
            [Item::Mix { a: Some(_), b: Some(b), p, kind: Some(k) }] if k.id == "milan.tr.dissolve" => (*p, b.alpha),
            other => panic!("{other:?}"),
        };
        assert_eq!(mix_p(&vp, 390), (0.0, 1.0)); // 13.0 s: start of the overlap
        let (end, _) = mix_p(&vp, 449); // the last frame inside it
        assert!((end - 59.0 / 60.0).abs() < 1e-4);
        assert!(matches!(&frame_plan(&vp, 450).layers[0].items[..], [Item::Event(_)])); // 15.0 s: a has ended
        // R4a: a Transition Progress envelope sets the progress: held at 25% here, whatever the time.
        p.timeline.video_tracks[0].clips[1].transition.as_mut().unwrap().progress =
            Keyframes { keys: vec![Keyframe { t: 0.0, v: 0.25, curve: Curve::Linear }] };
        let vq = compile(&p);
        assert!([390, 420, 449].iter().all(|&n| mix_p(&vq, n).0 == 0.25));
        // 0 -> 100% -> 0 over the overlap: back to the outgoing picture at the end.
        p.timeline.video_tracks[0].clips[1].transition.as_mut().unwrap().progress = Keyframes {
            keys: vec![
                Keyframe { t: 0.0, v: 0.0, curve: Curve::Linear },
                Keyframe { t: 0.5, v: 1.0, curve: Curve::Linear },
                Keyframe { t: 1.0, v: 0.0, curve: Curve::Linear },
            ],
        };
        let vq = compile(&p);
        assert!((mix_p(&vq, 420).0 - 1.0).abs() < 1e-6 && mix_p(&vq, 449).0 < 0.05);
        p.timeline.video_tracks[0].clips[1].transition.as_mut().unwrap().progress = Keyframes::default();
        // A lone fade-in with a transition mixes from transparent.
        p.timeline.video_tracks[0].clips.remove(0);
        let vp = compile(&p);
        assert!(matches!(&frame_plan(&vp, 420).layers[0].items[..], [Item::Mix { a: None, p, .. }] if (*p - 0.5).abs() < 1e-6));
        // R4a: a transition on a fade-out with nothing after it mixes out to transparent, at the event's own level.
        let c = &mut p.timeline.video_tracks[0].clips[0]; // b: 13..18 s
        (c.fade_out, c.transition_out) = (2.0, Some(Transition { plugin: "milan.tr.linear_wipe".into(), ..Default::default() }));
        let vp = compile(&p);
        assert!(matches!(&frame_plan(&vp, 450).layers[0].items[..], [Item::Event(e)] if e.alpha == 1.0)); // 15 s: before the fade
        match &frame_plan(&vp, 510).layers[0].items[..] {
            [Item::Mix { a: Some(a), b: None, p, kind: Some(k) }] => {
                assert!(k.id == "milan.tr.linear_wipe" && (*p - 0.5).abs() < 1e-6 && a.alpha == 1.0)
            }
            other => panic!("{other:?}"),
        }
    }

    /// R4a: video track Mute and Fade to Color envelopes; Velocity reaches the frame plan (and resamples, being off speed).
    #[test]
    fn track_mute_fade_to_color_and_velocity() {
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        let key = |t, v, curve| Keyframe { t, v, curve };
        let t = &mut p.timeline.video_tracks[0]; // a: 10..15 s
        t.envelopes.push(Envelope { kind: EnvKind::Mute, points: Keyframes { keys: vec![key(0.0, 1.0, Curve::Hold), key(12.0, 0.0, Curve::Hold)] } });
        assert_eq!((ids(&p, 11.0), ids(&p, 12.5)), (vec!["a".to_string()], vec![]));
        let t = &mut p.timeline.video_tracks[0];
        t.envelopes.clear();
        t.fade_colors = [[255, 0, 0], [0, 0, 255]];
        t.envelopes.push(Envelope {
            kind: EnvKind::FadeToColor,
            points: Keyframes { keys: vec![key(10.0, 0.0, Curve::Linear), key(12.0, -1.0, Curve::Linear), key(14.0, 0.5, Curve::Linear)] },
        });
        let fade = |p: &Project, s: f64| frame_plan(&compile(p), frame_at(s, 30.0)).layers[0].fade;
        assert_eq!((fade(&p, 10.0), fade(&p, 12.0), fade(&p, 14.0)), (None, Some(([0, 0, 255], 1.0)), Some(([255, 0, 0], 0.5))));
        p.timeline.video_tracks[0].envelopes.clear();
        // Velocity 200%: source frame 60 + 2 x 30 a second after the start; Smart resampling now blends (off speed).
        p.settings.resample = Resample::Smart;
        assert_eq!(event_at(&p, 11.0).src.m.grid, 0.0, "30p at normal speed: nothing to blend");
        p.timeline.video_tracks[0].clips[0]
            .envelopes
            .push(Envelope { kind: EnvKind::Velocity, points: Keyframes { keys: vec![key(0.0, 2.0, Curve::Linear)] } });
        assert_eq!(drawn(&p, 11.0)[0].1, Some(120));
        assert_eq!(event_at(&p, 11.0).src.m.grid, 30.0);
    }

    #[test]
    fn opacity_envelope_level_and_curves() {
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.fade_in, c.fade_in_curve) = (2.0, Curve::Linear);
        c.envelopes.push(Envelope { kind: EnvKind::Opacity, points: Keyframes { keys: vec![Keyframe { t: 0.0, v: 0.5, curve: Curve::Linear }] } });
        assert!((drawn(&p, 10.5)[0].2 - 0.125).abs() < 1e-6); // 0.25 linear fade x 0.5 opacity
        let t = &mut p.timeline.video_tracks[0];
        t.volume = 0.5;
        t.envelopes
            .push(Envelope { kind: EnvKind::CompositeLevel, points: Keyframes { keys: vec![Keyframe { t: 0.0, v: 0.5, curve: Curve::Linear }] } });
        let vp = compile(&p);
        assert_eq!(frame_plan(&vp, 330).layers[0].opacity, 0.25);
    }

    /// R7: Make Compositing Child marks the track below a parent; the parent stays in the plan without a picture of
    /// its own; a child of a parent that does not show composites on its own; Custom carries its compositor.
    #[test]
    fn parent_child_and_custom_in_the_plan() {
        let mut p = project(); // track 0 (a: 10..15 s) over track 1 (b: 0..20 s)
        p.timeline.video_tracks[1].child = true;
        p.timeline.video_tracks[0].parent_mode = Composite::Add;
        let flags = |p: &Project, t: f64| {
            frame_plan(&compile(p), frame_at(t, 30.0)).layers.iter().map(|l| (l.child, l.parent.map(|x| x.0), l.items.len())).collect::<Vec<_>>()
        };
        assert_eq!(flags(&p, 11.0), [(true, None, 1), (false, Some(Composite::Add), 1)]);
        assert_eq!(flags(&p, 5.0), [(true, None, 1), (false, Some(Composite::Add), 0)], "the parent stays without its event");
        p.timeline.video_tracks[0].muted = true;
        assert_eq!(flags(&p, 11.0), [(true, None, 1)]);
        // The top track cannot be a child.
        let mut q = project();
        q.timeline.video_tracks[0].child = true;
        assert_eq!(flags(&q, 11.0), [(false, None, 1), (false, None, 1)]);
        let t = &mut q.timeline.video_tracks[0];
        (t.composite, t.compositor) = (Composite::Custom, Some(plugins::new_fx(plugins::find("milan.comp.bump_map").unwrap(), None)));
        assert_eq!(frame_plan(&compile(&q), 330).layers[1].compositor.as_ref().map(|c| c.id), Some("milan.comp.bump_map"));
    }

    /// R7: the Video Bus Track's Motion Blur Amount gives weighted sub-frames over its length (asymmetric types trail the
    /// frame); Supersampling alone spreads them over the frame; sub-frames move Track Motion and Pan/Crop but keep the
    /// source frame, and Bypass Motion Blur keeps a track still.
    #[test]
    fn motion_blur_samples_and_sub_frames() {
        let mut p = project();
        let env = |kind, v| Envelope { kind, points: Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Curve::Linear }] } };
        assert!(frame_plan(&compile(&p), 330).samples.is_empty());
        p.timeline.master.video_envelopes = vec![env(EnvKind::MotionBlur, 0.2)];
        let s = frame_plan(&compile(&p), 330).samples;
        assert_eq!(s.len(), 6); // 0.2 s at 30 fps
        assert!(s.iter().all(|x| x.0.abs() <= 0.1) && s[0].1 < s[2].1, "centred, Gaussian: {s:?}");
        p.settings.motion_blur = BlurType::AsymmetricBox;
        let s = frame_plan(&compile(&p), 330).samples;
        assert!(s.iter().all(|x| x.0 <= 0.0 && x.0 >= -0.2 && x.1 == 1.0), "{s:?}");
        p.timeline.master.video_envelopes = vec![env(EnvKind::Supersampling, 3.0)];
        let s = frame_plan(&compile(&p), 330).samples;
        assert!(s.len() == 4 && s.iter().all(|x| x.0.abs() < 0.5 / 30.0), "{s:?}");
        // Track Motion keyed across the second: sub-frames move it; the source frame stays.
        let t = &mut p.timeline.video_tracks[0];
        t.motion = Keyframes {
            keys: vec![
                Keyframe { t: 10.0, v: Motion::default(), curve: Curve::Linear },
                Keyframe { t: 12.0, v: Motion { x: 1.0, ..Default::default() }, curve: Curve::Linear },
            ],
        };
        let vp = compile(&p);
        let (a, b) = (frame_plan_at(&vp, 330, 0.0), frame_plan_at(&vp, 330, 0.5));
        assert!((b.layers[1].motion.tx - a.layers[1].motion.tx - 0.25).abs() < 1e-9);
        let item_sf = |fp: &FramePlan| match &fp.layers[1].items[0] {
            Item::Event(e) => e.src.sf,
            _ => None,
        };
        assert_eq!(item_sf(&a), item_sf(&b));
        p.timeline.video_tracks[0].bypass_blur = true;
        let vp = compile(&p);
        assert_eq!(frame_plan_at(&vp, 330, 0.5).layers[1].motion, frame_plan_at(&vp, 330, 0.0).layers[1].motion);
        // The bus Fade to Color, towards its bottom colour.
        p.timeline.master.video_envelopes = vec![env(EnvKind::FadeToColor, -0.5)];
        p.timeline.master.fade_colors[1] = [10, 20, 30];
        assert_eq!(frame_plan(&compile(&p), 330).fade, Some(([10, 20, 30], 0.5)));
    }

    /// R7: Pan/Crop masks reach the event plan at the frame's time (disabled ones and paths under 3 points do not).
    #[test]
    fn masks_reach_the_event_plan() {
        use crate::project::Mask;
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        let path = vec![[0.0, 0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 1.0, 0.0, 0.0, 0.0, 0.0]];
        let m = |mode| Mask {
            path: Keyframes { keys: vec![Keyframe { t: 0.0, v: path.clone(), curve: Curve::Linear }] },
            mode,
            opacity: 0.5,
            feather: 0.1,
            feather_type: Default::default(),
        };
        p.timeline.video_tracks[0].clips[0].masks =
            vec![m(MaskMode::Negative), m(MaskMode::Disabled), Mask { path: Keyframes::default(), ..m(MaskMode::Positive) }];
        let e = event_at(&p, 11.0);
        assert_eq!(e.masks, vec![MaskPlan { path, negative: true, opacity: 0.5, feather: 0.1, feather_type: Default::default() }]);
    }

    #[test]
    fn frame_plan_key_is_stable_and_sensitive() {
        let mut p = project();
        let key = |p: &Project| frame_plan(&compile(p), 345).key();
        let k = key(&p);
        assert_eq!(k, key(&p));
        let edits: [&dyn Fn(&mut Project); 6] = [
            &|p| p.timeline.video_tracks[0].clips[0].in_point += 0.1,
            &|p| p.timeline.video_tracks[0].clips[0].fade_in = 3.0,
            &|p| p.timeline.video_tracks[0].volume = 0.9,
            &|p| p.timeline.video_tracks[0].composite = Composite::Screen,
            &|p| {
                p.timeline.video_tracks[0].clips[0].pan_crop =
                    Keyframes { keys: vec![Keyframe { t: 0.0, v: PanCrop { w: 0.5, h: 0.5, ..Default::default() }, curve: Curve::Linear }] }
            },
            &|p| {
                p.timeline.video_tracks[0].motion =
                    Keyframes { keys: vec![Keyframe { t: 0.0, v: Motion { x: 0.1, ..Default::default() }, curve: Curve::Linear }] }
            },
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut q = p.clone();
            edit(&mut q);
            assert_ne!(key(&q), k, "edit {i}");
        }
        p.timeline.video_tracks[0].clips[0].name = "renamed".into(); // does not change the picture
        assert_eq!(key(&p), k);
    }

    #[test]
    fn proxies_are_used_at_draft_and_preview_only() {
        let mut p = project();
        let (mut v, mut img) = (media("pv", MediaType::Video), media("pi", MediaType::Image));
        (v.path, img.path) = ("proxied-video.bin".into(), "proxied-image.bin".into());
        p.timeline.video_tracks[0].clips[0].media_id = Some("pv".into());
        p.timeline.video_tracks[1].clips[1].media_id = Some("pi".into());
        p.media_pool.extend([v, img]);
        let before = frame_plan(&compile(&p), 345).key();
        crate::proxy::set_ready("proxied-video.bin".into(), "pv.proxy.mp4".into());
        crate::proxy::set_ready("proxied-image.bin".into(), "pi.proxy.mp4".into());
        let vp = compile(&p);
        let refs: Vec<&MediaRef> = vp.tracks.iter().flat_map(|t| &t.events).map(|e| &*e.m).collect();
        let r = |id: &str| *refs.iter().find(|m| &*m.id == id).unwrap();
        assert_eq!(r("pv").proxy_for(Quality::Draft), Some(Path::new("pv.proxy.mp4")));
        assert!(r("pv").proxy_for(Quality::Preview).is_some());
        assert!(r("pv").proxy_for(Quality::Good).is_none() && r("pv").proxy_for(Quality::Best).is_none());
        assert!(r("pi").proxy.is_none(), "stills are never proxied");
        assert!(r("b").proxy.is_none());
        // A frame that now decodes from the proxy is a different cached picture.
        assert_ne!(frame_plan(&vp, 345).key(), before);
        // R11: a render never decodes the proxy, whatever its quality.
        let vp = vp.without_proxies();
        assert!(vp.tracks.iter().flat_map(|t| &t.events).all(|e| e.m.proxy.is_none()));
    }

    /// GPU upload: a source with planes streams its exact planes at its own size (any quality, never from a proxy), and
    /// for the preview its scaled Draft and Preview pictures (an even width) as 4:2:2 planes of its range and matrix,
    /// from the source or its proxy (except at the proxy's own width, which converts unscaled); Good and Best, and
    /// sources without planes, never.
    #[test]
    fn preview_planes_are_for_scaled_draft_and_preview_pictures() {
        use crate::yuv::{Matrix, Sub, Yuv};
        let y = Yuv { sub: Sub::S420, full: true, matrix: Matrix::Bt601 };
        let m = MediaRef { planes: Some(y), ..(*crate::composite::tests::media(1920, 1080)).clone() };
        let pre = Yuv { sub: Sub::S422, ..y };
        for q in Quality::ALL {
            assert_eq!(m.planes_at(1920, 1080, q), Some(y), "{q:?}");
            assert_eq!(m.preview_planes_at(1920, 1080, q), None, "{q:?}: the exact planes");
            assert_eq!(m.planes_at(960, 540, q), None, "{q:?}");
            let scaled = matches!(q, Quality::Draft | Quality::Preview).then_some(pre);
            for (w, h) in [(960, 540), (480, 270), (864, 487), (1920, 1078)] {
                assert_eq!(m.preview_planes_at(w, h, q), scaled, "{q:?} {w}x{h}");
            }
            assert_eq!(m.preview_planes_at(961, 540, q), None, "{q:?}: an odd width");
            assert_eq!(MediaRef { planes: None, ..m.clone() }.preview_planes_at(960, 540, q), None);
        }
        let px = MediaRef { proxy: Some("p.proxy.mp4".into()), ..m.clone() };
        assert_eq!(px.planes_at(1920, 1080, Quality::Preview), None, "a proxy is another picture");
        assert_eq!(px.preview_planes_at(1920, 1080, Quality::Preview), Some(pre), "scaled up from the proxy");
        assert_eq!(px.preview_planes_at(960, 540, Quality::Draft), Some(pre));
        assert_eq!(px.preview_planes_at(1280, 720, Quality::Preview), None, "the proxy's own width");
        assert_eq!(px.preview_planes_at(960, 540, Quality::Good), None, "Good reads the source, exactly");
    }

    /// R11: Adjust source media keeps a square-pixel source's shape in a project of wide pixels and deinterlaces
    /// interlaced sources with the project's method; off, sources are used as they are.
    #[test]
    fn adjust_source_media_conforms_shape_and_fields() {
        use crate::project::Deinterlace;
        let mut p = project();
        let mut m = media("il", MediaType::Video);
        (m.width, m.height, m.interlaced) = (Some(1920), Some(1080), true);
        p.timeline.video_tracks[0].clips[0].media_id = Some("il".into());
        p.media_pool.push(m);
        (p.settings.par, p.settings.deinterlace) = (1.2121, Deinterlace::Blend);
        let r = |p: &Project| {
            let vp = compile(p);
            let m = vp.tracks.iter().flat_map(|t| &t.events).map(|e| e.m.clone()).find(|m| &*m.id == "il").unwrap();
            (m.w, m.h, m.deint)
        };
        assert_eq!(r(&p), (1584, 1080, Deinterlace::Blend.filter()));
        p.settings.deinterlace = Deinterlace::None;
        assert_eq!(r(&p).2, "");
        p.settings.adjust_media = false;
        p.settings.deinterlace = Deinterlace::Interpolate;
        assert_eq!(r(&p), (1920, 1080, ""));
    }

    #[test]
    fn fx_chains_and_generated_media() {
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        let fx = |id: &str, enabled| Fx { enabled, ..plugins::new_fx(plugins::find(id).unwrap(), None) };
        let mut blur = fx("milan.fx.gaussian_blur", true);
        let ramp = vec![Keyframe { t: 0.0, v: 0.0, curve: Curve::Linear }, Keyframe { t: 2.0, v: 0.02, curve: Curve::Linear }];
        blur.params.insert("h_range".into(), Keyframes { keys: ramp });
        let unknown = Fx { plugin: "ofx:someone.else".into(), ..fx("milan.fx.invert", true) };
        p.timeline.video_tracks[0].clips[0].fx = vec![blur, fx("milan.fx.invert", false), unknown];
        p.timeline.video_tracks[0].fx = vec![fx("milan.fx.sepia", true)];
        p.timeline.master.video_fx = vec![fx("milan.fx.vignette", true)];
        let fp = frame_plan(&compile(&p), 330); // 11 s: 1 s into event a
        let Item::Event(e) = &fp.layers[0].items[0] else { panic!("{fp:?}") };
        assert_eq!(e.fx.len(), 1, "disabled and unknown plug-ins are bypassed");
        assert!((e.fx[0].f("h_range") - 0.01).abs() < 1e-6, "event FX keys are event-relative");
        assert_eq!((fp.layers[0].fx[0].id, fp.out_fx[0].id), ("milan.fx.sepia", "milan.fx.vignette"));

        // Generated media draws at the project size; one whose generator is unknown draws nothing.
        let mut g = MediaItem {
            id: "g".into(),
            media_type: MediaType::Image,
            duration: 86400.0,
            generator: Some(fx("milan.gen.solid", true)),
            ..Default::default()
        };
        p.media_pool.push(g.clone());
        p.timeline.video_tracks[0].clips.push(clip(&g, 20.0, 5.0, 0.0));
        (g.id, g.generator) = ("u".into(), Some(Fx { plugin: "milan.gen.future".into(), ..fx("milan.gen.solid", true) }));
        p.media_pool.push(g.clone());
        p.timeline.video_tracks[0].clips.push(clip(&g, 30.0, 5.0, 0.0));
        let vp = compile(&p);
        let fp = frame_plan(&vp, 660);
        let Item::Event(e) = &fp.layers[0].items[0] else { panic!("{fp:?}") };
        assert_eq!((&*e.src.m.id, e.src.m.w, e.src.m.h, e.src.sf), ("g", 1920, 1080, None));
        let (ev, t) = e.src.generator.as_ref().unwrap();
        assert_eq!((ev.id, *t), ("milan.gen.solid", 0.0)); // static: always time 0, so it renders once
        assert!(frame_plan(&vp, 960).layers.is_empty());
    }

    /// R57: Media FX run before the Event FX on every event of the file (video), or before the Audio Event FX
    /// (sound-only media); an A/V file's Video FX leave its sound alone. Rotate 90° turns the decode, and both change
    /// the prerender section hash (which needs no new version: nothing changes for media without them).
    #[test]
    fn media_fx_and_rotation_reach_the_plans() {
        let mut p = project();
        p.timeline.video_tracks[1].visible = false;
        let fx = |id: &str| plugins::new_fx(plugins::find(id).unwrap(), None);
        p.timeline.video_tracks[0].clips[0].fx = vec![fx("milan.fx.sepia")];
        p.media_pool[0].planes = Some("yuv420p tv".into());
        let before = range_hash(&compile(&p), 300, 360);
        p.media_pool[0].fx = vec![fx("milan.fx.invert")];
        let e = event_at(&p, 11.0);
        assert_eq!(e.fx.iter().map(|f| f.id).collect::<Vec<_>>(), ["milan.fx.invert", "milan.fx.sepia"]);
        // GPU upload: Media FX run on the converted picture as Event FX do, so the planes stay; a turn is a decode
        // filter, so a turned file comes as RGBA.
        assert!(e.src.m.planes.is_some());
        let with_fx = range_hash(&compile(&p), 300, 360);
        assert_ne!(with_fx, before, "Media FX change the section");
        assert!(crate::edit::rotate_media(&mut p, &["a".to_string()], true));
        let e = event_at(&p, 11.0);
        assert_eq!((e.src.m.w, e.src.m.h, e.src.m.pre.as_str()), (1080, 1920, "transpose=clock,"));
        assert!(e.src.m.planes.is_none());
        assert_ne!(range_hash(&compile(&p), 300, 360), with_fx, "a turn changes the section");
        // Sound: a WAV's Audio FX run first; the video file's Video FX never reach its audio event.
        let mut wav = media("w", MediaType::Audio);
        (wav.sample_rate, wav.fx) = (Some(48_000), vec![fx("milan.afx.eq")]);
        p.media_pool[0].sample_rate = Some(48_000);
        let mut c = clip(&wav, 0.0, 4.0, 0.0);
        c.fx = vec![fx("milan.afx.reverb")];
        p.timeline.audio_tracks[0].clips = vec![c, clip(&p.media_pool[0].clone(), 5.0, 4.0, 0.0)];
        p.media_pool.push(wav);
        let ap = compile_audio(&p);
        let chains: Vec<Vec<&str>> = ap.tracks[0].events.iter().map(|e| e.fx.iter().map(|f| f.plugin.as_str()).collect()).collect();
        assert_eq!(chains, [vec!["milan.afx.eq", "milan.afx.reverb"], vec![]]);
    }

    #[test]
    fn upcoming_lists_event_starts() {
        let p = project();
        let vp = compile(&p);
        assert_eq!(upcoming(&vp, 0, 300), [300]); // a at 10 s; b at 0 is not after n0
        assert_eq!(upcoming(&vp, 300, 1000), [900]);
    }
}
