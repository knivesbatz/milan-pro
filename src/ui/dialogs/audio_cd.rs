//! R59: Tools › Burn Disc › Track-at-Once / Disc-at-Once Audio CD... and File › Extract Audio from CD.... Both list the
//! drives on a thread of their own (IMAPI2's writers; Windows' CD drives and the disc's table of contents), so the
//! dialog never waits on a drive, and say so plainly when there is no drive, no writable drive or no disc. Without
//! devices (tests, the screenshot harness) nothing is listed and no drive is ever opened. The burn and the rip run as
//! `cd::CdJob`s; the dialog shows their progress and Cancel.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use eframe::egui::*;
use crate::engine::cd::{self, BurnMode, BurnPlan, CdJob, DiscTrack, drive::Recorder};
use crate::engine::render::Status;
use crate::ui::widgets;

/// A result a thread fills in (None while it works).
type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

/// `work` on a "milan-cd" thread, into a slot; the dialog repaints when it is done.
fn spawn<T: Send + 'static>(ctx: &Context, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Slot<T> {
    let slot: Slot<T> = Arc::default();
    let (s, c) = (slot.clone(), ctx.clone());
    let started = std::thread::Builder::new().name("milan-cd".into()).spawn(move || {
        let r = work();
        *s.lock().unwrap() = Some(r);
        c.request_repaint();
    });
    if let Err(e) = started {
        *slot.lock().unwrap() = Some(Err(e.to_string()));
    }
    slot
}

fn ready<T: Clone>(s: &Slot<T>) -> Option<Result<T, String>> {
    s.lock().unwrap().clone()
}

/// The progress rows of a running job and its end; true once it has ended (Done, Failed or Cancelled).
fn job_rows(ui: &mut Ui, job: &CdJob, done: &str) -> bool {
    match job.job.status() {
        Status::Running => {
            ui.label(job.stage());
            widgets::progress(ui, job.job.fraction(), None, Some(ui.available_width()));
            false
        }
        Status::Done => {
            ui.label(done);
            true
        }
        Status::Failed(e) => {
            ui.colored_label(crate::ui::theme::get().warning_text, format!("Failed: {e}"));
            true
        }
        Status::Cancelled => {
            ui.label("Cancelled.");
            true
        }
    }
}

// ---- Burn ----

/// What the burn dialog asks of the app.
pub enum BurnAnswer {
    /// Burn on the recorder of this id (the app renders and starts the job: `start`).
    Burn(String),
    Close,
}

pub struct BurnDialog {
    pub mode: BurnMode,
    pub plan: Result<BurnPlan, String>,
    drives: Slot<Vec<Recorder>>,
    /// The chosen recorder's id.
    pub drive: Option<String>,
    devices: bool,
    pub job: Option<CdJob>,
}

impl BurnDialog {
    /// The dialog for `plan`; with `devices` the writers are listed on a thread (`last`: the one used last).
    pub fn open(ctx: &Context, mode: BurnMode, plan: Result<BurnPlan, String>, devices: bool, last: Option<String>) -> Self {
        let drives = if devices { spawn(ctx, cd::drive::recorders) } else { Arc::new(Mutex::new(Some(Ok(Vec::new())))) };
        BurnDialog { mode, plan, drives, drive: last, devices, job: None }
    }

    /// The writers, once listed.
    pub fn drives(&self) -> Option<Result<Vec<Recorder>, String>> {
        ready(&self.drives)
    }

    /// Why Burn is greyed, or None.
    pub fn blocked(&self) -> Option<String> {
        let plan = match &self.plan {
            Ok(p) => p,
            Err(e) => return Some(e.clone()),
        };
        let drives = match self.drives() {
            None => return Some("Looking for CD writers...".into()),
            Some(Err(e)) => return Some(e),
            Some(Ok(d)) => d,
        };
        if drives.is_empty() {
            return Some("No writable CD drive was found.".into());
        }
        let Some(r) = drives.iter().find(|r| Some(&r.id) == self.drive.as_ref()) else { return Some("Choose a drive.".into()) };
        if let Some(why) = &r.not_ready {
            return Some(format!("{}: {why}.", r.name));
        }
        if self.mode == BurnMode::DiscAtOnce || r.free > 0 {
            let need = plan.disc_sectors();
            if r.free > 0 && need > r.free {
                return Some(format!("The disc has {} free; the layout needs {}.", cd::msf(r.free), cd::msf(need)));
            }
        }
        None
    }

    pub fn show(&mut self, ctx: &Context) -> Option<BurnAnswer> {
        // The first writer that can burn is chosen when none (or one no longer there) is.
        if let Some(Ok(d)) = self.drives() {
            if !d.iter().any(|r| Some(&r.id) == self.drive.as_ref()) {
                self.drive = d.iter().find(|r| r.not_ready.is_none()).or(d.first()).map(|r| r.id.clone());
            }
        }
        let blocked = self.blocked();
        let mut answer = None;
        let title = self.mode.title();
        let (hit, close) = super::modal(ctx, "burn_audio_cd", title, vec2(470.0, 420.0), |ui| {
            if let Some(job) = &self.job {
                let ended = job_rows(ui, job, "The disc is written.");
                ui.add_space(8.0);
                return super::button_row(ui, &[(if ended { "Close" } else { "Cancel" }, true)]).map(|_| if ended { 1 } else { 2 });
            }
            match self.drives() {
                None => _ = super::row(ui, "Drive:", 60.0, false, |ui| ui.label("Looking for CD writers...")),
                Some(Err(e)) => _ = super::row(ui, "Drive:", 60.0, false, |ui| ui.label(e)),
                Some(Ok(d)) if d.is_empty() => {
                    _ = super::row(ui, "Drive:", 60.0, false, |ui| {
                        ui.label(if self.devices { "No writable CD drive was found." } else { "No writable CD drive (devices are off)." })
                    })
                }
                Some(Ok(d)) => super::row(ui, "Drive:", 60.0, true, |ui| {
                    let name = |r: &Recorder| match &r.not_ready {
                        None => r.name.clone(),
                        Some(why) => format!("{} ({why})", r.name),
                    };
                    let cur = d.iter().find(|r| Some(&r.id) == self.drive.as_ref()).map_or(String::new(), name);
                    widgets::combo(ui, "cd_burn_drive", 360.0, cur, |ui| {
                        for r in &d {
                            if ui.selectable_label(Some(&r.id) == self.drive.as_ref(), name(r)).clicked() {
                                self.drive = Some(r.id.clone());
                            }
                        }
                    });
                }),
            }
            if self.devices && widgets::push_button_enabled(ui, self.drives().is_some(), "Refresh drives").clicked() {
                self.drives = spawn(ui.ctx(), cd::drive::recorders);
            }
            ui.separator();
            match &self.plan {
                Err(e) => _ = ui.label(e),
                Ok(p) => {
                    ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                        for t in &p.tracks {
                            let mut extra = Vec::new();
                            if !t.indexes.is_empty() {
                                extra.push(format!("{} indexes", t.indexes.len()));
                            }
                            if !t.isrc.is_empty() {
                                extra.push(format!("ISRC {}", t.isrc));
                            }
                            let extra = if extra.is_empty() { String::new() } else { format!("  ({})", extra.join(", ")) };
                            ui.label(format!(
                                "{:>2}.  {}  {}{extra}",
                                t.number,
                                cd::msf(t.sectors),
                                if t.name.is_empty() { "(no name)" } else { &t.name }
                            ));
                        }
                    });
                    ui.label(format!(
                        "{} tracks, {} of audio; {} on the disc.",
                        p.tracks.len(),
                        cd::msf(p.span_sectors()),
                        cd::msf(p.disc_sectors())
                    ));
                    for n in &p.notes {
                        ui.label(RichText::new(n).small());
                    }
                }
            }
            if let Some(b) = &blocked {
                ui.add_space(4.0);
                ui.label(RichText::new(b).small());
            }
            ui.add_space(8.0);
            super::button_row(ui, &[("Burn", blocked.is_none()), ("Cancel", true)])
        });
        match hit {
            Some(0) => answer = self.drive.clone().map(BurnAnswer::Burn),
            Some(1) => answer = Some(BurnAnswer::Close),
            Some(2) => {
                if let Some(j) = &self.job {
                    j.job.cancel();
                }
            }
            _ => {}
        }
        if close && answer.is_none() {
            // A running burn is not left behind by Esc: it goes on and the dialog stays.
            if self.job.as_ref().is_none_or(|j| j.job.status() != Status::Running) {
                answer = Some(BurnAnswer::Close);
            }
        }
        answer
    }
}

// ---- Extract ----

/// What the extract dialog asks of the app.
pub enum ExtractAnswer {
    /// Rip these tracks of drive `letter`, to the WAVs given.
    Extract(String, Vec<DiscTrack>),
    /// The rip ended: import its files (if any) and close.
    Done(Vec<PathBuf>),
    Close,
}

pub struct ExtractDialog {
    drives: Vec<String>,
    pub drive: Option<String>,
    toc: Option<Slot<Vec<DiscTrack>>>,
    picked: Vec<bool>,
    /// Where the WAVs go.
    pub folder: PathBuf,
    devices: bool,
    pub job: Option<CdJob>,
}

impl ExtractDialog {
    /// The dialog; with `devices` the CD drives are listed (Windows' drive types, at once) and the disc in the chosen
    /// one (`last`, else the first) is read on a thread.
    pub fn open(ctx: &Context, devices: bool, last: Option<String>, folder: PathBuf) -> Self {
        let drives = if devices { cd::drive::cd_drives() } else { Vec::new() };
        let drive = last.filter(|d| drives.contains(d)).or_else(|| drives.first().cloned());
        let mut d = ExtractDialog { drives, drive, toc: None, picked: Vec::new(), folder, devices, job: None };
        d.read(ctx);
        d
    }

    fn read(&mut self, ctx: &Context) {
        self.picked.clear();
        self.toc = self.drive.clone().filter(|_| self.devices).map(|d| spawn(ctx, move || cd::drive::read_toc(&d)));
    }

    /// The disc's tracks, once read.
    pub fn tracks(&self) -> Option<Result<Vec<DiscTrack>, String>> {
        self.toc.as_ref().and_then(ready)
    }

    pub fn show(&mut self, ctx: &Context) -> Option<ExtractAnswer> {
        let tracks = self.tracks();
        if let Some(Ok(t)) = &tracks {
            if self.picked.len() != t.len() {
                self.picked = t.iter().map(|t| t.audio).collect();
            }
        }
        let mut reread = false;
        let (hit, close) = super::modal(ctx, "extract_audio_cd", "Extract Audio from CD", vec2(440.0, 400.0), |ui| {
            if let Some(job) = &self.job {
                let ended = job_rows(ui, job, "The tracks are extracted and added to Project Media.");
                ui.add_space(8.0);
                return super::button_row(ui, &[(if ended { "Close" } else { "Cancel" }, true)]).map(|_| if ended { 3 } else { 2 });
            }
            if self.drives.is_empty() {
                super::row(ui, "Drive:", 60.0, false, |ui| {
                    ui.label(if self.devices { "No CD drive was found." } else { "No CD drive (devices are off)." })
                });
            } else {
                super::row(ui, "Drive:", 60.0, true, |ui| {
                    widgets::combo(ui, "cd_extract_drive", 120.0, self.drive.clone().unwrap_or_default(), |ui| {
                        for d in &self.drives {
                            if ui.selectable_label(Some(d) == self.drive.as_ref(), d).clicked() && Some(d) != self.drive.as_ref() {
                                self.drive = Some(d.clone());
                                reread = true;
                            }
                        }
                    });
                    if widgets::push_button(ui, "Refresh").on_hover_text("Read the disc again").clicked() {
                        reread = true;
                    }
                });
            }
            ui.separator();
            match &tracks {
                _ if self.drives.is_empty() => {}
                None => _ = ui.label("Reading the disc..."),
                Some(Err(e)) => _ = ui.label(e),
                Some(Ok(t)) => {
                    ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                        for (k, tr) in t.iter().enumerate() {
                            let secs = tr.seconds();
                            let text = format!(
                                "Track {:02}   {}:{:02}{}",
                                tr.number,
                                secs as u64 / 60,
                                secs as u64 % 60,
                                if tr.audio { "" } else { "   (data)" }
                            );
                            if let Some(on) = self.picked.get_mut(k) {
                                widgets::checkbox_enabled(ui, tr.audio, on, text);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        if widgets::push_button(ui, "Select All").clicked() {
                            for (on, tr) in self.picked.iter_mut().zip(t) {
                                *on = tr.audio;
                            }
                        }
                        if widgets::push_button(ui, "Select None").clicked() {
                            self.picked.iter_mut().for_each(|on| *on = false);
                        }
                    });
                }
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "The tracks are saved as WAV files (44.1 kHz, 16-bit) in {} and added to Project Media.",
                    self.folder.display()
                ))
                .small(),
            );
            ui.add_space(8.0);
            let any = self.picked.iter().any(|&p| p);
            super::button_row(ui, &[("OK", any && matches!(tracks, Some(Ok(_)))), ("Cancel", true)])
        });
        if reread {
            self.read(ctx);
        }
        match hit {
            Some(0) => {
                let (Some(drive), Some(Ok(t))) = (self.drive.clone(), tracks) else { return None };
                let chosen = t.into_iter().zip(&self.picked).filter(|(t, on)| **on && t.audio).map(|(t, _)| t).collect();
                return Some(ExtractAnswer::Extract(drive, chosen));
            }
            Some(1) => return Some(ExtractAnswer::Close),
            Some(2) => {
                if let Some(j) = &self.job {
                    j.job.cancel();
                }
            }
            Some(3) => return Some(ExtractAnswer::Done(self.job.as_ref().map(CdJob::files).unwrap_or_default())),
            _ => {}
        }
        if close {
            return match &self.job {
                Some(j) if j.job.status() == Status::Running => None,
                Some(j) => Some(ExtractAnswer::Done(j.files())),
                None => Some(ExtractAnswer::Close),
            };
        }
        None
    }
}
