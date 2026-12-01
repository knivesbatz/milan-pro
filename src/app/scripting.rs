//! R60: Tools › Scripting. Run Script... runs a `.rhai` file, Rescan Script Menu Folder lists the scripts of the
//! script menu folders under Tools › Scripting (`Command::Script`, keys bindable in Customize Keyboard), and a run is
//! one undo step ("Run Script: <name>" in the status bar) or, on an error, nothing at all and a box saying where.
//! The script API is `milan_core::script` (docs/SCRIPTING.md); `AppHost` lends it the app's exports (EDL, OTIO, FCP
//! XML: R28/R29), subtitles (R39) and the render queue (R12: renders are queued once the script ends without an error).
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use milan_core::script::{self, Host};
use super::MeridianApp;
use crate::interchange::{Format, subtitles};
use crate::project::Project;
use crate::render::{BUILTIN, BatchMode, Opts, Template};
use crate::ui::keymap;

/// The user's script menu folder: `Script Menu` in %APPDATA%\MilanPro (or in `MILAN_APPDATA`, the harness's and tests'
/// folder). Milan Pro reads it; the user puts scripts there.
pub(crate) fn user_dir() -> Option<PathBuf> {
    milan_core::autosave::data_root().map(|d| d.join("Script Menu"))
}

/// The bundled example scripts: the `Script Menu` folder beside MilanPro.exe (the installer puts them there), else the
/// source tree's `assets/script-menu` (a development build, the tests).
pub(crate) fn bundled_dir() -> PathBuf {
    let installed = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("Script Menu"))).filter(|d| d.is_dir());
    installed.unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("script-menu"))
}

/// The folders the script menu lists, the user's first (a user's copy of a bundled script replaces it). The demo
/// harness reads the user's folder only when `MILAN_APPDATA` points it at a test folder.
pub(crate) fn script_dirs(demo: bool) -> Vec<PathBuf> {
    let user = (!demo || std::env::var_os("MILAN_APPDATA").is_some_and(|d| !d.is_empty())).then(user_dir).flatten();
    user.into_iter().chain([bundled_dir()]).collect()
}

/// What a script asks of the app: exports and subtitles now, renders once it has ended without an error.
pub(crate) struct AppHost {
    templates: Vec<Template>,
    /// The renders to queue: a snapshot of the project, the template, the file, the range.
    pub renders: Vec<(Project, Template, PathBuf, (f64, f64))>,
}

impl AppHost {
    pub fn new(user_templates: &[Template]) -> Self {
        Self { templates: BUILTIN.iter().chain(user_templates).cloned().collect(), renders: Vec::new() }
    }

    fn template(&self, name: &str) -> Result<Template, String> {
        let t = self.templates.iter().find(|t| t.name == name).or_else(|| self.templates.iter().find(|t| t.name.eq_ignore_ascii_case(name)));
        let t = t.ok_or_else(|| format!("there is no render template \"{name}\" (render_templates() lists them)"))?;
        t.check().map_err(|e| format!("{}: {e}", t.name))?;
        Ok(t.clone())
    }
}

fn sub_format(path: &Path) -> Result<subtitles::Format, String> {
    match subtitles::Format::of(path) {
        Some(f @ (subtitles::Format::Srt | subtitles::Format::Vtt)) => Ok(f),
        _ => Err("subtitles are written as .srt or .vtt".into()),
    }
}

fn write_cues(path: &Path, cues: &[subtitles::Cue]) -> Result<usize, String> {
    let f = sub_format(path)?;
    std::fs::write(path, subtitles::write(cues, f)).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(cues.len())
}

fn out_dir_exists(out: &Path) -> Result<(), String> {
    match out.parent() {
        Some(d) if d.is_dir() => Ok(()),
        _ => Err(format!("the folder of {} does not exist", out.display())),
    }
}

impl Host for AppHost {
    fn export(&mut self, project: &Project, format: &str, path: &Path) -> Result<Vec<String>, String> {
        let fmt = match format {
            "edl" => Format::Edl,
            "otio" => Format::Otio,
            "xmeml" | "fcp7" => Format::Xmeml,
            "fcpxml" => Format::Fcpxml,
            f => return Err(format!("unknown format \"{f}\"")),
        };
        out_dir_exists(path)?;
        crate::interchange::export(fmt, project, path).map_err(|e| e.to_string())
    }

    fn export_subtitles(&mut self, project: &Project, track: Option<usize>, path: &Path) -> Result<usize, String> {
        sub_format(path)?;
        let track = match track {
            Some(t) => t,
            None => subtitles::text_tracks(project).first().map(|t| t.0).ok_or("the project has no Titles & Text events")?,
        };
        write_cues(path, &subtitles::cues_of(project, track, (0.0, f64::INFINITY)))
    }

    fn export_region_subtitles(&mut self, project: &Project, path: &Path) -> Result<usize, String> {
        write_cues(path, &subtitles::regions(project).cues)
    }

    fn insert_subtitles(&mut self, project: &mut Project, path: &Path) -> Result<usize, String> {
        let subs = subtitles::read(path)?;
        if subs.cues.is_empty() {
            return Ok(0);
        }
        subtitles::insert(project, &subs, subtitles::Target::NewTrack, 0.0, true).map(|ids| ids.len())
    }

    fn insert_region_subtitles(&mut self, project: &mut Project) -> Result<usize, String> {
        let subs = subtitles::regions(project);
        if subs.cues.is_empty() {
            return Ok(0);
        }
        subtitles::insert(project, &subs, subtitles::Target::NewTrack, 0.0, false).map(|ids| ids.len())
    }

    fn render_templates(&self) -> Vec<String> {
        self.templates.iter().map(|t| t.name.clone()).collect()
    }

    fn render(&mut self, project: &Project, template: &str, out: &Path, range: (f64, f64)) -> Result<PathBuf, String> {
        let t = self.template(template)?;
        let ext = out.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext != t.ext() {
            return Err(format!("{} renders .{} files, not {}", t.name, t.ext(), out.display()));
        }
        out_dir_exists(out)?;
        self.renders.push((project.clone(), t, out.to_path_buf(), range));
        Ok(out.to_path_buf())
    }

    fn batch_render(&mut self, project: &Project, templates: &[String], base: &Path, mode: &str) -> Result<Vec<PathBuf>, String> {
        let chosen = templates.iter().map(|n| self.template(n)).collect::<Result<Vec<Template>, String>>()?;
        out_dir_exists(base)?;
        let mode = match mode {
            "selection" if project.timeline.loop_region.is_some_and(|(a, b)| b > a) => BatchMode::Selection,
            "selection" => return Err("there is no time selection".into()),
            "regions" if !project.timeline.regions.is_empty() => BatchMode::Regions,
            "regions" => return Err("the project has no regions".into()),
            _ => BatchMode::Project,
        };
        let jobs = crate::render::batch(project, &chosen.iter().collect::<Vec<_>>(), base, mode);
        let outs = jobs.iter().map(|j| j.1.clone()).collect();
        self.renders.extend(jobs.into_iter().map(|(t, out, range)| (project.clone(), t, out, range)));
        Ok(outs)
    }
}

impl MeridianApp {
    /// Tools › Scripting › Rescan Script Menu Folder (and startup): the scripts of the script menu folders. Outside
    /// the tests the keymap learns them too, so their keys (Customize Keyboard) work.
    pub(super) fn rescan_scripts(&mut self) {
        self.scripts = script::scan(&self.script_dirs);
        if self.own_keys {
            keymap::set_scripts(self.scripts.iter().map(|s| (s.name.clone(), s.id)).collect());
            keymap::set_overrides(&self.prefs.keys);
        }
    }

    /// Tools › Scripting › Run Script...: a `.rhai` file from anywhere (the dialog opens on the user's script folder).
    pub(super) fn run_script_dialog(&mut self) {
        let mut dlg = rfd::FileDialog::new().set_title("Run Script").add_filter("Milan Pro script (*.rhai)", &[script::EXT]);
        if let Some(d) = self.script_dirs.iter().find(|d| d.is_dir()) {
            dlg = dlg.set_directory(d);
        }
        if let Some(path) = dlg.pick_file() {
            self.run_script_file(&path);
        }
    }

    /// A script of the script menu (or bound to a key).
    pub(super) fn run_menu_script(&mut self, id: u32) {
        match self.scripts.iter().find(|s| s.id == id).map(|s| s.path.clone()) {
            Some(path) => self.run_script_file(&path),
            None => self.message = Some("That script is no longer in the script menu: Rescan Script Menu Folder.".into()),
        }
    }

    pub(super) fn run_script_file(&mut self, path: &Path) {
        let name = path.file_stem().map_or_else(|| "script".into(), |n| n.to_string_lossy().into_owned());
        match std::fs::read_to_string(path) {
            Ok(src) => self.run_script(&name, src.trim_start_matches('\u{feff}')),
            Err(e) => self.vegas_report = Some((format!("Run Script: {name}"), format!("Cannot read {}: {e}", path.display()), Vec::new())),
        }
    }

    /// Run `source` against the project: what it changed is one undo step; an error changes nothing and says where.
    pub(super) fn run_script(&mut self, name: &str, source: &str) {
        let title = format!("Run Script: {name}");
        if self.dragging() {
            self.message = Some(format!("{title}: finish the drag first."));
            return;
        }
        let host = Rc::new(RefCell::new(AppHost::new(&self.prefs.render_templates)));
        let out = script::run(source, &self.project, &self.sel.clips, host.clone(), script::Limits::default());
        if let Some(e) = out.error {
            let intro = format!("The script stopped; the project is as it was.\n\n{e}");
            self.vegas_report = Some((title, intro, out.output));
            return;
        }
        if let Some(p) = out.project {
            let before = std::mem::replace(&mut self.project, p);
            self.history.push(before);
            self.project.mark_modified();
        }
        if let Some(sel) = out.selection {
            self.sel.clips = sel;
        }
        if let Some(c) = out.cursor {
            self.project.timeline.cursor_position = c;
        }
        if let Some(r) = out.time_selection {
            self.project.timeline.loop_region = r;
        }
        let renders = std::mem::take(&mut host.borrow_mut().renders);
        let (mut ids, mut failed) = (Vec::new(), Vec::new());
        for (p, t, file, range) in renders {
            match self.queue.add(&p, &t, file, range, Opts { quickfade: self.prefs.quickfade, ..Opts::default() }) {
                Ok(id) => ids.push(id),
                Err(e) => failed.push(e),
            }
        }
        let queued = ids.len();
        self.batch_started(ids);
        let mut status = title.clone();
        if queued > 0 {
            status += &format!(" ({queued} render{} queued)", if queued == 1 { "" } else { "s" });
        }
        if out.show || !failed.is_empty() {
            let lines: Vec<String> = out.output.into_iter().chain(failed).collect();
            self.vegas_report = Some((title, status.clone(), lines));
        } else if let Some(last) = out.output.last() {
            status += &format!(": {last}");
        }
        self.message = Some(status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::keymap::Command;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join("milan-agent").join("r60").join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Rescan lists a folder's scripts; running one from the menu is one undo step that Undo takes back; an error
    /// changes nothing and shows where it happened.
    #[test]
    fn a_menu_script_is_one_undo_step() {
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        let dir = temp("menu");
        let good = dir.join("Add Two Tracks.rhai");
        std::fs::write(&good, "let t = project.add_video_track(\"A\");\nproject.add_audio_track(\"B\");\nproject.add_marker(2, \"Here\");\nproject.cursor = 2;\nprint(\"done\");\n")
            .unwrap();
        let bad = dir.join("Broken.rhai");
        std::fs::write(&bad, "project.add_video_track(\"C\");\nlet x = project.tracks()[99];\n").unwrap();
        app.script_dirs = vec![dir.clone()];
        app.exec(&ctx, Command::RescanScripts);
        assert_eq!(app.scripts.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Add Two Tracks", "Broken"]);
        let id = app.scripts[0].id;
        let st = app.cmd_state();
        assert!(st.enabled(Command::Script(id)) && st.enabled(Command::RunScript) && !st.enabled(Command::Script(id ^ 1)));
        assert_eq!(st.scripts[0], (id, "Add Two Tracks".to_string()));
        let tracks = |app: &MeridianApp| app.project.timeline.video_tracks.len() + app.project.timeline.audio_tracks.len();
        let n = tracks(&app);
        app.exec(&ctx, Command::Script(id));
        assert_eq!((tracks(&app), app.history.lens().0, app.project.timeline.markers.len()), (n + 2, 1, 1));
        assert_eq!(app.project.timeline.cursor_position, 2.0);
        assert_eq!(app.message.as_deref(), Some("Run Script: Add Two Tracks: done"));
        assert!(app.project.modified && app.vegas_report.is_none());
        app.exec(&ctx, Command::Undo);
        assert_eq!((tracks(&app), app.project.timeline.markers.len()), (n, 0));
        // The broken one: nothing changes, no undo step, and a box says where.
        let steps = app.history.lens();
        app.exec(&ctx, Command::Script(app.scripts[1].id));
        assert_eq!((tracks(&app), app.history.lens()), (n, steps));
        let (title, intro, _) = app.vegas_report.take().expect("the error box");
        assert_eq!(title, "Run Script: Broken");
        assert!(intro.contains("Line 2, column ") && intro.contains("out of bounds"), "{intro}");
        // A script that names no file any more says so.
        std::fs::remove_file(&good).unwrap();
        app.exec(&ctx, Command::Script(id));
        assert!(app.vegas_report.take().is_some_and(|r| r.1.contains("Cannot read")));
        std::fs::remove_file(&bad).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    /// Every bundled example script parses and runs against the demo project (on stand-in media: no FFmpeg), its
    /// exports land beside the project and its renders wait for the queue.
    #[test]
    fn bundled_examples_run_on_the_demo_project() {
        let dir = temp("examples");
        let mut scripts: Vec<PathBuf> = std::fs::read_dir(bundled_dir())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == script::EXT))
            .collect();
        scripts.sort();
        assert!(scripts.len() >= 5, "{scripts:?}");
        for path in &scripts {
            let src = std::fs::read_to_string(path).unwrap();
            script::check(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let (mut p, focus) = crate::demo::stand_in_project(&crate::ui::theme::get());
            p.path = Some(dir.join("Milan Demo.mnle"));
            p.timeline.regions = vec![
                crate::project::Region { start: 0.0, end: 4.0, name: "Opening".into() },
                crate::project::Region { start: 6.0, end: 9.0, name: "Middle".into() },
            ];
            // The demo's focus event, both events of Video 3 (1 s apart) and Audio 1's.
            let tl = &p.timeline;
            let mut sel: Vec<String> = tl.video_tracks[2].clips.iter().map(|c| c.id.clone()).collect();
            sel.extend([tl.video_tracks[focus.track_idx].clips[focus.clip_idx].id.clone(), tl.audio_tracks[0].clips[0].id.clone()]);
            let host = Rc::new(RefCell::new(AppHost::new(&[])));
            let out = script::run(&src, &p, &sel, host.clone(), script::Limits::default());
            assert_eq!(out.error, None, "{}: {:?}", path.display(), out.output);
            let did = out.project.is_some() || !host.borrow().renders.is_empty() || std::fs::read_dir(&dir).unwrap().next().is_some();
            assert!(did, "{} did nothing", path.display());
            for f in std::fs::read_dir(&dir).unwrap() {
                std::fs::remove_file(f.unwrap().path()).unwrap();
            }
        }
        std::fs::remove_dir(&dir).unwrap();
    }
}
