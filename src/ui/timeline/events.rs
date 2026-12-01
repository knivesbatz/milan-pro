//! Events on the lanes (§5.9.4): a gradient header bar with the name and buttons over the track-colour body;
//! filmstrip thumbnails, waveforms, fade curves and handles, selection outline.
use eframe::egui::*;
use crate::audio::PEAKS_PER_SEC;
use crate::edit;
use crate::project::Clip;
use crate::ui::icons::Icon;
use crate::ui::theme::Theme;

pub(super) struct Ev<'a> {
    /// Whole event, [start, end] × [lane top + 1, lane bottom − 2]; may extend past the visible lanes.
    pub rect: Rect,
    pub clip: &'a Clip,
    pub color: Color32,
    pub is_video: bool,
    pub still: bool,
    /// Source width / height for the filmstrip.
    pub aspect: f32,
    pub selected: bool,
    pub hovered: bool,
    /// Auto Ripple is on: the selected outline is red.
    pub ripple: bool,
    /// Level handle height (gain amplitude or opacity, 0..=1); None when hidden.
    pub level: Option<f32>,
    /// Muted track or event: drawn at 50 % over the lane.
    pub dim: bool,
    /// The event's media is generated: it gets the Generated Media button.
    pub generated: bool,
    pub pps: f64,
    pub fps: f64,
    /// Waveform vertical zoom (1 = full scale).
    pub wave_zoom: f32,
    /// The media length a looping event repeats (`edit::loop_len`): wraps the pictures and waveform, notches the edge.
    pub loop_len: Option<f64>,
    /// Where the media starts in its file (a subclip's start): waveform peaks are the file's.
    pub offset: f64,
    /// An empty event (no media): drawn hatched.
    pub empty: bool,
    /// R45b: its media is offline (the file is missing, or never read): hatched with "Media Offline" on it.
    pub offline: bool,
    /// R18a: View › Event Media Markers: the media's markers as (timeline time, name), and Show Marker Labels.
    pub marks: Vec<(f64, String)>,
    /// A WAV file's media regions (`MediaItem::regions`), shown with the markers: each start (with its name) and
    /// end (no name) as (timeline time, name), drawn in the region colour.
    pub regions: Vec<(f64, String)>,
    pub labels: bool,
    /// VEGAS's out-of-sync offset ("+0;05"): how far the event plays late (or early) against the other half of its
    /// A/V pair (`edit::sync_offset`); None while they are in step.
    pub sync_off: Option<String>,
    /// R58: the sync link mark: the event moves sync-linked children (Parent) or is linked to a parent (Child).
    pub link: Option<edit::SyncLinkMark>,
    /// View › Event Length: the event's length, shown in its lower right corner.
    pub length: Option<String>,
}

/// R18a: where media `m`'s markers (seconds into its file; 14.14: with its scene changes) show in event `c`, on each
/// pass of a looping event.
// shortcut: placed at the event's plain rate, so a Velocity envelope moves them off; integrate it if users ask.
pub(super) fn media_marks(c: &Clip, m: &crate::project::MediaItem) -> Vec<(f64, String)> {
    m.media_markers().into_iter().flat_map(|(at, name)| places(c, m, at).into_iter().map(move |t| (t, name.clone()))).collect()
}

/// Where media `m`'s regions start (with their names) and end (no name) in event `c`, as `media_marks` places markers.
pub(super) fn media_region_marks(c: &Clip, m: &crate::project::MediaItem) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for (a, b, name) in &m.regions {
        out.extend(places(c, m, *a).into_iter().map(|t| (t, name.clone())));
        out.extend(places(c, m, *b).into_iter().map(|t| (t, String::new())));
    }
    out
}

/// The timeline times inside event `c` where it plays its media `m`'s file time `at`, on each pass of a loop.
fn places(c: &Clip, m: &crate::project::MediaItem, at: f64) -> Vec<f64> {
    let (rate, end) = (c.rate.max(1e-9), c.position + c.duration);
    let len = edit::loop_len(c, m);
    let s = at - m.file_time(0.0);
    let mut out = Vec::new();
    if s < 0.0 || (m.duration > 0.0 && s > m.duration) {
        return out;
    }
    for pass in 0.. {
        let s = s + pass as f64 * len.unwrap_or(0.0);
        let d = (s - c.in_point) / rate;
        let t = if c.reverse { end - d } else { c.position + d };
        if d >= 0.0 && t >= c.position && t <= end {
            out.push(t);
        }
        if len.is_none() || d > c.duration || pass > 10_000 {
            break;
        }
    }
    out
}

/// VEGAS's out-of-sync offset of event `id`: how far it is out of step with the other half of its A/V pair (a group
/// mate playing the same media, `edit::sync_offset`) in the ruler's short timecode, signed ("+0;05" plays late, "-1;02"
/// early); None within half a frame.
pub(super) fn sync_tag(project: &crate::project::Project, c: &Clip, fps: f64) -> Option<String> {
    if c.group.is_none() || c.media_id.is_none() {
        return None;
    }
    let off = edit::sync_offset(project, &c.id)?;
    let fps = if fps > 0.0 { fps } else { 30.0 };
    if off.abs() < 0.5 / fps {
        return None;
    }
    Some(format!("{}{}", if off > 0.0 { "+" } else { "-" }, super::ruler::short_tc(off.abs(), fps)))
}

impl Ev<'_> {
    /// Source time at timeline time `t`, wrapped into the media when the event loops.
    fn src(&self, t: f64) -> f64 {
        let s = edit::src_time(self.clip, t);
        self.loop_len.map_or(s, |l| edit::loop_time(s, l))
    }
}

fn mul(c: Color32, k: f32) -> Color32 {
    let f = |v: u8| (v as f32 * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// Header bar height (16 px): 16 px under 40 px events too, none under 24 px.
fn header_h(t: &Theme, h: f32) -> f32 {
    if h >= 40.0 {
        t.m.event_header_h
    } else if h >= 24.0 {
        16.0
    } else {
        0.0
    }
}

/// `wave`: peaks of the source (PEAKS_PER_SEC per second). `thumb(source time)`: a decoded thumbnail, if ready.
pub(super) fn paint_event(
    p: &Painter,
    t: &Theme,
    ev: &Ev,
    lane_bg: Color32,
    wave: Option<&[Vec<f32>]>,
    thumb: &mut dyn FnMut(f64) -> Option<TextureId>,
) {
    let r = ev.rect;
    let vis = r.intersect(p.clip_rect());
    if vis.width() <= 0.0 || vis.height() <= 0.0 {
        return;
    }
    let hh = header_h(t, r.height());
    let body = r.with_min_y(r.min.y + hh);
    p.rect_filled(r, 0.0, ev.color);

    if ev.is_video {
        paint_filmstrip(p, ev, body, thumb);
    } else if let Some(chans) = wave {
        // The waveform dark on the pastel event (Vegas 6).
        let ink = mul(ev.color, 0.45);
        // One lane per channel, stacked, each around its own centre line.
        let area = body.shrink2(vec2(0.0, 2.0));
        let lane_h = area.height() / chans.len() as f32;
        for (k, peaks) in chans.iter().enumerate() {
            let lane = Rect::from_x_y_ranges(area.x_range(), Rangef::new(area.min.y + lane_h * k as f32, area.min.y + lane_h * (k + 1) as f32));
            if chans.len() > 1 {
                let line = Rect::from_x_y_ranges(lane.x_range(), Rangef::new(lane.center().y.round(), lane.center().y.round() + 1.0));
                p.rect_filled(line.intersect(p.clip_rect()), 0.0, mul(ev.color, 0.75));
            }
            paint_wave(p, ev, lane.shrink2(vec2(0.0, 1.0)), peaks, ink);
        }
    }
    if ev.empty {
        paint_hatch(p, r, mul(ev.color, 0.7));
    }
    if ev.offline {
        paint_offline(p, t, body, ev.color);
    }
    if ev.clip.adjustment {
        paint_adjustment(p, r, ev.color);
    }
    paint_notches(p, ev, lane_bg);
    paint_media_marks(p, t, ev);
    paint_length(p, t, ev, body);
    paint_sync_offset(p, ev, body);
    paint_sync_link(p, ev, body);
    paint_snap_offset(p, t, ev, body);
    if r.width() >= 3.0 {
        p.rect_filled(Rect::from_x_y_ranges(r.x_range(), Rangef::new(r.max.y - 1.0, r.max.y)), 0.0, mul(ev.color, 0.73));
    }
    paint_fades(p, t, ev, body);

    if hh > 0.0 {
        paint_header(p, t, ev, Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + hh)));
    }
    if ev.hovered {
        paint_handles(p, t, ev, body);
    }
    paint_level(p, t, ev);
    if ev.selected {
        let c = if ev.ripple { t.event_selected_border_ripple } else { t.event_selected_border };
        p.rect_stroke(r, 0.0, Stroke::new(2.0_f32, c), StrokeKind::Inside);
    }
    if ev.dim {
        p.rect_filled(r, 0.0, lane_bg.gamma_multiply(0.5));
    }
}

/// R18a: media markers: a line down the event in the marker colour, with the name beside it at the top when labels are
/// on (as VEGAS draws them).
fn paint_media_marks(p: &Painter, t: &Theme, ev: &Ev) {
    let r = ev.rect;
    let pm = p.with_clip_rect(r.intersect(p.clip_rect()));
    let marks = ev.marks.iter().map(|(at, n)| (*at, n.as_str(), t.marker_flag, t.marker_text));
    let regions = ev.regions.iter().map(|(at, n)| (*at, n.as_str(), t.region_flag, t.region_text));
    for (at, name, flag, ink) in marks.chain(regions) {
        let x = (r.min.x as f64 + (at - ev.clip.position) * ev.pps).floor() as f32;
        pm.rect_filled(Rect::from_x_y_ranges(Rangef::new(x, x + 1.0), r.y_range()), 0.0, flag);
        if ev.labels && !name.is_empty() {
            let g = pm.layout_no_wrap(name.to_string(), t.font(10.0), ink);
            let y = r.max.y - g.size().y - 3.0;
            pm.rect_filled(Rect::from_min_size(pos2(x + 1.0, y), g.size() + vec2(4.0, 0.0)), 0.0, flag);
            pm.galley(pos2(x + 3.0, y), g, ink);
        }
    }
}

/// The out-of-sync offset (`Ev::sync_off`) in the body's upper left corner (clear of the marker labels along the
/// bottom), white on red as VEGAS draws it, when the event is wide and tall enough to hold it.
fn paint_sync_offset(p: &Painter, ev: &Ev, body: Rect) {
    let Some(text) = &ev.sync_off else { return };
    let g = p.layout_no_wrap(text.clone(), FontId::proportional(10.0), Color32::WHITE);
    let size = g.size() + vec2(6.0, 2.0);
    if body.width() < size.x + 8.0 || body.height() < size.y + 2.0 {
        return;
    }
    let r = Rect::from_min_size(body.min + vec2(2.0, 2.0), size);
    let pr = p.with_clip_rect(body.intersect(p.clip_rect()));
    pr.rect_filled(r, 2.0, Color32::from_rgb(200, 32, 32));
    pr.galley(r.min + vec2(3.0, 1.0), g, Color32::WHITE);
}

/// R58: the sync link mark in the body's upper right corner: a chain link on a dark tag, gold on a parent (it moves
/// its linked events) and white on a linked child. Assumption: VEGAS's own mark was not checked against VEGAS; this one
/// follows the out-of-sync tag's size and sits in the corner the tag leaves free.
fn paint_sync_link(p: &Painter, ev: &Ev, body: Rect) {
    let Some(mark) = ev.link else { return };
    let size = vec2(18.0, 12.0);
    if body.width() < size.x + 8.0 || body.height() < size.y + 4.0 {
        return;
    }
    let r = Rect::from_min_size(pos2(body.max.x - size.x - 2.0, body.min.y + 2.0), size);
    let pr = p.with_clip_rect(body.intersect(p.clip_rect()));
    pr.rect_filled(r, 2.0, Color32::from_black_alpha(150));
    let ink = match mark {
        edit::SyncLinkMark::Parent => Color32::from_rgb(255, 204, 64),
        edit::SyncLinkMark::Child => Color32::WHITE,
    };
    // Two rings of a chain, overlapping by a third.
    let c = r.center();
    for dx in [-2.5, 2.5] {
        let ring = Rect::from_center_size(c + vec2(dx, 0.0), vec2(8.0, 5.0));
        pr.rect_stroke(ring, 2.5, Stroke::new(1.5_f32, ink), StrokeKind::Middle);
    }
}

/// R16a: the snap offset (Edit Details › Snap Offset) as a dashed white line down the body under a small white triangle
/// at its top, outlined dark so it shows on any picture (Milan Pro's own: it shows where the event snaps besides its
/// edges).
fn paint_snap_offset(p: &Painter, _t: &Theme, ev: &Ev, body: Rect) {
    let Some(off) = edit::snap_offset(ev.clip) else { return };
    let x = (body.min.x as f64 + off * ev.pps).round() as f32 + 0.5;
    if x < body.min.x + 2.0 || x > body.max.x - 2.0 || body.height() < 8.0 {
        return;
    }
    let pr = p.with_clip_rect(body.intersect(p.clip_rect()));
    let (ink, edge) = (Color32::from_white_alpha(220), Color32::from_black_alpha(160));
    let (a, b) = (pos2(x, body.min.y + 6.0), pos2(x, body.max.y - 1.0));
    pr.line_segment([a + vec2(1.0, 0.0), b + vec2(1.0, 0.0)], Stroke::new(1.0_f32, edge));
    pr.extend(Shape::dashed_line(&[a, b], Stroke::new(1.0_f32, ink), 3.0, 3.0));
    let tri = vec![pos2(x - 5.0, body.min.y), pos2(x + 5.0, body.min.y), pos2(x, body.min.y + 6.0)];
    pr.add(Shape::convex_polygon(tri, ink, Stroke::new(1.0_f32, edge)));
}

/// View › Event Length: the length in the body's lower right corner, on a tag in the event's own darker colour, when
/// the event is wide and tall enough to hold it.
fn paint_length(p: &Painter, t: &Theme, ev: &Ev, body: Rect) {
    let Some(text) = &ev.length else { return };
    let g = p.layout_no_wrap(text.clone(), t.font(10.0), Color32::WHITE);
    let size = g.size() + vec2(6.0, 2.0);
    if body.width() < size.x + 8.0 || body.height() < size.y + 2.0 {
        return;
    }
    let r = Rect::from_min_size(body.max - size - vec2(2.0, 2.0), size);
    let pr = p.with_clip_rect(body.intersect(p.clip_rect()));
    pr.rect_filled(r, 2.0, mul(ev.color, 0.45));
    pr.galley(r.min + vec2(3.0, 1.0), g, Color32::WHITE);
}

/// Timeline times where a looping event's media wraps (its loop notches).
fn notches(c: &Clip, len: f64) -> Vec<f64> {
    edit::loop_passes(c, Some(len)).into_iter().skip(1).map(|p| p.0).collect()
}

/// Loop notches: a small V cut into the top edge where the media starts again (none closer than 4 px apart).
fn paint_notches(p: &Painter, ev: &Ev, lane_bg: Color32) {
    // shortcut: notches are placed at the plain rate, so an event with a Velocity envelope gets none; integrate the
    // envelope to place them if users ask.
    let Some(len) = ev.loop_len.filter(|l| l / ev.clip.rate.max(1e-9) * ev.pps >= 4.0 && crate::engine::velocity::of(ev.clip).is_none()) else {
        return;
    };
    let (r, vis) = (ev.rect, p.clip_rect());
    let p = p.with_clip_rect(r.intersect(vis));
    for t in notches(ev.clip, len) {
        let x = (r.min.x as f64 + (t - ev.clip.position) * ev.pps) as f32;
        if x >= vis.min.x - 4.0 && x <= vis.max.x + 4.0 {
            p.add(Shape::convex_polygon(vec![pos2(x - 4.0, r.min.y), pos2(x + 4.0, r.min.y), pos2(x, r.min.y + 5.0)], lane_bg, Stroke::NONE));
        }
    }
}

/// R18b: an Adjustment Event's special shading: a light band fading down the event, over its colour.
fn paint_adjustment(p: &Painter, r: Rect, c: Color32) {
    let vis = r.intersect(p.clip_rect());
    let (top, bottom) = (c.lerp_to_gamma(Color32::WHITE, 0.45), c);
    let mut mesh = Mesh::default();
    for (y, col) in [(r.min.y, top), (r.max.y, bottom)] {
        mesh.colored_vertex(pos2(vis.min.x, y), col);
        mesh.colored_vertex(pos2(vis.max.x, y), col);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.with_clip_rect(vis).add(mesh);
}

/// R45b: an offline event's body: darkened, hatched, and "Media Offline" at its visible start.
fn paint_offline(p: &Painter, t: &Theme, body: Rect, color: Color32) {
    p.rect_filled(body.intersect(p.clip_rect()), 0.0, mul(color, 0.55));
    paint_hatch(p, body, mul(color, 0.85));
    let vis = body.intersect(p.clip_rect());
    if vis.width() > 30.0 && body.height() >= 12.0 {
        let at = pos2(vis.min.x + 4.0, body.center().y);
        let g = p.layout_no_wrap(OFFLINE_LABEL.into(), t.font(t.font.ui), Color32::WHITE);
        let r = Rect::from_min_size(pos2(at.x - 2.0, at.y - g.size().y * 0.5 - 1.0), g.size() + vec2(4.0, 2.0));
        p.with_clip_rect(vis).rect_filled(r, 0.0, Color32::from_black_alpha(160));
        p.with_clip_rect(vis).galley(pos2(at.x, at.y - g.size().y * 0.5), g, Color32::WHITE);
    }
}

/// The label on an offline event (VEGAS's wording).
pub(super) const OFFLINE_LABEL: &str = "Media Offline";

/// Diagonal hatching over an empty event.
fn paint_hatch(p: &Painter, r: Rect, ink: Color32) {
    let vis = r.intersect(p.clip_rect());
    let p = p.with_clip_rect(vis);
    let h = r.height();
    let mut x = r.min.x + ((vis.min.x - h - r.min.x) / 8.0).floor().max(0.0) * 8.0;
    while x < vis.max.x {
        p.line_segment([pos2(x, r.max.y), pos2(x + h, r.min.y)], Stroke::new(1.0_f32, ink));
        x += 8.0;
    }
}

/// Width of one filmstrip frame in an event `h` px tall (`paint_filmstrip`'s cell).
pub(super) fn thumb_w(t: &Theme, h: f32, aspect: f32) -> f32 {
    let area_h = h - header_h(t, h);
    ((area_h - 1.0) * aspect).round().max(4.0)
}

/// Filmstrip: as many unstretched frames as fit, abutting from the start; the leftover at the end shows the track
/// colour. Stills show one image at the start.
fn paint_filmstrip(p: &Painter, ev: &Ev, area: Rect, thumb: &mut dyn FnMut(f64) -> Option<TextureId>) {
    let h = area.height() - 1.0;
    if h < 8.0 {
        return;
    }
    let w = (h * ev.aspect).round().max(4.0);
    let ew = area.width();
    // Contiguous whole frames from the start, the leftover shows the track colour, stills show one image.
    let n = if ev.still { 1 } else { ((ew / w).floor() as i64).max(1) };
    let step = w;
    let vis = p.clip_rect();
    let (k0, k1) = if n > 1 {
        (((vis.min.x - w - area.min.x) / step).floor().max(0.0) as i64, (((vis.max.x - area.min.x) / step).ceil() as i64).min(n - 1))
    } else {
        (0, 0)
    };
    let frame = 1.0 / ev.fps.max(1.0);
    let p = p.with_clip_rect(area.intersect(vis));
    // Dimmed by the event's opacity.
    let tint = Color32::from_gray((255.0 * ev.clip.opacity().clamp(0.0, 1.0)).round() as u8);
    for k in k0..=k1 {
        let x = area.min.x + step * k as f32;
        let tr = Rect::from_min_size(pos2(x, area.min.y), vec2(w.min(area.max.x - x), h));
        // Frame-quantised source time at the thumbnail's left edge (with the event's rate and direction). Reversed, a
        // frame samples where it ends, as the engine does, so the first tile is not one frame past the source span.
        let t = ev.clip.position + (x - area.min.x) as f64 / ev.pps;
        let src = ev.src(if ev.clip.reverse { t + frame } else { t }).max(0.0);
        let src = (src / frame).floor() * frame;
        if let Some(tex) = thumb(src) {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2((tr.width() / w).min(1.0), 1.0));
            p.image(tex, tr, uv, tint);
        }
    }
}

fn paint_wave(p: &Painter, ev: &Ev, area: Rect, peaks: &[f32], ink: Color32) {
    let vis = area.intersect(p.clip_rect());
    if vis.width() <= 0.0 || area.height() < 4.0 {
        return;
    }
    let (mid, half) = (area.center().y, area.height() * 0.5);
    let spp = 1.0 / ev.pps;
    // Scaled by the event gain.
    let gain = crate::engine::keyframes::db_to_gain(ev.clip.gain_db) * ev.wave_zoom.max(1.0);
    let src = |x: f32| ev.offset + ev.src(ev.clip.position + (x - area.min.x) as f64 * spp);
    let mut x = vis.min.x.floor();
    while x < vis.max.x {
        // The source span under this pixel column (read backwards when reversed); a column across a loop wrap reads
        // from its start only, not the whole media between.
        let (s0, mut s1) = (src(x), src(x + 1.0));
        if (s1 - s0).abs() > 2.0 * spp * ev.clip.rate {
            s1 = s0;
        }
        let a = (s0.min(s1) * PEAKS_PER_SEC).max(0.0) as usize;
        let z = ((s0.max(s1) * PEAKS_PER_SEC) as usize).max(a + 1).min(peaks.len());
        let pk = peaks.get(a..z).map_or(0.0, |s| s.iter().fold(0.0_f32, |m, v| m.max(*v))) * gain;
        if pk > 0.0 {
            let y = (pk.min(1.0) * half).max(0.5);
            p.rect_filled(Rect::from_min_max(pos2(x, mid - y), pos2(x + 1.0, mid + y)), 0.0, ink);
        }
        x += 1.0;
    }
}

/// Fade curves (in their Fade Type shape) from the bottom corners up to the top at the fade lengths; the area above
/// the curve is darkened: 1 px blue (white when selected).
fn paint_fades(p: &Painter, t: &Theme, ev: &Ev, area: Rect) {
    let curve = if !ev.selected { t.fade_curve } else { t.fade_curve_selected };
    let stroke = Stroke::new(1.0_f32, curve);
    let fades = [(ev.clip.fade_in, false, ev.clip.fade_in_curve), (ev.clip.fade_out, true, ev.clip.fade_out_curve)];
    for (len, out, shape) in fades {
        let w = (len * ev.pps) as f32;
        if w < 1.0 {
            continue;
        }
        let x0 = if out { area.max.x - w } else { area.min.x };
        let n = (w / 3.0).clamp(4.0, 48.0) as usize;
        let pts: Vec<Pos2> = (0..=n)
            .map(|i| {
                let f = i as f32 / n as f32;
                // The gain the mixer and compositor use (`engine::plan::fade`): a fade-out runs its curve backwards.
                let g = shape.shape(if out { 1.0 - f as f64 } else { f as f64 }) as f32;
                pos2(x0 + f * w, area.max.y - g * area.height())
            })
            .collect();
        let mut mesh = Mesh::default();
        for (i, q) in pts.iter().enumerate() {
            mesh.colored_vertex(pos2(q.x, area.min.y), t.fade_region_tint);
            mesh.colored_vertex(*q, t.fade_region_tint);
            if i > 0 {
                let k = (i * 2) as u32;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k - 1, k, k + 1);
            }
        }
        p.add(mesh);
        p.add(Shape::line(pts, stroke));
    }
}

/// The event's buttons where they sit in event rect `r`, right to left (⋯, fx, Pan/Crop on video, Generated Media on
/// generated events): 16 px glyphs on an 18 px pitch in the header bar.
/// Ones that don't fit are left out.
pub(super) fn buttons(t: &Theme, r: Rect, is_video: bool, generated: bool) -> Vec<(Icon, Rect)> {
    let mut icons = vec![Icon::More, Icon::TrackFx];
    if is_video {
        icons.push(Icon::PanCrop);
    }
    if generated {
        icons.push(Icon::GeneratedMedia);
    }
    let hh = header_h(t, r.height());
    let bar = Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + hh));
    icons.truncate(if hh >= 16.0 { ((bar.width() - 28.0) / 18.0).floor().max(0.0) as usize } else { 0 });
    let at = |k: usize| Rect::from_center_size(pos2(bar.max.x - 2.0 - 18.0 * (k + 1) as f32 + 9.0, bar.center().y), vec2(16.0, 16.0));
    icons.into_iter().enumerate().map(|(k, i)| (i, at(k))).collect()
}

/// The header bar: name at x+4 (truncated) and right-aligned glyph buttons on an 18 px pitch.
fn paint_header(p: &Painter, t: &Theme, ev: &Ev, bar: Rect) {
    let icons = buttons(t, ev.rect, ev.is_video, ev.generated);
    let pi = p.with_clip_rect(bar.intersect(p.clip_rect()));
    // Gradient header: the track colour lit towards white at the top, a darker rule under it (Vegas 6).
    let vis = bar.intersect(p.clip_rect());
    let (top, bottom) = (ev.color.lerp_to_gamma(Color32::WHITE, 0.55), ev.color.lerp_to_gamma(Color32::WHITE, 0.1));
    let mut mesh = Mesh::default();
    for (y, c) in [(bar.min.y, top), (bar.max.y, bottom)] {
        mesh.colored_vertex(pos2(vis.min.x, y), c);
        mesh.colored_vertex(pos2(vis.max.x, y), c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    pi.add(mesh);
    pi.rect_filled(Rect::from_x_y_ranges(bar.x_range(), Rangef::new(bar.max.y - 1.0, bar.max.y)), 0.0, mul(ev.color, 0.6));
    for (icon, r) in &icons {
        // The header is light in both token sets: its glyphs keep their light-surface colours.
        crate::ui::icons::paint_icon_on_light(&pi, *r, *icon);
        fx_dot(&pi, t, ev, *icon, *r);
    }
    let name_w = bar.max.x - 2.0 - 18.0 * icons.len() as f32 - bar.min.x - 6.0;
    if name_w > 8.0 {
        // Black Tahoma on the light gradient.
        let ink = t.event_ink;
        paint_name(&pi, ev, pos2(bar.min.x + 4.0, bar.center().y), name_w, t.font(t.font.event_name), ink);
    }
}

/// The event's name, with "◄" when reversed, "(rate 150%)" when not at normal speed and, for an audio event whose
/// pitch is changed, "(pitch +2.00)" in semitones (VEGAS shows the pitch change on the event).
fn label(c: &Clip) -> String {
    let mut s = if c.reverse { format!("◄ {}", c.name) } else { c.name.clone() };
    if (c.rate - 1.0).abs() > 1e-9 {
        s += &format!(" (rate {:.0}%)", c.rate * 100.0);
    }
    if c.pitch_cents != 0.0 {
        s += &format!(" (pitch {:+.2})", c.pitch_cents / 100.0);
    }
    s
}

fn paint_name(p: &Painter, ev: &Ev, left_center: Pos2, w: f32, font: FontId, color: Color32) -> Vec2 {
    let mut job = text::LayoutJob::simple_singleline(label(ev.clip), font, color);
    job.wrap = text::TextWrapping::truncate_at_width(w);
    let galley = p.layout_job(job);
    let size = galley.size();
    p.galley(pos2(left_center.x, left_center.y - size.y * 0.5), galley, color);
    size
}

/// The fx button's accent dot while the event has FX; a red "!" badge when one of its OFX plug-ins is
/// bypassed (R32: failed, crashed, turned off or missing; the FX window says why).
fn fx_dot(p: &Painter, t: &Theme, ev: &Ev, icon: Icon, r: Rect) {
    if icon != Icon::TrackFx || ev.clip.fx.is_empty() {
        return;
    }
    if ev.clip.fx.iter().any(|f| f.enabled && (crate::engine::ofx::is_bypassed(&f.plugin) || crate::engine::aplug::is_bypassed(&f.plugin))) {
        let b = Rect::from_center_size(r.right_top() + vec2(-4.0, 4.0), vec2(9.0, 9.0));
        p.rect_filled(b, 2.0, Color32::from_rgb(200, 32, 32));
        p.text(b.center(), Align2::CENTER_CENTER, "!", FontId::proportional(8.0), Color32::WHITE);
    } else {
        p.circle_filled(r.right_top() + vec2(-2.5, 2.5), 2.5, t.accent);
    }
}

/// Hover handles: blue quarter-arc fade handles at the top corners.
fn paint_handles(p: &Painter, t: &Theme, ev: &Ev, area: Rect) {
    let r = ev.rect;
    let pr = p.with_clip_rect(r.intersect(p.clip_rect()));
    let xi = (area.min.x + (ev.clip.fade_in * ev.pps) as f32).min(r.max.x);
    let xo = (area.max.x - (ev.clip.fade_out * ev.pps) as f32).max(r.min.x);
    let arc = |c: Pos2, a0: f32, a1: f32| {
        let pts: Vec<Pos2> = (0..=8)
            .map(|i| {
                let a = (a0 + (a1 - a0) * i as f32 / 8.0).to_radians();
                c + vec2(a.cos(), a.sin()) * 5.0
            })
            .collect();
        pr.add(Shape::line(pts, Stroke::new(2.0_f32, t.fade_handle)));
    };
    arc(pos2(xi, r.min.y), 0.0, 90.0);
    arc(pos2(xo, r.min.y), 90.0, 180.0);
}

/// Level line (gain or opacity) across the event while it is hovered or below full level, with the 12×5 pill handle
/// on it while hovered (§5.9.4).
fn paint_level(p: &Painter, t: &Theme, ev: &Ev) {
    let Some(f) = ev.level.filter(|f| ev.hovered || *f < 1.0) else { return };
    let r = ev.rect;
    let y = (r.min.y + (1.0 - f) * r.height()).round().min(r.max.y - 1.0);
    let pr = p.with_clip_rect(r.intersect(p.clip_rect()));
    pr.rect_filled(Rect::from_x_y_ranges(r.x_range(), Rangef::new(y, y + 1.0)), 0.0, t.fade_handle);
    if ev.hovered && r.width() >= 40.0 {
        pr.rect_filled(Rect::from_center_size(pos2(r.center().x, y + 2.0), vec2(12.0, 5.0)), 0.0, t.fade_handle);
    }
}

/// Length tooltip shown while dragging a fade: white box, dark text (§5.9.4).
pub(super) fn paint_fade_tag(p: &Painter, t: &Theme, at: Pos2, text: String) {
    let galley = p.layout_no_wrap(text, t.font(11.0), t.length_tag_text);
    let r = Rect::from_min_size(at, galley.size() + vec2(6.0, 2.0));
    p.rect_filled(r, 0.0, t.length_tag_bg);
    p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, t.length_tag_text), StrokeKind::Inside);
    p.galley(r.min + vec2(3.0, 1.0), galley, t.length_tag_text);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R45b acceptance: an offline event is drawn hatched with the "Media Offline" label; an online one is not.
    #[test]
    fn offline_events_render_with_the_marker() {
        let clip = Clip::new("interview", 0.0, 4.0);
        let texts = |offline: bool| -> Vec<String> {
            let ctx = Context::default();
            let mut out = Vec::new();
            let full = ctx.run(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 200.0))), ..Default::default() }, |ctx| {
                let p = ctx.layer_painter(LayerId::background());
                let t = crate::ui::theme::get();
                let ev = Ev {
                    rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(400.0, 60.0)),
                    clip: &clip,
                    color: Color32::from_rgb(120, 140, 200),
                    is_video: true,
                    still: false,
                    aspect: 16.0 / 9.0,
                    selected: false,
                    hovered: false,
                    ripple: false,
                    level: None,
                    dim: false,
                    generated: false,
                    pps: 100.0,
                    fps: 25.0,
                    wave_zoom: 1.0,
                    loop_len: None,
                    offset: 0.0,
                    empty: false,
                    offline,
                    marks: Vec::new(),
                    regions: Vec::new(),
                    labels: false,
                    length: None,
                    sync_off: None,
                    link: None,
                };
                paint_event(&p, &t, &ev, Color32::BLACK, None, &mut |_| None);
            });
            for s in full.shapes {
                if let epaint::Shape::Text(t) = s.shape {
                    out.push(t.galley.text().to_string());
                }
            }
            out
        };
        assert!(texts(true).iter().any(|t| t == OFFLINE_LABEL), "{:?}", texts(true));
        assert!(!texts(false).iter().any(|t| t == OFFLINE_LABEL));
    }

    /// R3a: an 8 s clip extended to 20 s is notched at 8 and 16 s, where its media starts again; reversed, where the
    /// source wraps going backwards.
    #[test]
    fn loop_notches_sit_where_the_media_wraps() {
        let mut c = Clip::new("c", 0.0, 20.0);
        assert_eq!(notches(&c, 8.0), [8.0, 16.0]);
        c.position = 2.0;
        c.in_point = 3.0; // 3..8, then 0..8, then 0..7
        assert_eq!(notches(&c, 8.0), [7.0, 15.0]);
        c.reverse = true; // 7..0, 8..0, 8..3 from the left
        assert_eq!(notches(&c, 8.0), [9.0, 17.0]);
        c.duration = 4.0;
        assert!(notches(&c, 8.0).is_empty());
    }
    /// R18a: media markers land where the event plays them: after its in point, at its rate, on each loop pass;
    /// reversed from the end; a subclip's markers count from its start.
    #[test]
    fn media_markers_follow_the_event() {
        let m = crate::project::MediaItem {
            media_type: crate::project::MediaType::Audio,
            duration: 8.0,
            markers: vec![(1.0, "a".into()), (5.0, "b".into())],
            ..Default::default()
        };
        // (Names as text, to compare.)
        let s = |v: &[(f64, &str)]| -> Vec<(f64, String)> { v.iter().map(|(t, n)| (*t, n.to_string())).collect() };
        let mut c = Clip::new("c", 10.0, 6.0);
        c.looping = false;
        assert_eq!(media_marks(&c, &m), s(&[(11.0, "a"), (15.0, "b")]));
        // 14.14: Detect Scenes' changes show among them as "Scene n".
        let scened = crate::project::MediaItem { scenes: Some(crate::project::Scenes { threshold: 10.0, cuts: vec![2.5] }), ..m.clone() };
        assert_eq!(media_marks(&c, &scened), s(&[(11.0, "a"), (12.5, "Scene 2"), (15.0, "b")]));
        c.in_point = 3.0;
        c.rate = 2.0;
        assert_eq!(media_marks(&c, &m), s(&[(11.0, "b")]));
        (c.rate, c.looping, c.duration) = (1.0, true, 12.0); // 3..8, then 0..7 from 15
        assert_eq!(media_marks(&c, &m), s(&[(16.0, "a"), (12.0, "b"), (20.0, "b")]));
        (c.looping, c.reverse, c.in_point, c.duration) = (false, true, 0.0, 8.0);
        assert_eq!(media_marks(&c, &m), s(&[(17.0, "a"), (13.0, "b")]));
        let sub = crate::project::MediaItem { duration: 3.0, subclip: Some(crate::project::Subclip { parent: "m".into(), start: 4.0 }), ..m.clone() };
        (c.reverse, c.duration) = (false, 3.0);
        assert_eq!(media_marks(&c, &sub), s(&[(11.0, "b")]));
        // A WAV file's regions: the start with its name and the end, placed as markers are.
        let wav = crate::project::MediaItem { regions: vec![(1.0, 2.5, "Chorus".into())], ..m.clone() };
        c.in_point = 0.0;
        c.duration = 6.0;
        assert_eq!(media_region_marks(&c, &wav), s(&[(11.0, "Chorus"), (12.5, "")]));
    }

    /// The out-of-sync offset of a grouped A/V pair: none in step, "+0:05" on the audio moved 5 frames late (and "-0:05"
    /// on the video); not for an ungrouped event. The name shows a pitch change in semitones. Both are painted.
    #[test]
    fn out_of_sync_offset_and_pitch_show_on_the_event() {
        use crate::project::{MediaItem, MediaType, Project};
        let mut p = Project::new("t");
        p.settings.frame_rate = 25.0;
        p.media_pool.push(MediaItem { id: "m".into(), media_type: MediaType::Video, duration: 10.0, ..Default::default() });
        let mut v = Clip::new("v", 2.0, 4.0);
        (v.media_id, v.group) = (Some("m".into()), Some("g".into()));
        let mut a = v.clone();
        a.id = "a-1".into();
        p.timeline.video_tracks[0].clips.push(v.clone());
        p.timeline.audio_tracks[0].clips.push(a.clone());
        assert_eq!(sync_tag(&p, &a, 25.0), None, "in step");
        p.timeline.audio_tracks[0].clips[0].position += 0.2;
        let a = p.timeline.audio_tracks[0].clips[0].clone();
        let five = super::super::ruler::short_tc(0.2, 25.0);
        assert!(five.ends_with("05"), "{five}");
        assert_eq!((sync_tag(&p, &a, 25.0), sync_tag(&p, &v, 25.0)), (Some(format!("+{five}")), Some(format!("-{five}"))));
        p.timeline.audio_tracks[0].clips[0].group = None;
        assert_eq!(sync_tag(&p, &p.timeline.audio_tracks[0].clips[0].clone(), 25.0), None, "ungrouped: no partner");
        let mut pitched = a.clone();
        pitched.pitch_cents = 250.0;
        assert_eq!(label(&pitched), format!("{} (pitch +2.50)", a.name));
        let ctx = Context::default();
        let full = ctx.run(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 200.0))), ..Default::default() }, |ctx| {
            let p = ctx.layer_painter(LayerId::background());
            let t = crate::ui::theme::get();
            let ev = Ev {
                rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(400.0, 60.0)),
                clip: &pitched,
                color: Color32::from_rgb(120, 140, 200),
                is_video: false,
                still: false,
                aspect: 16.0 / 9.0,
                selected: false,
                hovered: false,
                ripple: false,
                level: None,
                dim: false,
                generated: false,
                pps: 100.0,
                fps: 25.0,
                wave_zoom: 1.0,
                loop_len: None,
                offset: 0.0,
                empty: false,
                offline: false,
                marks: Vec::new(),
                regions: vec![(1.0, "Chorus".into())],
                labels: true,
                length: None,
                sync_off: Some("+0;05".into()),
                link: Some(edit::SyncLinkMark::Parent),
            };
            paint_event(&p, &t, &ev, Color32::BLACK, None, &mut |_| None);
        });
        let texts: Vec<String> =
            full.shapes.iter().filter_map(|s| if let epaint::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect();
        assert!(["+0;05", "Chorus"].iter().all(|w| texts.iter().any(|t| t == w)), "{texts:?}");
        assert!(texts.iter().any(|t| t.ends_with("(pitch +2.50)")), "{texts:?}");
        // R58: the sync link mark: two gold rings in the upper right corner of the parent's body.
        let gold =
            |s: &epaint::Shape| matches!(s, epaint::Shape::Rect(r) if r.stroke.color == Color32::from_rgb(255, 204, 64) && r.rect.min.x > 380.0);
        assert_eq!(full.shapes.iter().filter(|s| gold(&s.shape)).count(), 2);
    }
}
