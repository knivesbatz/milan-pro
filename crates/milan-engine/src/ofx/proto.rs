//! The messages between Milan Pro and `milan-plugin-host.exe` (shared by both binaries): length-prefixed JSON over the
//! named pipe, one reply per request. Pictures do not travel here: they are in shared memory (`Render::shm`).
#![allow(dead_code)]
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::PathBuf;

/// The largest message either side accepts (a describe of a big bundle is well under it).
pub const MAX_MSG: u32 = 64 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Req {
    /// Load the binary (once per host) and run each plug-in's load action.
    Load {
        binary: PathBuf,
    },
    /// Describe plug-in `index` of the loaded binary (describe, then describeInContext: Filter, else General).
    Describe {
        index: u32,
    },
    Render(Render),
    /// A push button of the instance was clicked (its name), or "" to only create the instance and read its values.
    /// No picture: `Render::shm` is unused.
    Button(Render, String),
    /// Testing aid: the host panics (the R32 crash test without a plug-in).
    Panic,
    /// R34a/R35: the loaded binary is a VST3 or CLAP module (by its extension): list its audio effects.
    AScan,
    /// Make (or reset) an audio plug-in instance without processing: its latency and tail, its values.
    AOpen(AInstance),
    /// Process `frames` interleaved 32-bit float frames of `inst.channels` channels (stereo when 0): the input at the
    /// start of the shared memory, the output right after it (`frames * channels * 4` bytes each).
    AProcess(AProcess),
    /// The instance's state (component and controller), for the project and `.vstpreset` files.
    AGetState(AInstance),
    /// Load a state into the instance (a `.vstpreset`, a program): the values afterwards come back.
    ASetState(AInstance, AState),
    /// R34b: the plug-in's own editor window, owned by the host.
    AEditor(AInstance, EditorOp),
    /// Forget an instance (its FX was removed).
    AClose(String),
    /// R35 research spike: enumerate the DirectX Media Object audio effects and try one; the findings are in
    /// `Outcome::messages`. Read-only; nothing is kept.
    DmoProbe,
    /// Can this process make a Vulkan device of its own (as Spektrafilm does)? The answer is in `Outcome::messages`.
    GpuCheck,
    /// A4: an AE-format instance's sequence data, flattened (`Outcome::blob`; None when the host has no such instance).
    AexFlatten {
        index: u32,
        instance: String,
    },
    /// A5: the answer to `Reply::NeedFrame` during a render: true when Milan wrote the frame after the output in shared
    /// memory, false for none (an AE-format plug-in gets a transparent one, an OFX plug-in the current frame).
    Frame(bool),
    /// The answer to `Reply::NeedValues`: every parameter's value at that time, as `Render::params` has them.
    Values(Vec<(String, PVal)>),
    /// 10.24: an OFX instance's overlay interact (no picture: `Render::shm` is unused): draw it, or give it a pen or key
    /// event. The reply's `Outcome::overlay` has what it drew; its parameter edits come back as for a button.
    Overlay(Render, OverlayView, OverlayOp),
    /// A parameter's own interact (its `kOfxParamPropInteractV1`, or a parametric parameter's
    /// `kOfxParamPropParametricInteractBackground`), named by the parameter, drawn in the FX window: as `Overlay`, in
    /// the interact's own coordinates (`OverlayView`: the control's size; a curve background: the curve's units).
    ParamInteract(Render, String, OverlayView, OverlayOp),
    Quit,
}

/// 10.24: where an overlay draws: the Video Preview's frame, in canonical coordinates (project pixels, origin bottom
/// left).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OverlayView {
    /// Canonical units per screen pixel (x, y).
    pub pixel_scale: [f64; 2],
    /// The frame's size on screen, in pixels.
    pub viewport: [f64; 2],
    /// What the overlay draws over (the preview's surround), 0..1.
    pub background: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OverlayOp {
    Draw,
    /// A pen (mouse) event at canonical (x, y) and at viewport pixel (vx, vy, origin bottom left).
    Pen {
        phase: PenPhase,
        x: f64,
        y: f64,
        vx: f64,
        vy: f64,
        pressure: f64,
    },
    /// A key went down (or repeats) or up: its OFX key symbol and the text it types.
    Key {
        down: bool,
        repeat: bool,
        sym: i32,
        text: String,
    },
    /// The preview gained or lost the keyboard.
    Focus(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PenPhase {
    Down,
    Motion,
    Up,
}

/// 10.24: one call of the OFX 1.5 draw suite, as the host recorded it (coordinates canonical).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DrawCmd {
    /// setColour (straight RGBA 0..1).
    Colour([f32; 4]),
    /// setLineWidth, in screen pixels.
    Width(f32),
    /// setLineStipple (`kOfxDrawLineStipplePattern*`).
    Stipple(u8),
    /// draw: `kind` is the `OfxDrawPrimitive` (lines, line strip, line loop, rectangle, polygon, ellipse).
    Shape { kind: u8, pts: Vec<[f64; 2]> },
    /// drawText at `at` with its `OfxDrawTextAlignment` flags.
    Text { text: String, at: [f64; 2], align: i32 },
}

/// 10.24: what an overlay did with one request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    /// What it drew (empty after a pen or key event: a draw follows).
    #[serde(default)]
    pub cmds: Vec<DrawCmd>,
    /// It fetched the OFX 1.5 draw suite. False: it draws with OpenGL alone, which Milan Pro cannot show.
    #[serde(default)]
    pub draw_suite: bool,
    /// It took the pen or key event (kOfxStatOK).
    #[serde(default)]
    pub trapped: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Render {
    pub index: u32,
    /// The instance this frame belongs to (Milan's FX id): it keeps its own parameter state in the host.
    pub instance: String,
    /// Plug-in time (frames).
    pub time: f64,
    pub w: u32,
    pub h: u32,
    pub depth: Depth,
    /// Pictures before the output: 0 for a generator, 1 for a filter (Source), 2 for a transition (SourceFrom,
    /// SourceTo), one after the other from the start of the shared memory.
    pub inputs: u32,
    /// Milan already holds this instance's values (a saved, copied or edited FX): they replace whatever the plug-in
    /// sets up in its create instance action. False for a new FX: the plug-in's own starting values (saved defaults,
    /// a random seed) stand and are all reported back (`Outcome::initial`).
    pub restored: bool,
    /// Picture pixels per project pixel (Draft and Preview quality render smaller).
    pub scale: f64,
    pub par: f64,
    pub fps: f64,
    /// The shared memory (`Local\...` name) and its size; the inputs start at 0, the output at `out`.
    pub shm: String,
    pub shm_size: u64,
    pub out: u64,
    pub params: Vec<(String, PVal)>,
    /// A4: an AE-format instance's saved data (base64 by key: "seq" its flattened sequence data), sent when the host
    /// does not have the instance yet.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub blob: BTreeMap<String, String>,
    /// Parameters keyed over time: their values at another time are asked of Milan (`Reply::NeedValues`); the others
    /// are the same at every time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub animated: Vec<String>,
    /// The input clip's frame range (plug-in frames), when Milan knows it (an event FX: the event).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[f64; 2]>,
    /// Milan answers `Reply::NeedFrame` (an OFX plug-in that asks for its input at other times gets it).
    #[serde(default)]
    pub temporal: bool,
    /// OFX 1.5: the colourspace of the pictures (`colour`, a native config name; "" is 8-bit video).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub colourspace: String,
}

/// The pixel depth of the pictures in shared memory (RGBA, premultiplied).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Depth {
    #[default]
    Byte,
    Short,
    Half,
    Float,
}

impl Depth {
    /// Bytes per pixel.
    pub fn bpp(self) -> usize {
        match self {
            Depth::Byte => 4,
            Depth::Short | Depth::Half => 8,
            Depth::Float => 16,
        }
    }

    /// The OFX name ("OfxBitDepthByte").
    pub fn ofx(self) -> &'static str {
        match self {
            Depth::Byte => "OfxBitDepthByte",
            Depth::Short => "OfxBitDepthShort",
            Depth::Half => "OfxBitDepthHalf",
            Depth::Float => "OfxBitDepthFloat",
        }
    }

    /// The depth Milan uses with a plug-in that takes `depths`: float, else 8-bit (Milan's own), else 16-bit.
    pub fn pick(depths: &[String]) -> Option<Depth> {
        [Depth::Float, Depth::Byte, Depth::Short, Depth::Half].into_iter().find(|d| depths.iter().any(|x| x == d.ofx()))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PVal {
    N(Vec<f64>),
    S(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    /// The binary's plug-in count.
    Loaded(u32),
    Described(Box<PluginDesc>),
    /// A frame was rendered, or a button's action ran.
    Rendered(Outcome),
    Error(String),
    /// R34a/R35: the audio effects of the loaded module.
    AScanned(Vec<AudioDesc>),
    /// A5: in the middle of a render, an AE-format effect checked out layer parameter `layer` at `offset` frames from
    /// the frame being rendered: Milan writes that frame after the output in shared memory and answers `Req::Frame`;
    /// the render's own reply follows. An OFX plug-in's input clip at another time asks the same (`layer` 0).
    NeedFrame {
        layer: i32,
        offset: f64,
    },
    /// In the middle of a render, an OFX plug-in read an animated parameter at another time (plug-in frames): Milan
    /// answers `Req::Values`.
    NeedValues {
        time: f64,
    },
    /// An audio instance did something (opened, processed, loaded a state, its editor changed).
    AOut(AOut),
    AStateIs(AState),
}

// ---------------------------------------------------------------- audio plug-ins (R34a, R34b, R35)

/// One audio effect of a VST3 or CLAP module, as scanned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioDesc {
    /// "vst3" or "clap".
    pub format: String,
    /// VST3: the class id, 32 hex digits (as `.vstpreset` and `moduleinfo.json` spell it); CLAP: the plug-in id.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub version: String,
    /// VST3 sub categories ("Fx|Dynamics"); CLAP features ("audio-effect|compressor").
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub sdk: String,
    #[serde(default)]
    pub params: Vec<AParam>,
    #[serde(default)]
    pub has_editor: bool,
    /// Its latency (samples at 48 kHz) and tail when first set up.
    #[serde(default)]
    pub latency: u32,
    #[serde(default)]
    pub tail: u32,
    /// Why it cannot run (not stereo, no audio buses, failed to set up); "" when it can.
    #[serde(default)]
    pub error: String,
    /// Buses: the node widths (1 mono, 2 stereo, 6 5.1, 8 7.1) its main bus runs in (`aplug::layout`); empty from
    /// a scan before it (stereo).
    #[serde(default)]
    pub layouts: Vec<u32>,
    /// Side-chain: the channels of its first auxiliary audio input (a VST3 `kAux` input bus, a CLAP input port that is
    /// not main), which Milan feeds from a track or bus; 0 without one (or from a scan before it).
    #[serde(default)]
    pub sidechain: u32,
}

/// One parameter of an audio effect. VST3 values are normalized 0..=1 (as the API has them); CLAP values are plain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AParam {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub units: String,
    /// 0: continuous; n: n + 1 discrete steps (VST3 stepCount; a stepped CLAP range).
    #[serde(default)]
    pub steps: i32,
    #[serde(default)]
    pub min: f64,
    #[serde(default)]
    pub max: f64,
    #[serde(default)]
    pub default: f64,
    #[serde(default)]
    pub automatable: bool,
    #[serde(default)]
    pub hidden: bool,
    /// The plug-in's own bypass switch (Milan has its own; this one is not shown).
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub readonly: bool,
    /// The names of the steps (a list parameter, a program change parameter's programs), when the plug-in gives them.
    #[serde(default)]
    pub options: Vec<String>,
    /// VST3 kIsProgramChange: selects a program of the plug-in's program list.
    #[serde(default)]
    pub program: bool,
}

/// An instance of an audio effect in the host: what is needed to make it (or make it again after the host died).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AInstance {
    /// The effect (`AudioDesc::id`).
    pub id: String,
    /// Milan's FX id.
    pub instance: String,
    pub rate: f64,
    /// The largest block that will be processed.
    pub block: u32,
    /// A saved state to load when the instance is made (the project's).
    #[serde(default)]
    pub state: Option<AState>,
    /// Parameter values (by id) to set: all of them when the instance is made, the changed ones afterwards.
    #[serde(default)]
    pub params: Vec<(u32, f64)>,
    /// Start afresh (silent delay lines): the chain was idle.
    #[serde(default)]
    pub reset: bool,
    /// Buses: the channels of the node it runs on (1, 2, 6, 8; `aplug::layout`): blocks hold that many interleaved
    /// channels. 0: as the instance is (stereo when it is made).
    #[serde(default)]
    pub channels: u32,
    /// Side-chain: its auxiliary input is fed (VST3: the bus is activated); `AProcess` blocks carry the side-chain
    /// (interleaved stereo) after the output.
    #[serde(default)]
    pub side: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AProcess {
    pub inst: AInstance,
    pub frames: u32,
    /// Timeline time of the first frame (seconds) and whether the transport runs.
    pub time: f64,
    pub playing: bool,
    pub shm: String,
    pub shm_size: u64,
    /// Ramps: parameter values within the block as (parameter id, frame, value), in frame order: sample-accurate
    /// automation (VST3 queue points, CLAP events at their frames).
    #[serde(default)]
    pub ramps: Vec<(u32, u32, f64)>,
}

/// A plug-in's state: its processor's (component) and its controller's bytes, base64.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AState {
    pub component: String,
    #[serde(default)]
    pub controller: String,
}

/// What an audio instance reports with a reply.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AOut {
    pub latency: u32,
    #[serde(default)]
    pub tail: u32,
    /// Parameters the plug-in changed itself (its editor, a program change), by id.
    #[serde(default)]
    pub edits: Vec<(u32, f64)>,
    /// Begin (true) and end (false) of a control gesture in the editor, by parameter id: Touch automation.
    #[serde(default)]
    pub gestures: Vec<(u32, bool)>,
    /// Every parameter's value, after a state was loaded or the instance was made.
    #[serde(default)]
    pub values: Option<Vec<(u32, f64)>>,
    #[serde(default)]
    pub editor: Option<EditorState>,
    #[serde(default)]
    pub messages: Vec<String>,
    /// Buses: how it runs: (the node's channels, its main bus's channels, instances); zeros from an older host.
    #[serde(default)]
    pub run: (u32, u32, u32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EditorOp {
    /// Open the editor in a top-level window at (x, y); `offscreen`: never shown on a monitor nor activated (tests).
    Open {
        x: i32,
        y: i32,
        offscreen: bool,
        title: String,
    },
    Close,
    /// Nothing: the reply says how it is (and brings the edits made in it).
    Poll,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorState {
    pub open: bool,
    pub w: u32,
    pub h: u32,
    pub hwnd: u64,
    /// 10.24: the content scale the plug-in was given, in percent (the window's DPI / 96; 0 from an older host).
    #[serde(default)]
    pub scale: u32,
}

pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn unb64(s: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s.trim()).unwrap_or_default()
}

/// What the plug-in did besides the picture.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// Values the plug-in set itself (paramSetValue), as stored in the host afterwards.
    #[serde(default)]
    pub edits: Vec<(String, PVal)>,
    /// `edits` are a new instance's starting values (every parameter): they fill in what Milan does not hold yet.
    #[serde(default)]
    pub initial: bool,
    /// Every parameter's hidden / enabled / label / choice options, when they changed since the last reply.
    #[serde(default)]
    pub state: Option<Vec<ParamState>>,
    /// The plug-in's messages during this request, as it worded them ("Error: [id] text").
    #[serde(default)]
    pub messages: Vec<String>,
    /// A4: an AE-format instance's flattened data (`Req::AexFlatten`), by key.
    #[serde(default)]
    pub blob: Option<BTreeMap<String, String>>,
    /// The input frames asked of Milan for this render, in plug-in frames, in the order asked (other times only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fetched: Vec<f64>,
    /// 10.24: what the overlay drew or did (`Req::Overlay`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<Drawing>,
}

/// What a plug-in can change about a parameter at run time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParamState {
    pub name: String,
    pub secret: bool,
    pub enabled: bool,
    pub label: String,
    #[serde(default)]
    pub options: Vec<String>,
}

/// One plug-in as its describe actions set it up.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginDesc {
    pub index: u32,
    pub id: String,
    pub major: u32,
    pub minor: u32,
    pub label: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub contexts: Vec<String>,
    #[serde(default)]
    pub depths: Vec<String>,
    /// The context Milan uses: Filter, else General, Transition or Generator ("" when it supports none of them).
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub params: Vec<ParamDesc>,
    /// A1-A5: an AE-format effect (`aex:` id): what its PiPL and its setup in the host said. None for OFX.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aex: Option<AexInfo>,
    /// It said it reads its input at other times (kOfxImageEffectPropTemporalClipAccess): its frames carry their
    /// neighbours' plans.
    #[serde(default)]
    pub temporal: bool,
    /// 10.24: its overlay interact: 0 none, 1 OverlayInteractV1 (OpenGL, or the draw suite if it fetches it), 2
    /// OverlayInteractV2 (the draw suite).
    #[serde(default)]
    pub overlay: u8,
    /// OFX 1.5: the colour management style it declared (`kOfxImageEffectPropColourManagementStyle`; "" none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub colour: String,
}

/// What is known about an AE-format effect (`docs/AE_PREMIERE_PLUGINS.md` §4.1, §4.7).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AexInfo {
    /// The stable id (`AE_Effect_Match_Name`).
    pub match_name: String,
    /// The exported entry point the PiPL names.
    pub entry: String,
    /// Which effect PiPL of the file (0-based, in resource order).
    pub pipl: u32,
    /// The API version it was built for, and its own packed version.
    pub spec: (u16, u16),
    pub version: u32,
    /// Its flags: from the PiPL, then as its global setup set them.
    pub out_flags: u32,
    pub out_flags2: u32,
    /// Why Milan does not load it ("" when it may): Adobe's own effects.
    pub blocked: String,
    /// Why it cannot run (audio, no entry point, its setup failed...): "" when it can.
    pub unsupported: String,
    /// Went through global and parameter setup in a plug-in host (A2); false: known from its PiPL only.
    pub described: bool,
    /// The capability line: what it uses that Milan gives only in part.
    pub caps: Vec<String>,
    /// Suites it asked for that Milan does not serve ("name v1"), and utility callbacks it called that Milan does not
    /// serve: the single most useful compatibility datum (plan §4.7).
    pub refused: Vec<String>,
    /// Its own message from setup, verbatim.
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamDesc {
    pub name: String,
    pub label: String,
    /// The OFX type without its prefix: "Double", "Integer", "Boolean", "Choice", "RGB", "RGBA", "Double2D", "Double3D",
    /// "Integer2D", "Integer3D", "String", "Custom", "Group", "Page", "PushButton".
    pub kind: String,
    #[serde(default)]
    pub default: Vec<f64>,
    #[serde(default)]
    pub text: String,
    /// The display range (kOfxParamPropDisplayMin/Max, else Min/Max): the slider's.
    #[serde(default)]
    pub min: f64,
    #[serde(default)]
    pub max: f64,
    /// The hard range (kOfxParamPropMin/Max): values are kept within it, never within the display range.
    #[serde(default = "lowest")]
    pub vmin: f64,
    #[serde(default = "highest")]
    pub vmax: f64,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub multiline: bool,
    #[serde(default)]
    pub hint: String,
    /// kOfxParamPropEnabled as described (greyed when false).
    #[serde(default = "yes")]
    pub enabled: bool,
    /// A group that starts open.
    #[serde(default = "yes")]
    pub open: bool,
    /// A page's children, in its order.
    #[serde(default)]
    pub children: Vec<String>,
    /// kOfxParamPropAnimates as described (a parametric parameter's curves are keyed as a whole when true).
    #[serde(default = "yes")]
    pub animates: bool,
    /// Its own interact (`kOfxParamPropInteractV1`) and the size it asks for; None: Milan's standard control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interact: Option<InteractSize>,
    /// A parametric (curve) parameter's curves; its default curves are in `text` (`curves_text`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parametric: Option<Parametric>,
}

/// The size a parameter's own interact asks for (kOfxParamPropInteractSize, ...SizeAspect, ...MinimumSize,
/// ...PreferedSize), in pixels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InteractSize {
    pub size: [f64; 2],
    pub aspect: f64,
    pub min: [f64; 2],
    pub preferred: [f64; 2],
}

/// What a parametric parameter (`kOfxParamTypeParametric`) said of its curves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parametric {
    /// kOfxParamPropParametricDimension: how many curves.
    pub dim: u32,
    /// kOfxParamPropParametricRange: the curves' x range.
    pub range: [f64; 2],
    /// kOfxParamPropParametricUIColour: RGB 0..1 per curve (may be empty).
    pub colours: Vec<f64>,
    /// kOfxParamPropDimensionLabel: a name per curve (may be empty).
    pub labels: Vec<String>,
    /// It draws behind its curves (kOfxParamPropParametricInteractBackground): `Req::ParamInteract` in curve units.
    pub background: bool,
}

impl Default for Parametric {
    fn default() -> Self {
        Self { dim: 1, range: [0.0, 1.0], colours: Vec::new(), labels: Vec::new(), background: false }
    }
}

/// A parametric parameter's curves: per curve its control points (x, y), sorted by x.
pub type Curves = Vec<Vec<[f64; 2]>>;

/// `c` as text, the way both sides store and send it: curves split by `|`, points by `;`, "x:y" each (32-bit floats,
/// so a value reads back exactly).
pub fn curves_text(c: &[Vec<[f64; 2]>]) -> String {
    c.iter().map(|pts| pts.iter().map(|p| format!("{}:{}", p[0] as f32, p[1] as f32)).collect::<Vec<_>>().join(";")).collect::<Vec<_>>().join("|")
}

/// `curves_text` read back as `dim` curves (missing ones empty, extra ones dropped); bad points are skipped, points
/// sorted by x, one per x.
pub fn parse_curves(s: &str, dim: usize) -> Curves {
    let mut out: Curves = s
        .split('|')
        .take(dim)
        .map(|c| {
            let mut pts: Vec<[f64; 2]> = c
                .split(';')
                .filter_map(|p| {
                    let (x, y) = p.split_once(':')?;
                    let (x, y) = (x.trim().parse::<f32>().ok()? as f64, y.trim().parse::<f32>().ok()? as f64);
                    (x.is_finite() && y.is_finite()).then_some([x, y])
                })
                .collect();
            sort_points(&mut pts);
            pts
        })
        .collect();
    out.resize(dim, Vec::new());
    out
}

/// Sorted by x, one point per x (the last given wins).
pub fn sort_points(pts: &mut Vec<[f64; 2]>) {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut i = pts.len();
    while i > 1 {
        i -= 1;
        if pts[i][0] == pts[i - 1][0] {
            pts.remove(i - 1);
        }
    }
}

/// A curve's value at `x`: a monotone cubic (Fritsch-Carlson) through its points, flat outside them; 0 without
/// points. The plug-in host answers `parametricParamGetValue` with it and the FX window draws it, so both agree.
pub fn curve_value(pts: &[[f64; 2]], x: f64) -> f64 {
    let n = pts.len();
    match n {
        0 => return 0.0,
        1 => return pts[0][1],
        _ => {}
    }
    // (A NaN x reads as before the first point.)
    if x <= pts[0][0] || x.is_nan() {
        return pts[0][1];
    }
    if x >= pts[n - 1][0] {
        return pts[n - 1][1];
    }
    let d: Vec<f64> = pts.windows(2).map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0]).max(1e-12)).collect();
    let mut m: Vec<f64> = (0..n)
        .map(|i| {
            if i == 0 {
                d[0]
            } else if i == n - 1 {
                d[n - 2]
            } else if d[i - 1] * d[i] <= 0.0 {
                0.0
            } else {
                (d[i - 1] + d[i]) / 2.0
            }
        })
        .collect();
    for i in 0..n - 1 {
        if d[i] == 0.0 {
            (m[i], m[i + 1]) = (0.0, 0.0);
        } else {
            let (a, b) = (m[i] / d[i], m[i + 1] / d[i]);
            let s = a * a + b * b;
            if s > 9.0 {
                let t = 3.0 / s.sqrt();
                (m[i], m[i + 1]) = (t * a * d[i], t * b * d[i]);
            }
        }
    }
    let i = pts.partition_point(|p| p[0] <= x) - 1;
    let ([x0, y0], [x1, y1]) = (pts[i], pts[i + 1]);
    let h = x1 - x0;
    let t = (x - x0) / h;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * y0 + (t3 - 2.0 * t2 + t) * h * m[i] + (-2.0 * t3 + 3.0 * t2) * y1 + (t3 - t2) * h * m[i + 1]
}

fn yes() -> bool {
    true
}

fn lowest() -> f64 {
    -f64::MAX
}

fn highest() -> f64 {
    f64::MAX
}

impl Default for ParamDesc {
    fn default() -> Self {
        serde_json::from_str(r#"{"name":"","label":"","kind":""}"#).expect("the defaults")
    }
}

pub fn write_msg<T: Serialize>(w: &mut impl Write, m: &T) -> io::Result<()> {
    let b = serde_json::to_vec(m)?;
    let mut out = (b.len() as u32).to_le_bytes().to_vec();
    out.extend(b);
    w.write_all(&out)?;
    w.flush()
}

pub fn read_msg<T: for<'de> Deserialize<'de>>(r: &mut impl Read) -> io::Result<T> {
    let mut n = [0u8; 4];
    r.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n);
    if n > MAX_MSG {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
    }
    let mut b = vec![0; n as usize];
    r.read_exact(&mut b)?;
    Ok(serde_json::from_slice(&b)?)
}
