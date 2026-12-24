//! File › Properties (§5.15.1 Project Properties), applied through undo history, and the app preferences file
//! (%APPDATA%\MilanPro\prefs.json).
use eframe::egui::{self, Ui};
use crate::ui::widgets;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use crate::history::History;
use crate::project::{AudioQuality, BusMode, Project, ProjectSettings};
use crate::ui::dialogs;
use crate::ui::dock::Layout;
use crate::ui::menus::{Fixed, NotPlanned, Why};

/// Per-user app preferences. Unknown or missing fields fall back to defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Preferences › Display › Track Colors (sRGB); None = the default palette.
    pub track_colors: Option<[[u8; 3]; 8]>,
    /// The Start dialog at startup.
    pub show_welcome: bool,
    /// Preferences › General: "Show splash screen at startup" (`ui::splash`).
    pub show_splash: bool,
    /// Recently used project list (most recent first) and its length.
    pub recent: Vec<String>,
    pub recent_max: usize,
    /// Preferences › General: "Check for updates automatically" (on startup).
    pub auto_update: bool,
    /// R43: Preferences › General: autosave on, every `autosave_minutes` (1-60; VEGAS's 2), keeping `autosave_keep`
    /// copies per project (1-20).
    pub autosave_on: bool,
    pub autosave_minutes: u32,
    pub autosave_keep: u32,
    /// R44: Preferences › Update: the log level ("error" ... "trace"), "crash reports leave out file names and paths",
    /// and the crash report last offered at startup (so it is offered once).
    pub log_level: String,
    pub crash_privacy: bool,
    pub crash_seen: Option<String>,
    /// R46: Preferences › Update: the channel (Stable, or Preview with pre-releases) and whether the current version's
    /// installer is kept in `%LOCALAPPDATA%\MilanPro\updates\previous\` before an update, for Help › Roll Back.
    pub update_channel: crate::updater::Channel,
    pub keep_previous: bool,
    /// Version the user chose "Skip this version" for; the automatic check ignores it.
    pub skipped_update: Option<String>,
    /// Options › Quantize to Frames: moves, trims and pastes land on frame boundaries.
    pub quantize: bool,
    /// Preferences › Editing: "New still image length (seconds)" for stills added to the timeline.
    pub still_len: f64,
    /// R38: the "Open still image sequence" box as last answered (VEGAS keeps it in its Open dialog).
    pub still_sequence: bool,
    /// Options › Automatic Crossfades: overlapping events on a track crossfade.
    pub auto_crossfade: bool,
    /// Options › Quickfade Audio Edits: a 10 ms fade at audio event edges without one, in playback and render.
    pub quickfade: bool,
    /// Options › Snap to Grid, Snap to All Events (event edges on every track, not only the dragged event's own)
    /// and Grid Spacing.
    pub snap_grid: bool,
    pub snap_all: bool,
    pub grid: crate::project::GridSpacing,
    /// Options › Auto Ripple and its mode.
    pub auto_ripple: bool,
    pub ripple_mode: crate::edit::RippleMode,
    /// Options › Ignore Event Grouping.
    pub ignore_grouping: bool,
    /// View › Show Envelopes: track envelopes are drawn and editable.
    pub show_envelopes: bool,
    /// View › Audio / Video Envelopes: the kinds turned off (every kind shows by default).
    pub hidden_envelopes: Vec<EnvView>,
    /// Options › Lock Envelopes to Events: envelope points move with the events over them.
    pub lock_envelopes: bool,
    /// Preferences › Video: create video proxies for 4K, HEVC and AV1 media as it is imported.
    pub auto_proxy: bool,
    /// Preferences › Video: the compositing-mode lists also offer Milan Pro's blend modes VEGAS has not (off).
    pub extra_blend_modes: bool,
    /// R21a: Preferences › Video › "GPU acceleration of video processing": "" the best adapter (automatic; the CPU
    /// when there is none), `engine::gpu::OFF`, or an adapter's name.
    pub gpu: String,
    /// R6b: Preferences › General: the timeline shows the projects above a nested timeline as a breadcrumb (off: VEGAS
    /// shows only the nested timeline's name, in the title bar).
    pub nested_breadcrumb: bool,
    /// View › Video Bus Track.
    pub video_bus: bool,
    /// R8b: View › Audio Bus Tracks, and the Mixing Console's layout.
    pub bus_tracks: bool,
    /// R8c: View › Show OFX Effect Envelopes (Beta, VEGAS 23): video track FX keys are drawn as envelopes (off, as in VEGAS).
    pub ofx_envelopes: bool,
    pub console: crate::ui::ConsolePrefs,
    /// R8b: the audio track header's Show Output Meters, Use Vertical Meters and Channel Width (0-2) for its meter.
    pub output_meters: bool,
    pub vertical_meters: bool,
    pub meter_width: u8,
    /// Plug-in chooser favourites (plug-in ids).
    pub fx_favorites: Vec<String>,
    /// Preferences › Editing: "Cut-to-overlap conversion" length (seconds) a transition dropped on a cut makes.
    pub cut_overlap: f64,
    /// Preferences › Editing: "Cursor preview duration (seconds)", what Preview at Cursor plays around the cursor.
    pub cursor_preview: f64,
    /// The FX chain new audio tracks start with (Set Default Track Properties); None = gate, EQ and compressor.
    pub default_track_fx: Option<Vec<crate::project::Fx>>,
    /// R18b: what new video tracks start with (video track Set Default Track Properties).
    pub default_video_track: crate::project::VideoDefaults,
    /// What new audio tracks start with besides their FX (audio track Set Default Track Properties).
    pub default_audio_track: crate::project::AudioDefaults,
    /// Preferences › Audio Device: the recording input (device name; None = the Windows default) and the recording
    /// latency offset, how many milliseconds earlier recorded events are placed.
    pub record_input: Option<String>,
    pub record_offset_ms: f64,
    /// R9: Preferences › Audio Device: the audio device type, the playback device (None = the Windows default) and the
    /// buffer size in frames (0 = the device's default).
    pub device_type: crate::audio::DeviceType,
    pub playback_device: Option<String>,
    pub buffer_frames: u32,
    /// Window layouts by `layout_key`: the last layout ("last") and user slots 0-9 ("3"). Entries that do not parse
    /// are dropped, so a bad one never costs the rest of the preferences; 0.8.0's per-look keys are carried over
    /// (`migrate_look_keys`).
    #[serde(deserialize_with = "lenient_layouts")]
    pub layouts: BTreeMap<String, Layout>,
    /// R11: the user's render templates (Customize Template › Save), the favourite templates' names and the names of
    /// the templates last rendered with (most recent first).
    pub render_templates: Vec<crate::render::Template>,
    pub render_favorites: Vec<String>,
    pub render_recent: Vec<String>,
    /// R12: Render Options › Render in the background: Render closes the dialog and the render runs while editing
    /// goes on (progress in the status bar). Off, as VEGAS renders with a progress dialog.
    pub render_background: bool,
    /// R13: Preferences › Display: "Automatically hide docking area" (an area opens while the pointer is over its
    /// edge) and "Position tabs at top of docked windows"; both off, as in VEGAS.
    pub auto_hide_docks: bool,
    pub tabs_on_top: bool,
    /// R14: Preferences › Display › "Allow floating windows to dock (hold Ctrl to override)"; None = the default (on,
    /// as VEGAS 23's install has it).
    pub float_dock: Option<bool>,
    /// R14: Preferences › Preview Device (Windows Graphics Card): the display (`\\.\DISPLAY2`; None = the first one that
    /// is not the primary), "Scale output to fit display" (on since 0.20.1: the whole picture fills the display,
    /// letterboxed; off shows one project pixel per display pixel), "Display frames in Video Preview window during
    /// playback" (on) and "Use project output rotation setting" (on). The fit setting is stored under a new name, so
    /// preferences saved with the old 1:1 default open fitted.
    pub ext_display: Option<String>,
    #[serde(rename = "ext_fit_display")]
    pub ext_fit: bool,
    pub ext_in_window: bool,
    pub ext_rotate: bool,
    /// R15: Options › Customize Keyboard: the commands whose keys the user changed (`keymap::Overrides`; 0.8.0 kept
    /// them per look, `lenient_keys`), and the keyboard map last chosen (None = [Default]; maps are .ini files in
    /// `keyboard_dir`).
    #[serde(deserialize_with = "lenient_keys")]
    pub keys: crate::ui::keymap::Overrides,
    pub key_map: Option<String>,
    /// R15: Options › Customize Toolbar / Customize Timeline Toolbar: a bar's buttons by `toolbar::Bar::key`
    /// ("toolbar"); a bar not listed has its default buttons.
    #[serde(deserialize_with = "lenient_toolbars")]
    pub toolbars: BTreeMap<String, Vec<String>>,
    /// R16b: the Video Scopes window's scopes, their settings and Update Scopes while Playing.
    pub scopes: crate::ui::ScopePrefs,
    /// R16c: Options › Loudness Meters, and Preferences › Audio › "Open editor when Tools › Generate Loudness Log makes a
    /// new log".
    pub loudness: crate::ui::LoudPrefs,
    /// R17b: Tools › Multicamera › Edit Multicamera Audio with Video (a take choice also switches the multicamera audio)
    /// and Show Full Frame in External Monitor; both off, as in VEGAS.
    pub multicam_audio: bool,
    pub multicam_full: bool,
    /// R18a: Preferences › Audio › "Preferred audio editor" (Tools › Open in Audio Editor); None = not chosen yet.
    pub audio_editor: Option<PathBuf>,
    /// R18a: Options › Metronome; View › Event Media Markers › Show Markers and Show Marker Labels; View › Event Length
    /// (VEGAS 23). All off, as in VEGAS.
    pub metronome: bool,
    pub media_markers: bool,
    pub marker_labels: bool,
    pub event_length: bool,
    /// R58: Options › Slip All Takes (off, as in VEGAS); the time display's Text Color and Background Color (None:
    /// Default).
    pub slip_all_takes: bool,
    pub time_display_colors: [Option<[u8; 3]>; 2],
    /// R57: Auto Preview of Project Media (off) and of the Explorer (on, as VEGAS ships them): a click on a file plays
    /// it on the preview bus; View › Mixer Preview Fader (off) and the preview fader's level (linear, 0 dB); the
    /// Explorer's Favorites; the Trimmer's Show Video in Preview and Loop Playback (both off).
    pub auto_preview: [bool; 2],
    pub preview_fader: bool,
    pub preview_gain: f32,
    pub explorer_favorites: Vec<PathBuf>,
    pub trimmer_video: bool,
    pub trimmer_loop: bool,
    /// R31: the OFX plug-in folders the user added and the plug-ins turned off in the Plug-In Manager.
    pub ofx: crate::engine::ofx::OfxPrefs,
    /// Overlay packs: Preferences › General › the library folder (None = Documents\Milan Pro\Overlay Packs), and the
    /// Overlays window was put once beside Media Generators in the saved last layout.
    pub overlay_library: Option<PathBuf>,
    pub overlays_placed: bool,
    /// R22: Preferences › Video › "Video decode acceleration": "" Automatic (heavy sources on the hwaccel that measured
    /// fastest), `engine::hw::OFF`, or a hwaccel ("d3d11va", "cuda", "qsv"); and the "Encode device" Render As
    /// hardware templates use: "" Automatic (the first that passed), `OFF`, or a device ("nvenc", "qsv", "amf", "mf").
    pub hw_decode: String,
    pub hw_encode: String,
    /// R23: Preferences › Video › "Dynamic RAM Preview max (MB)" (VEGAS's default 200), the disk frame cache for heavy
    /// sources' decoded frames in MB (Milan Pro's own; 0 = off), the prerendered files folder (None =
    /// %LOCALAPPDATA%\MilanPro\prerender) and the template Selectively Prerender Video last used.
    pub ram_preview_mb: u32,
    pub disk_cache_mb: u32,
    pub prerender_folder: Option<PathBuf>,
    pub prerender_template: Option<String>,
    /// R48: View › Interface Scale in percent (100-200); None = Auto, the display's own scale.
    pub ui_scale: Option<u16>,
    /// R49: Preferences › General: "Automatically open last project on startup" (off, as in VEGAS) and the temporary
    /// files folder (None = Windows' %TEMP%; a change takes effect at the next start).
    pub open_last: bool,
    pub temp_folder: Option<PathBuf>,
    /// R49: Project Properties › "Start all new projects with these settings" (None = the built-in defaults).
    pub new_project: Option<ProjectSettings>,
    /// R49: Preferences › Audio › "Normalize peak level (dB)" (VEGAS's -0.1).
    pub normalize_peak_db: f32,
    /// 14.14: Preferences › Audio › "Measure the loudness of imported media" (on): the background analysis.
    pub analyze_loudness: bool,
    /// 14.14: the Detect Scenes dialog's threshold (percent), as last used.
    pub scene_threshold: f32,
    /// R49: the track headers' Edit Visible Button Set (VEGAS 19 on).
    pub header_buttons: HeaderButtons,
    /// R49: Preferences › Display › Envelope Colors and Snap Colors the user changed (by `theme::ENVELOPE_TYPES` /
    /// `SNAP_TYPES` name, sRGB) and Icon color strength (percent; VEGAS's 75 is the icons as drawn).
    pub envelope_colors: BTreeMap<String, [u8; 3]>,
    pub snap_colors: BTreeMap<String, [u8; 3]>,
    pub icon_strength: u8,
    /// R59: Preferences › CD Settings; Preferences › MIDI and › Sync with Options › Timecode's three switches; what the
    /// time display shows (its menu's Time at Cursor, MIDI Timecode In / Out, MIDI Clock Out).
    pub cd: CdPrefs,
    pub midi: crate::engine::midi::MidiPrefs,
    pub time_shown: TimeShown,
    /// R59: Preferences › External Control & Automation (the Mackie Control surface) and Options › External Control.
    pub control: crate::engine::mcu::ControlPrefs,
    /// R16a (2026-12-01 sweep): Edit Details' column arrangement per view and its saved column presets.
    pub edit_details: crate::ui::ColumnPrefs,
}

/// R59: Preferences › CD Settings. Burning: the write speed (CD "x"; 0 = the drive's fastest), buffer underrun
/// protection (on), and whether Track-at-Once closes the disc (on: CD players read only closed discs); the gap Add as
/// CD Track leaves after the layout (VEGAS's 2 s). The drives last used to burn (IMAPI2's id) and to extract ("D:").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CdPrefs {
    pub write_speed: u32,
    pub underrun_protection: bool,
    pub close_disc: bool,
    pub track_gap: f64,
    pub burn_drive: Option<String>,
    pub extract_drive: Option<String>,
}

impl Default for CdPrefs {
    fn default() -> Self {
        Self { write_speed: 0, underrun_protection: true, close_disc: true, track_gap: 2.0, burn_drive: None, extract_drive: None }
    }
}

impl CdPrefs {
    /// The burn's options.
    pub fn burn_opts(&self) -> crate::engine::cd::drive::BurnOpts {
        crate::engine::cd::drive::BurnOpts { speed: self.write_speed, underrun_protection: self.underrun_protection, close_disc: self.close_disc }
    }
}

/// R59: what the time display shows (its right-click menu's radio rows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeShown {
    #[default]
    Cursor,
    MidiIn,
    MidiOut,
    ClockOut,
}

/// R49: the buttons a track header hides (keys of `dialogs::button_set::VIDEO` / `AUDIO`); they stay in its More menu.
/// Nothing hidden is VEGAS's default set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeaderButtons {
    pub video_hidden: Vec<String>,
    pub audio_hidden: Vec<String>,
}

impl HeaderButtons {
    pub fn hidden(&self, video: bool) -> &[String] {
        if video { &self.video_hidden } else { &self.audio_hidden }
    }

    pub fn hides(&self, video: bool, key: &str) -> bool {
        self.hidden(video).iter().any(|k| k == key)
    }
}

/// R49: the marker an exported preferences file carries (Import Preferences refuses files without it).
const EXPORT_MARK: &str = "milan_pro_preferences";

/// R49: Windows' temporary folder as Milan Pro found it at startup (before Preferences › General moved TMP and TEMP).
static SYSTEM_TEMP: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn remember_system_temp() {
    let _ = SYSTEM_TEMP.set(std::env::temp_dir());
}

pub fn system_temp() -> PathBuf {
    SYSTEM_TEMP.get().cloned().unwrap_or_else(std::env::temp_dir)
}

/// R15: where Customize Keyboard keeps keyboard maps (%APPDATA%\MilanPro\Keyboard), as VEGAS keeps its .ini maps in
/// its AppData folder.
pub fn keyboard_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("MilanPro").join("Keyboard"))
}

/// A row of View › Audio Envelopes and Video Envelopes: one kind of envelope (or the video Track Keyframes row) the
/// timeline can hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnvView {
    AudioMute,
    AudioVolume,
    AudioPan,
    VideoMute,
    CompositeLevel,
    FadeToColor,
    TrackKeyframes,
    Velocity,
    TransitionProgress,
    /// The Video Bus Track's Motion Blur Amount and Video Supersampling.
    MotionBlur,
    Supersampling,
}

/// R8c: in the timeline's View › Envelopes mask, not a row but View › Show OFX Effect Envelopes (set when on).
pub const OFX_SHOWN: u16 = 1 << 15;

impl EnvView {
    /// The row that shows envelope `kind` on a video (or audio) track or its events.
    pub fn of(kind: crate::project::EnvKind, video: bool) -> Option<Self> {
        use crate::project::EnvKind::*;
        Some(match (kind, video) {
            (Mute, false) => EnvView::AudioMute,
            (Volume, false) => EnvView::AudioVolume,
            (Pan, false) => EnvView::AudioPan,
            (Mute, true) => EnvView::VideoMute,
            (CompositeLevel, true) => EnvView::CompositeLevel,
            (FadeToColor, true) => EnvView::FadeToColor,
            (Velocity, true) => EnvView::Velocity,
            (TransitionProgress, true) => EnvView::TransitionProgress,
            (MotionBlur, true) => EnvView::MotionBlur,
            (Supersampling, true) => EnvView::Supersampling,
            _ => return None,
        })
    }

    /// Its bit in a set of hidden rows (`ui::EditOpts::hidden_envs`).
    pub fn bit(self) -> u16 {
        1 << self as u16
    }

    /// The set of `views` as bits.
    pub fn bits(views: &[EnvView]) -> u16 {
        views.iter().fold(0, |m, v| m | v.bit())
    }
}

/// Key of a saved layout or toolbar: `slot` is "last", a user slot number, "toolbar" or "timeline_toolbar".
pub fn layout_key(slot: impl std::fmt::Display) -> String {
    slot.to_string()
}

/// Preferences saved by 0.8.0 and earlier kept layouts and toolbars per look ("c2006:last", "vp23:3", "vp16:toolbar"):
/// each slot takes the key without a look if there is one, else the one of the default look ("c2006:"), else VEGAS
/// 23's ("vp23:", the same layout structure). VEGAS 16's ("vp16:", one docking area) are dropped.
pub fn migrate_look_keys<V>(m: BTreeMap<String, V>) -> BTreeMap<String, V> {
    let rank = |k: &str| match k.split_once(':') {
        None => Some((0, k.to_string())),
        Some(("c2006", s)) => Some((1, s.to_string())),
        Some(("vp23", s)) => Some((2, s.to_string())),
        Some(_) => None,
    };
    let mut best: BTreeMap<String, (u8, V)> = BTreeMap::new();
    for (k, v) in m {
        let Some((r, slot)) = rank(&k) else { continue };
        if best.get(&slot).is_none_or(|b| r < b.0) {
            best.insert(slot, (r, v));
        }
    }
    best.into_iter().map(|(k, (_, v))| (k, v)).collect()
}

/// The layouts to save: those on `disk` (another window may have saved some), with this window's `changed` keys
/// taken from `mine` (a changed key `mine` lacks was deleted: Organize Layouts).
pub fn merge_layouts(disk: BTreeMap<String, Layout>, mut mine: BTreeMap<String, Layout>, changed: &BTreeSet<String>) -> BTreeMap<String, Layout> {
    let mut out = disk;
    for k in changed {
        match mine.remove(k) {
            Some(l) => out.insert(k.clone(), l),
            None => out.remove(k),
        };
    }
    out
}

fn lenient_layouts<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Layout>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Object(m) => migrate_look_keys(m.into_iter().filter_map(|(k, v)| Some((k, serde_json::from_value(v).ok()?))).collect()),
        _ => BTreeMap::new(),
    })
}

fn lenient_toolbars<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Vec<String>>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Object(m) => migrate_look_keys(m.into_iter().filter_map(|(k, v)| Some((k, serde_json::from_value(v).ok()?))).collect()),
        _ => BTreeMap::new(),
    })
}

/// The Customize Keyboard keys: 0.8.0 saved them per look ({"vp23": {...}, "vp16": {...}}; the VEGAS 23 ones are the
/// keys the default look used), later builds flat ({"Split": ["S"]}). Entries that do not parse are dropped.
fn lenient_keys<'de, D: serde::Deserializer<'de>>(d: D) -> Result<crate::ui::keymap::Overrides, D::Error> {
    use serde_json::Value;
    let Value::Object(m) = Value::deserialize(d)? else { return Ok(Default::default()) };
    let flat = |m: serde_json::Map<String, Value>| m.into_iter().filter_map(|(k, v)| Some((k, serde_json::from_value(v).ok()?))).collect();
    if m.values().any(Value::is_object) {
        return Ok(match m.into_iter().find(|(k, _)| k == "vp23") {
            Some((_, Value::Object(v))) => flat(v),
            _ => Default::default(),
        });
    }
    Ok(flat(m))
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            track_colors: None,
            show_welcome: true,
            show_splash: true,
            recent: Vec::new(),
            recent_max: 4,
            auto_update: true,
            autosave_on: true,
            autosave_minutes: 2,
            autosave_keep: 5,
            log_level: "info".into(),
            crash_privacy: false,
            crash_seen: None,
            update_channel: Default::default(),
            keep_previous: false,
            skipped_update: None,
            quantize: true,
            still_len: 5.0,
            still_sequence: false,
            auto_crossfade: true,
            quickfade: true,
            snap_grid: false,
            snap_all: false,
            grid: crate::project::GridSpacing::RulerMarks,
            auto_ripple: false,
            ripple_mode: crate::edit::RippleMode::Affected,
            ignore_grouping: false,
            show_envelopes: true,
            hidden_envelopes: Vec::new(),
            lock_envelopes: true,
            auto_proxy: false,
            extra_blend_modes: false,
            gpu: String::new(),
            nested_breadcrumb: false,
            video_bus: false,
            bus_tracks: false,
            ofx_envelopes: false,
            console: Default::default(),
            output_meters: true,
            vertical_meters: true,
            meter_width: 1,
            fx_favorites: Vec::new(),
            cut_overlap: 1.0,
            cursor_preview: 3.0,
            default_track_fx: None,
            default_video_track: Default::default(),
            default_audio_track: Default::default(),
            record_input: None,
            record_offset_ms: 0.0,
            device_type: crate::audio::DeviceType::SoundMapper,
            playback_device: None,
            buffer_frames: 0,
            layouts: BTreeMap::new(),
            render_templates: Vec::new(),
            render_favorites: Vec::new(),
            render_recent: Vec::new(),
            render_background: false,
            auto_hide_docks: false,
            tabs_on_top: false,
            float_dock: None,
            ext_display: None,
            ext_fit: true,
            ext_in_window: true,
            ext_rotate: true,
            keys: BTreeMap::new(),
            key_map: None,
            toolbars: BTreeMap::new(),
            scopes: Default::default(),
            loudness: Default::default(),
            multicam_audio: false,
            multicam_full: false,
            audio_editor: None,
            metronome: false,
            media_markers: false,
            marker_labels: false,
            event_length: false,
            slip_all_takes: false,
            time_display_colors: [None, None],
            auto_preview: [false, true],
            preview_fader: false,
            preview_gain: 1.0,
            explorer_favorites: Vec::new(),
            trimmer_video: false,
            trimmer_loop: false,
            ofx: Default::default(),
            overlay_library: None,
            overlays_placed: false,
            hw_decode: String::new(),
            hw_encode: String::new(),
            ram_preview_mb: 200,
            disk_cache_mb: 0,
            prerender_folder: None,
            prerender_template: None,
            ui_scale: None,
            open_last: false,
            temp_folder: None,
            new_project: None,
            normalize_peak_db: crate::edit::NORMALIZE_PEAK_DB,
            analyze_loudness: true,
            scene_threshold: crate::ui::dialogs::SCENE_THRESHOLD,
            header_buttons: HeaderButtons::default(),
            envelope_colors: BTreeMap::new(),
            snap_colors: BTreeMap::new(),
            icon_strength: 75,
            cd: CdPrefs::default(),
            midi: Default::default(),
            time_shown: TimeShown::Cursor,
            control: Default::default(),
            edit_details: Default::default(),
        }
    }
}

impl Prefs {
    /// R43: the autosave interval in minutes, 0 when off.
    pub fn autosave_minutes(&self) -> u32 {
        if self.autosave_on { self.autosave_minutes.clamp(1, 60) } else { 0 }
    }

    /// R14: a floating window moved over the docking areas docks (Ctrl inverts it).
    pub fn float_dock(&self) -> bool {
        self.float_dock.unwrap_or(true)
    }

    /// R9: the output device these preferences choose.
    pub fn device(&self) -> crate::audio::DeviceConfig {
        crate::audio::DeviceConfig { kind: self.device_type, device: self.playback_device.clone(), buffer: self.buffer_frames }
    }

    /// %APPDATA%\MilanPro\prefs.json, or (R49) prefs.json in `MILAN_APPDATA`, the test folder the harness and the
    /// tests use, so they never touch the user's file.
    fn path() -> Option<PathBuf> {
        if let Some(d) = std::env::var_os("MILAN_APPDATA").filter(|d| !d.is_empty()) {
            return Some(PathBuf::from(d).join("prefs.json"));
        }
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join("MilanPro").join("prefs.json"))
    }

    /// R49: Options › Export Preferences: every preference, as JSON with a marker, written whole (a temporary file
    /// renamed over `path`).
    pub fn export(&self, path: &std::path::Path) -> std::io::Result<()> {
        let mut v = serde_json::to_value(self)?;
        if let serde_json::Value::Object(m) = &mut v {
            m.insert(EXPORT_MARK.into(), serde_json::Value::from(env!("CARGO_PKG_VERSION")));
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let res = std::fs::write(&tmp, serde_json::to_string_pretty(&v)?).and_then(|_| std::fs::rename(&tmp, path));
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res
    }

    /// R49: Options › Import Preferences: the preferences of an exported file (a field this build cannot read takes
    /// its default alone, as when loading prefs.json); an error for a file that is not one.
    pub fn import(path: &std::path::Path) -> Result<Prefs, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| "it is not a preferences file".to_string())?;
        if v.get(EXPORT_MARK).is_none() {
            return Err("it is not a Milan Pro preferences file (Options > Export Preferences writes them)".into());
        }
        Self::parse(Ok(text)).ok_or_else(|| "it could not be read".into())
    }

    /// R49: the project to open at startup: with "Automatically open last project on startup", the most recent one if
    /// it is still there (`exists`); never in the harness or when the command line names one.
    pub fn startup_project(&self, exists: impl Fn(&std::path::Path) -> bool) -> Option<PathBuf> {
        let last = PathBuf::from(self.recent.first()?);
        (self.open_last && exists(&last)).then_some(last)
    }

    /// R44: the preferences file (for the diagnostic report).
    pub fn file() -> Option<PathBuf> {
        Self::path()
    }

    pub fn load() -> Self {
        Self::try_load().unwrap_or_default()
    }

    /// The preferences on disk; None when the file is there but cannot be read or parsed, so a read-modify-write
    /// never puts defaults over it.
    pub fn try_load() -> Option<Self> {
        Self::path().map_or(Some(Self::default()), |p| Self::parse(std::fs::read_to_string(p)))
    }

    /// A field that does not parse (a variant from a newer build, a NaN written as null) falls back to its default
    /// alone; a file that is not a JSON object at all is None.
    fn parse(file: std::io::Result<String>) -> Option<Self> {
        use serde_json::Value;
        match file {
            Ok(s) => {
                let mut v: Value = serde_json::from_str(&s).ok()?;
                // VHS (Classic) in the default track FX became the VHS plug-in, in the favourites too.
                crate::engine::plugins::mvfx::upgrade_old_vhs(&mut v);
                use crate::engine::plugins::mvfx::{OLD_VHS, VHS_PLUGIN};
                if let Some(ids) = v.get_mut("fx_favorites").and_then(Value::as_array_mut) {
                    for id in ids.iter_mut().filter(|id| id.as_str() == Some(OLD_VHS)) {
                        *id = Value::from(VHS_PLUGIN);
                    }
                    let mut seen = std::collections::HashSet::new();
                    ids.retain(|id| seen.insert(id.to_string()));
                }
                let Value::Object(fields) = v else { return None };
                let mut good = serde_json::Map::new();
                for (k, v) in fields {
                    let mut trial = good.clone();
                    trial.insert(k.clone(), v.clone());
                    if serde_json::from_value::<Self>(Value::Object(trial)).is_ok() {
                        good.insert(k, v);
                    }
                }
                serde_json::from_value(Value::Object(good)).ok()
            }
            Err(e) => (e.kind() == std::io::ErrorKind::NotFound).then(Self::default),
        }
    }

    /// An unreadable preferences file is kept as prefs.json.bad before a save writes over it.
    pub fn keep_unreadable() {
        if let Some(p) = Self::path().filter(|p| p.exists()) {
            let _ = std::fs::rename(&p, p.with_extension("json.bad"));
        }
    }

    /// The preferences to save from this window: those on `disk` (another window may have saved since), with the
    /// fields this window changed since it last read or wrote them (`seen`) taken from `self`. The recent list puts
    /// this window's new entries first over the disk's; layouts merge by the `changed` keys (`merge_layouts`).
    pub fn merged(self, disk: Prefs, seen: &Prefs, changed: &BTreeSet<String>) -> Prefs {
        use serde_json::{Value, to_value};
        let (Ok(Value::Object(mut out)), Ok(Value::Object(s)), Ok(Value::Object(m))) = (to_value(&disk), to_value(seen), to_value(&self)) else {
            return self;
        };
        for (k, v) in m {
            if s.get(&k) != Some(&v) {
                out.insert(k, v);
            }
        }
        let Ok(mut p) = serde_json::from_value::<Prefs>(Value::Object(out)) else { return self };
        p.recent = disk.recent;
        let added: Vec<&String> = self.recent.iter().take_while(|r| seen.recent.first() != Some(*r)).collect();
        for r in added.into_iter().rev() {
            p.add_recent(std::path::Path::new(r));
        }
        p.layouts = merge_layouts(disk.layouts, self.layouts, changed);
        p
    }

    /// Written to a temporary file and renamed, so another window never reads a half-written file.
    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::path() else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let res = std::fs::write(&tmp, serde_json::to_string_pretty(self)?).and_then(|_| std::fs::rename(&tmp, &path));
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res
    }

    /// Put `path` first in the recent list.
    pub fn add_recent(&mut self, path: &std::path::Path) {
        let p = path.display().to_string();
        self.recent.retain(|r| *r != p);
        self.recent.insert(0, p);
        self.recent.truncate(self.recent_max.clamp(1, 9));
    }

    /// R49: the Display page's colours for the look.
    pub fn user_colors(&self) -> crate::ui::theme::UserColors {
        crate::ui::theme::UserColors { envelopes: self.envelope_colors.clone(), snaps: self.snap_colors.clone(), icon_strength: self.icon_strength }
    }

    pub fn palette(&self) -> Option<[egui::Color32; 8]> {
        self.track_colors.map(|cs| cs.map(|[r, g, b]| egui::Color32::from_rgb(r, g, b)))
    }
}

const FRAME_RATES: [(f64, &str); 8] = [
    (23.976, "23.976 (IVTC Film)"),
    (24.0, "24.000 (Film)"),
    (25.0, "25.000 (PAL)"),
    (29.97, "29.970 (NTSC)"),
    (30.0, "30.000"),
    (50.0, "50.000 (PAL Double)"),
    (59.94, "59.940 (NTSC Double)"),
    (60.0, "60.000"),
];
const SAMPLE_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
/// Project templates: (name, width, height, fps).
const TEMPLATES: [(&str, u32, u32, f64); 9] = [
    ("HD 1080-24p (1920x1080, 23.976 fps)", 1920, 1080, 23.976),
    ("HD 1080-25p (1920x1080, 25.000 fps)", 1920, 1080, 25.0),
    ("HD 1080-30p (1920x1080, 29.970 fps)", 1920, 1080, 29.97),
    ("HD 1080-60p (1920x1080, 59.940 fps)", 1920, 1080, 59.94),
    ("HD 720-30p (1280x720, 29.970 fps)", 1280, 720, 29.97),
    ("HD 720-60p (1280x720, 59.940 fps)", 1280, 720, 59.94),
    ("UHD 2160-30p (3840x2160, 29.970 fps)", 3840, 2160, 29.97),
    ("UHD 2160-60p (3840x2160, 59.940 fps)", 3840, 2160, 59.94),
    ("Vertical 1080x1920, 29.970 fps", 1080, 1920, 29.97),
];

#[derive(Default)]
pub struct SettingsDialog {
    /// Some while the window is open: the edited copy, and the number of busses (R8a: kept on the timeline).
    draft: Option<(ProjectSettings, usize)>,
    tab: usize,
    /// R49: "Start all new projects with these settings" as the dialog opened and as it is now (None until the
    /// dialog's first frame reads it).
    start_new: Option<(bool, bool)>,
}

impl SettingsDialog {
    pub fn open(&mut self, project: &Project) {
        self.open_tab(project, 0);
    }

    /// Open on page `tab` (2: Ruler, for Set Project Tempo).
    pub fn open_tab(&mut self, project: &Project, tab: usize) {
        self.draft = Some((project.settings.clone(), project.timeline.audio.buses.len()));
        self.tab = tab;
        self.start_new = None;
    }

    pub fn is_open(&self) -> bool {
        self.draft.is_some()
    }

    /// Draws the dialog; `default`: Preferences' settings for new projects. Some(new default) when OK or Apply changed
    /// it (R49: "Start all new projects with these settings").
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        project: &mut Project,
        history: &mut History,
        default: &Option<ProjectSettings>,
    ) -> Option<Option<ProjectSettings>> {
        let Some((d, buses)) = &mut self.draft else { return None };
        let tab = &mut self.tab;
        let (was_new, start_new) = self.start_new.get_or_insert_with(|| {
            let on = default.as_ref() == Some(&project.settings);
            (on, on)
        });
        let changed = *d != project.settings || *buses != project.timeline.audio.buses.len() || *start_new != *was_new;
        let (hit, close) = dialogs::modal(ctx, "project_properties", "Project Properties", egui::vec2(427.0, 696.0), |ui| {
            let row: &[&str] = &["Video", "Audio", "Ruler", "Summary", "Audio CD", "Advanced"];
            dialogs::tabs(ui, &[row], tab);
            dialogs::page(ui, 590.0, |ui| match *tab {
                0 => video_tab(ui, d, project, start_new),
                1 => audio_tab(ui, d, buses),
                2 => ruler_tab(ui, d),
                3 => summary_tab(ui, d),
                4 => audio_cd_tab(ui, d),
                _ => advanced_tab(ui, d),
            });
            ui.add_space(8.0);
            dialogs::button_row(ui, &[("OK", true), ("Cancel", true), ("Apply", changed)])
        });
        let mut new_default = None;
        if matches!(hit, Some(0 | 2)) {
            // H.264/HEVC 4:2:0 output needs even dimensions.
            d.width &= !1;
            d.height &= !1;
            // Checked: these settings become the default; unchecked after it was: back to the built-in ones.
            let want = start_new.then(|| d.clone());
            if (*start_new || *was_new) && want != *default {
                new_default = Some(want);
            }
            *was_new = *start_new;
            let before = project.clone();
            let bus_change = crate::edit::set_bus_count(project, *buses);
            if *d != project.settings || bus_change {
                history.push(before);
                project.settings = d.clone();
                project.mark_modified();
            }
        }
        if matches!(hit, Some(0 | 1)) || close {
            self.draft = None;
        }
        new_default
    }
}

/// R59: the Audio CD page: the disc's Universal Product Code / Media Catalog Number and its first track number
/// (Tools › Burn Disc › Disc-at-Once Audio CD writes both).
fn audio_cd_tab(ui: &mut Ui, d: &mut ProjectSettings) {
    let cd = &mut d.audio_cd;
    ui.label("Universal Product Code/Media Catalog Number:");
    widgets::edit(ui, egui::TextEdit::singleline(&mut cd.upc).desired_width(200.0).char_limit(13))
        .on_hover_text("13 digits, or empty; a Disc-at-Once burn writes it as the disc's catalogue number");
    let upc_ok = cd.upc.is_empty() || (cd.upc.len() == 13 && cd.upc.chars().all(|c| c.is_ascii_digit()));
    if !upc_ok {
        ui.label(egui::RichText::new("The UPC/MCN has 13 digits.").small());
    }
    ui.add_space(6.0);
    dialogs::row(ui, "First track number on disc:", 170.0, true, |ui| widgets::spin(ui, &mut cd.first_track, 1.0, |s| s.range(1..=99)));
    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(
            "Track numbers, ISRCs, copy protection and emphasis come from the Audio CD Track Regions (View › Edit Details ›              Audio CD Track List); Track-at-Once burns number the tracks from 1 and write none of these.",
        )
        .small(),
    );
}

/// R49: VEGAS 23's Advanced page. R40b: Master display, the mastering display metadata HDR10 renders write: None, a
/// preset, or Custom (its primaries, white point and luminance range); MaxCLL and MaxFALL. 360 output is not planned.
fn advanced_tab(ui: &mut Ui, d: &mut ProjectSettings) {
    use crate::project::MasterDisplay;
    const W: f32 = 150.0;
    // Custom... chosen: its fields stay open even when the values match a preset.
    let custom_id = egui::Id::new("pp_master_custom");
    let mut custom = ui.data(|m| m.get_temp::<bool>(custom_id)).unwrap_or(false) || MasterDisplay::name(d.master_display.as_ref()) == "Custom";
    custom &= d.master_display.is_some();
    dialogs::row(ui, "Master display:", W, true, |ui| {
        let shown = if custom { "Custom" } else { MasterDisplay::name(d.master_display.as_ref()) };
        widgets::combo(ui, "pp_master_display", 200.0, shown, |ui| {
            if ui.selectable_label(d.master_display.is_none(), "None").clicked() {
                (d.master_display, custom) = (None, false);
            }
            for (name, m) in MasterDisplay::PRESETS {
                if ui.selectable_label(!custom && d.master_display == Some(m), name).clicked() {
                    (d.master_display, custom) = (Some(m), false);
                }
            }
            if ui.selectable_label(custom, "Custom...").clicked() {
                d.master_display.get_or_insert(MasterDisplay::BT2020_1000);
                custom = true;
            }
        })
        .response
        .on_hover_text("The mastering display (SMPTE ST 2086) and content light levels HDR10 renders write as static metadata");
    });
    ui.data_mut(|m| m.insert_temp(custom_id, custom));
    if let Some(m) = &mut d.master_display {
        if custom {
            for (label, v) in
                [("Red (x, y):", &mut m.red), ("Green (x, y):", &mut m.green), ("Blue (x, y):", &mut m.blue), ("White point (x, y):", &mut m.white)]
            {
                dialogs::row(ui, label, W, true, |ui| {
                    for c in v.iter_mut() {
                        widgets::spin(ui, c, 0.0005, |s| s.range(0.0001..=0.9999).fixed_decimals(4));
                    }
                });
            }
            dialogs::row(ui, "Luminance (cd/m²):", W, true, |ui| {
                ui.label("max");
                widgets::spin(ui, &mut m.max_luminance, 10.0, |s| s.range(1.0..=10_000.0).fixed_decimals(0));
                ui.label("min");
                widgets::spin(ui, &mut m.min_luminance, 0.0001, |s| s.range(0.0001..=100.0).fixed_decimals(4));
            });
        }
        dialogs::row(ui, "MaxCLL / MaxFALL (cd/m²):", W, true, |ui| {
            widgets::spin(ui, &mut m.max_cll, 10.0, |s| s.range(0..=10_000));
            widgets::spin(ui, &mut m.max_fall, 10.0, |s| s.range(0..=10_000))
        })
        .on_hover_text("The brightest pixel and the brightest frame's average of the content; 0 and 0 write none");
        if let Err(e) = m.check() {
            ui.label(egui::RichText::new(e).small());
        }
    }
    ui.label(
        egui::RichText::new(
            "HDR10 renders to HEVC (x265) and AV1 (SVT-AV1) write it. ProRes, DNxHR and the hardware encoders cannot carry it from Milan Pro's FFmpeg pipe: their HDR10 files are tagged Rec.2020 PQ only.",
        )
        .small(),
    );
    ui.add_space(6.0);
    dialogs::row(ui, "360 output:", W, false, |ui| dialogs::fixed_combo(ui, "pp_360", "Off", 200.0, NotPlanned("R59")));
}

fn video_tab(ui: &mut Ui, d: &mut ProjectSettings, project: &Project, start_new: &mut bool) {
    let current = TEMPLATES.iter().find(|t| (t.1, t.2) == (d.width, d.height) && (t.3 - d.frame_rate).abs() < 0.001);
    ui.horizontal(|ui| {
        ui.label("Template:");
        widgets::combo(ui, "pp_template", 230.0, current.map_or("(Custom)", |t| t.0), |ui| {
            for t in TEMPLATES {
                if ui.selectable_label(current.is_some_and(|c| c.0 == t.0), t.0).clicked() {
                    (d.width, d.height, d.frame_rate) = (t.1, t.2, t.3);
                }
            }
        });
        // Match Media Settings: the first video in the project.
        let first = project.media_pool.iter().find(|m| m.width.is_some() && m.frame_rate.is_some());
        if widgets::push_button_enabled(ui, first.is_some(), "Match Media").on_hover_text("Match Media Settings").clicked() {
            if let Some(m) = first {
                (d.width, d.height) = (m.width.unwrap_or(d.width), m.height.unwrap_or(d.height));
                d.frame_rate = m.frame_rate.unwrap_or(d.frame_rate);
            }
        }
    });
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            dialogs::row(ui, "Width:", 60.0, true, |ui| widgets::spin(ui, &mut d.width, 1.0, |d| d.range(16..=8192)));
            dialogs::row(ui, "Height:", 60.0, true, |ui| widgets::spin(ui, &mut d.height, 1.0, |d| d.range(16..=8192)));
        });
        ui.vertical(|ui| {
            use crate::project::{FieldOrder, PARS, ROTATIONS};
            dialogs::row(ui, "Field order:", 96.0, true, |ui| {
                widgets::combo(ui, "pp_field", 150.0, d.field_order.name(), |ui| {
                    for f in FieldOrder::ALL {
                        ui.selectable_value(&mut d.field_order, f, f.name());
                    }
                });
            });
            dialogs::row(ui, "Pixel aspect ratio:", 96.0, true, |ui| {
                let sel = PARS.iter().find(|p| (p.0 - d.par).abs() < 1e-4).map_or(format!("{:.4}", d.par), |p| p.1.to_string());
                widgets::combo(ui, "pp_par", 150.0, sel, |ui| {
                    for (p, label) in PARS {
                        ui.selectable_value(&mut d.par, p, label);
                    }
                });
            });
            dialogs::row(ui, "Output rotation:", 96.0, true, |ui| {
                let sel = ROTATIONS.iter().find(|r| r.0 == d.rotation).map_or("0° (original)", |r| r.1);
                widgets::combo(ui, "pp_rot", 150.0, sel, |ui| {
                    for (r, label) in ROTATIONS {
                        ui.selectable_value(&mut d.rotation, r, label);
                    }
                });
            });
        });
    });
    dialogs::row(ui, "Frame rate:", 70.0, true, |ui| {
        let sel = FRAME_RATES.iter().find(|f| (f.0 - d.frame_rate).abs() < 0.001).map_or(format!("{:.3}", d.frame_rate), |f| f.1.to_string());
        widgets::combo(ui, "pp_fps", 140.0, sel, |ui| {
            for (f, label) in FRAME_RATES {
                ui.selectable_value(&mut d.frame_rate, f, label);
            }
        });
    });
    dialogs::row(ui, "Stereoscopic 3D mode:", 120.0, false, |ui| dialogs::fixed_combo(ui, "pp_s3d", "Off", 240.0, NotPlanned("R59")));
    ui.separator();
    pixel_rows(ui, d);
    // R40a: how HDR (PQ, HLG) and BT.2020 sources reach a Rec.709 working space (tone-mapped by default; the preview,
    // proxies and renders all go through it). R40b: an ACES view transform takes them in as HDR scene light instead.
    let aces = d.pixel.aces();
    dialogs::row(ui, "Color management:", 175.0, !aces, |ui| {
        use crate::project::ColorManagement;
        if aces {
            dialogs::fixed_combo(
                ui,
                "pp_cm",
                "HDR kept (view transform)",
                200.0,
                Fixed(
                    "with an ACES view transform, HDR and wide-gamut sources come in as scene light and the view transform maps them to the display",
                ),
            );
            return;
        }
        widgets::combo(ui, "pp_cm", 200.0, d.color_management.name(), |ui| {
            for c in ColorManagement::ALL {
                ui.selectable_value(&mut d.color_management, c, c.name());
            }
        })
        .response
        .on_hover_text("HDR sources: reference white 203 cd/m² becomes SDR white, highlights roll off (Möbius) or clip. Off decodes every source as Rec.709, which washes HDR out.");
    });
    // R40a: what the project's media needs the transform for.
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for h in project.media_pool.iter().filter_map(|m| m.hdr()) {
        match kinds.iter_mut().find(|k| k.0 == h.label()) {
            Some(k) => k.1 += 1,
            None => kinds.push((h.label(), 1)),
        }
    }
    let found = if kinds.is_empty() {
        "None: every source is SDR Rec.709".to_string()
    } else {
        kinds.iter().map(|(l, n)| format!("{n} {l}")).collect::<Vec<_>>().join(", ")
    };
    dialogs::row(ui, "HDR / wide-gamut media:", 175.0, true, |ui| {
        ui.label(found);
    });
    // VEGAS's order: Full-resolution rendering quality, Motion blur type, Deinterlace method, then Resample mode.
    dialogs::row(ui, "Full-resolution rendering quality:", 175.0, true, |ui| {
        widgets::combo(ui, "pp_quality", 200.0, format!("{:?}", d.render_quality), |ui| {
            for q in crate::decode::Quality::ALL {
                ui.selectable_value(&mut d.render_quality, q, format!("{q:?}"));
            }
        });
    });
    dialogs::row(ui, "Motion blur type:", 175.0, true, |ui| {
        use crate::project::BlurType;
        widgets::combo(ui, "pp_blur", 200.0, d.motion_blur.name(), |ui| {
            for b in BlurType::ALL {
                ui.selectable_value(&mut d.motion_blur, b, b.name());
            }
        });
    });
    dialogs::row(ui, "Deinterlace method:", 175.0, true, |ui| {
        use crate::project::Deinterlace;
        widgets::combo(ui, "pp_deint", 200.0, d.deinterlace.name(), |ui| {
            for m in Deinterlace::ALL {
                ui.selectable_value(&mut d.deinterlace, m, m.name());
            }
        });
    });
    dialogs::row(ui, "Resample mode:", 175.0, true, |ui| {
        use crate::project::Resample::*;
        // VEGAS 23 calls Smart "Frame blend" and offers Optical Flow in place of Force.
        let modes = [Smart, OpticalFlow, Disable];
        widgets::combo(ui, "pp_resample", 200.0, resample_name(d.resample), |ui| {
            for m in modes {
                ui.selectable_value(&mut d.resample, m, resample_name(m));
            }
        });
    });
    widgets::checkbox(ui, &mut d.adjust_media, "Adjust source media to better match project or render settings");
    // R23: VEGAS keeps the folder per project; Milan Pro gives each project a folder of its own inside Preferences ›
    // Video's prerendered files folder, so the project file never names a folder of this computer.
    let why = crate::ui::menus::Fixed("a folder of this project's own inside the prerendered files folder of Preferences > Video");
    ui.add_enabled_ui(false, |ui| {
        ui.label("Prerendered files folder:").on_disabled_hover_text(why.text());
        ui.horizontal(|ui| {
            let mut folder = crate::engine::prerender::folder().map(|f| f.display().to_string()).unwrap_or_default();
            let w = (ui.available_width() - 90.0).clamp(80.0, 310.0);
            widgets::edit(ui, egui::TextEdit::singleline(&mut folder).desired_width(w)).on_disabled_hover_text(why.text());
            widgets::push_button(ui, "Browse...").on_disabled_hover_text(why.text());
        });
    });
    // R49: these settings become what File › New starts with (Preferences keep them).
    widgets::checkbox(ui, start_new, "Start all new projects with these settings");
}

/// R40b: Pixel format, HDR Mode, Compositing gamma, ACES version, ACES color space, View transform and Look
/// modification transform, as VEGAS 18-23 lay them out; a row a format does not use is greyed with the reason.
fn pixel_rows(ui: &mut Ui, d: &mut ProjectSettings) {
    use crate::project::pixel::{AcesSpace, AcesVersion, Gamma, HdrMode, PixelFormat, ViewTransform};
    let px = &mut d.pixel;
    let full = px.format == PixelFormat::FloatFull;
    const FULL: Why = Fixed("only in 32-bit floating point (full range), as in VEGAS");
    dialogs::row(ui, "Pixel format:", 175.0, true, |ui| {
        let mut f = px.format;
        widgets::combo(ui, "pp_pixfmt", 200.0, f.name(), |ui| {
            for o in PixelFormat::ALL {
                ui.selectable_value(&mut f, o, o.name());
            }
        })
        .response
        .on_hover_text("32-bit floating point composites without rounding to 8 bits: 10-bit and wider sources keep their precision to a 10-bit render. Full range adds linear compositing, ACES view transforms and HDR.");
        px.set_format(f);
    });
    dialogs::row(ui, "HDR Mode:", 175.0, true, |ui| {
        let mut m = px.hdr();
        widgets::combo(ui, "pp_hdr", 200.0, m.name(), |ui| {
            for o in HdrMode::ALL {
                ui.selectable_value(&mut m, o, o.name());
            }
        })
        .response
        .on_hover_text("HDR10 or HLG: 32-bit floating point (full range), linear compositing and the Rec.2020 view transform; render with an HDR10 or HLG template.");
        if m != px.hdr() {
            px.set_hdr(m);
        }
    });
    let gamma_why = if !px.float() {
        Some(Fixed("an 8-bit project composites the pixels as video codes them (2.222)"))
    } else if px.aces() {
        Some(Fixed("the ACES color space sets it: ACES2065-1 and ACEScg are linear, ACEScc and ACEScct logarithmic"))
    } else {
        None
    };
    dialogs::row(ui, "Compositing gamma:", 175.0, gamma_why.is_none(), |ui| match gamma_why {
        Some(why) => dialogs::fixed_combo(
            ui,
            "pp_gamma",
            if px.aces() && matches!(px.aces_space, AcesSpace::AcesCc | AcesSpace::AcesCct) { "Log (ACES)" } else { px.gamma.name() },
            200.0,
            why,
        ),
        None => {
            widgets::combo(ui, "pp_gamma", 200.0, px.gamma.name(), |ui| {
                for g in Gamma::ALL {
                    ui.selectable_value(&mut px.gamma, g, g.name());
                }
            });
        }
    });
    dialogs::row(ui, "ACES version:", 175.0, full, |ui| {
        if !full {
            return dialogs::fixed_combo(ui, "pp_acesv", px.aces_version.name(), 200.0, FULL);
        }
        widgets::combo(ui, "pp_acesv", 200.0, px.aces_version.name(), |ui| {
            for v in AcesVersion::ALL {
                ui.selectable_value(&mut px.aces_version, v, v.name());
            }
        })
        .response
        .on_hover_text("1.0 and 1.1 share the transforms Milan Pro applies: the AP0 and AP1 primaries, ACEScc and ACEScct.");
    });
    dialogs::row(ui, "ACES color space:", 175.0, full, |ui| {
        if !full {
            return dialogs::fixed_combo(ui, "pp_acescs", px.aces_space.name(), 200.0, FULL);
        }
        widgets::combo(ui, "pp_acescs", 200.0, px.aces_space.name(), |ui| {
            for s in AcesSpace::ALL {
                ui.selectable_value(&mut px.aces_space, s, s.name());
            }
        })
        .response
        .on_hover_text("The working space while an ACES view transform is on.");
    });
    dialogs::row(ui, "View transform:", 175.0, full, |ui| {
        if !full {
            return dialogs::fixed_combo(ui, "pp_view", "Off", 200.0, FULL);
        }
        widgets::combo(ui, "pp_view", 200.0, px.view.name(), |ui| {
            for v in ViewTransform::ALL {
                ui.selectable_value(&mut px.view, v, v.name());
            }
        })
        .response
        .on_hover_text("How the picture reaches the display and the render. The ACES transforms are Milan Pro's own fits (OpenColorIO is not available); bake an exact one into a .cube LUT and choose Custom LUT.");
    });
    if full && px.view == ViewTransform::Lut {
        dialogs::row(ui, "View LUT (.cube):", 175.0, true, |ui| {
            let mut path = px.view_lut.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
            if widgets::edit(ui, egui::TextEdit::singleline(&mut path).desired_width(150.0)).changed() {
                px.view_lut = (!path.trim().is_empty()).then(|| PathBuf::from(path.trim()));
            }
            if widgets::push_button(ui, "Browse...").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Cube LUT", &["cube"]).pick_file() {
                    px.view_lut = Some(p);
                }
            }
        });
    }
    dialogs::row(ui, "Look modification transform:", 175.0, false, |ui| {
        dialogs::fixed_combo(ui, "pp_lmt", "Off", 200.0, Fixed("a look goes on the Video Output FX: Color Grading's look LUT"))
    });
}

/// Project Properties › Resample mode, as VEGAS 23 names it.
fn resample_name(r: crate::project::Resample) -> &'static str {
    use crate::project::Resample::*;
    match r {
        Smart => "Frame blend",
        Force => "Force resample",
        Disable => "Disable resampling",
        OpticalFlow => "Optical Flow",
    }
}

/// The Ruler page: start time (typed in the ruler's format), format, tempo, meter and beat note.
fn ruler_tab(ui: &mut Ui, d: &mut ProjectSettings) {
    use crate::project::{RulerFormat, format_time, parse_time};
    let s = d.clone();
    dialogs::row(ui, "Ruler time starts at:", 150.0, true, |ui| {
        dialogs::time_edit(ui, "pr_start", &mut d.ruler.offset, |t| format_time(t, s.ruler.format, &s), |x| parse_time(x, s.ruler.format, &s));
    });
    dialogs::row(ui, "Ruler time format:", 150.0, true, |ui| {
        widgets::combo(ui, "pr_format", 230.0, d.ruler.format.name(), |ui| {
            for f in RulerFormat::ALL {
                ui.selectable_value(&mut d.ruler.format, f, f.name());
            }
        });
    });
    ui.add_space(8.0);
    dialogs::row(ui, "Beats per minute:", 150.0, true, |ui| {
        widgets::spin(ui, &mut d.ruler.tempo, 0.1, |d| d.range(20.0..=500.0).speed(0.1).max_decimals(3))
    });
    dialogs::row(ui, "Beats per measure:", 150.0, true, |ui| widgets::spin(ui, &mut d.ruler.beats_per_measure, 1.0, |d| d.range(1..=32)));
    dialogs::row(ui, "Note length (one beat):", 150.0, true, |ui| {
        widgets::combo(ui, "pr_note", 80.0, d.ruler.beat_note.to_string(), |ui| {
            for n in [1, 2, 4, 8, 16, 32] {
                ui.selectable_value(&mut d.ruler.beat_note, n, n.to_string());
            }
        });
    });
}

/// R16a: the Summary page (VEGAS's five fields; Comments takes several lines).
fn summary_tab(ui: &mut Ui, d: &mut ProjectSettings) {
    let s = &mut d.summary;
    for (label, v) in [("Title:", &mut s.title), ("Artist:", &mut s.artist), ("Engineer:", &mut s.engineer), ("Copyright:", &mut s.copyright)] {
        dialogs::row(ui, label, 80.0, true, |ui| widgets::edit(ui, egui::TextEdit::singleline(v).desired_width(290.0)));
    }
    dialogs::row(ui, "Comments:", 80.0, true, |ui| {
        widgets::edit(ui, egui::TextEdit::multiline(&mut s.comments).desired_width(290.0).desired_rows(8))
    });
}

/// `buses`: Number of stereo busses (R8a). Fewer removes the last ones: what went to them goes to the master.
fn audio_tab(ui: &mut Ui, d: &mut ProjectSettings, buses: &mut usize) {
    // R10a: Stereo or 5.1 Surround (VEGAS); 7.1 Surround is Milan Pro's. Busses and the master take the layout's channels.
    dialogs::row(ui, "Master bus mode:", 150.0, true, |ui| {
        widgets::combo(ui, "pa_bus", 200.0, d.layout.name(), |ui| {
            for m in BusMode::ALL {
                ui.selectable_value(&mut d.layout, m, m.name());
            }
        })
        .response
        .on_hover_text("5.1 and 7.1 place each audio track by its surround pan (the Surround Panner); playback monitors the stereo fold-down");
    });
    dialogs::row(ui, "Number of stereo busses:", 150.0, true, |ui| {
        widgets::spin(ui, buses, 1.0, |d| d.range(0..=crate::project::AudioSettings::MAX_BUSES))
    });
    dialogs::row(ui, "Sample rate (Hz):", 150.0, true, |ui| {
        widgets::combo(ui, "pa_sr", 200.0, d.sample_rate.to_string(), |ui| {
            for r in SAMPLE_RATES {
                ui.selectable_value(&mut d.sample_rate, r, r.to_string());
            }
        });
    });
    // shortcut: Bit depth sets the PCM/FLAC/ALAC renders that follow the project; recordings stay 32-bit float (never
    // less than any setting); write recordings at the project depth if a user needs smaller takes.
    dialogs::row(ui, "Bit depth:", 150.0, true, |ui| {
        let name = |b: u8| if b == 32 { "32 (floating point)".to_string() } else { b.to_string() };
        widgets::combo(ui, "pa_bits", 200.0, name(d.bit_depth), |ui| {
            for b in [8, 16, 24, 32] {
                ui.selectable_value(&mut d.bit_depth, b, name(b));
            }
        });
    });
    // R10a: the varispeed resampler's kernel (Preview 16 taps, Good 32, Best 64).
    dialogs::row(ui, "Resample and stretch quality:", 150.0, true, |ui| {
        widgets::combo(ui, "pa_q", 200.0, d.resample_quality.name(), |ui| {
            for q in AudioQuality::ALL {
                ui.selectable_value(&mut d.resample_quality, q, q.name());
            }
        })
        .response
        .on_hover_text("How finely varispeed audio (Velocity, J / L shuttle) is resampled: Best is the cleanest, Preview the lightest");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_roundtrip_and_tolerate_missing_fields() {
        let p = Prefs { track_colors: Some([[1, 2, 3]; 8]), ..Default::default() };
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Prefs>(&json).unwrap(), p);
        let d = serde_json::from_str::<Prefs>("{}").unwrap();
        assert_eq!((d.show_welcome, d.recent_max, d.auto_update, d.quantize, d.still_len), (true, 4, true, true, 5.0));
        assert!(d.show_splash, "the splash is on by default");
        // The look 0.8.0 saved is ignored; nothing else is lost.
        let old = serde_json::from_str::<Prefs>(r#"{"look":{"look":"Vegas16","variant":"Dark"},"recent_max":7}"#).unwrap();
        assert_eq!(old, Prefs { recent_max: 7, ..Default::default() });
        assert!(!json.contains("\"look\""));
        assert_eq!((layout_key("last"), layout_key(1)), ("last".to_string(), "1".to_string()));
        assert_eq!(
            (d.auto_crossfade, d.auto_ripple, d.ripple_mode, d.ignore_grouping, d.quickfade),
            (true, false, crate::edit::RippleMode::Affected, false, true)
        );
        assert!(d.show_envelopes && d.lock_envelopes && !d.auto_proxy);
        assert!(d.fx_favorites.is_empty() && d.cut_overlap == 1.0 && d.default_track_fx.is_none() && d.cursor_preview == 3.0);
        assert!(d.record_input.is_none() && d.record_offset_ms == 0.0);
        // R11: old preferences have no user templates, favourites or recent renders; a saved template reads back.
        assert!(d.render_templates.is_empty() && d.render_favorites.is_empty() && d.render_recent.is_empty());
        // R12: old preferences render with the progress dialog (VEGAS), not in the background.
        assert!(!d.render_background);
        // R13: old preferences keep the docking areas shown and the tabs at the bottom (VEGAS's defaults).
        assert!(!d.auto_hide_docks && !d.tabs_on_top);
        let k = Prefs { auto_hide_docks: true, tabs_on_top: true, ..Default::default() };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&k).unwrap()).unwrap(), k);
        // R14: old preferences dock floating windows as VEGAS 23's install does, and preview externally on the first
        // secondary display, fitted to it (0.20.1), with frames in the Video Preview window too and the output rotation
        // applied.
        assert!(d.float_dock());
        assert!(d.ext_display.is_none() && d.ext_fit && d.ext_in_window && d.ext_rotate);
        let old: Prefs = serde_json::from_str(r#"{"ext_fit": false}"#).unwrap();
        assert!(old.ext_fit, "the old 1:1 default does not carry over");
        let e = Prefs {
            float_dock: Some(false),
            ext_display: Some(r"\\.\DISPLAY2".into()),
            ext_fit: false,
            ext_in_window: false,
            ext_rotate: false,
            ..Default::default()
        };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&e).unwrap()).unwrap(), e);
        assert!(!e.float_dock());
        // R17b: old preferences leave the multicamera audio alone and show the grid on the external monitor too (VEGAS).
        assert!(!d.multicam_audio && !d.multicam_full);
        let m = Prefs { multicam_audio: true, multicam_full: true, ..Default::default() };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&m).unwrap()).unwrap(), m);
        // R18a: no audio editor chosen; metronome, media markers, their labels and event lengths off (VEGAS).
        assert!(d.audio_editor.is_none() && !d.metronome && !d.media_markers && !d.marker_labels && !d.event_length);
        let r = Prefs {
            audio_editor: Some(r"C:\Editors\Sound.exe".into()),
            metronome: true,
            media_markers: true,
            marker_labels: true,
            event_length: true,
            ..Default::default()
        };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&r).unwrap()).unwrap(), r);
        // R57: Auto Preview on in the Explorer only, the preview fader hidden at 0 dB, no favourites, the Trimmer's
        // toggles off.
        assert!(d.auto_preview == [false, true] && !d.preview_fader && d.preview_gain == 1.0 && d.explorer_favorites.is_empty());
        assert!(!d.trimmer_video && !d.trimmer_loop);
        // R58: Slip All Takes off (VEGAS) and the time display in the look's colours; saved ones read back.
        assert!(!d.slip_all_takes && d.time_display_colors == [None, None]);
        // R59: CD Settings as VEGAS ships them (fastest speed, underrun protection, close the disc, 2 s between CD tracks),
        // no MIDI port or switch, the time display at the cursor.
        assert!(d.cd == CdPrefs::default() && d.cd.underrun_protection && d.cd.close_disc && d.cd.track_gap == 2.0 && d.cd.write_speed == 0);
        assert!(d.midi == Default::default() && !d.midi.generate_mtc && d.time_shown == TimeShown::Cursor);
        let s = Prefs { slip_all_takes: true, time_display_colors: [Some([1, 2, 3]), None], ..Default::default() };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
        // R18b: no video track defaults; saved ones read back.
        assert_eq!(d.default_video_track, crate::project::VideoDefaults::default());
        let v = Prefs {
            default_video_track: crate::project::VideoDefaults {
                height: Some(80.0),
                composite: Some(crate::project::Composite::Add),
                fx: Some(Vec::new()),
            },
            default_audio_track: crate::project::AudioDefaults {
                volume: Some(0.5),
                pan_type: Some(crate::project::PanType::default()),
                monitor: Some(crate::project::Monitor::default()),
                height: Some(60.0),
                automation: Some(crate::project::AutoMode::default()),
            },
            ..Default::default()
        };
        assert_eq!(d.default_audio_track, crate::project::AudioDefaults::default());
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&v).unwrap()).unwrap(), v);
        // R21a: old preferences take the best graphics adapter (automatic); a chosen one, or Off, reads back.
        assert_eq!(d.gpu, "");
        for g in [crate::engine::gpu::OFF, "AMD Radeon Graphics"] {
            let p = Prefs { gpu: g.into(), ..Default::default() };
            assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&p).unwrap()).unwrap(), p);
        }
        // R15: old preferences have the default keys and toolbars; custom ones read back.
        assert!(d.keys.is_empty() && d.key_map.is_none() && d.toolbars.is_empty());
        let mut c = Prefs { key_map: Some("Mine".into()), ..Default::default() };
        c.keys.insert("Split".into(), vec!["Ctrl+Shift+F5".into()]);
        c.toolbars.insert("toolbar".into(), vec!["Save".into(), "|".into(), "Split".into()]);
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&c).unwrap()).unwrap(), c);
        assert_eq!(
            Prefs::parse(Ok(r#"{"keys":{"vp23":5},"toolbars":3,"quantize":false}"#.into())).map(|p| (
                p.keys.is_empty(),
                p.toolbars.is_empty(),
                p.quantize
            )),
            Some((true, true, false))
        );
        let mine = crate::render::Template { name: "Mine".into(), ..crate::render::BUILTIN[5].clone() };
        let t = Prefs {
            render_templates: vec![mine],
            render_favorites: vec!["Mine".into()],
            render_recent: vec!["Web 720p".into()],
            ..Default::default()
        };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&t).unwrap()).unwrap(), t);
        let partial = serde_json::from_str::<crate::render::Template>(r#"{"name":"Old","container":"mov","video":{"codec":"prores_ks"}}"#).unwrap();
        assert_eq!(
            (partial.video.unwrap().rate, partial.audio.unwrap().codec.as_str()),
            (crate::render::Rate::Quality(18), "aac"),
            "missing fields take the defaults"
        );
        // R9: old preferences play on the Windows default device at its default buffer, as before.
        assert_eq!(d.device(), crate::audio::DeviceConfig::default());
        assert_eq!(d.device_type, crate::audio::DeviceType::SoundMapper);
        let o = Prefs {
            device_type: crate::audio::DeviceType::Exclusive,
            playback_device: Some("Speakers (USB)".into()),
            buffer_frames: 128,
            ..Default::default()
        };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&o).unwrap()).unwrap(), o);
        assert_eq!(
            Prefs::parse(Ok(r#"{"device_type":"Asio","quantize":false}"#.into())).map(|p| (p.device_type, p.quantize)),
            Some((crate::audio::DeviceType::SoundMapper, false))
        );
        assert!(!d.snap_grid && !d.snap_all && d.grid == crate::project::GridSpacing::RulerMarks);
        let g = Prefs { snap_grid: true, snap_all: true, grid: crate::project::GridSpacing::Note(16, true), ..Default::default() };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&g).unwrap()).unwrap(), g);
        let chain = crate::project::default_track_chain(None);
        let a = Prefs {
            auto_proxy: true,
            fx_favorites: vec!["milan.fx.invert".into()],
            cut_overlap: 0.5,
            default_track_fx: Some(chain),
            record_input: Some("Microphone (USB)".into()),
            record_offset_ms: 12.5,
            ..Default::default()
        };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&a).unwrap()).unwrap(), a);
        let r = Prefs { auto_ripple: true, ripple_mode: crate::edit::RippleMode::All, ..Default::default() };
        assert_eq!(serde_json::from_str::<Prefs>(&serde_json::to_string(&r).unwrap()).unwrap(), r);
        let mut r = Prefs { recent_max: 2, ..Default::default() };
        for p in ["a", "b", "a", "c"] {
            r.add_recent(std::path::Path::new(p));
        }
        assert_eq!(r.recent, ["c", "a"]);
    }

    /// R49 acceptance: Export Preferences then Import Preferences gives back every field. The test's preferences
    /// differ from the defaults in every field (checked), so a field the export or import lost would show.
    #[test]
    fn prefs_export_import_round_trip_restores_every_field() {
        use crate::project::{Composite, GridSpacing, ProjectSettings, VideoDefaults};
        let t = crate::ui::theme::Theme::new();
        let mut layouts = BTreeMap::new();
        layouts.insert(layout_key("last"), crate::ui::dock::Dock::new(&t).layout("Mine"));
        let mut keys = crate::ui::keymap::Overrides::new();
        keys.insert("Split".into(), vec!["Ctrl+Shift+F5".into()]);
        let p = Prefs {
            track_colors: Some([[1, 2, 3]; 8]),
            show_welcome: false,
            show_splash: false,
            recent: vec![r"D:\Show.mnle".into()],
            recent_max: 7,
            auto_update: false,
            autosave_on: false,
            autosave_minutes: 9,
            autosave_keep: 3,
            log_level: "debug".into(),
            crash_privacy: true,
            crash_seen: Some("crash-1.txt".into()),
            update_channel: crate::updater::Channel::Preview,
            keep_previous: true,
            skipped_update: Some("9.9.9".into()),
            quantize: false,
            still_len: 2.5,
            still_sequence: true,
            auto_crossfade: false,
            quickfade: false,
            snap_grid: true,
            snap_all: true,
            grid: GridSpacing::Note(16, true),
            auto_ripple: true,
            ripple_mode: crate::edit::RippleMode::All,
            ignore_grouping: true,
            show_envelopes: false,
            hidden_envelopes: vec![EnvView::AudioPan],
            lock_envelopes: false,
            auto_proxy: true,
            extra_blend_modes: true,
            gpu: crate::engine::gpu::OFF.into(),
            nested_breadcrumb: true,
            video_bus: true,
            bus_tracks: true,
            ofx_envelopes: true,
            console: crate::ui::ConsolePrefs { width: 2, ..Default::default() },
            output_meters: false,
            vertical_meters: false,
            meter_width: 2,
            fx_favorites: vec!["milan.fx.invert".into()],
            cut_overlap: 0.5,
            cursor_preview: 1.5,
            default_track_fx: Some(Vec::new()),
            default_video_track: VideoDefaults { height: Some(80.0), composite: Some(Composite::Add), fx: Some(Vec::new()) },
            default_audio_track: crate::project::AudioDefaults { volume: Some(0.7), height: Some(50.0), ..Default::default() },
            record_input: Some("Microphone (USB)".into()),
            record_offset_ms: 12.5,
            device_type: crate::audio::DeviceType::Exclusive,
            playback_device: Some("Speakers (USB)".into()),
            buffer_frames: 128,
            layouts,
            render_templates: vec![crate::render::Template { name: "Mine".into(), ..crate::render::BUILTIN[5].clone() }],
            render_favorites: vec!["Mine".into()],
            render_recent: vec!["Web 720p".into()],
            render_background: true,
            auto_hide_docks: true,
            tabs_on_top: true,
            float_dock: Some(false),
            ext_display: Some(r"\\.\DISPLAY2".into()),
            ext_fit: false,
            ext_in_window: false,
            ext_rotate: false,
            keys,
            key_map: Some("Mine".into()),
            toolbars: BTreeMap::from([("toolbar".to_string(), vec!["Save".to_string()])]),
            scopes: crate::ui::ScopePrefs { while_playing: true, ..Default::default() },
            loudness: crate::ui::LoudPrefs { open_editor: false, ..Default::default() },
            multicam_audio: true,
            multicam_full: true,
            audio_editor: Some(r"C:\Editors\Sound.exe".into()),
            metronome: true,
            media_markers: true,
            marker_labels: true,
            event_length: true,
            slip_all_takes: true,
            time_display_colors: [Some([255, 128, 0]), Some([0, 0, 64])],
            auto_preview: [true, false],
            preview_fader: true,
            preview_gain: 0.5,
            explorer_favorites: vec![r"D:\Footage".into()],
            trimmer_video: true,
            trimmer_loop: true,
            ofx: crate::engine::ofx::OfxPrefs { folders: vec![r"D:\OFX".into()], ..Default::default() },
            overlay_library: Some(r"D:\Overlays".into()),
            overlays_placed: true,
            hw_decode: "d3d11va".into(),
            hw_encode: "nvenc".into(),
            ram_preview_mb: 512,
            disk_cache_mb: 1024,
            prerender_folder: Some(r"D:\Prerender".into()),
            prerender_template: Some("Mine".into()),
            ui_scale: Some(150),
            open_last: true,
            temp_folder: Some(r"D:\Temp".into()),
            new_project: Some(ProjectSettings { width: 1280, height: 720, ..Default::default() }),
            normalize_peak_db: -1.0,
            analyze_loudness: false,
            scene_threshold: 25.0,
            header_buttons: HeaderButtons { video_hidden: vec!["mute".into()], audio_hidden: vec!["solo".into()] },
            envelope_colors: BTreeMap::from([("Volume".to_string(), [1, 2, 3])]),
            snap_colors: BTreeMap::from([("Cursor".to_string(), [4, 5, 6])]),
            icon_strength: 40,
            cd: CdPrefs {
                write_speed: 8,
                underrun_protection: false,
                close_disc: false,
                track_gap: 0.5,
                burn_drive: Some("{id}".into()),
                extract_drive: Some("E:".into()),
            },
            midi: crate::engine::midi::MidiPrefs {
                off_inputs: vec!["Loop In".into()],
                mtc_out: Some("Loop Out".into()),
                mtc_rate: crate::engine::midi::MtcRate::Fps25,
                clock_out: Some("Synth".into()),
                mtc_in: Some("Loop In".into()),
                freewheel_frames: 4,
                generate_mtc: true,
                generate_clock: true,
                trigger_mtc: true,
                ..Default::default()
            },
            time_shown: TimeShown::MidiOut,
            control: crate::engine::mcu::ControlPrefs {
                device: crate::engine::mcu::Device::MackieControl,
                input: Some("MCU In".into()),
                output: Some("MCU Out".into()),
                enabled: true,
            },
            edit_details: crate::ui::ColumnPrefs { presets: vec![Default::default()], ..Default::default() },
        };
        // Every field differs from its default, so the round trip below checks each one.
        let (mine, def) = (serde_json::to_value(&p).unwrap(), serde_json::to_value(Prefs::default()).unwrap());
        let same: Vec<&String> = mine.as_object().unwrap().iter().filter(|(k, v)| def.get(k.as_str()) == Some(*v)).map(|(k, _)| k).collect();
        assert!(same.is_empty(), "fields left at their default: {same:?}");
        let dir = std::env::temp_dir().join("milan-agent").join("r49-prefs");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("export.milanprefs");
        p.export(&file).unwrap();
        assert_eq!(Prefs::import(&file).unwrap(), p);
        // A file that is not an export is refused, whatever JSON it holds.
        let other = dir.join("other.milanprefs");
        std::fs::write(&other, r#"{"quantize":false}"#).unwrap();
        assert!(Prefs::import(&other).is_err());
        std::fs::write(&other, "not json").unwrap();
        assert!(Prefs::import(&other).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// R49 acceptance: "Automatically open last project on startup" opens the most recent project when it is still
    /// there; off (VEGAS's default) or with nothing recent, the start is as before.
    #[test]
    fn open_last_project_flag() {
        let mut p = Prefs { recent: vec![r"D:\Show.mnle".into(), r"D:\Old.mnle".into()], ..Default::default() };
        let there = |_: &std::path::Path| true;
        assert_eq!(p.startup_project(there), None, "off by default");
        p.open_last = true;
        assert_eq!(p.startup_project(there), Some(PathBuf::from(r"D:\Show.mnle")));
        assert_eq!(p.startup_project(|_| false), None, "a moved or deleted project is not opened");
        p.recent.clear();
        assert_eq!(p.startup_project(there), None);
        // Old preferences: the new R49 fields take VEGAS's defaults.
        let d = serde_json::from_str::<Prefs>("{}").unwrap();
        assert!(!d.open_last && d.temp_folder.is_none() && d.new_project.is_none() && d.header_buttons == HeaderButtons::default());
        assert_eq!((d.normalize_peak_db, d.icon_strength, d.ui_scale, d.analyze_loudness), (-0.1, 75, None, true));
        // There are no themes: preferences saved with the old Theme choice (Silver or Dark) still load.
        let old = serde_json::from_str::<Prefs>(r#"{"theme": "Dark", "icon_strength": 40}"#).unwrap();
        assert_eq!(old.icon_strength, 40);
    }

    /// A broken `layouts` (not a map, or a bad entry) loses only what is broken, never the other preferences.
    #[test]
    fn corrupt_layouts_fall_back() {
        let t = crate::ui::theme::Theme::new();
        let good = crate::ui::dock::Dock::new(&t).layout("Mine");
        let mut p = Prefs { quantize: false, ..Default::default() };
        p.layouts.insert(layout_key(3), good.clone());
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Prefs>(&json).unwrap(), p);

        let whole = json.replace(r#""layouts":{"#, r#""layouts":5,"x":{"#);
        let d = serde_json::from_str::<Prefs>(&whole).unwrap();
        assert!(d.layouts.is_empty() && !d.quantize);
        let entry = json.replace(r#""layouts":{"#, r#""layouts":{"last":{"groups":"x"},"4":{"name":"Future","groups":[{"tabs":["Hub"],"active":0,"width":1}],"height":null,"track_list_w":1},"#);
        let d = serde_json::from_str::<Prefs>(&entry).unwrap();
        assert_eq!(d.layouts.keys().collect::<Vec<_>>(), ["3"]);
        assert_eq!(d.layouts["3"], good);
    }

    /// VHS (Classic) in the default track FX and the Video FX favourites became the VHS plug-in.
    #[test]
    fn vhs_classic_in_prefs_becomes_the_plugin() {
        use crate::engine::plugins::mvfx::VHS_PLUGIN;
        let old = r#"{"fx_favorites": ["milan.fx.glow", "milan.fx.vhs", "ofx:org.milanpro.vhs@1"],
            "default_track_fx": [{"id": "a", "plugin": "milan.fx.vhs", "enabled": true, "params": {"bleed": {"keys": [{"t": 0.0, "v": 0.5, "curve": "Linear"}]}}}]}"#;
        let p = Prefs::parse(Ok(old.into())).unwrap();
        assert_eq!(p.fx_favorites, ["milan.fx.glow", VHS_PLUGIN]);
        let fx = &p.default_track_fx.unwrap()[0];
        assert_eq!((fx.id.as_str(), fx.plugin.as_str(), fx.params["color_bleed_horiz"].keys[0].v), ("a", VHS_PLUGIN, 3.0));
    }

    /// A file that is there but unreadable is None (never defaults to write back); a missing one is the defaults.
    #[test]
    fn try_load_tells_missing_from_broken() {
        use std::io::{Error, ErrorKind};
        assert_eq!(Prefs::parse(Err(Error::from(ErrorKind::NotFound))), Some(Prefs::default()));
        assert_eq!(Prefs::parse(Err(Error::from(ErrorKind::PermissionDenied))), None);
        assert_eq!(Prefs::parse(Ok(r#"{"recent":["a""#.into())), None);
        assert_eq!(Prefs::parse(Ok(r#"{"quantize":false}"#.into())).map(|p| p.quantize), Some(false));
    }

    /// Window B toggling Quantize keeps window A's newer recent list and still length; B's own new recent entry goes
    /// first.
    #[test]
    fn merged_writes_only_this_windows_changes() {
        let seen = Prefs { recent: vec!["old".into()], ..Default::default() };
        let disk = Prefs { recent: vec!["Wedding".into(), "old".into()], still_len: 10.0, ..Default::default() };
        let mut mine = seen.clone();
        mine.quantize = false;
        assert_eq!(mine.clone().merged(disk.clone(), &seen, &BTreeSet::new()), Prefs { quantize: false, ..disk.clone() });
        mine.add_recent(std::path::Path::new("Mine"));
        assert_eq!(mine.merged(disk, &seen, &BTreeSet::new()).recent, ["Mine", "Wedding", "old"]);
    }

    /// One field from a newer build does not cost the others.
    #[test]
    fn a_bad_field_falls_back_alone() {
        let p = Prefs::parse(Ok(r#"{"quantize":false,"ripple_mode":"FromTheFuture","still_len":null,"recent":["a"]}"#.into())).unwrap();
        assert_eq!((p.quantize, p.ripple_mode, p.still_len, p.recent), (false, crate::edit::RippleMode::Affected, 5.0, vec!["a".to_string()]));
        // R8b: a file from before the Mixing Console gets its defaults (VU meters off); the new ripple mode reads back.
        assert_eq!((p.bus_tracks, p.console.regions, p.console.width), (false, [true, true, true, false, true, true], 1));
        let q = Prefs::parse(Ok(r#"{"ripple_mode":"AffectedMarkersOnly","console":{"regions":[true,true,true,true,true,true]}}"#.into())).unwrap();
        assert_eq!((q.ripple_mode, q.console.regions[3], q.console.channel_list), (crate::edit::RippleMode::AffectedMarkersOnly, true, true));
        // R16b: a file from before the Video Scopes gets VEGAS's defaults; a saved choice reads back.
        assert_eq!(p.scopes, crate::ui::ScopePrefs::default());
        let s = Prefs::parse(Ok(r#"{"scopes":{"view":"All","levels":{"studio":true},"while_playing":true}}"#.into())).unwrap().scopes;
        assert!(s.levels.studio && !s.levels.setup && s.while_playing && s != crate::ui::ScopePrefs::default());
        // R16c: likewise the Loudness Meters options.
        assert_eq!(p.loudness, crate::ui::LoudPrefs::default());
        let l = Prefs::parse(Ok(r#"{"loudness":{"mode":"Atsc","range":7,"open_editor":false}}"#.into())).unwrap().loudness;
        assert!(l.mode == crate::engine::loudness::Mode::Atsc && l.range == 7 && !l.open_editor && l.labels);
        // R31: a file from before OFX hosting searches no extra folders and has every plug-in on; saved choices read
        // back, and a damaged entry costs only itself.
        assert_eq!(p.ofx, crate::engine::ofx::OfxPrefs::default());
        let o = Prefs::parse(Ok(r#"{"ofx":{"folders":["D:\\OFX"],"disabled":["ofx:a@1"]},"quantize":false}"#.into())).unwrap();
        assert!(!o.quantize && o.ofx.folders == [std::path::PathBuf::from(r"D:\OFX")] && o.ofx.disabled.contains("ofx:a@1"));
        let bad = Prefs::parse(Ok(r#"{"ofx":{"folders":7},"quantize":false}"#.into())).unwrap();
        assert!(!bad.quantize && bad.ofx == crate::engine::ofx::OfxPrefs::default());
    }

    /// Another window's saved slot survives this window's save; this window's changed slots win.
    #[test]
    fn merge_keeps_other_windows_layouts() {
        let t = crate::ui::theme::Theme::new();
        let l = |n: &str| crate::ui::dock::Dock::new(&t).layout(n);
        let disk = BTreeMap::from([("3".to_string(), l("Theirs")), ("4".to_string(), l("Disk4"))]);
        let mine = BTreeMap::from([("4".to_string(), l("Mine4")), ("5".to_string(), l("Stale5"))]);
        let m = merge_layouts(disk.clone(), mine.clone(), &BTreeSet::from(["4".to_string()]));
        assert_eq!(m.iter().map(|(k, v)| (k.as_str(), v.name.as_str())).collect::<Vec<_>>(), [("3", "Theirs"), ("4", "Mine4")]);
        // R13: a slot this window deleted (Organize Layouts) goes from the file too.
        let m = merge_layouts(disk, mine, &BTreeSet::from(["3".to_string()]));
        assert_eq!(m.keys().collect::<Vec<_>>(), ["4"]);
    }

    /// Preferences 0.8.0 saved in each of its looks (tests/fixtures, written by 0.8.0's own `Prefs`) load without
    /// error; the window layouts, toolbars and keys of the look the app draws (saved under 0.8.0's default look, else
    /// VEGAS 23, the same layout structure) carry over by slot, VEGAS 16's do not, and the file saved again has no look
    /// in it.
    #[test]
    fn old_prefs_carry_layouts_over() {
        use crate::ui::dock::{Area, Dock, Layout, Panel};
        let t = crate::ui::theme::Theme::new();
        let raw = |text: &str, key: &str| -> Layout {
            serde_json::from_value(serde_json::from_str::<serde_json::Value>(text).unwrap()["layouts"][key].clone()).unwrap()
        };
        let load = |text: &str| {
            let p = serde_json::from_str::<Prefs>(text).unwrap();
            let again = serde_json::to_string(&p).unwrap();
            assert!(!again.contains("\"look\"") && !again.contains("c2006:") && !again.contains("vp23") && !again.contains("vp16"), "{again}");
            assert_eq!(serde_json::from_str::<Prefs>(&again).unwrap(), p, "a migrated file reads back the same");
            p
        };

        // Saved in 0.8.0's default look: its own last layout and slot 3; slot 5 from the VEGAS 23 look (no Classic one there);
        // its main toolbar; the VEGAS 23 keys it used. VEGAS 16's layout, toolbar and keys are dropped.
        let text = include_str!("../tests/fixtures/prefs-0.8.0-classic2006.json");
        let p = load(text);
        assert_eq!(p.layouts.keys().collect::<Vec<_>>(), ["3", "5", "last"]);
        assert_eq!((&p.layouts["last"], &p.layouts["3"], &p.layouts["5"]), (&raw(text, "c2006:last"), &raw(text, "c2006:3"), &raw(text, "vp23:5")));
        assert_eq!(p.toolbars, BTreeMap::from([("toolbar".to_string(), vec!["New".to_string(), "Open".into(), "|".into(), "Render".into()])]));
        assert_eq!(p.keys, crate::ui::keymap::Overrides::from([("Split".to_string(), vec!["Ctrl+Shift+F5".to_string()])]));
        assert!(p.overlays_placed);
        // The window comes back as it was left: Master Bus closed, Trimmer in the right docking area, top area 420 px.
        let mut d = Dock::new(&t);
        d.apply(&p.layouts["last"], &t);
        assert!(
            !d.is_open(Panel::MasterBus) && d.groups.iter().any(|g| g.area == Area::Right && g.tabs == [Panel::Trimmer]) && d.height == Some(420.0)
        );
        assert_eq!(crate::ui::Bar::Main.buttons(&p.toolbars), ["New", "Open", "|", "Render"]);
        assert_eq!(crate::ui::Bar::Timeline.buttons(&p.toolbars), crate::ui::Bar::Timeline.defaults());

        // Saved in VEGAS 23 (White): its layouts, timeline toolbar and keys.
        let text = include_str!("../tests/fixtures/prefs-0.8.0-vegas23.json");
        let p = load(text);
        assert_eq!(p.layouts.keys().collect::<Vec<_>>(), ["2", "last"]);
        assert_eq!((&p.layouts["last"], &p.layouts["2"]), (&raw(text, "vp23:last"), &raw(text, "vp23:2")));
        assert_eq!(p.toolbars.keys().collect::<Vec<_>>(), ["timeline_toolbar"]);
        assert_eq!(p.keys, crate::ui::keymap::Overrides::from([("Preferences".to_string(), vec!["Ctrl+,".to_string()])]));
        let mut d = Dock::new(&t);
        d.apply(&p.layouts["last"], &t);
        // Master Bus in the left docking area, the Trimmer in front of the Video Preview.
        assert!(d.groups.iter().any(|g| g.area == Area::Left && g.tabs == [Panel::MasterBus]));
        assert!(d.groups.iter().any(|g| g.tabs == [Panel::VideoPreview, Panel::Trimmer] && g.active == 1));
        assert_eq!(crate::ui::Bar::Timeline.buttons(&p.toolbars), ["Play", "Pause", "|", "Split"]);

        // Saved in VEGAS 16: its one-area layouts, toolbar and keys do not fit; the defaults, the rest kept.
        let p = load(include_str!("../tests/fixtures/prefs-0.8.0-vegas16.json"));
        assert!(p.layouts.is_empty() && p.toolbars.is_empty() && p.keys.is_empty());
        assert!(p.overlays_placed);
        assert_eq!(Prefs { overlays_placed: true, ..Default::default() }, p);

        // The newer key wins over a 0.8.0 one of the same slot.
        let m = migrate_look_keys(BTreeMap::from([
            ("last".to_string(), 1),
            ("c2006:last".into(), 2),
            ("vp23:last".into(), 3),
            ("vp23:1".into(), 4),
            ("c2006:1".into(), 5),
            ("vp16:2".into(), 6),
        ]));
        assert_eq!(m, BTreeMap::from([("last".to_string(), 1), ("1".into(), 5)]));
    }
}
