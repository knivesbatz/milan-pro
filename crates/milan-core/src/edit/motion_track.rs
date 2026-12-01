//! R59: Motion Tracking. The region drawn over a video event's source picture, the track the tracker (`engine::track`)
//! makes of it, and Apply: the track written as ordinary keyframes onto a mask on the event (Bezier Masking, Cookie
//! Cutter, its Pan/Crop mask paths), another track's Track Motion or another event's Pan/Crop, so a mask, a title or a
//! picture-in-picture follows what was tracked. After Apply nothing reads the track: preview and render play the keys.
//! Each `fn` that edits is one edit: the caller pushes the project before it to the history when it returns true.
use super::*;

pub const BEZIER_MASK: &str = "milan.fx.bezier_mask";
pub const COOKIE_CUTTER: &str = "milan.fx.cookie_cutter";
/// Points on an ellipse region's outline.
const ELLIPSE_POINTS: usize = 32;

// ---- Geometry ----

/// A 2D affine map: x' = a x + b y + tx, y' = c x + d y + ty (`engine::composite::Affine`'s form; the engine's tests
/// hold `place_px` and `motion_px` to its `plan::place` and `plan::motion`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aff {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Aff {
    pub const ID: Aff = Aff { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    pub fn translate(x: f64, y: f64) -> Aff {
        Aff { tx: x, ty: y, ..Aff::ID }
    }

    pub fn scale(sx: f64, sy: f64) -> Aff {
        Aff { a: sx, d: sy, ..Aff::ID }
    }

    /// Clockwise on screen (y points down): 90 degrees maps (1, 0) to (0, 1).
    pub fn rotate(deg: f64) -> Aff {
        let (s, c) = deg.to_radians().sin_cos();
        Aff { a: c, b: -s, c: s, d: c, tx: 0.0, ty: 0.0 }
    }

    /// `self` first, then `o`.
    pub fn then(self, o: Aff) -> Aff {
        Aff {
            a: o.a * self.a + o.b * self.c,
            b: o.a * self.b + o.b * self.d,
            c: o.c * self.a + o.d * self.c,
            d: o.c * self.b + o.d * self.d,
            tx: o.a * self.tx + o.b * self.ty + o.tx,
            ty: o.c * self.tx + o.d * self.ty + o.ty,
        }
    }

    pub fn apply(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [self.a * x + self.b * y + self.tx, self.c * x + self.d * y + self.ty]
    }

    /// The linear part only (a handle, an offset).
    pub fn apply_vec(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [self.a * x + self.b * y, self.c * x + self.d * y]
    }

    pub fn inverse(&self) -> Option<Aff> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 || !det.is_finite() {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Aff { a, b, c, d, tx: -(a * self.tx + b * self.ty), ty: -(c * self.tx + d * self.ty) })
    }

    /// The nearest similarity's scale and rotation (degrees, clockwise on screen).
    pub fn scale_rot(&self) -> (f64, f64) {
        let s = (self.a * self.d - self.b * self.c).abs().sqrt();
        (s, (self.c - self.b).atan2(self.a + self.d).to_degrees())
    }
}

/// Pan/Crop `pc` as source pixels (`src` the picture's size) to frame pixels: `engine::plan::place` in pixels.
pub fn place_px(pc: PanCrop, (sw, sh): (f64, f64), (w, h): (f64, f64), keep_aspect: bool) -> Aff {
    let (cw, ch) = ((pc.w.abs() as f64 * sw).max(1e-6), (pc.h.abs() as f64 * sh).max(1e-6));
    let (sx, sy) = if keep_aspect { ((w / cw).min(h / ch), (w / cw).min(h / ch)) } else { (w / cw, h / ch) };
    Aff::translate(-pc.cx as f64 * sw, -pc.cy as f64 * sh)
        .then(Aff::rotate(-pc.rot as f64))
        .then(Aff::scale(sx * pc.w.signum() as f64, sy * pc.h.signum() as f64))
        .then(Aff::translate(w / 2.0, h / 2.0))
}

/// Track Motion `m` as frame pixels to frame pixels: `engine::plan::motion` in pixels.
pub fn motion_px(m: Motion, (w, h): (f64, f64)) -> Aff {
    Aff::translate(-w / 2.0, -h / 2.0)
        .then(Aff::scale(m.w as f64, m.h as f64))
        .then(Aff::rotate(m.rot as f64))
        .then(Aff::translate((0.5 + m.x as f64) * w, (0.5 + m.y as f64) * h))
}

/// The project frame in pixels, as the engine composes it (even sizes).
pub fn frame_size(p: &Project) -> (f64, f64) {
    ((p.settings.width.max(2) & !1) as f64, (p.settings.height.max(2) & !1) as f64)
}

/// The size (pixels) the engine takes media `m`'s picture at in project `p` (`engine::plan`'s source size): its own,
/// narrowed by the pixel aspect ratio with Adjust source media on; generated media without a size of its own, the
/// project frame's.
pub fn picture_size(p: &Project, m: &MediaItem) -> (f64, f64) {
    let s = &p.settings;
    let (w, h) = match (m.width, m.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => (w as f64, h as f64),
        _ if m.generator.is_some() => frame_size(p),
        _ => (1920.0, 1080.0),
    };
    let par = if s.adjust_media && s.par > 0.0 && m.generator.is_none() { s.par } else { 1.0 };
    ((w / par).round().max(1.0), h)
}

/// Event `c`'s source picture size (its media's; the frame's without one).
pub fn source_size(p: &Project, c: &Clip) -> (f64, f64) {
    media_of(p, c).map_or_else(|| frame_size(p), |m| picture_size(p, m))
}

/// Video event `id`'s source picture (pixels) onto the project frame (pixels) at timeline time `t`: its Pan/Crop,
/// then its track's Track Motion.
// shortcut: a compositing child's Parent Motion is left out (it moves the whole group, not the event); add it if a
// tracked event sits in a compositing group.
pub fn event_to_frame(p: &Project, id: &str, t: f64) -> Option<Aff> {
    let r = p.find_clip(id).filter(|r| r.is_video)?;
    let tr = &p.timeline.video_tracks[r.track_idx];
    let c = &tr.clips[r.clip_idx];
    let frame = frame_size(p);
    Some(place_px(c.pan_crop.at(t - c.position), source_size(p, c), frame, c.keep_aspect).then(motion_px(tr.motion.at(t), frame)))
}

/// The project frames event `c` shows at `fps` (frame n shows the events under its time, as `engine::plan` has it):
/// the first and how many.
pub fn event_frames(c: &Clip, fps: f64) -> (i64, i64) {
    let t = |n: i64| frame_time(n, fps);
    let end = c.position + c.duration;
    let mut n0 = (c.position * fps).floor() as i64 - 1;
    while t(n0) + 1e-6 < c.position {
        n0 += 1;
    }
    let mut n1 = (end * fps).ceil() as i64 + 1;
    while n1 >= n0 && t(n1) + 1e-6 >= end {
        n1 -= 1;
    }
    (n0.max(0), (n1 - n0.max(0) + 1).max(0))
}

/// Event time of project frame `n` (0 at the event's start).
pub fn frame_local(c: &Clip, n: i64, fps: f64) -> f64 {
    (frame_time(n, fps) - c.position).max(0.0)
}

// ---- The track ----

impl MotionTrack {
    /// A region (normalised, corners in any order) drawn at event time `at`, with no keys yet.
    pub fn new(shape: TrackShape, region: [f32; 4], at: f64, similarity: bool) -> Self {
        let [x0, y0, x1, y1] = region;
        let region = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
        MotionTrack { shape, region, at, similarity, keys: Keyframes::default() }
    }

    /// The region's centre as drawn (normalised).
    pub fn center(&self) -> [f64; 2] {
        let r = self.region.map(f64::from);
        [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]
    }

    /// The track at event time `t`: the region as drawn when there are no keys.
    pub fn point_at(&self, t: f64) -> TrackPoint {
        if self.keys.is_empty() {
            let [x, y] = self.center();
            TrackPoint { x: x as f32, y: y as f32, ..Default::default() }
        } else {
            self.keys.at(t)
        }
    }

    /// Key `k` as a map from source pixels (the region as drawn) to source pixels (the region at `k`), for a picture
    /// `size` pixels big.
    pub fn sim(&self, k: TrackPoint, (sw, sh): (f64, f64)) -> Aff {
        let [cx, cy] = self.center();
        Aff::translate(-cx * sw, -cy * sh)
            .then(Aff::scale(k.scale as f64, k.scale as f64))
            .then(Aff::rotate(k.rot as f64))
            .then(Aff::translate(k.x as f64 * sw, k.y as f64 * sh))
    }

    /// The key of similarity `a` (source pixels of the region as drawn to source pixels), the inverse of `sim`.
    pub fn point_of(&self, a: Aff, (sw, sh): (f64, f64)) -> TrackPoint {
        let [cx, cy] = self.center();
        let [x, y] = a.apply([cx * sw, cy * sh]);
        let (s, r) = a.scale_rot();
        TrackPoint { x: (x / sw) as f32, y: (y / sh) as f32, scale: s as f32, rot: r as f32 }
    }

    /// The region's outline as drawn (source pixels): its box's corners, or points around its ellipse.
    pub fn outline(&self, (sw, sh): (f64, f64)) -> Vec<[f64; 2]> {
        let [x0, y0, x1, y1] = self.region.map(f64::from);
        let (x0, y0, x1, y1) = (x0 * sw, y0 * sh, x1 * sw, y1 * sh);
        match self.shape {
            TrackShape::Rectangle => vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
            TrackShape::Ellipse => {
                let (cx, cy, rx, ry) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0);
                (0..ELLIPSE_POINTS)
                    .map(|i| {
                        let a = i as f64 / ELLIPSE_POINTS as f64 * std::f64::consts::TAU;
                        [cx + rx * a.cos(), cy + ry * a.sin()]
                    })
                    .collect()
            }
        }
    }

    /// The outline at event time `t` (source pixels).
    pub fn outline_at(&self, t: f64, size: (f64, f64)) -> Vec<[f64; 2]> {
        let s = self.sim(self.point_at(t), size);
        self.outline(size).into_iter().map(|p| s.apply(p)).collect()
    }

    /// The first and last key's event time.
    pub fn span(&self) -> Option<(f64, f64)> {
        Some((self.keys.keys.first()?.t, self.keys.keys.last()?.t))
    }
}

/// Keys `new` (in time order) over the span from the first to the last: keys of `k` inside it go, those outside stay.
fn write_keys<T>(k: &mut Keyframes<T>, new: Vec<(f64, T)>) {
    let (Some(a), Some(b)) = (new.first().map(|x| x.0), new.last().map(|x| x.0)) else { return };
    k.keys.retain(|x| x.t < a - KEY_EPS || x.t > b + KEY_EPS);
    k.keys.extend(new.into_iter().map(|(t, v)| Keyframe { t, v, curve: Curve::Linear }));
    k.keys.sort_by(|x, y| x.t.total_cmp(&y.t));
}

/// Draw a Motion Tracking region on video event `id`: `region` (x0, y0, x1, y1, normalised to its source picture, any
/// corner order) of `shape`, at event time `at`. A new region starts a new track (the old one's keys go); its
/// Position / Scale and Rotation choice stays. False on a locked event or for a box under a thousandth of the picture.
pub fn set_motion_region(project: &mut Project, id: &str, shape: TrackShape, region: [f32; 4], at: f64) -> bool {
    if project.find_clip(id).is_none_or(|r| !r.is_video) || (region[2] - region[0]).abs() < 1e-3 || (region[3] - region[1]).abs() < 1e-3 {
        return false;
    }
    edit_clips(project, &[id.to_string()], |c| {
        let similarity = c.motion_track.as_ref().is_some_and(|m| m.similarity);
        let new = Some(MotionTrack::new(shape, region, at.clamp(0.0, c.duration), similarity));
        std::mem::replace(&mut c.motion_track, new) != c.motion_track
    })
}

/// The track's shape and whether it follows scale and rotation as well as position. False when there is no region
/// (or nothing changes).
pub fn set_motion_options(project: &mut Project, id: &str, shape: TrackShape, similarity: bool) -> bool {
    edit_clips(project, &[id.to_string()], |c| match &mut c.motion_track {
        Some(m) if (m.shape, m.similarity) != (shape, similarity) => {
            (m.shape, m.similarity) = (shape, similarity);
            true
        }
        _ => false,
    })
}

/// A tracking run's keys (event time, any order) into event `id`'s track: they replace its keys over the run's span.
pub fn merge_motion_keys(project: &mut Project, id: &str, keys: &[(f64, TrackPoint)]) -> bool {
    let mut keys = keys.to_vec();
    keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    edit_clips(project, &[id.to_string()], |c| match &mut c.motion_track {
        Some(m) if !keys.is_empty() => {
            let before = m.keys.clone();
            write_keys(&mut m.keys, keys.clone());
            m.keys != before
        }
        _ => false,
    })
}

/// Clear Track: the keys go, the region stays as drawn.
pub fn clear_motion_keys(project: &mut Project, id: &str) -> bool {
    edit_clips(project, &[id.to_string()], |c| c.motion_track.as_mut().is_some_and(|m| !std::mem::take(&mut m.keys).is_empty()))
}

// ---- Apply ----

/// What Apply writes a motion track onto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackTarget {
    /// A Bezier Masking or Cookie Cutter FX on the tracked event (its id): its points (centre and size).
    Fx(String),
    /// A new Bezier Masking FX on the tracked event, shaped as the region.
    NewMask,
    /// The tracked event's Pan/Crop mask paths.
    Masks,
    /// Another video track's Track Motion (the track's id): a title or picture-in-picture on it follows.
    TrackMotion(String),
    /// Another video event's Pan/Crop (its id).
    PanCrop(String),
}

/// What Apply can write event `id`'s track onto, with labels for the Motion Tracking window: the masks on it, a new
/// Bezier Masking, the Track Motion of the other video tracks and the Pan/Crop of the video events on them that play
/// while it does.
pub fn motion_targets(p: &Project, id: &str) -> Vec<(TrackTarget, String)> {
    let Some(r) = p.find_clip(id).filter(|r| r.is_video) else { return Vec::new() };
    let tracks = &p.timeline.video_tracks;
    let c = &tracks[r.track_idx].clips[r.clip_idx];
    let mut out = Vec::new();
    for f in &c.fx {
        let name = match f.plugin.as_str() {
            BEZIER_MASK => "Bezier Masking",
            COOKIE_CUTTER => "Cookie Cutter",
            _ => continue,
        };
        let n = c.fx.iter().filter(|g| g.plugin == f.plugin).position(|g| g.id == f.id).unwrap_or(0);
        let k = if c.fx.iter().filter(|g| g.plugin == f.plugin).count() > 1 { format!(" {}", n + 1) } else { String::new() };
        out.push((TrackTarget::Fx(f.id.clone()), format!("{name}{k} on this event")));
    }
    out.push((TrackTarget::NewMask, "New Bezier Masking on this event".to_string()));
    if !c.masks.is_empty() {
        out.push((TrackTarget::Masks, "Pan/Crop mask on this event".to_string()));
    }
    let name = |i: usize, t: &Track| if t.name.is_empty() { format!("track {}", i + 1) } else { format!("track {} ({})", i + 1, t.name) };
    for (i, t) in tracks.iter().enumerate().filter(|(i, _)| *i != r.track_idx) {
        out.push((TrackTarget::TrackMotion(t.id.clone()), format!("Track Motion of {}", name(i, t))));
    }
    let (a, b) = (c.position, c.position + c.duration);
    for (i, t) in tracks.iter().enumerate().filter(|(i, _)| *i != r.track_idx) {
        for x in t.clips.iter().filter(|x| !x.adjustment && x.position < b && x.position + x.duration > a) {
            out.push((TrackTarget::PanCrop(x.id.clone()), format!("Pan/Crop of \"{}\" on {}", x.name, name(i, t))));
        }
    }
    out
}

/// Apply: event `id`'s motion track written as keys onto `target`, one a frame over the track's span: each is the
/// target's value at timeline time `anchor` (held inside the span) moved, scaled and turned as the tracked region was
/// since then (position only for a position-only track). The target's keys inside the span go; those outside stay.
/// False when there is no track, the target is gone or locked.
pub fn apply_motion_track(project: &mut Project, id: &str, target: &TrackTarget, anchor: f64) -> bool {
    let Some(r) = project.find_clip(id).filter(|r| r.is_video) else { return false };
    let tr = &project.timeline.video_tracks[r.track_idx];
    let c = tr.clips[r.clip_idx].clone();
    let Some(mt) = c.motion_track.clone() else { return false };
    let Some((k0, k1)) = mt.span() else { return false };
    let size = source_size(project, &c);
    let la = (anchor - c.position).clamp(k0, k1);
    let Some(inv) = mt.sim(mt.point_at(la), size).inverse() else { return false };
    // Source pixels at the anchor to source pixels at each key.
    let moves: Vec<(f64, Aff)> = mt.keys.keys.iter().map(|k| (k.t, inv.then(mt.sim(k.v, size)))).collect();
    let own = !tr.locked && !c.locked;
    let done = match target {
        TrackTarget::Fx(fx) => own && apply_fx(project, r, fx, &moves, la, size),
        TrackTarget::NewMask => {
            own && {
                let fx = new_mask(&mt, la, size);
                let fid = fx.id.clone();
                project.timeline.video_tracks[r.track_idx].clips[r.clip_idx].fx.push(fx);
                apply_fx(project, r, &fid, &moves, la, size)
            }
        }
        TrackTarget::Masks => own && apply_masks(&mut project.timeline.video_tracks[r.track_idx].clips[r.clip_idx], &moves, la, size),
        TrackTarget::TrackMotion(tid) => {
            let Some(frames) = frame_moves(project, id, c.position, la, &moves) else { return false };
            apply_track_motion(project, tid, r.track_idx, c.position, la, &frames)
        }
        TrackTarget::PanCrop(xid) => {
            let Some(frames) = frame_moves(project, id, c.position, la, &moves) else { return false };
            apply_pan_crop(project, xid, r.track_idx, c.position, la, &frames)
        }
    };
    changed(project, done)
}

/// The moves of the tracked picture on the project frame (frame pixels at the anchor to frame pixels at each key):
/// through the event's Pan/Crop and Track Motion at the anchor and at each key.
fn frame_moves(p: &Project, id: &str, pos: f64, la: f64, moves: &[(f64, Aff)]) -> Option<Vec<(f64, Aff)>> {
    let back = event_to_frame(p, id, pos + la)?.inverse()?;
    moves.iter().map(|&(t, d)| Some((t, back.then(d).then(event_to_frame(p, id, pos + t)?)))).collect()
}

/// A new Bezier Masking shaped as the region at event time `la`: a rectangle's four corners (straight), or eight
/// points around an ellipse (smooth).
fn new_mask(mt: &MotionTrack, la: f64, (sw, sh): (f64, f64)) -> Fx {
    let info = crate::plugins::find(BEZIER_MASK).expect("Bezier Masking is built in");
    let mut fx = crate::plugins::new_fx(info, None);
    let s = mt.sim(mt.point_at(la), (sw, sh));
    let pts: Vec<[f64; 2]> = match mt.shape {
        TrackShape::Rectangle => mt.outline((sw, sh)),
        TrackShape::Ellipse => mt.outline((sw, sh)).into_iter().step_by(ELLIPSE_POINTS / 8).collect(),
    };
    let key = |v: f32| Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Curve::Linear }] };
    fx.params.insert("smooth".into(), key(if mt.shape == TrackShape::Ellipse { 1.0 } else { 0.0 }));
    fx.params.insert("points".into(), key(pts.len() as f32));
    for (i, p) in pts.iter().enumerate() {
        let [x, y] = s.apply(*p);
        fx.params.insert(format!("x{}", i + 1), key((x / sw) as f32));
        fx.params.insert(format!("y{}", i + 1), key((y / sh) as f32));
    }
    fx
}

/// Bezier Masking's points or Cookie Cutter's centre (and size) on the tracked event follow the moves.
fn apply_fx(p: &mut Project, r: ClipRef, fx_id: &str, moves: &[(f64, Aff)], la: f64, (sw, sh): (f64, f64)) -> bool {
    let c = &mut p.timeline.video_tracks[r.track_idx].clips[r.clip_idx];
    let Some(fx) = c.fx.iter_mut().find(|f| f.id == fx_id) else { return false };
    let Some(ev) = crate::plugins::eval(fx, la) else { return false };
    let pairs: Vec<(String, String)> = match fx.plugin.as_str() {
        BEZIER_MASK => (1..=ev.i("points").clamp(3, 8)).map(|i| (format!("x{i}"), format!("y{i}"))).collect(),
        COOKIE_CUTTER => vec![("x".into(), "y".into())],
        _ => return false,
    };
    for (kx, ky) in pairs {
        let at = [ev.f(&kx) as f64 * sw, ev.f(&ky) as f64 * sh];
        let moved: Vec<(f64, [f64; 2])> = moves.iter().map(|(t, d)| (*t, d.apply(at))).collect();
        write_keys(fx.params.entry(kx).or_default(), moved.iter().map(|(t, q)| (*t, (q[0] / sw) as f32)).collect());
        write_keys(fx.params.entry(ky).or_default(), moved.iter().map(|(t, q)| (*t, (q[1] / sh) as f32)).collect());
    }
    if fx.plugin == COOKIE_CUTTER {
        let size = ev.f("size");
        write_keys(fx.params.entry("size".into()).or_default(), moves.iter().map(|(t, d)| (*t, size * d.scale_rot().0 as f32)).collect());
    }
    true
}

/// The event's Pan/Crop mask paths follow the moves: anchors move, their curve handles turn and scale.
fn apply_masks(c: &mut Clip, moves: &[(f64, Aff)], la: f64, (sw, sh): (f64, f64)) -> bool {
    let mut done = false;
    for m in &mut c.masks {
        let path = m.path.at(la);
        if path.is_empty() {
            continue;
        }
        let keys = moves
            .iter()
            .map(|(t, d)| {
                let moved = path
                    .iter()
                    .map(|a| {
                        let [x, y] = d.apply([a[0] as f64 * sw, a[1] as f64 * sh]);
                        let [ix, iy] = d.apply_vec([a[2] as f64 * sw, a[3] as f64 * sh]);
                        let [ox, oy] = d.apply_vec([a[4] as f64 * sw, a[5] as f64 * sh]);
                        [x / sw, y / sh, ix / sw, iy / sh, ox / sw, oy / sh].map(|v| v as f32)
                    })
                    .collect();
                (*t, moved)
            })
            .collect();
        write_keys(&mut m.path, keys);
        done = true;
    }
    done
}

/// Another video track's Track Motion follows the moves (on the frame): its centre moves with the picture, its size
/// and angle scale and turn with it; keys on the timeline.
fn apply_track_motion(p: &mut Project, tid: &str, own: usize, pos: f64, la: f64, frames: &[(f64, Aff)]) -> bool {
    let size = frame_size(p);
    let Some((i, tr)) = p.timeline.video_tracks.iter_mut().enumerate().find(|(_, t)| t.id == tid) else { return false };
    if i == own || tr.locked {
        return false;
    }
    let ma = tr.motion.at(pos + la);
    let centre = [(0.5 + ma.x as f64) * size.0, (0.5 + ma.y as f64) * size.1];
    let keys = frames
        .iter()
        .map(|(t, f)| {
            let (s, rot) = f.scale_rot();
            let [x, y] = f.apply(centre);
            let m = Motion {
                x: (x / size.0 - 0.5) as f32,
                y: (y / size.1 - 0.5) as f32,
                w: (ma.w as f64 * s) as f32,
                h: (ma.h as f64 * s) as f32,
                rot: (ma.rot as f64 + rot) as f32,
                ..ma
            };
            (pos + t, m)
        })
        .collect();
    write_keys(&mut tr.motion, keys);
    true
}

/// Another video event's Pan/Crop follows the moves: what it shows moves on the frame as the tracked picture does
/// (through its own track's Track Motion). Keys at its own event times, inside it.
fn apply_pan_crop(p: &mut Project, xid: &str, own: usize, pos: f64, la: f64, frames: &[(f64, Aff)]) -> bool {
    let frame = frame_size(p);
    let Some(r) = p.find_clip(xid).filter(|r| r.is_video && r.track_idx != own) else { return false };
    let tr = &p.timeline.video_tracks[r.track_idx];
    let x = &tr.clips[r.clip_idx];
    if tr.locked || x.locked {
        return false;
    }
    let src = source_size(p, x);
    let (xpos, xlen) = (x.position, x.duration);
    let ta = pos + la;
    let pa = x.pan_crop.at(ta - xpos);
    let ma = motion_px(tr.motion.at(ta), frame);
    let mut keys = Vec::new();
    for (t, f) in frames {
        let tl = pos + t;
        let local = tl - xpos;
        if !(-KEY_EPS..=xlen + KEY_EPS).contains(&local) {
            continue;
        }
        let Some(mk_inv) = motion_px(tr.motion.at(tl), frame).inverse() else { continue };
        // The picture's move inside its own track: Track Motion at the anchor, the tracked move, back through Track
        // Motion at the key.
        let g = ma.then(*f).then(mk_inv);
        let q = place_px(pa, src, frame, x.keep_aspect).then(g);
        let Some(qi) = q.inverse() else { continue };
        let (s, rot) = g.scale_rot();
        let flip = (pa.w.signum() * pa.h.signum()) as f64;
        let [cx, cy] = qi.apply([frame.0 / 2.0, frame.1 / 2.0]);
        let v = PanCrop {
            cx: (cx / src.0) as f32,
            cy: (cy / src.1) as f32,
            w: (pa.w as f64 / s) as f32,
            h: (pa.h as f64 / s) as f32,
            rot: (pa.rot as f64 - rot * flip) as f32,
        };
        keys.push((local.clamp(0.0, xlen), v));
    }
    if keys.is_empty() {
        return false;
    }
    let x = &mut p.timeline.video_tracks[r.track_idx].clips[r.clip_idx];
    write_keys(&mut x.pan_crop, keys);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 1920.0;
    const H: f64 = 1080.0;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    /// A 1920x1080 project: a 1280x720 video event on track 1 (0-2 s, 30 fps) and a title event on track 2.
    fn project() -> (Project, String, String) {
        let mut p = Project::new("t");
        p.settings.frame_rate = 30.0;
        (p.settings.width, p.settings.height) = (1920, 1080);
        while p.timeline.video_tracks.len() < 2 {
            p.timeline.add_video_track();
        }
        let m = MediaItem {
            id: "v".into(),
            name: "v".into(),
            duration: 10.0,
            media_type: MediaType::Video,
            width: Some(1280),
            height: Some(720),
            ..Default::default()
        };
        p.media_pool.push(m.clone());
        let c = Clip::from_media(&m, 0.0);
        let c = Clip { duration: 2.0, out_point: 2.0, ..c };
        let id = c.id.clone();
        p.timeline.video_tracks[0].clips.push(c);
        let t = Clip::new("Title", 0.5, 3.0);
        let tid = t.id.clone();
        p.timeline.video_tracks[1].clips.push(t);
        (p, id, tid)
    }

    /// A track of event `id` moving the region 6 source px right and 2 down a frame from 0, over 30 frames, scaled
    /// 1 % and turned 0.5 degrees a frame when `sim`.
    fn tracked(p: &mut Project, id: &str, sim: bool) {
        set_motion_region(p, id, TrackShape::Rectangle, [0.6, 0.6, 0.4, 0.4], 0.0);
        set_motion_options(p, id, TrackShape::Rectangle, sim);
        let keys: Vec<(f64, TrackPoint)> = (0..30)
            .map(|k| {
                let k = k as f64;
                let tp = TrackPoint {
                    x: (0.5 + 6.0 * k / 1280.0) as f32,
                    y: (0.5 + 2.0 * k / 720.0) as f32,
                    scale: if sim { (1.0 + 0.01 * k) as f32 } else { 1.0 },
                    rot: if sim { (0.5 * k) as f32 } else { 0.0 },
                };
                (k / 30.0, tp)
            })
            .rev()
            .collect();
        assert!(merge_motion_keys(p, id, &keys));
    }

    #[test]
    fn event_frames_cover_the_event() {
        let mut c = Clip::new("x", 1.0, 2.0);
        assert_eq!(event_frames(&c, 30.0), (30, 60));
        c.position = 1.01;
        assert_eq!(event_frames(&c, 30.0), (31, 60), "the frames under the event");
        assert!((frame_local(&c, 31, 30.0) - (31.0 / 30.0 - 1.01)).abs() < 1e-9);
        let c = Clip::new("x", 0.0, 1.0);
        assert_eq!(event_frames(&c, 29.97), (0, 30));
    }

    /// A region, options and merged runs: one track, keys in time order, later runs replacing earlier ones over their span.
    #[test]
    fn regions_and_runs_make_one_track() {
        let (mut p, id, _) = project();
        assert!(!set_motion_region(&mut p, &id, TrackShape::Ellipse, [0.2, 0.2, 0.2, 0.5], 0.0), "a box with no width");
        assert!(set_motion_region(&mut p, &id, TrackShape::Ellipse, [0.5, 0.6, 0.3, 0.2], 0.5));
        let m = p.clip(&id).unwrap().motion_track.clone().unwrap();
        assert_eq!((m.region, m.at, m.shape), ([0.3, 0.2, 0.5, 0.6], 0.5, TrackShape::Ellipse));
        assert_eq!(m.point_at(1.0), TrackPoint { x: 0.4, y: 0.4, scale: 1.0, rot: 0.0 });
        assert_eq!(m.outline((100.0, 100.0)).len(), ELLIPSE_POINTS);
        tracked(&mut p, &id, false);
        let run = [(0.5, TrackPoint { x: 0.1, ..Default::default() }), (0.4, TrackPoint { x: 0.2, ..Default::default() })];
        assert!(merge_motion_keys(&mut p, &id, &run));
        let m = p.clip(&id).unwrap().motion_track.clone().unwrap();
        assert_eq!(m.keys.keys.len(), 30 - 4 + 2, "frames 12..=15 replaced by the run's two keys");
        assert!(m.keys.keys.windows(2).all(|w| w[0].t < w[1].t));
        assert!(clear_motion_keys(&mut p, &id) && !clear_motion_keys(&mut p, &id));
        assert!(p.clip(&id).unwrap().motion_track.as_ref().is_some_and(|m| m.keys.is_empty() && !m.similarity));
        // A new region starts over.
        tracked(&mut p, &id, true);
        assert!(set_motion_region(&mut p, &id, TrackShape::Rectangle, [0.1, 0.1, 0.2, 0.2], 1.0));
        assert!(p.clip(&id).unwrap().motion_track.as_ref().is_some_and(|m| m.keys.is_empty() && m.similarity));
    }

    #[test]
    fn similarity_keys_round_trip() {
        let m = MotionTrack::new(TrackShape::Rectangle, [0.2, 0.3, 0.4, 0.7], 0.0, true);
        let k = TrackPoint { x: 0.61, y: 0.27, scale: 1.3, rot: -12.5 };
        let back = m.point_of(m.sim(k, (1280.0, 720.0)), (1280.0, 720.0));
        assert!(
            close(back.x as f64, 0.61, 1e-6)
                && close(back.y as f64, 0.27, 1e-6)
                && close(back.scale as f64, 1.3, 1e-6)
                && close(back.rot as f64, -12.5, 1e-4),
            "{back:?}"
        );
    }

    /// Track Motion of the title's track: its centre moves on the frame as the tracked point does (the 1280x720 event
    /// is fitted to 1920x1080, 1.5x), keys every frame over the span; anchored at 0.5 s, the key there keeps the value.
    #[test]
    fn apply_to_track_motion() {
        let (mut p, id, _) = project();
        tracked(&mut p, &id, true);
        let tid = p.timeline.video_tracks[1].id.clone();
        p.timeline.video_tracks[1].motion =
            Keyframes { keys: vec![Keyframe { t: 0.0, v: Motion { x: 0.1, w: 0.5, h: 0.5, ..Default::default() }, curve: Curve::Linear }] };
        assert!(apply_motion_track(&mut p, &id, &TrackTarget::TrackMotion(tid.clone()), 0.5));
        let keys = &p.timeline.video_tracks[1].motion.keys;
        assert_eq!(keys.len(), 30, "the key at 0 is inside the span and replaced: one key a frame");
        let at = |t: f64| p.timeline.video_tracks[1].motion.at(t);
        let a = at(0.5);
        assert!(close(a.x as f64, 0.1, 1e-5) && close(a.w as f64, 0.5, 1e-5) && close(a.rot as f64, 0.0, 1e-4), "{a:?}");
        // Frame 20 against frame 15: the tracked centre moved 5 x (6, 2) source px = (45, 15) frame px; the title's
        // centre, offset from it, turns with it.
        let b = at(20.0 / 30.0);
        let (s, rot): (f64, f64) = (1.20 / 1.15, 2.5);
        assert!(close(b.w as f64, 0.5 * s, 1e-4) && close(b.rot as f64, rot, 1e-3), "{b:?}");
        let tracked_a = [W / 2.0 + 15.0 * 6.0 * 1.5, H / 2.0 + 15.0 * 2.0 * 1.5];
        let tracked_b = [W / 2.0 + 20.0 * 6.0 * 1.5, H / 2.0 + 20.0 * 2.0 * 1.5];
        let title_a = [(0.5 + 0.1) * W, 0.5 * H];
        let off = Aff::rotate(rot).then(Aff::scale(s, s)).apply_vec([title_a[0] - tracked_a[0], title_a[1] - tracked_a[1]]);
        let want = [tracked_b[0] + off[0], tracked_b[1] + off[1]];
        assert!(close((0.5 + b.x as f64) * W, want[0], 0.05) && close((0.5 + b.y as f64) * H, want[1], 0.05), "{b:?} {want:?}");
        let own = TrackTarget::TrackMotion(p.timeline.video_tracks[0].id.clone());
        assert!(!apply_motion_track(&mut p, &id, &own, 0.5), "not its own track");
        p.timeline.video_tracks[1].locked = true;
        assert!(!apply_motion_track(&mut p, &id, &TrackTarget::TrackMotion(tid), 0.5), "nor a locked one");
    }

    /// Pan/Crop of the title event: the picture it places moves on the frame as the tracked one does; keys at its own
    /// event times, only where it plays.
    #[test]
    fn apply_to_pan_crop() {
        let (mut p, id, title) = project();
        tracked(&mut p, &id, true);
        let pc0 = PanCrop { cx: 0.45, cy: 0.5, w: 0.8, h: 0.8, rot: 3.0 };
        p.timeline.video_tracks[1].clips[0].pan_crop = Keyframes { keys: vec![Keyframe { t: 0.0, v: pc0, curve: Curve::Linear }] };
        assert!(apply_motion_track(&mut p, &id, &TrackTarget::PanCrop(title.clone()), 0.0));
        let x = p.clip(&title).unwrap();
        // The title starts at 0.5 s: frames 15..=29 of the track land on it.
        assert_eq!((x.pan_crop.keys.len(), x.pan_crop.keys[0].t), (15, 0.0), "the old key at 0 is replaced by the 15 keys inside");
        let src = frame_size(&p);
        let fa = event_to_frame(&p, &id, 0.0).unwrap();
        let fb = event_to_frame(&p, &id, 0.8).unwrap();
        let mt = p.clip(&id).unwrap().motion_track.clone().unwrap();
        let size = source_size(&p, p.clip(&id).unwrap());
        let mv = fa.inverse().unwrap().then(mt.sim(mt.point_at(0.0), size).inverse().unwrap()).then(mt.sim(mt.point_at(0.8), size)).then(fb);
        let want = place_px(pc0, src, src, true).then(mv);
        let got = place_px(x.pan_crop.at(0.3), src, src, true);
        for (g, w) in [(got.a, want.a), (got.b, want.b), (got.c, want.c), (got.d, want.d), (got.tx, want.tx), (got.ty, want.ty)] {
            assert!(close(g, w, 1e-3 * w.abs().max(1.0)), "{got:?} {want:?}");
        }
    }

    /// The masks on the event: Bezier Masking's points, Cookie Cutter's centre and size, a new Bezier Masking around
    /// the region, the Pan/Crop mask paths with their handles.
    #[test]
    fn apply_to_masks() {
        let (mut p, id, _) = project();
        tracked(&mut p, &id, false);
        let c = &mut p.timeline.video_tracks[0].clips[0];
        c.fx.push(crate::plugins::new_fx(crate::plugins::find(BEZIER_MASK).unwrap(), None));
        c.fx.push(crate::plugins::new_fx(crate::plugins::find(COOKIE_CUTTER).unwrap(), None));
        c.masks.push(Mask {
            path: Keyframes { keys: vec![Keyframe { t: 0.0, v: vec![[0.5, 0.5, 0.1, 0.0, -0.1, 0.0]; 3], curve: Curve::Linear }] },
            mode: MaskMode::Positive,
            opacity: 1.0,
            feather: 0.0,
            feather_type: Default::default(),
        });
        let (bz, cc) = (c.fx[0].id.clone(), c.fx[1].id.clone());
        let labels: Vec<String> = motion_targets(&p, &id).into_iter().map(|t| t.1).collect();
        assert!(
            labels.contains(&"Bezier Masking on this event".to_string()) && labels.contains(&"Pan/Crop mask on this event".to_string()),
            "{labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.starts_with("Track Motion of track 2")) && labels.iter().any(|l| l.starts_with("Pan/Crop of \"Title\"")),
            "{labels:?}"
        );
        for t in [TrackTarget::Fx(bz.clone()), TrackTarget::Fx(cc.clone()), TrackTarget::Masks, TrackTarget::NewMask] {
            assert!(apply_motion_track(&mut p, &id, &t, 0.0), "{t:?}");
        }
        let c = p.clip(&id).unwrap();
        let at = |f: &Fx, k: &str, t: f64| crate::plugins::eval(f, t).unwrap().f(k);
        // 10 frames: 60 source px right of 1280, 20 down of 720.
        let (dx, dy) = (60.0 / 1280.0, 20.0 / 720.0);
        assert!(close(at(&c.fx[0], "x1", 1.0 / 3.0) as f64, 0.5 + dx, 1e-5) && close(at(&c.fx[0], "y2", 1.0 / 3.0) as f64, 0.5 + dy, 1e-5));
        assert_eq!(c.fx[0].params["x1"].keys.len(), 30);
        assert!(close(at(&c.fx[1], "x", 1.0 / 3.0) as f64, 0.5 + dx, 1e-5) && close(at(&c.fx[1], "size", 0.5) as f64, 0.6, 1e-5));
        let path = c.masks[0].path.at(1.0 / 3.0);
        assert!(close(path[0][0] as f64, 0.5 + dx, 1e-5) && close(path[0][2] as f64, 0.1, 1e-6), "{:?}", path[0]);
        let new = &c.fx[2];
        assert_eq!((new.plugin.as_str(), at(new, "points", 0.0), at(new, "smooth", 0.0)), (BEZIER_MASK, 4.0, 0.0));
        assert!(close(at(new, "x1", 0.0) as f64, 0.4, 1e-5) && close(at(new, "x1", 1.0 / 3.0) as f64, 0.4 + dx, 1e-5));
        // No track, nothing to apply.
        assert!(clear_motion_keys(&mut p, &id));
        assert!(!apply_motion_track(&mut p, &id, &TrackTarget::NewMask, 0.0));
    }

    /// A project with a motion track saves and opens as it was; one from before R59 has none.
    #[test]
    fn motion_tracks_save_and_old_projects_load() {
        let (mut p, id, _) = project();
        tracked(&mut p, &id, true);
        let json = serde_json::to_string(&p).unwrap();
        let back: Project = serde_json::from_str(&json).unwrap();
        let (a, b) = (back.clip(&id).unwrap().motion_track.clone().unwrap(), p.clip(&id).unwrap().motion_track.clone().unwrap());
        assert_eq!((a.shape, a.region, a.at, a.similarity, a.keys.keys.len()), (b.shape, b.region, b.at, b.similarity, b.keys.keys.len()));
        // Times come back to the last bit or two (serde_json's float parsing); the values exactly.
        assert!(a.keys.keys.iter().zip(&b.keys.keys).all(|(x, y)| close(x.t, y.t, 1e-12) && x.v == y.v && x.curve == y.curve));
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let clip = &mut v["timeline"]["video_tracks"][0]["clips"][0];
        assert!(clip.as_object_mut().unwrap().remove("motion_track").is_some());
        let old: Project = serde_json::from_value(v).unwrap();
        assert!(old.clip(&id).unwrap().motion_track.is_none());
        // A track without keys or options writes only its region.
        let m = MotionTrack::new(TrackShape::Rectangle, [0.1, 0.1, 0.2, 0.2], 0.0, false);
        let s = serde_json::to_string(&m).unwrap();
        assert!(!s.contains("keys") && !s.contains("similarity"), "{s}");
        assert_eq!(serde_json::from_str::<MotionTrack>(&s).unwrap(), m);
    }

    /// A split keeps the track on the timeline: the right half's keys shift with its start.
    #[test]
    fn split_events_keep_their_track() {
        let (mut p, id, _) = project();
        tracked(&mut p, &id, false);
        let mut c = p.clip(&id).unwrap().clone();
        shift_clip_keys(&mut c, -0.5);
        let m = c.motion_track.unwrap();
        assert_eq!((m.keys.keys.len(), m.at), (15, -0.5));
        assert!(close(m.keys.at(0.0).x as f64, 0.5 + 6.0 * 15.0 / 1280.0, 1e-6));
    }
}
