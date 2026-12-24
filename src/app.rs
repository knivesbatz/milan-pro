mod analysis;
mod audio_editor;
mod commands;
mod control;
mod drop;
mod hardware;
mod library;
mod media_preview;
mod multicam;
mod nested;
mod prefs_io;
mod reliability;
mod scripting;
mod services;
mod sync;

use eframe::egui;
use crate::audio::{Player, Waveforms};
use crate::autosave::Autosave;
use crate::decode::{Preview, Thumbs};
use crate::demo::{Launch, Shot};

use crate::history::History;
use crate::media::Importer;
use crate::project::Project;
use crate::render;
use crate::settings::{layout_key, Prefs, SettingsDialog};
use crate::ui::chrome;
use crate::ui::dock::{Area, Builtin, Dock, LayoutRef, Panel};
use crate::ui::theme::{self, Theme};
use crate::ui::dialogs::{PrefsDialog, RenderDialog, Welcome};
use crate::ui::keymap::{Command, Keymap};
use crate::engine::plugins::PluginKind;
use crate::ui::{self, ClipRef, DragState, MenuAction, Playback, Selection, TransportState, WinAction};

pub struct MeridianApp {
    pub project: Project,
    pub history: History,
    /// Selected events and tracks (ids).
    pub sel: Selection,
    /// The focus event (`sel.clips.last()`), looked up again by `sync_sel` after anything that edits or selects.
    pub selected_clip: Option<ClipRef>,
    pub selected_media: Option<usize>,
    pub playing: bool,
    /// Loop Playback (Q): playback repeats the time selection.
    pub looping: bool,
    pub snapping: bool,
    /// Edit › Editing Tool.
    tool: ui::EditTool,
    /// The last edit that changed lengths or moved events, for Post-Edit Ripple (F, Ctrl+F, Ctrl+Shift+F): the
    /// history generation right after it, and its ripple (empty when Auto Ripple already rippled it). Any later
    /// change to the history (any edit, wherever it is made, or Undo, Redo, New, Open) makes it stale.
    last_edit: (u64, Vec<crate::edit::RippleOp>),
    pub drag_state: Option<DragState>,
    /// An envelope point drag (its own undo step on release).
    env_drag: Option<ui::EnvDrag>,
    pub timeline_scroll_y: f32,
    pub preview: Preview,
    pub audio: Player,
    pub waves: Waveforms,
    /// Switches › Normalize: the peak scans.
    normalizer: crate::audio::Normalizer,
    /// 14.14: the background media analysis (loudness of imported media; Detect Scenes), and its dialog while open.
    analyzer: crate::engine::analysis::Analyzer,
    scenes_dlg: Option<crate::ui::dialogs::DetectScenes>,
    pub thumbs: Thumbs,
    /// Create Video Proxy jobs; they belong to files, so they carry on through New and Open.
    proxies: crate::proxy::ProxyJobs,
    render: RenderDialog,
    /// R12: every render, one after another (`%APPDATA%\MilanPro\queue.json`); the Render Queue window, Batch Render,
    /// Render Audio Tracks, the guard asked at Exit or update while a render runs (Some(install)), Exit waiting for
    /// the queue, what the guard chose to do with the renders once Milan Pro really closes (after the save prompt), and
    /// Render to New Track files waiting to be placed: (job id, time, `project_serial`).
    queue: render::RenderQueue,
    queue_win: ui::render_queue::QueueWindow,
    batch: Option<ui::render_queue::BatchRender>,
    render_tracks: Option<ui::render_queue::RenderTracks>,
    render_guard: Option<bool>,
    exit_after_render: bool,
    exit_choice: Option<ui::render_queue::Guard>,
    new_tracks: Vec<(String, f64, u64)>,
    /// R58: Apply Non-Real-Time Event FX renders waiting to become takes: (job id, event id, `project_serial`).
    nrt_takes: Vec<(String, String, u64)>,
    /// R60: Tools › Scripting's script menu, the folders it lists, and whether the keymap learns its scripts (not in
    /// the tests: the keymap is process-wide).
    scripts: Vec<milan_core::script::MenuScript>,
    script_dirs: Vec<std::path::PathBuf>,
    own_keys: bool,
    /// Counts the projects opened in this window (New, Open, an import), so a late render lands in its own.
    project_serial: u64,
    settings: SettingsDialog,
    autosave: Autosave,
    last_frame_time: f64,
    was_playing: bool,
    /// Cursor as set by the playback clock this frame; any other change while playing is a seek.
    clock_pos: f64,
    importer: Importer,
    /// File › Import › VEGAS Project: the import running, the project it made (waiting on the save prompt) and the
    /// report shown after it (intro, lines).
    vegas: crate::interchange::VegasImport,
    pending_import: Option<(Project, Vec<String>)>,
    /// A report dialog: title, intro, lines (a VEGAS import's leftovers, an export's notes).
    vegas_report: Option<(String, String, Vec<String>)>,
    /// Files dragged to the timeline: probed while they hover, placed when dropped (cancelled by New/Open).
    file_drop: drop::FileDrop,
    /// MILAN_DROP (demo): window point where the demo media pretends to be dragged from Windows, for the screenshot.
    fake_drop: Option<egui::Pos2>,
    /// Last import/open error, shown in the status bar.
    message: Option<String>,
    /// Cursor where playback started; Space and Stop return there, as in VEGAS.
    play_start: f64,
    /// Loop region playback was started with; a change while playing restarts it.
    play_loop: Option<(f64, f64)>,
    /// New/Open/Exit waiting on the "Save changes?" prompt.
    confirm: Option<MenuAction>,
    about: bool,
    dock: Dock,
    /// The layout last loaded or saved: Reload Selected Layout goes back to it, Save Layout saves over a
    /// user slot. None after its slot was deleted.
    layout: Option<LayoutRef>,
    /// Save Layout As: the name and slot being chosen.
    layout_as: Option<(String, usize)>,
    /// View › Window Layouts › Organize Layouts..., open.
    organize: Option<crate::ui::dialogs::OrganizeLayouts>,
    /// R15: Options › Customize Keyboard and Customize (Timeline) Toolbar, open.
    customize_keys: Option<crate::ui::dialogs::CustomizeKeys>,
    customize_bar: Option<crate::ui::dialogs::CustomizeToolbar>,
    /// `prefs.layouts` keys changed here since the last save; the others are taken from disk (another window's).
    layouts_changed: std::collections::BTreeSet<String>,
    /// MILAN_DEMO: nothing is written to the user's autosave or prefs.
    demo: bool,
    /// R9: audio devices may be opened (not in the screenshot harness, which never plays or records).
    devices: bool,
    shot: Option<Shot>,
    /// `MILAN_DIALOG` still to open: the screenshot harness opens it once its window has its 1920×1080 size, so the
    /// dialog centres as in a live session (an Area keeps the place it was first laid out at).
    env_dialog: bool,
    /// `MILAN_SCRUB=<frames>` (screenshot harness only): frames still to step the cursor forward, one per UI frame,
    /// before the screenshot. It drives the preview's frame-to-frame texture swaps as playback does, without audio.
    scrub: u32,
    // Dock window state.
    media_view: ui::MediaView,
    explorer: ui::Explorer,
    /// The Overlays window: the overlay pack library (src/overlays.rs).
    overlays: ui::OverlaysView,
    choosers: [ui::Chooser; 4],
    trimmer: ui::Trimmer,
    preview_view: ui::PreviewView,
    master_view: ui::MasterView,
    /// R8b: Mixing Console state that is not saved.
    console: ui::ConsoleView,
    /// R16a: the Edit Details window's view (not saved).
    edit_details: ui::EditDetails,
    /// R16b: the Video Scopes window's thread and plots (its choices are in `prefs.scopes`).
    scopes: ui::Scopes,
    /// R34b: when a VST3/CLAP plug-in last changed itself (its edits within a second are one undo step).
    aplug_edit_at: Option<std::time::Instant>,
    /// R31: the OFX plug-ins found, their scan and the Plug-In Manager's view (its choices are in `prefs.ofx`).
    plugin_mgr: ui::PluginManager,
    /// R16c: the Loudness Meters' measuring thread (its options are in `prefs.loudness`), and Tools › Generate Loudness
    /// Log running.
    loudness: ui::Loudness,
    loud_log: Option<render::Job>,
    /// R17a: Synchronize Audio to Align Events analysing.
    syncing: Option<sync::Syncing>,
    /// R17b: Tools › Multicamera › Enable Multicamera Editing (this session, as in VEGAS), and the multicamera tracks
    /// Expand to Multiple Tracks is asking about.
    multicam: bool,
    expand_ask: Option<Vec<String>>,
    /// A Master Bus fader gesture has its undo step already (see `set_master_gain`).
    master_gesture: bool,
    // Commands, preferences and dialogs (app/commands.rs).
    prefs: Prefs,
    keymap: Keymap,
    prefs_dlg: PrefsDialog,
    /// Event Properties, open on one event.
    event_props: Option<crate::ui::dialogs::EventProps>,
    /// Take › Choose Active... / Delete..., open on one event.
    take_chooser: Option<crate::ui::dialogs::TakeChooser>,
    /// Set Default Track Properties..., open on one audio track.
    default_track: Option<crate::ui::dialogs::DefaultTrackProps>,
    /// The modeless Event Pan/Crop and Track Motion windows.
    pan_crop: Option<ui::PanCropWin>,
    track_motion: Option<ui::TrackMotionWin>,
    /// R59: the Motion Tracking window (its run, and its region and path over the Video Preview).
    motion_tracking: Option<ui::MotionTrackWin>,
    /// R10b: the Surround Panner.
    surround: Option<ui::SurroundWin>,
    /// The FX window (event, track or output FX, generated media or a transition).
    fx_win: Option<ui::FxWindow>,
    /// 10.24: the OFX overlay drag whose edits have their undo step already.
    ofx_gesture: u64,
    /// User plug-in presets (%APPDATA%\MilanPro\presets.json), read at start and after the FX window saves or deletes one.
    user_presets: Vec<crate::engine::plugins::UserPreset>,
    grading: ui::ColorGrading,
    welcome: Option<Welcome>,
    /// The startup splash while it shows (`ui::splash`; never in an off-screen run).
    splash: Option<ui::splash::Splash>,
    shortcuts_open: bool,
    /// Help › Unfinished Features.
    unfinished_open: bool,
    /// R47: View › Command Palette.
    palette: ui::palette::Palette,
    /// Go to Time / Set Time at Cursor.
    time_entry: Option<crate::ui::dialogs::TimeEntry>,
    /// J/L shuttle rate (0 = off; 1 = normal playback).
    shuttle: f64,
    /// The rate of the shuttle sound playing (R4b), and the cursor it last set (another value is a seek).
    shuttle_audio: Option<f64>,
    shuttle_pos: f64,
    /// The Rate slider is being dragged: it shuttles at its rate, and stops when let go.
    rate_drag: bool,
    /// Options › Bypass All Audio FX (playback only, for this session).
    bypass_audio_fx: bool,
    /// The recording input: open while a track is armed (the meter), recording into a file from `rec_start`.
    input: Option<crate::record::Capture>,
    rec_start: Option<f64>,
    /// Timeline time of the take's first sample, read off the playback clock once both are running.
    rec_anchor: Option<f64>,
    /// Loop Playback as it was before the recording turned it off.
    rec_looping: bool,
    /// The input could not be opened for the armed tracks; tried again once nothing is armed.
    input_failed: bool,
    /// Input peak shown in armed tracks' meters (falls back between peaks).
    input_level: f32,
    /// Recorded Files, after a recording stops.
    recorded: Option<crate::ui::dialogs::RecordedFiles>,
    /// Recent project picked from a menu, opened once the save prompt is answered.
    pending_open: Option<std::path::PathBuf>,
    /// R49: the track header's Edit Visible Button Set dialog while it is open.
    button_set: Option<crate::ui::dialogs::ButtonSet>,
    /// File › New opens Project Properties for the new project.
    props_after_new: bool,
    /// Settings for the next new project (Welcome › Create Project).
    new_settings: Option<crate::project::ProjectSettings>,
    /// Copied or cut events (Edit › Cut/Copy/Paste), from `edit::copy_clips`.
    clipboard: Vec<(bool, usize, crate::project::Clip)>,
    /// Track heights saved by View › Minimize All Tracks, restored by the next toggle.
    minimized: Option<Vec<(String, f32)>>,
    updater: crate::updater::Updater,
    /// Verified installer and its SHA-256, to start when the app exits ("Install and restart", after the save prompt).
    install_on_exit: Option<(std::path::PathBuf, String)>,
    /// The preferences as last read or written, to tell this window's changes from another window's.
    prefs_seen: Prefs,
    /// Restore Previous Time Selection and Select Loop Region.
    sel_history: crate::edit::SelHistory,
    /// Waveform vertical zoom (Shift+Up / Shift+Down).
    wave_zoom: f32,
    /// R57: a Project Media or Explorer preview while it plays, its picture's decoder (for the Video Preview), and the
    /// Trimmer's playback on the preview bus.
    previewing: Option<media_preview::Previewing>,
    media_pv: Preview,
    trim_sound: Option<media_preview::TrimSound>,
    /// Options › Mute All Audio / Mute All Video: playback only, for this session.
    mute_audio: bool,
    mute_video: bool,
    /// Preview at Cursor playing: the cursor and time selection to put back, and the span it plays.
    cursor_preview: Option<(f64, Option<(f64, f64)>, (f64, f64))>,
    /// Edit › Paste Repeat..., open.
    paste_repeat: Option<crate::ui::dialogs::PasteRepeat>,
    /// Edit › Selectively Paste Event Attributes..., open.
    paste_attrs: Option<crate::ui::dialogs::PasteAttrs>,
    /// Tools › Audio › Remove Assignable FX..., open.
    remove_fx: Option<crate::ui::dialogs::RemoveAssignableFx>,
    /// R14: Preview on External Monitor, while on (not kept between sessions, as in VEGAS): its display, and the
    /// frames left to put its window there before it goes full screen.
    external: Option<(ui::monitors::Monitor, u8)>,
    /// The screenshot harness or an automatic update: every extra window opens off-screen (`crate::offscreen`).
    offscreen: bool,
    /// R6b: the projects the nested timeline shown was opened from (outermost first), and Open Parent going up until
    /// this many are left, then this New/Open/Exit (a breadcrumb click, or one of those inside a nested timeline).
    parents: Vec<Parent>,
    unwind: Option<(usize, Option<MenuAction>)>,
    /// R18a: files open in the audio editor, watched for changes; Insert › Command / a command marker's Edit, open.
    audio_edits: audio_editor::Watch,
    command_props: Option<crate::ui::dialogs::CommandProps>,
    /// Create Subclip's name dialog (the event menu's or the Trimmer's), open.
    subclip_ask: Option<crate::ui::dialogs::SubclipName>,
    /// R18b: Insert › Slideshow and Insert › Audio Transition, open.
    slideshow: Option<crate::ui::dialogs::Slideshow>,
    /// R38: the "Open still image sequence" question about an import or drop, open.
    seq_ask: Option<crate::ui::dialogs::SequenceAsk>,
    /// R39: Insert › Subtitles from File and File › Export › Subtitles, open.
    subs_import: Option<crate::ui::dialogs::SubtitleImport>,
    subs_export: Option<crate::ui::dialogs::SubtitleExport>,
    audio_transition: Option<crate::ui::dialogs::AudioTransition>,
    /// R42-R46 (app/reliability.rs): Save Version, the broken-file offer, notes from opening a file, crash recovery, the
    /// crash-report offer, the diagnostic report and the roll-back offer.
    rel: reliability::Rel,
    /// R45b (app/library.rs): Missing Media, File Format Properties and the duplicate question.
    lib: library::Lib,
    /// R59 (app/hardware.rs): the Burn Disc › Audio CD and Extract Audio from CD dialogs, whether the last rip's files
    /// went into Project Media, and the MIDI ports Options › Timecode opened.
    burn: Option<crate::ui::dialogs::BurnDialog>,
    extract: Option<crate::ui::dialogs::ExtractDialog>,
    extract_imported: bool,
    midi: hardware::MidiLink,
    /// R59: Options › External Control's surface (its ports only with `devices`).
    surface: control::Surface,
    /// R59 (app/services.rs): Text to Speech, the Dashboard and Device Explorer.
    services: services::Services,
    /// R30: Export > Archive Project and Import > Media from Project, open.
    archive: Option<crate::ui::dialogs::ArchiveDlg>,
    media_from: Option<crate::ui::dialogs::MediaFromProject>,
    /// R23: Selectively Prerender Video and Clean Up Prerendered Video, open.
    prerender: Option<crate::ui::dialogs::PrerenderDlg>,
    clean_prerender: Option<crate::ui::dialogs::CleanPrerender>,
}

/// R6b: a project a nested timeline was opened from, waiting for Open Parent Timeline with its undo history,
/// selection and scroll.
struct Parent {
    project: Project,
    history: History,
    sel: Selection,
    scroll_y: f32,
}

/// R14: frames the external preview's window gets to reach its display before it goes full screen.
const PLACING: u8 = 10;

impl MeridianApp {
    /// R33a: what OFX plug-ins changed themselves goes into the project. A button's edits are the user's own undo
    /// step; a new instance's starting values and edits made while rendering ride on the step that caused them.
    /// A dismissed colour space hint goes to the preferences.
    fn take_ofx_edits(&mut self) {
        for ed in crate::engine::ofx::take_edits() {
            if ed.edits.is_empty() || self.project.fx_by_id_mut(&ed.instance).is_none_or(|f| f.plugin != ed.plugin) {
                continue;
            }
            // 10.24: an overlay's drag is one undo step, however many edits it sends.
            let step = ed.by_user && (ed.gesture == 0 || ed.gesture != self.ofx_gesture);
            let before = step.then(|| self.project.clone());
            let Some(fx) = self.project.fx_by_id_mut(&ed.instance) else { continue };
            let changed = match ed.at {
                Some(at) => crate::engine::ofx::overlay::apply_edits_keyed(fx, &ed.edits, at),
                None => crate::engine::ofx::apply_edits(fx, &ed.edits, ed.initial),
            };
            if changed {
                if ed.gesture != 0 {
                    self.ofx_gesture = ed.gesture;
                }
                if let Some(b) = before {
                    self.history.push(b);
                }
                if !ed.initial {
                    self.project.mark_modified();
                }
            }
        }
        if let Some(seen) = crate::engine::ofx::hints_changed() {
            self.prefs.ofx.hints_seen = seen;
            self.save_prefs();
        }
    }

    /// R34b: what VST3 and CLAP effects changed themselves (a knob moved in a plug-in's own window, a program change,
    /// a loaded preset) goes into the project: as FX automation keys at the cursor while the owning track or bus
    /// records automation (Write Touch/Latch) and plays, else as the parameter's value. A gesture's first edit (or an
    /// edit a second after the last) is an undo step; the plug-in's state blob rides along without one.
    fn take_aplug_edits(&mut self) {
        use crate::engine::aplug;
        let edits = aplug::take_edits();
        if edits.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        let (fps, cursor, playing) = (self.project.settings.frame_rate, self.project.timeline.cursor_position, self.playing);
        for ed in edits {
            // Who owns it, and whether that track or bus records automation now.
            let owner = aplug_owner(&self.project, &ed.instance);
            let mode = owner.as_deref().and_then(|id| crate::edit::automation_of(&self.project, id)).map(|m| m.0);
            let record = playing && mode.is_some_and(|m| m.writes());
            if !self.project.fx_by_id_mut(&ed.instance).is_some_and(|f| f.plugin == ed.plugin) {
                continue;
            }
            let begins = ed.gestures.iter().any(|g| g.1) || self.aplug_edit_at.is_none_or(|t| now.duration_since(t).as_secs_f64() > 1.0);
            let before = (begins && !ed.values.is_empty()).then(|| self.project.clone());
            let Some(fx) = self.project.fx_by_id_mut(&ed.instance) else { continue };
            let mut changed = false;
            for (key, v) in &ed.values {
                let cur = crate::engine::plugins::eval(fx, 0.0).map_or(*v, |e| e.f(key));
                if record && crate::engine::plugins::automatable(fx, key).is_some() {
                    ui::set_key_at(fx.auto.entry(key.clone()).or_default(), cursor, *v, fps);
                    changed = true;
                } else if cur != *v || !fx.params.contains_key(key) {
                    ui::set_fx_num(fx, key, *v, cur, None, fps);
                    changed = true;
                }
            }
            if let Some((state, cstate)) = &ed.state {
                if fx.text.get(aplug::STATE_KEY) != Some(state) || fx.text.get(aplug::CSTATE_KEY).map_or(!cstate.is_empty(), |c| c != cstate) {
                    fx.text.insert(aplug::STATE_KEY.into(), state.clone());
                    if cstate.is_empty() {
                        fx.text.remove(aplug::CSTATE_KEY);
                    } else {
                        fx.text.insert(aplug::CSTATE_KEY.into(), cstate.clone());
                    }
                    changed = true;
                }
            }
            if changed {
                if let Some(b) = before {
                    self.history.push(b);
                }
                self.project.mark_modified();
                self.aplug_edit_at = Some(now);
            }
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>, launch: Launch) -> Self {
        ui::fonts::install(&cc.egui_ctx);
        ui::keymap::install(&cc.egui_ctx);
        // Tests: the app without a window; the process-wide settings below are left as they are.
        let headless = launch.headless;
        // R2: numpad keys told from the digit row (a keyboard hook on this, the UI thread; none in tests).
        if !headless {
            ui::numpad::install();
        }
        // The demo harness never reads or writes the user's preferences.
        let mut prefs = if launch.demo || headless { Prefs::default() } else { Prefs::load() };
        // Once: the Overlays window joins the saved last layout, beside Media Generators (user slots stay).
        let mut overlays_into = Vec::new();
        if !prefs.overlays_placed {
            for (k, l) in prefs.layouts.iter_mut().filter(|(k, _)| *k == "last") {
                if ui::place_in_layout(l) {
                    overlays_into.push(k.clone());
                }
            }
        }
        // The demo harness keeps its overlay library beside the demo media, never in Documents or AppData.
        let overlays = match (launch.demo, &prefs.overlay_library) {
            (true, _) => ui::OverlaysView::new(crate::demo::media_dir().join("overlay-packs"), None),
            (false, dir) => ui::OverlaysView::new(dir.clone().unwrap_or_else(crate::overlays::default_library), crate::overlays::Index::file()),
        };
        if !headless {
            // Before the first project: its audio track starts with this chain.
            crate::project::set_default_track_fx(prefs.default_track_fx.clone());
            crate::project::set_default_video_track(prefs.default_video_track.clone());
            crate::project::set_default_audio_track(prefs.default_audio_track.clone());
            ui::keymap::set_overrides(&prefs.keys);
            crate::logger::set_privacy(prefs.crash_privacy);
            // R49: Normalize peak level, and the Display page's envelope, snap and icon colours.
            crate::edit::set_normalize_peak(prefs.normalize_peak_db);
            theme::set_user_colors(&cc.egui_ctx, prefs.user_colors());
        }
        // R21a: the compositor runs on the UI's own wgpu device when it is a Vulkan one (R21c: zero-copy preview), or
        // opens the chosen adapter on a background thread; without one the CPU composes.
        #[cfg(feature = "wgpu")]
        if let Some(rs) = &cc.wgpu_render_state {
            crate::gpu::attach(rs);
        }
        if !headless {
            crate::engine::gpu::choose(&prefs.gpu);
            // R22: the hardware acceleration table, from its cache or measured on a background thread (the harness
            // reads the cache but never writes it); R23: the caches' sizes.
            crate::engine::hw::set_prefs(&prefs.hw_decode, &prefs.hw_encode);
            crate::engine::hw::start(!launch.demo, false);
            crate::engine::caches::configure(prefs.ram_preview_mb, prefs.disk_cache_mb);
            theme::set_palette(&cc.egui_ctx, prefs.palette());
        }
        // R49: "Automatically open last project on startup" (the demo harness reads no preferences); the Start dialog
        // is not shown then.
        let startup = (!launch.demo).then(|| prefs.startup_project(std::path::Path::is_file)).flatten();
        let welcome = (prefs.show_welcome && launch.screenshot.is_none() && startup.is_none()).then(Welcome::default);
        if !headless {
            std::thread::spawn(|| {
                crate::updater::clean_downloads(&crate::updater::update_dir(), crate::updater::CURRENT);
                crate::engine::render::clean_temp(&std::env::temp_dir());
            });
        }
        let mut updater = crate::updater::Updater::from_env();
        if !headless && (updater.auto || (prefs.auto_update && !launch.demo && launch.screenshot.is_none())) {
            // Off the startup path: the check waits a few seconds on its own thread.
            updater.check(
                &crate::repaint(&cc.egui_ctx),
                false,
                std::time::Duration::from_secs(if updater.auto { 0 } else { 5 }),
                prefs.update_channel,
            );
        }
        let (mut project, mut sel, mut message) = (Project::new("Untitled"), Selection::default(), None);
        // R49: Project Properties › "Start all new projects with these settings".
        if let Some(s) = prefs.new_project.clone().filter(|_| !launch.demo) {
            project.settings = s;
        }
        if launch.demo && !headless {
            match crate::demo::project(&theme::get()) {
                Ok((p, cr)) => {
                    sel.clips = p
                        .timeline
                        .tracks(cr.is_video)
                        .get(cr.track_idx)
                        .and_then(|t| t.clips.get(cr.clip_idx))
                        .map(|c| c.id.clone())
                        .into_iter()
                        .collect();
                    project = p;
                }
                Err(e) => message = Some(format!("Demo media failed: {e}")),
            }
        }
        let mut dock = last_dock(&prefs, &theme::get());
        let mut trimmer = ui::Trimmer::new(&cc.egui_ctx);
        let mut explorer = ui::Explorer::default();
        // R57: the Explorer's Favorites and the Trimmer's toggles are preferences.
        explorer.favorites = prefs.explorer_favorites.clone();
        (trimmer.show_video, trimmer.looping) = (prefs.trimmer_video, prefs.trimmer_loop);
        if launch.demo {
            explorer = ui::Explorer::at(crate::demo::media_dir());
            if let Some(m) = project.media_pool.first() {
                trimmer.open(m.path.clone());
                trimmer.set_marks(1.0, 3.8);
            }
        }
        for name in &launch.panels {
            if let Some(&p) = Panel::ALL.iter().find(|p| p.title().replace(' ', "").eq_ignore_ascii_case(name)) {
                dock.open(p);
            }
        }
        // The demo harness never reads or writes the user's render queue.
        let queue = match render::RenderQueue::default_file().filter(|_| !launch.demo && launch.screenshot.is_none()) {
            Some(f) => render::RenderQueue::load(f),
            None => render::RenderQueue::default(),
        };
        // Renders left from the last session (to resume, or interrupted: Retry) are shown.
        let mut queue_win = ui::render_queue::QueueWindow::default();
        queue_win.open = queue.jobs.iter().any(|j| matches!(j.state, render::JobState::Queued | render::JobState::Interrupted));
        let offscreen = crate::offscreen_run(launch.screenshot.is_some());
        // R31: the OFX plug-ins of the last scan at once, then the folders searched again in the background (unchanged
        // binaries keep their entries, new ones are described in a plug-in host). The harness never reads or writes the
        // user's plug-in list: it searches only MILAN_OFX_DIR (and, R34a, MILAN_AUDIO_PLUGIN_DIR), before its screenshot.
        // Headless (tests): no folder at all.
        let harness = launch.demo || launch.screenshot.is_some() || headless;
        let mut plugin_mgr = if harness {
            let env = |k: &str| std::env::var_os(k).filter(|d| !d.is_empty() && !headless).map(std::path::PathBuf::from);
            // A1: MILAN_AEX_DIR is the only AE-format folder the harness searches, and turns that feature on for the run.
            let aex_dir = env("MILAN_AEX_DIR");
            prefs.ofx.aex.enabled |= aex_dir.is_some();
            ui::PluginManager::new(None, Some(["MILAN_OFX_DIR", "MILAN_AUDIO_PLUGIN_DIR"].into_iter().filter_map(env).collect()))
                .with_aex(Some(aex_dir.into_iter().collect()))
        } else {
            ui::PluginManager::new(crate::engine::ofx::scan::cache_path(), None)
        };
        if launch.screenshot.is_some() || headless {
            plugin_mgr.rescan_now(&prefs.ofx);
        } else {
            plugin_mgr.rescan(Some(&cc.egui_ctx), &prefs.ofx, false);
        }
        if !headless {
            crate::engine::ofx::set_registry(&plugin_mgr.cache, &prefs.ofx);
        }
        let mut app = Self {
            project,
            history: History::default(),
            sel,
            selected_clip: None,
            selected_media: None,
            playing: false,
            looping: false,
            snapping: true,
            tool: ui::EditTool::Normal,
            last_edit: Default::default(),
            drag_state: None,
            env_drag: None,
            timeline_scroll_y: 0.0,
            preview: Preview::timeline(crate::decode::Screen::new(&cc.egui_ctx)),
            audio: Player::new(launch.screenshot.is_none() && !headless, prefs.device()),
            waves: Waveforms::new(&crate::repaint(&cc.egui_ctx)),
            normalizer: crate::audio::Normalizer::new(),
            analyzer: Default::default(),
            scenes_dlg: None,
            thumbs: crate::decode::thumbs(&cc.egui_ctx),
            proxies: Default::default(),
            render: RenderDialog::default(),
            queue,
            queue_win,
            batch: None,
            render_tracks: None,
            render_guard: None,
            exit_after_render: false,
            exit_choice: None,
            new_tracks: Vec::new(),
            nrt_takes: Vec::new(),
            scripts: Vec::new(),
            script_dirs: if headless { Vec::new() } else { scripting::script_dirs(launch.demo) },
            own_keys: !headless,
            project_serial: 0,
            settings: SettingsDialog::default(),
            autosave: Autosave::default(),
            last_frame_time: 0.0,
            was_playing: false,
            clock_pos: 0.0,
            importer: Importer::new(),
            vegas: Default::default(),
            pending_import: None,
            vegas_report: None,
            file_drop: drop::FileDrop::new(),
            fake_drop: launch.drop_at.filter(|_| launch.demo),
            message,
            play_start: 0.0,
            play_loop: None,
            confirm: None,
            about: false,
            dock,
            layout: Some(LayoutRef::Builtin(Builtin::Default)),
            layout_as: None,
            organize: None,
            customize_keys: None,
            customize_bar: None,
            layouts_changed: Default::default(),
            demo: launch.demo,
            devices: launch.screenshot.is_none() && !headless,
            env_dialog: launch.screenshot.is_some(),
            scrub: launch.screenshot.as_ref().and_then(|_| std::env::var("MILAN_SCRUB").ok()).and_then(|v| v.parse().ok()).unwrap_or(0),
            shot: launch.screenshot.map(Shot::new),
            media_view: ui::MediaView::default(),
            explorer,
            overlays,
            choosers: [PluginKind::Transition, PluginKind::VideoFx, PluginKind::Generator, PluginKind::Compositor].map(ui::Chooser::new),
            trimmer,
            preview_view: ui::PreviewView::default(),
            master_view: ui::MasterView::default(),
            console: ui::ConsoleView::default(),
            edit_details: ui::EditDetails::default(),
            scopes: ui::Scopes::default(),
            plugin_mgr,
            aplug_edit_at: None,
            loudness: ui::Loudness::default(),
            loud_log: None,
            syncing: None,
            multicam: false,
            expand_ask: None,
            master_gesture: false,
            keymap: Keymap::default(),
            prefs_dlg: PrefsDialog::default(),
            event_props: None,
            take_chooser: None,
            default_track: None,
            pan_crop: None,
            track_motion: None,
            motion_tracking: None,
            surround: None,
            fx_win: None,
            ofx_gesture: 0,
            // The demo harness never reads the user's files.
            user_presets: if launch.demo { Vec::new() } else { crate::engine::plugins::load_user_presets() },
            grading: Default::default(),
            welcome,
            splash: ui::splash::Splash::wanted(prefs.show_splash, offscreen).then(ui::splash::Splash::new),
            shortcuts_open: false,
            unfinished_open: false,
            palette: Default::default(),
            time_entry: None,
            shuttle: 0.0,
            shuttle_audio: None,
            shuttle_pos: 0.0,
            rate_drag: false,
            bypass_audio_fx: false,
            input: None,
            rec_start: None,
            rec_anchor: None,
            rec_looping: false,
            input_failed: false,
            input_level: 0.0,
            recorded: None,
            pending_open: None,
            button_set: None,
            props_after_new: false,
            new_settings: None,
            clipboard: Vec::new(),
            minimized: None,
            updater,
            install_on_exit: None,
            prefs_seen: prefs.clone(),
            prefs,
            sel_history: Default::default(),
            wave_zoom: 1.0,
            previewing: None,
            media_pv: Preview::new(crate::decode::Screen::new(&cc.egui_ctx)),
            trim_sound: None,
            mute_audio: false,
            mute_video: false,
            cursor_preview: None,
            paste_repeat: None,
            paste_attrs: None,
            remove_fx: None,
            external: None,
            offscreen,
            parents: Vec::new(),
            unwind: None,
            audio_edits: Default::default(),
            command_props: None,
            subclip_ask: None,
            slideshow: None,
            seq_ask: None,
            subs_import: None,
            subs_export: None,
            archive: None,
            media_from: None,
            prerender: None,
            clean_prerender: None,
            audio_transition: None,
            rel: Default::default(),
            lib: Default::default(),
            burn: None,
            extract: None,
            extract_imported: false,
            midi: Default::default(),
            surface: Default::default(),
            services: Default::default(),
        };
        app.rescan_scripts();
        // R43: autosave and session markers run outside the harness, or in it when MILAN_APPDATA points them at a test folder.
        app.rel.autosave = !launch.demo || std::env::var_os("MILAN_APPDATA").is_some_and(|d| !d.is_empty());
        app.autosave.force_first = app.rel.autosave && app.shot.is_some() && std::env::var_os("MILAN_AUTOSAVE_NOW").is_some();
        // OFX plug-ins' chooser tiles are kept in %LOCALAPPDATA%\MilanPro\thumbs; the harness keeps them in memory only,
        // unless MILAN_APPDATA points at a test folder.
        let own_files = !(launch.demo || app.shot.is_some()) || std::env::var_os("MILAN_APPDATA").is_some_and(|d| !d.is_empty());
        if !headless {
            crate::engine::thumbs::hosted::set_disk(own_files.then(milan_core::local_root).flatten().map(|d| d.join("thumbs")));
        }
        if app.rel.autosave {
            app.offer_recovery();
            app.offer_crash_report();
            // R46: the kept installer Help › Roll Back would run, and the offer after two failed starts.
            app.rel.previous = crate::updater::previous_dir().and_then(|d| crate::updater::rollback_target(&d));
            app.rel.rollback = launch.rollback_offer.then_some(true);
        }
        if !launch.demo {
            app.prefs.overlays_placed = true;
            if !overlays_into.is_empty() {
                app.layouts_changed.extend(overlays_into);
                app.save_prefs();
            }
        }
        // R59: the Preferences' MIDI and Sync pages list ports only with devices on.
        app.prefs_dlg.devices = app.devices;
        app.sync_sel();
        if let Some(p) = startup {
            log::info!("opening the last project {}", p.display());
            app.pending_open = Some(p);
            app.request(&cc.egui_ctx, crate::ui::MenuAction::Open);
        }
        if !app.env_dialog && !headless {
            app.open_from_env(&cc.egui_ctx);
        }
        app
    }

    /// Drop selected ids that no longer exist (after an undo, a delete) and look the focus event up again.
    fn sync_sel(&mut self) {
        let p = &self.project;
        if !self.sel.clips.is_empty() {
            // One sweep, not a find_clip per id: this runs every frame, and Select All on a long project is big.
            let tl = &p.timeline;
            let all: std::collections::HashSet<&str> =
                tl.video_tracks.iter().chain(&tl.audio_tracks).flat_map(|t| &t.clips).map(|c| c.id.as_str()).collect();
            self.sel.clips.retain(|id| all.contains(id.as_str()));
        }
        self.sel.tracks.retain(|id| p.find_track(id).is_some());
        // Envelope points: the envelope must still be there (an undo, a removed envelope) and so must the points.
        let env_len = |s: &ui::EnvSel| {
            p.find_track(&s.track).and_then(|(v, i)| p.timeline.tracks(v)[i].envelopes.iter().find(|e| e.kind == s.kind)).map(|e| e.points.keys.len())
        };
        if let Some(n) = self.sel.env.as_ref().map(env_len) {
            let keep = self.sel.env.take().filter(|_| n.is_some()).map(|mut s| {
                s.keys.retain(|k| *k < n.unwrap_or(0));
                s
            });
            self.sel.env = keep.filter(|s| !s.keys.is_empty());
        }
        self.selected_clip = self.sel.clips.last().and_then(|id| p.find_clip(id));
        // Edge-trimming mode ends when its event is no longer selected (a click elsewhere, a delete, an undo).
        if self.sel.edge.as_ref().is_some_and(|e| !self.sel.clips.contains(&e.clip)) {
            self.sel.edge = None;
        }
    }

    /// An event or envelope drag holds its own undo step.
    fn dragging(&self) -> bool {
        self.drag_state.is_some() || self.env_drag.is_some()
    }

    /// Files headed for the timeline this frame: dragged from Windows (or just dropped), else the Explorer window's
    /// drag. Their probes start here, so the timeline can show them as soon as they are known.
    fn file_drag(&mut self, ctx: &egui::Context) -> ui::FileDrag {
        let modal = self.modal_open();
        let (hovered, dropped): (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) = ctx.input(|i| {
            // R41: a folder (a camera card) comes along: the importer scans it.
            let keep = |p: &Option<std::path::PathBuf>| p.clone().filter(|p| ui::is_media(p) || p.is_dir());
            (i.raw.hovered_files.iter().filter_map(|f| keep(&f.path)).collect(), i.raw.dropped_files.iter().filter_map(|f| keep(&f.path)).collect())
        });
        let os = !hovered.is_empty() || !dropped.is_empty();
        if !hovered.is_empty() {
            ctx.request_repaint(); // egui hears nothing more from Windows until the drop
        }
        let mut os_pos = os.then(|| drop::os_pointer(ctx)).flatten();
        let os_dropped = !dropped.is_empty() && !modal;
        let mut files = if dropped.is_empty() { hovered } else { dropped };
        if let Some(p) = self.fake_drop {
            let pool = &self.project.media_pool;
            files = [pool.first(), pool.last()].into_iter().flatten().map(|m| m.path.clone()).collect();
            os_pos = Some(p);
        }
        if files.is_empty() {
            if let Some(ui::MediaDrag::File(p)) = egui::DragAndDrop::payload::<ui::MediaDrag>(ctx).as_deref() {
                files = vec![p.clone()];
            }
        }
        self.file_drop.hover(ctx, &files, &self.project.media_pool);
        ui::FileDrag {
            items: self.file_drop.items(&files, &self.project.media_pool),
            os_dropped,
            files,
            // Not over a window or popup above the timeline (egui hit-tests only its own pointer).
            os_pos: os_pos.filter(|p| !modal && ctx.layer_id_at(*p).is_none_or(|l| l.order == egui::Order::Background)),
            still_len: self.prefs.still_len,
            dropped_at: None,
        }
    }

    /// R14: Preview on External Monitor: the Video Preview's picture full screen on the Preview Device display, in a
    /// borderless window that never takes the focus; Esc there (as in VEGAS) or Alt+Shift+4 turns it off. An
    /// off-screen run opens it off every monitor, small, and never full screen.
    fn show_external(&mut self, ctx: &egui::Context) {
        let Some((m, placing)) = &mut self.external else { return };
        let b = egui::ViewportBuilder::default()
            .with_title("Video Preview (External Monitor)")
            .with_decorations(false)
            .with_active(false)
            .with_taskbar(false)
            .with_icon(crate::icon());
        let b = if self.offscreen {
            crate::offscreen(b).with_inner_size([640.0, 360.0])
        } else {
            // Placed in the display's own scaling, then full screen on it once Windows has it there.
            let pts = ui::monitors::to_points(m.rect, ctx.zoom_factor() * m.scale);
            b.with_position(pts.min).with_inner_size(pts.size()).with_fullscreen(*placing == 0)
        };
        let (offscreen, want, project, preview) = (self.offscreen, m.rect, &self.project, &mut self.preview);
        let (fit, rotate, mute) = (self.prefs.ext_fit, self.prefs.ext_rotate, self.mute_video);
        let id = egui::ViewportId::from_hash_of(("milan_external_preview", &m.name));
        if offscreen {
            // The harness: eframe cannot shoot an immediate viewport, so the picture is drawn in the main window
            // (640×360 at the lower right) for the screenshot.
            let r = egui::Rect::from_min_size(ctx.screen_rect().right_bottom() - egui::vec2(700.0, 460.0), egui::vec2(640.0, 360.0));
            egui::Window::new("Video Preview (External Monitor)").id(egui::Id::new(id)).title_bar(false).frame(egui::Frame::NONE).fixed_rect(r).show(
                ctx,
                |ui| {
                    ui::draw_external(ui, project, preview, fit, rotate, mute);
                },
            );
            self.preview.visible = true;
            return;
        }
        let close = ctx.show_viewport_immediate(id, b, |vctx, class| {
            if class == egui::ViewportClass::Embedded {
                return true; // no native windows to show it in
            }
            if !offscreen && *placing > 0 {
                *placing = if ui::monitors::settle(vctx, want) { 0 } else { *placing - 1 };
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(vctx, |ui| ui::draw_external(ui, project, preview, fit, rotate, mute));
            vctx.input(|i| i.key_pressed(egui::Key::Escape) || i.viewport().close_requested())
        });
        // The engine makes frames while a preview is on screen.
        self.preview.visible = true;
        if close {
            self.external = None;
        }
    }

    /// Import `paths` that are not in the project yet (background probe; the app adds them when done).
    fn import_new(&mut self, ctx: &egui::Context, paths: Vec<std::path::PathBuf>) {
        self.stage_import(ctx, paths, None);
    }

    /// R38: an import (`drop` None) or a drop (`Some(place)`; `Some(None)` is a drop on Project Media) of `paths`.
    /// When a picked still has numbered siblings, the "Open still image sequence" question comes first; its answer
    /// (or none to ask) goes on to `import_resolved`.
    pub(crate) fn stage_import(&mut self, ctx: &egui::Context, paths: Vec<std::path::PathBuf>, drop: Option<Option<drop::Place>>) {
        let seqs = crate::media::sequences_in(&paths);
        if !seqs.is_empty() && self.seq_ask.is_none() {
            let fps = self.project.settings.frame_rate;
            self.seq_ask = Some(crate::ui::dialogs::SequenceAsk::new(paths, drop, seqs, self.prefs.still_sequence, fps));
            return;
        }
        let items = paths.into_iter().map(|p| (p, crate::media::ImportOpts::default())).collect();
        self.import_resolved(ctx, items, drop);
    }

    /// Probe `items` (each with its options) in the background: a drop reuses its hover probes and is placed when
    /// they are done; an import adds what is new to Project Media.
    pub(crate) fn import_resolved(
        &mut self,
        ctx: &egui::Context,
        items: Vec<(std::path::PathBuf, crate::media::ImportOpts)>,
        drop: Option<Option<drop::Place>>,
    ) {
        match drop {
            Some(place) => self.file_drop.drop_with(ctx, items, place),
            None => {
                let new: Vec<_> =
                    items.into_iter().filter(|(p, o)| o.sequence.is_some() || !crate::media::in_pool(&self.project.media_pool, p)).collect();
                if !new.is_empty() {
                    // R45b: compared with the pool by content on the worker (duplicates under another name or folder).
                    let known = self
                        .project
                        .media_pool
                        .iter()
                        .filter(|m| m.generator.is_none() && m.subclip.is_none() && !m.missing)
                        .map(|m| crate::library::Known { id: m.id.clone(), name: m.name.clone(), path: m.path.clone() })
                        .collect();
                    self.importer.import_checked(&crate::repaint(ctx), new, known);
                }
            }
        }
    }
}

/// R34b: the audio track or bus whose chain (or whose event's chain) holds FX instance `fx`, for its automation mode.
fn aplug_owner(p: &crate::project::Project, fx: &str) -> Option<String> {
    let tl = &p.timeline;
    let track =
        tl.audio_tracks.iter().find(|t| t.fx.iter().chain(t.clips.iter().flat_map(|c| c.fx.iter())).any(|f| f.id == fx)).map(|t| t.id.clone());
    track.or_else(|| tl.audio.buses.iter().chain(tl.audio.fx.iter()).find(|b| b.fx.iter().any(|f| f.id == fx)).map(|b| b.id.clone()))
}

impl eframe::App for MeridianApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The preview textures replaced during the last frame, painted by now (the GPU preview flicker fix).
        crate::gpu::free_retired();
        // R48: the painters' pixel grid, and View › Interface Scale (the harness sets its own scale).
        if self.shot.is_none() {
            ctx.set_zoom_factor(theme::zoom_for(self.prefs.ui_scale, ctx.native_pixels_per_point().unwrap_or(1.0)));
        }
        theme::begin_frame(ctx);
        // R49: the track headers' button set; Identify Displays' numbers while they show.
        ui::set_header_buttons(ctx, &self.prefs.header_buttons);
        ui::monitors::show_identify(ctx, self.offscreen);
        if self.env_dialog && crate::demo::harness_sized(ctx) {
            self.env_dialog = false;
            self.open_from_env(ctx);
        }
        if self.scrub > 0 && crate::demo::harness_sized(ctx) && !self.preview.busy() {
            self.scrub -= 1;
            let fps = self.project.settings.frame_rate.max(1.0);
            self.project.timeline.cursor_position += 1.0 / fps;
            ctx.request_repaint();
        }
        // Playback clock: audio is master while it plays (it wraps loops itself), frame dt otherwise
        if self.playing {
            let now = ctx.input(|i| i.time);
            let end = render::content_end(&self.project);
            let tl = &mut self.project.timeline;
            if let Some(t) = self.audio.position() {
                tl.cursor_position = t;
            } else if self.last_frame_time > 0.0 {
                tl.cursor_position += now - self.last_frame_time;
            }
            let lp = tl.loop_region.filter(|(a, b)| self.looping && b > a);
            if let Some((a, _)) = lp.filter(|&(_, b)| tl.cursor_position >= b) {
                // Loop Playback: jump back to the selection start.
                tl.cursor_position = a;
            } else if lp.is_none() && tl.cursor_position >= end && self.rec_start.is_none() {
                // Playback ends at the last event and stays there (a recording runs on past it).
                tl.cursor_position = end.max(self.play_start);
                self.playing = false;
            }
            self.last_frame_time = now;
            ctx.request_repaint();
        } else {
            self.last_frame_time = 0.0;
        }
        self.tick_cursor_preview();
        self.clock_pos = self.project.timeline.cursor_position;
        // R59: MIDI timecode and clock out, and the chase of timecode in.
        self.tick_midi();
        // R59: External Control (the Mackie Control surface).
        self.tick_control(ctx);
        ui::set_time_text(ctx, self.time_display_text());

        // Keyboard shortcuts, through the keymap (§7); menus and context menus queue theirs for after the UI.
        self.tick_shuttle(ctx);
        self.handle_keys(ctx);
        self.tick_input(ctx);
        self.tick_loudness_log();
        self.tick_sync();
        self.tick_audio_editor(ctx);
        // R57: the preview bus: its fader, a preview's place and picture, the Trimmer's sound.
        self.audio.preview.set_gain(self.prefs.preview_gain);
        self.tick_media_preview(ctx);
        self.tick_trimmer_audio();
        // R31-R33b: a plug-in scan that finished; a plug-in that failed while rendering (it is bypassed).
        if self.plugin_mgr.poll() {
            crate::engine::ofx::set_registry(&self.plugin_mgr.cache, &self.prefs.ofx);
        }
        if let Some(m) = self.plugin_mgr.message.take().or_else(|| crate::engine::ofx::take_events().pop()) {
            self.message = Some(m);
        }
        self.take_ofx_edits();
        self.take_aplug_edits();
        ui::automation::begin_frame(ctx, self.playing);
        let mut menu_action = None;

        // Title: "Untitled - Milan Pro" (in the OS title bar).
        let title = format!(
            "{}{}{} - Milan Pro",
            self.project.name,
            if self.project.read_only { " (read-only)" } else { "" },
            if self.project.modified { " *" } else { "" }
        );
        // R44: what a crash report says about the project (paths only when the privacy option is off). Not from the
        // app's unit tests: the crash report's project is process-wide, and the logger's own test sets it.
        let summary = self.project.summary();
        if !cfg!(test) {
            crate::logger::set_project(
                format!(
                    "{} ({}): {summary}",
                    self.project.name,
                    self.project.path.as_ref().map_or("unsaved".to_string(), |p| p.display().to_string())
                ),
                summary.clone(),
            );
        }
        // R48: only when it changes; a viewport command asks for another frame, so sending it every frame repainted
        // the idle window at the display's refresh rate (144 frames a second on a 144 Hz display).
        if ctx.data(|d| d.get_temp::<String>(egui::Id::new("milan_title"))).as_deref() != Some(title.as_str()) {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("milan_title"), title.clone()));
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        let t = theme::get();

        let mut drag = self.file_drag(ctx);
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.frame)).show(ctx, |ui| {
            let full = ui.max_rect();
            let hover = ctx.input(|i| i.pointer.hover_pos());
            let sizes = self.dock.area_sizes(&t, full, self.prefs.auto_hide_docks, hover, ui::menus::any_open(ctx));
            let a = chrome::areas(&t, full, sizes, self.dock.track_list_w);
            self.dock.tabs_top = self.prefs.tabs_on_top;
            self.dock.bounds = egui::Rect::from_min_max(egui::pos2(full.min.x, a.toolbar.max.y), egui::pos2(full.max.x, a.status.min.y));
            chrome::paint_bands(ui.painter(), &t, &a, full);

            // Menu: its own metal row under the OS title bar; popups get the menu style.
            ui::menus::publish_state(ctx, self.cmd_state());
            chrome::with_menu_style(ctx, &t, || chrome::menu_row(ui, a.menu, ui::draw_menu_bar));

            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(a.toolbar).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let ids = ui::Bar::Main.buttons(&self.prefs.toolbars);
            ui::draw_main_toolbar(&mut row, &ids, &mut self.project, &self.history);

            // Dock windows.
            let mut dock_action = None;
            let mut actions: Vec<WinAction> = Vec::new();
            let mut preview_msg = None;
            let (mut plugin_apply, mut favorites_changed) = (None, false);
            // The engine makes frames only while the Video Preview window is on screen.
            self.preview.visible = false;
            // R14: with the external preview on, "Display frames in Video Preview window during playback" off leaves
            // the window empty while playing.
            self.preview.mute = self.mute_video || (self.external.is_some() && self.playing && !self.prefs.ext_in_window);
            let edit_point = self.edit_point();
            // R8b: this frame's levels for every meter (track headers, Master Bus, Mixing Console).
            let live = self.audio.running() || self.audio.monitoring();
            ui::feed_levels(ctx, &self.audio.meters, &self.audio.mon_meters, &self.audio.master, &self.audio.preview, live);
            // R57: what the Video Preview shows instead of the timeline while a preview plays.
            let mut media_shown = self.media_shown();
            let (fav_before, trim_before, gain_before) =
                (self.explorer.favorites.clone(), (self.trimmer.show_video, self.trimmer.looping), self.prefs.preview_gain);
            let (mut console_prefs, console_open) = (false, self.dock.is_open(Panel::MixingConsole));
            let mut scopes_prefs = false;
            let (mut plugin_rescan, mut ofx_changed) = (false, false);
            let (modal, float_dock) = (self.modal_open(), self.prefs.float_dock());
            // R16a: Edit Details edits as the timeline does; its last edit's ripple, for Post-Edit Ripple.
            let (details_opts, mut details_edit) = (self.edit_opts(), None);
            // R59: the Dashboard's figures, and what Text to Speech and Device Explorer ask for.
            let dash = self.dock.is_open(Panel::Dashboard).then(|| self.dash_info());
            let (mut dash_shown, mut tts_acts, mut dev_acts) = (false, Vec::new(), Vec::new());
            let mut content = |panel, bar: &mut egui::Ui, body: &mut egui::Ui| {
                // R14: keys pressed in a floating window work as in the main window.
                let vctx = bar.ctx().clone();
                if vctx.viewport_id() != egui::ViewportId::ROOT {
                    let blocked = modal || vctx.wants_keyboard_input() || ui::menus::any_open(&vctx);
                    let over_dock = ui::over_plain_key_area(&vctx) | ui::over_tool_window(&vctx);
                    for c in self.keymap.poll(&vctx, ui::keymap::Scope { blocked, over_dock }) {
                        ui::menus::send(&vctx, c);
                    }
                }
                match panel {
                    Panel::ProjectMedia => {
                        ui::draw_media_toolbar(
                            bar,
                            &mut self.project,
                            &mut self.history,
                            &mut self.media_view,
                            &mut self.selected_media,
                            &mut self.sel.clips,
                            &mut actions,
                        );
                        ui::draw_media_browser(
                            body,
                            &mut self.project,
                            &mut self.media_view,
                            &mut self.selected_media,
                            &mut self.sel.clips,
                            &mut self.history,
                            &mut self.thumbs,
                            &mut actions,
                            self.prefs.still_len,
                            self.prefs.auto_crossfade,
                        );
                    }
                    Panel::Explorer => {
                        ui::draw_explorer_toolbar(bar, &mut self.explorer, &mut actions);
                        ui::draw_explorer(body, &mut self.explorer, &mut actions);
                    }
                    Panel::Overlays => {
                        ui::draw_overlays_toolbar(bar, &mut self.overlays);
                        ui::draw_overlays(
                            body,
                            &mut self.overlays,
                            &mut self.project,
                            &mut self.history,
                            &mut self.sel,
                            &mut self.thumbs,
                            &mut actions,
                            self.prefs.still_len,
                        );
                    }
                    Panel::Transitions | Panel::VideoFx | Panel::MediaGenerators | Panel::Compositors => {
                        let k = match panel {
                            Panel::Transitions => 0,
                            Panel::VideoFx => 1,
                            Panel::MediaGenerators => 2,
                            _ => 3,
                        };
                        ui::draw_chooser_toolbar(bar, &mut self.choosers[k]);
                        let out = ui::draw_chooser(body, &mut self.choosers[k], &self.user_presets, &mut self.prefs.fx_favorites);
                        if out.apply.is_some() {
                            plugin_apply = out.apply;
                        }
                        favorites_changed |= out.favorites;
                    }
                    Panel::VideoPreview => {
                        self.preview.visible = true;
                        preview_msg = ui::draw_preview_toolbar(bar, &mut self.preview, &mut self.preview_view, &mut dock_action);
                        let mut pb = Playback { playing: &mut self.playing, looping: &mut self.looping, play_start: self.play_start };
                        // 10.24: the on-screen controls of the OFX FX selected in the FX window.
                        let overlay = self.fx_win.as_ref().and_then(|w| w.overlay_fx(&self.project));
                        ui::draw_preview(
                            body,
                            &mut self.project,
                            &mut self.history,
                            &mut self.preview,
                            &mut self.preview_view,
                            &mut pb,
                            overlay.as_ref(),
                            media_shown.take(),
                            self.motion_tracking.as_mut(),
                        );
                    }
                    Panel::ColorGrading => {
                        ui::color_grading_toolbar(bar, &mut self.grading, &self.project, &self.sel);
                        if let Some(m) = ui::draw_color_grading(body, &mut self.grading, &mut self.project, &mut self.history, &self.sel) {
                            preview_msg = Some(m);
                        }
                    }
                    Panel::Trimmer => {
                        ui::draw_trimmer_toolbar(bar, &mut self.trimmer);
                        let (still, xfade) = (self.prefs.still_len, self.prefs.auto_crossfade);
                        ui::draw_trimmer(
                            body,
                            &mut self.trimmer,
                            &mut self.project,
                            &mut self.history,
                            &mut self.waves,
                            &mut self.thumbs,
                            still,
                            xfade,
                            edit_point.clone(),
                        );
                    }
                    Panel::Properties => {
                        egui::Frame::NONE.inner_margin(6).show(body, |ui| {
                            ui::draw_properties(ui, &self.project, &self.selected_clip, &self.selected_media);
                        });
                    }
                    Panel::MasterBus => {
                        ui::master_bus_toolbar(bar, &self.audio.master, console_open);
                        // The faders edit the project's master gain (saved with it, used by the render).
                        self.master_view.gain = self.project.timeline.master.gain;
                        let fx = !self.project.timeline.master.audio_fx.is_empty();
                        // R10c: an automation fader writes the master's Volume envelope, never the gain.
                        if !ui::master_bus(body, &mut self.master_view, fx, &mut self.project, &mut self.history) {
                            let down = body.input(|i| i.pointer.any_down());
                            set_master_gain(&mut self.project, &mut self.history, &mut self.master_gesture, self.master_view.gain, down);
                        }
                    }
                    Panel::MixingConsole => {
                        console_prefs |= ui::mixer_toolbar(bar, &mut self.prefs.console, &self.audio.master);
                        let preview = self.prefs.preview_fader.then_some((&*self.audio.preview, &mut self.prefs.preview_gain));
                        ui::mixing_console(
                            body,
                            &mut self.console,
                            &self.prefs.console,
                            &mut self.project,
                            &mut self.history,
                            &mut self.sel,
                            preview,
                        );
                    }
                    Panel::EditDetails => {
                        ui::edit_details_toolbar(bar, &mut self.edit_details, &mut self.prefs.edit_details);
                        let (v, cols) = (&mut self.edit_details, &mut self.prefs.edit_details);
                        if let Some(ops) = ui::edit_details(body, v, cols, &mut self.project, &mut self.history, &mut self.sel, &details_opts) {
                            details_edit = Some(ops);
                        }
                        // R16a: a column moved, shown, hidden or a preset saved: kept in the preferences.
                        console_prefs |= std::mem::take(&mut self.edit_details.prefs_changed);
                    }
                    Panel::ProjectNotes => ui::project_notes(body, &mut self.project),
                    Panel::VideoScopes => {
                        // The scopes measure the Video Preview's frame: the engine makes frames while they need them.
                        self.preview.visible |= !self.playing || self.prefs.scopes.while_playing;
                        scopes_prefs |= ui::scopes_toolbar(bar, &mut self.scopes, &mut self.prefs.scopes);
                        let split = self.preview_view.split_snapshot();
                        // R21c: the scopes read the frame's pixels (a frame the GPU composed is read back once).
                        let frame = self.preview.image.as_ref().map(|p| p.image());
                        scopes_prefs |= ui::draw_scopes(body, &mut self.scopes, &mut self.prefs.scopes, frame.as_ref(), split, self.playing);
                    }
                    Panel::LoudnessMeters => ui::loudness_meters(body, &mut self.loudness, &self.audio.loud, &self.prefs.loudness),
                    Panel::PluginManager => {
                        let a = ui::plugin_manager_toolbar(bar, &mut self.plugin_mgr, &mut self.prefs.ofx);
                        let b = ui::plugin_manager(body, &mut self.plugin_mgr, &mut self.prefs.ofx);
                        plugin_rescan |= a.rescan || b.rescan;
                        ofx_changed |= a.prefs_changed || b.prefs_changed;
                    }
                    Panel::TextToSpeech => {
                        let running = self.services.tts_running();
                        tts_acts.extend(ui::text_to_speech(body, &mut self.services.tts, running, self.devices));
                    }
                    Panel::Dashboard => {
                        dash_shown = true;
                        if let Some(d) = &dash {
                            ui::dashboard(body, d);
                        }
                    }
                    Panel::DeviceExplorer => {
                        let import = self.services.import_progress();
                        dev_acts.extend(ui::device_explorer_toolbar(bar, &mut self.services.devx, self.devices, import.is_some()));
                        dev_acts.extend(ui::device_explorer(body, &mut self.services.devx, &mut self.thumbs, self.devices, import));
                    }
                }
            };
            self.dock.show(ui, a.dock, &mut content);
            self.dock.show_floating(ctx, self.offscreen, float_dock, &mut content);
            if let Some(ops) = details_edit {
                self.last_edit = (self.history.generation(), ops);
            }
            for a in tts_acts {
                self.tts_action(ctx, a);
            }
            for a in dev_acts {
                self.device_action(ctx, a);
            }
            if dash_shown {
                self.want_dashboard(ctx);
            }
            // R31: Rescan reads every OFX plug-in again; a plug-in turned on or off changes what the choosers offer and
            // what renders; a folder added or removed is searched.
            if ofx_changed {
                self.save_prefs();
                crate::engine::ofx::set_registry(&self.plugin_mgr.cache, &self.prefs.ofx);
                crate::engine::ofx::clear_failures();
            }
            if plugin_rescan || ofx_changed {
                self.plugin_mgr.rescan(Some(ctx), &self.prefs.ofx, plugin_rescan);
            }
            // R57: the Explorer's Favorites, the Trimmer's toggles and the preview fader are kept in the preferences.
            let trim_now = (self.trimmer.show_video, self.trimmer.looping);
            let r57_prefs = self.explorer.favorites != fav_before || trim_now != trim_before || self.prefs.preview_gain != gain_before;
            if r57_prefs {
                self.prefs.explorer_favorites = self.explorer.favorites.clone();
                (self.prefs.trimmer_video, self.prefs.trimmer_loop) = trim_now;
            }
            if console_prefs || scopes_prefs || (r57_prefs && !ctx.input(|i| i.pointer.any_down())) {
                self.save_prefs();
            }
            if preview_msg.is_some() {
                self.message = preview_msg;
            }
            if favorites_changed {
                self.save_prefs();
            }
            if let Some(d) = plugin_apply {
                self.apply_plugin(d);
            }
            for act in actions {
                match act {
                    WinAction::OpenTrimmer(path) => {
                        self.trimmer.open(path);
                        self.dock.open(Panel::Trimmer);
                    }
                    WinAction::Show(p) => self.dock.open(p),
                    WinAction::Import(paths) => self.import_new(ctx, paths),
                    WinAction::CreateProxy(items) => self.proxies.add(&items),
                    WinAction::OpenNested(path) => self.open_nested(&path, 0.0),
                    WinAction::FileProps(id) => self.open_file_props(ctx, &id),
                    WinAction::MissingMedia => self.open_missing_media(false),
                    WinAction::DetectScenes(ids, follow) => self.ask_scenes(ids, follow),
                    WinAction::MeasureLoudness(ids) => self.measure_loudness(ids),
                    WinAction::Preview(i) => self.preview_media(i),
                    WinAction::PreviewFile(path) => self.preview_file(path),
                    WinAction::OpenTrimmerItem(path, id) => {
                        self.trimmer.open_item(path, Some(id));
                        self.dock.open(Panel::Trimmer);
                    }
                    WinAction::OpenParent(id) => self.open_parent(ctx, &id),
                    WinAction::Refresh(ids) => self.refresh_media(ctx, &ids),
                    WinAction::DetectTempo(ids) => self.detect_tempo(ctx, &ids, false),
                    WinAction::AddAsCdTrack(id) => self.add_as_cd_track(&id),
                }
            }
            menu_action = menu_action.or(dock_action);

            // Docking area / timeline splitters.
            for area in Area::ALL {
                let (k, d) = (area as usize, a.dock[area as usize]);
                if !a.split[k].is_positive() || d.height() < 20.0 {
                    continue; // none, or an auto-hidden edge
                }
                let split = ui.interact(a.split[k], ui.id().with(("main_split", k)), egui::Sense::drag());
                if split.hovered() || split.dragged() {
                    ctx.set_cursor_icon(if area.across() { egui::CursorIcon::ResizeVertical } else { egui::CursorIcon::ResizeHorizontal });
                }
                if split.dragged() {
                    let m = split.drag_delta();
                    let size = match area {
                        Area::Top => d.height() + m.y,
                        Area::Bottom => d.height() - m.y,
                        Area::Left => d.width() + m.x,
                        Area::Right => d.width() - m.x,
                    };
                    *self.dock.size_mut(area) = Some(size.max(ui::dock::MIN_AREA));
                }
            }
            // A press in the timeline gives it the focus back (Next/Previous Window go on from there).
            if ctx.input(|i| i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|p| a.timeline.contains(p))) {
                self.dock.focus = None;
            }

            let mut tl = ui.new_child(egui::UiBuilder::new().max_rect(a.timeline));
            tl.set_clip_rect(a.timeline);
            let opts = self.edit_opts();
            let crumbs = if self.prefs.nested_breadcrumb { self.crumbs() } else { Vec::new() };
            let dragged = ui::draw_timeline(
                &mut tl,
                &mut self.project,
                &mut self.sel,
                &mut self.drag_state,
                &mut self.env_drag,
                &mut self.timeline_scroll_y,
                &mut self.history,
                opts,
                &mut self.waves,
                &mut self.thumbs,
                self.playing,
                &mut self.dock.track_list_w,
                &mut drag,
                &crumbs,
            );
            if let Some(op) = dragged {
                // Auto Ripple already rippled it; otherwise Post-Edit Ripple can.
                self.last_edit = (self.history.generation(), if opts.ripple.is_some() { Vec::new() } else { op });
            }
            // The Rate area spans the horizontal scrollbar row and the transport row (§5.9.3).
            let rate = a.rate.with_min_y(a.timeline.max.y - t.m.hscroll_h);
            match ui::draw_rate(ui, rate, self.playing) {
                // The Rate slider shuttles while it is dragged (not while playing) and springs back to 0.
                Some(r) if !self.playing => (self.shuttle, self.rate_drag) = (if r.abs() < 0.01 { 0.0 } else { r as f64 }, true),
                None if self.rate_drag => (self.shuttle, self.rate_drag) = (0.0, false),
                _ => {}
            }
            let ids = ui::Bar::Timeline.buttons(&self.prefs.toolbars);
            ui::draw_transport(
                ui,
                a.transport,
                &ids,
                TransportState {
                    project: &mut self.project,
                    history: &self.history,
                    playback: Playback { playing: &mut self.playing, looping: &mut self.looping, play_start: self.play_start },
                },
            );
            // Last, so hovered-command hints from every bar this frame are shown.
            let msg = self
                .message
                .clone()
                .or_else(crate::engine::ram_status_text)
                .or_else(|| self.audio.status())
                .or_else(|| self.preview.error.clone())
                .or_else(|| self.autosave.error());
            // A render's progress first, then the video proxies'.
            let (rendering, proxies) = (self.queue.status(), self.proxies.status());
            let syncing = self.syncing.as_ref().map(|s| format!("Synchronizing audio: {:.0}%", s.job.progress() * 100.0));
            let progress = rendering.as_deref().map(|s| (s, "Stop the render")).or(proxies.as_deref().map(|s| (s, "Stop creating video proxies")));
            let progress = progress.or(syncing.as_deref().map(|s| (s, "Stop synchronizing (nothing moves)")));
            // R45b: "Importing 3 of 40"; Cancel adds the files already read.
            let importing = self.import_progress();
            let progress = progress.or(importing.as_deref().map(|s| (s, "Stop importing (the files already read are added)")));
            // 14.14: "Measuring loudness 2 of 5" / "Detecting scenes 43%"; Cancel stops it (not measured again by itself).
            let analysing = self.analyzer.status();
            let progress = progress.or(analysing.as_deref().map(|s| (s, "Stop analysing the media")));
            if ui::draw_status_bar(ui, a.status, &self.project, msg.as_deref(), progress) {
                if rendering.is_none() && proxies.is_none() && self.syncing.is_none() && importing.is_some() {
                    self.cancel_import();
                } else if rendering.is_none() && proxies.is_none() && self.syncing.is_none() && analysing.is_some() {
                    self.analyzer.cancel();
                } else if rendering.is_some() {
                    self.queue.cancel_running();
                } else if proxies.is_some() {
                    self.proxies.cancel();
                } else if let Some(s) = &self.syncing {
                    s.job.cancel();
                }
            }
        });
        self.sync_sel();
        if let Some(k) = ui::take_crumb(ctx) {
            self.up_to(ctx, k);
        }
        self.show_external(ctx);
        if self.splash.as_mut().is_some_and(|s| !s.show(ctx)) {
            self.splash = None;
        }

        if ctx.input(|i| i.viewport().close_requested()) && self.rec_start.is_some() {
            // The take goes on the timeline first, so the save prompt below covers it.
            self.stop_recording();
            self.recorded = None;
        }
        let closing = ctx.input(|i| i.viewport().close_requested());
        if closing && self.queue.busy() && self.exit_choice.is_none() {
            // R12: a render is running: wait, cancel it, or keep it for the next start.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.render_guard = Some(false);
        } else if closing && (self.project.modified || !self.parents.is_empty()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // R6b: inside a nested timeline, each project up to the top asks to save first.
            self.request(ctx, MenuAction::Exit);
        }
        if let Some(a) = menu_action {
            self.exec(ctx, Command::from(a));
        }
        self.run_bus(ctx);
        // A time selection is noted for Backspace once settled (not while the loop bar or a rubber band is dragged).
        if self.cursor_preview.is_none() && !ctx.input(|i| i.pointer.any_down()) {
            self.sel_history.observe(self.project.timeline.loop_region);
        }
        match ui::take_tool(ctx) {
            Some(ui::ToolWin::PanCrop(id)) => self.pan_crop = ui::PanCropWin::open(&self.project, &id),
            Some(ui::ToolWin::TrackMotion(id)) => self.track_motion = ui::TrackMotionWin::open(&self.project, &id),
            Some(ui::ToolWin::ParentMotion(id)) => self.track_motion = ui::TrackMotionWin::open_parent(&self.project, &id),
            Some(ui::ToolWin::Fx(target)) => self.open_fx(target),
            Some(ui::ToolWin::Surround(id)) => self.surround = ui::SurroundWin::open(&self.project, &id),
            None => {}
        }
        if let Some(h) = ui::take_hint(ctx) {
            self.message = Some(h);
        }
        // Before the media added below is offered for auto proxies: an imported project is opened, not imported media.
        self.poll_vegas(ctx);
        self.show_dialogs(ctx);
        let overlay_dir = match (self.demo, &self.prefs.overlay_library) {
            (true, _) => self.overlays.lib.dir.clone(),
            (false, Some(d)) => d.clone(),
            (false, None) => crate::overlays::default_library(),
        };
        ui::overlay_dialogs(ctx, &mut self.overlays, overlay_dir);
        // R8c: after every control has drawn (the FX window too), and before the plan below picks up the writes.
        ui::automation::chooser(ctx, &mut self.project, &mut self.history);
        ui::automation::end_frame(ctx, &mut self.project);
        // Files dropped on the timeline are placed once probed; dropped from Windows anywhere else, only imported
        // (§5.4). Both reuse the probes started while the files hovered.
        if let Some((paths, track, time, mode)) = drag.dropped_at.take() {
            self.stage_import(ctx, paths, Some(Some((track, time, mode))));
        } else if drag.os_dropped {
            self.stage_import(ctx, drag.files, Some(None));
        }
        // Media added below (drops and imports append to the pool) may get a video proxy automatically.
        let pool_len = self.project.media_pool.len();
        // Not during an event drag: it restores the tracks from its start every frame and would wipe the drop out.
        while !self.dragging() {
            let Some(placed) = self.file_drop.poll(&mut self.project, self.prefs.still_len, self.prefs.auto_crossfade) else { break };
            if let Some(before) = placed.before {
                // Overlays dropped onto new tracks get their blend, in the drop's own undo step.
                for p in crate::overlays::blend_new_tracks(&mut self.project, &before, &placed.ids, &self.overlays.lib.index) {
                    self.overlays.lib.used(&p);
                }
                self.history.push(before);
            }
            // R10b: a placed audio event whose media has more than one audio stream says so, and how to add the rest.
            let streams = placed
                .ids
                .iter()
                .filter_map(|id| self.project.timeline.audio_tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == *id))
                .filter_map(|c| crate::edit::media_of(&self.project, c))
                .map(|m| m.audio_streams)
                .max()
                .unwrap_or(0);
            if !placed.ids.is_empty() {
                (self.sel.clips, self.sel.list_focus) = (placed.ids, false);
            }
            self.message = if !placed.errors.is_empty() {
                Some(format!("Import failed: {}", placed.errors.join("; ")))
            } else if placed.unstamped > 0 {
                // R57: Broadcast Wave files without a time reference are imported, not placed.
                Some(format!("Broadcast Wave: {} of the files had no time reference and were only imported", placed.unstamped))
            } else if placed.refused {
                Some("Drop refused: the track is locked".to_string())
            } else {
                (streams > 1).then(|| {
                    format!("The media has {streams} audio streams: Event › Stream › Add All Streams as Tracks puts each one on a track of its own")
                })
            };
        }
        // Not during a drag either: its undo step was cloned at its start, without this media (it waits queued).
        while !self.dragging() {
            let Some(batch) = self.importer.poll() else { break };
            let before = self.project.clone();
            let (ok, errors): (Vec<_>, Vec<_>) = batch.into_iter().map(|(_, r)| r).partition(Result::is_ok);
            let mut errors: Vec<String> = errors.into_iter().filter_map(Result::err).collect();
            let ok: Vec<crate::project::MediaItem> = ok.into_iter().filter_map(Result::ok).collect();
            // R45b: a file already in the project under another path waits for "Add Anyway / Use Existing".
            let ok = self.hold_duplicates(ok);
            // R37: an unsupported codec imports offline and says so, rather than failing at preview time.
            errors.extend(ok.iter().filter_map(|m| Some(format!("{} imported offline: {}", m.name, m.unsupported.as_deref()?))));
            // Files imported twice (two drops or picks before the first probe finished) are added once.
            if crate::media::merge_new(&mut self.project.media_pool, ok) {
                self.history.push(before);
                self.project.mark_modified();
            }
            self.message = (!errors.is_empty()).then(|| format!("Import: {}", errors.join("; ")));
        }
        if self.prefs.auto_proxy {
            let added = self.project.media_pool.get(pool_len..).unwrap_or_default();
            self.proxies.add(added.iter().filter(|m| crate::proxy::wants_auto(m)));
        }
        self.proxies.scan(&crate::repaint(ctx), &self.project.media_pool);
        if let Some(e) = self.proxies.poll() {
            self.message = Some(e);
        }
        if self.proxies.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        self.normalizer.tick(&crate::repaint(ctx), &mut self.project);
        self.tick_analysis(ctx);
        self.apply_tempos();
        self.tick_renders(ctx);
        self.tick_cd(ctx);
        self.tick_services(ctx);
        self.render.quickfade = self.prefs.quickfade;
        if self.render.show(ctx, &self.project, &mut self.prefs, &mut self.queue) {
            self.save_prefs();
        }
        if let Some((id, at)) = self.render.new_track.take() {
            self.new_tracks.push((id, at, self.project_serial));
        }
        self.queue_win.show(ctx, &mut self.queue);
        // R49: "Start all new projects with these settings" changes the preferences.
        if let Some(default) = self.settings.show(ctx, &mut self.project, &mut self.history, &self.prefs.new_project) {
            self.prefs.new_project = default;
            self.save_prefs();
        }
        if self.rel.autosave {
            let parents: Vec<&Project> = self.parents.iter().map(|p| &p.project).collect();
            if let Some(after) = self.autosave.tick(
                ctx.input(|i| i.time),
                &self.project,
                &parents,
                self.prefs.autosave_minutes(),
                self.prefs.autosave_keep.clamp(1, 20),
            ) {
                ctx.request_repaint_after(after);
            }
        }

        // A clip selection replaces a media selection in Properties.
        if self.selected_clip.is_some() {
            self.selected_media = None;
        }

        // Start/stop video and audio on play state changes, seeks and loop changes. Edits while playing
        // are heard through a live plan swap, not a restart.
        if self.playing && !self.was_playing && self.looping {
            // Loop Playback starts inside the selection.
            let tl = &mut self.project.timeline;
            if let Some((a, _)) = tl.loop_region.filter(|&(a, b)| b > a && (tl.cursor_position < a || tl.cursor_position >= b)) {
                tl.cursor_position = a;
            }
        }
        if self.rec_start.is_some() && self.playing && (self.project.timeline.cursor_position != self.clock_pos || self.looping) {
            // A seek or Loop Playback would play from elsewhere while the file runs on: the take ends here.
            self.stop_recording();
            self.message.get_or_insert_with(|| "Recording stopped: the cursor moved.".into());
        }
        let cursor = self.project.timeline.cursor_position;
        if self.playing && !self.was_playing {
            self.play_start = cursor;
        }
        // Video and audio play on through loop wraps (both wrap themselves); a seek or a new loop region restarts them.
        let tl = &self.project.timeline;
        let lp = tl.loop_region.filter(|&(a, b)| self.looping && b > a);
        (self.audio.bypass_fx, self.audio.quickfade, self.audio.metronome) = (self.bypass_audio_fx, self.prefs.quickfade, self.prefs.metronome);
        self.tick_multicam();
        // R9: Preferences › Audio Device takes effect (a recording keeps its device until it stops); the device opens,
        // recovers, and the input monitor follows the armed tracks and input busses.
        if self.rec_start.is_none() {
            self.audio.configure(self.prefs.device());
        }
        self.audio.tick();
        self.audio.set_monitor(crate::audio::MonPlan::new(&self.project, self.playing, self.rec_start.is_some(), cursor));
        if self.playing != self.was_playing || (self.playing && (cursor != self.clock_pos || lp != self.play_loop)) {
            self.audio.stop();
            self.shuttle_audio = None;
            if self.playing {
                self.preview.play(lp);
                self.audio.start(&crate::repaint(ctx), &self.project, cursor, lp, 1.0);
            } else {
                self.preview.stop();
            }
            self.play_loop = lp;
            self.was_playing = self.playing;
        } else if self.playing {
            if self.audio.stalled() {
                // The device stopped asking for samples (unplugged): the frame clock moves the playhead until it is back.
                self.audio.reopen();
            } else if !self.audio.running() {
                // The device has (re)opened: carry on from the cursor.
                self.audio.start(&crate::repaint(ctx), &self.project, cursor, lp, 1.0);
            } else {
                self.audio.set_plan(&self.project);
            }
        }
        // Playback follows the project's master gain also while the Master Bus window is closed (an opened project, Undo).
        self.audio.master.set_gain(if self.mute_audio { [0.0; 2] } else { self.project.timeline.master.gain });
        // Thumbnail and waveform decodes wait while playing.
        self.thumbs.set_paused(self.playing);
        self.waves.set_paused(self.playing);

        // R23: the prerendered sections of this project (its folder under Preferences › Video's).
        crate::engine::prerender::sync(&self.project, self.prefs.prerender_folder.as_deref());
        // After the timeline and the play edges, so this frame's cursor/clip edits are what gets requested.
        self.preview.update(&self.project);
        // MILAN_UPDATE_AUTO: the app being updated takes no screenshot; the relaunched one shots its final message.
        let updating = self.updater.auto && !matches!(self.updater.state, crate::updater::State::Message(_));
        if let Some(shot) = self.shot.as_mut().filter(|_| !updating) {
            let busy = self.preview.busy() || self.trimmer.busy() || self.waves.pending() || self.thumbs.pending() || self.overlays.lib.busy();
            // R23: a RAM preview build or a prerender in progress.
            let busy = busy || crate::engine::ram_status().building.is_some() || self.prerender.as_ref().is_some_and(|d| d.running());
            // OFX plug-ins' chooser tiles on their way from the plug-in host.
            let busy = busy || crate::engine::thumbs::hosted::pending() > 0;
            // 10.24: an OFX overlay still being drawn.
            let busy = busy || crate::engine::ofx::overlay::busy();
            shot.tick(ctx, busy || self.env_dialog || self.scrub > 0);
        }
    }

    /// The window layout comes back at the next launch. Only the layout is written, over what is on disk, so
    /// another window's preferences (recent projects) are kept.
    #[cfg(feature = "glow")]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.exit();
    }

    #[cfg(not(feature = "glow"))]
    fn on_exit(&mut self) {
        self.exit();
    }
}

impl MeridianApp {
    /// `App::on_exit` (its signature depends on the painter feature).
    fn exit(&mut self) {
        // R34b: plug-in editor windows close with Milan (their hosts die with it too, in the Job Object).
        crate::engine::aplug::close_editors();
        if self.rel.autosave {
            self.autosave.clean_exit();
        }
        if self.demo || self.shot.is_some() {
            return;
        }
        let Some(mut p) = Prefs::try_load() else {
            log::warn!("could not read the preferences; the window layout is not saved");
            return;
        };
        p.layouts.insert(layout_key("last"), self.dock.layout(""));
        p.overlays_placed = true; // this layout has the Overlays window placed already (or closed on purpose)
        if let Err(e) = p.save() {
            log::warn!("could not save the window layout: {e}");
        }
    }
}

/// The dock: the default, then the last layout if there is one.
fn last_dock(prefs: &Prefs, t: &Theme) -> Dock {
    let mut d = Dock::new(t);
    if let Some(l) = prefs.layouts.get(&layout_key("last")) {
        d.apply(l, t);
    }
    d
}

/// Apply the Master Bus faders' `gain` to the project: one undo step per gesture (a drag, a click, a wheel step or a
/// double-click reset), like the track faders, so Undo never reverts the master gain as a side effect of another edit.
fn set_master_gain(project: &mut Project, history: &mut History, gesture: &mut bool, gain: [f32; 2], pointer_down: bool) {
    let changed = gain != project.timeline.master.gain;
    if changed {
        if !*gesture {
            history.push(project.clone());
        }
        project.timeline.master.gain = gain;
        project.mark_modified();
    }
    *gesture = pointer_down && (*gesture || changed);
}

/// Tests: the app without a window, to drive its state and dialogs' answers directly.
#[cfg(test)]
impl MeridianApp {
    /// The app as it starts (`Launch::headless`: an empty project, default preferences, no device, no plug-in folder,
    /// nothing written to AppData), and the egui context it was made with.
    pub(crate) fn headless() -> (Self, egui::Context) {
        let ctx = egui::Context::default();
        let launch = Launch { demo: true, screenshot: None, panels: Vec::new(), drop_at: None, rollback_offer: false, headless: true };
        let app = Self::new(&eframe::CreationContext::_new_kittest(ctx.clone()), launch);
        (app, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The headless app starts on an empty project and writes nothing of its own.
    #[test]
    fn headless_app_starts_empty() {
        let (app, _ctx) = MeridianApp::headless();
        assert_eq!(app.project.name, "Untitled");
        assert!(!app.project.modified && !app.devices && !app.rel.autosave && app.confirm.is_none());
    }

    /// The text shapes of one full frame of `app` on a 1920x1080 screen.
    fn frame_texts(app: &mut MeridianApp, ctx: &egui::Context) -> Vec<String> {
        use eframe::App;
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0))), ..Default::default() };
        let mut frame = eframe::Frame::_new_kittest();
        let out = ctx.run(raw, |ctx| app.update(ctx, &mut frame));
        out.shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect()
    }

    /// View › Event Length shows each event's length on it (it only checked the menu item).
    #[test]
    fn view_event_length_shows_the_lengths() {
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        app.project.timeline.video_tracks[0].clips.push(crate::project::Clip::new("talk", 1.0, 7.5));
        let len = ui::short_tc(7.5, app.project.settings.frame_rate);
        let off = frame_texts(&mut app, &ctx);
        app.exec(&ctx, Command::EventLength);
        assert!(app.prefs.event_length);
        let on = frame_texts(&mut app, &ctx);
        assert!(!off.contains(&len), "{len} shown with the option off: {off:?}");
        assert!(on.contains(&len), "{len} not shown: {on:?}");
    }

    /// The OFX test bundle (tools/ofx-test-plugin), built and placed in a folder of its own under the temp folder.
    fn ofx_test_bundle() -> std::path::PathBuf {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
        let target = repo.join("target").join("ofx-test-plugin");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let mut cmd = std::process::Command::new(cargo);
        cmd.args(["build", "--release", "--offline", "--quiet", "--manifest-path"])
            .arg(repo.join("tools").join("ofx-test-plugin").join("Cargo.toml"))
            .arg("--target-dir")
            .arg(&target);
        let st = crate::engine::proc::output(&mut cmd).expect("cargo runs");
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let dir = std::env::temp_dir().join("milan-agent").join("ofx-app").join(format!("bundles-{}", std::process::id()));
        let win64 = dir.join("MilanTest.ofx.bundle").join("Contents").join("Win64");
        std::fs::create_dir_all(&win64).unwrap();
        std::fs::copy(target.join("release").join("milan_ofx_test.dll"), win64.join("MilanTest.ofx")).unwrap();
        dir
    }

    /// OFX parameter interacts and curves in the FX window (after `cargo build --release`): "Test Curves" on the Video
    /// Output shows its Level interact, drawn by the plug-in in its row; a pen drag across it, made of synthetic input,
    /// sets Level where the pen let go as one undo step, which Undo takes back. A click in its curve editor adds a point
    /// to the curve on top (red), one undo step, sent to the plug-in as that curve.
    #[test]
    #[ignore]
    fn ofx_param_interact_and_curve_edit_in_the_fx_window() {
        use crate::engine::ofx;
        use eframe::App;
        let cache = ofx::scan::scan_all(&[ofx_test_bundle()], &[], &ofx::ScanCache::default(), false, &ofx::scan::describe_binary);
        ofx::set_registry(&cache, &Default::default());
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let info = crate::engine::plugins::find("ofx:com.meridiannle.test.curves@1").expect("the test bundle's Test Curves");
        let fx = crate::engine::plugins::new_fx(info, None);
        let id = fx.id.clone();
        app.project.timeline.master.video_fx.push(fx);
        app.open_fx(crate::edit::FxTarget::VideoOutput);
        let mut frame = eframe::Frame::_new_kittest();
        let mut d = ui::input::Driver::with(ctx.clone());
        let mine = |app: &MeridianApp| app.project.timeline.master.video_fx.iter().find(|f| f.id == id).unwrap().clone();
        let level = |app: &MeridianApp| crate::engine::plugins::eval(&mine(app), 0.0).unwrap().f("level");
        // The interact is drawn in the plug-in host, then in its row.
        let mut rect = None;
        for _ in 0..500 {
            d.frame(vec![], |c| app.update(c, &mut frame));
            let r = app.fx_win.as_ref().and_then(|w| w.ofx_rect(&id, "level"));
            if let (Some(s), Some(r)) = (ofx::overlay::shown_param(&id, "level"), r) {
                assert!(s.error.is_none(), "{:?}", s.error);
                if !s.drawing.cmds.is_empty() {
                    rect = Some(r);
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let rect = rect.expect("the Level interact is drawn in the FX window");
        assert_eq!((rect.width(), rect.height()), (240.0, 40.0), "its preferred size");
        let steps = app.history.lens().0;
        assert_eq!(level(&app), 1.0);
        // A drag from a quarter to half way along its bar (2 pixels of edge each side).
        let at = |f: f32| egui::pos2(rect.min.x + 2.0 + (rect.width() - 4.0) * f, rect.center().y);
        d.drag(at(0.25), at(0.5), 5, |c| app.update(c, &mut frame));
        assert!(ofx::overlay::settle(std::time::Duration::from_secs(20)));
        for _ in 0..5 {
            d.frame(vec![], |c| app.update(c, &mut frame));
        }
        assert!((level(&app) - 0.5).abs() < 0.01, "Level {}", level(&app));
        assert_eq!(app.history.lens().0, steps + 1, "the drag is one undo step");
        app.exec(&ctx, Command::Undo);
        assert_eq!(level(&app), 1.0, "Undo takes the drag back");
        // A click in the middle of the curve well, above red's straight line: a point there.
        let well = app.fx_win.as_ref().and_then(|w| w.ofx_rect(&id, "curve")).expect("the curve editor");
        let steps = app.history.lens().0;
        let q = egui::pos2(well.min.x + well.width() * 0.5, well.min.y + well.height() * 0.25);
        d.click(q, |c| app.update(c, &mut frame));
        for _ in 0..3 {
            d.frame(vec![], |c| app.update(c, &mut frame));
        }
        let text = mine(&app).text.get("curve").cloned().expect("the curves are in the project");
        let red = ofx::proto::parse_curves(&text, 3).remove(0);
        assert_eq!(red.len(), 3, "{text}");
        assert!((red[1][0] - 0.5).abs() < 0.01 && (red[1][1] - 0.75).abs() < 0.01, "{red:?}");
        assert_eq!(app.history.lens().0, steps + 1, "one undo step");
        ofx::close_hosts();
    }

    /// 10.24 acceptance (after `cargo build --release`: the plug-in host and the test bundle): the OFX FX selected in the
    /// FX window ("Test Crosshair" on the Video Output) draws its overlay over the Video Preview; a pen drag of its
    /// crosshair there, made of synthetic input, moves its Center parameter to where the pen let go and is one undo
    /// step, which Undo takes back.
    #[test]
    #[ignore]
    fn ofx_overlay_drag_is_one_undo_step() {
        use crate::engine::ofx;
        use eframe::App;
        let cache = ofx::scan::scan_all(&[ofx_test_bundle()], &[], &ofx::ScanCache::default(), false, &ofx::scan::describe_binary);
        ofx::set_registry(&cache, &Default::default());
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let info = crate::engine::plugins::find("ofx:com.meridiannle.test.crosshair@1").expect("the test bundle's Test Crosshair");
        let fx = crate::engine::plugins::new_fx(info, None);
        let id = fx.id.clone();
        app.project.timeline.master.video_fx.push(fx);
        app.open_fx(crate::edit::FxTarget::VideoOutput);
        let mut frame = eframe::Frame::_new_kittest();
        let mut d = ui::input::Driver::with(ctx.clone());
        let center = |app: &MeridianApp| {
            let fx = app.project.timeline.master.video_fx.iter().find(|f| f.id == id).unwrap();
            let e = crate::engine::plugins::eval(fx, 0.0).unwrap();
            (e.f("center.x"), e.f("center.y"))
        };
        // The overlay is drawn in the plug-in host, then over the preview.
        let mut drawn = None;
        for _ in 0..500 {
            d.frame(vec![], |c| app.update(c, &mut frame));
            if let (Some(s), Some(last)) = (ofx::overlay::shown(&id), app.preview_view.ofx_overlay().last) {
                assert!(s.error.is_none(), "{:?}", s.error);
                if !s.drawing.cmds.is_empty() {
                    drawn = Some(last);
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let (rect, to_screen) = drawn.expect("the overlay is drawn over the Video Preview");
        assert!(rect.width() > 100.0, "{rect:?}");
        // Its starting values are in the project (no undo step for them).
        let steps = app.history.lens().0;
        assert_eq!(center(&app), (0.5, 0.5));
        let s = &app.project.settings;
        let (cw, ch) = (s.width as f64 * if s.par > 0.0 { s.par } else { 1.0 }, s.height as f64);
        let (x, y) = to_screen.apply(cw / 2.0, ch / 2.0);
        let (from, to) = (egui::pos2(x as f32, y as f32), egui::pos2(x as f32 + 60.0, y as f32 - 30.0));
        d.drag(from, to, 5, |c| app.update(c, &mut frame));
        assert!(ofx::overlay::settle(std::time::Duration::from_secs(20)));
        for _ in 0..5 {
            d.frame(vec![], |c| app.update(c, &mut frame));
        }
        let (cx, cy) = to_screen.inverse().unwrap().apply(to.x as f64, to.y as f64);
        let (gx, gy) = center(&app);
        assert!(
            ((gx as f64) - cx / cw).abs() < 1e-3 && ((gy as f64) - cy / ch).abs() < 1e-3,
            "Center {gx}, {gy}; the pen let go at {}, {}",
            cx / cw,
            cy / ch
        );
        assert!(gx > 0.5 && gy > 0.5, "right and up");
        assert_eq!(app.history.lens().0, steps + 1, "the drag is one undo step");
        app.exec(&ctx, Command::Undo);
        assert_eq!(center(&app), (0.5, 0.5), "Undo takes the drag back");
        ofx::close_hosts();
    }

    #[test]
    fn master_fader_gesture_is_one_undo_step() {
        let (mut p, mut h, mut g) = (Project::new("t"), History::default(), false);
        // A drag over three frames, then release: one step.
        for v in [0.9, 0.7, 0.5] {
            set_master_gain(&mut p, &mut h, &mut g, [v, v], true);
        }
        set_master_gain(&mut p, &mut h, &mut g, [0.5, 0.5], false);
        assert_eq!(h.lens(), (1, 0));
        assert!(p.modified);
        // A wheel step (no button down) is its own step; an unchanged frame adds none.
        set_master_gain(&mut p, &mut h, &mut g, [0.4, 0.4], false);
        set_master_gain(&mut p, &mut h, &mut g, [0.4, 0.4], false);
        assert_eq!(h.lens(), (2, 0));
        h.undo(&mut p);
        assert_eq!(p.timeline.master.gain, [0.5, 0.5]);
        h.undo(&mut p);
        assert_eq!(p.timeline.master.gain, [1.0, 1.0]);
    }

    #[test]
    fn layouts_save_and_restore() {
        let t = Theme::new();
        let mut prefs = Prefs::default();
        assert_eq!(last_dock(&prefs, &t).groups, Dock::new(&t).groups);
        // SaveLayoutUser(3), a move, LayoutUser(3): the groups come back.
        let mut d = last_dock(&prefs, &t);
        d.toggle(Panel::MasterBus);
        prefs.layouts.insert(layout_key(3), d.layout("Three"));
        let saved = d.groups.clone();
        d.open(Panel::Properties);
        d.toggle(Panel::VideoPreview);
        assert_ne!(d.groups, saved);
        d.apply(&prefs.layouts[&layout_key(3)], &t);
        assert_eq!(d.groups, saved);
        // The last layout comes back at the next start.
        prefs.layouts.insert(layout_key("last"), d.layout(""));
        assert_eq!(last_dock(&prefs, &t).groups, saved);
    }

    /// Create Subclip asks for the name in VEGAS's dialog, opening with "<media> Subclip n" selected: what is typed and
    /// Enter make and name it in one undo step, the event then using it. The Trimmer's Create Subclip asks the same way;
    /// Esc makes none. Reset Pitch (Ctrl+Shift+=) is one undo step too.
    #[test]
    fn create_subclip_asks_for_its_name_and_reset_pitch() {
        use crate::project::{Clip, MediaItem, MediaType};
        use eframe::App;
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let m = MediaItem {
            id: "m".into(),
            name: "clip".into(),
            duration: 20.0,
            media_type: MediaType::Video,
            width: Some(1280),
            height: Some(720),
            sample_rate: Some(48000),
            ..Default::default()
        };
        app.project.media_pool.push(m.clone());
        let mut v = Clip::from_media(&m, 2.0);
        (v.in_point, v.duration) = (3.0, 4.0);
        let vid = v.id.clone();
        app.project.timeline.video_tracks[0].clips.push(v);
        app.sel.clips = vec![vid.clone()];
        app.exec(&ctx, Command::CreateSubclip);
        assert_eq!(app.subclip_ask.as_ref().map(|d| d.name.as_str()), Some("clip Subclip 1"));
        assert_eq!((app.project.media_pool.len(), app.history.lens().0), (1, 0), "nothing made before OK");
        let mut frame = eframe::Frame::_new_kittest();
        let mut d = ui::input::Driver::with(ctx.clone());
        for _ in 0..3 {
            d.frame(vec![], |c| app.update(c, &mut frame));
        }
        d.type_text("Interview A", |c| app.update(c, &mut frame));
        let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        d.frame(vec![enter(true), enter(false)], |c| app.update(c, &mut frame));
        d.frame(vec![], |c| app.update(c, &mut frame));
        assert!(app.subclip_ask.is_none(), "Enter is OK");
        let sub = app.project.media_pool.iter().find(|s| s.subclip.is_some()).expect("a subclip").clone();
        assert_eq!((sub.name.as_str(), sub.duration, app.history.lens().0), ("Interview A", 4.0, 1));
        assert_eq!(app.project.clip(&vid).unwrap().media_id.as_deref(), Some(sub.id.as_str()), "the event uses it");
        // The Trimmer's Create Subclip (its in/out range) opens the dialog through the context; Esc cancels.
        ui::dialogs::subclip::request(&ctx, ui::dialogs::SubclipFrom::Range { media: "m".into(), start: 1.0, len: 2.0 });
        d.frame(vec![], |c| app.update(c, &mut frame));
        assert_eq!(app.subclip_ask.as_ref().map(|d| d.name.as_str()), Some("clip Subclip 2"));
        let esc = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        d.frame(vec![esc(true), esc(false)], |c| app.update(c, &mut frame));
        d.frame(vec![], |c| app.update(c, &mut frame));
        assert!(app.subclip_ask.is_none() && app.project.media_pool.len() == 2 && app.history.lens().0 == 1);
        // Generated media cannot make one: a message, no dialog.
        app.project.media_pool[0].generator = Some(crate::engine::plugins::new_fx(crate::engine::plugins::find("milan.gen.solid").unwrap(), None));
        app.sel.clips = vec![];
        app.ask_subclip(ui::dialogs::SubclipFrom::Range { media: "m".into(), start: 0.0, len: 1.0 });
        assert!(app.subclip_ask.is_none() && app.message.is_some());
        // Reset Pitch on a pitched audio event.
        let mut a = Clip::from_media(&m, 0.0);
        a.pitch_cents = 300.0;
        let aid = a.id.clone();
        app.project.timeline.audio_tracks[0].clips.push(a);
        app.sel.clips = vec![aid.clone()];
        assert!(app.cmd_state().enabled(Command::PitchReset));
        app.exec(&ctx, Command::PitchReset);
        assert_eq!((app.project.clip(&aid).unwrap().pitch_cents, app.history.lens().0), (0.0, 2));
    }

    /// R58: the event long tail's commands through the app: each edit is one undo step; Slip All Takes and the time
    /// display's colours are preferences the timeline follows.
    #[test]
    fn r58_event_commands() {
        use crate::project::{Clip, MediaItem, MediaType};
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let m = MediaItem {
            id: "m".into(),
            name: "clip".into(),
            duration: 20.0,
            media_type: MediaType::Video,
            sample_rate: Some(48000),
            ..Default::default()
        };
        app.project.media_pool.push(m.clone());
        let mut v = Clip::from_media(&m, 2.0);
        v.duration = 4.0;
        let vid = v.id.clone();
        app.project.timeline.video_tracks[0].clips.push(v);
        app.sel.clips = vec![vid.clone()];
        let st = app.cmd_state();
        assert!([Command::AddMissingStream, Command::SyncByMoving, Command::RedEyeReduction].iter().all(|c| st.enabled(*c)));
        assert!(!st.enabled(Command::ApplyNrtFx) && !st.enabled(Command::SyncLinkCreate), "no audio event; one event");
        // Add Missing Stream: the audio half, grouped with it.
        app.exec(&ctx, Command::AddMissingStream);
        let a = app.project.timeline.audio_tracks[0].clips[0].clone();
        assert!(a.group.is_some() && a.group == app.project.clip(&vid).unwrap().group && app.history.lens().0 == 1);
        // Nudged half a second late, the audio comes back in sync By Moving.
        app.project.timeline.audio_tracks[0].clips[0].position = 2.5;
        app.sel.clips = vec![a.id.clone()];
        app.exec(&ctx, Command::SyncByMoving);
        assert_eq!((app.project.clip(&a.id).unwrap().position, app.history.lens().0), (2.0, 2));
        // A sync link from the audio to the video (the focus, last), and back off.
        app.sel.clips = vec![a.id.clone(), vid.clone()];
        app.exec(&ctx, Command::SyncLinkCreate);
        assert_eq!((app.project.clip(&a.id).unwrap().sync_parent.as_deref(), app.history.lens().0), (Some(vid.as_str()), 3));
        app.exec(&ctx, Command::SyncLinkRemove);
        assert!(app.project.clip(&a.id).unwrap().sync_parent.is_none() && app.history.lens().0 == 4);
        // Red Eye Reduction: the FX on the video event, its FX window open; a second time adds no second one.
        app.sel.clips = vec![vid.clone()];
        app.exec(&ctx, Command::RedEyeReduction);
        let reds = |app: &MeridianApp| app.project.clip(&vid).unwrap().fx.iter().filter(|f| f.plugin == crate::engine::plugins::RED_EYE).count();
        assert!(reds(&app) == 1 && app.fx_win.is_some() && app.history.lens().0 == 5);
        app.exec(&ctx, Command::RedEyeReduction);
        assert!(reds(&app) == 1 && app.history.lens().0 == 5);
        // Apply Non-Real-Time Event FX on an audio event without FX: nothing is rendered.
        app.sel.clips = vec![a.id.clone()];
        app.exec(&ctx, Command::ApplyNrtFx);
        assert!(app.nrt_takes.is_empty() && app.message.is_some());
        // Options › Slip All Takes and the time display's colours: preferences the timeline gets.
        app.exec(&ctx, Command::SlipAllTakes);
        app.exec(&ctx, Command::TimeDisplayColor(true, Some([1, 2, 3])));
        let (o, st) = (app.edit_opts(), app.cmd_state());
        assert!(o.slip_all_takes && o.time_colors == [Some([1, 2, 3]), None] && st.checked(Command::SlipAllTakes) == Some(true));
        assert_eq!(st.checked(Command::TimeDisplayColor(false, None)), Some(true));
        app.exec(&ctx, Command::TimeDisplayColor(true, None));
        assert_eq!(app.prefs.time_display_colors, [None, None]);
        assert_eq!(app.history.lens().0, 5, "preferences are no undo steps");
    }

    /// R57: the media long tail through the app. Media FX... opens the FX window on the focus event's media and an FX
    /// put there is one undo step on every event of it; Open Parent Media in Trimmer opens a subclip's whole file; a
    /// Project Media preview (no device here: its picture on the wall clock) shows in the Video Preview until Stop
    /// Preview; View › Mixer Preview Fader puts the preview strip in the Mixing Console; Auto Preview and the master's
    /// Solo toggle.
    #[test]
    fn r57_media_commands() {
        use crate::project::{Clip, MediaItem, MediaType, Subclip};
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let m = MediaItem {
            id: "m".into(),
            name: "clip".into(),
            path: r"C:
o such folder\clip.mp4"
                .into(),
            duration: 20.0,
            media_type: MediaType::Video,
            width: Some(1280),
            height: Some(720),
            frame_rate: Some(25.0),
            sample_rate: Some(48000),
            ..Default::default()
        };
        let sub = MediaItem {
            id: "s".into(),
            name: "clip Subclip 1".into(),
            duration: 5.0,
            subclip: Some(Subclip { parent: "m".into(), start: 3.0 }),
            ..m.clone()
        };
        app.project.media_pool = vec![m.clone(), sub.clone()];
        let mut v = Clip::from_media(&sub, 2.0);
        v.duration = 4.0;
        let vid = v.id.clone();
        app.project.timeline.video_tracks[0].clips.push(v);
        app.sel.clips = vec![vid.clone()];
        let st = app.cmd_state();
        assert!([Command::MediaFx, Command::OpenParentInTrimmer, Command::BeatDetection].iter().all(|c| st.enabled(*c)));
        assert!(!st.enabled(Command::StopPreview), "nothing previews");
        // Media FX...: the window on the subclip's chain; an FX added there runs on the event.
        app.exec(&ctx, Command::MediaFx);
        assert_eq!(app.fx_win.as_ref().map(|w| w.target.clone()), Some(crate::edit::FxTarget::MediaFx("s".into())));
        let fx = crate::engine::plugins::new_fx(crate::engine::plugins::find("milan.fx.invert").unwrap(), None);
        assert!(app.edit(|p| crate::edit::add_fx(p, &crate::edit::FxTarget::MediaFx("s".into()), fx)));
        assert_eq!(app.history.lens().0, 1);
        let fp = crate::engine::plan::frame_plan(&crate::engine::plan::compile(&app.project), 75);
        let crate::engine::plan::Item::Event(e) = &fp.layers[0].items[0] else { panic!("{fp:?}") };
        assert_eq!(e.fx[0].id, "milan.fx.invert");
        // Open Parent Media in Trimmer: the whole file.
        app.exec(&ctx, Command::OpenParentInTrimmer);
        assert_eq!(app.trimmer.showing(&app.project), Some(0));
        app.exec(&ctx, Command::EventOpenInTrimmer);
        assert_eq!(app.trimmer.showing(&app.project), Some(1), "Open in Trimmer: the subclip as itself");
        // A preview of generated media (drawn here, no FFmpeg): its picture in the Video Preview until Stop Preview.
        let solid = crate::engine::plugins::new_fx(crate::engine::plugins::find("milan.gen.solid").unwrap(), None);
        app.project.media_pool.push(MediaItem {
            id: "g".into(),
            name: "Solid".into(),
            media_type: MediaType::Image,
            duration: 86400.0,
            generator: Some(solid),
            ..Default::default()
        });
        app.preview_media(2);
        assert!(app.cmd_state().enabled(Command::StopPreview) && app.previewing.is_some());
        frame_texts(&mut app, &ctx);
        assert!(app.previewing.as_ref().is_some_and(|p| p.at >= 0.0), "it plays on");
        app.exec(&ctx, Command::StopPreview);
        assert!(app.previewing.is_none() && !app.cmd_state().enabled(Command::StopPreview));
        // A sound file without a device has nothing to play: its preview ends at once.
        app.project.media_pool.push(MediaItem { id: "a".into(), media_type: MediaType::Audio, ..m.clone() });
        app.preview_media(3);
        frame_texts(&mut app, &ctx);
        assert!(app.previewing.is_none());
        // View › Mixer Preview Fader: the Mixing Console opens with the preview strip.
        app.exec(&ctx, Command::PreviewFader);
        assert!(app.prefs.preview_fader && app.cmd_state().checked(Command::PreviewFader) == Some(true));
        assert!(frame_texts(&mut app, &ctx).iter().any(|t| t == "Preview"), "the preview strip");
        // Auto Preview (Project Media's) and the master's Solo.
        app.exec(&ctx, Command::AutoPreview(false));
        app.exec(&ctx, Command::MasterSolo);
        let st = app.cmd_state();
        assert!(st.checked(Command::AutoPreview(false)) == Some(true) && st.checked(Command::AutoPreview(true)) == Some(true));
        assert!(st.checked(Command::MasterSolo) == Some(true) && app.audio.master.solo.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(app.history.lens().0, 1, "previews and preferences are no undo steps");
    }

    /// R59: the hardware commands through the headless app, which has no devices: Lay Out Audio CD from Events and Add
    /// as CD Track are one undo step each; the burn dialogs open on their plan and say there is no writable drive (none
    /// is listed, so Burn stays greyed); Extract Audio from CD says there is no CD drive; Options › Timecode's switches
    /// turn on and off as preferences without opening a port; the time display shows the MIDI timecode out; the MIDI,
    /// Sync and CD Settings pages draw without listing a port.
    #[test]
    fn r59_hardware_commands() {
        use crate::project::{Clip, MediaItem, MediaType};
        use crate::settings::TimeShown;
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let st = app.cmd_state();
        assert!(!st.enabled(Command::LayOutAudioCd) && !st.enabled(Command::BurnAudioCd(true)) && st.enabled(Command::ExtractAudioCd));
        let m = MediaItem {
            id: "s".into(),
            name: "Song".into(),
            duration: 30.0,
            media_type: MediaType::Audio,
            sample_rate: Some(44100),
            ..Default::default()
        };
        app.project.media_pool.push(m.clone());
        let mut c = Clip::from_media(&m, 1.0);
        c.duration = 20.0;
        app.project.timeline.audio_tracks[0].clips.push(c);
        assert!(app.cmd_state().enabled(Command::LayOutAudioCd));
        app.exec(&ctx, Command::LayOutAudioCd);
        let tl = &app.project.timeline;
        assert_eq!((tl.cd_tracks.len(), tl.cd_tracks[0].start, tl.cd_tracks[0].end, app.history.lens().0), (1, 1.0, 21.0, 1));
        // Add as CD Track: after the layout and the 2 s gap, with its region.
        app.add_as_cd_track("s");
        let tl = &app.project.timeline;
        assert_eq!((tl.cd_tracks.len(), tl.cd_tracks[1].start, app.history.lens().0), (2, 23.0, 2));
        // Burn Disc › Disc-at-Once: the plan's two tracks, no writable drive, Burn greyed.
        assert!(app.cmd_state().enabled(Command::BurnAudioCd(true)));
        app.exec(&ctx, Command::BurnAudioCd(true));
        let d = app.burn.as_ref().expect("the burn dialog");
        assert_eq!(d.plan.as_ref().map(|p| p.tracks.len()), Ok(2));
        assert_eq!(d.blocked().as_deref(), Some("No writable CD drive was found."));
        // A new window is sized on its first frame and drawn on the next.
        frame_texts(&mut app, &ctx);
        let texts = frame_texts(&mut app, &ctx);
        assert!(texts.iter().any(|t| t.contains("No writable CD drive")), "{texts:?}");
        assert!(app.burn.as_ref().is_some_and(|d| d.job.is_none()), "nothing burns");
        // Track-at-Once of a layout with a region under 4 s: the plan says why.
        app.burn = None;
        app.project.timeline.cd_tracks[1].end = 25.0;
        app.exec(&ctx, Command::BurnAudioCd(false));
        assert!(app.burn.as_ref().unwrap().plan.as_ref().unwrap_err().contains("4 seconds"));
        app.burn = None;
        // Extract Audio from CD: no drive listed or opened.
        app.exec(&ctx, Command::ExtractAudioCd);
        frame_texts(&mut app, &ctx);
        let texts = frame_texts(&mut app, &ctx);
        assert!(texts.iter().any(|t| t.contains("No CD drive")), "{texts:?}");
        assert!(app.extract.as_ref().is_some_and(|d| d.tracks().is_none() && d.job.is_none()));
        app.extract = None;
        // Options › Timecode: switches without a port say where to choose one; none opens a port here.
        app.exec(&ctx, Command::MidiTimecode);
        assert!(app.prefs.midi.generate_mtc && app.cmd_state().checked(Command::MidiTimecode) == Some(true));
        assert!(app.message.as_deref().is_some_and(|m| m.contains("Preferences › Sync")), "{:?}", app.message);
        app.prefs.midi.mtc_out = Some("Loopback".into());
        app.prefs.midi.clock_out = Some("Loopback".into());
        app.exec(&ctx, Command::MidiClock);
        app.exec(&ctx, Command::MidiTrigger);
        app.prefs.midi.mtc_in = Some("Loopback".into());
        frame_texts(&mut app, &ctx);
        assert!(app.midi_closed(), "no port opens without devices");
        // The time display: MIDI Timecode Out shows the cursor as 30 fps timecode.
        app.project.timeline.cursor_position = 3661.5;
        app.exec(&ctx, Command::TimeDisplayShows(TimeShown::MidiOut));
        assert_eq!(app.cmd_state().checked(Command::TimeDisplayShows(TimeShown::MidiOut)), Some(true));
        // (The display's digits are drawn segments, not text: what it is given to draw.)
        frame_texts(&mut app, &ctx);
        assert_eq!(ui::time_text(&ctx).as_deref(), Some("01:01:01:15"));
        app.exec(&ctx, Command::TimeDisplayShows(TimeShown::MidiIn));
        assert_eq!(app.time_display_text().as_deref(), Some("--:--:--:--"));
        app.exec(&ctx, Command::MidiTimecode);
        assert!(!app.prefs.midi.generate_mtc && app.prefs.midi.generate_clock && app.prefs.midi.trigger_mtc);
        // Preferences › MIDI, Sync and CD Settings.
        for (tab, text) in [
            (ui::dialogs::prefs::MIDI, "None listed (devices are off in this run)."),
            (ui::dialogs::prefs::SYNC, "Generate MIDI Clock settings (24 clocks a beat at the ruler's tempo):"),
            (ui::dialogs::prefs::CD_SETTINGS, "Write speed:"),
        ] {
            app.prefs_dlg.open_on(&app.prefs, tab);
            frame_texts(&mut app, &ctx);
            let texts = frame_texts(&mut app, &ctx);
            assert!(texts.iter().any(|t| t == text), "{text}: {texts:?}");
        }
        assert_eq!(app.history.lens().0, 2, "preferences and dialogs are no undo steps");
    }

    /// R45b: Tools › Clean Project Media through the headless app. With every file used it says so and asks nothing;
    /// then it lists the unused media (an inactive take's media and a used subclip's parent stay), Remove takes them
    /// out of Project Media and its bins as one undo step, and Undo brings them back.
    #[test]
    fn clean_project_media_is_one_undo_step() {
        use crate::project::{Clip, MediaItem, MediaType, Subclip, Take};
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let item = |id: &str| MediaItem {
            id: id.into(),
            name: format!("{id}.mp4"),
            path: format!("C:/media/{id}.mp4").into(),
            media_type: MediaType::Video,
            duration: 10.0,
            ..Default::default()
        };
        app.project.media_pool = ["cam", "take", "parent", "sub"].iter().map(|id| item(id)).collect();
        app.project.media_pool[3].subclip = Some(Subclip { parent: "parent".into(), start: 2.0 });
        let mut c = Clip::from_media(&app.project.media_pool[0], 0.0);
        c.takes = vec![
            Take { media_id: "cam".into(), in_point: 0.0, name: "cam".into() },
            Take { media_id: "take".into(), in_point: 0.0, name: "take".into() },
        ];
        app.project.timeline.video_tracks[0].clips.push(c);
        app.project.timeline.video_tracks[0].clips.push(Clip::from_media(&app.project.media_pool[3], 12.0));
        assert!(app.cmd_state().enabled(Command::CleanProjectMedia));
        app.exec(&ctx, Command::CleanProjectMedia);
        assert!(app.lib.clean.is_none() && app.message.as_deref().is_some_and(|m| m.contains("every file in Project Media is used")));
        // Two unused files, one in a bin.
        app.project.media_pool.extend([item("spare"), item("b-roll")]);
        app.project.bins.push(crate::library::Bin { name: "Bin".into(), media: vec!["b-roll".into(), "cam".into()], ..Default::default() });
        app.exec(&ctx, Command::CleanProjectMedia);
        assert_eq!(app.lib.clean.as_deref(), Some(&["spare".to_string(), "b-roll".to_string()][..]));
        // The question lists them by name (a new window is sized on its first frame and drawn on the next).
        frame_texts(&mut app, &ctx);
        let texts = frame_texts(&mut app, &ctx);
        assert!(["spare.mp4", "b-roll.mp4", "Remove"].iter().all(|n| texts.iter().any(|t| t == n)), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("The files stay on disk")), "{texts:?}");
        assert!(app.modal_open() && app.history.lens().0 == 0, "asking is no undo step");
        app.clean_media_remove();
        let ids: Vec<&str> = app.project.media_pool.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["cam", "take", "parent", "sub"]);
        assert_eq!((app.project.bins[0].media.clone(), app.history.lens().0), (vec!["cam".to_string()], 1));
        assert!(app.lib.clean.is_none() && app.message.as_deref().is_some_and(|m| m.contains("removed 2 media file(s)")));
        app.exec(&ctx, Command::Undo);
        assert_eq!(app.project.media_pool.len(), 6);
        assert_eq!(app.project.bins[0].media, ["b-roll", "cam"]);
    }

    /// R59: Options › External Control through the headless app, which has no devices: the switch turns on and off
    /// (saying what is missing, or that devices are off) and no port opens; the surface's messages, fed as a Mackie
    /// Control sends them, still drive the app: a fader's move is one undo step until it is let go, Mute is one, the
    /// V-Pot pans, Play and Stop run the transport, the jog wheel moves the cursor a frame a click; what goes back
    /// shows the tracks; the Preferences page draws without listing a port.
    #[test]
    fn r59_external_control_without_a_port() {
        use crate::engine::mcu::{self, Device, note};
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        assert!(app.cmd_state().enabled(Command::ExternalControl) && app.cmd_state().checked(Command::ExternalControl) == Some(false));
        app.exec(&ctx, Command::ExternalControl);
        assert!(app.prefs.control.enabled && app.cmd_state().checked(Command::ExternalControl) == Some(true));
        assert!(app.message.as_deref().is_some_and(|m| m.contains("choose a device")), "{:?}", app.message);
        app.exec(&ctx, Command::ExternalControl);
        app.prefs.control =
            mcu::ControlPrefs { device: Device::MackieControl, input: Some("MCU".into()), output: Some("MCU".into()), enabled: false };
        app.exec(&ctx, Command::ExternalControl);
        assert!(app.message.as_deref().is_some_and(|m| m.contains("devices are off")), "{:?}", app.message);
        frame_texts(&mut app, &ctx);
        assert!(app.control_closed(), "no port opens without devices");
        // The surface's messages without a port: strip 1 is Video 1 (its level), strip 2 Audio 1.
        let (v1, a1) = (app.project.timeline.video_tracks[0].id.clone(), app.project.timeline.audio_tracks[0].id.clone());
        let feed = |app: &mut MeridianApp, msgs: &[&[u8]]| app.control_input(&ctx, &msgs.iter().map(|m| m.to_vec()).collect::<Vec<_>>());
        feed(&mut app, &[&[0x90, note::FADER_TOUCH + 1, 0x7F], &mcu::fader(1, 0.5), &mcu::fader(1, 0.6), &mcu::fader(1, 0.7)]);
        let gain = app.project.timeline.audio_tracks[0].volume;
        assert!((gain - crate::ui::fader_gain(0.7)).abs() < 1e-3 && app.history.lens().0 == 1, "one move, one undo step: {gain}");
        feed(&mut app, &[&[0x90, note::FADER_TOUCH + 1, 0x00], &mcu::fader(1, 0.2)]);
        assert_eq!(app.history.lens().0, 2, "let go: the next move is another step");
        feed(&mut app, &[&mcu::fader(0, 0.25)]);
        assert!((app.project.timeline.video_tracks[0].volume - 0.25).abs() < 1e-3, "a video track's level");
        feed(&mut app, &[&[0x90, note::MUTE + 1, 0x7F], &[0x90, note::MUTE + 1, 0x00]]);
        assert!(app.project.timeline.audio_tracks[0].muted && app.history.lens().0 == 4);
        feed(&mut app, &[&[0xB0, 0x11, 0x05], &[0xB0, 0x11, 0x05]]);
        assert!((app.project.timeline.audio_tracks[0].pan - 0.2).abs() < 1e-4 && app.history.lens().0 == 5);
        feed(&mut app, &[&[0xB0, 0x10, 0x05]]);
        assert_eq!(app.project.timeline.video_tracks[0].pan, 0.0, "a video track has no pan");
        feed(&mut app, &[&[0x90, note::SELECT + 1, 0x7F]]);
        assert_eq!(app.sel.tracks, std::slice::from_ref(&a1));
        app.project.settings.frame_rate = 25.0;
        feed(&mut app, &[&[0xB0, 0x3C, 0x03]]);
        assert!((app.project.timeline.cursor_position - 0.12).abs() < 1e-9, "{}", app.project.timeline.cursor_position);
        feed(&mut app, &[&[0x90, note::PLAY, 0x7F]]);
        assert!(app.playing);
        feed(&mut app, &[&[0x90, note::STOP, 0x7F]]);
        assert!(!app.playing);
        // What goes back: the tracks in track list order, names, the Mute lamp, pan and level.
        let v = app.surface_view();
        assert_eq!((v.tracks.len(), v.tracks[0].pan, v.tracks[1].pan), (2, None, Some(app.project.timeline.audio_tracks[0].pan)));
        assert!(v.tracks[1].mute && v.tracks[1].select && v.tracks[0].value == "Lv25" && v.tracks[1].value == "R20");
        assert_eq!(app.project.timeline.video_tracks[0].id, v1);
        let out = mcu::Mcu::default().feedback(&v);
        assert!(out.contains(&mcu::lcd(0, &mcu::cell("Video 1"))) && out.contains(&mcu::lamp(note::MUTE + 1, true).to_vec()), "{out:02X?}");
        // Preferences › External Control & Automation.
        app.prefs_dlg.open_on(&app.prefs, ui::dialogs::prefs::EXTERNAL_CONTROL);
        frame_texts(&mut app, &ctx);
        let texts = frame_texts(&mut app, &ctx);
        assert!(texts.iter().any(|t| t == "Mackie Control") && texts.iter().any(|t| t.contains("devices are off in this run")), "{texts:?}");
        assert!(app.control_closed());
    }

    /// R59: Motion Tracking through the headless app. Tools › Video › Motion Tracking is greyed without a video event
    /// and opens on the selected one; a region (as a drag over the Video Preview draws it) and Track Forward run on the
    /// worker over a generated title moving across the frame while the app draws its frames; the run goes into the
    /// event as one undo step and the status bar says how many frames; Apply onto the other track's Track Motion is
    /// one more, with a key a frame.
    #[test]
    fn r59_motion_tracking() {
        use crate::project::{Clip, Curve, Keyframe, Keyframes, MediaItem, MediaType, TrackShape};
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        assert!(!app.cmd_state().enabled(Command::MotionTracking));
        let p = &mut app.project;
        (p.settings.width, p.settings.height, p.settings.frame_rate) = (640, 360, 30.0);
        while p.timeline.video_tracks.len() < 2 {
            p.timeline.add_video_track();
        }
        let mut fx = crate::engine::plugins::new_fx(crate::engine::plugins::find("milan.gen.text").unwrap(), None);
        fx.text.insert("text".into(), "MILAN".into());
        let key = |t: f64, v: f32| Keyframe { t, v, curve: Curve::Linear };
        fx.params.insert("x".into(), Keyframes { keys: vec![key(0.0, 0.4), key(1.0, 0.55)] });
        fx.params.insert("size".into(), Keyframes { keys: vec![key(0.0, 0.2)] });
        let title = MediaItem {
            id: "t".into(),
            name: "Title".into(),
            duration: 1.0,
            media_type: MediaType::Video,
            generator: Some(fx),
            width: Some(640),
            height: Some(360),
            ..Default::default()
        };
        let solid = crate::engine::plugins::new_fx(crate::engine::plugins::find("milan.gen.solid").unwrap(), None);
        let pip = MediaItem {
            id: "s".into(),
            name: "Solid".into(),
            duration: 1.0,
            media_type: MediaType::Video,
            generator: Some(solid),
            width: Some(640),
            height: Some(360),
            ..Default::default()
        };
        p.media_pool.extend([title.clone(), pip.clone()]);
        let c = Clip::from_media(&title, 0.0);
        let id = c.id.clone();
        p.timeline.video_tracks[0].clips.push(c);
        p.timeline.video_tracks[1].clips.push(Clip::from_media(&pip, 0.0));
        app.sel.clips = vec![id.clone()];
        assert!(app.cmd_state().enabled(Command::MotionTracking));
        app.exec(&ctx, Command::MotionTracking);
        assert!(app.motion_tracking.as_ref().is_some_and(|w| w.clip == id));
        frame_texts(&mut app, &ctx);
        let texts = frame_texts(&mut app, &ctx);
        assert!(texts.iter().any(|t| t.contains("Drag a box in the Video Preview")), "{texts:?}");
        // The region a drag over the picture draws (one undo step).
        let r = [(256.0 - 60.0) / 640.0, 0.3, (256.0 + 60.0) / 640.0, 0.7];
        assert!(app.edit(|p| crate::edit::set_motion_region(p, &id, TrackShape::Rectangle, r, 0.0)));
        app.project.timeline.cursor_position = 0.0;
        let w = app.motion_tracking.as_mut().unwrap();
        assert_eq!(w.track(&ctx, &app.project, 1, i64::MAX), None);
        let start = std::time::Instant::now();
        while app.motion_tracking.as_ref().is_some_and(|w| w.busy()) && start.elapsed().as_secs() < 60 {
            frame_texts(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        frame_texts(&mut app, &ctx);
        assert_eq!(app.message.as_deref(), Some("Motion Tracking: 29 frames tracked."));
        let mt = app.project.clip(&id).unwrap().motion_track.clone().unwrap();
        assert_eq!((mt.keys.keys.len(), app.history.lens().0), (30, 2));
        assert!((mt.keys.at(29.0 / 30.0).x as f64 * 640.0 - (256.0 + 96.0 * 29.0 / 30.0)).abs() < 0.75, "{:?}", mt.keys.keys.last());
        assert!((app.project.timeline.cursor_position - 29.0 / 30.0).abs() < 1e-9, "the cursor on the last frame tracked");
        // Apply onto track 2's Track Motion at the cursor: one undo step, a key a frame.
        let targets = crate::edit::motion_targets(&app.project, &id);
        let (target, label) = targets.iter().find(|t| matches!(t.0, crate::edit::TrackTarget::TrackMotion(_))).cloned().unwrap();
        let w = app.motion_tracking.as_ref().unwrap();
        let said = w.apply(&mut app.project, &mut app.history, &target, &label);
        assert!(said.contains("Track Motion of track 2"), "{said}");
        let m = &app.project.timeline.video_tracks[1].motion;
        assert_eq!((m.keys.len(), app.history.lens().0), (30, 3));
        // Anchored at the cursor (the last frame): the picture there stays where it is, and moved with the title before.
        assert!(m.at(29.0 / 30.0).x.abs() < 1e-6 && (m.at(0.0).x as f64 * 640.0 + 96.0 * 29.0 / 30.0).abs() < 1.5, "{:?}", m.at(0.0));
        app.exec(&ctx, Command::Undo);
        assert!(app.project.timeline.video_tracks[1].motion.keys.is_empty());
    }

    /// R59: Text to Speech, the Dashboard and Device Explorer in the headless app, which has no devices: each opens from
    /// its command (View › Window's rows toggle and show a check), says why nothing is listed or read, and starts no
    /// thread; Generate, Refresh and Import do nothing; the no-voice cases grey Generate with their reason. Then, with
    /// devices let on for a stand-in listing of a temp folder (nothing is enumerated: the listing is given), Import
    /// copies the checked clip beside the project and hands it to Project Media's import. None of it is an undo step.
    #[test]
    fn r59_service_windows_without_devices() {
        use crate::engine::device;
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let st = app.cmd_state();
        for c in [Command::TextToSpeech, Command::Dashboard, Command::DeviceExplorer] {
            assert!(st.enabled(c) && ui::menus::unfinished(c).is_none(), "{c:?}");
        }
        assert_eq!((st.checked(Command::Dashboard), st.checked(Command::DeviceExplorer)), (Some(false), Some(false)));
        // Text to Speech: no voice is listed, Generate is greyed with the reason and does nothing.
        app.exec(&ctx, Command::TextToSpeech);
        assert!(app.dock.is_open(Panel::TextToSpeech));
        frame_texts(&mut app, &ctx);
        let texts = frame_texts(&mut app, &ctx);
        assert!(texts.iter().any(|t| t.starts_with("Text to Speech is off in this run")), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Not listed in this run"), "{texts:?}");
        app.services.tts.text = "Hello there".into();
        app.tts_action(&ctx, ui::TtsAction::Generate);
        assert!(app.services.tts.voices.is_none() && !app.services_busy(), "no voice listed, nothing spoken");
        let tts = &mut app.services.tts;
        tts.voices = Some(Ok(Vec::new()));
        assert_eq!(tts.blocked(true).as_deref(), Some("No speech voice (SAPI 5) is installed on this computer"));
        tts.voices = Some(Err("Windows speech (SAPI) is not available: Class not registered".into()));
        assert!(tts.blocked(true).is_some_and(|w| w.contains("Class not registered")));
        tts.voices = Some(Ok(vec![crate::engine::tts::Voice { id: "v1".into(), name: "Voice One".into() }]));
        assert!(tts.blocked(true).is_none() && tts.chosen().is_some_and(|v| v.id == "v1"));
        tts.text = "  ".into();
        assert_eq!(tts.blocked(true).as_deref(), Some("Type the text to speak first"));
        tts.voices = None;
        // The Dashboard: nothing of the machine is read here; the playback and caches still show.
        app.exec(&ctx, Command::Dashboard);
        assert_eq!(app.cmd_state().checked(Command::Dashboard), Some(true));
        frame_texts(&mut app, &ctx);
        let texts = frame_texts(&mut app, &ctx);
        assert!(texts.iter().any(|t| t.starts_with("System readings are off in this run")), "{texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("stopped (target")), "{texts:?}");
        assert_eq!(app.services.dash.snapshot().count, 0, "no reading taken");
        app.exec(&ctx, Command::Dashboard);
        assert!(!app.dock.is_open(Panel::Dashboard));
        // Device Explorer: nothing listed or opened; Refresh and Import do nothing.
        app.exec(&ctx, Command::DeviceExplorer);
        assert_eq!(app.cmd_state().checked(Command::DeviceExplorer), Some(true));
        frame_texts(&mut app, &ctx);
        let texts = frame_texts(&mut app, &ctx);
        assert!(texts.iter().any(|t| t.contains("Devices are off in this run")), "{texts:?}");
        app.device_action(&ctx, ui::DeviceAction::Refresh);
        app.device_action(&ctx, ui::DeviceAction::Import);
        assert!(!app.services_busy() && !app.services.devx.scanned && app.services.devx.listings.is_empty());
        // A listing given by hand (a temp folder standing in for a card), imported beside the saved project.
        let dir = std::env::temp_dir().join("milan-agent").join("r59b").join(format!("devx-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let card = dir.join("card");
        std::fs::create_dir_all(card.join("DCIM").join("100CANON")).unwrap();
        std::fs::write(card.join("DCIM").join("100CANON").join("MVI_0001.MP4"), [1u8; 4096]).unwrap();
        let (files, _) = device::walk(&card, device::MAX_FILES);
        let dev = device::Device { id: "Z:".into(), name: "EOS (Z:)".into(), kind: device::DeviceKind::Drive };
        let clips = device::recognise(files, &|_| None);
        app.services.devx.set(vec![device::Listing { device: dev, clips, error: None, truncated: false }], None);
        app.services.devx.picked = vec![0];
        app.project.path = Some(dir.join("Film.mnle"));
        // With devices on, no window may be open that lists something by itself.
        app.dock.toggle(Panel::DeviceExplorer);
        app.dock.toggle(Panel::TextToSpeech);
        assert!(!app.dock.is_open(Panel::DeviceExplorer) && !app.dock.is_open(Panel::TextToSpeech));
        app.devices = true;
        app.device_action(&ctx, ui::DeviceAction::Import);
        let t0 = std::time::Instant::now();
        while app.services.devx.status.is_none() && t0.elapsed().as_secs() < 30 {
            app.tick_services(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.devices = false;
        let copy = dir.join("EOS (Z)").join("MVI_0001.MP4");
        assert_eq!(app.services.devx.status, Some(format!("Imported 1 into {}.", dir.join("EOS (Z)").display())));
        assert_eq!(std::fs::metadata(&copy).map(|m| m.len()).ok(), Some(4096));
        assert!(app.services.devx.picked.is_empty() && !app.services_busy());
        assert_eq!(app.history.lens().0, 0, "windows, listings and copies are no undo steps");
        app.importer.cancel();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// R59 acceptance (SAPI and FFmpeg's ffprobe; ignored: FFmpeg): Text to Speech for real. With the first installed
    /// voice, Generate speaks into "Speech - ....wav" beside the saved project (nothing is played), and once the file is
    /// probed it is on the selected audio track at the cursor, as one undo step that Undo takes back. Passes without
    /// doing anything when this Windows has no SAPI voice.
    /// `cargo test --release -- --ignored text_to_speech_generates_and_places_speech`
    #[test]
    #[ignore]
    fn text_to_speech_generates_and_places_speech() {
        let voices = match crate::engine::tts::voices() {
            Ok(v) if !v.is_empty() => v,
            other => {
                println!("no SAPI voice here, skipped: {other:?}");
                return;
            }
        };
        let dir = std::env::temp_dir().join("milan-agent").join("r59b").join(format!("tts-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        app.project.path = Some(dir.join("Speech test.mnle"));
        app.project.timeline.add_audio_track();
        let a2 = app.project.timeline.audio_tracks[1].id.clone();
        app.sel.tracks = vec![a2.clone()];
        app.project.timeline.cursor_position = 3.0;
        app.services.tts.voices = Some(Ok(voices));
        app.services.tts.text = "Milan Pro, testing one two.".into();
        // Devices on for the Generate only (the voices are given; no window lists anything).
        app.devices = true;
        app.tts_action(&ctx, ui::TtsAction::Generate);
        app.devices = false;
        let t0 = std::time::Instant::now();
        while app.project.timeline.audio_tracks[1].clips.is_empty() && t0.elapsed().as_secs() < 60 {
            frame_texts(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let wav = dir.join("Speech - Milan Pro testing one two.wav");
        assert!(crate::engine::tts::wav_peak(&wav).is_some_and(|p| p > 1000), "{:?}", app.services.tts.status);
        let c = &app.project.timeline.audio_tracks[1].clips[0];
        assert!((c.position - 3.0).abs() < 1e-9 && c.duration > 0.5, "{} {}", c.position, c.duration);
        assert_eq!((app.project.media_pool.len(), app.history.lens().0), (1, 1));
        app.exec(&ctx, Command::Undo);
        assert!(app.project.media_pool.is_empty() && app.project.timeline.audio_tracks[1].clips.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// R58 acceptance (needs FFmpeg): Apply Non-Real-Time Event FX renders an audio event with its FX (a 0.1 s delay,
    /// all wet) to a WAV beside its media, which becomes the event's active take with its FX bypassed: one undo step.
    /// `cargo test --release -- --ignored apply_nrt_fx_renders_a_new_take`
    #[test]
    #[ignore]
    fn apply_nrt_fx_renders_a_new_take() {
        use crate::project::{Clip, Curve, Keyframe, Keyframes};
        let dir = std::env::temp_dir().join("milan-agent").join("r58").join(format!("nrt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("tone.wav");
        let ok = crate::engine::proc::ffmpeg()
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=4", "-c:a", "pcm_s16le"])
            .arg(&src)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let m = crate::media::probe_media(&src).unwrap();
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let mut c = Clip::from_media(&m, 1.0);
        (c.duration, c.in_point) = (2.0, 1.0);
        let mut fx = crate::engine::plugins::new_fx(crate::engine::plugins::find("milan.afx.delay").unwrap(), None);
        for (k, v) in [("delay", 100.0), ("feedback", 0.0), ("wet", 1.0), ("dry", 0.0)] {
            fx.params.insert(k.into(), Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Curve::Linear }] });
        }
        c.fx = vec![fx];
        let id = c.id.clone();
        app.project.media_pool.push(m);
        app.project.timeline.audio_tracks[0].clips.push(c);
        app.sel.clips = vec![id.clone()];
        app.exec(&ctx, Command::ApplyNrtFx);
        assert_eq!(app.nrt_takes.len(), 1, "{:?}", app.message);
        let start = std::time::Instant::now();
        while !app.nrt_takes.is_empty() && start.elapsed().as_secs() < 120 {
            app.tick_renders(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let out = dir.join("tone FX.wav");
        assert!(out.exists(), "{:?}", app.message);
        let c = app.project.clip(&id).unwrap();
        let take = app.project.media_pool.iter().find(|x| Some(&x.id) == c.media_id.as_ref()).unwrap();
        assert_eq!((take.path.as_path(), c.in_point, c.takes.len()), (out.as_path(), 0.0, 1));
        assert!((take.duration - 2.0).abs() < 0.05 && !c.fx[0].enabled && app.history.lens().0 == 1, "{}", take.duration);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// R2 (2026-12-01 sweep): numpad keys reach edge-trimming mode through the app's keymap: Num 9 selects the end
    /// edge, Ctrl+Alt+Num 3 rolls the edit point a frame right (nothing ripples), Ctrl+Num 1 time-stretches, Alt+Num 4
    /// slip-trims; each one undo step; the variants are greyed outside the mode.
    #[test]
    fn numpad_keys_trim_in_edge_mode() {
        use crate::edit::EdgeTrimKind as K;
        use crate::project::{Clip, MediaItem, MediaType};
        use eframe::App;
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        app.project.settings.frame_rate = 25.0;
        let m = MediaItem { id: "m".into(), name: "clip".into(), duration: 20.0, media_type: MediaType::Video, ..Default::default() };
        app.project.media_pool.push(m.clone());
        let (mut a, mut b) = (Clip::from_media(&m, 0.0), Clip::from_media(&m, 4.0));
        (a.duration, b.duration, a.in_point, b.in_point) = (4.0, 4.0, 1.0, 6.0);
        let (aid, bid) = (a.id.clone(), b.id.clone());
        app.project.timeline.video_tracks[0].clips = vec![a, b];
        app.sel.clips = vec![aid.clone()];
        assert!(!app.cmd_state().enabled(Command::EdgeTrim(K::Roll, false, true)), "greyed outside edge-trimming mode");
        let mut frame = eframe::Frame::_new_kittest();
        let mut d = ui::input::Driver::with(ctx.clone());
        let mut key = |app: &mut MeridianApp, k: egui::Key, phys: egui::Key, m: egui::Modifiers, numpad: Option<u8>| {
            if let Some(n) = numpad {
                ui::numpad::push(n, true); // the hook's word that it came from the numpad
            }
            let ev = |pressed| egui::Event::Key { key: k, physical_key: Some(phys), pressed, repeat: false, modifiers: m };
            d.frame(vec![ev(true), ev(false)], |c| app.update(c, &mut frame));
            d.frame(vec![], |c| app.update(c, &mut frame));
        };
        // NumLock off: Num 9 arrives as PageUp from the 9 position.
        key(&mut app, egui::Key::PageUp, egui::Key::Num9, egui::Modifiers::NONE, None);
        assert!(app.sel.edge.as_ref().is_some_and(|e| e.clip == aid && e.end), "{:?}", app.sel.edge);
        key(&mut app, egui::Key::Num3, egui::Key::Num3, egui::Modifiers::CTRL | egui::Modifiers::ALT, Some(3));
        let span = |app: &MeridianApp, id: &str| app.project.clip(id).map(|c| (c.position, c.duration, c.in_point, c.rate)).unwrap();
        let near = |x: (f64, f64, f64, f64), y: (f64, f64, f64, f64)| [x.0 - y.0, x.1 - y.1, x.2 - y.2, x.3 - y.3].iter().all(|d| d.abs() < 1e-9);
        assert!(near(span(&app, &aid), (0.0, 4.04, 1.0, 1.0)) && near(span(&app, &bid), (4.04, 3.96, 6.04, 1.0)), "rolled");
        assert_eq!(app.history.lens().0, 1);
        key(&mut app, egui::Key::Num1, egui::Key::Num1, egui::Modifiers::CTRL, Some(1));
        let (_, len, _, rate) = span(&app, &aid);
        assert!((len - 4.0).abs() < 1e-9 && (rate - 4.04 / 4.0).abs() < 1e-9, "stretched: {len} {rate}");
        key(&mut app, egui::Key::Num4, egui::Key::Num4, egui::Modifiers::ALT, Some(4));
        assert_eq!(app.history.lens().0, 3);
        assert!(app.project.clip(&aid).unwrap().duration < 4.0, "slip-trimmed");
    }

    /// R58: Options › Slip All Takes also reaches edge-trimming mode's Alt+numpad slip-trim (only the Alt+drag slipped
    /// the inactive takes; the numpad left them behind the active one). Off, they stay.
    #[test]
    fn numpad_slip_trim_slips_all_takes() {
        use crate::edit::EdgeTrimKind as K;
        use crate::project::{Clip, MediaItem, MediaType, Take};
        for on in [true, false] {
            let (mut app, ctx) = MeridianApp::headless();
            (app.welcome, app.splash) = (None, None);
            app.project.settings.frame_rate = 25.0;
            app.prefs.slip_all_takes = on;
            let m = MediaItem { id: "m".into(), name: "clip".into(), duration: 20.0, media_type: MediaType::Video, ..Default::default() };
            app.project.media_pool.push(m.clone());
            let mut a = Clip::from_media(&m, 0.0);
            (a.duration, a.in_point) = (4.0, 1.0);
            a.takes = vec![Take { media_id: "m2".into(), in_point: 5.0, name: "B".into() }];
            let aid = a.id.clone();
            app.project.timeline.video_tracks[0].clips = vec![a];
            app.sel.clips = vec![aid.clone()];
            app.sel.edge = Some(ui::EdgeSel { clip: aid.clone(), end: true, expanded: false });
            // Alt+Num 6: the end edge a frame later, the frame there staying: the media slips a frame earlier.
            app.exec(&ctx, Command::EdgeTrim(K::Slip, false, true));
            let c = app.project.clip(&aid).unwrap();
            assert!((c.duration - 4.04).abs() < 1e-9 && (c.in_point - 0.96).abs() < 1e-9, "{} {}", c.duration, c.in_point);
            let want = if on { 4.96 } else { 5.0 };
            assert!((c.takes[0].in_point - want).abs() < 1e-9, "Slip All Takes {on}: {}", c.takes[0].in_point);
            assert_eq!(app.history.lens().0, 1);
        }
    }

    /// An FX Package double-clicked with no video event selected goes, whole and in order, on the focus video track's
    /// FX (one undo step), and the FX window opens there.
    #[test]
    fn a_package_applies_to_the_focus_track_without_an_event() {
        use crate::engine::mvfx::packages;
        let (mut app, _ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        if app.project.timeline.video_tracks.is_empty() {
            app.project.timeline.add_video_track();
        }
        let tid = app.project.timeline.video_tracks[0].id.clone();
        (app.sel.clips, app.sel.tracks) = (Vec::new(), vec![tid.clone()]);
        let pk = packages::builtins().into_iter().find(|p| p.fx.len() > 1).expect("a built-in package with several FX");
        let mut chain = packages::instantiate(&pk);
        let first = chain.remove(0);
        let before = app.history.lens().0;
        app.apply_plugin(crate::ui::PluginDrag {
            kind: crate::engine::plugins::PluginKind::VideoFx,
            name: pk.name.clone(),
            fx: first,
            package: chain,
        });
        let got: Vec<String> = app.project.timeline.video_tracks[0].fx.iter().map(|f| f.plugin.clone()).collect();
        let want: Vec<String> = pk.fx.iter().map(|f| f.plugin.clone()).collect();
        assert_eq!(got, want);
        assert_eq!(app.history.lens().0, before + 1);
        assert_eq!(app.fx_win.as_ref().map(|w| w.target.clone()), Some(crate::edit::FxTarget::Track(tid)));
    }
}
