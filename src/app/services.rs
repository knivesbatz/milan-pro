//! R59 (the rest of it): the Text to Speech, Dashboard and Device Explorer windows' work. Text to Speech lists the SAPI
//! voices on a thread, speaks on a job (`engine::tts`), then hands the WAV to the drop path, which imports it and
//! places it at the cursor on the selected audio track as one undo step. The Dashboard's system readings come from
//! `engine::sysinfo::Sampler`'s thread while the window is open. Device Explorer lists the devices and their clips on a
//! thread and imports on a job (`engine::device`), then adds the copies to Project Media. Without devices (tests, the
//! screenshot harness: `devices` off) no voice is listed, nothing of the machine is read, and no drive or portable
//! device is listed or opened.
use std::path::PathBuf;
use std::sync::mpsc;
use eframe::egui;
use crate::engine::device::{self, Listing};
use crate::engine::{sysinfo, tts};
use crate::project::Project;
use crate::render::{Job, Status};
use crate::ui::dock::Panel;
use crate::ui::{DeviceAction, TtsAction};
use super::{MeridianApp, drop};

/// A Generate running: its job, the file, where it goes, and the project it was asked in.
struct Speaking {
    job: Job,
    out: PathBuf,
    place: drop::Place,
    serial: u64,
}

#[derive(Default)]
pub(super) struct Services {
    pub(super) tts: crate::ui::TtsView,
    voices: Option<mpsc::Receiver<Result<Vec<tts::Voice>, String>>>,
    speaking: Option<Speaking>,
    pub(super) dash: sysinfo::Sampler,
    pub(super) devx: crate::ui::DeviceView,
    scan: Option<mpsc::Receiver<(Vec<Listing>, Option<String>)>>,
    /// An import running: its job, the folder it copies to, and the project it was asked in.
    import: Option<(device::ImportJob, PathBuf, u64)>,
}

impl Services {
    /// A Generate's progress while it runs.
    pub(super) fn tts_running(&self) -> Option<f32> {
        self.speaking.as_ref().map(|k| k.job.fraction())
    }

    /// An import's (progress, what it is copying) while it runs.
    pub(super) fn import_progress(&self) -> Option<(f32, String)> {
        self.import.as_ref().map(|(j, ..)| (j.job.fraction(), j.stage()))
    }
}

/// %USERPROFILE%\Documents (the temp folder without one).
fn documents() -> PathBuf {
    std::env::var_os("USERPROFILE").map_or_else(std::env::temp_dir, PathBuf::from).join("Documents")
}

/// Where Text to Speech puts the speech for audio track `focus` (else the first audio track; none: a new track): at
/// the cursor, as a drop across time does.
pub(super) fn speech_place(p: &Project, focus: Option<usize>) -> drop::Place {
    let tracks = &p.timeline.audio_tracks;
    let track = focus.filter(|i| *i < tracks.len()).or((!tracks.is_empty()).then_some(0)).map(|i| tracks[i].id.clone());
    (track, p.timeline.cursor_position, crate::edit::DropMode::AcrossTime)
}

impl MeridianApp {
    /// The folder Device Explorer copies `device`'s clips into: the project's folder (Documents\Milan Pro\Imported for
    /// an unsaved project), in a folder named after the device.
    fn import_folder(&self, device: &str) -> PathBuf {
        let base = match self.project.path.as_ref().and_then(|p| p.parent()).filter(|d| !d.as_os_str().is_empty()) {
            Some(d) => d.to_path_buf(),
            None => documents().join("Milan Pro").join("Imported"),
        };
        base.join(device::folder_name(device))
    }

    pub(super) fn tts_action(&mut self, ctx: &egui::Context, a: TtsAction) {
        match a {
            TtsAction::Cancel => {
                if let Some(s) = &self.services.speaking {
                    s.job.cancel();
                }
            }
            TtsAction::Generate => {
                let v = &self.services.tts;
                if self.services.speaking.is_some() || v.blocked(self.devices).is_some() {
                    return;
                }
                let speech = tts::Speech {
                    text: v.text.trim().to_string(),
                    voice: v.chosen().map(|c| c.id.clone()),
                    rate: v.rate.round() as i32,
                    volume: v.volume.round().clamp(0.0, 100.0) as u16,
                    sample_rate: tts::wav_rate(self.project.settings.sample_rate),
                };
                let dir = tts::folder(self.project.path.as_deref(), &documents());
                let out = tts::file_name(&dir, &speech.text, |p| p.exists() || p.with_extension("partial.wav").exists());
                let place = speech_place(&self.project, self.focus_of(false));
                self.services.tts.status = None;
                let job = tts::start(speech, out.clone(), crate::repaint(ctx));
                self.services.speaking = Some(Speaking { job, out, place, serial: self.project_serial });
            }
        }
    }

    pub(super) fn device_action(&mut self, ctx: &egui::Context, a: DeviceAction) {
        match a {
            DeviceAction::Refresh => {
                if !self.devices || self.services.scan.is_some() {
                    return;
                }
                self.services.devx.scanning = true;
                let (tx, rx) = mpsc::channel();
                let repaint = crate::repaint(ctx);
                let _ = std::thread::Builder::new().name("milan-devices".into()).spawn(move || {
                    let (list, error) = device::devices();
                    let _ = tx.send((list.iter().map(device::list).collect(), error));
                    repaint.request_repaint();
                });
                self.services.scan = Some(rx);
            }
            DeviceAction::Cancel => {
                if let Some((j, ..)) = &self.services.import {
                    j.job.cancel();
                }
            }
            DeviceAction::Import => {
                let v = &self.services.devx;
                let Some(l) = v.shown().filter(|_| self.devices && self.services.import.is_none()) else { return };
                let clips: Vec<&device::Clip> = v.picked.iter().filter_map(|&i| l.clips.get(i)).collect();
                if clips.is_empty() {
                    return;
                }
                let dest = self.import_folder(&l.device.name);
                let plan = device::plan_copy(&clips, &dest, &|p| std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len()));
                let job = device::start_import(plan, crate::engine::camera::ts_bounds, crate::repaint(ctx));
                self.services.devx.status = None;
                self.services.import = Some((job, dest, self.project_serial));
            }
        }
    }

    /// Each frame: the voice list, a Generate that ended, the device listing, an import that ended.
    pub(super) fn tick_services(&mut self, ctx: &egui::Context) {
        let s = &mut self.services;
        // The voices, once the window is open (devices only: tests and the harness list none).
        if self.devices && self.dock.is_open(Panel::TextToSpeech) && s.tts.voices.is_none() && s.voices.is_none() {
            let (tx, rx) = mpsc::channel();
            let repaint = crate::repaint(ctx);
            let _ = std::thread::Builder::new().name("milan-voices".into()).spawn(move || {
                let _ = tx.send(tts::voices());
                repaint.request_repaint();
            });
            s.voices = Some(rx);
        }
        if let Some(v) = s.voices.as_ref().and_then(|rx| rx.try_recv().ok()) {
            s.tts.voices = Some(v);
            s.voices = None;
        }
        if let Some((list, error)) = s.scan.as_ref().and_then(|rx| rx.try_recv().ok()) {
            s.devx.set(list, error);
            s.scan = None;
        }
        // Speech written: imported and placed by the drop path (one undo step), in the project it was asked in.
        let ended = s.speaking.as_ref().map(|k| k.job.status()).filter(|st| *st != Status::Running);
        if let Some(st) = ended {
            let k = s.speaking.take().expect("a job");
            let name = k.out.file_name().unwrap_or_default().to_string_lossy().into_owned();
            s.tts.status = Some(match st {
                Status::Done if k.serial == self.project_serial => {
                    let paths = vec![k.out.clone()];
                    self.file_drop.hover(ctx, &paths, &self.project.media_pool);
                    self.file_drop.drop(paths, Some(k.place));
                    format!("Generated {name} in {}.", k.out.parent().map(|d| d.display().to_string()).unwrap_or_default())
                }
                Status::Done => format!("Generated {} (another project is open now: it was not placed).", k.out.display()),
                Status::Cancelled => "Cancelled.".into(),
                Status::Failed(e) => format!("Text to Speech: {e}"),
                Status::Running => unreachable!(),
            });
        }
        // An import that ended: what was copied goes into Project Media (also after Cancel or an error).
        let s = &mut self.services;
        let ended = s.import.as_ref().map(|(j, ..)| j.job.status()).filter(|st| *st != Status::Running);
        if let Some(st) = ended {
            let (j, dest, serial) = s.import.take().expect("a job");
            let files = j.files();
            let n = files.len();
            s.devx.status = Some(match &st {
                Status::Failed(e) => format!("Import: {e} ({n} copied into {})", dest.display()),
                Status::Cancelled => format!("Import cancelled: {n} copied into {}.", dest.display()),
                _ => format!("Imported {n} into {}.", dest.display()),
            });
            if serial != self.project_serial {
                s.devx.status = Some(format!("Copied {n} into {} (another project is open now: not added to it).", dest.display()));
            } else if n > 0 {
                s.devx.picked.clear();
                self.import_new(ctx, files);
            }
        }
    }

    /// The Dashboard's figures now (the system readings are the sampler's last).
    pub(super) fn dash_info(&self) -> crate::ui::DashInfo {
        let ram = crate::engine::ram_status();
        let playback = self.preview.playback().map(|(shows, st)| crate::ui::PlayFigures {
            fps: shows.fps,
            shown: shows.shown,
            dropped: shows.dropped,
            decoders: st.live_decoders.load(std::sync::atomic::Ordering::Relaxed),
            cache_hits: st.cache_hit_pct.load(std::sync::atomic::Ordering::Relaxed),
        });
        crate::ui::DashInfo {
            snap: self.services.dash.snapshot(),
            live: self.devices,
            display: sysinfo::display_adapter().unwrap_or_else(|| "Drawn through OpenGL (eframe's glow painter)".into()),
            compositor: crate::engine::gpu::status(),
            target_fps: self.project.settings.frame_rate,
            playback,
            ram_preview: (ram.frames, ram.bytes, crate::engine::caches::ram_bytes()),
            disk_cache_cap: crate::engine::caches::disk_bytes(),
        }
    }

    /// The Dashboard is on screen: keep its readings coming (devices only).
    pub(super) fn want_dashboard(&mut self, ctx: &egui::Context) {
        if !self.devices {
            return;
        }
        let project = self.project.path.as_ref().and_then(|p| p.parent()).filter(|d| !d.as_os_str().is_empty()).map(|d| d.to_path_buf());
        let dirs = vec![("Project".to_string(), project.unwrap_or_else(documents)), ("Temp".to_string(), std::env::temp_dir())];
        let cache = crate::engine::caches::disk_dir().filter(|_| crate::engine::caches::disk_bytes() > 0);
        self.services.dash.want(dirs, cache, &crate::repaint(ctx));
    }

    /// Tests: a Generate or an import is running, a listing is on its way.
    #[cfg(test)]
    pub(super) fn services_busy(&self) -> bool {
        self.services.speaking.is_some() || self.services.import.is_some() || self.services.scan.is_some() || self.services.voices.is_some()
    }
}
