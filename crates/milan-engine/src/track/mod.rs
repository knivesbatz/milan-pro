//! R59: Motion Tracking's tracker. A region of a video event's source picture is followed frame to frame: Shi-Tomasi
//! corners inside it, each followed by pyramidal Lucas-Kanade (`klt`) and checked by tracking it back (forward-backward
//! error), then one robust motion of the region from where each corner started: the median displacement refined over
//! its inliers (position), or a similarity (position, scale and rotation) from 2-point RANSAC refined by least squares.
//! Corners that stop agreeing are dropped; when fewer than 60 % are left (the target turned, was covered or left the
//! picture in part) new ones are found inside the region where it now is, their starting places taken back through
//! the motion so far. Only the region's neighbourhood is read from each frame, so a 4K frame costs what a small one
//! does. `job` runs it on a worker thread over an event's frames through the decoders.
pub mod job;
pub mod klt;

use std::sync::Arc;
use crate::Rgba8Image;
use crate::edit::Aff;
use crate::yuv::Decoded;
use klt::{Gray, Lk, Pyramid};
pub use job::{EventFrames, FrameSource, Run, TrackJob, start};

/// Corners followed at most.
const MAX_FEATURES: usize = 150;
/// A region with fewer corners than this cannot be tracked.
const MIN_FEATURES: usize = 6;
/// Pyramid levels (the top is an eighth of the frame's size: about 60 pixels of motion a frame).
const LEVELS: usize = 4;
/// How far (pixels) a corner tracked forward and back may land from where it started.
const FB_TOL: f64 = 0.7;
/// How far (pixels) a corner may sit off the region's motion and still count.
const INLIER: f64 = 1.5;

/// A frame for the tracker: a decoded picture (RGBA, or the planes a decoder streams, whose luma is read as it
/// is), or a grey one (tests).
#[derive(Clone)]
pub enum Frame {
    Picture(Decoded),
    Gray(Arc<Gray>),
}

impl Frame {
    pub fn rgba(img: Rgba8Image) -> Frame {
        Frame::Picture(Decoded::Rgba(Arc::new(img)))
    }

    pub fn size(&self) -> (usize, usize) {
        match self {
            Frame::Picture(d) => (d.size()[0], d.size()[1]),
            Frame::Gray(g) => (g.w, g.h),
        }
    }

    /// The grey `w` x `h` part at (`x0`, `y0`).
    fn part(&self, x0: usize, y0: usize, w: usize, h: usize) -> Gray {
        match self {
            Frame::Picture(Decoded::Rgba(i)) => klt::luma(i, x0, y0, w, h),
            Frame::Picture(Decoded::Yuv(y)) => klt::luma_plane(&y.img, x0, y0, w, h),
            Frame::Gray(g) => g.crop(x0, y0, w, h),
        }
    }
}

/// One followed corner: where it was on the first frame, and where it is now (frame pixels).
#[derive(Clone, Copy, Debug)]
struct Feature {
    from: [f64; 2],
    at: [f64; 2],
}

/// The tracker of one region, from the frame it started on.
pub struct Tracker {
    /// The region's outline on the first frame.
    region: Vec<[f64; 2]>,
    similarity: bool,
    prev: Pyramid,
    feats: Vec<Feature>,
    /// The first frame to the current one, and to the one before.
    est: Aff,
    last: Aff,
    /// Corners found on the first frame (what re-detection fills back to).
    want: usize,
    size: (usize, usize),
    redetected: usize,
    lk: Lk,
}

impl Tracker {
    /// Start on `frame` with the region `outline` (frame pixels): position only, or `similarity` (scale and rotation too).
    pub fn new(frame: &Frame, outline: &[[f64; 2]], similarity: bool) -> Result<Tracker, String> {
        let size = frame.size();
        let roi = roi(outline, &[], size, 0.0).ok_or("The region is outside the picture.")?;
        let prev = pyramid(frame, roi);
        let mut t = Tracker {
            region: outline.to_vec(),
            similarity,
            prev,
            feats: Vec::new(),
            est: Aff::ID,
            last: Aff::ID,
            want: 0,
            size,
            redetected: 0,
            lk: Lk::default(),
        };
        let found = t.detect(outline, &[]);
        t.feats = found.into_iter().map(|p| Feature { from: p, at: p }).collect();
        t.want = t.feats.len();
        if t.feats.len() < MIN_FEATURES {
            return Err("The region has too little detail to track: draw it over a part with texture or edges.".into());
        }
        Ok(t)
    }

    /// Corners followed now.
    pub fn features(&self) -> usize {
        self.feats.len()
    }

    /// How many times corners were found again.
    pub fn redetections(&self) -> usize {
        self.redetected
    }

    /// Follow the region onto the next frame: the motion from the first frame to `frame` (frame pixels), or why the
    /// target is lost.
    pub fn step(&mut self, frame: &Frame) -> Result<Aff, String> {
        if frame.size() != self.size {
            return Err("The frames changed size.".into());
        }
        // Constant velocity: the motion from the frame before to this one, again.
        let delta = self.last.inverse().unwrap_or(Aff::ID).then(self.est);
        let pred = self.est.then(delta);
        let now: Vec<[f64; 2]> = self.region.iter().map(|p| self.est.apply(*p)).collect();
        let ahead: Vec<[f64; 2]> = self.region.iter().map(|p| pred.apply(*p)).collect();
        let speed = (delta.tx.hypot(delta.ty)).min(200.0);
        let Some(r) = roi(&now, &ahead, self.size, speed) else { return Err("The target left the picture.".into()) };
        let cur = pyramid(frame, r);
        let mut pairs = Vec::with_capacity(self.feats.len());
        for f in &self.feats {
            let g = delta.apply(f.at);
            let guess = [g[0] - f.at[0], g[1] - f.at[1]];
            let Some(q) = klt::track_point(&self.prev, &cur, f.at, guess, &self.lk) else { continue };
            let Some(back) = klt::track_point(&cur, &self.prev, q, [f.at[0] - q[0], f.at[1] - q[1]], &self.lk) else { continue };
            if (back[0] - f.at[0]).hypot(back[1] - f.at[1]) <= FB_TOL {
                pairs.push(Feature { from: f.from, at: q });
            }
        }
        let fit = if self.similarity { fit_similarity(&pairs) } else { fit_translation(&pairs) };
        let Some(est) = fit.filter(|_| pairs.len() >= 3) else {
            return Err("The target was lost (too few of its corners could be followed).".into());
        };
        // Corners off the region's motion go.
        pairs.retain(|f| {
            let p = est.apply(f.from);
            (p[0] - f.at[0]).hypot(p[1] - f.at[1]) <= 2.0 * INLIER
        });
        self.prev = cur;
        (self.last, self.est) = (self.est, est);
        self.feats = pairs;
        if self.feats.len() * 5 < self.want * 3 || self.feats.len() < MIN_FEATURES * 2 {
            let outline: Vec<[f64; 2]> = self.region.iter().map(|p| est.apply(*p)).collect();
            let taken: Vec<[f64; 2]> = self.feats.iter().map(|f| f.at).collect();
            let room = MAX_FEATURES.saturating_sub(self.feats.len()).min(self.want.saturating_sub(self.feats.len()).max(MIN_FEATURES * 2));
            if let Some(inv) = est.inverse() {
                let new = self.detect(&outline, &taken);
                self.feats.extend(new.into_iter().take(room).map(|p| Feature { from: inv.apply(p), at: p }));
                self.redetected += 1;
            }
        }
        if self.feats.len() < 3 {
            return Err("The target was lost (too few of its corners are left).".into());
        }
        Ok(est)
    }

    /// Corners of the current frame (its pyramid's base) inside `outline`, away from `taken`.
    fn detect(&self, outline: &[[f64; 2]], taken: &[[f64; 2]]) -> Vec<[f64; 2]> {
        let base = &self.prev.levels[0];
        let (ox, oy) = (self.prev.x0, self.prev.y0);
        let (x0, y0, x1, y1) = bbox(outline);
        let area = [(x0 - ox).max(0.0) as usize, (y0 - oy).max(0.0) as usize, (x1 - ox).max(0.0).ceil() as usize, (y1 - oy).max(0.0).ceil() as usize];
        // Spread over the region: about MAX_FEATURES of them at most.
        let gap = (((x1 - x0) * (y1 - y0)).max(1.0) / MAX_FEATURES as f64).sqrt().clamp(5.0, 20.0) * 0.8;
        let keep = |x: f64, y: f64| in_polygon(outline, [x + ox, y + oy]);
        let local: Vec<[f64; 2]> = taken.iter().map(|p| [p[0] - ox, p[1] - oy]).collect();
        klt::corners(base, area, &keep, &local, MAX_FEATURES, gap).into_iter().map(|p| [p[0] + ox, p[1] + oy]).collect()
    }
}

fn bbox(pts: &[[f64; 2]]) -> (f64, f64, f64, f64) {
    pts.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(a, b, c, d), p| (a.min(p[0]), b.min(p[1]), c.max(p[0]), d.max(p[1])))
}

/// The part of a `size` frame read for regions `a` and `b`: around both, with room for the motion (`speed` pixels a
/// frame) and the coarse levels' windows; None when nothing of it is in the frame.
fn roi(a: &[[f64; 2]], b: &[[f64; 2]], size: (usize, usize), speed: f64) -> Option<[usize; 4]> {
    let all: Vec<[f64; 2]> = a.iter().chain(b).copied().collect();
    let (x0, y0, x1, y1) = bbox(&all);
    let margin = 64.0 + 0.25 * (x1 - x0).max(y1 - y0) + 2.0 * speed;
    let (w, h) = (size.0 as f64, size.1 as f64);
    let (x0, y0) = ((x0 - margin).clamp(0.0, w), (y0 - margin).clamp(0.0, h));
    let (x1, y1) = ((x1 + margin).clamp(0.0, w), (y1 + margin).clamp(0.0, h));
    (x1 - x0 >= 32.0 && y1 - y0 >= 32.0).then(|| [x0 as usize, y0 as usize, x1.ceil() as usize - x0 as usize, y1.ceil() as usize - y0 as usize])
}

fn pyramid(frame: &Frame, [x, y, w, h]: [usize; 4]) -> Pyramid {
    let (fw, fh) = frame.size();
    let (w, h) = (w.min(fw - x), h.min(fh - y));
    Pyramid::new(frame.part(x, y, w, h), x, y, LEVELS)
}

/// Even-odd point in polygon.
fn in_polygon(poly: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    let mut j = poly.len().wrapping_sub(1);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// Position only: the median displacement, then the mean over the corners near it (within 3 MADs, at least
/// `INLIER`).
fn fit_translation(pairs: &[Feature]) -> Option<Aff> {
    if pairs.is_empty() {
        return None;
    }
    let d: Vec<[f64; 2]> = pairs.iter().map(|f| [f.at[0] - f.from[0], f.at[1] - f.from[1]]).collect();
    let m = [median(&mut d.iter().map(|v| v[0]).collect::<Vec<_>>()), median(&mut d.iter().map(|v| v[1]).collect::<Vec<_>>())];
    let mut res: Vec<f64> = d.iter().map(|v| (v[0] - m[0]).hypot(v[1] - m[1])).collect();
    let tol = (3.0 * 1.4826 * median(&mut res.clone())).max(INLIER);
    res.iter_mut().for_each(|r| *r = if *r <= tol { 1.0 } else { 0.0 });
    let n: f64 = res.iter().sum();
    let mean = |k: usize| d.iter().zip(&res).map(|(v, w)| v[k] * w).sum::<f64>() / n;
    (n > 0.0).then(|| Aff::translate(mean(0), mean(1)))
}

/// The least-squares similarity (x' = a x - b y + tx, y' = b x + a y + ty) taking `from` onto `at` over `pairs`.
fn ls_similarity(pairs: &[&Feature]) -> Option<Aff> {
    let n = pairs.len() as f64;
    if n < 2.0 {
        return None;
    }
    let mean = |f: &dyn Fn(&Feature) -> [f64; 2]| {
        let s = pairs.iter().fold([0.0, 0.0], |s, p| [s[0] + f(p)[0], s[1] + f(p)[1]]);
        [s[0] / n, s[1] / n]
    };
    let (mf, mt) = (mean(&|p| p.from), mean(&|p| p.at));
    let (mut sxx, mut sxy, mut srr) = (0.0, 0.0, 0.0);
    for p in pairs {
        let (r, q) = ([p.from[0] - mf[0], p.from[1] - mf[1]], [p.at[0] - mt[0], p.at[1] - mt[1]]);
        sxx += r[0] * q[0] + r[1] * q[1];
        sxy += r[0] * q[1] - r[1] * q[0];
        srr += r[0] * r[0] + r[1] * r[1];
    }
    if srr < 1e-9 {
        return None;
    }
    let (a, b) = (sxx / srr, sxy / srr);
    Some(Aff { a, b: -b, c: b, d: a, tx: mt[0] - (a * mf[0] - b * mf[1]), ty: mt[1] - (b * mf[0] + a * mf[1]) })
}

fn residual(m: &Aff, f: &Feature) -> f64 {
    let p = m.apply(f.from);
    (p[0] - f.at[0]).hypot(p[1] - f.at[1])
}

/// Position, scale and rotation: the 2-point RANSAC model with the most corners within `INLIER`, refined by least
/// squares over them twice. Deterministic (a fixed xorshift sequence).
fn fit_similarity(pairs: &[Feature]) -> Option<Aff> {
    if pairs.len() < 3 {
        return None;
    }
    let mut rng = 0x9e37_79b9_7f4a_7c15u64 ^ pairs.len() as u64;
    let mut next = |n: usize| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng % n as u64) as usize
    };
    let mut best: Option<(usize, Aff)> = None;
    for _ in 0..80 {
        let (i, j) = (next(pairs.len()), next(pairs.len()));
        let (p, q) = (&pairs[i], &pairs[j]);
        if i == j || (p.from[0] - q.from[0]).hypot(p.from[1] - q.from[1]) < 8.0 {
            continue;
        }
        let Some(m) = ls_similarity(&[p, q]) else { continue };
        let n = pairs.iter().filter(|f| residual(&m, f) <= INLIER).count();
        if best.is_none_or(|b| n > b.0) {
            best = Some((n, m));
        }
    }
    let mut m = best?.1;
    for _ in 0..2 {
        let inliers: Vec<&Feature> = pairs.iter().filter(|f| residual(&m, f) <= INLIER).collect();
        m = ls_similarity(&inliers).unwrap_or(m);
    }
    Some(m)
}

#[cfg(test)]
mod tests;
