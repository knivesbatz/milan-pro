//! 10.24: the on-screen controls of an OFX plug-in (its overlay interact) on the Video Preview, as VEGAS shows them for
//! the FX selected in the FX window. The plug-in draws in its host through the OFX 1.5 draw suite (`engine::ofx::overlay`);
//! its calls come back in the picture's canonical coordinates and are painted here over the frame, through the event's
//! Pan/Crop and the track's Track Motion. Pen drags and keys over the frame go to the plug-in; what it changes comes
//! back as its edits (one undo step per drag, keyed at the cursor when the parameter animates).
use eframe::egui::*;
use std::hash::{Hash, Hasher};
use crate::engine::composite::Affine;
use crate::engine::ofx::overlay::{self, DrawCmd, OverlayOp, OverlayView, PenPhase, Target};
use crate::project::{Fx, Project};

/// What the Video Preview remembers of the overlay between frames.
#[derive(Default)]
pub struct OverlayUi {
    /// What the last draw asked for was made from (it is asked again when this changes).
    posted: u64,
    /// The pen is down on the overlay (since its pen down).
    pen: Option<Pos2>,
    /// Where the overlay was last drawn: the frame, and its canonical-to-screen map (tests drive the pen with it).
    #[cfg(test)]
    pub last: Option<(Rect, Affine)>,
}

/// One thing to paint: the draw suite's calls in screen points.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// A polyline (`closed`: a loop) with its stroke, dashed (dash, gap) or solid.
    Line {
        pts: Vec<Pos2>,
        closed: bool,
        stroke: Stroke,
        dash: Option<(f32, f32)>,
    },
    /// A filled (convex) polygon: a draw suite rectangle or polygon.
    Fill {
        pts: Vec<Pos2>,
        color: Color32,
    },
    Text {
        at: Pos2,
        anchor: Align2,
        text: String,
        color: Color32,
    },
}

fn colour([r, g, b, a]: [f32; 4]) -> Color32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c(r), c(g), c(b), c(a))
}

/// The dash and gap (points) of an `OfxDrawLineStipplePattern`; None: solid.
fn dash(pattern: u8) -> Option<(f32, f32)> {
    match pattern {
        1 => Some((1.5, 3.0)),
        2 => Some((6.0, 4.0)),
        3 => Some((4.0, 4.0)),
        4 => Some((7.0, 3.0)),
        _ => None,
    }
}

/// The text anchor of `OfxDrawTextAlignment` flags (OFX's y points up; the anchor is on screen).
fn anchor(align: i32) -> Align2 {
    let h = match align & 3 {
        1 => Align::Min,
        2 => Align::Max,
        _ => Align::Center,
    };
    let v = match align & (4 | 8 | 16) {
        4 => Align::Min,
        8 | 16 => Align::Max,
        _ => Align::Center,
    };
    Align2([h, v])
}

/// Translate an overlay's draw suite calls into paints: `to_screen` maps a canonical point to the screen. Lines, line
/// strips and loops and ellipses (through their bounding box's corners) are stroked at the current colour, line width
/// and stipple; rectangles (two corners) and polygons are filled; text is anchored as its alignment says.
pub fn translate(cmds: &[DrawCmd], to_screen: &dyn Fn([f64; 2]) -> Pos2) -> Vec<Paint> {
    let (mut color, mut width, mut stipple) = (Color32::WHITE, 1.0f32, 0u8);
    let mut out = Vec::new();
    for c in cmds {
        match c {
            DrawCmd::Colour(c) => color = colour(*c),
            DrawCmd::Width(w) => width = w.max(0.0),
            DrawCmd::Stipple(s) => stipple = *s,
            DrawCmd::Shape { kind, pts } => {
                let line = |pts: Vec<Pos2>, closed: bool| Paint::Line { pts, closed, stroke: Stroke::new(width, color), dash: dash(stipple) };
                let screen: Vec<Pos2> = pts.iter().map(|p| to_screen(*p)).collect();
                match kind {
                    0 => out.extend(screen.chunks_exact(2).map(|p| line(p.to_vec(), false))),
                    1 | 2 if screen.len() >= 2 => out.push(line(screen, *kind == 2)),
                    3 if pts.len() >= 2 => {
                        let (a, b) = (pts[0], pts[1]);
                        let corners = [[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]].map(to_screen).to_vec();
                        out.push(Paint::Fill { pts: corners, color });
                    }
                    4 if screen.len() >= 3 => out.push(Paint::Fill { pts: screen, color }),
                    5 if pts.len() >= 2 => {
                        let (c, r) = (
                            [(pts[0][0] + pts[1][0]) / 2.0, (pts[0][1] + pts[1][1]) / 2.0],
                            [(pts[1][0] - pts[0][0]).abs() / 2.0, (pts[1][1] - pts[0][1]).abs() / 2.0],
                        );
                        let ring = (0..48)
                            .map(|i| {
                                let a = i as f64 / 48.0 * std::f64::consts::TAU;
                                to_screen([c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin()])
                            })
                            .collect();
                        out.push(line(ring, true));
                    }
                    _ => {}
                }
            }
            DrawCmd::Text { text, at, align } => out.push(Paint::Text { at: to_screen(*at), anchor: anchor(*align), text: text.clone(), color }),
        }
    }
    out
}

/// Paint `paints` with `p`.
pub fn paint(p: &Painter, paints: &[Paint]) {
    for x in paints {
        match x {
            Paint::Line { pts, closed, stroke, dash } => {
                let mut pts = pts.clone();
                if *closed {
                    if let Some(&first) = pts.first() {
                        pts.push(first);
                    }
                }
                match dash {
                    Some((d, g)) => {
                        p.extend(Shape::dashed_line(&pts, *stroke, *d, *g));
                    }
                    None => {
                        p.add(Shape::line(pts, *stroke));
                    }
                }
            }
            Paint::Fill { pts, color } => {
                p.add(Shape::convex_polygon(pts.clone(), *color, Stroke::NONE));
            }
            Paint::Text { at, anchor, text, color } => {
                p.text(*at, *anchor, text, FontId::proportional(12.0), *color);
            }
        }
    }
}

/// Where FX `fx` is on the cursor's frame of `project`: its overlay's target, and the map from its canonical
/// coordinates (origin bottom left) to the frame's normalised coordinates (0..1, origin top left). None when the FX is
/// not on that frame (an event FX away from its event) or the output is rotated.
pub fn place(project: &Project, fx: &Fx) -> Option<(Target, Affine)> {
    use crate::engine::plan;
    let s = &project.settings;
    if s.rotation % 360 != 0 {
        return None;
    }
    let vp = plan::compile(project);
    let fp = plan::frame_plan_alone(&vp, plan::frame_at(project.timeline.cursor_position, vp.fps), 0.0);
    let at = crate::engine::composite::placed(&fp, &fx.id, (vp.w, vp.h))?;
    let par = if s.par > 0.0 { s.par } else { 1.0 };
    let (cw, ch) = (at.size[0] as f64 * par, at.size[1].max(1) as f64);
    // Canonical to the picture's normalised coordinates, then to the frame's.
    let to_frame = Affine { a: 1.0 / cw.max(1.0), b: 0.0, c: 0.0, d: -1.0 / ch, tx: 0.0, ty: 1.0 }.then(at.to_frame);
    Some((Target { fx: fx.clone(), at: at.at, size: (at.size[0], at.size[1]), fps: vp.fps, par }, to_frame))
}

/// The OFX key symbol of an egui key (ofxKeySyms.h: X11 keysyms), and the text it types.
pub(super) fn keysym(k: Key, shift: bool) -> Option<(i32, String)> {
    let named = |sym: i32| Some((sym, String::new()));
    match k {
        Key::Escape => named(0xff1b),
        Key::Enter => named(0xff0d),
        Key::Tab => named(0xff09),
        Key::Backspace => named(0xff08),
        Key::Delete => named(0xffff),
        Key::ArrowLeft => named(0xff51),
        Key::ArrowUp => named(0xff52),
        Key::ArrowRight => named(0xff53),
        Key::ArrowDown => named(0xff54),
        Key::Home => named(0xff50),
        Key::End => named(0xff57),
        Key::PageUp => named(0xff55),
        Key::PageDown => named(0xff56),
        Key::Space => Some((0x20, " ".into())),
        _ => {
            let name = k.name();
            let c = name.chars().next().filter(|_| name.chars().count() == 1)?;
            let c = if shift { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
            Some((c as i32, c.to_string()))
        }
    }
}

/// Draw the overlay of `fx` over `frame` (the Video Preview's picture) and, when `input`, send it the pen and the keys
/// over the frame. `bg`: the preview's surround.
pub fn show(ui: &mut Ui, project: &Project, frame: Rect, fx: &Fx, state: &mut OverlayUi, input: bool, bg: Color32) {
    let Some((target, to_frame)) = place(project, fx) else {
        overlay::forget(&fx.id);
        state.pen = None;
        return;
    };
    // Canonical to screen points.
    let to_screen =
        to_frame.then(Affine::scale(frame.width() as f64, frame.height() as f64)).then(Affine::translate(frame.min.x as f64, frame.min.y as f64));
    #[cfg(test)]
    {
        state.last = Some((frame, to_screen));
    }
    let Some(from_screen) = to_screen.inverse() else { return };
    let sx = to_screen.a.hypot(to_screen.c).max(1e-9);
    let sy = to_screen.b.hypot(to_screen.d).max(1e-9);
    let view = OverlayView {
        pixel_scale: [1.0 / sx, 1.0 / sy],
        viewport: [frame.width() as f64, frame.height() as f64],
        background: [bg.r(), bg.g(), bg.b()].map(|v| v as f64 / 255.0),
    };
    let wake = crate::repaint(ui.ctx());
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?} {} {:?}", target.fx, target.at, view).hash(&mut h);
        h.finish()
    };
    if state.posted != key {
        overlay::post(Some(&wake), target.clone(), view.clone(), OverlayOp::Draw, key);
        state.posted = key;
    }
    if let Some(s) = overlay::shown(&fx.id) {
        let map = |p: [f64; 2]| {
            let (x, y) = to_screen.apply(p[0], p[1]);
            pos2(x as f32, y as f32)
        };
        paint(&ui.painter().with_clip_rect(frame.intersect(ui.clip_rect())), &translate(&s.drawing.cmds, &map));
    }
    if !input {
        return;
    }
    let resp = ui.interact(frame, ui.id().with("ofx_overlay"), Sense::drag());
    let pen = |phase: PenPhase, at: Pos2| {
        let (cx, cy) = from_screen.apply(at.x as f64, at.y as f64);
        overlay::pen(phase, [cx, cy], [(at.x - frame.min.x) as f64, (frame.max.y - at.y) as f64])
    };
    let post = |op: OverlayOp| overlay::post(Some(&wake), target.clone(), view.clone(), op, key);
    if resp.drag_started() {
        if let Some(at) = resp.interact_pointer_pos() {
            post(pen(PenPhase::Down, at));
            state.pen = Some(at);
        }
    }
    if let (Some(last), Some(at)) = (state.pen, resp.interact_pointer_pos()) {
        if resp.dragged() && at != last {
            post(pen(PenPhase::Motion, at));
            state.pen = Some(at);
        }
    }
    if resp.drag_stopped() {
        if let Some(at) = state.pen.take() {
            post(pen(PenPhase::Up, resp.interact_pointer_pos().unwrap_or(at)));
        }
    }
    if resp.hovered() {
        let keys: Vec<(Key, bool, bool, bool)> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::Key { key, pressed, repeat, modifiers, .. } => Some((*key, *pressed, *repeat, modifiers.shift)),
                    _ => None,
                })
                .collect()
        });
        for (k, down, repeat, shift) in keys {
            if let Some((sym, text)) = keysym(k, shift) {
                post(OverlayOp::Key { down, repeat, sym, text });
            }
        }
    }
}

/// The FX window's note for an OFX plug-in with an overlay: where its controls are, or why they cannot show.
pub fn note(fx: &Fx) -> Option<String> {
    let kind = crate::engine::ofx::overlay_kind(&fx.plugin);
    if kind == 0 {
        return None;
    }
    let s = overlay::shown(&fx.id);
    Some(match s {
        Some(s) if s.error.is_none() && !s.drawing.draw_suite && kind == 1 => {
            "This plug-in draws its on-screen controls with OpenGL, which Milan Pro cannot show: set its values here.".into()
        }
        _ => "Its on-screen controls are in the Video Preview while it is selected here.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10.24: the draw suite's calls become the painter's: colours, widths, stipples, lines in pairs, loops, filled
    /// rectangles, ellipses through their box, text anchored by its alignment, all through the canonical-to-screen map
    /// (here y up, doubled, offset).
    #[test]
    fn draw_calls_translate_to_paints() {
        let map = |p: [f64; 2]| pos2(10.0 + 2.0 * p[0] as f32, 100.0 - 2.0 * p[1] as f32);
        let cmds = [
            DrawCmd::Colour([1.0, 0.5, 0.0, 1.0]),
            DrawCmd::Width(2.0),
            DrawCmd::Shape { kind: 0, pts: vec![[0.0, 0.0], [10.0, 0.0], [5.0, -5.0], [5.0, 5.0]] },
            DrawCmd::Stipple(2),
            DrawCmd::Shape { kind: 2, pts: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]] },
            DrawCmd::Stipple(0),
            DrawCmd::Shape { kind: 3, pts: vec![[0.0, 0.0], [4.0, 2.0]] },
            DrawCmd::Shape { kind: 5, pts: vec![[-1.0, -1.0], [1.0, 1.0]] },
            DrawCmd::Text { text: "Center".into(), at: [3.0, 4.0], align: 1 | 8 },
        ];
        let p = translate(&cmds, &map);
        let orange = Color32::from_rgb(255, 128, 0);
        let solid = Stroke::new(2.0_f32, orange);
        assert_eq!(p[0], Paint::Line { pts: vec![pos2(10.0, 100.0), pos2(30.0, 100.0)], closed: false, stroke: solid, dash: None });
        assert_eq!(p[1], Paint::Line { pts: vec![pos2(20.0, 110.0), pos2(20.0, 90.0)], closed: false, stroke: solid, dash: None });
        assert_eq!(
            p[2],
            Paint::Line { pts: vec![pos2(10.0, 100.0), pos2(12.0, 100.0), pos2(12.0, 98.0)], closed: true, stroke: solid, dash: Some((6.0, 4.0)) }
        );
        assert_eq!(p[3], Paint::Fill { pts: vec![pos2(10.0, 100.0), pos2(18.0, 100.0), pos2(18.0, 96.0), pos2(10.0, 96.0)], color: orange });
        let Paint::Line { pts, closed: true, .. } = &p[4] else { panic!("an ellipse is a loop: {:?}", p[4]) };
        assert!(pts.len() == 48 && pts.iter().all(|q| (((q.x - 10.0).powi(2) + (q.y - 100.0).powi(2)).sqrt() - 2.0).abs() < 1e-3));
        assert_eq!(p[5], Paint::Text { at: pos2(16.0, 92.0), anchor: Align2::LEFT_BOTTOM, text: "Center".into(), color: orange });
        assert_eq!(p.len(), 6);
        assert_eq!((anchor(3), anchor(2 | 4), anchor(1 | 4 | 16)), (Align2::CENTER_CENTER, Align2::RIGHT_TOP, Align2::LEFT_CENTER));
        assert_eq!(keysym(Key::A, false), Some((0x61, "a".into())));
        assert_eq!(keysym(Key::ArrowLeft, false).map(|k| k.0), Some(0xff51));
    }
}
