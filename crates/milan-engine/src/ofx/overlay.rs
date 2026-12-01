//! 10.24: OFX overlays on the Video Preview. An OFX plug-in's overlay interact runs in its plug-in host
//! (`milan-plugin-host::interact`); what it draws comes back as OFX 1.5 draw suite calls (`DrawCmd`, canonical
//! coordinates) for the preview to paint over the frame, and the preview's pen and key events go to it. Requests run
//! on a thread of their own, in order (the preview never waits for a plug-in): `post` queues one, `shown` gives the
//! last drawing. What the plug-in sets while handling a pen or key event comes back through `take_edits` as the user's
//! edit, one gesture (pen down to pen up) one undo step, keyed at the frame's time when the parameter animates.
//!
//! A parameter's own interact (`kOfxParamPropInteractV1`, or a parametric parameter's background) goes the same way,
//! drawn in the FX window: `post_param` and `shown_param`, by the FX and the parameter's name.
use super::*;
use std::collections::VecDeque;
use std::sync::Condvar;
pub use proto::{DrawCmd, Drawing, OverlayOp, OverlayView, PenPhase};

/// What an overlay is shown for: the FX (as the project holds it), its own time `at` (seconds: event-relative for an
/// event FX), the size of the picture it works on (an event FX: its media's; a track or output FX: the project's).
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub fx: Fx,
    pub at: f64,
    pub size: (u32, u32),
    pub fps: f64,
    pub par: f64,
}

/// The last drawing of an instance, what it was drawn for (`post`'s key), and why it failed if it did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub drawing: Drawing,
    pub key: u64,
    pub error: Option<String>,
}

struct Job {
    target: Target,
    /// The parameter whose interact this is; "" for the overlay.
    param: String,
    view: OverlayView,
    op: OverlayOp,
    key: u64,
    gesture: u64,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// By (FX id, parameter: "" for the overlay).
    shown: HashMap<(String, String), Arc<Shown>>,
    running: bool,
    started: bool,
    wake: Option<crate::Repaint>,
}

static QUEUE: LazyLock<(Mutex<Queue>, Condvar)> = LazyLock::new(Default::default);
/// The pen gesture under way (a pen down starts the next).
static GESTURE: AtomicU64 = AtomicU64::new(0);

/// Queue `op` for the overlay of `target.fx`, drawn in `view`; `key` names what the drawing will show (the preview
/// asks again when it changes). A draw replaces a draw of the same instance still waiting.
pub fn post(wake: Option<&crate::Repaint>, target: Target, view: OverlayView, op: OverlayOp, key: u64) {
    post_param(wake, target, "", view, op, key);
}

/// `post` for the interact of parameter `param` of `target.fx` ("" its overlay).
pub fn post_param(wake: Option<&crate::Repaint>, target: Target, param: &str, view: OverlayView, op: OverlayOp, key: u64) {
    let gesture = match op {
        OverlayOp::Pen { phase: PenPhase::Down, .. } => GESTURE.fetch_add(1, Ordering::Relaxed) + 1,
        _ => GESTURE.load(Ordering::Relaxed),
    };
    let (m, cv) = &*QUEUE;
    let mut q = lock(m);
    if op == OverlayOp::Draw {
        q.jobs.retain(|j| !(j.op == OverlayOp::Draw && j.target.fx.id == target.fx.id && j.param == param));
    }
    q.jobs.push_back(Job { target, param: param.to_string(), view, op, key, gesture });
    if let Some(w) = wake {
        q.wake = Some(w.clone());
    }
    if !q.started {
        q.started = std::thread::Builder::new().name("milan-ofx-overlay".into()).spawn(worker).is_ok();
    }
    cv.notify_all();
}

/// The last drawing of instance `fx_id`'s overlay.
pub fn shown(fx_id: &str) -> Option<Arc<Shown>> {
    shown_param(fx_id, "")
}

/// The last drawing of the interact of parameter `param` of instance `fx_id` ("" its overlay).
pub fn shown_param(fx_id: &str, param: &str) -> Option<Arc<Shown>> {
    lock(&QUEUE.0).shown.get(&(fx_id.to_string(), param.to_string())).cloned()
}

/// Forget instance `fx_id`'s overlay drawing (its FX went away, or the preview no longer shows it).
pub fn forget(fx_id: &str) {
    lock(&QUEUE.0).shown.remove(&(fx_id.to_string(), String::new()));
}

/// A request is waiting or running (the screenshot harness waits for it).
pub fn busy() -> bool {
    let q = lock(&QUEUE.0);
    !q.jobs.is_empty() || q.running
}

/// Every queued request has run (tests): false if `timeout` passed first.
pub fn settle(timeout: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + timeout;
    let (m, cv) = &*QUEUE;
    let mut q = lock(m);
    while !q.jobs.is_empty() || q.running {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        q = cv.wait_timeout(q, left).map(|r| r.0).unwrap_or_else(|p| p.into_inner().0);
    }
    true
}

fn worker() {
    let (m, cv) = &*QUEUE;
    loop {
        let job = {
            let mut q = lock(m);
            loop {
                if let Some(j) = q.jobs.pop_front() {
                    q.running = true;
                    break j;
                }
                q = cv.wait(q).unwrap_or_else(|p| p.into_inner());
            }
        };
        let id = (job.target.fx.id.clone(), job.param.clone());
        let shown = match run(&job) {
            Ok(drawing) => Shown { drawing, key: job.key, error: None },
            Err(why) => Shown { key: job.key, error: Some(why), ..Default::default() },
        };
        let wake = {
            let mut q = lock(m);
            q.shown.insert(id, Arc::new(shown));
            q.running = false;
            q.wake.clone()
        };
        cv.notify_all();
        GEN.fetch_add(1, Ordering::Relaxed);
        if let Some(w) = wake {
            w.request_repaint();
        }
    }
}

/// One request in the plug-in's host. A crash or hang bypasses the plug-in, as a frame's would.
fn run(job: &Job) -> Result<Drawing, String> {
    let t = &job.target;
    let p = find(&t.fx.plugin).ok_or("the plug-in does not run")?;
    let has = if job.param.is_empty() {
        p.desc.overlay > 0
    } else {
        p.desc.params.iter().any(|d| d.name == job.param && (d.interact.is_some() || d.parametric.as_ref().is_some_and(|c| c.background)))
    };
    if !has {
        return Err(if job.param.is_empty() { "the plug-in has no overlay".into() } else { format!("\"{}\" has no interact", job.param) });
    }
    if let Some(why) = failure(&t.fx.plugin) {
        return Err(why);
    }
    let mut e = crate::plugins::eval(&t.fx, t.at).ok_or("the plug-in does not run")?;
    add_frame_vals(&mut e, &t.fx.id, restored(&t.fx), t.at, t.size.1 as f64, t.fps, t.par);
    add_curves(&mut e, &t.fx);
    let r = request(&p, &e, [t.size.0.max(1) as usize, t.size.1.max(1) as usize]);
    let instance = r.instance.clone();
    let req = if job.param.is_empty() {
        Req::Overlay(r, job.view.clone(), job.op.clone())
    } else {
        Req::ParamInteract(r, job.param.clone(), job.view.clone(), job.op.clone())
    };
    match with_host(&p.binary, |conn| conn.request(&req, Some(client::render_timeout()))) {
        Ok(mut o) => {
            let drawing = o.overlay.take().unwrap_or_default();
            // A new instance's starting values go in as any instance's; what the plug-in set after is the user's.
            let edits = if o.initial { Vec::new() } else { std::mem::take(&mut o.edits) };
            absorb(&p, &instance, o, false);
            if !edits.is_empty() {
                lock(&EDITS).push(Edit {
                    instance,
                    plugin: p.info.id.to_string(),
                    edits,
                    initial: false,
                    by_user: true,
                    gesture: job.gesture,
                    at: Some((t.at, t.fps)),
                });
            }
            Ok(drawing)
        }
        Err(why) => {
            if why.contains("crashed") || why.contains("did not answer") {
                fail(&p, why.clone());
            }
            Err(why)
        }
    }
}

/// Write an overlay's edits into `fx`: a parameter that animates gets a key at `at` (its FX time, seconds; within half
/// a frame of a key, that key), any other its one value. True when `fx` changed.
pub fn apply_edits_keyed(fx: &mut Fx, edits: &[(String, PVal)], (at, fps): (f64, f64)) -> bool {
    let Some(p) = find(&fx.plugin) else { return false };
    let mut changed = false;
    let num = |fx: &mut Fx, key: String, v: f64| -> bool {
        let v = v as f32;
        let kf = fx.params.entry(key).or_default();
        let animates = kf.keys.len() > 1 || kf.keys.iter().any(|k| k.t != 0.0);
        if animates {
            if kf.at(at) == v {
                return false;
            }
            kf.set_key(at, v, Curve::Smooth, fps);
        } else if kf.keys.first().is_none_or(|k| k.v != v) {
            *kf = Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Curve::Linear }] };
        } else {
            return false;
        }
        true
    };
    for (name, v) in edits {
        let Some(d) = p.desc.params.iter().find(|d| d.name == *name && !is_progress(&p.desc, d)) else { continue };
        match (d.kind.as_str(), v) {
            ("Double" | "Integer" | "Boolean" | "Choice", PVal::N(x)) if !x.is_empty() => changed |= num(fx, name.clone(), x[0]),
            ("Double2D" | "Double3D" | "Integer2D" | "Integer3D", PVal::N(x)) => {
                for ((k, _), v) in XYZ.iter().zip(x) {
                    changed |= num(fx, format!("{name}.{k}"), *v);
                }
            }
            ("RGB" | "RGBA", PVal::N(x)) => {
                for (k, v) in ["r", "g", "b", "a"].iter().zip(x) {
                    changed |= num(fx, format!("{name}.{k}"), *v);
                }
            }
            ("String" | "Custom", PVal::S(s)) if fx.text.get(name) != Some(s) => {
                fx.text.insert(name.clone(), s.clone());
                changed = true;
            }
            // Curves: a whole-curve key at `at` when they are keyed.
            ("Parametric", PVal::S(s)) => {
                let keyed = fx.text.get(name).is_some_and(|t| parametric::is_keyed(t));
                changed |= set_curves(fx, name, proto::parse_curves(s, curve_dim(d)), keyed.then_some(at), fps);
            }
            _ => {}
        }
    }
    changed
}

/// A pen event at `canonical` (the picture's coordinates) and `viewport` (screen points from the frame's bottom left).
pub fn pen(phase: PenPhase, canonical: [f64; 2], viewport: [f64; 2]) -> OverlayOp {
    OverlayOp::Pen {
        phase,
        x: canonical[0],
        y: canonical[1],
        vx: viewport[0],
        vy: viewport[1],
        pressure: if phase == PenPhase::Up { 0.0 } else { 1.0 },
    }
}
