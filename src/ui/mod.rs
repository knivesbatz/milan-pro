//! All panels. Colours, sizes and fonts come from `theme::get()` (never hard-coded).
pub mod automation;
mod choosers;
pub mod chrome;
mod color_grading;
// R59: View › Window › Dashboard, Device Explorer and Text to Speech.
mod dashboard;
mod device_explorer;
pub mod dialogs;
pub mod dock;
mod edit_details;
mod explorer;
pub mod fonts;
mod fx_window;
#[allow(dead_code)] // the icon toolkit; not every icon is placed yet
pub mod icons;
pub mod ja;
mod keyframes;
pub mod keymap;
pub mod loudness;
mod master_bus;
mod media_panel;
pub mod menus;
mod mixer;
pub mod monitors;
pub mod numpad;
// R59: Motion Tracking.
mod motion_tracking;
pub mod ofx_overlay;
mod overlays;
pub mod palette;
mod pancrop;
mod plugin_manager;
mod preview;
mod project_notes;
mod properties;
pub mod render_queue;
mod scopes;
pub mod splash;
pub(crate) mod status;
mod surround;
mod text_to_speech;
#[allow(dead_code)] // full token set from the spec; later stages use the rest
pub mod theme;
mod timeline;
mod toolbar;
mod trackmotion;
mod transport;
mod trimmer;
pub mod widgets;
mod workspace;

use std::path::PathBuf;
use crate::project::Clip;

pub use choosers::{Chooser, draw_chooser, draw_chooser_toolbar};
pub use edit_details::{ColumnPrefs, ColumnPreset, EditDetails, ViewColumns, edit_details, edit_details_toolbar};
pub use project_notes::project_notes;
pub use color_grading::{ColorGrading, color_grading_toolbar, draw_color_grading};
pub use dashboard::{DashInfo, PlayFigures, dashboard};
pub use device_explorer::{DeviceAction, DeviceView, device_explorer, device_explorer_toolbar};
pub use fx_window::{FxWindow, set_num as set_fx_num};
pub use keyframes::set_at as set_key_at;
pub use explorer::{Explorer, draw_explorer, draw_explorer_toolbar, is_media};
pub use loudness::{LoudPrefs, Loudness, loudness_meters};
pub use master_bus::{MasterView, master_bus, master_bus_toolbar};
pub use mixer::{ConsolePrefs, ConsoleView, feed_levels, mixer_toolbar, mixing_console, show_level, show_levels, MASTER as MASTER_LEVEL};
pub use media_panel::{MediaView, draw_media_browser, draw_media_toolbar};
pub use overlays::{OverlaysView, draw_overlays, draw_overlays_toolbar, overlay_dialogs, place_in_layout};
pub use menus::{MenuAction, add_marker, draw_menu_bar, pick_media};
pub use motion_tracking::MotionTrackWin;
pub use pancrop::PanCropWin;
pub use plugin_manager::{PluginManager, plugin_manager, plugin_manager_toolbar};
pub use preview::{MediaShown, PreviewView, draw_external, draw_preview, draw_preview_toolbar};
pub use properties::draw_properties;
// R59: External Control's faders follow the mixer's fader law.
pub(crate) use timeline::{fader_gain, fader_pos};
pub use scopes::{ScopePrefs, ScopeView, Scopes, draw_scopes, scopes_toolbar};
pub use status::draw_status_bar;
#[cfg(test)]
pub(crate) use timeline::short_tc;
pub use timeline::{
    BASE_PPS, MIN_TRACK_H, draw_timeline, frame_per_thumb_zoom, grid_line, rename_event, request_context_menu, set_header_buttons, take_command_edit,
    take_crumb,
};
pub use toolbar::{Bar, draw_main_toolbar};
pub use trackmotion::TrackMotionWin;
pub use surround::{SurroundWin, key_pan};
pub use text_to_speech::{TtsAction, TtsView, text_to_speech};
pub use transport::{Cmd, Playback, TransportState, add_region, draw_rate, draw_transport, run as run_cmd};
pub use trimmer::{EditSide, Trimmer, draw_trimmer, draw_trimmer_toolbar};

/// Requests from dock windows that the app carries out after the dock has been drawn.
pub enum WinAction {
    OpenTrimmer(PathBuf),
    Show(dock::Panel),
    /// Import files (skipping ones already in the project).
    Import(Vec<PathBuf>),
    /// Project Media › Create Video Proxy for these media.
    CreateProxy(Vec<crate::project::MediaItem>),
    /// R6b: Project Media › Edit Source Project: open this nested timeline (Open Parent Timeline returns).
    OpenNested(PathBuf),
    /// R45b: Project Media › File Format Properties of this media (id).
    FileProps(String),
    /// R45b: Project Media › Find Missing Media.
    MissingMedia,
    /// 14.14: Project Media › Detect Scenes... and VEGAS 23's Detect Scenes and Add to Timeline / Create Subclips, for
    /// these media (ids).
    DetectScenes(Vec<String>, crate::engine::analysis::Follow),
    /// 14.14: Project Media › Measure Loudness: measure these media (ids) again.
    MeasureLoudness(Vec<String>),
    /// R57: Project Media's Start Preview (or an Auto Preview click): play this media (pool index) on the preview bus;
    /// the Explorer's: this file.
    Preview(usize),
    PreviewFile(PathBuf),
    /// R57: Open in Trimmer as this item of the file (a subclip as itself); Open Parent Media in Trimmer of media (id).
    OpenTrimmerItem(PathBuf, String),
    OpenParent(String),
    /// R57: Project Media › Refresh and Tempo Detection of these media (ids).
    Refresh(Vec<String>),
    DetectTempo(Vec<String>),
    /// R59: Project Media › Add as CD Track (media id).
    AddAsCdTrack(String),
}

/// A Pan/Crop (event id), Track Motion (track id) or FX window asked for by a timeline button, a drop or a menu; the
/// app opens it.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolWin {
    PanCrop(String),
    TrackMotion(String),
    /// A compositing parent's Parent Motion.
    ParentMotion(String),
    Fx(crate::edit::FxTarget),
    /// R10b: an audio track's Surround Panner.
    Surround(String),
}

/// A plug-in tile dragged from a chooser: a ready instance of its preset (a transition's values as keys at 0).
#[derive(Clone)]
pub struct PluginDrag {
    pub kind: crate::engine::plugins::PluginKind,
    pub name: String,
    pub fx: crate::project::Fx,
    /// An FX Package: the FX after `fx` in its chain (empty for a single plug-in).
    pub package: Vec<crate::project::Fx>,
}

impl PluginDrag {
    /// `fx` and the rest of its package, in order.
    pub fn chain(&self) -> Vec<crate::project::Fx> {
        std::iter::once(self.fx.clone()).chain(self.package.iter().cloned()).collect()
    }

    /// Add the plug-in (a package: each of its FX) to `t`'s chain; false when the target takes none.
    pub fn add_to(&self, p: &mut crate::project::Project, t: &crate::edit::FxTarget) -> bool {
        let ok = crate::edit::add_fx(p, t, self.fx.clone());
        if ok {
            for f in &self.package {
                crate::edit::add_fx(p, t, f.clone());
            }
        }
        ok
    }
}

/// A plug-in tile released over `resp` this frame. Other drags' payloads are left alone.
pub fn plugin_dropped(resp: &eframe::egui::Response) -> Option<std::sync::Arc<PluginDrag>> {
    eframe::egui::DragAndDrop::has_payload_of_type::<PluginDrag>(&resp.ctx).then(|| resp.dnd_release_payload::<PluginDrag>()).flatten()
}

fn hint_id() -> eframe::egui::Id {
    // Not toolbar's "milan_status_hint": the status bar takes that one as a hover hint before the app reads this.
    eframe::egui::Id::new("milan_status_message")
}

/// A status-bar message from a window without its own (a refused plug-in drop); the app shows it.
pub fn hint(ctx: &eframe::egui::Context, msg: impl Into<String>) {
    ctx.data_mut(|d| d.insert_temp(hint_id(), msg.into()));
}

pub fn take_hint(ctx: &eframe::egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp::<String>(hint_id()))
}

fn keys_id() -> eframe::egui::Id {
    eframe::egui::Id::new("milan_plain_key_areas")
}

/// An area of a dock window that reads plain keys itself (Trimmer I/O/A, Project Media Delete): while the pointer
/// is over it the keymap leaves those keys alone. Claimed while drawing, read by the next frame's keymap.
pub fn claim_plain_keys(ctx: &eframe::egui::Context, rect: eframe::egui::Rect) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<eframe::egui::Rect>>(keys_id()).push(rect));
}

/// The pointer is over an area claimed last frame (the claims are cleared for this frame's).
pub fn over_plain_key_area(ctx: &eframe::egui::Context) -> bool {
    let areas = ctx.data_mut(|d| d.remove_temp::<Vec<eframe::egui::Rect>>(keys_id())).unwrap_or_default();
    ctx.pointer_hover_pos().is_some_and(|p| areas.iter().any(|r| r.contains(p)))
}

fn tool_id() -> eframe::egui::Id {
    eframe::egui::Id::new("milan_open_tool")
}

pub fn open_tool(ctx: &eframe::egui::Context, w: ToolWin) {
    ctx.data_mut(|d| d.insert_temp(tool_id(), Some(w)));
}

pub fn take_tool(ctx: &eframe::egui::Context) -> Option<ToolWin> {
    ctx.data_mut(|d| d.remove_temp::<Option<ToolWin>>(tool_id())).flatten()
}

/// The tool windows' layers: plain keys over them (Delete) are theirs, as over a dock window.
pub fn over_tool_window(ctx: &eframe::egui::Context) -> bool {
    let layer = ctx.pointer_hover_pos().and_then(|p| ctx.layer_id_at(p));
    [pancrop::ID, trackmotion::ID, fx_window::ID, surround::ID].iter().any(|id| layer == Some(dialogs::tool_layer(id)))
}

/// Drag-and-drop payload for media headed to the timeline.
#[derive(Clone)]
pub enum MediaDrag {
    /// Media pool indices (added across time, in this order), optionally with a source range (the Trimmer's in/out).
    Pool(Vec<usize>, Option<(f64, f64)>),
    /// A file from the Explorer, imported on drop.
    File(PathBuf),
}

/// Files headed for the timeline from Windows or the Explorer window. The app fills it before the timeline is drawn
/// and finishes a drop the timeline reports in `dropped_at`.
#[derive(Default)]
pub struct FileDrag {
    /// Files being dragged over the window (or just dropped from Windows).
    pub files: Vec<PathBuf>,
    /// Their media once every probe is done (unreadable files left out).
    pub items: Option<Vec<crate::project::MediaItem>>,
    /// Pointer during a drag from Windows, which egui does not track. Some only for those drags.
    pub os_pos: Option<eframe::egui::Pos2>,
    /// The files from Windows were dropped this frame; the timeline clears it when the drop is its own.
    pub os_dropped: bool,
    /// Preferences › Editing: new still image length.
    pub still_len: f64,
    /// Set by the timeline: (files, target track id or None for new tracks, time, how the drop menu adds them).
    pub dropped_at: Option<(Vec<PathBuf>, Option<String>, f64, crate::edit::DropMode)>,
}

pub use crate::project::ClipRef;

/// Event and track selection by id, in click order; the last of each is the focus.
#[derive(Clone, Default)]
pub struct Selection {
    pub clips: Vec<String>,
    pub tracks: Vec<String>,
    /// The track list had the last click: Delete removes the selected tracks when no event is selected.
    pub list_focus: bool,
    /// Selected envelope points; Delete removes them before any event.
    pub env: Option<EnvSel>,
    /// Edge-trimming mode: the event edge the nudge keys trim, marked with a red bracket.
    pub edge: Option<EdgeSel>,
}

/// An event edge selected with [ or ] (edge-trimming mode); `expanded` is Expanded Edit Mode, where the Trimmer shows
/// the edit point's outgoing and incoming frames.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeSel {
    pub clip: String,
    pub end: bool,
    pub expanded: bool,
}

/// Selected points of one track envelope: the track's id, the envelope kind and the point indices.
#[derive(Clone, Debug, PartialEq)]
pub struct EnvSel {
    pub track: String,
    pub kind: crate::project::EnvKind,
    pub keys: Vec<usize>,
}

/// An envelope point (or segment) drag: one undo step on release.
pub struct EnvDrag {
    pub track: String,
    pub kind: crate::project::EnvKind,
    /// The points it moves, and the one under the pointer (it snaps).
    pub keys: Vec<usize>,
    pub grab: usize,
    /// A segment moves only up and down.
    pub segment: bool,
    /// The envelope at the press, and the press point's time and y.
    pub orig: crate::project::Envelope,
    pub press_t: f64,
    pub press_y: f32,
    /// Project before the drag; pushed to history on release if anything changed.
    pub before: crate::project::Project,
    pub changed: bool,
}

/// Edit › Editing Tool (not saved). Slip, Slide and Stretch make event drags slip, slide or stretch without modifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditTool {
    #[default]
    Normal,
    Envelope,
    Selection,
    Slip,
    Slide,
    Stretch,
    /// R58: Edit › Editing Tool › Shuffle: dragging an event swaps it with the events it passes (`edit::shuffle`).
    Shuffle,
    /// R58: Split Trim: a click splits the event there; a drag from there trims the dragged side back (`edit::split_trim`).
    SplitTrim,
    /// R58: Zoom: a drag zooms to the band's time span (and scrolls its first track to the top); a click zooms in.
    Zoom,
}

impl EditTool {
    /// Next Tool (D) / Previous Tool (Shift+D): Normal → Envelope → Selection → Zoom → Normal, as VEGAS's tool radios
    /// (Slip, Slide, Stretch, Shuffle and Split Trim count as Normal).
    pub fn cycle(self, forward: bool) -> Self {
        const RING: [EditTool; 4] = [EditTool::Normal, EditTool::Envelope, EditTool::Selection, EditTool::Zoom];
        let k = RING.iter().position(|t| *t == self).unwrap_or(0);
        RING[if forward { (k + 1) % 4 } else { (k + 3) % 4 }]
    }

    /// A Normal-tool variant: its drags edit events, and an empty lane rubber-bands.
    pub fn normal(self) -> bool {
        !matches!(self, EditTool::Envelope | EditTool::Selection | EditTool::Zoom)
    }
}

/// Editing options the timeline follows (from the app's preferences and toggles).
#[derive(Clone, Copy, Default)]
pub struct EditOpts {
    pub snapping: bool,
    /// Options › Snap to Grid, Snap to All Events and Grid Spacing (the grid is drawn whether or not it snaps).
    pub snap_grid: bool,
    pub snap_all: bool,
    pub grid: crate::project::GridSpacing,
    pub quantize: bool,
    pub auto_crossfade: bool,
    /// Some(mode) while Auto Ripple is on.
    pub ripple: Option<crate::edit::RippleMode>,
    /// A click selects (and a drag moves) the event's whole group unless this is on.
    pub ignore_grouping: bool,
    pub tool: EditTool,
    /// View › Show Envelopes and Options › Lock Envelopes to Events.
    pub show_envelopes: bool,
    pub lock_envelopes: bool,
    /// View › Audio / Video Envelopes rows turned off (`settings::EnvView::bit`).
    pub hidden_envs: u16,
    /// Preferences › Editing: the crossfade a transition dropped on a cut makes (seconds).
    pub cut_overlap: f64,
    /// Waveform vertical zoom (Shift+Up / Shift+Down), 1 = full scale.
    pub wave_zoom: f32,
    /// View › Video Bus Track; R8b: View › Audio Bus Tracks.
    pub video_bus: bool,
    pub bus_tracks: bool,
    /// R18a: View › Event Media Markers › Show Markers and Show Marker Labels.
    pub media_markers: bool,
    pub marker_labels: bool,
    /// View › Event Length: each event's length on it.
    pub event_length: bool,
    /// R58: Options › Slip All Takes: a slip moves the inactive takes along.
    pub slip_all_takes: bool,
    /// R58: the time display's Text Color and Background Color (None: the look's).
    pub time_colors: [Option<[u8; 3]>; 2],
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DragMode {
    Move,
    TrimLeft,
    TrimRight,
    /// Dragging a top corner sets the fade length.
    FadeIn,
    FadeOut,
    /// The media moves under the event (Alt+drag inside, or the Slip tool).
    Slip,
    /// An edge trims and its frame moves with it (Alt+drag an edge, or the Slip tool).
    SlipTrimLeft,
    SlipTrimRight,
    /// The event moves over its media (Ctrl+Alt+drag inside, or the Slide tool).
    Slide,
    /// The edit point with the adjacent event moves (Ctrl+Alt+drag an edge, or the Slide tool).
    RollLeft,
    RollRight,
    /// An edge changes the playback rate (Ctrl+drag an edge, or the Time Stretch tool).
    StretchLeft,
    StretchRight,
    /// The top edge sets the event's gain (audio) or opacity (video).
    Level,
    /// R58: the Shuffle tool's drag inside an event: it changes places with the events it passes.
    Shuffle,
    /// R58: the Split Trim tool's drag: the event splits where it was pressed and the dragged side is trimmed back.
    SplitTrim,
}

impl DragMode {
    /// The drag a hit zone (`self`: Move, TrimLeft or TrimRight) makes with the tool and the held modifiers.
    pub fn with_tool(self, tool: EditTool, ctrl: bool, alt: bool) -> Self {
        use DragMode::*;
        let slip = tool == EditTool::Slip || (alt && !ctrl);
        let slide = tool == EditTool::Slide || (alt && ctrl);
        let stretch = tool == EditTool::Stretch || (ctrl && !alt);
        match self {
            Move if tool == EditTool::Shuffle && !ctrl && !alt => Shuffle,
            Move if tool == EditTool::SplitTrim && !ctrl && !alt => SplitTrim,
            Move if slip => Slip,
            Move if slide => Slide,
            TrimLeft if slip => SlipTrimLeft,
            TrimLeft if slide => RollLeft,
            TrimLeft if stretch => StretchLeft,
            TrimRight if slip => SlipTrimRight,
            TrimRight if slide => RollRight,
            TrimRight if stretch => StretchRight,
            m => m,
        }
    }

    /// The drag moves the event's right edge.
    pub fn right_edge(self) -> bool {
        matches!(self, DragMode::TrimRight | DragMode::SlipTrimRight | DragMode::RollRight | DragMode::StretchRight)
    }
}

pub struct DragState {
    /// The grabbed event.
    pub id: String,
    /// Events a Move drag moves (the selection); the grabbed one snaps and the rest follow.
    pub ids: Vec<String>,
    pub mode: DragMode,
    /// Pointer time minus the grabbed edge's time at drag start.
    pub grab_offset: f64,
    pub original: Clip,
    pub limit: Option<f64>,
    /// A trim's group mates with an edge on the trimmed one (`edit::edge_mates`): originals and media limits.
    pub others: Vec<(Clip, Option<f64>)>,
    /// The ripple this drag makes (or would make, for Post-Edit Ripple), as of the last frame.
    pub op: Vec<crate::edit::RippleOp>,
    /// The tracks (by id) the dragged events are on, and the earliest start among them, at drag start.
    pub tracks: Vec<String>,
    pub from: f64,
    pub snaps: crate::edit::Snaps,
    /// R58: where a Split Trim drag splits (the time pressed).
    pub at: f64,
    /// Project before the drag; pushed to history on release if anything changed.
    pub before: crate::project::Project,
    pub changed: bool,
}

/// Tests: an egui context driven with synthetic input, frame by frame, as a window would drive it (none is opened).
#[cfg(test)]
pub mod input {
    use eframe::egui::{Context, Event, PointerButton, Pos2, RawInput, Rect, vec2};

    pub struct Driver {
        pub ctx: Context,
        time: f64,
    }

    impl Driver {
        pub fn new() -> Self {
            Self { ctx: Context::default(), time: 0.0 }
        }

        /// Driving an existing context (the headless app's).
        pub fn with(ctx: Context) -> Self {
            Self { ctx, time: 0.0 }
        }

        /// A left-button drag from `from` to `to` in `steps` moves (a frame each), released at `to`.
        pub fn drag(&mut self, from: Pos2, to: Pos2, steps: usize, mut ui: impl FnMut(&Context)) {
            let button = |at, pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![Event::PointerMoved(from)], &mut ui);
            self.frame(vec![button(from, true)], &mut ui);
            for i in 1..=steps.max(1) {
                self.frame(vec![Event::PointerMoved(from + (to - from) * (i as f32 / steps.max(1) as f32))], &mut ui);
            }
            self.frame(vec![button(to, false)], &mut ui);
            self.frame(vec![], &mut ui);
        }

        /// One frame of a 1920x1080 screen, 20 ms after the last, with `events`, drawn by `ui`.
        pub fn frame(&mut self, events: Vec<Event>, mut ui: impl FnMut(&Context)) {
            self.time += 0.02;
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let _ = self.ctx.run(raw, |ctx| ui(ctx));
        }

        /// A left click at `at`: the pointer moves there, the button goes down in one frame and up in the next.
        pub fn click(&mut self, at: Pos2, mut ui: impl FnMut(&Context)) {
            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![Event::PointerMoved(at)], &mut ui);
            self.frame(vec![button(true)], &mut ui);
            self.frame(vec![button(false)], &mut ui);
        }

        /// Text typed into the focused widget, one frame per character.
        pub fn type_text(&mut self, text: &str, mut ui: impl FnMut(&Context)) {
            for c in text.chars() {
                self.frame(vec![Event::Text(c.to_string())], &mut ui);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EditTool::*;

    #[test]
    fn d_cycles_normal_envelope_selection_zoom() {
        assert_eq!(
            [Normal, Envelope, Selection, Zoom, Slip, Shuffle].map(|t| t.cycle(true)),
            [Envelope, Selection, Zoom, Normal, Envelope, Envelope]
        );
        assert_eq!([Normal, Envelope, Selection, Zoom].map(|t| t.cycle(false)), [Zoom, Normal, Envelope, Selection]);
        assert!(
            [Normal, Slip, Slide, Stretch, Shuffle, SplitTrim].iter().all(|t| t.normal()) && ![Envelope, Selection, Zoom].iter().any(|t| t.normal())
        );
    }

    #[test]
    fn drag_modes_follow_modifiers_and_tools() {
        use super::DragMode as D;
        let m = |hit: D, tool, ctrl, alt| hit.with_tool(tool, ctrl, alt);
        let zones = [D::Move, D::TrimLeft, D::TrimRight];
        assert_eq!(zones.map(|h| m(h, Normal, false, true)), [D::Slip, D::SlipTrimLeft, D::SlipTrimRight]);
        assert_eq!(zones.map(|h| m(h, Normal, true, true)), [D::Slide, D::RollLeft, D::RollRight]);
        assert_eq!(zones.map(|h| m(h, Normal, true, false)), [D::Move, D::StretchLeft, D::StretchRight]);
        assert_eq!([D::Move, D::TrimRight, D::FadeIn, D::Level].map(|h| m(h, Normal, false, false)), [D::Move, D::TrimRight, D::FadeIn, D::Level]);
        assert_eq!(
            [m(D::Move, Slip, false, false), m(D::TrimRight, Slide, false, false), m(D::TrimLeft, Stretch, false, false)],
            [D::Slip, D::RollRight, D::StretchLeft]
        );
        assert_eq!(m(D::Move, Stretch, false, false), D::Move);
        // R58: Shuffle and Split Trim drag inside an event; their edges trim, and Alt still slips.
        assert_eq!([D::Move, D::TrimLeft].map(|h| m(h, Shuffle, false, false)), [D::Shuffle, D::TrimLeft]);
        assert_eq!([D::Move, D::TrimRight].map(|h| m(h, SplitTrim, false, false)), [D::SplitTrim, D::TrimRight]);
        assert_eq!(m(D::Move, SplitTrim, false, true), D::Slip);
    }
}

/// R59: what the time display shows in place of the cursor time this frame (MIDI timecode in / out, MIDI clock out;
/// None: the cursor), set by the app before the timeline draws.
pub fn set_time_text(ctx: &eframe::egui::Context, text: Option<String>) {
    ctx.data_mut(|d| d.insert_temp(eframe::egui::Id::new("milan_time_text"), text));
}

pub fn time_text(ctx: &eframe::egui::Context) -> Option<String> {
    ctx.data(|d| d.get_temp::<Option<String>>(eframe::egui::Id::new("milan_time_text"))).flatten()
}
