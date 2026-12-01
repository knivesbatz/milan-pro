//! R59: a tracking run as a background job (`render::Job`: progress, Cancel, Done / Failed), so the Motion Tracking
//! window never waits on a decoder. `EventFrames` reads an event's source picture frame by frame as the preview shows
//! it (the frames `plan` picks for it: its rate, velocity, reverse and loop) through decoders of its own; the run's keys
//! come out as they are made, so the preview's path grows while it tracks.
use std::sync::{Arc, Mutex};
use crate::decode::Quality;
use crate::edit;
use crate::plan::{self, Item, VideoPlan};
use crate::project::{EnvKind, MotionTrack, Project, TrackPoint, pixel::PixelFormat};
use crate::render::Job;
use crate::vdecode::{DecoderPool, Pull};
use super::{Frame, Tracker};

/// Where a tracking run gets its frames: event frame `k` (0 = the event's first).
pub trait FrameSource: Send {
    /// The frames' size (pixels; the track's normalised coordinates are of this picture).
    fn size(&self) -> (usize, usize);
    /// How many frames the event has.
    fn frames(&self) -> i64;
    fn frame(&mut self, k: i64) -> Result<Frame, String>;
}

/// One run of the tracker.
#[derive(Clone, Debug)]
pub struct Run {
    /// The event frame it starts on, and the way it goes (1 forward, -1 backward).
    pub start: i64,
    pub dir: i64,
    /// Frames to track after the start (it stops at the event's edge anyway).
    pub frames: i64,
    /// The region, its shape and whether scale and rotation are tracked.
    pub track: MotionTrack,
    /// The track's key on the start frame.
    pub from: TrackPoint,
}

/// A run on its thread: the job underneath, the keys made so far (event frame, key) and why it stopped short.
pub struct TrackJob {
    pub job: Job,
    pub run: Run,
    keys: Arc<Mutex<Vec<(i64, TrackPoint)>>>,
    stopped: Arc<Mutex<Option<String>>>,
}

impl TrackJob {
    /// The keys so far, the start frame's first.
    pub fn keys(&self) -> Vec<(i64, TrackPoint)> {
        self.keys.lock().unwrap().clone()
    }

    /// Why the run ended before the last frame (the target was lost), once it has.
    pub fn stopped(&self) -> Option<String> {
        self.stopped.lock().unwrap().clone()
    }
}

/// Track `run` over `src`'s frames on a worker thread.
pub fn start(run: Run, mut src: Box<dyn FrameSource>, ctx: crate::Repaint) -> TrackJob {
    let (keys, stopped) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(None)));
    let (k2, s2, r) = (keys.clone(), stopped.clone(), run.clone());
    let job = Job::start(ctx, move |ctl| {
        let (w, h) = src.size();
        let size = (w as f64, h as f64);
        let last = src.frames() - 1;
        if !(0..=last).contains(&r.start) {
            return Err("The cursor is not on the event.".into());
        }
        let first = src.frame(r.start)?;
        let t0 = r.track.sim(r.from, size);
        let outline: Vec<[f64; 2]> = r.track.outline(size).into_iter().map(|p| t0.apply(p)).collect();
        let mut tracker = Tracker::new(&first, &outline, r.track.similarity)?;
        k2.lock().unwrap().push((r.start, r.from));
        let room = if r.dir > 0 { last - r.start } else { r.start };
        let total = r.frames.min(room).max(0);
        for i in 1..=total {
            if ctl.cancelled() {
                return Err("Cancelled".into());
            }
            let k = r.start + r.dir.signum() * i;
            let f = src.frame(k)?;
            match tracker.step(&f) {
                Ok(e) => k2.lock().unwrap().push((k, r.track.point_of(t0.then(e), size))),
                Err(why) => {
                    *s2.lock().unwrap() = Some(why);
                    break;
                }
            }
            ctl.progress(i as f64 / total as f64);
        }
        ctl.progress(1.0);
        Ok(())
    });
    TrackJob { job, run, keys, stopped }
}

/// Longest side the tracker reads a frame at: a larger source is decoded smaller (the track is normalised, so it
/// does not change; corners stay many pixels apart at this size).
const MAX_SIZE: (u32, u32) = (1920, 1080);

/// Video event `id`'s source picture at each of its frames, as the preview shows it (the source frames `plan` picks,
/// before Pan/Crop, masks and FX), decoded by decoders of its own at no more than 1920 x 1080.
pub struct EventFrames {
    plan: VideoPlan,
    pool: DecoderPool,
    n0: i64,
    count: i64,
    size: (u32, u32),
}

impl EventFrames {
    /// Event `id` of `project`, or why it cannot be tracked.
    pub fn open(project: &Project, id: &str) -> Result<EventFrames, String> {
        let r = project.find_clip(id).filter(|r| r.is_video).ok_or("Motion Tracking needs a video event.")?;
        let mut tr = project.timeline.video_tracks[r.track_idx].clone();
        let mut c = tr.clips[r.clip_idx].clone();
        let m = edit::media_of(project, &c).ok_or("The event has no media to track.")?;
        if m.media_type == crate::project::MediaType::Image && m.generator.is_none() && m.sequence.is_none() {
            return Err("A still picture does not move: there is nothing to track.".into());
        }
        // The event alone, as it plays (rate, velocity, reverse, loop), without what is drawn over its picture.
        (c.fx, c.masks, c.transition, c.transition_out, c.fade_in, c.fade_out, c.muted) = (Vec::new(), Vec::new(), None, None, 0.0, 0.0, false);
        c.envelopes.retain(|e| e.kind == EnvKind::Velocity);
        (tr.clips, tr.muted, tr.solo, tr.visible, tr.child, tr.adjustment) = (vec![c.clone()], false, false, true, false, false);
        (tr.fx, tr.envelopes, tr.compositor, tr.motion) = (Vec::new(), Vec::new(), None, Default::default());
        let mut p = project.clone();
        p.settings.pixel.format = PixelFormat::Bit8;
        p.timeline.video_tracks = vec![tr];
        p.timeline.audio_tracks.clear();
        let plan = plan::compile(&p);
        let (n0, count) = edit::event_frames(&c, project.settings.frame_rate);
        let mut pool = DecoderPool::default();
        pool.set_rate(plan.fps, &plan.fps_str);
        // A source that can streams its planes (no RGB conversion, 1.5 bytes a pixel): the tracker reads only luma.
        pool.planes = true;
        let mut ev = EventFrames { plan, pool, n0, count, size: (2, 2) };
        let src = ev.at(0).ok_or("The event's media cannot be read (offline or not a picture).")?;
        if src.src.nested.is_some() {
            return Err("A nested timeline cannot be tracked: track the events inside it.".into());
        }
        if src.src.sf.is_none() && src.src.generator.is_none() {
            return Err("A still picture does not move: there is nothing to track.".into());
        }
        let (w, h) = (src.src.m.w.max(2) as f64, src.src.m.h.max(2) as f64);
        let k = (MAX_SIZE.0 as f64 / w).min(MAX_SIZE.1 as f64 / h).min(1.0);
        let even = |v: f64| ((v * k).round() as u32 / 2 * 2).max(2);
        ev.size = (even(w), even(h));
        Ok(ev)
    }

    /// The plan of the event on event frame `k`.
    fn at(&self, k: i64) -> Option<plan::EventPlan> {
        let fp = plan::frame_plan_alone(&self.plan, self.n0 + k.clamp(0, (self.count - 1).max(0)), 0.0);
        fp.layers.into_iter().flat_map(|l| l.items).find_map(|i| match i {
            Item::Event(e) => Some(e),
            Item::Mix { b, a, .. } => b.or(a),
        })
    }
}

impl FrameSource for EventFrames {
    fn size(&self) -> (usize, usize) {
        (self.size.0 as usize, self.size.1 as usize)
    }

    fn frames(&self) -> i64 {
        self.count
    }

    fn frame(&mut self, k: i64) -> Result<Frame, String> {
        let e = self.at(k).ok_or("The event is not in its own frame.")?;
        let (w, h) = self.size;
        if let Some((g, t)) = &e.src.generator {
            return Ok(Frame::rgba(crate::generate::render(g, w, h, *t)));
        }
        let sf = e.src.sf.ok_or("A still picture does not move.")?;
        match self.pool.frame(&e.src.m, sf, w, h, Quality::Good, None) {
            Pull::Exact(d) | Pull::Held(Some(d)) => Ok(Frame::Picture(d)),
            Pull::Held(None) => Err(format!("No picture at frame {k} of the event.")),
            Pull::Err(e) => Err(e),
        }
    }
}
