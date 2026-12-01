//! 14.14: background media analysis in the app: the loudness analyser's tick (Preferences › Audio can turn it off),
//! Measure Loudness, and Detect Scenes: its dialog, the request, and what is done with the scene changes (markers,
//! splits, subclips or new events) as one undo step.
use eframe::egui;
use crate::edit;
use crate::engine::analysis::{Follow, SceneSource, ScenesDone};
use crate::project::{MediaItem, Scenes};
use crate::ui::dialogs;
use super::MeridianApp;

/// Video Detect Scenes can read: a file's picture, online.
fn has_scenes(m: &MediaItem) -> bool {
    crate::proxy::is_video(m) && !m.offline()
}

impl MeridianApp {
    /// Each frame: loudness results into the pool, new media queued, finished Detect Scenes requests applied.
    pub(super) fn tick_analysis(&mut self, ctx: &egui::Context) {
        // Not in the demo (the screenshot harness and the headless app): a shot is of the moment, not of a measurement
        // half done, and tests start no FFmpeg by themselves.
        let auto = self.prefs.analyze_loudness && !self.demo;
        let (_, done) = self.analyzer.tick(&crate::repaint(ctx), &mut self.project, auto);
        for d in done {
            self.apply_scenes(d);
        }
        if self.analyzer.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// Project Media › Measure Loudness: these media are measured again.
    pub(super) fn measure_loudness(&mut self, ids: Vec<String>) {
        let items: Vec<(String, std::path::PathBuf)> =
            self.project.media_pool.iter().filter(|m| ids.contains(&m.id)).map(|m| (m.id.clone(), m.path.clone())).collect();
        self.analyzer.retry(&items);
        for m in self.project.media_pool.iter_mut().filter(|m| ids.contains(&m.id)) {
            m.loudness.clear();
        }
        if !self.prefs.analyze_loudness {
            self.message = Some("Measure Loudness: turn on Preferences › Audio › \"Measure the loudness of imported media\" to measure it.".into());
        }
    }

    /// Detect Scenes for media `ids` (video ones; the others are skipped): the dialog first.
    pub(super) fn ask_scenes(&mut self, ids: Vec<String>, follow: Follow) {
        let media: Vec<&MediaItem> = self.project.media_pool.iter().filter(|m| ids.contains(&m.id) && has_scenes(m)).collect();
        if media.is_empty() {
            self.message = Some("Detect Scenes: only video media whose file is there can be analysed.".into());
            return;
        }
        let names: Vec<String> = media.iter().map(|m| m.name.clone()).collect();
        let ids = media.iter().map(|m| m.id.clone()).collect();
        self.scenes_dlg = Some(dialogs::DetectScenes::new(ids, &names, self.prefs.scene_threshold, follow));
    }

    /// Event › Detect Scenes and Split (VEGAS 23): the selected video events' media.
    pub(super) fn ask_scenes_split(&mut self) {
        let events: Vec<String> = self
            .sel
            .clips
            .iter()
            .filter(|id| self.project.timeline.video_tracks.iter().any(|t| t.clips.iter().any(|c| c.id == **id)))
            .cloned()
            .collect();
        let mut media: Vec<String> = Vec::new();
        for id in &events {
            if let Some(m) = self.project.clip(id).and_then(|c| edit::media_of(&self.project, c)) {
                if !media.contains(&m.id) {
                    media.push(m.id.clone());
                }
            }
        }
        if events.is_empty() {
            self.message = Some("Detect Scenes and Split: select the video events to split first.".into());
            return;
        }
        self.ask_scenes(media, Follow::Split(events));
    }

    /// The Detect Scenes dialog, while open; OK starts the analysis (or, when every file was analysed at this
    /// threshold already, uses what was found).
    pub(super) fn show_scenes_dialog(&mut self, ctx: &egui::Context) {
        let Some(ok) = self.scenes_dlg.as_mut().and_then(|d| d.show(ctx)) else { return };
        let Some(d) = self.scenes_dlg.take().filter(|_| ok) else { return };
        if self.prefs.scene_threshold != d.threshold {
            self.prefs.scene_threshold = d.threshold;
            self.save_prefs();
        }
        let pool = &self.project.media_pool;
        let media: Vec<&MediaItem> = d.media.iter().filter_map(|id| pool.iter().find(|m| m.id == *id)).collect();
        if media.iter().all(|m| m.scenes.as_ref().is_some_and(|s| s.threshold == d.threshold)) {
            let results =
                media.iter().map(|m| (m.id.clone(), m.path.clone(), Ok(m.scenes.as_ref().map_or(Vec::new(), |s| s.cuts.clone())))).collect();
            self.apply_scenes(ScenesDone { threshold: d.threshold, follow: d.follow, results, cancelled: false });
            return;
        }
        let sources = media
            .iter()
            .map(|m| SceneSource {
                id: m.id.clone(),
                name: m.name.clone(),
                path: m.path.clone(),
                span: crate::engine::analysis::span_of(m),
                length: m.duration,
            })
            .collect();
        self.analyzer.detect(&crate::repaint(ctx), sources, d.threshold, d.follow);
    }

    /// A finished Detect Scenes request: the scene changes are kept with their media and the command's follow-up is
    /// done, all as one undo step; a Cancel changes nothing.
    pub(super) fn apply_scenes(&mut self, d: ScenesDone) {
        if d.cancelled {
            self.message = Some("Detect Scenes was cancelled: nothing changed.".into());
            return;
        }
        let before = self.project.clone();
        let (mut found, mut ok, mut errors) = (0, Vec::new(), Vec::new());
        for (id, path, r) in d.results {
            let Some(m) = self.project.media_pool.iter_mut().find(|m| m.id == id && m.path == path) else { continue };
            match r {
                Ok(cuts) => {
                    found += cuts.len();
                    m.scenes = Some(Scenes { threshold: d.threshold, cuts });
                    ok.push(id);
                }
                Err(e) => errors.push(format!("{}: {e}", m.name)),
            }
        }
        let what = match &d.follow {
            Follow::Markers => format!("{found} scene change(s) found and added to the media as markers"),
            Follow::Split(events) => format!("{} split(s) made at the scene changes", edit::split_at_scenes(&mut self.project, events)),
            Follow::Subclips => {
                let n: usize = ok.iter().map(|id| edit::subclips_at_scenes(&mut self.project, id).len()).sum();
                format!("{n} subclip(s) made, one per scene")
            }
            Follow::AddToTimeline(at) => {
                let mut at = at.unwrap_or_else(|| self.project.timeline.duration());
                let mut events = 0;
                for id in &ok {
                    let Some(i) = self.project.media_pool.iter().position(|m| m.id == *id) else { continue };
                    let len = self.project.media_pool[i].duration;
                    let ids = edit::drop_media(&mut self.project, &[i], None, Some((true, 0)), at, self.prefs.still_len, self.prefs.auto_crossfade);
                    if !ids.is_empty() {
                        events += 1 + edit::split_at_scenes(&mut self.project, &ids);
                        at += len;
                    }
                }
                format!("{events} event(s) added, one per scene")
            }
        };
        if ok.is_empty() {
            self.project = before;
        } else {
            self.history.push(before);
            self.project.mark_modified();
        }
        self.message =
            Some(if errors.is_empty() { format!("Detect Scenes: {what}.") } else { format!("Detect Scenes: {what}. {}", errors.join("; ")) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Clip, MediaType};
    use crate::ui::keymap::Command;

    /// A headless app with a 6 s video media item and one event of it at 10 s, selected.
    fn app() -> (MeridianApp, egui::Context) {
        let (mut app, ctx) = MeridianApp::headless();
        (app.welcome, app.splash) = (None, None);
        app.project.media_pool.push(MediaItem {
            id: "m".into(),
            name: "cuts.mp4".into(),
            path: r"D:\cuts.mp4".into(),
            media_type: MediaType::Video,
            duration: 6.0,
            width: Some(320),
            height: Some(240),
            frame_rate: Some(25.0),
            ..Default::default()
        });
        let mut c = Clip::new("cuts", 10.0, 6.0);
        (c.id, c.media_id) = ("e".into(), Some("m".into()));
        app.project.timeline.video_tracks[0].clips.push(c);
        app.sel.clips = vec!["e".into()];
        (app, ctx)
    }

    fn done(follow: Follow, r: Result<Vec<f64>, String>) -> ScenesDone {
        ScenesDone { threshold: 12.0, follow, results: vec![("m".into(), r"D:\cuts.mp4".into(), r)], cancelled: false }
    }

    /// 14.14: Detect Scenes and Split asks first; the result splits the event and keeps the scene changes on the media,
    /// as one undo step (an undo puts both back); a cancelled run changes nothing.
    #[test]
    fn detect_scenes_and_split_is_one_undo_step() {
        let (mut app, ctx) = app();
        app.exec(&ctx, Command::DetectScenesSplit);
        let d = app.scenes_dlg.as_ref().expect("the dialog");
        assert_eq!((d.media.clone(), d.follow.clone()), (vec!["m".to_string()], Follow::Split(vec!["e".into()])));
        app.scenes_dlg = None;
        app.apply_scenes(ScenesDone { cancelled: true, ..done(Follow::Split(vec!["e".into()]), Err("cancelled".into())) });
        assert!(!app.history.can_undo() && app.project.media_pool[0].scenes.is_none());
        app.apply_scenes(done(Follow::Split(vec!["e".into()]), Ok(vec![2.0, 3.6])));
        let starts: Vec<f64> = app.project.timeline.video_tracks[0].clips.iter().map(|c| c.position).collect();
        assert_eq!(starts, [10.0, 12.0, 13.6]);
        assert_eq!(app.project.media_pool[0].scenes, Some(Scenes { threshold: 12.0, cuts: vec![2.0, 3.6] }));
        assert_eq!(app.history.lens(), (1, 0));
        assert!(app.message.as_deref().is_some_and(|m| m.contains("2 split(s)")), "{:?}", app.message);
        app.history.undo(&mut app.project);
        assert!(app.project.timeline.video_tracks[0].clips.len() == 1 && app.project.media_pool[0].scenes.is_none());
        // A file that could not be read: nothing changes and the message says why.
        app.apply_scenes(done(Follow::Markers, Err("the video could not be read".into())));
        assert!(!app.history.can_redo() || app.history.lens().0 == 0);
        assert!(app.message.as_deref().is_some_and(|m| m.contains("could not be read")));
    }

    /// Create Subclips and Add to Timeline (from Cursor) use the same scene changes; audio media cannot be analysed.
    #[test]
    fn subclips_and_add_to_timeline() {
        let (mut app, _ctx) = app();
        app.apply_scenes(done(Follow::Subclips, Ok(vec![2.0])));
        assert_eq!(app.project.media_pool.iter().filter(|m| m.subclip.is_some()).count(), 2);
        app.project.timeline.cursor_position = 30.0;
        app.apply_scenes(done(Follow::AddToTimeline(Some(30.0)), Ok(vec![2.0])));
        let v: Vec<f64> = app.project.timeline.video_tracks.iter().flat_map(|t| &t.clips).map(|c| c.position).filter(|p| *p >= 30.0).collect();
        assert_eq!(v, [30.0, 32.0]);
        assert_eq!(app.history.lens(), (2, 0));
        app.project.media_pool.push(MediaItem { id: "a".into(), media_type: MediaType::Audio, sample_rate: Some(48_000), ..Default::default() });
        app.ask_scenes(vec!["a".into()], Follow::Markers);
        assert!(app.scenes_dlg.is_none() && app.message.as_deref().is_some_and(|m| m.contains("only video")));
    }
}
