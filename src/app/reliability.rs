//! R42-R46: the reliability features' app state and dialogs: Save Version, the offer when a project file cannot be
//! read, the notes from opening a file (migration, read-only, repairs), and (R43-R46) crash recovery, the crash-report
//! offer, the diagnostic report and the roll-back offer.
use eframe::egui;
use std::path::PathBuf;
use crate::project::CorruptOffer;
use crate::ui::MenuAction;
use crate::ui::dialogs::{self, CorruptChoice, CrashChoice, DiagAction, RecoverChoice};
use super::MeridianApp;

#[derive(Default)]
pub struct Rel {
    /// File › Save Version, open.
    pub save_version: Option<dialogs::SaveVersion>,
    /// A project file that could not be read, with its backup and autosave.
    pub corrupt: Option<CorruptOffer>,
    /// What `Project::open` had to say about the file just opened (intro, lines).
    pub open_notes: Option<(String, Vec<String>)>,
    /// R43: autosave and session markers are on (off in the harness unless MILAN_APPDATA points at a test folder).
    pub autosave: bool,
    /// R43: the Recover Projects dialog, open; a recovered project waiting on the save prompt to replace the one shown;
    /// the recovered project shown (with `project_serial` then), whose autosave is offered again until it is saved or
    /// discarded.
    pub recover: Option<dialogs::Recover>,
    pub pending: Option<(crate::project::Project, crate::autosave::Recoverable)>,
    pub recovered: Option<(u64, crate::autosave::Recoverable)>,
    /// R44: the newest crash report not offered yet, and Help › Create Diagnostic Report, open.
    pub crash_offer: Option<PathBuf>,
    pub diagnostics: Option<dialogs::Diagnostics>,
    /// R46: the Roll Back dialog, open (true: offered because this version failed to start twice), the installer it
    /// would run, and whether the first frame has cleared the start marker.
    pub rollback: Option<bool>,
    pub previous: Option<crate::updater::Previous>,
    pub started: bool,
}

impl Rel {
    /// A modal of this module is open (keys go to it, not the timeline).
    pub fn modal(&self) -> bool {
        self.save_version.is_some()
            || self.corrupt.is_some()
            || self.open_notes.is_some()
            || self.recover.is_some()
            || self.crash_offer.is_some()
            || self.diagnostics.is_some()
            || self.rollback.is_some()
    }
}

impl MeridianApp {
    /// R43, at start: the autosaves of sessions that are not running any more go into the Recover Projects dialog.
    pub(super) fn offer_recovery(&mut self) {
        let Some(dir) = crate::autosave::sessions_dir() else { return };
        let items = crate::autosave::recoverable(crate::autosave::stale_sessions(&dir, crate::autosave::process_running));
        if !items.is_empty() {
            log::info!("{} project(s) to recover from earlier sessions", items.len());
            self.rel.recover = Some(dialogs::Recover::new(items));
        }
    }

    /// R44, at start: the newest crash report, once.
    pub(super) fn offer_crash_report(&mut self) {
        let Some(dir) = crate::logger::crashes_dir() else { return };
        let Some(newest) = crate::logger::crash_reports(&dir).into_iter().next() else { return };
        let name = newest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if self.prefs.crash_seen.as_deref() != Some(name.as_str()) {
            log::info!("offering crash report {name}");
            self.rel.crash_offer = Some(newest);
        }
    }

    pub(super) fn show_reliability(&mut self, ctx: &egui::Context) {
        if !self.rel.started {
            // R46: the first frame: this version starts, so the start marker goes.
            self.rel.started = true;
            if self.rel.autosave {
                if let Some(d) = crate::updater::updates_dir() {
                    crate::updater::start_ok(&d);
                }
            }
        }
        if let Some(failed) = self.rel.rollback {
            match dialogs::rollback_window(ctx, self.rel.previous.as_ref(), failed) {
                Some(true) => {
                    self.rel.rollback = None;
                    if let Some(p) = self.rel.previous.clone() {
                        log::info!("rolling back to {} with {}", p.version, p.exe.display());
                        self.install_on_exit = Some((p.exe, p.sha256));
                        self.request(ctx, MenuAction::Exit);
                    }
                }
                Some(false) => self.rel.rollback = None,
                None => {}
            }
        }
        if let Some(report) = self.rel.crash_offer.clone() {
            if let Some(choice) = dialogs::crash_offer_window(ctx, &report) {
                match choice {
                    CrashChoice::OpenReport => dialogs::open_file(&report),
                    CrashChoice::ReportOnGitHub => dialogs::open_url(&dialogs::issue_url(crate::updater::CURRENT, &report)),
                    CrashChoice::Close => {}
                }
                self.rel.crash_offer = None;
                self.prefs.crash_seen = report.file_name().map(|n| n.to_string_lossy().into_owned());
                self.save_prefs();
            }
        }
        if let Some(choice) = self.rel.diagnostics.as_mut().and_then(|d| d.show(ctx)) {
            if let DiagAction::OpenFolder(dir) = choice {
                dialogs::open_file(&dir);
            }
            self.rel.diagnostics = None;
        }
        // Waits behind the save prompt its Open asked for.
        let asking = self.confirm.is_some();
        if let Some(choice) = self.rel.recover.as_mut().filter(|_| !asking).and_then(|r| r.show(ctx)) {
            self.recover_choice(ctx, choice);
        }
        if let Some(d) = &mut self.rel.save_version {
            match d.show(ctx) {
                Some(true) => {
                    let (path, note) = (d.path.clone(), d.note.trim().to_string());
                    self.rel.save_version = None;
                    self.project.version_note = (!note.is_empty()).then_some(note);
                    let r = self.project.save(&path).map(|_| true).map_err(|e| format!("{}: {e}", path.display()));
                    if self.save_result(r) {
                        log::info!("saved version {}", path.display());
                    }
                }
                Some(false) => self.rel.save_version = None,
                None => {}
            }
        }
        if let Some(offer) = &self.rel.corrupt {
            let file = match dialogs::corrupt_window(ctx, offer) {
                Some(CorruptChoice::Backup) => offer.backup.clone(),
                Some(CorruptChoice::Autosave) => offer.autosave.clone(),
                Some(CorruptChoice::Cancel) => {
                    self.rel.corrupt = None;
                    None
                }
                None => None,
            };
            if let Some(file) = file {
                let offer = self.rel.corrupt.take().expect("the offer is open");
                match offer.open_copy(&file) {
                    Ok(p) => {
                        log::info!("opened {} as an unsaved copy of {}", file.display(), offer.path.display());
                        self.switch_project(p);
                        self.message = Some(format!("Opened {} as an unsaved copy; Save asks where to put it.", file.display()));
                    }
                    Err(e) => self.message = Some(format!("Could not open {}: {e}", file.display())),
                }
            }
        }
        if self.rel.open_notes.as_ref().is_some_and(|(intro, lines)| dialogs::report(ctx, "Open Project", intro, lines)) {
            self.rel.open_notes = None;
        }
    }

    /// R43: what the Recover Projects dialog's buttons do. Open replaces the project shown through the save prompt, as
    /// File › Open does; Discard deletes the autosave, which is then offered no more.
    pub(super) fn recover_choice(&mut self, ctx: &egui::Context, choice: RecoverChoice) {
        let Some(r) = self.rel.recover.as_mut() else { return };
        match choice {
            RecoverChoice::Open(n) => {
                let it = r.items[n].clone();
                match it.open_copy() {
                    Ok(p) => {
                        self.rel.pending = Some((p, it));
                        self.request(ctx, MenuAction::OpenCopy);
                    }
                    Err(e) => self.message = Some(format!("Could not open {}: {e}", it.autosave.display())),
                }
            }
            RecoverChoice::Discard(n) => {
                let it = r.items.remove(n);
                it.delete_files();
                it.forget();
            }
            RecoverChoice::KeepForLater => self.rel.recover = None,
        }
        if self.rel.recover.as_ref().is_some_and(|r| r.items.is_empty()) {
            self.rel.recover = None;
        }
    }

    /// R43: `project`, recovered from `it`, is now shown (the save prompt answered): it leaves the dialog, and its
    /// autosave stays offered until it is saved or discarded.
    pub(super) fn recovered(&mut self, it: crate::autosave::Recoverable) {
        log::info!("recovered {} from {}", it.name, it.autosave.display());
        if let Some(r) = &mut self.rel.recover {
            r.take(&it.autosave);
            if r.items.is_empty() {
                self.rel.recover = None;
            }
        }
        self.message = Some(format!("Recovered {} from its autosave as an unsaved copy; Save asks where to put it.", it.name));
        self.rel.recovered = Some((self.project_serial, it));
    }

    /// R43: the project shown was saved, or discarded at the save prompt: when it is a recovered one, its autosave is
    /// not offered again.
    pub(super) fn settle_recovered(&mut self) {
        if let Some((serial, it)) = self.rel.recovered.take() {
            if serial == self.project_serial {
                it.delete_files();
                it.forget();
            } else {
                self.rel.recovered = Some((serial, it));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autosave::{self, SessionMarker, SessionProject};
    use crate::project::Project;

    /// A crashed session (a pid no longer running) that left autosaves of two never-saved projects, A and B, in `dir`.
    fn crashed_session(dir: &std::path::Path) -> std::path::PathBuf {
        let _ = std::fs::remove_dir_all(dir);
        let sessions = dir.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let mut projects = Vec::new();
        for name in ["A", "B"] {
            let autosave = dir.join(format!("{name}-4120-autosave.mnle"));
            std::fs::write(&autosave, serde_json::to_string(&Project::new(name)).unwrap()).unwrap();
            projects.push(SessionProject { name: name.into(), path: None, autosave });
        }
        let marker = SessionMarker { pid: 0x7FFF_FFF1, start: 0, version: "0".into(), projects };
        marker.write(&sessions).unwrap();
        sessions
    }

    /// What the next start would offer.
    fn offered(sessions: &std::path::Path) -> Vec<String> {
        autosave::recoverable(autosave::stale_sessions(sessions, |_| false)).into_iter().map(|r| r.name).collect()
    }

    /// Recover Projects: opening a second recovered project while the first (an unsaved copy) is shown asks to save
    /// the first, as every other way of replacing the project does, and a recovered project's autosave is offered
    /// again at the next start until it is saved or discarded.
    #[test]
    fn a_second_recovered_project_asks_to_save_the_first_and_both_stay_offered() {
        let dir = std::env::temp_dir().join("milan-agent").join("bugs2").join(format!("recover-{}", std::process::id()));
        let sessions = crashed_session(&dir);
        let (mut app, ctx) = MeridianApp::headless();
        app.rel.recover = Some(dialogs::Recover::new(autosave::recoverable(autosave::stale_sessions(&sessions, |_| false))));
        app.recover_choice(&ctx, RecoverChoice::Open(0));
        assert_eq!((app.project.name.as_str(), app.project.modified), ("A", true));
        assert_eq!(offered(&sessions), ["A", "B"], "A is open, not saved: still offered");
        // B while A is unsaved: the save prompt first, and A stays.
        app.recover_choice(&ctx, RecoverChoice::Open(0));
        assert!(app.confirm.is_some(), "no save prompt before replacing the unsaved recovered A");
        assert_eq!(app.project.name, "A");
        // Cancel: A stays, and B is still in the dialog.
        let action = app.confirm.expect("asked");
        app.answer_save_prompt(&ctx, action, Some(2), false);
        assert_eq!(app.project.name, "A");
        assert_eq!(app.rel.recover.as_ref().map(|r| r.items.len()), Some(1));
        // Again, and No: A is discarded (its autosave goes), B opens and is still offered until it is saved.
        app.recover_choice(&ctx, RecoverChoice::Open(0));
        let action = app.confirm.expect("asked");
        app.answer_save_prompt(&ctx, action, Some(1), false);
        assert_eq!((app.project.name.as_str(), app.project.modified), ("B", true));
        assert_eq!(offered(&sessions), ["B"]);
        assert!(app.rel.recover.is_none(), "nothing left to recover in the dialog");
        // Saved: B is no longer offered, and the crashed session's marker is gone with its last project.
        let file = dir.join("B.mnle");
        app.project.save(&file).unwrap();
        assert!(app.save_result(Ok(true)));
        assert!(offered(&sessions).is_empty());
        assert!(!SessionMarker::file(&sessions, 0x7FFF_FFF1).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
