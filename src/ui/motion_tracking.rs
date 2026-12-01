//! R59: Tools › Video › Motion Tracking (Alt+M; VEGAS 19+'s Motion Tracking window) for the selected video event.
//! Drag a box in the Video Preview over what to follow (the region: a rectangle, or the ellipse inside the box), then
//! Track Forward or Backward from the cursor, or one frame either way. The tracker (`engine::track`) runs on a worker
//! thread with its progress and Cancel; the region and the path it follows show over the picture while this window
//! is open, growing as it tracks. A run (also one cancelled part way) goes into the event as one undo step; Apply
//! writes the track as ordinary keyframes onto a mask on the event, another track's Track Motion or another event's
//! Pan/Crop (`edit::apply_motion_track`), one undo step, so render and preview play it alike.
use eframe::egui::*;
use crate::edit::{self, TrackTarget};
use crate::engine::render::Status;
use crate::engine::track::{self, EventFrames, Run, TrackJob};
use crate::history::History;
use crate::project::{Project, TrackPoint, TrackShape};
use super::{dialogs, theme, widgets};

pub const ID: &str = "motion_tracking";
const SIZE: Vec2 = vec2(500.0, 152.0);

/// What a button asks for: a run (direction, frames) or an edit.
enum Ask {
    Track(i64, i64),
    Cancel,
    Clear,
    Apply,
    Options(TrackShape, bool),
}

pub struct MotionTrackWin {
    /// The event's id.
    pub clip: String,
    /// The shape and mode a new region gets (the event's track's once it has one).
    shape: TrackShape,
    similarity: bool,
    /// The Apply target chosen (an index into `edit::motion_targets`).
    target: usize,
    /// A run on its worker, with the first frame of the event it counts from and the frame rate.
    job: Option<(TrackJob, i64, f64)>,
    /// Where a drag in the Video Preview started (frame pixels).
    drag: Option<[f64; 2]>,
}

impl MotionTrackWin {
    /// For video event `id`; None when it is gone or an audio event.
    pub fn open(project: &Project, id: &str) -> Option<Self> {
        let c = project.find_clip(id).filter(|r| r.is_video).and_then(|_| project.clip(id))?;
        let (shape, similarity) = c.motion_track.as_ref().map_or((TrackShape::Rectangle, false), |m| (m.shape, m.similarity));
        Some(Self { clip: id.to_string(), shape, similarity, target: 0, job: None, drag: None })
    }

    /// A run is going.
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.0.job.status() == Status::Running)
    }

    /// The keys a running run has made so far (event time).
    fn live(&self, project: &Project) -> Vec<(f64, TrackPoint)> {
        let (Some((j, n0, fps)), Some(c)) = (&self.job, project.clip(&self.clip)) else { return Vec::new() };
        j.keys().into_iter().map(|(k, tp)| (edit::frame_local(c, n0 + k, *fps), tp)).collect()
    }

    /// Start a run from the cursor (the track buttons): `dir` 1 forward, -1 backward, over `frames` frames at most.
    /// Why it cannot start, if it cannot.
    pub fn track(&mut self, ctx: &Context, project: &Project, dir: i64, frames: i64) -> Option<String> {
        let c = project.clip(&self.clip)?;
        let Some(mt) = c.motion_track.clone() else {
            return Some("Motion Tracking: drag a box in the Video Preview over what to follow first.".into());
        };
        let fps = project.settings.frame_rate;
        let (n0, count) = edit::event_frames(c, fps);
        let n = crate::engine::plan::frame_at(project.timeline.cursor_position, crate::project::exact_fps(fps));
        let k = n - n0;
        if !(0..count).contains(&k) {
            return Some("Motion Tracking: put the cursor on the event first.".into());
        }
        let src = match EventFrames::open(project, &self.clip) {
            Ok(s) => s,
            Err(e) => return Some(format!("Motion Tracking: {e}")),
        };
        let from = mt.point_at(edit::frame_local(c, n, fps));
        let run = Run { start: k, dir, frames, track: mt, from };
        self.job = Some((track::start(run, Box::new(src), crate::repaint(ctx)), n0, fps));
        None
    }

    /// A finished run into the event (one undo step), the cursor on its last frame; what to tell the user.
    fn finish(&mut self, project: &mut Project, history: &mut History) -> Option<String> {
        let (j, n0, fps) = self.job.take()?;
        let c = project.clip(&self.clip)?.clone();
        let keys: Vec<(f64, TrackPoint)> = j.keys().into_iter().map(|(k, tp)| (edit::frame_local(&c, n0 + k, fps), tp)).collect();
        let before = project.clone();
        if keys.len() > 1 && edit::merge_motion_keys(project, &self.clip, &keys) {
            history.push(before);
            if let Some(last) = keys.last() {
                project.timeline.cursor_position = c.position + last.0;
            }
        }
        let n = keys.len().saturating_sub(1);
        Some(match j.job.status() {
            Status::Failed(e) => format!("Motion Tracking: {e}"),
            Status::Cancelled => format!("Motion Tracking cancelled: the {n} frames tracked are kept."),
            _ => match j.stopped() {
                Some(why) => format!("Motion Tracking stopped after {n} frames: {why}"),
                None => format!("Motion Tracking: {n} frames tracked."),
            },
        })
    }

    /// Draw the window, run its buttons and poll its run. `selected`: the focus video event (the window follows it
    /// while nothing runs). False once it is closed (× or the event is gone), with a message for the status bar.
    pub fn show(&mut self, ctx: &Context, project: &mut Project, history: &mut History, selected: Option<String>) -> (bool, Option<String>) {
        if let Some(id) = selected.filter(|id| *id != self.clip && !self.busy()) {
            if let Some(w) = Self::open(project, &id) {
                *self = w;
            }
        }
        let Some(c) = project.clip(&self.clip).filter(|_| project.find_clip(&self.clip).is_some_and(|r| r.is_video)).cloned() else {
            return (false, None);
        };
        let mut msg = None;
        if self.job.is_some() && !self.busy() {
            msg = self.finish(project, history);
        }
        let targets = edit::motion_targets(project, &self.clip);
        self.target = self.target.min(targets.len().saturating_sub(1));
        let mt = c.motion_track.as_ref();
        let (shape, similarity) = mt.map_or((self.shape, self.similarity), |m| (m.shape, m.similarity));
        let keys = mt.map_or(0, |m| m.keys.keys.len());
        let busy = self.busy();
        let t = theme::get();
        let mut ask = None;
        let title = format!("Motion Tracking: {}", c.name);
        let (_, close) = dialogs::tool_window(ctx, ID, &title, SIZE, |ui| {
            Frame::NONE.inner_margin(8).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Region:");
                        for (s, label) in [(TrackShape::Rectangle, "Rectangle"), (TrackShape::Ellipse, "Ellipse")] {
                            if widgets::radio(ui, shape == s, label).clicked() {
                                ask = Some(Ask::Options(s, similarity));
                            }
                        }
                        ui.add_space(12.0);
                        ui.label("Track:");
                        for (sim, label) in [(false, "Position"), (true, "Position, scale and rotation")] {
                            if widgets::radio(ui, similarity == sim, label).clicked() {
                                ask = Some(Ask::Options(shape, sim));
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let can = mt.is_some();
                        for (label, tip, a) in [
                            ("◀◀ Track Backward", "Track from the cursor back to the event's start", Ask::Track(-1, i64::MAX)),
                            ("◀ Frame", "Track one frame back", Ask::Track(-1, 1)),
                            ("Frame ▶", "Track one frame on", Ask::Track(1, 1)),
                            ("Track Forward ▶▶", "Track from the cursor on to the event's end", Ask::Track(1, i64::MAX)),
                        ] {
                            if widgets::push_button_enabled(ui, can, label).on_hover_text(tip).clicked() {
                                ask = Some(a);
                            }
                        }
                        if widgets::push_button_enabled(ui, keys > 0, "Clear Track").on_hover_text("Remove the track; the region stays").clicked() {
                            ask = Some(Ask::Clear);
                        }
                    });
                });
                ui.horizontal(|ui| match &self.job {
                    Some((j, _, _)) if busy => {
                        widgets::progress(ui, j.job.fraction(), Some(format!("Tracking: {} frames", j.keys().len().saturating_sub(1))), Some(360.0));
                        if widgets::push_button(ui, "Cancel").clicked() {
                            ask = Some(Ask::Cancel);
                        }
                    }
                    _ => {
                        let text = match (mt, keys) {
                            (None, _) => "Drag a box in the Video Preview over what to follow.".to_string(),
                            (Some(_), 0) => "Put the cursor on a frame of the event and track forward or backward.".to_string(),
                            (Some(m), n) => {
                                let (a, b) = m.span().unwrap_or_default();
                                format!("Tracked: {n} frames, {:.2} s to {:.2} s of the event.", a, b)
                            }
                        };
                        ui.label(RichText::new(text).color(t.text_dim));
                    }
                });
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Apply to:");
                        let label = targets.get(self.target).map_or(String::new(), |x| x.1.clone());
                        widgets::combo(ui, "mt_target", 300.0, label, |ui| {
                            for (i, (_, l)) in targets.iter().enumerate() {
                                ui.selectable_value(&mut self.target, i, l);
                            }
                        });
                        let can = keys > 0 && !targets.is_empty();
                        if widgets::push_button_enabled(ui, can, "Apply").on_hover_text("Write the track as keyframes onto the target").clicked() {
                            ask = Some(Ask::Apply);
                        }
                    });
                });
            });
        });
        let id = self.clip.clone();
        match ask {
            Some(Ask::Track(dir, frames)) => msg = self.track(ctx, project, dir, frames).or(msg),
            Some(Ask::Cancel) => {
                if let Some((j, _, _)) = &self.job {
                    j.job.cancel();
                }
            }
            Some(Ask::Clear) => {
                let before = project.clone();
                if edit::clear_motion_keys(project, &id) {
                    history.push(before);
                }
            }
            Some(Ask::Options(s, sim)) => {
                (self.shape, self.similarity) = (s, sim);
                let before = project.clone();
                if edit::set_motion_options(project, &id, s, sim) {
                    history.push(before);
                }
            }
            Some(Ask::Apply) => {
                if let Some((target, label)) = targets.get(self.target) {
                    msg = Some(self.apply(project, history, target, label));
                }
            }
            None => {}
        }
        (!close, msg)
    }

    /// Apply the track onto `target` at the cursor (one undo step); what to tell the user.
    pub fn apply(&self, project: &mut Project, history: &mut History, target: &TrackTarget, label: &str) -> String {
        let before = project.clone();
        let at = project.timeline.cursor_position;
        if edit::apply_motion_track(project, &self.clip, target, at) {
            history.push(before);
            format!("Motion Tracking: applied to {label}.")
        } else {
            "Motion Tracking: nothing was applied (the target is locked, or does not play while the event does).".into()
        }
    }

    /// Over the Video Preview's picture (`frame`, on screen; the project frame unrotated): the region at the cursor
    /// and the path the track follows; a drag there draws a new region (one undo step).
    pub fn preview(&mut self, ui: &Ui, project: &mut Project, history: &mut History, frame: Rect) {
        let Some(c) = project.clip(&self.clip).cloned() else { return };
        let t = project.timeline.cursor_position;
        if !(c.position..c.position + c.duration).contains(&t) {
            return;
        }
        let Some(place) = edit::event_to_frame(project, &self.clip, t) else { return };
        let (fw, fh) = edit::frame_size(project);
        let size = edit::source_size(project, &c);
        let screen = |p: [f64; 2]| frame.min + vec2((p[0] / fw) as f32 * frame.width(), (p[1] / fh) as f32 * frame.height());
        let p = ui.painter().with_clip_rect(frame);
        let th = theme::get();
        let ink = Color32::from_rgb(255, 200, 40);
        if let Some(mt) = &c.motion_track {
            let mut outline: Vec<Pos2> = mt.outline_at(t - c.position, size).into_iter().map(|q| screen(place.apply(q))).collect();
            outline.push(outline[0]);
            p.add(Shape::line(outline, Stroke::new(2.0_f32, ink)));
            // The path: the region's centre at each key, where the event shows it then.
            let path_of = |keys: &[(f64, TrackPoint)], color: Color32| {
                let pts: Vec<Pos2> = keys
                    .iter()
                    .filter_map(|(k, tp)| {
                        let at = edit::event_to_frame(project, &self.clip, c.position + k)?;
                        Some(screen(at.apply([tp.x as f64 * size.0, tp.y as f64 * size.1])))
                    })
                    .collect();
                for q in &pts {
                    p.circle_filled(*q, 1.5, color);
                }
                p.add(Shape::line(pts, Stroke::new(1.0_f32, color)));
            };
            let keys: Vec<(f64, TrackPoint)> = mt.keys.keys.iter().map(|k| (k.t, k.v)).collect();
            path_of(&keys, ink);
            path_of(&self.live(project), th.accent);
        }
        if self.busy() {
            return;
        }
        // Drawing a new region.
        let resp = ui.interact(frame, ui.id().with("mt_region"), Sense::drag());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        let to_frame = |s: Pos2| [((s.x - frame.min.x) / frame.width()) as f64 * fw, ((s.y - frame.min.y) / frame.height()) as f64 * fh];
        if resp.drag_started() {
            self.drag = resp.interact_pointer_pos().map(to_frame);
        }
        let (Some(a), Some(b)) = (self.drag, resp.interact_pointer_pos().map(to_frame)) else { return };
        p.rect_stroke(Rect::from_two_pos(screen(a), screen(b)), 0.0, Stroke::new(1.0_f32, ink), StrokeKind::Middle);
        if !resp.drag_stopped() {
            return;
        }
        self.drag = None;
        let Some(back) = place.inverse() else { return };
        let corners: Vec<[f64; 2]> = [a, [b[0], a[1]], b, [a[0], b[1]]].iter().map(|q| back.apply(*q)).collect();
        let (x0, y0) = corners.iter().fold((f64::MAX, f64::MAX), |m, q| (m.0.min(q[0]), m.1.min(q[1])));
        let (x1, y1) = corners.iter().fold((f64::MIN, f64::MIN), |m, q| (m.0.max(q[0]), m.1.max(q[1])));
        let region = [x0 / size.0, y0 / size.1, x1 / size.0, y1 / size.1].map(|v| v as f32);
        let before = project.clone();
        let (shape, sim) = (self.shape, self.similarity);
        if edit::set_motion_region(project, &self.clip, shape, region, t - c.position) {
            edit::set_motion_options(project, &self.clip, shape, sim);
            history.push(before);
        }
    }
}
