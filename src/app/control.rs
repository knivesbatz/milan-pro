//! R59: External Control in the app. Options › External Control turns on the control surface of Preferences ›
//! External Control & Automation (a Mackie Control, `engine::mcu`): each frame what it sent becomes commands (the
//! transport through the keymap's commands) and edits (a fader or V-Pot move is one undo step until the fader is let go
//! or the control rests; Mute and Solo one each), and what the timeline shows goes back to it. The ports open only
//! with devices on (never headless, in tests or in the screenshot harness): without them the switch still turns on and
//! off, and the status bar says why no surface is connected.
use std::time::{Duration, Instant};
use eframe::egui;
use crate::engine::mcu::{self, Action, Link, Mcu, StripView, SurfaceView};
use crate::project::Project;
use crate::ui::keymap::Command;
use super::MeridianApp;

/// A pause this long ends a fader's or V-Pot's move on a surface without touch sensors.
const REST: Duration = Duration::from_millis(700);

/// The surface's ports while open, and its state.
#[derive(Default)]
pub(super) struct Surface {
    link: Option<Link>,
    /// The (input, output) ports `link` is for: a change of preferences opens them again; a failed open is not tried
    /// again until they change.
    key: Option<(String, String)>,
    mcu: Mcu,
    /// The control moved last (a track id, or "master"; pan or not) and when: another control, a fader let go or a
    /// rest starts a new undo step.
    gesture: Option<(String, bool, Instant)>,
}

/// A pan as the scribble strip shows it in six characters.
fn pan_cell(pan: f32) -> String {
    let p = (pan * 100.0).round();
    if p == 0.0 {
        "  C".into()
    } else if p < 0.0 {
        format!("L{:.0}", -p)
    } else {
        format!("R{p:.0}")
    }
}

fn track_mut<'a>(p: &'a mut Project, id: &str) -> Option<&'a mut crate::project::Track> {
    let tl = &mut p.timeline;
    tl.video_tracks.iter_mut().chain(tl.audio_tracks.iter_mut()).find(|t| t.id == id)
}

impl MeridianApp {
    /// Options › External Control: on and off (a preference); on without a device or ports, or without devices in this
    /// run, the status bar says why nothing is connected.
    pub(super) fn toggle_external_control(&mut self) {
        let c = &mut self.prefs.control;
        c.enabled = !c.enabled;
        if c.enabled {
            match c.ports() {
                Err(why) => self.message = Some(format!("External Control: {why}.")),
                Ok(_) if !self.devices => {
                    self.message = Some("External Control is on; MIDI devices are off in this run, so no surface is connected.".into())
                }
                Ok(_) => {}
            }
        }
        self.save_prefs();
    }

    /// The tracks on the surface's strips, in track list order (video tracks, then audio): (id, video).
    fn strip_tracks(&self) -> Vec<(String, bool)> {
        let tl = &self.project.timeline;
        tl.video_tracks.iter().map(|t| (t.id.clone(), true)).chain(tl.audio_tracks.iter().map(|t| (t.id.clone(), false))).collect()
    }

    /// What the surface shows: each track's name, fader (a video track's level, an audio track's volume on the
    /// mixer's fader law), pan, Mute, Solo and selection; the master; the transport and the cursor.
    pub(super) fn surface_view(&self) -> SurfaceView {
        let tl = &self.project.timeline;
        let strip = |t: &crate::project::Track, video: bool| StripView {
            name: t.name.clone(),
            value: if video { format!("Lv{:.0}", t.volume.clamp(0.0, 1.0) * 100.0) } else { pan_cell(t.pan) },
            fader: if video { t.volume.clamp(0.0, 1.0) } else { crate::ui::fader_pos(t.volume) },
            pan: (!video).then_some(t.pan),
            mute: t.muted,
            solo: t.solo,
            select: self.sel.tracks.contains(&t.id),
        };
        SurfaceView {
            tracks: tl.video_tracks.iter().map(|t| strip(t, true)).chain(tl.audio_tracks.iter().map(|t| strip(t, false))).collect(),
            master: crate::ui::fader_pos(tl.master.gain[0]),
            playing: self.playing,
            recording: self.rec_start.is_some(),
            looping: self.looping,
            time: tl.cursor_position + self.project.settings.ruler.offset,
            fps: self.project.settings.frame_rate,
        }
    }

    /// Each frame: the ports opened or closed as the preferences say (devices only), what the surface sent acted on,
    /// and what changed sent back.
    pub(super) fn tick_control(&mut self, ctx: &egui::Context) {
        let want = if self.prefs.control.enabled && self.devices { self.prefs.control.ports().ok() } else { None };
        if want != self.surface.key {
            self.surface.link = None;
            self.surface.key = want.clone();
            if let Some((i, o)) = want {
                match Link::open(&i, &o, crate::repaint(ctx)) {
                    Ok(l) => {
                        self.surface.link = Some(l);
                        self.surface.mcu.reset();
                    }
                    Err(e) => self.message = Some(format!("External Control: {e}")),
                }
            }
        }
        let Some(link) = &self.surface.link else { return };
        let msgs = link.take();
        self.control_input(ctx, &msgs);
        let out = self.surface.mcu.feedback(&self.surface_view());
        if let Some(l) = &mut self.surface.link {
            l.send(&out);
        }
    }

    /// The surface's messages, acted on (the tests feed them without a port).
    pub(super) fn control_input(&mut self, ctx: &egui::Context, msgs: &[Vec<u8>]) {
        let tracks = self.strip_tracks();
        for m in msgs.iter().filter_map(|m| mcu::decode(m)) {
            if let Some(a) = self.surface.mcu.input(m, tracks.len()) {
                self.control_action(ctx, a, &tracks);
            }
        }
        if self.surface.gesture.as_ref().is_some_and(|g| g.2.elapsed() > REST) {
            self.surface.gesture = None;
        }
    }

    fn control_action(&mut self, ctx: &egui::Context, a: Action, tracks: &[(String, bool)]) {
        let id = |k: usize| tracks.get(k).cloned();
        match a {
            Action::Play if !self.playing => self.exec(ctx, Command::PlayPause),
            Action::Play => {}
            Action::Stop => self.exec(ctx, Command::Stop),
            Action::Record => self.exec(ctx, Command::Record),
            Action::Rewind => self.exec(ctx, Command::ShuttleReverse),
            Action::FastForward => self.exec(ctx, Command::ShuttleForward),
            Action::Loop => self.exec(ctx, Command::Loop),
            Action::Jog { clicks, seconds } => {
                let fps = self.project.settings.frame_rate.max(1.0);
                let tl = &mut self.project.timeline;
                let t = if seconds {
                    tl.cursor_position + clicks as f64
                } else {
                    // A frame a click, from the frame the cursor is in.
                    ((tl.cursor_position * fps + 1e-6).floor() + clicks as f64) / fps
                };
                tl.cursor_position = t.max(0.0);
            }
            Action::Fader { track, pos } => {
                if let Some((id, video)) = id(track) {
                    let v = if video { pos } else { crate::ui::fader_gain(pos) };
                    self.control_edit(&id, false, |p| track_mut(p, &id).map(|t| t.volume = v).is_some());
                }
            }
            Action::Master(pos) => {
                let v = crate::ui::fader_gain(pos);
                self.control_edit("master", false, |p| {
                    let g = &mut p.timeline.master.gain;
                    let d = v - g[0];
                    g.iter_mut().for_each(|x| *x = (*x + d).clamp(0.0, crate::ui::fader_gain(1.0)));
                    true
                });
            }
            Action::Pan { track, delta } => {
                if let Some((id, false)) = id(track) {
                    self.control_edit(&id, true, |p| track_mut(p, &id).map(|t| t.pan = (t.pan + delta).clamp(-1.0, 1.0)).is_some());
                }
            }
            Action::PanCenter(track) => {
                if let Some((id, false)) = id(track) {
                    self.surface.gesture = None;
                    if self.edit(|p| track_mut(p, &id).filter(|t| t.pan != 0.0).map(|t| t.pan = 0.0).is_some()) {
                        self.project.mark_modified();
                    }
                }
            }
            Action::Mute(track) | Action::Solo(track) => {
                if let Some((id, _)) = id(track) {
                    let mute = matches!(a, Action::Mute(_));
                    let done = self.edit(|p| {
                        track_mut(p, &id)
                            .map(|t| {
                                let b = if mute { &mut t.muted } else { &mut t.solo };
                                *b = !*b;
                            })
                            .is_some()
                    });
                    if done {
                        self.project.mark_modified();
                    }
                }
            }
            Action::Select(track) => {
                if let Some((id, _)) = id(track) {
                    self.sel.tracks = std::iter::once(id).collect();
                }
            }
            Action::Release => self.surface.gesture = None,
        }
    }

    /// A fader or V-Pot move of `key` (a track id, "master"): the first move of a gesture is a new undo step, the rest
    /// join it (not while a timeline drag holds its own).
    fn control_edit(&mut self, key: &str, pan: bool, f: impl FnOnce(&mut Project) -> bool) {
        if self.dragging() {
            return;
        }
        let same = self.surface.gesture.as_ref().is_some_and(|g| g.0 == key && g.1 == pan);
        let before = (!same).then(|| self.project.clone());
        if f(&mut self.project) {
            if let Some(b) = before {
                self.history.push(b);
            }
            self.project.mark_modified();
            self.surface.gesture = Some((key.to_string(), pan, Instant::now()));
        }
    }

    /// Tests: no surface port is open.
    #[cfg(test)]
    pub(super) fn control_closed(&self) -> bool {
        self.surface.link.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pan_cells_fit_a_strip() {
        assert_eq!((pan_cell(0.0), pan_cell(-0.5), pan_cell(1.0), pan_cell(0.004)), ("  C".into(), "L50".into(), "R100".into(), "  C".into()));
    }
}
