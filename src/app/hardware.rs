//! R59: hardware in the app. Audio CD: Tools › Lay Out Audio CD from Events, Burn Disc › Track-at-Once / Disc-at-Once
//! Audio CD (the burn dialog, then a render to 44.1 kHz/16-bit and an IMAPI2 burn as a background job), File › Extract
//! Audio from CD (the dialog, a rip job, then an import), Project Media's Add as CD Track. MIDI: Options › Timecode's
//! Generate MIDI Timecode, Generate MIDI Clock and Trigger from MIDI Timecode follow the Sync page's ports; the sender
//! hears the transport each frame and the chase moves it. Without devices (tests, the screenshot harness) no drive is
//! listed or opened and no MIDI port is: the switches still turn on and off, and the status bar says why nothing goes
//! out.
use eframe::egui;
use crate::edit;
use crate::engine::cd::{self, BurnMode};
use crate::engine::midi::{self, MidiSync, MtcInput, MtcRate};
use crate::settings::TimeShown;
use crate::ui::dialogs::{BurnAnswer, BurnDialog, ExtractAnswer, ExtractDialog};
use super::MeridianApp;

/// The MIDI ports open now, and what they were opened for (a change of preferences or tempo opens them again).
#[derive(Default)]
pub(super) struct MidiLink {
    out: Option<MidiSync>,
    out_key: Option<(Option<(String, MtcRate)>, Option<String>, u64)>,
    input: Option<MtcInput>,
    in_key: Option<String>,
    /// The playback the chase started (it stops it when the timecode stops).
    chasing: bool,
}

impl MeridianApp {
    /// Where extracted tracks go: the project's folder, else Documents\Milan Pro\Extracted Audio.
    fn extract_folder(&self) -> std::path::PathBuf {
        match self.project.path.as_ref().and_then(|p| p.parent()).filter(|d| !d.as_os_str().is_empty()) {
            Some(d) => d.to_path_buf(),
            None => std::env::var_os("USERPROFILE")
                .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
                .join("Documents")
                .join("Milan Pro")
                .join("Extracted Audio"),
        }
    }

    /// The R59 commands (Options › Timecode, the time display, Audio CD).
    pub(super) fn exec_hardware(&mut self, ctx: &egui::Context, c: crate::ui::keymap::Command) {
        use crate::ui::keymap::Command::*;
        match c {
            LayOutAudioCd => {
                let sel = self.sel.clips.clone();
                if !self.edit(|p| edit::lay_out_audio_cd(p, &sel)) {
                    self.message = Some("Lay Out Audio CD from Events: no audio events to lay out (or the layout is already that).".into());
                }
            }
            BurnAudioCd(dao) => {
                let mode = if dao { BurnMode::DiscAtOnce } else { BurnMode::TrackAtOnce };
                let plan = cd::plan(&self.project.timeline, &self.project.settings.audio_cd, mode);
                self.burn = Some(BurnDialog::open(ctx, mode, plan, self.devices, self.prefs.cd.burn_drive.clone()));
            }
            ExtractAudioCd => {
                self.extract = Some(ExtractDialog::open(ctx, self.devices, self.prefs.cd.extract_drive.clone(), self.extract_folder()));
            }
            MidiTimecode | MidiClock | MidiTrigger => {
                let m = &mut self.prefs.midi;
                let (on, port, what) = match c {
                    MidiTimecode => (&mut m.generate_mtc, m.mtc_out.clone(), "Generate MIDI Timecode"),
                    MidiClock => (&mut m.generate_clock, m.clock_out.clone(), "Generate MIDI Clock"),
                    _ => (&mut m.trigger_mtc, m.mtc_in.clone(), "Trigger from MIDI Timecode"),
                };
                *on = !*on;
                if *on && port.is_none() {
                    self.message = Some(format!("{what}: choose a MIDI port in Options › Preferences › Sync first."));
                } else if *on && !self.devices {
                    self.message = Some(format!("{what} is on; MIDI devices are off in this run, so nothing is sent or read."));
                }
                self.save_prefs();
            }
            TimeDisplayShows(k) => {
                self.prefs.time_shown = k;
                self.save_prefs();
            }
            _ => {}
        }
    }

    /// Project Media › Add as CD Track for media `id` (one undo step).
    pub(super) fn add_as_cd_track(&mut self, id: &str) {
        let gap = self.prefs.cd.track_gap;
        let mut added = None;
        self.edit(|p| {
            added = edit::add_as_cd_track(p, id, gap);
            added.is_some()
        });
        match added {
            Some(c) => self.sel.clips = vec![c],
            None => self.message = Some("Add as CD Track: only media with sound can be a CD track.".into()),
        }
    }

    /// Each frame: the burn and extract dialogs and their jobs.
    pub(super) fn tick_cd(&mut self, ctx: &egui::Context) {
        if let Some(d) = &mut self.burn {
            match d.show(ctx) {
                Some(BurnAnswer::Burn(id)) => {
                    if let Ok(plan) = d.plan.clone() {
                        self.prefs.cd.burn_drive = Some(id.clone());
                        d.job = Some(cd::start_burn(&self.project, plan, id, self.prefs.cd.burn_opts(), crate::repaint(ctx)));
                        self.save_prefs();
                    }
                }
                Some(BurnAnswer::Close) => self.burn = None,
                None => {}
            }
        }
        let mut import = None;
        if let Some(d) = &mut self.extract {
            match d.show(ctx) {
                Some(ExtractAnswer::Extract(drive, tracks)) => {
                    let dir = d.folder.clone();
                    if let Err(e) = std::fs::create_dir_all(&dir) {
                        self.message = Some(format!("Extract Audio from CD: cannot make {}: {e}", dir.display()));
                    } else {
                        let stem = format!("{} Audio CD", self.project.name);
                        let mut outs: Vec<std::path::PathBuf> = Vec::new();
                        for t in &tracks {
                            let o = cd::rip_name(&dir, &stem, t.number, |p| p.exists() || outs.iter().any(|x| x == p));
                            outs.push(o);
                        }
                        self.prefs.cd.extract_drive = Some(drive.clone());
                        d.job = Some(cd::start_rip(drive, tracks, outs, crate::repaint(ctx)));
                        self.extract_imported = false;
                        self.save_prefs();
                    }
                }
                Some(ExtractAnswer::Done(files)) => {
                    if !self.extract_imported {
                        import = Some(files);
                    }
                    self.extract = None;
                }
                Some(ExtractAnswer::Close) => self.extract = None,
                None => {}
            }
        }
        // The tracks go into Project Media as soon as the rip ends (Done, Failed or Cancelled: what was written).
        if let Some(j) = self.extract.as_ref().and_then(|d| d.job.as_ref()) {
            if j.job.status() != crate::engine::render::Status::Running && !self.extract_imported {
                import = Some(j.files());
            }
        }
        if let Some(files) = import {
            self.extract_imported = true;
            if !files.is_empty() {
                self.import_new(ctx, files);
            }
        }
    }

    /// Each frame: the MIDI ports Options › Timecode wants open (devices only), the transport to the sender, and the
    /// chase of incoming timecode.
    pub(super) fn tick_midi(&mut self) {
        let m = &self.prefs.midi;
        let off = |name: &Option<String>, offs: &[String]| name.clone().filter(|n| !offs.contains(n));
        let mtc = off(&m.mtc_out, &m.off_outputs).filter(|_| m.generate_mtc).map(|p| (p, m.mtc_rate));
        let clock = off(&m.clock_out, &m.off_outputs).filter(|_| m.generate_clock);
        let bpm = self.project.settings.ruler.tempo;
        let key = (mtc.is_some() || clock.is_some()).then(|| (mtc.clone(), clock.clone(), bpm.to_bits()));
        if !self.devices {
            (self.midi.out, self.midi.input) = (None, None);
        } else if key != self.midi.out_key {
            self.midi.out = None;
            self.midi.out_key = key.clone();
            if key.is_some() {
                match MidiSync::start(mtc, clock, bpm) {
                    Ok(s) => self.midi.out = Some(s),
                    Err(e) => self.message = Some(format!("MIDI: {e}")),
                }
            }
        }
        // The timeline in ruler time (what a timecode names).
        let ruler = self.project.settings.ruler.offset;
        if let Some(s) = &self.midi.out {
            s.transport.set(self.playing, self.project.timeline.cursor_position + ruler);
        }
        let want_in = off(&m.mtc_in, &m.off_inputs).filter(|_| m.trigger_mtc);
        if self.devices && want_in != self.midi.in_key {
            self.midi.input = None;
            self.midi.in_key = want_in.clone();
            if let Some(name) = want_in {
                match MtcInput::open(&name) {
                    Ok(i) => self.midi.input = Some(i),
                    Err(e) => self.message = Some(format!("MIDI: {e}")),
                }
            }
        }
        let Some(input) = &self.midi.input else {
            self.midi.chasing = false;
            return;
        };
        let now = input.now();
        let (chase, stalled) = {
            let mut r = input.reader.lock().unwrap();
            let fps = r.chase.map_or(30.0, |c| c.rate.fps());
            let stalled = r.stalled(now, self.prefs.midi.freewheel_frames.max(1) as f64 / fps);
            (r.chase, stalled)
        };
        let Some(c) = chase else { return };
        let target = (c.position_at(now) - ruler).max(0.0);
        let frame = 1.0 / c.rate.fps();
        if c.running && !stalled {
            if !self.playing {
                self.project.timeline.cursor_position = target;
                (self.playing, self.midi.chasing) = (true, true);
            } else if (self.project.timeline.cursor_position - target).abs() > 2.0 * frame {
                // Drifted (or the sender jumped): follow it.
                self.project.timeline.cursor_position = target;
            }
        } else if self.midi.chasing && self.playing {
            self.playing = false;
            self.midi.chasing = false;
        } else if !self.playing && !c.running && (self.project.timeline.cursor_position - target).abs() > frame / 2.0 {
            // A full-frame message only: locate.
            self.project.timeline.cursor_position = target;
        }
    }

    /// What the time display shows instead of the cursor (its menu's MIDI rows), or None for the cursor.
    pub(super) fn time_display_text(&self) -> Option<String> {
        let m = &self.prefs.midi;
        let s = &self.project.settings;
        let t = self.project.timeline.cursor_position + s.ruler.offset;
        match self.prefs.time_shown {
            TimeShown::Cursor => None,
            TimeShown::MidiIn => Some(match self.midi.input.as_ref().and_then(|i| i.reader.lock().unwrap().chase.map(|c| (c, i.now()))) {
                Some((c, now)) => midi::Timecode::at(c.position_at(now), c.rate).text(c.rate),
                None => "--:--:--:--".into(),
            }),
            TimeShown::MidiOut if m.generate_mtc => Some(midi::Timecode::at(t, m.mtc_rate).text(m.mtc_rate)),
            TimeShown::MidiOut => Some("--:--:--:--".into()),
            TimeShown::ClockOut if m.generate_clock => Some(midi::clock_text(t, s.ruler.tempo, s.ruler.beats_per_measure)),
            TimeShown::ClockOut => Some("-.-.--".into()),
        }
    }

    /// Tests: no MIDI port is open.
    #[cfg(test)]
    pub(super) fn midi_closed(&self) -> bool {
        self.midi.out.is_none() && self.midi.input.is_none()
    }
}
