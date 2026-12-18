//! Menu bar (VEGAS_UI_SPEC.md §5.1, §6.1–6.7): the full File…Help trees of VEGAS 23, with mnemonics (underlined while Alt is held or
//! after Alt+letter / F10 opened a menu), right-aligned shortcuts from the keymap, check and radio marks, submenus
//! and greyed-out items for what Milan Pro cannot do yet. Menus and context menus send `Command`s on a per-frame
//! bus that the app drains; they read enabled/checked state from the `CmdState` the app publishes each frame.
use std::sync::Arc;
use eframe::egui::{self, *};
use eframe::egui::menu::{BarState, MenuRoot};
use eframe::egui::text::{LayoutJob, TextFormat};
use crate::decode::Quality;
use crate::history::History;
use crate::project::*;
use crate::edit::{RippleMode, Switch};
use crate::engine::sync::By;
use crate::settings::EnvView;
use super::chrome;
use super::EditTool;
use super::dock::{LayoutRef, Panel};
use super::keymap::{self, Command, Command::*};
use super::theme;

/// Menu items handled by the app (dialogs, and actions that may discard unsaved changes). Kept for the
/// toolbars, which predate `Command`.
#[derive(Clone, Copy, PartialEq)]
pub enum MenuAction {
    Properties,
    New,
    Open,
    Exit,
    /// Replace the project with an imported VEGAS project (after the save prompt).
    ImportVegas,
    /// R6b: Open Parent Timeline: back to the project the nested timeline was opened from (after the save prompt).
    OpenParent,
    /// R43: a project opened as an unsaved copy (Recover Projects) replaces the one shown (after the save prompt).
    OpenCopy,
}

impl From<MenuAction> for Command {
    fn from(a: MenuAction) -> Self {
        match a {
            MenuAction::Properties => Properties,
            MenuAction::New => NewEmpty,
            MenuAction::Open | MenuAction::OpenCopy => Open,
            MenuAction::Exit => Exit,
            MenuAction::ImportVegas => ImportVegas,
            MenuAction::OpenParent => NestedParent,
        }
    }
}

/// What menus need to know to grey out and check items; published by the app every frame.
#[derive(Clone, Default)]
pub struct CmdState {
    pub can_undo: bool,
    pub can_redo: bool,
    /// An event is selected (and whether the focus event is locked); `n_sel` events are.
    pub clip: bool,
    pub clip_locked: bool,
    /// The focus event's Switches › Mute and Loop.
    pub clip_muted: bool,
    pub clip_looping: bool,
    /// A video event is selected (Pan/Crop, Video Event FX); an audio event is (Audio Event FX). A grouped A/V pair
    /// sets both.
    pub video_clip: bool,
    pub audio_clip: bool,
    /// A selected event has inactive takes.
    pub takes: bool,
    pub n_sel: usize,
    /// Tracks exist / are selected; the track list had the last click.
    pub any_tracks: bool,
    pub tracks_sel: bool,
    /// A selected track is in a track group.
    pub track_group: bool,
    pub list_focus: bool,
    pub quantize: bool,
    /// An event is on the clipboard.
    pub clipboard: bool,
    /// R46: an earlier version's installer is kept (Help › Roll Back to Previous Version).
    pub rollback: bool,
    /// A time selection exists.
    pub selection: bool,
    pub looping: bool,
    pub snapping: bool,
    /// Options › Snap to Grid, Snap to All Events, Grid Spacing and Ruler Format.
    pub snap_grid: bool,
    pub snap_all: bool,
    pub grid: GridSpacing,
    pub ruler: RulerFormat,
    pub auto_crossfade: bool,
    pub open_panels: Vec<Panel>,
    pub quality: Option<Quality>,
    pub recent: Vec<String>,
    /// Preferences › Audio › "Preferred audio editor" by name (its program's file name): Open in Audio Editor and Open
    /// Copy in Audio Editor name it, as VEGAS's items name the editor ("Open in Sound Forge").
    pub audio_editor: Option<String>,
    /// R60: the script menu (`Command::Script` id, name).
    pub scripts: Vec<(u32, String)>,
    pub tool: super::EditTool,
    /// A selected event is in a group.
    pub in_group: bool,
    /// An edit Post-Edit Ripple can apply is waiting.
    pub last_edit: bool,
    pub auto_ripple: bool,
    pub ripple_mode: RippleMode,
    pub ignore_group: bool,
    /// View › Show Envelopes, Options › Lock Envelopes to Events.
    pub show_env: bool,
    pub lock_env: bool,
    /// Envelope points are selected (Delete removes them first).
    pub env_sel: bool,
    /// An audio / a video track is selected, and the envelopes the focus track of each kind has.
    pub audio_track_focus: bool,
    pub video_track_focus: bool,
    pub focus_envs: Vec<EnvKind>,
    pub focus_venvs: Vec<EnvKind>,
    /// View › Audio / Video Envelopes rows turned off (`EnvView::bit`).
    pub hidden_envs: u16,
    /// The focus video event has a Velocity envelope; a transition (into or out of it); a Transition Progress one.
    pub velocity: bool,
    pub transition: bool,
    /// R8c: the envelopes the focus audio event has; View › Show OFX Effect Envelopes.
    pub event_envs: Vec<EnvKind>,
    pub ofx_envelopes: bool,
    pub progress: bool,
    /// Options › Bypass All Audio FX.
    pub bypass_audio_fx: bool,
    /// The focus audio track is armed for recording; any track is; a recording is running.
    pub armed: bool,
    pub any_armed: bool,
    pub recording: bool,
    /// Live input peak (linear) shown in armed tracks' meters; None while no input is open.
    pub input_level: Option<f32>,
    /// Names of the saved user layouts 0-9 (None = <EMPTY>).
    pub layouts: [Option<String>; 10],
    /// The layout last loaded or saved (its bullet; Save Layout saves over a user slot).
    pub layout: Option<super::dock::LayoutRef>,
    /// Edge-trimming mode is on (an event edge is selected with [ or ]).
    pub edge_mode: bool,
    /// Options › Mute All Audio / Mute All Video.
    pub mute_audio: bool,
    pub mute_video: bool,
    /// The R3b switches that are on: audio ones of the focus audio event, video ones of the focus video event; the
    /// focus video event's resample radio and the focus audio event's Channels.
    pub switches: Vec<crate::edit::Switch>,
    pub resample: Option<Resample>,
    pub channels: ChannelMap,
    /// Stream ▸: the focus event's stream, and how many of its kind its media has.
    pub stream: u32,
    pub streams: u32,
    /// R10b: Channels ▸ of a multichannel source: the focus audio event's pair, its media's stereo pairs (0 for mono
    /// and stereo media) and audio streams.
    pub pair: Option<u32>,
    pub pairs: u32,
    pub audio_streams: u32,
    /// R39: a video track holds Titles & Text events (Export › Subtitles); the project has a named region.
    pub subtitle_tracks: bool,
    pub named_regions: bool,
    /// Options › Quickfade Audio Edits.
    pub quickfade: bool,
    /// Options › Audio Follows Video Velocity (the project's).
    pub audio_follows_velocity: bool,
    /// View › Video Bus Track; Preferences › Video › extra blend modes.
    pub video_bus: bool,
    pub extra_modes: bool,
    /// The project has an assignable FX chain (Remove Assignable FX).
    pub assignable_fx: bool,
    /// R8b: View › Audio Bus Tracks; Dim Output is on; the track header's Show Output Meters, Use Vertical Meters and
    /// Channel Width (0 narrow, 1 default, 2 wide).
    pub bus_tracks: bool,
    pub dim: bool,
    pub output_meters: bool,
    pub vertical_meters: bool,
    pub meter_width: u8,
    /// R14: Preview on External Monitor is on.
    pub external: bool,
    /// R16c: Options › Loudness Meters.
    pub loudness: super::loudness::LoudPrefs,
    /// R6b: the focus event is a nested timeline; this one was opened from a parent (Open Parent Timeline).
    pub nested_clip: bool,
    pub nested_parent: bool,
    /// R17b: events are selected on two or more tracks of one kind (Create Multicamera Track); a selected track has
    /// multicamera events (Expand to Multiple Tracks); Enable Multicamera Editing, Edit Multicamera Audio with Video
    /// and Show Full Frame in External Monitor are on.
    pub multicam_create: bool,
    pub multicam_track: bool,
    pub multicam: bool,
    pub multicam_audio: bool,
    pub multicam_full: bool,
    /// R18a: View › Event Media Markers › Show Markers and Show Marker Labels, View › Event Length, Options › Metronome.
    pub media_markers: bool,
    pub marker_labels: bool,
    pub event_length: bool,
    pub metronome: bool,
    /// R48: View › Interface Scale (percent; 0 = Auto).
    pub ui_scale: u16,
    /// R58: Options › Slip All Takes; the time display's Text Color and Background Color (None: Default).
    pub slip_all_takes: bool,
    pub time_colors: [Option<[u8; 3]>; 2],
    /// R59: the project has audio events (Lay Out Audio CD from Events) / Audio CD track regions (Burn Disc); Options ›
    /// Timecode's Generate MIDI Timecode, Generate MIDI Clock and Trigger from MIDI Timecode; what the time display shows.
    pub audio_events: bool,
    pub cd_layout: bool,
    pub midi: [bool; 3],
    pub time_shown: crate::settings::TimeShown,
    /// R59: Options › External Control is on.
    pub external_control: bool,
    /// R57: the focus video event's media takes Media FX; the focus event's media is a subclip (Open Parent Media in
    /// Trimmer); it has sound Beat Detection can read; View › Mixer Preview Fader; a preview plays; Auto Preview of
    /// Project Media and of the Explorer; the master's Solo.
    pub media_fx: bool,
    pub parent_media: bool,
    pub sound_clip: bool,
    pub preview_fader: bool,
    pub previewing: bool,
    pub auto_preview: [bool; 2],
    pub master_solo: bool,
}

impl CmdState {
    /// `label` of command `c` as the menus show it: the audio editor items name the preferred editor once one is chosen.
    pub fn label(&self, label: &str, c: Command) -> String {
        match (c, &self.audio_editor) {
            (OpenInAudioEditor | OpenCopyInAudioEditor, Some(name)) if !name.is_empty() => label.replace("Audio Editor", &name.replace('&', "&&")),
            _ => label.to_string(),
        }
    }

    pub fn enabled(&self, c: Command) -> bool {
        match c {
            New
            | NewEmpty
            | Open
            | Close
            | Save
            | SaveAs
            | SaveVersion
            | ImportMedia
            | ImportCamera
            | ImportVegas
            | Properties
            | Exit
            | RenderAs
            | Preferences
            | ExportVegas
            | ArchiveProject
            | ImportMediaFromProject
            | ImportOtio
            | ImportEdl
            | ImportXmeml
            | ImportFcpxml
            | ExportOtio
            | ExportEdl
            | ExportXmeml
            | ExportFcpxml
            | About
            | KeyboardShortcuts
            | UnfinishedFeatures
            | CheckForUpdates
            | DiagnosticReport
            | NormalTool
            | LayoutDefault
            | SaveLayout
            | SaveLayoutAs
            | SaveLayoutUser(_)
            | OrganizeLayouts
            | ReloadLayout
            | LayoutAudio
            | LayoutColor
            | CustomizeToolbar
            | CustomizeTimelineToolbar
            | CustomizeKeyboard
            | CommandPalette
            | Help
            | UserManual
            | InterfaceScale(_)
            | ExportPrefs
            | ImportPrefs
            | EditButtonSet(_) => true,
            // Four docking areas and the Source / Timeline Top layouts.
            TopDock | BottomDock | RightDock | LayoutSource | LayoutTimelineTop => true,
            ToggleDocks | CollapseTrackList | MaximizeTimeline | NextWindow | PrevWindow | FocusTimeline => true,
            LayoutUser(n) => self.layouts.get(n).is_some_and(Option::is_some),
            RollBack => self.rollback,
            Welcome => true,
            OpenRecent(i) => i < self.recent.len(),
            Undo | UndoAll => self.can_undo,
            Redo => self.can_redo,
            ClearHistory => self.can_undo || self.can_redo,
            TrimStart | TrimEnd | EventLock | SelEventStart | SelEventEnd | EventOpenInTrimmer | EventSelectInMedia | EventProperties
            | EventReverse | EventMute | RenameEvent | EventLoop | CreateSubclip => self.clip,
            DetectScenesSplit => self.video_clip,
            PasteAttributes | PasteAttributesSelect => self.clipboard && self.n_sel > 0,
            InsertEmptyEvent => self.selection,
            GroupCut | GroupCopy | GroupDelete => self.in_group,
            NextTake | PrevTake | ChooseActiveTake | DeleteActiveTake | DeleteTake => self.takes,
            // With nothing selected, Split splits every event under the cursor.
            Split | SelectAll | SelectNone | Quantize | MinimizeTracks => true,
            // With Auto Ripple, Delete with only a time selection deletes that time.
            Delete => self.env_sel || self.n_sel > 0 || (self.list_focus && self.tracks_sel) || (self.auto_ripple && self.selection),
            ShowEnvelopes | LockEnvelopes => true,
            VolumeEnvelope | PanEnvelope | RemoveVolumeEnvelope | RemovePanEnvelope => self.audio_track_focus,
            ToggleEnvelope(_) => self.audio_track_focus,
            ToggleVideoEnvelope(_) => self.video_track_focus,
            ViewEnvelope(_) => true,
            EventVelocity | FreezeFrame => self.video_clip,
            EventEnvelope(_) => self.audio_clip,
            OfxEnvelopes => true,
            NextFxEnvelope | PrevFxEnvelope => self.audio_track_focus || self.video_track_focus,
            TransitionProgress => self.video_clip && self.transition,
            EventPanCrop | VideoEventFx => self.video_clip,
            TrackMotion | TrackFx => self.video_track_focus,
            VideoOutputFx | BypassAudioFx => true,
            AudioEventFx => self.audio_clip,
            AudioTrackFx => self.audio_track_focus,
            DefaultTrackFx => self.audio_track_focus || self.video_track_focus,
            // Ctrl+R starts with armed tracks and stops a running recording; arming waits until it stops.
            Record => self.recording || self.any_armed,
            Arm => self.audio_track_focus && !self.recording,
            Trim => self.clip && self.selection,
            // R18b: a time selection alone cuts or copies what every track has inside it.
            Copy => self.n_sel > 0 || self.selection,
            Cut => (self.n_sel > 0 && !self.clip_locked) || self.selection,
            Paste | PasteInsert => self.clipboard,
            NextTool | PrevTool | AutoRipple | RippleMode(_) | IgnoreGrouping | Tool(_) => true,
            Group => self.n_sel >= 2,
            RemoveFromGroup | ClearGroup | SelectGroup => self.in_group,
            RippleAffected | RippleBus | RippleMarkers | RippleAll => self.last_edit,
            MuteTrack | SoloTrack => self.tracks_sel,
            FocusPrevTrack | FocusNextTrack => self.any_tracks,
            InsertRegion | ZoomSelection => self.selection,
            PlayStop | PlayPause | PlayFromStart | PlayAnyWindow | Stop | Loop | ShuttleReverse | ShuttlePause | ShuttleForward => true,
            GoToStart | GoToEnd | SelOrViewStart | SelOrViewEnd | PrevFrame | NextFrame | PixelLeft | PixelRight | PrevMarker | NextMarker
            | PrevEditPoint | NextEditPoint | Marker(_) | CenterView => true,
            SetSelStart | SetSelEnd | SelectionToView | SelectionToProject | InsertMarker | InsertAudioTrack | InsertVideoTrack | Snapping
            | AutoCrossfade | ZoomIn | ZoomOut | ZoomOutLarge | TracksTaller | TracksShorter | DefaultTrackHeights | PreviewQuality(_) => true,
            GoTo | GridLeft | GridRight | SnapGrid | SnapAllEvents | SetGrid(_) | SetRuler(_) | SetTimeAtCursor | ProjectTempo => true,
            CursorToPlayhead | JogLeft | JogRight | SelectToNextMarker | SelectLoopRegion | RestoreSelection | SelectAfterCursor
            | ZoomFramePerThumb | WaveZoomIn | WaveZoomOut | PreviewAtCursor | MuteAllAudio | MuteAllVideo => true,
            SelectEventStart | SelectEventEnd | ExpandedEdit | SelectEventsToEnd => self.clip,
            ExitEditMode | EdgeTrim(..) => self.edge_mode,
            SelPrevEvent | SelNextEvent | NudgeFrameLeft | NudgeFrameRight | NudgePixelLeft | NudgePixelRight | NudgeTrackUp | NudgeTrackDown => {
                self.n_sel > 0
            }
            PasteRepeat => self.clipboard,
            MuteExclusive | SoloExclusive => self.tracks_sel,
            GroupMute | GroupSolo => self.track_group,
            ToggleListFocus => self.any_tracks,
            EventSwitch(s) => {
                if s.video() {
                    self.video_clip
                } else {
                    self.audio_clip
                }
            }
            SetResample(_) => self.video_clip,
            SetChannels(_) => self.audio_clip,
            PitchUp | PitchDown | PitchCentUp | PitchCentDown | PitchOctUp | PitchOctDown | PitchReset => self.audio_clip,
            SetStream(n) => self.clip && n < self.streams,
            SetPair(_) => self.audio_clip && self.pairs > 1,
            AddStreamTracks => self.audio_clip && self.audio_streams > 1,
            Quickfade | AudioFollowsVelocity | VideoBusTrack | InsertAudioBus | InsertAssignableFx | InsertInputBus => true,
            RemoveAssignableFx => self.assignable_fx,
            BusTracks | DimMaster | AudioProperties | OutputMeters | VerticalMeters | MeterWidth(_) => true,
            RenderToNewTrack | RenderQueue | BatchRender | RenderAudioTracks | ExternalMonitor => true,
            // R23: a prerender needs frames; the RAM preview and the clean-up work on any project.
            Prerender => self.any_tracks,
            RamPreview | CleanPrerender | ClearRamPreview => true,
            Loudness(_) | GenerateLoudnessLog | RebuildNestedAudio => true,
            NestedCreate => self.n_sel > 0,
            Synchronize(_) => self.n_sel >= 2,
            MulticamCreate => self.multicam_create,
            MulticamExpand => self.multicam_track,
            Multicam | MulticamAudio | MulticamFullFrame => true,
            MulticamTake(..) => self.multicam,
            NestedOpen => self.nested_clip,
            NestedParent => self.nested_parent,
            // R18a. Smart Split cuts a time selection out of the selected events.
            SmartSplit => self.clip && self.selection,
            OpenInAudioEditor | OpenCopyInAudioEditor => self.audio_clip,
            CdTrack => self.selection,
            InsertCommand | CdIndex | MediaMarkers | MarkerLabels | Metronome | RebuildPeaks | ContextMenu => true,
            EventLength => true,
            // R18b. An Adjustment Event goes on the focus video track; an audio transition on the selected audio.
            InsertAdjustmentTrack | InsertSlideshow => true,
            InsertAdjustmentEvent => self.video_track_focus,
            InsertAudioTransition => self.audio_clip || self.audio_track_focus,
            InsertTime | ResizeGenerated => true,
            // R10b: on the focus audio track, or the first.
            SurroundPanner => self.any_tracks,
            // R39.
            InsertSubtitles => true,
            InsertSubtitlesRegions => self.named_regions,
            // R58.
            SyncByMoving | SyncBySlipping | SyncLinkRemove | AddMissingStream => self.clip,
            SyncLinkCreate => self.n_sel >= 2,
            RedEyeReduction => self.video_clip,
            ApplyNrtFx => self.audio_clip,
            SlipAllTakes | TimeDisplayColor(..) => true,
            // R57.
            MediaFx => self.media_fx,
            OpenParentInTrimmer => self.parent_media,
            BeatDetection => self.sound_clip,
            StopPreview => self.previewing,
            ImportBwf | PreviewFader | AutoPreview(_) | MasterSolo => true,
            // R59.
            LayOutAudioCd => self.audio_events,
            BurnAudioCd(_) => self.cd_layout,
            ExtractAudioCd | MidiTimecode | MidiClock | MidiTrigger | TimeDisplayShows(_) => true,
            MotionTracking => self.video_clip,
            DeviceExplorer | Dashboard | TextToSpeech => true,
            ExternalControl => true,
            // R45b.
            CleanProjectMedia => true,
            ExportSubtitles => self.subtitle_tracks,
            // R60.
            RunScript | RescanScripts => true,
            Script(id) => self.scripts.iter().any(|s| s.0 == id),
            Window(_) | ShowWindow(_) => true,
            _ => false,
        }
    }

    /// Some(on) for check and radio items.
    pub fn checked(&self, c: Command) -> Option<bool> {
        Some(match c {
            Loop => self.looping,
            Snapping => self.snapping,
            SnapGrid => self.snap_grid,
            SnapAllEvents => self.snap_all,
            SetGrid(g) => self.grid == g,
            SetRuler(r) => self.ruler == r,
            AutoCrossfade => self.auto_crossfade,
            Window(p) => self.open_panels.contains(&p),
            PreviewQuality(q) => self.quality == Some(q),
            InterfaceScale(s) => self.ui_scale == s,
            NormalTool => self.tool == EditTool::Normal,
            Tool(t) => self.tool == t,
            AutoRipple => self.auto_ripple,
            RippleMode(m) => self.ripple_mode == m,
            IgnoreGrouping => self.ignore_group,
            EventLock => self.clip_locked,
            EventMute => self.clip_muted,
            EventLoop => self.clip_looping,
            Quantize => self.quantize,
            ShowEnvelopes => self.show_env,
            LockEnvelopes => self.lock_env,
            BypassAudioFx => self.bypass_audio_fx,
            MuteAllAudio => self.mute_audio,
            MuteAllVideo => self.mute_video,
            EventSwitch(s) => self.switches.contains(&s),
            SetResample(r) => self.resample == r,
            SetChannels(ch) => self.channels == ch,
            SetStream(n) => self.stream == n,
            SetPair(p) => self.pair == p,
            Quickfade => self.quickfade,
            AudioFollowsVelocity => self.audio_follows_velocity,
            VideoBusTrack => self.video_bus,
            BusTracks => self.bus_tracks,
            DimMaster => self.dim,
            OutputMeters => self.output_meters,
            VerticalMeters => self.vertical_meters,
            MeterWidth(w) => self.meter_width == w,
            Arm => self.armed,
            ToggleEnvelope(k) => self.focus_envs.contains(&k),
            ToggleVideoEnvelope(k) => self.focus_venvs.contains(&k),
            ViewEnvelope(v) => self.hidden_envs & v.bit() == 0,
            EventVelocity => self.velocity,
            EventEnvelope(k) => self.event_envs.contains(&k),
            OfxEnvelopes => self.ofx_envelopes,
            TransitionProgress => self.progress,
            LayoutUser(n) => self.layout == Some(LayoutRef::User(n)),
            _ if c.builtin_layout().is_some() => self.layout == c.builtin_layout().map(LayoutRef::Builtin),
            // Always-on behaviour Milan Pro has no switch for.
            SnapMarkers | Waveforms | EventButtons | FadeLengths | EdgeFrames | TakeInfo | EventHeaders => true,
            ExternalMonitor => self.external,
            Loudness(k) => return self.loudness.checked(k),
            MediaMarkers => self.media_markers,
            MarkerLabels => self.marker_labels,
            EventLength => self.event_length,
            Metronome => self.metronome,
            SlipAllTakes => self.slip_all_takes,
            TimeDisplayColor(text, c) => self.time_colors[!text as usize] == c,
            PreviewFader => self.preview_fader,
            AutoPreview(explorer) => self.auto_preview[explorer as usize],
            MasterSolo => self.master_solo,
            MidiTimecode => self.midi[0],
            MidiClock => self.midi[1],
            MidiTrigger => self.midi[2],
            TimeDisplayShows(k) => self.time_shown == k,
            DeviceExplorer => self.open_panels.contains(&Panel::DeviceExplorer),
            Dashboard => self.open_panels.contains(&Panel::Dashboard),
            ExternalControl => self.external_control,
            Multicam => self.multicam,
            MulticamAudio => self.multicam_audio,
            MulticamFullFrame => self.multicam_full,
            _ => return None,
        })
    }
}

// ---- Command bus ----

fn bus_id() -> Id {
    Id::new("milan_command_bus")
}

/// Queue `cmd` for the app (runs after this frame's UI).
pub fn send(ctx: &Context, cmd: Command) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Command>>(bus_id()).push(cmd));
}

pub fn drain(ctx: &Context) -> Vec<Command> {
    ctx.data_mut(|d| d.remove_temp::<Vec<Command>>(bus_id())).unwrap_or_default()
}

pub fn publish_state(ctx: &Context, st: CmdState) {
    ctx.data_mut(|d| d.insert_temp(Id::new("milan_cmd_state"), Arc::new(st)));
}

pub fn state(ctx: &Context) -> Arc<CmdState> {
    ctx.data(|d| d.get_temp::<Arc<CmdState>>(Id::new("milan_cmd_state"))).unwrap_or_default()
}

// ---- Why a control is greyed out (R0: nothing is greyed without saying why) ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    /// Not built yet; the batch of docs/REMAINING.md that builds it. Since R40b's Master display and R45b's Clean
    /// Project Media no control waits on a batch: the batch tests still use it to say none waits on theirs.
    #[cfg_attr(not(test), allow(dead_code))]
    Later(&'static str),
    /// VEGAS long tail (R57-R60): no decision to build it.
    NotPlanned(&'static str),
    /// Anything else, as a lowercase phrase: a behaviour Milan Pro has without a switch...
    Fixed(&'static str),
}

pub use Why::*;

/// A VEGAS switch for something Milan Pro always does.
pub const ALWAYS_ON: Why = Fixed("always on in Milan Pro (there is no switch)");

impl Why {
    /// "not available yet: batch R8b", to go inside a sentence.
    pub fn phrase(self) -> String {
        match self {
            Later(b) => format!("not available yet: batch {b}"),
            NotPlanned(b) => format!("not planned: VEGAS long tail {b}"),
            Fixed(s) => s.to_string(),
        }
    }

    /// Hover text for a greyed menu row or dialog control.
    pub fn text(self) -> String {
        let p = self.phrase(); // starts with an ASCII letter
        p[..1].to_uppercase() + &p[1..]
    }

    /// Tooltip for a toolbar button: "Mixing Console (not available yet: batch R8b)".
    pub fn tip(self, label: &str) -> String {
        format!("{label} ({})", self.phrase())
    }
}

/// Why `c` is greyed out whatever is selected; None for commands that work (they may still need a selection).
pub fn unfinished(c: Command) -> Option<Why> {
    Some(match c {
        // Shift+F1 context help: every control already says what it does (and why it is greyed) when hovered.
        WhatsThis => Fixed("hover text does its job: every control says what it does, and why, when it is greyed"),
        SnapMarkers | Waveforms | EventButtons | FadeLengths | EdgeFrames | TakeInfo | EventHeaders => ALWAYS_ON,
        _ => return None,
    })
}

// ---- Rows ----

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    None,
    Check(bool),
    Radio(bool),
}

fn kb_id() -> Id {
    Id::new("milan_menu_kb")
}

/// Underline mnemonics: Alt held, or the menu was opened from the keyboard.
fn show_mnemonics(ctx: &Context) -> bool {
    keymap::alt_held(ctx) || ctx.data(|d| d.get_temp::<bool>(kb_id())).unwrap_or(false)
}

fn label_job(ui: &Ui, label: &str, color: Color32, gutter: f32) -> LayoutJob {
    let t = theme::get();
    let (text, at) = keymap::mnemonic(label);
    let font = t.font(t.font.menu);
    let mut job = LayoutJob::default();
    let fmt = TextFormat { font_id: font, color, ..Default::default() };
    let under = TextFormat { underline: Stroke::new(1.0_f32, color), ..fmt.clone() };
    match at.filter(|_| show_mnemonics(ui.ctx())) {
        Some(i) => {
            let n = text[i..].chars().next().map_or(0, char::len_utf8);
            job.append(&text[..i], gutter, fmt.clone());
            job.append(&text[i..i + n], 0.0, under);
            job.append(&text[i + n..], 0.0, fmt);
        }
        None => job.append(&text, gutter, fmt),
    }
    job
}

/// "ファイル(F)": a Japanese menu name with its access key in brackets.
fn ja_label(ja: &str, key: Option<char>) -> String {
    key.map_or_else(|| ja.to_owned(), |k| format!("{ja}({k})"))
}

fn row_colors(enabled: bool) -> (Color32, Color32) {
    let t = theme::get();
    let text = if enabled { t.menu_popup_text } else { t.menu_popup_text_disabled };
    let short = if !enabled { t.menu_popup_text_disabled } else { t.menu_popup_text };
    (text, short)
}

/// Keyboard-opened menus activate an item by its mnemonic letter.
fn mnemonic_hit(ui: &Ui, label: &str) -> bool {
    let kb = ui.ctx().data(|d| d.get_temp::<bool>(kb_id())).unwrap_or(false);
    kb && keymap::mnemonic_key(label).is_some_and(|k| ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, k)))
}

/// One popup row: 28 px gutter (✓ / ●), label with mnemonic, right-aligned shortcut. True when chosen; the menu
/// then closes.
pub fn entry(ui: &mut Ui, label: &str, shortcut: &str, enabled: bool, mark: Mark) -> bool {
    row(ui, label, shortcut, enabled, mark, None)
}

/// `entry` that, greyed out, says `why` on hover.
fn row(ui: &mut Ui, label: &str, shortcut: &str, enabled: bool, mark: Mark, why: Option<Why>) -> bool {
    let (text, short) = row_colors(enabled);
    let mut b = Button::new(label_job(ui, label, text, 26.0)).shortcut_text(RichText::new(shortcut).color(short));
    if !enabled {
        // Same padding as live rows, no hover box.
        b = b.sense(Sense::hover()).fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
    }
    let mut r = ui.add(b);
    if let Some(w) = why.filter(|_| !enabled) {
        r = r.on_hover_text(w.text());
    }
    let c = pos2(r.rect.min.x + 14.0, r.rect.center().y);
    match mark {
        Mark::Check(true) => {
            let s = Stroke::new(1.5_f32, if enabled { theme::get().ink.glyph } else { text });
            ui.painter().line_segment([c + vec2(-4.0, 0.0), c + vec2(-1.5, 3.0)], s);
            ui.painter().line_segment([c + vec2(-1.5, 3.0), c + vec2(4.0, -3.5)], s);
        }
        Mark::Radio(true) => {
            ui.painter().circle_filled(c, 3.0, text);
        }
        _ => {}
    }
    let hit = r.clicked() || (enabled && mnemonic_hit(ui, label));
    if hit {
        ui.close_menu();
    }
    hit
}

/// A row for `cmd`: state from the published `CmdState`, shortcut from the keymap; sends it when chosen.
pub fn cmd(ui: &mut Ui, label: &str, c: Command) {
    let st = state(ui.ctx());
    let named = st.label(label, c);
    let label = named.as_str();
    let radio = matches!(
        c,
        PreviewQuality(_)
            | InterfaceScale(_)
            | NormalTool
            | Tool(_)
            | RippleMode(_)
            | MeterWidth(_)
            | LayoutUser(_)
            | LayoutDefault
            | LayoutAudio
            | LayoutColor
            | LayoutSource
            | LayoutTimelineTop
            | SetGrid(_)
            | SetRuler(_)
            | SetResample(_)
            | SetChannels(_)
            | SetStream(_)
            | SetPair(_)
            | TimeDisplayShows(_)
            | Loudness(super::loudness::LoudCmd::Mode(_) | super::loudness::LoudCmd::Range(_) | super::loudness::LoudCmd::Wide(_))
    );
    let mark = match st.checked(c) {
        Some(on) if radio => Mark::Radio(on),
        Some(on) => Mark::Check(on),
        None => Mark::None,
    };
    if row(ui, label, &keymap::shortcut_text(c), st.enabled(c), mark, unfinished(c)) {
        send(ui.ctx(), c);
    }
}

/// Greyed-out row for something Milan Pro does not have, saying why on hover.
pub fn off(ui: &mut Ui, label: &str, why: Why) {
    inert(ui, label, Mark::None, why);
}

/// Greyed-out row with a fixed check or radio mark.
pub fn inert(ui: &mut Ui, label: &str, mark: Mark, why: Why) {
    row(ui, label, "", false, mark, Some(why));
}

/// Separator: a groove (`s5` over `s0`) from the mark gutter to the right edge.
pub fn sep(ui: &mut Ui) {
    let t = theme::get();
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), 9.0));
    let x = Rangef::new(r.min.x + 26.0, r.max.x - 4.0);
    super::widgets::etched_h(ui.painter(), x, r.center().y.floor(), &t.metal);
}

/// Submenu row with ▸ (egui draws the arrow and opens it on hover).
pub fn sub(ui: &mut Ui, label: &str, enabled: bool, add: impl FnOnce(&mut Ui)) {
    let (text, _) = row_colors(enabled);
    ui.menu_button(label_job(ui, label, text, 26.0), |ui| {
        ui.set_min_width(180.0);
        add(ui)
    });
}

// ---- Static trees ----

/// A menu tree entry.
pub enum M {
    C(&'static str, Command),
    /// Not available: greyed out, saying why on hover.
    X(&'static str, Why),
    /// Not available, shown with a fixed check state. (R59 made the time display's last fixed radio row live.)
    K(&'static str, bool, Why),
    S,
    Sub(&'static str, &'static [M]),
    /// Items shown in place (shared blocks).
    Inline(&'static [M]),
    Recent,
    /// View › Window Layouts: user slots 0-9 with their names.
    UserLayouts,
    /// Stream ▸: a radio per stream of the focus event's media (Stream 1, Stream 2...).
    Streams,
    /// R10b: Channels ▸ of a multichannel source: a radio per stereo pair and the downmix.
    Pairs,
    /// R60: Tools › Scripting: the scripts of the script menu folders, by name.
    Scripts,
}

use M::*;

pub fn show(ui: &mut Ui, items: &[M]) {
    for item in items {
        show_item(ui, item);
    }
}

fn show_item(ui: &mut Ui, item: &M) {
    match item {
        C(l, c) => cmd(ui, l, *c),
        X(l, w) => off(ui, l, *w),
        K(l, on, w) => inert(ui, l, Mark::Check(*on), *w),
        S => sep(ui),
        Sub(l, items) => sub(ui, l, true, |ui| show(ui, items)),
        Inline(items) => show(ui, items),
        Recent => {
            let st = state(ui.ctx());
            for (i, p) in st.recent.iter().enumerate() {
                cmd(ui, &format!("&{} {}", i + 1, p.replace('&', "&&")), OpenRecent(i));
            }
            if st.recent.is_empty() {
                off(ui, "Recent projects", Fixed("no recent projects yet"));
            }
        }
        UserLayouts => {
            let st = state(ui.ctx());
            for (n, name) in st.layouts.iter().enumerate() {
                cmd(ui, &format!("&{n} {}", name.as_ref().map_or("<EMPTY>".into(), |s| s.replace('&', "&&"))), LayoutUser(n));
            }
        }
        Streams => {
            for n in 0..state(ui.ctx()).streams.max(1) {
                cmd(ui, &format!("Stream &{}", n + 1), SetStream(n));
            }
        }
        Scripts => {
            let st = state(ui.ctx());
            for (id, name) in &st.scripts {
                cmd(ui, &name.replace('&', "&&"), Script(*id));
            }
            if st.scripts.is_empty() {
                off(ui, "(no scripts)", Fixed("no .rhai scripts in the Script Menu folders: add some, then Rescan Script Menu Folder"));
            }
        }
        Pairs => {
            let n = state(ui.ctx()).pairs;
            if n > 1 {
                sep(ui);
                for k in 0..n {
                    cmd(ui, &format!("Channels &{} and {}", 2 * k + 1, 2 * k + 2), SetPair(Some(k)));
                }
                cmd(ui, "All Channels (Do&wnmix)", SetPair(None));
            }
        }
    }
}

const IMPORT: &[M] = &[
    C("&Media...", ImportMedia),
    C("Camera Card &Folder...", ImportCamera),
    C("&VEGAS Project...", ImportVegas),
    C("Media from &Project...", ImportMediaFromProject),
    // R29: Premiere reads FCP7 XML (never .prproj, an undocumented gzip format), so its row is the same import.
    C("P&remiere/After Effects (via Final Cut Pro 7 XML)...", ImportXmeml),
    C("&Final Cut Pro 7/DaVinci Resolve (*.xml)...", ImportXmeml),
    C("Final Cut Pro &X (*.fcpxml)...", ImportFcpxml),
    C("&EDL Text File (*.txt, *.edl)...", ImportEdl),
    C("&OpenTimelineIO (*.otio)...", ImportOtio),
    C("&Broadcast Wave Format...", ImportBwf),
    X("&Closed Captioning...", CAPTIONS),
];

/// R39: CEA-608/708 is not supported.
const CAPTIONS: Why = Fixed(
    "not supported: FFmpeg has no CEA-608/708 encoder and reads captions only from a video stream's side data, which the decode does not keep; use Insert › Subtitles from File",
);

const EXPORT: &[M] = &[
    C("&Milan Pro Project Archive...", ArchiveProject),
    C("&VEGAS Project (via script)...", ExportVegas),
    C("Premiere/&After Effects (via Final Cut Pro 7 XML)...", ExportXmeml),
    C("&Final Cut Pro 7/DaVinci Resolve (*.xml)...", ExportXmeml),
    C("Final Cut Pro &X (*.fcpxml)...", ExportFcpxml),
    C("&EDL Text File (*.txt, *.edl)...", ExportEdl),
    C("&OpenTimelineIO (*.otio)...", ExportOtio),
    S,
    C("&Subtitles (*.srt, *.vtt)...", ExportSubtitles),
];

pub const FILE: &[M] = &[
    C("&New...", New),
    C("New Empty Pro&ject", NewEmpty),
    C("&Open...", Open),
    C("&Close", Close),
    S,
    C("&Save", Save),
    C("Save &As...", SaveAs),
    C("Save Version", SaveVersion),
    S,
    C("&Render...", RenderAs),
    X("Real-Ti&me Render...", NotPlanned("R59")),
    S,
    Sub("&Import", IMPORT),
    Sub("E&xport", EXPORT),
    C("&Extract Audio from CD...", ExtractAudioCd),
    S,
    C("Welcome Screen", Welcome),
    C("&Properties...", Properties),
    S,
    Recent,
    S,
    C("E&xit", Exit),
];

const NAVIGATE: &[M] = &[
    C("&Go to Time...", GoTo),
    C("Go to Project &Start", GoToStart),
    C("Go to Project &End", GoToEnd),
    C("Go to &Time Selection/View Start", SelOrViewStart),
    C("Go to Time Selection/&View End", SelOrViewEnd),
    C("M&ove Left by Grid Marks", GridLeft),
    C("Move Right by Grid &Marks", GridRight),
    C("Move Left by &Pixel", PixelLeft),
    C("Move Right by P&ixel", PixelRight),
    C("Move Left by &Frame", PrevFrame),
    C("Move Right by F&rame", NextFrame),
    S,
    C("Move Left by M&arker/Region", PrevMarker),
    C("Move Rig&ht by Marker/Region", NextMarker),
    C("Time Sele&ct Right by Marker/Region", SelectToNextMarker),
    S,
    C("Move &Left by Event Edit Points", PrevEditPoint),
    C("Move Right by Event E&dit Points", NextEditPoint),
    C("Move Left &by Selected Event", SelEventStart),
    C("Move Right b&y Selected Event", SelEventEnd),
    S,
    C("Move Cursor to Play&head", CursorToPlayhead),
    C("Center View aro&und Cursor", CenterView),
];

const RIPPLE: &[M] = &[
    C("Affected &Tracks", RippleAffected),
    C("Affected Tracks, &Bus Tracks, Markers, and Regions", RippleBus),
    C("Affected Tracks, &Markers, and Regions", RippleMarkers),
    C("&All Tracks, Markers, and Regions", RippleAll),
];

const SELECT: &[M] = &[
    C("Select &All", SelectAll),
    C("Select All After Cursor", SelectAfterCursor),
    C("Select Event Sta&rt", SelectEventStart),
    C("Select Event &End", SelectEventEnd),
    C("Enter Expanded Edit &Mode", ExpandedEdit),
    C("Exit Expanded E&dit Mode", ExitEditMode),
    S,
    C("&Loop Playback", Loop),
    S,
    C("&Zoom Selection", ZoomSelection),
    C("Set Selection to &View", SelectionToView),
    C("Set Selection to &Project", SelectionToProject),
    C("&Select Loop Region", SelectLoopRegion),
    S,
    C("Set Selection S&tart", SetSelStart),
    C("Set Selection E&nd", SetSelEnd),
    C("Set Selection to Prev&ious Selected Event", SelPrevEvent),
    C("Set Selection to Ne&xt Selected Event", SelNextEvent),
    C("Rest&ore Previous Time Selection", RestoreSelection),
];

const TOOLS_SUB: &[M] = &[
    C("&Normal Edit Tool", NormalTool),
    C("S&huffle Tool", Tool(EditTool::Shuffle)),
    C("Sl&ip Tool", Tool(EditTool::Slip)),
    C("Sli&de Tool", Tool(EditTool::Slide)),
    C("Time Stretch/&Compress Tool", Tool(EditTool::Stretch)),
    C("Split &Trim Tool", Tool(EditTool::SplitTrim)),
    S,
    C("&Envelope", Tool(EditTool::Envelope)),
    C("&Selection", Tool(EditTool::Selection)),
    C("&Zoom", Tool(EditTool::Zoom)),
    S,
    C("Ne&xt Tool", NextTool),
    C("&Previous Tool", PrevTool),
];

const SWITCHES: &[M] = &[C("&Mute", EventMute), C("&Lock", EventLock), C("L&oop", EventLoop), S, Inline(AUDIO_SWITCHES), S, Inline(VIDEO_SWITCHES)];

/// The audio event switches (Edit › Switches and the audio event menu).
pub const AUDIO_SWITCHES: &[M] = &[
    C("&Invert Phase", EventSwitch(Switch::Invert)),
    C("&Normalize", EventSwitch(Switch::Normalize)),
    C("Auto Normalize", EventSwitch(Switch::AutoNormalize)),
];

/// The video event switches (Edit › Switches and the video event menu).
pub const VIDEO_SWITCHES: &[M] = &[
    C("Maintain &Aspect Ratio", EventSwitch(Switch::KeepAspect)),
    C("Reduce Interlace &Flicker", EventSwitch(Switch::ReduceFlicker)),
    S,
    C("Use P&roject Resample Mode", SetResample(None)),
    C("Force Re&sample", SetResample(Some(Resample::Force))),
    C("&Disable Resample", SetResample(Some(Resample::Disable))),
    C("Optical Flow", SetResample(Some(Resample::OpticalFlow))),
];

/// Edit › Take and the event menu's Take ▸; Choose Active... and Delete... open the Take Chooser.
pub const TAKE: &[M] = &[
    C("&Rename Active", RenameEvent),
    C("&Choose Active...", ChooseActiveTake),
    S,
    C("&Next Take", NextTake),
    C("&Previous Take", PrevTake),
    S,
    C("Delete &Active", DeleteActiveTake),
    C("&Delete...", DeleteTake),
];

/// Edit › Group and the event menu's Group ▸.
pub const GROUP: &[M] = &[
    C("Create &New", Group),
    S,
    C("&Remove From", RemoveFromGroup),
    C("&Clear", ClearGroup),
    C("&Select All", SelectGroup),
    S,
    C("Cut &All", GroupCut),
    C("Cop&y All", GroupCopy),
    C("&Delete All", GroupDelete),
];

pub const CHANNELS: &[M] = &[
    C("&Both", SetChannels(ChannelMap::Both)),
    C("&Left Only", SetChannels(ChannelMap::LeftOnly)),
    C("&Right Only", SetChannels(ChannelMap::RightOnly)),
    C("&Combine", SetChannels(ChannelMap::Combine)),
    C("&Swap", SetChannels(ChannelMap::Swap)),
    Pairs,
];

pub const STREAM: &[M] = &[Streams, S, C("Add All Streams as &Tracks", AddStreamTracks)];

pub const EDIT: &[M] = &[
    C("&Undo", Undo),
    C("&Redo", Redo),
    S,
    C("Cu&t", Cut),
    C("&Copy", Copy),
    C("&Paste", Paste),
    C("P&aste Repeat...", PasteRepeat),
    C("Pa&ste Insert", PasteInsert),
    C("Paste E&vent Attributes", PasteAttributes),
    C("Selectively Paste Event Attributes...", PasteAttributesSelect),
    S,
    C("&Delete", Delete),
    C("Tri&m", Trim),
    C("Trim &Start", TrimStart),
    C("Trim &End", TrimEnd),
    C("Spl&it", Split),
    C("Smart Split", SmartSplit),
    C("Detect Scenes and Split...", DetectScenesSplit),
    S,
    Sub("Na&vigate", NAVIGATE),
    Sub("P&ost-Edit Ripple", RIPPLE),
    Sub("Se&lect", SELECT),
    Sub("&Editing Tool", TOOLS_SUB),
    S,
    Sub("S&witches", SWITCHES),
    Sub("Ta&ke", TAKE),
    Sub("&Group", GROUP),
    Sub("&Stream", STREAM),
    Sub("C&hannels", CHANNELS),
    S,
    C("U&ndo All", UndoAll),
    C("Clear Edit Histor&y...", ClearHistory),
];

const LAYOUTS: &[M] = &[
    C("&Organize Layouts...", OrganizeLayouts),
    C("&Save Layout", SaveLayout),
    C("Save Layout &As...", SaveLayoutAs),
    C("R&eload Selected Layout", ReloadLayout),
    S,
    C("&Default Layout", LayoutDefault),
    C("Audio Mixing", LayoutAudio),
    C("Color Correction", LayoutColor),
    C("Source Window Layout", LayoutSource),
    C("Timeline Top Layout", LayoutTimelineTop),
    S,
    UserLayouts,
];

const WINDOWS: &[M] = &[
    C("E&xplorer", Window(Panel::Explorer)),
    C("T&rimmer", Window(Panel::Trimmer)),
    C("&Master Bus", Window(Panel::MasterBus)),
    C("&Video Preview", Window(Panel::VideoPreview)),
    C("Pro&ject Media", Window(Panel::ProjectMedia)),
    C("Edit &Details", Window(Panel::EditDetails)),
    C("Project Notes", Window(Panel::ProjectNotes)),
    C("&Transitions", Window(Panel::Transitions)),
    C("V&ideo FX", Window(Panel::VideoFx)),
    C("Media &Generators", Window(Panel::MediaGenerators)),
    // Milan Pro's own overlay pack library (not in VEGAS).
    C("Overla&ys", Window(Panel::Overlays)),
    C("Compositors", Window(Panel::Compositors)),
    C("&Plug-In Manager", Window(Panel::PluginManager)),
    C("Video &Scopes", Window(Panel::VideoScopes)),
    C("S&urround Panner", SurroundPanner),
    C("Mixing Console", Window(Panel::MixingConsole)),
    C("Device Exp&lorer", DeviceExplorer),
    C("Loudness Meters", Window(Panel::LoudnessMeters)),
    C("Dashboard", Dashboard),
    C("Text to Speech", TextToSpeech),
    C("Color Grading", Window(Panel::ColorGrading)),
    S,
    // Milan Pro's own window (not in VEGAS).
    C("Pr&operties", Window(Panel::Properties)),
];

const AUDIO_ENV_VIEW: &[M] = &[
    C("Track &Mute", ViewEnvelope(EnvView::AudioMute)),
    C("Track &Volume", ViewEnvelope(EnvView::AudioVolume)),
    C("Track &Pan", ViewEnvelope(EnvView::AudioPan)),
];

const VIDEO_ENV_VIEW: &[M] = &[
    C("Track &Mute", ViewEnvelope(EnvView::VideoMute)),
    C("Track &Composite Level", ViewEnvelope(EnvView::CompositeLevel)),
    C("Track &Fade to Color", ViewEnvelope(EnvView::FadeToColor)),
    C("Track &Keyframes", ViewEnvelope(EnvView::TrackKeyframes)),
    S,
    C("Event &Velocity", ViewEnvelope(EnvView::Velocity)),
    C("Transition &Progress", ViewEnvelope(EnvView::TransitionProgress)),
    S,
    C("Motion &Blur Amount", ViewEnvelope(EnvView::MotionBlur)),
    C("Video &Supersampling", ViewEnvelope(EnvView::Supersampling)),
];

pub const VIEW: &[M] = &[
    K("&Toolbar", true, ALWAYS_ON),
    K("Status &Bar", true, ALWAYS_ON),
    S,
    Sub("Window La&youts", LAYOUTS),
    S,
    C("&Focus to Timeline", FocusTimeline),
    Sub("Window", WINDOWS),
    // R47: Milan Pro's own row (VEGAS has no palette).
    C("Command &Palette...", CommandPalette),
    S,
    // R57: the preview bus's strip in the Mixing Console (Project Media's, the Explorer's and the Trimmer's previews).
    C("Mixer Previe&w Fader", PreviewFader),
    S,
    C("Audio Bus Tra&cks", BusTracks),
    C("Vide&o Bus Track", VideoBusTrack),
    S,
    Sub("Eve&nt Media Markers", &[C("&Show Markers", MediaMarkers), C("Show Marker &Labels", MarkerLabels)]),
    C("Active Take &Information", TakeInfo),
    C("Audio Event &Waveforms", Waveforms),
    C("Event &Buttons", EventButtons),
    C("Event Fade &Lengths", FadeLengths),
    C("Video &Event Edge Edit Frames", EdgeFrames),
    C("Event Headers", EventHeaders),
    C("Event Length", EventLength),
    C("Show OFX Effect Envelopes (Beta)", OfxEnvelopes),
    S,
    Sub("&Audio Envelopes", AUDIO_ENV_VIEW),
    Sub("Video &Envelopes", VIDEO_ENV_VIEW),
    C("S&how Envelopes", ShowEnvelopes),
    S,
    Sub(
        "Preview &Quality",
        &[
            C("&Draft", PreviewQuality(Quality::Draft)),
            C("&Preview", PreviewQuality(Quality::Preview)),
            C("&Good", PreviewQuality(Quality::Good)),
            C("&Best", PreviewQuality(Quality::Best)),
        ],
    ),
    // R48: Milan Pro's own (VEGAS follows Windows only): Auto keeps the display's scale.
    Sub(
        "Interface &Scale",
        &[
            C("&Auto (Windows setting)", InterfaceScale(0)),
            C("&100 %", InterfaceScale(100)),
            C("12&5 %", InterfaceScale(125)),
            C("15&0 %", InterfaceScale(150)),
            C("1&75 %", InterfaceScale(175)),
            C("&200 %", InterfaceScale(200)),
        ],
    ),
    S,
    C("Minimi&ze All Tracks", MinimizeTracks),
    C("Rebuild Audio Pea&ks", RebuildPeaks),
];

pub const INSERT: &[M] = &[
    // Insert/Remove: checked while the focus track has it (V and P only insert; Shift+V and Shift+P remove).
    Sub(
        "A&udio Envelopes",
        &[C("&Mute", ToggleEnvelope(EnvKind::Mute)), C("&Volume", ToggleEnvelope(EnvKind::Volume)), C("&Pan", ToggleEnvelope(EnvKind::Pan))],
    ),
    Sub(
        "V&ideo Envelopes",
        &[
            C("Track &Mute", ToggleVideoEnvelope(EnvKind::Mute)),
            C("Track &Composite Level", ToggleVideoEnvelope(EnvKind::CompositeLevel)),
            C("Track &Fade to Color", ToggleVideoEnvelope(EnvKind::FadeToColor)),
            S,
            C("Event &Velocity", EventVelocity),
            C("Transition &Progress", TransitionProgress),
        ],
    ),
    S,
    C("&Audio Track", InsertAudioTrack),
    C("&Video Track", InsertVideoTrack),
    C("Adjustment Track", InsertAdjustmentTrack),
    S,
    C("Audio &Bus", InsertAudioBus),
    C("Audio In&put Bus", InsertInputBus),
    C("Audio Assignable &FX...", InsertAssignableFx),
    S,
    C("&Empty Event", InsertEmptyEvent),
    C("Adjustment Event", InsertAdjustmentEvent),
    C("&Generated Media...", ShowWindow(Panel::MediaGenerators)), // opens, never closes, and has no check
    C("&Slideshow...", InsertSlideshow),
    C("S&ubtitles from File...", InsertSubtitles),
    C("Subtitles from Re&gions", InsertSubtitlesRegions),
    S,
    C("Audio Tra&nsition...", InsertAudioTransition),
    S,
    C("&Time...", InsertTime),
    S,
    C("&Marker", InsertMarker),
    C("&Region", InsertRegion),
    S,
    C("Audio CD Trac&k Region", CdTrack),
    C("Audio CD Track Inde&x", CdIndex),
    S,
    C("&Command...", InsertCommand),
];

pub const TOOLS: &[M] = &[
    C("&Open in Audio Editor", OpenInAudioEditor),
    C("Open &Copy in Audio Editor", OpenCopyInAudioEditor),
    C("Edit Source Pro&ject", NestedOpen),
    Sub(
        "&Audio",
        &[
            C("&Open in Audio Editor", OpenInAudioEditor),
            C("Open &Copy in Audio Editor", OpenCopyInAudioEditor),
            C("Edit Source Pro&ject", NestedOpen),
            S,
            C("Audio &Event FX...", AudioEventFx),
            C("Apply Non-Real-Time Event &FX...", ApplyNrtFx),
            S,
            C("&Track FX...", AudioTrackFx),
            S,
            C("&Remove Assignable FX...", RemoveAssignableFx),
        ],
    ),
    Sub(
        "&Video",
        &[
            C("&Media FX...", MediaFx),
            S,
            C("Video Event &Pan/Crop...", EventPanCrop),
            C("Video Event &FX...", VideoEventFx),
            S,
            C("Video Track F&X...", TrackFx),
            C("&Track Motion...", TrackMotion),
            S,
            C("Vi&deo Output FX...", VideoOutputFx),
            C("Motion Tracking", MotionTracking),
        ],
    ),
    S,
    C("&Render to New Track...", RenderToNewTrack),
    C("Render &Queue...", RenderQueue),
    C("Preview on E&xternal Monitor", ExternalMonitor),
    C("&Selectively Prerender Video...", Prerender),
    C("Clean &Up Prerendered Video...", CleanPrerender),
    C("Build Dynamic RAM Previe&w", RamPreview),
    C("Clear Dynamic RAM Preview", ClearRamPreview),
    S,
    C("&Lay Out Audio CD from Events", LayOutAudioCd),
    Sub(
        "&Burn Disc",
        &[
            C("&Track-at-Once Audio CD...", BurnAudioCd(false)),
            C("&Disc-at-Once Audio CD...", BurnAudioCd(true)),
            X("&DVD...", NotPlanned("R59")),
            X("&Blu-ray Disc...", Fixed("not feasible: needs AACS licensing (VEGAS long tail R59)")),
        ],
    ),
    C("Generate Loudness Log", GenerateLoudnessLog),
    C("Advanced Save...", ArchiveProject),
    X("Speech to Text...", NotPlanned("R59")),
    C("Text to Speech...", TextToSpeech),
    S,
    Sub(
        "Scrip&ting",
        &[
            C("Ru&n Script...", RunScript),
            C("Res&can Script Menu Folder", RescanScripts),
            S,
            Scripts,
            S,
            C("&Batch Render", BatchRender),
            C("&Render Audio Tracks", RenderAudioTracks),
            C("Resize &Generated Media", ResizeGenerated),
        ],
    ),
    Sub(
        "&Multicamera",
        &[
            C("Synchronize Audio to A&lign Events", Synchronize(By::Audio)),
            C("Synchronize Media &Timecode to Align Events", Synchronize(By::Timecode)),
            C("Synchronize &Date/Time Stamp to Align Events", Synchronize(By::Date)),
            C("&Create Multicamera Track", MulticamCreate),
            C("E&xpand to Multiple Tracks...", MulticamExpand),
            S,
            C("&Enable Multicamera Editing", Multicam),
            C("Edit Multicamera &Audio with Video", MulticamAudio),
            C("Show Full Frame in External &Monitor", MulticamFullFrame),
        ],
    ),
    S,
    C("&Clean Project Media...", CleanProjectMedia),
    C("Rebuild Offline &Nested Audio", RebuildNestedAudio),
];

pub const GRID_SPACING: &[M] = {
    use GridSpacing::*;
    &[
        C("&Ruler Marks", SetGrid(RulerMarks)),
        S,
        C("Mi&nutes", SetGrid(Minutes)),
        C("&Seconds", SetGrid(GridSpacing::Seconds)),
        C("&Milliseconds", SetGrid(Milliseconds)),
        C("&Frames", SetGrid(Frames)),
        S,
        C("Me&asures", SetGrid(Measures)),
        C("&Quarter Notes", SetGrid(Note(4, false))),
        C("Q&uarter Note Triplets", SetGrid(Note(4, true))),
        C("&8th Notes", SetGrid(Note(8, false))),
        C("8th Note &Triplets", SetGrid(Note(8, true))),
        C("&16th Notes", SetGrid(Note(16, false))),
        C("16t&h Note Triplets", SetGrid(Note(16, true))),
        C("&32nd Notes", SetGrid(Note(32, false))),
        C("32nd Note Tr&iplets", SetGrid(Note(32, true))),
    ]
};

/// The Ruler Format radios: Options › Ruler Format, the time ruler's and the time display's right-click lists.
pub const RULER_FORMATS: &[M] = {
    use RulerFormat::*;
    &[
        C("&Samples", SetRuler(Samples)),
        C("&Time", SetRuler(Time)),
        C("Se&conds", SetRuler(RulerFormat::Seconds)),
        C("Time && Fra&mes", SetRuler(TimeFrames)),
        C("Absol&ute Frames", SetRuler(AbsFrames)),
        C("Measures && &Beats", SetRuler(MeasuresBeats)),
        C("Feet and Frames &16mm (40 fpf)", SetRuler(Feet16)),
        C("Feet and Frames &35mm (16 fpf)", SetRuler(Feet35)),
        C("SMPTE Fi&lm Sync IVTC (23.976 fps, Video)", SetRuler(SmpteFilmIvtc)),
        C("SMPTE &Film Sync (24 fps, Film)", SetRuler(SmpteFilm)),
        C("SMPTE &EBU (25 fps, Video)", SetRuler(SmpteEbu)),
        C("SMPTE &Non-Drop (29.97 fps, Video)", SetRuler(SmpteNonDrop)),
        C("SMPTE &Drop (29.97 fps, Video)", SetRuler(SmpteDrop)),
        C("SM&PTE 30 (30 fps, Audio)", SetRuler(Smpte30)),
        C("&Audio CD Time", SetRuler(AudioCd)),
    ]
};

/// Options › Ruler Format, also the time ruler's right-click menu (§6.6, §6.10).
pub const RULER_MENU: &[M] = &[Inline(RULER_FORMATS), S, C("Set T&ime at Cursor", SetTimeAtCursor), C("Set Project Tempo", ProjectTempo)];

/// R16c: Options › Loudness Meters, also the Loudness Meters window's right-click menu.
pub const LOUDNESS: &[M] = {
    use crate::engine::loudness::Mode as Md;
    use super::loudness::LoudCmd as L;
    &[
        C("&Reset Clip", Loudness(L::ResetClip)),
        C("Reset Meterin&g Engine", Loudness(L::ResetEngine)),
        S,
        C("EB&U R 128 Mode", Loudness(L::Mode(Md::Ebu))),
        C("&ATSC A 85 Mode", Loudness(L::Mode(Md::Atsc))),
        S,
        C("True Peak &Blocking Filter", Loudness(L::BlockingFilter)),
        Sub(
            "&True Peak Range",
            &[
                C("-12 to 0 dB", Loudness(L::Range(0))),
                C("-24 to 0 dB", Loudness(L::Range(1))),
                C("-42 to 0 dB", Loudness(L::Range(2))),
                C("-60 to 0 dB", Loudness(L::Range(3))),
                C("-78 to 0 dB", Loudness(L::Range(4))),
                C("-90 to 0 dB", Loudness(L::Range(5))),
                C("-120 to 0 dB", Loudness(L::Range(6))),
                C("-138 to 0 dB", Loudness(L::Range(7))),
            ],
        ),
        Sub(
            "Loudness S&cale",
            &[C("&EBU +9", Loudness(L::Wide(false))), C("E&BU +18", Loudness(L::Wide(true))), S, C("&Absolute (-23 LUFS)", Loudness(L::Absolute))],
        ),
        S,
        C("Show True P&eak Meter", Loudness(L::ShowTruePeak)),
        C("&Show Labels", Loudness(L::Labels)),
        C("Hold Pea&ks", Loudness(L::HoldPeaks)),
        C("Hold &Valleys", Loudness(L::HoldValleys)),
    ]
};

pub const OPTIONS: &[M] = &[
    C("&Quantize to Frames", Quantize),
    S,
    C("&Enable Snapping", Snapping),
    C("&Snap to Grid", SnapGrid),
    C("S&nap to Markers", SnapMarkers),
    C("Snap to All Even&ts", SnapAllEvents),
    S,
    Sub("Gr&id Spacing", GRID_SPACING),
    Sub("Ruler &Format", RULER_MENU),
    S,
    C("&Automatic Crossfades", AutoCrossfade),
    C("Q&uickfade Audio Edits", Quickfade),
    C("Audio Follows Video Velocit&y", AudioFollowsVelocity),
    C("Auto &Ripple", AutoRipple),
    Sub(
        "&Ripple",
        &[
            C("Auto &Ripple", AutoRipple),
            S,
            C("Affected &Tracks", RippleMode(RippleMode::Affected)),
            C("Affected Tracks, &Bus Tracks, Markers, and Regions", RippleMode(RippleMode::AffectedMarkers)),
            C("Affected Tracks, &Markers, and Regions", RippleMode(RippleMode::AffectedMarkersOnly)),
            C("&All Tracks, Markers, and Regions", RippleMode(RippleMode::All)),
        ],
    ),
    C("Lock En&velopes to Events", LockEnvelopes),
    C("I&gnore Event Grouping", IgnoreGrouping),
    C("Slip All Ta&kes", SlipAllTakes),
    S,
    C("&Loop Playback", Loop),
    C("Metr&onome", Metronome),
    Sub("&Loudness Meters", LOUDNESS),
    S,
    C("&Bypass All Audio FX", BypassAudioFx),
    S,
    C("&Mute All Audio", MuteAllAudio),
    C("Mute All Vi&deo", MuteAllVideo),
    S,
    Sub(
        "Time&code",
        &[C("&Generate MIDI Timecode", MidiTimecode), C("Generate &MIDI Clock", MidiClock), C("&Trigger from MIDI Timecode", MidiTrigger)],
    ),
    C("E&xternal Control", ExternalControl),
    S,
    C("Customize &Toolbar...", CustomizeToolbar),
    C("Customize Timeline Toolbar...", CustomizeTimelineToolbar),
    C("Customize &Keyboard...", CustomizeKeyboard),
    C("&Preferences...", Preferences),
    C("Export Preferences...", ExportPrefs),
    C("Import Preferences...", ImportPrefs),
];

pub const HELP: &[M] = &[
    C("&Contents and Index", Help),
    C("What's &This?", WhatsThis),
    C("&Keyboard Shortcuts", KeyboardShortcuts),
    C("Unfinished &Features", UnfinishedFeatures),
    // VEGAS's built-in interactive tutorials; the documentation (Help > Contents and Index) stands in for them.
    X("&Show Me How...", Fixed("no interactive tutorials in Milan Pro: the documentation opens from Help > Contents and Index")),
    S,
    C("Check for &Updates...", CheckForUpdates),
    C("Create &Diagnostic Report...", DiagnosticReport),
    C("&Roll Back to Previous Version...", RollBack),
    C("Download User Manual", UserManual),
    S,
    C("About Milan Pro...", About),
];

/// The menu bar's menus, for the Unfinished Features list and the tests.
pub const MENUS: [(&str, &[M]); 7] =
    [("&File", FILE), ("&Edit", EDIT), ("&View", VIEW), ("&Insert", INSERT), ("&Tools", TOOLS), ("&Options", OPTIONS), ("&Help", HELP)];

/// The commands of the `C` rows of `items`, submenus included.
pub fn commands(items: &[M], out: &mut Vec<Command>) {
    for item in items {
        match item {
            C(_, c) => out.push(*c),
            Sub(_, items) | Inline(items) => commands(items, out),
            _ => {}
        }
    }
}

/// R15: the commands Customize Keyboard lists, named as VEGAS names them: by menu path ("Edit.Undo", the
/// first row that sends a command), then the context menus' ("Video event.Properties"), then the keymap's other rows.
pub fn named_commands() -> Vec<(String, Command)> {
    fn clean(label: &str) -> String {
        keymap::mnemonic(label).0.trim_end_matches("...").to_string()
    }
    fn walk(items: &[M], path: &str, out: &mut Vec<(String, Command)>) {
        for item in items {
            match item {
                C(l, c) if !out.iter().any(|o| o.1 == *c) => out.push((format!("{path}.{}", clean(l)), *c)),
                Sub(l, items) => walk(items, &format!("{path}.{}", clean(l)), out),
                Inline(items) => walk(items, path, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for (menu, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
        walk(items, &clean(menu), &mut out);
    }
    for r in keymap::TABLE {
        if !out.iter().any(|o| o.1 == r.0) {
            out.push((r.1.to_string(), r.0));
        }
    }
    // R60: the script menu's scripts.
    out.extend(keymap::scripts().into_iter().map(|(name, id)| (format!("Tools.Scripting.{name}"), Script(id))));
    out
}

/// Every greyed row of `items` (submenus included) as (label without '&', why), in menu order;
/// `C` rows whose command `unfinished` names. A label shown twice with the same reason is listed once.
pub fn greyed(items: &[M], out: &mut Vec<(String, Why)>) {
    for item in items {
        let row = match item {
            C(l, c) => unfinished(*c).map(|w| (*l, w)),
            X(l, w) | K(l, _, w) => Some((*l, *w)),
            Sub(_, items) | Inline(items) => {
                greyed(items, out);
                None
            }
            S | Recent | UserLayouts | Streams | Pairs | Scripts => None,
        };
        if let Some((l, w)) = row {
            let l = keymap::mnemonic(l).0;
            if !out.iter().any(|(o, ow)| *o == l && *ow == w) {
                out.push((l, w));
            }
        }
    }
}

fn bar_id() -> Id {
    Id::new("milan_menu_bar")
}

/// A bar menu or a context menu is open (keys then go to the menu, not the keymap).
pub fn any_open(ctx: &Context) -> bool {
    BarState::load(ctx, bar_id()).is_some() || ctx.is_context_menu_open()
}

/// Open top-level menu `k` (0 = File) on the next frame, as if by keyboard.
pub fn request_open(ctx: &Context, k: usize) {
    ctx.data_mut(|d| d.insert_temp(Id::new("milan_menu_request"), k));
}

/// The menu bar. Alt+letter opens a menu, F10 opens File, Left/Right move between open menus.
pub fn draw_menu_bar(ui: &mut Ui) {
    let t = theme::get();
    let ctx = ui.ctx().clone();
    let mut bar = BarState::load(&ctx, bar_id());
    let open_idx = bar.as_ref().and_then(|r| MENUS.iter().position(|(l, _)| bar_id().with(*l) == r.id));
    let mut want: Option<usize> = None;
    let kb = ctx.data(|d| d.get_temp::<bool>(kb_id())).unwrap_or(false);
    // No other Context calls inside: the input lock is the context's lock.
    ctx.input_mut(|i| {
        let alt_only = i.modifiers.alt && !i.modifiers.ctrl && !i.modifiers.shift;
        for (k, (label, _)) in MENUS.iter().enumerate() {
            if alt_only && keymap::mnemonic_key(label).is_some_and(|key| i.consume_key(Modifiers::ALT, key)) {
                want = Some(k);
            }
        }
        if i.consume_key(Modifiers::NONE, Key::F10) {
            want = Some(0);
        }
        if let Some(k) = open_idx.filter(|_| kb) {
            if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                want = Some((k + 1) % MENUS.len());
            } else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                want = Some((k + MENUS.len() - 1) % MENUS.len());
            }
        }
    });
    if let Some(k) = ctx.data_mut(|d| d.remove_temp::<usize>(Id::new("milan_menu_request"))) {
        want = Some(k.min(MENUS.len() - 1));
    }
    if want.is_some() {
        ctx.data_mut(|d| d.insert_temp(kb_id(), true));
    }

    egui::menu::bar(ui, |ui| {
        // Bar labels on the chrome row: a lit pill on hover, the selection pill with a white label while open.
        let v = ui.visuals_mut();
        v.override_text_color = Some(t.menu_text);
        v.widgets.hovered.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.open.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.active.weak_bg_fill = Color32::TRANSPARENT;
        ui.spacing_mut().button_padding = vec2(8.0, 1.0);
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(4.0);
        for (k, (label, items)) in MENUS.iter().enumerate() {
            let id = bar_id().with(*label);
            let open = bar.as_ref().is_some_and(|r| r.id == id);
            // Japanese: "ファイル(F)" with its access key underlined, "File" in small type under it (`ja`).
            let (text, at) = keymap::mnemonic(label);
            let ja = super::ja::menu(&text).map(|ja| {
                let key = at.and_then(|i| text[i..].chars().next()).map(|c| c.to_ascii_uppercase());
                (ja, key, text.clone())
            });
            let mut resp = match &ja {
                Some((ja, key, en)) => {
                    let p = ui.painter();
                    let w = p.layout_no_wrap(ja_label(ja, *key), t.font(12.0), t.menu_text).size().x;
                    let w = w.max(p.layout_no_wrap(en.clone(), t.font(9.0), t.menu_text).size().x) + 14.0;
                    ui.allocate_response(vec2(w.ceil(), ui.available_height()), Sense::click())
                }
                None => ui.add(Button::new(label_job(ui, label, t.menu_text, 0.0)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE)),
            };
            resp.id = id; // a fixed id, so Alt+letter can open the menu and `draw_menu_bar` can tell which is open
            if open || resp.hovered() {
                // Over the label (opaque), then the label again on top.
                let r = Rect::from_x_y_ranges(resp.rect.x_range(), Rangef::new(resp.rect.min.y, resp.rect.max.y));
                let p = ui.painter();
                let ink = if open {
                    super::widgets::selection_bar(p, r, t.m.r_ctl as f32);
                    p.rect_stroke(super::widgets::px(r), t.m.r_ctl as f32, Stroke::new(1.0_f32, t.lcd.outline), StrokeKind::Inside);
                    t.sel.text
                } else {
                    super::widgets::chrome(p, r, t.m.r_ctl as f32, super::widgets::Chrome::Active);
                    t.menu_text
                };
                if ja.is_none() {
                    let g = p.layout_job(label_job(ui, label, ink, 0.0));
                    p.galley((r.center() - g.size() * 0.5).round(), g, ink);
                }
            }
            if let Some((ja, key, en)) = &ja {
                let ink = if open { t.sel.text } else { t.menu_text };
                let p = ui.painter();
                let g = p.layout_no_wrap(ja_label(ja, *key), t.font(12.0), ink);
                let s = p.layout_no_wrap(en.clone(), t.font(9.0), ink);
                let r = resp.rect;
                let top = (r.center().y - (g.size().y + s.size().y - 3.0) * 0.5).round();
                let gx = (r.center().x - g.size().x * 0.5).round();
                // The access key's underline, under the letter in brackets (always shown, as Japanese Windows does).
                if let Some(k) = key {
                    let before = p.layout_no_wrap(format!("{ja}("), t.font(12.0), ink).size().x;
                    let kw = p.layout_no_wrap(k.to_string(), t.font(12.0), ink).size().x;
                    let y = top + g.size().y - 2.0;
                    p.rect_filled(Rect::from_min_size(pos2(gx + before, y), vec2(kw, 1.0)), 0.0, ink);
                }
                p.galley(pos2(gx, top), g, ink);
                p.galley(pos2((r.center().x - s.size().x * 0.5).round(), top + 13.0), s, ink);
            }
            if want == Some(k) {
                **bar = Some(MenuRoot::new(resp.rect.left_bottom(), id));
            }
            bar.bar_menu(&resp, |ui| {
                ui.set_min_width(220.0);
                show(ui, items);
                chrome::classic_popup_border(ui.painter(), ui.min_rect().expand(3.0), &t);
            });
        }
    });
    if bar.is_none() {
        ctx.data_mut(|d| d.remove::<bool>(kb_id()));
    }
    bar.store(&ctx, bar_id());
}

/// Show `add` as `resp`'s right-click menu in the menu popup style.
pub fn context(resp: &Response, add: impl FnOnce(&mut Ui)) {
    let t = theme::get();
    chrome::with_menu_style(&resp.ctx, &t, || {
        resp.context_menu(|ui| {
            ui.set_min_width(200.0);
            add(ui)
        })
    });
}

/// Open the context menu owned by `owner` at `pos` (for right-clicks a child widget swallowed), and show it.
pub fn context_at(owner: &Response, open_at: Option<Pos2>, add: impl FnOnce(&mut Ui)) {
    let ctx = &owner.ctx;
    let id = Id::new("__egui::context_menu");
    let mut bs = BarState::load(ctx, id);
    if let Some(p) = open_at {
        **bs = Some(MenuRoot::new(p, owner.id));
    } else if let Some(root) = bs.as_ref().filter(|r| r.id == owner.id) {
        // Same outside-click rule as egui's own context menus.
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !root.menu_state.read().area_contains(p)));
        if outside {
            **bs = None;
        }
    }
    let t = theme::get();
    chrome::with_menu_style(ctx, &t, || {
        bs.show(owner, |ui| {
            ui.set_min_width(200.0);
            add(ui)
        })
    });
    bs.store(ctx, id);
}

/// Save to the current path, or Save As if the project has none. Ok(false): Save As was cancelled.
pub fn save(project: &mut Project) -> Result<bool, String> {
    match project.path.clone() {
        // R42: a file from a newer Milan Pro is never written over by this build: Save becomes Save As.
        Some(path) if !project.read_only => save_to(project, &path),
        _ => save_as(project),
    }
}

pub fn save_as(project: &mut Project) -> Result<bool, String> {
    let picked = rfd::FileDialog::new().add_filter("Milan Pro Project", &["mnle"]).set_file_name(format!("{}.mnle", project.name)).save_file();
    picked.map_or(Ok(false), |path| save_to(project, &path))
}

fn save_to(project: &mut Project, path: &std::path::Path) -> Result<bool, String> {
    project.save(path).map(|_| true).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn add_marker(project: &mut Project, history: &mut History) {
    history.push(project.clone());
    let c = theme::get().marker_flag;
    project.timeline.markers.push(crate::project::Marker {
        position: project.timeline.cursor_position,
        name: format!("Marker {}", project.timeline.markers.len() + 1),
        color: [c.r(), c.g(), c.b()],
    });
    project.mark_modified();
}

/// Pick media files (File › Import › Media, the Project Media toolbar); the app probes them in the background (R38:
/// after asking about numbered still sequences) and adds the results when they arrive.
pub fn pick_media() -> Option<Vec<std::path::PathBuf>> {
    use crate::media::{AUDIO_EXTS, IMAGE_EXTS, PROJECT_EXTS, VIDEO_EXTS};
    rfd::FileDialog::new()
        .add_filter("All Media", &[VIDEO_EXTS, AUDIO_EXTS, IMAGE_EXTS, PROJECT_EXTS].concat())
        .add_filter("Video", VIDEO_EXTS)
        .add_filter("Audio", AUDIO_EXTS)
        .add_filter("Images", IMAGE_EXTS)
        .add_filter("Milan Pro Projects (nested)", PROJECT_EXTS)
        .add_filter("All files", &["*"])
        .pick_files()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_ripple_and_tool_items_follow_the_state() {
        let mut st = CmdState { n_sel: 2, ..Default::default() };
        assert!(st.enabled(Group) && !st.enabled(RemoveFromGroup) && !st.enabled(SelectGroup));
        st.in_group = true;
        assert!(st.enabled(RemoveFromGroup) && st.enabled(ClearGroup));
        assert!(!st.enabled(RippleAffected) && !st.enabled(RippleAll));
        st.last_edit = true;
        assert!(st.enabled(RippleAffected) && st.enabled(RippleBus));
        assert_eq!(st.checked(AutoRipple), Some(false));
        st.auto_ripple = true;
        assert_eq!(st.checked(AutoRipple), Some(true));
        assert_eq!(st.checked(RippleMode(RippleMode::Affected)), Some(true));
        assert_eq!(st.checked(NormalTool), Some(true));
        st.tool = EditTool::Selection;
        assert_eq!((st.checked(NormalTool), st.checked(Tool(EditTool::Selection))), (Some(false), Some(true)));
        assert!(st.enabled(Tool(EditTool::Envelope)) && st.enabled(Tool(EditTool::Slip)) && st.enabled(Tool(EditTool::Stretch)));
    }

    #[test]
    fn event_switches_follow_the_focus_event() {
        let mut st = CmdState::default();
        assert!(!st.enabled(EventReverse) && !st.enabled(EventMute));
        st.clip = true;
        assert!(st.enabled(EventReverse) && st.enabled(EventMute));
        assert_eq!(st.checked(EventMute), Some(false));
        st.clip_muted = true;
        assert_eq!((st.checked(EventMute), st.checked(EventReverse)), (Some(true), None));
        // Take items: Rename and Properties need an event, the rest an event with takes.
        assert!(
            st.enabled(RenameEvent)
                && st.enabled(EventProperties)
                && !st.enabled(NextTake)
                && !st.enabled(DeleteActiveTake)
                && !st.enabled(DeleteTake)
        );
        st.takes = true;
        assert!(
            st.enabled(NextTake) && st.enabled(PrevTake) && st.enabled(ChooseActiveTake) && st.enabled(DeleteActiveTake) && st.enabled(DeleteTake)
        );
        // Pan/Crop and Event FX need a video event, Track Motion and Track FX a video track; Video Output FX nothing.
        assert!(!st.enabled(EventPanCrop) && !st.enabled(TrackMotion) && !st.enabled(VideoEventFx) && !st.enabled(TrackFx));
        assert!(st.enabled(VideoOutputFx));
        (st.video_clip, st.video_track_focus) = (true, true);
        assert!(st.enabled(EventPanCrop) && st.enabled(TrackMotion) && st.enabled(VideoEventFx) && st.enabled(TrackFx));
        // Audio Event FX needs an audio event (also beside a video one: a grouped pair); Track FX an audio track. (R18b:
        // Set Default Track Properties works on the video track too.)
        assert!(!st.enabled(AudioEventFx) && !st.enabled(AudioTrackFx) && st.enabled(DefaultTrackFx));
        (st.audio_clip, st.audio_track_focus) = (true, true);
        assert!(st.enabled(AudioEventFx) && st.enabled(AudioTrackFx) && st.enabled(DefaultTrackFx));
        assert_eq!(st.checked(BypassAudioFx), Some(false));
        st.bypass_audio_fx = true;
        assert!(st.enabled(BypassAudioFx) && st.checked(BypassAudioFx) == Some(true));
    }

    /// R1: the snapping switches and the Grid Spacing / Ruler Format radios follow the state.
    #[test]
    fn grid_and_ruler_items_follow_the_state() {
        let mut st = CmdState::default();
        assert_eq!((st.checked(SnapGrid), st.checked(SnapAllEvents)), (Some(false), Some(false)));
        assert_eq!(st.checked(SetGrid(GridSpacing::RulerMarks)), Some(true));
        assert_eq!(st.checked(SetRuler(RulerFormat::TimeFrames)), Some(true));
        (st.snap_grid, st.grid, st.ruler) = (true, GridSpacing::Note(8, true), RulerFormat::MeasuresBeats);
        assert_eq!(
            (st.checked(SnapGrid), st.checked(SetGrid(GridSpacing::Note(8, true))), st.checked(SetGrid(GridSpacing::Note(8, false)))),
            (Some(true), Some(true), Some(false))
        );
        assert_eq!((st.checked(SetRuler(RulerFormat::MeasuresBeats)), st.checked(SetRuler(RulerFormat::TimeFrames))), (Some(true), Some(false)));
        for c in [GoTo, GridLeft, GridRight, SnapGrid, SnapAllEvents, SetTimeAtCursor, ProjectTempo, SetGrid(GridSpacing::Frames)] {
            assert!(st.enabled(c) && unfinished(c).is_none(), "{c:?}");
        }
        let mut cmds = Vec::new();
        commands(GRID_SPACING, &mut cmds);
        commands(RULER_FORMATS, &mut cmds);
        assert_eq!(cmds.len(), 14 + 15);
    }

    /// R2: the navigation, selection, nudge and zoom commands work; the ones that act on events, tracks or the clipboard
    /// wait for them, and Exit Edit Mode for edge-trimming mode.
    #[test]
    fn navigation_selection_nudge_and_zoom_commands_work() {
        let r2 = [
            CursorToPlayhead,
            JogLeft,
            JogRight,
            SelectToNextMarker,
            SelectLoopRegion,
            RestoreSelection,
            SelPrevEvent,
            SelNextEvent,
            SelectEventStart,
            SelectEventEnd,
            ExpandedEdit,
            ExitEditMode,
            PasteRepeat,
            MuteExclusive,
            SoloExclusive,
            ToggleListFocus,
            ZoomFramePerThumb,
            WaveZoomIn,
            WaveZoomOut,
            PreviewAtCursor,
            NudgeFrameLeft,
            NudgeFrameRight,
            NudgePixelLeft,
            NudgePixelRight,
            NudgeTrackUp,
            NudgeTrackDown,
            SelectAfterCursor,
            SelectEventsToEnd,
            MuteAllAudio,
            MuteAllVideo,
        ];
        let mut st = CmdState { any_tracks: true, ..Default::default() };
        for c in r2 {
            assert!(unfinished(c).is_none(), "{c:?}");
        }
        for c in [NudgeFrameLeft, SelNextEvent, SelectEventStart, ExpandedEdit, SelectEventsToEnd, PasteRepeat, MuteExclusive, ExitEditMode] {
            assert!(!st.enabled(c), "{c:?} needs a selection");
        }
        (st.n_sel, st.clip, st.clipboard, st.tracks_sel, st.edge_mode) = (1, true, true, true, true);
        assert!(r2.iter().all(|c| st.enabled(*c)));
        assert_eq!((st.checked(MuteAllAudio), st.checked(MuteAllVideo)), (Some(false), Some(false)));
        st.mute_video = true;
        assert_eq!(st.checked(MuteAllVideo), Some(true));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R2")), "{rows:?}");
    }

    /// R5: Mute / Solo Track Group work once a selected track is in a group; nothing in the menus waits on R5 any more.
    #[test]
    fn track_group_commands_work() {
        let mut st = CmdState { tracks_sel: true, ..Default::default() };
        for c in [GroupMute, GroupSolo] {
            assert!(unfinished(c).is_none() && !st.enabled(c), "{c:?}");
        }
        st.track_group = true;
        assert!(st.enabled(GroupMute) && st.enabled(GroupSolo));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R5")), "{rows:?}");
    }

    /// R8a: Insert › Audio Bus and Audio Assignable FX work; Remove Assignable FX once there is a chain; nothing in the
    /// menus waits on R8a any more (Audio Input Bus is input monitoring: R9).
    #[test]
    fn bus_commands_work() {
        let mut st = CmdState::default();
        for c in [InsertAudioBus, InsertAssignableFx, RemoveAssignableFx] {
            assert!(unfinished(c).is_none(), "{c:?}");
        }
        assert!(st.enabled(InsertAudioBus) && st.enabled(InsertAssignableFx) && !st.enabled(RemoveAssignableFx));
        st.assignable_fx = true;
        assert!(st.enabled(RemoveAssignableFx));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R8a")), "{rows:?}");
    }

    /// R12: Render to New Track, the Render Queue and the Batch Render / Render Audio Tracks scripts work, and nothing
    /// in the menus waits on R12 any more.
    #[test]
    fn render_queue_commands_work() {
        let st = CmdState::default();
        for c in [RenderAs, RenderToNewTrack, RenderQueue, BatchRender, RenderAudioTracks] {
            assert!(unfinished(c).is_none() && st.enabled(c), "{c:?}");
        }
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R12")), "{rows:?}");
        let mut cmds = Vec::new();
        commands(TOOLS, &mut cmds);
        assert!([RenderToNewTrack, RenderQueue, BatchRender, RenderAudioTracks].iter().all(|c| cmds.contains(c)));
    }

    /// R16c: the Loudness Meters window, Generate Loudness Log and every Options › Loudness Meters row work, their marks
    /// follow the options, and nothing in the menus waits on R16c any more.
    #[test]
    fn loudness_meter_commands_work() {
        use super::super::loudness::LoudCmd as L;
        let mut cmds = Vec::new();
        commands(LOUDNESS, &mut cmds);
        assert_eq!(cmds.len(), 20);
        cmds.extend([Window(Panel::LoudnessMeters), GenerateLoudnessLog]);
        let mut st = CmdState::default();
        for c in &cmds {
            assert!(unfinished(*c).is_none() && st.enabled(*c), "{c:?}");
        }
        assert_eq!(
            (st.checked(Loudness(L::Range(3))), st.checked(Loudness(L::Wide(false))), st.checked(Loudness(L::HoldPeaks))),
            (Some(true), Some(true), Some(false))
        );
        st.loudness.apply(L::Mode(crate::engine::loudness::Mode::Atsc));
        assert_eq!((st.checked(Loudness(L::Mode(crate::engine::loudness::Mode::Ebu))), st.checked(Loudness(L::ResetClip))), (Some(false), None));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R16c")), "{rows:?}");
        let mut tools = Vec::new();
        commands(TOOLS, &mut tools);
        commands(OPTIONS, &mut tools);
        assert!(tools.contains(&GenerateLoudnessLog) && tools.contains(&Loudness(L::ResetEngine)));
    }

    /// R31: View › Window › Plug-In Manager (Ctrl+Alt+1) works with its check mark, and nothing in the menus waits on
    /// R31 any more.
    #[test]
    fn plugin_manager_works() {
        let c = Window(Panel::PluginManager);
        let mut st = CmdState::default();
        assert!(unfinished(c).is_none() && st.enabled(c) && st.checked(c) == Some(false));
        st.open_panels.push(Panel::PluginManager);
        assert_eq!(st.checked(c), Some(true));
        assert_eq!(keymap::default_keys(c), ["Ctrl+Alt+1"]);
        let mut cmds = Vec::new();
        commands(WINDOWS, &mut cmds);
        assert!(cmds.contains(&c));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R31")), "{rows:?}");
        let src = include_str!("dialogs/prefs.rs");
        assert!(!src.contains(&format!("Later(\"R3{}\")", 1)), "nothing in Preferences waits on R31");
    }

    /// R6a: Tools › Rebuild Offline Nested Audio works, and nothing in the menus waits on R6a any more.
    #[test]
    fn rebuild_nested_audio_works() {
        assert!(unfinished(RebuildNestedAudio).is_none() && CmdState::default().enabled(RebuildNestedAudio));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R6a")), "{rows:?}");
        let mut tools = Vec::new();
        commands(TOOLS, &mut tools);
        assert!(tools.contains(&RebuildNestedAudio));
    }

    /// R6b: Create / Open Nested Timeline, Open Parent Timeline and Edit Source Project work when they can, and nothing
    /// in the menus (Project Media's included) waits on R6b any more.
    #[test]
    fn nested_timeline_commands_work() {
        let off = CmdState::default();
        let on = CmdState { n_sel: 1, nested_clip: true, nested_parent: true, ..CmdState::default() };
        for c in [NestedCreate, NestedOpen, NestedParent] {
            assert!(unfinished(c).is_none() && !off.enabled(c) && on.enabled(c), "{c:?}");
        }
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        for items in crate::ui::media_panel::ITEM_MENUS {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R6b")), "{rows:?}");
        let mut tools = Vec::new();
        commands(TOOLS, &mut tools);
        assert_eq!(tools.iter().filter(|c| **c == NestedOpen).count(), 2, "Tools › Edit Source Project and Tools › Audio › Edit Source Project");
    }

    /// R17a: Tools › Multicamera › Synchronize ... work with two or more events selected, and nothing in the menus (Project
    /// Media's included) waits on R17a any more.
    #[test]
    fn synchronize_commands_work() {
        let (one, two) = (CmdState { n_sel: 1, ..CmdState::default() }, CmdState { n_sel: 2, ..CmdState::default() });
        for c in [Synchronize(By::Audio), Synchronize(By::Timecode), Synchronize(By::Date)] {
            assert!(unfinished(c).is_none() && !one.enabled(c) && two.enabled(c), "{c:?}");
        }
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        for items in crate::ui::media_panel::ITEM_MENUS {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R17a")), "{rows:?}");
        let mut tools = Vec::new();
        commands(TOOLS, &mut tools);
        assert!(tools.contains(&Synchronize(By::Audio)) && tools.contains(&Synchronize(By::Date)));
    }

    /// R17b: Tools › Multicamera's items work when they can, the switches show their state, and nothing in the menus
    /// waits on R17b any more.
    #[test]
    fn multicamera_commands_work() {
        let off = CmdState::default();
        let on = CmdState {
            multicam_create: true,
            multicam_track: true,
            multicam: true,
            multicam_audio: true,
            multicam_full: true,
            ..CmdState::default()
        };
        for c in [MulticamCreate, MulticamExpand, MulticamTake(1, false)] {
            assert!(unfinished(c).is_none() && !off.enabled(c) && on.enabled(c), "{c:?}");
        }
        for c in [Multicam, MulticamAudio, MulticamFullFrame] {
            assert!(unfinished(c).is_none() && off.enabled(c) && off.checked(c) == Some(false) && on.checked(c) == Some(true), "{c:?}");
        }
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R17b")), "{rows:?}");
        let mut tools = Vec::new();
        commands(TOOLS, &mut tools);
        assert!([MulticamCreate, MulticamExpand, Multicam, MulticamAudio, MulticamFullFrame].iter().all(|c| tools.contains(c)));
    }

    /// R18a: its commands work when they can (Smart Split with an event and a time selection, the audio
    /// editor with an audio event, a CD track region over a time selection), the switches show their state, and nothing
    /// in the menus waits on R18a any more.
    #[test]
    fn r18a_commands_work() {
        let off = CmdState::default();
        let on = CmdState {
            clip: true,
            audio_clip: true,
            selection: true,
            media_markers: true,
            marker_labels: true,
            event_length: true,
            metronome: true,
            ..off.clone()
        };
        for c in [SmartSplit, OpenInAudioEditor, OpenCopyInAudioEditor, CdTrack] {
            assert!(unfinished(c).is_none() && !off.enabled(c) && on.enabled(c), "{c:?}");
        }
        for c in [InsertCommand, CdIndex, RebuildPeaks, ContextMenu] {
            assert!(unfinished(c).is_none() && off.enabled(c), "{c:?}");
        }
        for c in [MediaMarkers, MarkerLabels, EventLength, Metronome] {
            assert!(off.enabled(c) && off.checked(c) == Some(false) && on.checked(c) == Some(true), "{c:?}");
        }
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R18a")), "{rows:?}");
        let mut all = Vec::new();
        for (_, items) in MENUS {
            commands(items, &mut all);
        }
        assert!(
            [
                SmartSplit,
                InsertCommand,
                CdTrack,
                CdIndex,
                OpenInAudioEditor,
                OpenCopyInAudioEditor,
                MediaMarkers,
                MarkerLabels,
                EventLength,
                Metronome,
                RebuildPeaks
            ]
            .iter()
            .all(|c| all.contains(c))
        );
    }

    /// R18b: its commands work when they can (the adjustment items, an Adjustment Event on a focus video
    /// track, an audio transition on selected audio, Set Default Track Properties on either kind of track, Cut and Copy
    /// over a time selection), and nothing in the menus waits on R18b any more.
    #[test]
    fn r18b_commands_work() {
        let v23 = CmdState::default();
        for c in [InsertAdjustmentTrack, InsertAdjustmentEvent, InsertSlideshow, InsertAudioTransition, InsertTime, ResizeGenerated, DefaultTrackFx] {
            assert!(unfinished(c).is_none(), "{c:?}");
        }
        assert!(v23.enabled(InsertAdjustmentTrack) && v23.enabled(InsertSlideshow));
        assert!(!v23.enabled(InsertAdjustmentEvent) && CmdState { video_track_focus: true, ..v23.clone() }.enabled(InsertAdjustmentEvent));
        assert!(!v23.enabled(InsertAudioTransition) && CmdState { audio_clip: true, ..v23.clone() }.enabled(InsertAudioTransition));
        assert!(v23.enabled(InsertTime) && v23.enabled(ResizeGenerated) && !v23.enabled(DefaultTrackFx));
        assert!(CmdState { video_track_focus: true, ..v23.clone() }.enabled(DefaultTrackFx));
        assert!(
            !v23.enabled(Cut)
                && !v23.enabled(Copy)
                && CmdState { selection: true, ..v23.clone() }.enabled(Cut)
                && CmdState { selection: true, ..v23.clone() }.enabled(Copy)
        );
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R18b")), "{rows:?}");
        let (mut insert, mut tools) = (Vec::new(), Vec::new());
        commands(INSERT, &mut insert);
        commands(TOOLS, &mut tools);
        assert!(
            [InsertAdjustmentTrack, InsertAdjustmentEvent, InsertSlideshow, InsertAudioTransition, InsertTime].iter().all(|c| insert.contains(c))
                && tools.contains(&ResizeGenerated)
        );
    }

    /// R18b ends tier 2: no control anywhere still waits on a batch of tiers 0-2 (R0-R18b, as docs/REMAINING.md §5.1
    /// lists them); what those batches did not build was re-assigned there to a later batch. Test code is left out.
    #[test]
    fn no_control_waits_on_tiers_0_to_2() {
        let doc = include_str!("../../docs/REMAINING.md");
        let done: Vec<&str> = doc
            .lines()
            .filter(|l| ["| 0 |", "| 1 |", "| 2 |"].iter().any(|t| l.starts_with(t)))
            .flat_map(|l| l.rsplit('|').nth(1).unwrap_or("").split(',').map(str::trim))
            .collect();
        assert!(done.contains(&"R0") && done.contains(&"R4b") && done.contains(&"R18b") && done.len() > 25, "{done:?}");
        // R50: the app and the crates of the workspace.
        let mut files = vec![
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/crates")),
        ];
        let mut bad = Vec::new();
        while let Some(p) = files.pop() {
            if p.is_dir() {
                files.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if p.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap();
            let src = &src[..src.find("\nmod tests").unwrap_or(src.len())];
            for (at, _) in src.match_indices("Later(\"") {
                let arg = &src[at + 7..];
                let arg = &arg[..arg.find('"').unwrap()];
                if done.contains(&arg) {
                    bad.push(format!("{}: Later({arg})", p.display()));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// R9: Insert › Audio Input Bus works, and nothing in the menus waits on R9 any more.
    #[test]
    fn input_bus_command_works() {
        assert!(unfinished(InsertInputBus).is_none() && CmdState::default().enabled(InsertInputBus));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R9")), "{rows:?}");
    }

    /// R8b: the Mixing Console, Audio Bus Tracks, Dim master, Audio Properties (Master Bus Properties) and the fourth
    /// ripple mode work; nothing in the menus waits on R8b any more.
    #[test]
    fn mixer_bus_track_and_dim_commands_work() {
        let mut st = CmdState::default();
        for c in [
            Window(Panel::MixingConsole),
            BusTracks,
            DimMaster,
            AudioProperties,
            RippleMode(RippleMode::AffectedMarkersOnly),
            OutputMeters,
            VerticalMeters,
            MeterWidth(2),
        ] {
            assert!(unfinished(c).is_none() && st.enabled(c), "{c:?}");
        }
        assert!(unfinished(RippleMarkers).is_none() && !st.enabled(RippleMarkers));
        st.last_edit = true;
        assert!(st.enabled(RippleMarkers));
        assert_eq!((st.checked(BusTracks), st.checked(DimMaster), st.checked(Window(Panel::MixingConsole))), (Some(false), Some(false), Some(false)));
        assert_eq!((st.checked(OutputMeters), st.checked(MeterWidth(0)), st.checked(MeterWidth(1))), (Some(false), Some(true), Some(false)));
        (st.bus_tracks, st.dim, st.open_panels) = (true, true, vec![Panel::MixingConsole]);
        assert_eq!((st.checked(BusTracks), st.checked(DimMaster), st.checked(Window(Panel::MixingConsole))), (Some(true), Some(true), Some(true)));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R8b")), "{rows:?}");
    }

    /// VEGAS names the preferred audio editor in the Open in / Open Copy in items; until one is chosen they say Audio
    /// Editor. An '&' in the name is shown, not a mnemonic.
    #[test]
    fn audio_editor_items_name_the_editor() {
        let mut st = CmdState::default();
        assert_eq!(st.label("&Open in Audio Editor", OpenInAudioEditor), "&Open in Audio Editor");
        st.audio_editor = Some("Sound Forge".into());
        assert_eq!(st.label("&Open in Audio Editor", OpenInAudioEditor), "&Open in Sound Forge");
        assert_eq!(st.label("Open Copy in Audio Editor", OpenCopyInAudioEditor), "Open Copy in Sound Forge");
        assert_eq!(st.label("&Cut", Cut), "&Cut");
        st.audio_editor = Some("A&B".into());
        assert_eq!(st.label("Open in Audio Editor", OpenInAudioEditor), "Open in A&&B");
    }

    /// R3a: the Loop switch, empty events, subclips, attribute paste and the group commands work, each once there is
    /// something to act on; nothing in the menus waits on R3a any more.
    #[test]
    fn loop_empty_subclip_attribute_and_group_commands_work() {
        let r3a = [EventLoop, InsertEmptyEvent, CreateSubclip, PasteAttributes, PasteAttributesSelect, GroupCut, GroupCopy, GroupDelete];
        let mut st = CmdState::default();
        for c in r3a {
            assert!(unfinished(c).is_none() && !st.enabled(c), "{c:?}");
        }
        st.clip = true;
        assert!(st.enabled(EventLoop) && st.enabled(CreateSubclip) && !st.enabled(PasteAttributes));
        assert_eq!(st.checked(EventLoop), Some(false));
        st.clip_looping = true;
        assert_eq!(st.checked(EventLoop), Some(true));
        (st.clipboard, st.n_sel, st.selection, st.in_group) = (true, 1, true, true);
        assert!(r3a.iter().all(|c| st.enabled(*c)));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R3a")), "{rows:?}");
    }

    /// R3b: the audio and video event switches, resample radios, Channels and Stream follow the focus events and wait
    /// for an event of their kind; Quickfade is an option; nothing in the menus waits on R3b any more.
    #[test]
    fn event_switches_channels_streams_and_quickfade_work() {
        let r3b = [
            EventSwitch(Switch::Invert),
            EventSwitch(Switch::Normalize),
            EventSwitch(Switch::AutoNormalize),
            EventSwitch(Switch::KeepAspect),
            EventSwitch(Switch::ReduceFlicker),
            SetResample(None),
            SetResample(Some(Resample::OpticalFlow)),
            SetChannels(ChannelMap::Swap),
            SetStream(0),
            Quickfade,
        ];
        let mut st = CmdState::default();
        for c in r3b {
            assert!(unfinished(c).is_none(), "{c:?}");
            assert_eq!(st.enabled(c), c == Quickfade, "{c:?}");
        }
        st.audio_clip = true;
        assert!(
            st.enabled(EventSwitch(Switch::Normalize)) && st.enabled(SetChannels(ChannelMap::Both)) && !st.enabled(EventSwitch(Switch::KeepAspect))
        );
        (st.video_clip, st.clip, st.streams) = (true, true, 2);
        assert!(r3b.iter().all(|c| st.enabled(*c)) && !st.enabled(SetStream(2)));
        (st.switches, st.resample, st.channels, st.stream, st.quickfade) =
            (vec![Switch::KeepAspect], Some(Resample::Force), ChannelMap::LeftOnly, 1, true);
        assert_eq!((st.checked(EventSwitch(Switch::KeepAspect)), st.checked(EventSwitch(Switch::Invert))), (Some(true), Some(false)));
        assert_eq!((st.checked(SetResample(None)), st.checked(SetResample(Some(Resample::Force)))), (Some(false), Some(true)));
        assert_eq!(
            (st.checked(SetChannels(ChannelMap::LeftOnly)), st.checked(SetStream(1)), st.checked(Quickfade)),
            (Some(true), Some(true), Some(true))
        );
        // R4b: Audio Follows Video Velocity is an option, off until the project turns it on.
        assert!(st.enabled(AudioFollowsVelocity) && st.checked(AudioFollowsVelocity) == Some(false));
        st.audio_follows_velocity = true;
        assert_eq!(st.checked(AudioFollowsVelocity), Some(true));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R3b")), "{rows:?}");
    }

    /// R4a: the video envelope rows, the event Velocity, Freeze Frame and Transition Progress items and the View ›
    /// Envelopes filters work; nothing in the menus waits on R4a any more.
    #[test]
    fn velocity_progress_fade_and_envelope_view_items_work() {
        let r4a = [ToggleVideoEnvelope(EnvKind::Mute), ToggleVideoEnvelope(EnvKind::FadeToColor), EventVelocity, FreezeFrame, TransitionProgress];
        let mut st = CmdState::default();
        for c in r4a {
            assert!(unfinished(c).is_none() && !st.enabled(c), "{c:?}");
        }
        assert!(st.enabled(ViewEnvelope(EnvView::Velocity)) && st.checked(ViewEnvelope(EnvView::Velocity)) == Some(true));
        st.hidden_envs = EnvView::bits(&[EnvView::Velocity, EnvView::AudioMute]);
        assert_eq!((st.checked(ViewEnvelope(EnvView::Velocity)), st.checked(ViewEnvelope(EnvView::VideoMute))), (Some(false), Some(true)));
        // Audio Mute and video Track Mute are told apart.
        (st.audio_track_focus, st.focus_envs) = (true, vec![EnvKind::Mute]);
        assert!(st.enabled(ToggleEnvelope(EnvKind::Mute)) && !st.enabled(ToggleVideoEnvelope(EnvKind::Mute)));
        assert_eq!((st.checked(ToggleEnvelope(EnvKind::Mute)), st.checked(ToggleVideoEnvelope(EnvKind::Mute))), (Some(true), Some(false)));
        (st.video_track_focus, st.video_clip, st.velocity) = (true, true, true);
        assert!(st.enabled(ToggleVideoEnvelope(EnvKind::FadeToColor)) && st.enabled(FreezeFrame) && !st.enabled(TransitionProgress));
        assert_eq!(st.checked(EventVelocity), Some(true));
        st.transition = true;
        assert!(st.enabled(TransitionProgress) && st.checked(TransitionProgress) == Some(false));
        let mut rows = Vec::new();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            greyed(items, &mut rows);
        }
        assert!(!rows.iter().any(|(_, w)| *w == Later("R4a")), "{rows:?}");
    }

    #[test]
    fn record_and_arm_follow_the_armed_tracks() {
        let mut st = CmdState::default();
        assert!(!st.enabled(Record) && !st.enabled(Arm));
        st.audio_track_focus = true;
        assert!(st.enabled(Arm) && st.checked(Arm) == Some(false) && !st.enabled(Record));
        (st.armed, st.any_armed) = (true, true);
        assert!(st.enabled(Record) && st.checked(Arm) == Some(true));
        // While recording, Ctrl+R stops it and arming is fixed.
        (st.recording, st.any_armed) = (true, false);
        assert!(st.enabled(Record) && !st.enabled(Arm));
    }

    #[test]
    fn user_layout_slots_follow_the_saved_ones() {
        let mut st = CmdState::default();
        assert!(!st.enabled(LayoutUser(3)) && st.enabled(SaveLayoutUser(3)) && st.enabled(SaveLayout) && st.enabled(SaveLayoutAs));
        st.layouts[3] = Some("Edit".into());
        assert!(st.enabled(LayoutUser(3)) && !st.enabled(LayoutUser(4)) && !st.enabled(LayoutUser(10)));
        // The bullet follows the current layout: Default until a slot is loaded or saved.
        st.layout = Some(LayoutRef::Builtin(crate::ui::dock::Builtin::Default));
        assert_eq!((st.checked(LayoutDefault), st.checked(LayoutUser(3))), (Some(true), Some(false)));
        st.layout = Some(LayoutRef::User(3));
        assert_eq!((st.checked(LayoutDefault), st.checked(LayoutUser(3)), st.checked(LayoutUser(4))), (Some(false), Some(true), Some(false)));
        assert!(st.enabled(Window(Panel::ColorGrading)) && st.enabled(LayoutTimelineTop));
        // R13: the built-in layouts are radios too, with the four dock areas and Source / Timeline Top.
        st.layout = Some(LayoutRef::Builtin(crate::ui::dock::Builtin::AudioMixing));
        assert_eq!((st.checked(LayoutAudio), st.checked(LayoutDefault), st.checked(LayoutUser(3))), (Some(true), Some(false), Some(false)));
        assert!(st.enabled(RightDock) && st.enabled(ToggleDocks) && st.enabled(ReloadLayout) && st.enabled(LayoutSource));
    }

    /// R0: a command that stays greyed out with everything selected says why, and a command labelled unfinished is
    /// never live (the batch that builds it removes the label).
    #[test]
    fn every_greyed_command_says_why() {
        let everything = CmdState {
            can_undo: true,
            can_redo: true,
            clip: true,
            video_clip: true,
            audio_clip: true,
            takes: true,
            n_sel: 2,
            any_tracks: true,
            tracks_sel: true,
            track_group: true,
            list_focus: true,
            clipboard: true,
            selection: true,
            in_group: true,
            last_edit: true,
            auto_ripple: true,
            audio_track_focus: true,
            video_track_focus: true,
            any_armed: true,
            edge_mode: true,
            transition: true,
            assignable_fx: true,
            nested_clip: true,
            nested_parent: true,
            multicam_create: true,
            multicam_track: true,
            multicam: true,
            rollback: true,
            audio_streams: 3,
            pairs: 3,
            subtitle_tracks: true,
            named_regions: true,
            recent: vec!["p.mnle".into(); 10],
            layouts: std::array::from_fn(|_| Some("L".into())),
            // R57.
            media_fx: true,
            parent_media: true,
            sound_clip: true,
            previewing: true,
            // R59.
            audio_events: true,
            cd_layout: true,
            ..Default::default()
        };
        let mut cmds: Vec<Command> = keymap::TABLE.iter().map(|r| r.0).collect();
        for (_, items) in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS) {
            commands(items, &mut cmds);
        }
        assert!(cmds.len() > 250);
        for c in cmds {
            let live = everything.enabled(c);
            assert_eq!(live, unfinished(c).is_none(), "{c:?}: live {live}, reason {:?}", unfinished(c));
        }
        // Every greyed menu row has a reason by construction (`X`, `K` carry one); the list has them all.
        let mut rows = Vec::new();
        greyed(MENUS[5].1, &mut rows);
        // R58 built Slip All Takes and the rest of the event long tail: nothing waits on it any more.
        assert!(!rows.iter().any(|(l, w)| l == "Slip All Takes" || *w == NotPlanned("R58")), "{rows:?}");
        // R59 built Options › External Control, the last of the Options menu's long tail.
        assert!(!rows.iter().any(|(_, w)| matches!(w, NotPlanned(_))), "{rows:?}");
        // R57 built the media long tail (Media FX, the preview bus, Broadcast Wave import...): no menu greys any of it.
        let mut all = Vec::new();
        for items in MENUS.iter().chain(crate::ui::timeline::CONTEXT_MENUS).map(|m| m.1).chain(crate::ui::media_panel::ITEM_MENUS.iter().copied()) {
            greyed(items, &mut all);
        }
        assert!(!all.iter().any(|(_, w)| *w == NotPlanned("R57")) && all.iter().any(|(_, w)| *w == NotPlanned("R59")), "{all:?}");
        // R59 (branch wip-r59b) built View › Window › Device Explorer, Dashboard and Text to Speech: none is greyed.
        assert!(!all.iter().any(|(l, _)| ["Device Exp&lorer", "Dashboard", "Text to Speech", "Text to Speech..."].contains(&l.as_str())), "{all:?}");
        assert!([DeviceExplorer, Dashboard, TextToSpeech].into_iter().all(|c| unfinished(c).is_none() && everything.enabled(c)));
        // R45b built Tools › Clean Project Media and R59 Options › External Control: neither is greyed.
        assert!(!all.iter().any(|(l, w)| l.contains("Clean Project Media") || l.contains("xternal Control") || *w == Later("R45b")), "{all:?}");
        assert!([CleanProjectMedia, ExternalControl].into_iter().all(|c| unfinished(c).is_none() && everything.enabled(c)));
        // R60 built Tools › Scripting (Run Script..., Rescan Script Menu Folder and the script menu).
        assert!(!all.iter().any(|(l, w)| *w == NotPlanned("R60") || l.contains("Script")), "{all:?}");
        // R18a built the Metronome and the other commands it named: nothing waits on it any more.
        assert!(!rows.iter().any(|(l, w)| l == "Metronome" || *w == Later("R18a")), "{rows:?}");
        // R1 built snapping, the grid and the ruler formats: nothing in the menus waits on it any more.
        assert!(!rows.iter().any(|(l, w)| l.contains("Grid") || l.contains("SMPTE") || *w == Later("R1")), "{rows:?}");
    }

    /// Every `Later` and `NotPlanned` in the source names a batch heading of docs/REMAINING.md (`NotPlanned` only the
    /// R57-R60 long tail), and `Fixed` texts are lowercase phrases.
    #[test]
    fn every_reason_names_a_batch_of_remaining_md() {
        let doc = include_str!("../../docs/REMAINING.md");
        // R50: the app and the crates of the workspace.
        let mut files = vec![
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/crates")),
        ];
        let mut found = 0;
        while let Some(p) = files.pop() {
            if p.is_dir() {
                files.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if p.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap();
            for kind in ["Later", "NotPlanned", "Fixed"] {
                let open = format!("{kind}(\"");
                for (at, _) in src.match_indices(&open) {
                    let arg = &src[at + open.len()..];
                    let arg = &arg[..arg.find('"').unwrap()];
                    let long_tail = ["R57", "R58", "R59", "R60"].contains(&arg);
                    match kind {
                        "Later" => assert!(!long_tail && doc.contains(&format!("\n### {arg}:")), "{}: Later({arg})", p.display()),
                        "NotPlanned" => assert!(long_tail, "{}: NotPlanned({arg})", p.display()),
                        _ => assert!(arg.starts_with(|c: char| c.is_ascii_lowercase()), "{}: Fixed({arg})", p.display()),
                    }
                    found += 1;
                }
            }
        }
        // R49 settled about ten Later("R49") rows, 14.14 five NotPlanned("R57") ones, R58 its 23 NotPlanned("R58") ones,
        // R57 the rest of its own (about 25), R60 its two (the script menu's empty row added one Fixed): 76 then. R59
        // built its Audio CD and MIDI rows (four menu rows, the time display's three and its fixed radio, Add as CD Track,
        // Project Properties' Audio CD page): 67 then. R40b's Master display and R45b's Clean Project Media were the last
        // two Later rows, and R59 built External Control (its Options row and its Preferences page): 62 then.
        assert!(found > 58, "{found}");
    }

    /// R15: menus show the user's keys, and Customize Keyboard names commands by menu path.
    #[test]
    fn menu_shortcut_text_follows_the_overrides() {
        let named = named_commands();
        let path = |c| named.iter().find(|n| n.1 == c).map(|n| n.0.as_str());
        assert_eq!(path(CustomizeKeyboard), Some("Options.Customize Keyboard"));
        assert_eq!(path(Window(Panel::ColorGrading)), Some("View.Window.Color Grading"));
        assert_eq!(path(ShuttlePause), Some("Shuttle pause"), "keymap rows outside the menus by their names");
        // Preferences has no default key, so no other test sees this one.
        assert_eq!(keymap::shortcut_text(Preferences), "");
        let ov = keymap::Overrides::from([(keymap::name(Preferences), vec!["Ctrl+Alt+F9".to_string()])]);
        keymap::set_overrides(&ov);
        let mine = keymap::shortcut_text(Preferences);
        keymap::set_overrides(&keymap::Overrides::new());
        assert_eq!(mine, "Ctrl+Alt+F9");
        assert_eq!(keymap::shortcut_text(Preferences), "");
        // R60: a script of the script menu is named by its menu path and takes keys like any command.
        keymap::set_scripts(vec![("Fade & Go".into(), 7)]);
        let named = named_commands();
        let ov = keymap::Overrides::from([(keymap::name(Script(7)), vec!["Ctrl+Alt+F8".to_string()])]);
        keymap::set_overrides(&ov);
        let key = keymap::shortcut_text(Script(7));
        keymap::set_scripts(Vec::new());
        keymap::set_overrides(&keymap::Overrides::new());
        assert_eq!(named.iter().find(|n| n.1 == Script(7)).map(|n| n.0.as_str()), Some("Tools.Scripting.Fade & Go"));
        assert_eq!((key.as_str(), keymap::shortcut_text(Script(7)).as_str()), ("Ctrl+Alt+F8", ""));
    }

    /// A save that cannot write (missing or read-only folder) comes back as an error for the status bar, and the
    /// project stays modified so the save prompt keeps its New/Open/Exit from discarding it.
    #[test]
    fn failed_save_is_an_error() {
        let mut p = crate::project::Project::new("t");
        p.mark_modified();
        p.path = Some(std::env::temp_dir().join("milan-no-such-dir-7f3a").join("p.mnle"));
        let e = super::save(&mut p).unwrap_err();
        assert!(e.contains("p.mnle") && p.modified, "{e}");
    }
}
