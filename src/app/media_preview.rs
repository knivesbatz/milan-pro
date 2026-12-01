//! R57: the VEGAS media long tail in the app. Previews on the preview bus (Project Media's and the Explorer's Start
//! Preview, Stop Preview and Auto Preview, the Trimmer's playback): the sound plays through `audio::Player::preview`
//! at the preview fader, the picture in the Video Preview; Open Parent Media in Trimmer; File › Import › Broadcast
//! Wave Format; Refresh; Tempo and Beat Detection.
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;
use eframe::egui;
use crate::audio::PreviewReq;
use crate::edit;
use crate::project::{MediaItem, MediaType};
use super::MeridianApp;

/// A Project Media or Explorer preview while it plays.
pub(super) struct Previewing {
    /// The media: a pool item, or the Explorer's file once probed (None while its probe runs, or if it fails).
    item: Option<MediaItem>,
    probe: Option<Receiver<Option<MediaItem>>>,
    /// Media seconds it started at, when, and whether the preview bus plays its sound (else the wall clock runs).
    from: f64,
    started: Instant,
    sound: bool,
    /// Where it is (media seconds).
    pub(super) at: f64,
}

/// The Trimmer's playback on the preview bus: its media and loop range, and whether its sound plays there.
#[derive(Clone)]
pub(super) struct TrimSound {
    id: String,
    lp: Option<(f64, f64)>,
    sound: bool,
}

/// What the preview bus plays of `m` from `from` (media seconds; a loop range too): its first audio stream, a
/// subclip's span of its file. None for media without sound the analysis can read (generated, nested, offline).
pub(super) fn preview_req(m: &MediaItem, from: f64, lp: Option<(f64, f64)>) -> Option<PreviewReq> {
    crate::engine::analysis::wants_loudness(m).then(|| PreviewReq {
        path: m.path.clone(),
        stream: 0,
        from: m.file_time(from.clamp(0.0, m.duration.max(0.0))),
        end: m.subclip.as_ref().map(|_| m.file_time(m.duration)),
        lp: lp.map(|(a, b)| (m.file_time(a), m.file_time(b))),
    })
}

/// A picture the Video Preview can show.
fn has_picture(m: &MediaItem) -> bool {
    matches!(m.media_type, MediaType::Video | MediaType::Image) && !m.offline()
}

impl MeridianApp {
    /// Start Preview (or an Auto Preview click) in Project Media: pool item `i` from its start.
    pub(super) fn preview_media(&mut self, i: usize) {
        let Some(m) = self.project.media_pool.get(i).cloned() else { return };
        let path = m.path.clone();
        self.start_preview(Some(m), path, None);
    }

    /// The Explorer's Start Preview (or an Auto Preview click): `path`, as Project Media has it, else probed on a thread
    /// while its sound starts.
    pub(super) fn preview_file(&mut self, path: PathBuf) {
        if let Some(m) = self.project.media_pool.iter().find(|m| m.path == path && m.subclip.is_none() && !m.offline()).cloned() {
            return self.start_preview(Some(m), path, None);
        }
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        let spawned = std::thread::Builder::new().name("milan-preview-probe".into()).spawn(move || {
            let _ = tx.send(crate::media::probe_media(&p).ok());
        });
        self.start_preview(None, path, spawned.ok().map(|_| rx));
    }

    fn start_preview(&mut self, item: Option<MediaItem>, path: PathBuf, probe: Option<Receiver<Option<MediaItem>>>) {
        self.stop_media_preview();
        // One preview bus: the Trimmer stops.
        self.trimmer.stop();
        self.trim_sound = None;
        let req = match &item {
            Some(m) => preview_req(m, 0.0, None),
            // Not probed yet: the file from its start (FFmpeg finds its sound, or plays nothing).
            None => Some(PreviewReq { path: path.clone(), stream: 0, from: 0.0, end: None, lp: None }),
        };
        let sound = req.is_some_and(|r| self.audio.preview(r));
        self.previewing = Some(Previewing { item, probe, from: 0.0, started: Instant::now(), sound, at: 0.0 });
    }

    /// Stop Preview (and any preview another one replaces).
    pub(super) fn stop_media_preview(&mut self) {
        if self.previewing.take().is_some() {
            self.audio.stop_preview();
        }
        self.media_pv.show(None, 1.0, 1, Default::default());
    }

    /// Each frame: where the preview is (what the preview bus has played, else the wall clock), its picture decoded for
    /// the Video Preview, and its end. A preview with neither sound nor picture (an unreadable file) ends at once, and the
    /// timeline's playback ends it.
    pub(super) fn tick_media_preview(&mut self, ctx: &egui::Context) {
        // The timeline playing takes the Video Preview back: the preview stops.
        if self.playing && self.previewing.is_some() {
            self.stop_media_preview();
        }
        let Some(p) = &mut self.previewing else { return };
        if let Some(rx) = &p.probe {
            match rx.try_recv() {
                Ok(m) => (p.item, p.probe) = (m, None),
                Err(mpsc::TryRecvError::Disconnected) => p.probe = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let offset = p.item.as_ref().map_or(0.0, |m| m.file_time(0.0));
        p.at = match self.audio.preview_position().filter(|_| p.sound) {
            Some(t) => t - offset,
            None => p.from + p.started.elapsed().as_secs_f64(),
        };
        let picture = p.item.as_ref().filter(|m| has_picture(m)).cloned();
        let ended = match (&p.item, p.probe.is_some()) {
            // The sound decides while it plays; a still shows until stopped; a silent video runs its length.
            _ if p.sound => !self.audio.previewing(),
            (Some(m), _) if m.media_type == MediaType::Image => false,
            (Some(m), _) if picture.is_some() => p.at >= m.duration,
            (_, probing) => !probing,
        };
        if ended {
            self.stop_media_preview();
            return;
        }
        if let Some(m) = picture {
            let t = if m.media_type == MediaType::Image { 0.0 } else { p.at.min((m.duration - 0.001).max(0.0)) };
            let fps = m.frame_rate.filter(|f| *f > 0.0).unwrap_or(self.project.settings.frame_rate);
            self.media_pv.display_w = 960;
            self.media_pv.show(Some((&m, t)), fps, m.width.unwrap_or(1920), self.project.settings.color_management);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(15));
    }

    /// What the Video Preview shows instead of the timeline: a Project Media or Explorer preview's picture, or the
    /// Trimmer's while it plays with Show Video in Preview.
    pub(super) fn media_shown(&self) -> Option<crate::ui::MediaShown> {
        if let Some(p) = &self.previewing {
            let m = p.item.as_ref().filter(|m| has_picture(m))?;
            let tex = self.media_pv.texture.as_ref()?;
            let aspect = m.width.zip(m.height).map_or(16.0 / 9.0, |(w, h)| w as f32 / h.max(1) as f32);
            let fps = m.frame_rate.filter(|f| *f > 0.0).unwrap_or(self.project.settings.frame_rate);
            let label = format!("Preview: {}  {}", m.name, crate::project::format_timecode(p.at.max(0.0), fps));
            return Some(crate::ui::MediaShown { tex: tex.id(), aspect, label });
        }
        let (tex, aspect) = self.trimmer.shown()?;
        Some(crate::ui::MediaShown { tex, aspect, label: "Trimmer".into() })
    }

    /// Each frame, before the Trimmer draws: its playback's sound on the preview bus. Play starts it (a Project Media
    /// preview stops), Pause or Stop stops it, a seek or a Loop Playback change while playing starts it again there; what
    /// the bus has played moves the Trimmer's cursor, and the end of the sound ends its playback. Media without sound
    /// (or no device) plays on the Trimmer's own clock.
    pub(super) fn tick_trimmer_audio(&mut self) {
        let want = self.trimmer.playback(&self.project).map(|(i, at, lp)| (self.project.media_pool[i].clone(), at, lp));
        let Some((m, at, lp)) = want else {
            if self.trim_sound.take().is_some_and(|s| s.sound) {
                self.audio.stop_preview();
            }
            return;
        };
        if let Some(s) = self.trim_sound.as_ref().filter(|s| s.id == m.id && s.lp == lp) {
            if !s.sound {
                return;
            }
            let heard = self.audio.preview_position().map(|t| t - m.file_time(0.0));
            if heard.is_some_and(|h| (h - at).abs() < 0.25) {
                if self.audio.previewing() {
                    self.trimmer.heard = heard;
                } else {
                    // The sound ended (a loop never does).
                    self.trimmer.stop();
                    self.trim_sound = None;
                    self.audio.stop_preview();
                }
                return;
            }
        }
        if self.previewing.is_some() {
            self.stop_media_preview();
        }
        let sound = preview_req(&m, at, lp).is_some_and(|r| self.audio.preview(r));
        if !sound {
            self.audio.stop_preview();
        }
        self.trim_sound = Some(TrimSound { id: m.id.clone(), lp, sound });
    }

    /// The event menus' Open Parent Media in Trimmer (`id`: the media of the focus event), or Project Media's: the
    /// subclip's whole file, imported first when Project Media no longer has it.
    pub(super) fn open_parent(&mut self, ctx: &egui::Context, id: &str) {
        let Some((whole, path)) = edit::parent_media(&self.project, id) else {
            self.message = Some("Open Parent Media in Trimmer: the media is not a subclip.".into());
            return;
        };
        if whole.is_none() {
            self.import_new(ctx, vec![path.clone()]);
        }
        self.trimmer.open_item(path, whole);
        self.dock.open(crate::ui::dock::Panel::Trimmer);
    }

    /// File › Import › Broadcast Wave Format...: the picked WAV files are imported and laid out at their time references.
    pub(super) fn import_broadcast_wave(&mut self, ctx: &egui::Context) {
        let Some(paths) = rfd::FileDialog::new().add_filter("Broadcast Wave", &["wav", "bwf"]).pick_files() else { return };
        self.file_drop.broadcast_wave(ctx, paths, &self.project.media_pool);
    }

    /// Project Media › Refresh: media `ids` (their files) are read again on threads; `tick_audio_editor` puts what is
    /// read into the project.
    pub(super) fn refresh_media(&mut self, ctx: &egui::Context, ids: &[String]) {
        let paths: Vec<PathBuf> = self
            .project
            .media_pool
            .iter()
            .filter(|m| ids.contains(&m.id) && m.generator.is_none() && !m.nested && !m.path.as_os_str().is_empty())
            .map(|m| m.path.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        for p in paths {
            self.audio_edits.reread(ctx, p);
        }
    }

    /// Project Media › Tempo Detection (`markers` false) and the event menu's Beat Detection (true) of media `ids`.
    pub(super) fn detect_tempo(&mut self, ctx: &egui::Context, ids: &[String], markers: bool) {
        let items: Vec<MediaItem> = self.project.media_pool.iter().filter(|m| ids.contains(&m.id)).cloned().collect();
        let n = items.iter().filter(|m| self.analyzer.detect_tempo(&crate::repaint(ctx), m, markers)).count();
        if n == 0 {
            self.message = Some("Tempo Detection: only media with sound whose file is there can be analysed.".into());
        }
    }

    /// Each frame: finished Tempo / Beat Detections go into the media, each one undo step.
    pub(super) fn apply_tempos(&mut self) {
        for d in self.analyzer.take_tempos() {
            match d.r {
                Ok((bpm, beats)) => {
                    let name = self.project.media_pool.iter().find(|m| m.id == d.id).map(|m| m.name.clone()).unwrap_or_default();
                    let n = beats.len();
                    self.edit(|p| edit::set_tempo(p, &d.id, bpm, beats, d.markers));
                    self.message = Some(format!("{name}: {bpm:.2} bpm{}", if d.markers { format!(", {n} beats marked") } else { String::new() }));
                }
                Err(e) if e == "cancelled" => {}
                Err(e) => self.message = Some(format!("Tempo Detection: {}: {e}", d.path.display())),
            }
        }
    }
}
