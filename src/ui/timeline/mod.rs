//! Custom-painted timeline (§5.9): time display, loop/marker/ruler band, track headers, lanes with events,
//! playhead, snap indicators and scrollbars. Interaction runs first and painting after, so edits show this frame.
mod bus;
mod ctx;
mod envelopes;
mod events;
mod ruler;
mod scroll;
mod tracks;

pub(crate) use tracks::{fader_gain, fader_pos};
pub(super) use ctx::MENUS as CONTEXT_MENUS;
pub use ruler::grid_line;
#[cfg(test)]
pub(crate) use ruler::short_tc;
pub use tracks::set_header_buttons;

use eframe::egui::*;
use crate::audio::Waveforms;
use crate::decode::Thumbs;
use crate::edit;
use crate::history::History;
use crate::project::*;
use super::theme::{self, Theme};
use super::{ClipRef, DragMode, DragState, EditOpts, EditTool, EnvDrag, EnvSel, Selection};
use events::{Ev, paint_event, paint_fade_tag};
use ruler::LoopDrag;

/// Trim zone at each event edge (±4 px, §5.9.4).
const EDGE_PX: f32 = 4.0;
/// Fade handle hit size at the top corners.
const FADE_PX: f32 = 6.0;
const SNAP_PX: f64 = 8.0;
/// Pixels per second at zoom 1.
pub const BASE_PPS: f64 = 80.0;
pub const MIN_TRACK_H: f32 = 22.0;

/// This frame's layout.
#[derive(Clone, Copy)]
struct Geo {
    /// Whole timeline area (time display + band + rows + horizontal scrollbar row).
    rect: Rect,
    header_w: f32,
    /// Track list column, rows part.
    list: Rect,
    /// Loop / marker / ruler band right of the time display.
    band: Rect,
    lanes: Rect,
    /// Vertical scrollbar column right of the band and lanes.
    vscroll: Rect,
    /// Horizontal scrollbar row under the lanes (incl. the zoom buttons).
    hscroll: Rect,
    pps: f64,
    scroll_x: f64,
    /// Grid lines (step, phase) at this zoom, and whether drags snap to them (Snap to Grid).
    grid: (f64, f64),
    grid_snap: bool,
}

impl Geo {
    /// Snap targets: `points` (with their kinds), plus the grid with Snap to Grid.
    fn snaps(&self, points: Vec<(f64, edit::SnapKind)>) -> edit::Snaps {
        edit::Snaps::of(points, self.grid_snap.then_some(self.grid))
    }
    fn to_x(self, t: f64) -> f32 {
        ((t - self.scroll_x) * self.pps) as f32 + self.lanes.min.x
    }
    fn to_time(self, x: f32) -> f64 {
        (x - self.lanes.min.x) as f64 / self.pps + self.scroll_x
    }
}

/// One track row on screen. `num`: position in the list (video tracks first), used for the number and colour.
#[derive(Clone, Copy)]
struct Row {
    is_video: bool,
    idx: usize,
    num: usize,
    top: f32,
    h: f32,
}

/// A track group's header row (§5.9.3: 22 px, ▾ name … M S), above each run of its tracks; `group` indexes
/// `Timeline::track_groups`.
#[derive(Clone, Copy)]
struct Head {
    group: usize,
    top: f32,
    /// Its run starts on a video track.
    is_video: bool,
}

const GROUP_H: f32 = 22.0;

/// Rows (tracks not hidden and not in a collapsed group) and group headers, top down from 0; and their total height.
/// `num` counts every track, so numbers and colours stay with their tracks.
fn layout_rows(tl: &Timeline, t: &Theme) -> (Vec<Row>, Vec<Head>, f32) {
    let (mut rows, mut heads, mut y, mut num, mut prev) = (Vec::new(), Vec::new(), 0.0, 0, None);
    for is_video in [true, false] {
        for (idx, tr) in tl.tracks(is_video).iter().enumerate() {
            let group = tl.track_groups.iter().position(|g| g.tracks.contains(&tr.id));
            if tr.hidden && group.is_none() {
                num += 1;
                continue;
            }
            if let Some(k) = group.filter(|_| group != prev) {
                heads.push(Head { group: k, top: y, is_video });
                y += GROUP_H;
            }
            prev = group;
            if !tr.hidden && !group.is_some_and(|k| tl.track_groups[k].collapsed) {
                let h = track_h(tr, t);
                rows.push(Row { is_video, idx, num, top: y, h });
                y += h;
            }
            num += 1;
        }
    }
    (rows, heads, y)
}

#[derive(Clone, PartialEq)]
enum Rename {
    Track(bool, usize),
    /// A track group, by id (double-click its header, or Track Group › Rename Track Group).
    Group(String),
    Marker(usize),
    /// R16a: a region (its start tag's Rename), by index.
    Region(usize),
    /// An event's active take (Take › Rename Active), by event id.
    Event(String),
}

fn rename_id() -> Id {
    Id::new("milan_rename_event")
}

/// Take › Rename Active: the timeline opens a rename box on event `id` next frame.
pub fn rename_event(ctx: &Context, id: &str) {
    ctx.data_mut(|d| d.insert_temp(rename_id(), id.to_string()));
}

fn command_edit_id() -> Id {
    Id::new("milan_edit_command")
}

/// R18a: a command marker's Edit (a double-click on its tag, or its menu): the app opens Command Properties on it.
fn edit_command(ctx: &Context, i: usize) {
    ctx.data_mut(|d| d.insert_temp(command_edit_id(), i));
}

/// R18a: the command marker the timeline asked to edit, once.
pub fn take_command_edit(ctx: &Context) -> Option<usize> {
    ctx.data_mut(|d| d.remove_temp::<usize>(command_edit_id()))
}

fn context_key_id() -> Id {
    Id::new("milan_context_key")
}

/// R18a: Shift+F10 (Context menu): the timeline opens the right-click menu of the focus event, else of the place under
/// the pointer.
pub fn request_context_menu(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(context_key_id(), true));
}

/// Timeline UI state kept in egui memory between frames.
#[derive(Clone, Default)]
struct TlState {
    /// Row number Shift+click on a header extends from.
    anchor: Option<usize>,
    /// Header reorder drag in progress.
    track_drag: Option<tracks::TrackDrag>,
    loop_drag: Option<LoopDrag>,
    /// (marker index, grab offset in px)
    marker_drag: Option<(usize, f32)>,
    /// R18a: a command marker or CD index tag being dragged, and its grab offset in px.
    bar_drag: Option<(ruler::BarTag, f32)>,
    /// Snap target hit by this frame's drag and its kind, for the indicator line in that kind's colour.
    snap: Option<(f64, edit::SnapKind)>,
    rename: Option<(Rename, String)>,
    rename_focused: bool,
    hdrag: Option<scroll::HDrag>,
    vdrag: Option<f32>,
    height_drag: Option<f32>,
    /// Rubber-band event selection: where it started, and whether it adds to the selection (Ctrl).
    rubber: Option<(Pos2, bool)>,
    /// Envelope tool drag on an empty lane: where it started (it selects the points in its time span).
    env_span: Option<Pos2>,
    /// The envelope point menu's Set To value being typed.
    env_text: Option<String>,
    /// A Fade Colors pick is under way (its undo step is pushed).
    fade_edit: bool,
    /// R58: the Zoom tool's band: where its drag started.
    zoom: Option<Pos2>,
}

/// R58: the vertical span (top, bottom) an event of `row` is drawn and hit in: the lane, or with Expand Track Layers
/// (VEGAS's expanded track edit view, R2) its A row (the upper 3/8) or B row (the lower 3/8), `layer` 0 or 1; the
/// transition row between them is `xfade_row`.
fn ev_span(row: &Row, layer: Option<u8>) -> (f32, f32) {
    let (top, bottom) = (row.top + 1.0, row.top + row.h - 2.0);
    match layer {
        None => (top, bottom),
        Some(l) => {
            let (a, b) = xfade_row(row);
            if l == 0 { (top, a) } else { (b, bottom) }
        }
    }
}

/// R2: the transition row (top, bottom) of a track with expanded layers: the middle quarter of the lane, where VEGAS's
/// expanded track edit view draws the transitions and crossfades between the A and B rows.
fn xfade_row(row: &Row) -> (f32, f32) {
    let (top, bottom) = (row.top + 1.0, row.top + row.h - 2.0);
    let h = bottom - top;
    ((top + h * 0.375).round(), (bottom - h * 0.375).round())
}

/// R2: the transition under `p` when it is in the transition row of a video track with expanded layers.
fn expanded_transition_at(project: &Project, g: &Geo, rows: &[Row], p: Pos2) -> Option<String> {
    let row = rows.iter().find(|r| r.is_video && p.y >= r.top && p.y < r.top + r.h && g.lanes.contains(p))?;
    let track = &project.timeline.video_tracks[row.idx];
    let (a, b) = xfade_row(row);
    (track.expanded && p.y >= a && p.y < b).then(|| transition_at(&track.clips, g, p.x)).flatten()
}

/// R2: the transition under `x` in the transition row of an expanded track: its owner (the event it goes into, or
/// `<id>/out` for one out of an event into nothing), for Transition Properties. Crossfades without a transition give
/// None.
fn transition_at(clips: &[Clip], g: &Geo, x: f32) -> Option<String> {
    let t = g.to_time(x);
    clips.iter().rev().find_map(|c| {
        [(&c.transition, false), (&c.transition_out, true)].into_iter().find_map(|(tr, out)| {
            let (start, len) = edit::transition_span(clips, c, out).filter(|_| tr.is_some())?;
            (t >= start && t <= start + len).then(|| if out { format!("{}{}", c.id, edit::TRANSITION_OUT) } else { c.id.clone() })
        })
    })
}

/// R58: the A/B row of each event of `t` when its layers are expanded (`edit::layers`).
fn track_layers(t: &Track) -> Option<Vec<u8>> {
    t.expanded.then(|| edit::layers(&t.clips))
}

/// Track height; 0 in the project means the default for new tracks (`Metrics::video_track_h`, `audio_track_h`).
fn track_h(tr: &Track, t: &Theme) -> f32 {
    if tr.height > 0.0 {
        tr.height
    } else if tr.kind == TrackKind::Video {
        t.m.video_track_h
    } else {
        t.m.audio_track_h
    }
}

/// The zoom at which one filmstrip frame of video track `tr` (frames of `aspect`) is one frame long (Alt+Up).
pub fn frame_per_thumb_zoom(tr: &Track, aspect: f32, fps: f64) -> f64 {
    let t = theme::get();
    events::thumb_w(&t, track_h(tr, &t) - 3.0, aspect) as f64 * exact_fps(fps.max(1.0)) / BASE_PPS
}

/// Edge-trimming mode: a red bracket on the selected edge, its serifs pointing into the event.
fn paint_edge_bracket(p: &Painter, g: &Geo, rows: &[Row], project: &Project, edge: Option<&super::EdgeSel>) {
    let Some(e) = edge else { return };
    let (Some(r), Some(c)) = (project.find_clip(&e.clip), project.clip(&e.clip)) else { return };
    let Some(row) = rows.iter().find(|w| w.is_video == r.is_video && w.idx == r.track_idx) else { return };
    let x = g.to_x(if e.end { c.position + c.duration } else { c.position }).round() + if e.end { -1.0 } else { 1.0 };
    let (y0, y1, dx) = (row.top + 2.0, row.top + row.h - 3.0, if e.end { -6.0 } else { 6.0 });
    let s = Stroke::new(2.0_f32, Color32::from_rgb(0xFF, 0x20, 0x20));
    p.with_clip_rect(g.lanes).line(vec![pos2(x + dx, y0), pos2(x, y0), pos2(x, y1), pos2(x + dx, y1)], s);
}

fn set_zoom(tl: &mut Timeline, zoom: f64) {
    tl.zoom = zoom.clamp(0.0005, 400.0);
}

/// Put back what an event drag edits (tracks, markers, regions, time selection) as it was in `b`.
fn restore_edits(tl: &mut Timeline, b: &Timeline) {
    tl.video_tracks.clone_from(&b.video_tracks);
    tl.audio_tracks.clone_from(&b.audio_tracks);
    tl.markers.clone_from(&b.markers);
    tl.regions.clone_from(&b.regions);
    tl.commands.clone_from(&b.commands);
    tl.cd_tracks.clone_from(&b.cd_tracks);
    tl.cd_indexes.clone_from(&b.cd_indexes);
    tl.loop_region = b.loop_region;
}

/// Returns the ripple of an event drag released this frame that changed something (for Post-Edit Ripple).
#[allow(clippy::too_many_arguments)]
pub fn draw_timeline(
    ui: &mut Ui,
    project: &mut Project,
    sel: &mut Selection,
    drag_state: &mut Option<DragState>,
    env_drag: &mut Option<EnvDrag>,
    scroll_y: &mut f32,
    history: &mut History,
    opts: EditOpts,
    waves: &mut Waveforms,
    thumbs: &mut Thumbs,
    playing: bool,
    track_w: &mut f32,
    drops: &mut super::FileDrag,
    crumbs: &[String],
) -> Option<Vec<edit::RippleOp>> {
    let t = theme::get();
    let rect = ui.max_rect();
    // R18a: the band grows by the CD layout and command bars while they are shown.
    let band_h = ruler::band_h(&t, &project.timeline);
    if rect.width() < 80.0 || rect.height() < band_h + 40.0 {
        return None;
    }
    let (snapping, quantize, tool) = (opts.snapping, opts.quantize, opts.tool);
    // The Envelope and Selection tools leave events where they are; Slip clicks ignore grouping (as in VEGAS), but a
    // slip-trim still takes the group mates along.
    let moves_events = tool.normal();
    let grouping = !opts.ignore_grouping;
    let click_groups = grouping && tool != EditTool::Slip;
    let mut released_op = None;
    let sid = ui.id().with("timeline_state");
    let mut st: TlState = ui.data_mut(|d| d.get_temp(sid)).unwrap_or_default();
    st.snap = None;

    // Track list | splitter | lanes. Dragging the splitter resizes the list; double-click toggles colour strips only (§4.5).
    let gap = t.m.timeline_gap;
    let max_w = (rect.width() - 200.0).max(t.m.color_strip_w);
    *track_w = track_w.clamp(t.m.color_strip_w, max_w);
    let header_w = *track_w;
    let response = ui.interact(rect, ui.id().with("timeline"), Sense::click_and_drag());
    // Registered after the timeline so it wins the hit test; the new width applies next frame.
    let split = Rect::from_min_size(pos2(rect.min.x + header_w, rect.min.y), vec2(gap, rect.height() - t.m.hscroll_h));
    let split_resp = ui.interact(split, ui.id().with("track_list_split"), Sense::click_and_drag());
    if split_resp.hovered() || split_resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if split_resp.double_clicked() {
        *track_w = if *track_w > t.m.color_strip_w + 1.0 { t.m.color_strip_w } else { t.m.track_list_w };
    } else if split_resp.dragged() {
        *track_w = (*track_w + split_resp.drag_delta().x).clamp(t.m.color_strip_w, max_w);
    }

    let fps = project.settings.frame_rate;
    let frame = 1.0 / fps.max(1.0);
    // Quantize to Frames also puts a clicked cursor on a frame, as in VEGAS.
    let cursor_at = |t: f64| if quantize { edit::quantize(t.max(0.0), fps) } else { t.max(0.0) };
    // The bus tracks (Video Bus Track, R8b audio busses) dock under the tracks, above the scrollbar.
    let bus_rows = bus::rows(project, opts.video_bus, opts.bus_tracks);
    // At most half the rows area (the Video Bus Track alone always fits), so the tracks stay usable.
    let avail = rect.height() - band_h - t.m.hscroll_h;
    let cap = (avail * 0.5).max(bus::BUS_H).min((avail - 40.0).max(0.0));
    // Whole rows only.
    let bus_h = bus_rows
        .iter()
        .map(bus::row_h)
        .scan(0.0, |h, r| {
            *h += r;
            (*h <= cap).then_some(*h)
        })
        .last()
        .unwrap_or(0.0);
    let make_geo = |project: &Project| {
        let tl = &project.timeline;
        let clips_left = rect.min.x + header_w + gap;
        let rows_top = rect.min.y + ruler::band_h(&t, tl);
        let lanes = Rect::from_min_max(pos2(clips_left, rows_top), pos2(rect.max.x - t.m.scrollbar_w, rect.max.y - t.m.hscroll_h - bus_h));
        Geo {
            rect,
            header_w,
            list: Rect::from_min_max(pos2(rect.min.x, rows_top), pos2(rect.min.x + header_w, lanes.max.y)),
            band: Rect::from_min_max(pos2(clips_left, rect.min.y), pos2(lanes.max.x, rows_top)),
            lanes,
            vscroll: Rect::from_min_max(pos2(lanes.max.x, rect.min.y), pos2(rect.max.x, lanes.max.y)),
            hscroll: Rect::from_min_max(pos2(clips_left, rect.max.y - t.m.hscroll_h), rect.max),
            pps: tl.zoom * BASE_PPS,
            scroll_x: tl.scroll_x,
            grid: ruler::grid_line(opts.grid, &project.settings, tl.zoom * BASE_PPS),
            grid_snap: opts.snap_grid,
        }
    };
    let rows_of = |project: &Project, g: &Geo, scroll_y: &mut f32| -> (Vec<Row>, Vec<Head>, f32) {
        let (mut rows, mut heads, content) = layout_rows(&project.timeline, &t);
        *scroll_y = scroll_y.clamp(0.0, (content - g.lanes.height()).max(0.0));
        let y0 = g.lanes.min.y - *scroll_y;
        rows.iter_mut().for_each(|r| r.top += y0);
        heads.iter_mut().for_each(|h| h.top += y0);
        (rows, heads, content)
    };
    // A hidden track drops out of the selection, so Delete never takes a track the list does not show.
    sel.tracks.retain(|id| project.find_track(id).is_none_or(|(v, i)| !project.timeline.tracks(v)[i].hidden));
    let mut g = make_geo(project);
    let (rows, heads, _) = rows_of(project, &g, scroll_y);

    // ---- Interaction ----

    tracks::interact_heads(ui, &g, &heads, project, history, sel, &mut st);
    tracks::interact(ui, &g, &rows, project, history, sel, &mut st);

    // Wheel (§5.9.9): zooms around the mouse; Ctrl+wheel (or wheel over the track list) scrolls tracks;
    // Shift+wheel scrolls time.
    if ui.rect_contains_pointer(rect) {
        let (d, m, ptr) = ui.input(|i| (i.raw_scroll_delta, i.modifiers, i.pointer.hover_pos()));
        if let Some(ptr) = ptr.filter(|_| d != Vec2::ZERO) {
            let tl = &mut project.timeline;
            if m.command || ptr.x < g.lanes.min.x {
                *scroll_y -= d.y;
            } else if d.x != 0.0 {
                tl.scroll_x = (tl.scroll_x - d.x as f64 / g.pps).max(0.0);
            } else {
                let px = (ptr.x - g.lanes.min.x).clamp(0.0, g.lanes.width()) as f64;
                let anchor = g.scroll_x + px / g.pps;
                set_zoom(tl, tl.zoom * (d.y as f64 * 0.004).exp());
                tl.scroll_x = (anchor - px / (tl.zoom * BASE_PPS)).max(0.0);
            }
        }
    }
    // Page-follow the playhead during playback.
    if playing {
        let tl = &mut project.timeline;
        let view = g.lanes.width() as f64 / (tl.zoom * BASE_PPS);
        if tl.cursor_position < tl.scroll_x || tl.cursor_position > tl.scroll_x + view {
            tl.scroll_x = tl.cursor_position;
        }
    }
    g = make_geo(project);

    ruler::interact(ui, &g, project, history, &mut st, snapping);
    let content = rows_of(project, &g, scroll_y).2;
    scroll::interact(ui, &g, content, project, &mut st, scroll_y);
    g = make_geo(project);
    let (rows, heads, _) = rows_of(project, &g, scroll_y);

    let row_at = |py: f32| rows.iter().find(|r| py >= r.top.max(g.lanes.min.y) && py < r.top + r.h && py < g.lanes.max.y).copied();
    let hit_clip = |project: &Project, p: Pos2| -> Option<(ClipRef, DragMode)> {
        if !g.lanes.contains(p) {
            return None;
        }
        let row = row_at(p.y)?;
        let track = &project.timeline.tracks(row.is_video)[row.idx];
        let (clips, layers) = (&track.clips, track_layers(track));
        // Later clips are drawn on top, so test them first.
        clips.iter().enumerate().rev().find_map(|(j, c)| {
            let (x0, x1) = (g.to_x(c.position), g.to_x(c.position + c.duration));
            // R58: with Expand Track Layers, an event is hit on its own row.
            let (top, bottom) = ev_span(&row, layers.as_ref().map(|l| l[j]));
            if p.x < x0 || p.x > x1 || p.y < top || p.y >= bottom {
                return None;
            }
            let (fi, fo) = (x0 + (c.fade_in * g.pps) as f32, x1 - (c.fade_out * g.pps) as f32);
            let near_top = p.y - top <= FADE_PX;
            // The level line: at the top edge at full level, lower as the level drops.
            let on_level = level_of(c, row.is_video).is_some_and(|f| {
                let ly = top + (1.0 - f) * (bottom - top);
                p.y >= ly - 3.0 && p.y <= ly + FADE_PX
            });
            let mode = if near_top && (p.x - fi).abs() <= FADE_PX && p.x - x0 < x1 - p.x {
                DragMode::FadeIn
            } else if near_top && (p.x - fo).abs() <= FADE_PX {
                DragMode::FadeOut
            } else if p.x - x0 <= EDGE_PX {
                DragMode::TrimLeft
            } else if x1 - p.x <= EDGE_PX {
                DragMode::TrimRight
            } else if on_level {
                DragMode::Level
            } else {
                DragMode::Move
            };
            Some((ClipRef { is_video: row.is_video, track_idx: row.idx, clip_idx: j }, mode))
        })
    };
    let is_locked = |project: &Project, cr: &ClipRef| {
        let t = &project.timeline.tracks(cr.is_video)[cr.track_idx];
        t.locked || t.clips.get(cr.clip_idx).is_some_and(|c| c.locked)
    };
    let shift = ui.input(|i| i.modifiers.shift);
    let snap_on = snapping && !shift;

    // Envelopes (View › Show Envelopes; every tool but Selection) are hit before events, on unlocked tracks, but an
    // event's fade handle beats an envelope line through it. The Envelope tool never hits events.
    let env_on = opts.show_envelopes && !matches!(tool, EditTool::Selection | EditTool::Zoom);
    let env_hit = |project: &Project, p: Pos2| {
        let on_fade = || tool != EditTool::Envelope && hit_clip(project, p).is_some_and(|(_, m)| matches!(m, DragMode::FadeIn | DragMode::FadeOut));
        env_on
            .then(|| envelopes::hit(&g, &rows, project, p, opts.hidden_envs))
            .flatten()
            .filter(|h| !project.timeline.tracks(h.is_video)[h.track].locked && (h.point.is_some() || !on_fade()))
    };
    let idle = drag_state.is_none() && env_drag.is_none();
    let hovered_env = response.hover_pos().filter(|_| idle).and_then(|p| env_hit(project, p));
    let hovered_clip = response.hover_pos().filter(|_| hovered_env.is_none() && tool != EditTool::Envelope).and_then(|p| hit_clip(project, p));
    let env_cursor = |segment: bool| if segment { CursorIcon::ResizeVertical } else { CursorIcon::PointingHand };
    if let Some(ed) = env_drag.as_ref() {
        ui.ctx().set_cursor_icon(env_cursor(ed.segment));
    } else if let Some(h) = &hovered_env {
        ui.ctx().set_cursor_icon(env_cursor(h.point.is_none()));
    }

    // Trim / fade / level cursor on event edges, corners and the level line, kept for the whole drag.
    let drag_cursor = |mode: DragMode| match mode {
        DragMode::Move => None,
        DragMode::Level => Some(CursorIcon::ResizeVertical),
        _ => Some(CursorIcon::ResizeHorizontal),
    };
    if let Some(ds) = drag_state.as_ref() {
        if let Some(c) = drag_cursor(ds.mode) {
            ui.ctx().set_cursor_icon(c);
        }
    } else if let Some((cr, mode)) = &hovered_clip {
        if let Some(c) = drag_cursor(*mode).filter(|_| moves_events && !is_locked(project, cr)) {
            ui.ctx().set_cursor_icon(c);
        }
    }

    // Event drag: move / trim / fade. On an empty lane a drag rubber-bands (a right-drag makes the time selection);
    // the Selection tool rubber-bands anywhere.
    let press = ui.input(|i| i.pointer.press_origin()).filter(|p| g.lanes.contains(*p));
    // An envelope point (a selected one takes the selection along) or segment; the Envelope tool's drag on an empty
    // lane selects the points in its time span.
    let env_press = press.and_then(|p| env_hit(project, p));
    if response.drag_started_by(PointerButton::Primary) && (env_press.is_some() || tool == EditTool::Envelope) {
        if let (Some(p), Some((h, (e, _, _)))) = (press, env_press.and_then(|h| Some((h.clone(), edit::envelope_of(project, &h.owner, h.kind)?)))) {
            let picked = sel.env.as_ref().filter(|s| s.track == h.owner && s.kind == e.kind && h.point.is_some_and(|k| s.keys.contains(&k)));
            let keys = match (picked, h.point) {
                (Some(s), _) => s.keys.clone(),
                (None, Some(k)) => vec![k],
                (None, None) => [h.seg, h.seg + 1].into_iter().filter(|&k| k < e.points.keys.len()).collect(),
            };
            if h.point.is_some() {
                sel.env = Some(EnvSel { track: h.owner.clone(), kind: e.kind, keys: keys.clone() });
            }
            let (track, kind) = (h.owner, e.kind);
            *env_drag = Some(EnvDrag {
                track,
                kind,
                keys,
                grab: h.seg,
                segment: h.point.is_none(),
                orig: e,
                press_t: g.to_time(p.x),
                press_y: p.y,
                before: project.clone(),
                changed: false,
            });
        } else if let Some(p) = press {
            st.env_span = Some(p);
        }
    } else if response.drag_started_by(PointerButton::Primary) {
        if let Some(p) = press {
            let hit = hit_clip(project, p);
            // Slip, Slide, Time Stretch, Shuffle and Split Trim are Normal-tool variants: only their event drags differ.
            // R58: the Zoom tool's drag is a band to zoom to, over events too.
            if tool == EditTool::Zoom {
                st.zoom = Some(p);
            } else if tool == EditTool::Selection || (hit.is_none() && tool.normal()) {
                st.rubber = Some((p, ui.input(|i| i.modifiers.command || i.modifiers.shift)));
            } else if let Some((cr, mode)) = hit.clone().filter(|(cr, _)| moves_events && !is_locked(project, cr)) {
                let clip = project.timeline.tracks(cr.is_video)[cr.track_idx].clips[cr.clip_idx].clone();
                let m = ui.input(|i| i.modifiers);
                let mut mode = mode.with_tool(tool, m.command, m.alt);
                // The other side of a roll at this edit point, unlocked.
                let partner = |id: &str, right: bool| {
                    edit::adjacent(project, id, right, frame).filter(|n| project.find_clip(n).is_some_and(|r| !is_locked(project, &r)))
                };
                // A slide inside a crossfade slides the crossfade: a roll of the incoming event's start.
                let t_press = g.to_time(p.x);
                let fade_from = partner(&clip.id, false).and_then(|n| project.clip(&n).map(|a| a.position + a.duration));
                if mode == DragMode::Slide && fade_from.is_some_and(|e| e > clip.position + frame && t_press < e) {
                    mode = DragMode::RollLeft;
                }
                // A roll with nothing to roll against is a plain trim (group mates and ripple included).
                match mode {
                    DragMode::RollLeft if partner(&clip.id, false).is_none() => mode = DragMode::TrimLeft,
                    DragMode::RollRight if partner(&clip.id, true).is_none() => mode = DragMode::TrimRight,
                    _ => {}
                }
                let right = mode.right_edge();
                // R58: a Split Trim drag splits where it was pressed (on the frame grid with Quantize to Frames).
                let at = if quantize { edit::quantize(t_press, fps) } else { t_press };
                let edge = match mode {
                    DragMode::SplitTrim => at,
                    _ if right => clip.position + clip.duration,
                    DragMode::FadeIn => clip.position + clip.fade_in,
                    DragMode::FadeOut => clip.position + clip.duration - clip.fade_out,
                    _ => clip.position,
                };
                // Dragging an unselected event selects it (and its group) alone; a selected one moves the whole selection.
                if !sel.clips.contains(&clip.id) {
                    sel.clips = if click_groups { edit::expand_groups(project, std::slice::from_ref(&clip.id)) } else { vec![clip.id.clone()] };
                }
                sel.tracks = vec![project.timeline.tracks(cr.is_video)[cr.track_idx].id.clone()];
                (sel.list_focus, sel.env) = (false, None);
                // A trim, slip-trim, stretch or slide takes the group mates whose edge lines up with it along, each
                // within its own media. A roll takes pairs: the event its edge meets, then each such group mate and
                // the event that one's edge meets.
                let mates = match mode {
                    DragMode::RollLeft | DragMode::RollRight => {
                        let mut v: Vec<String> = partner(&clip.id, right).into_iter().collect();
                        // shortcut: a group mate with no unlocked neighbour of its own stays put; trim it if asked.
                        for mate in edit::edge_mates(project, &clip.id, !right, frame).into_iter().filter(|_| grouping) {
                            let free = project.find_clip(&mate).is_some_and(|r| !is_locked(project, &r));
                            if let Some(n) = partner(&mate, right).filter(|_| free) {
                                v.extend([mate, n]);
                            }
                        }
                        v
                    }
                    // R58: Split Trim splits the event's group mates there too.
                    DragMode::SplitTrim if grouping => {
                        edit::expand_groups(project, std::slice::from_ref(&clip.id)).into_iter().filter(|m| *m != clip.id).collect()
                    }
                    _ if !grouping
                        || matches!(
                            mode,
                            DragMode::Move
                                | DragMode::Slip
                                | DragMode::Level
                                | DragMode::FadeIn
                                | DragMode::FadeOut
                                | DragMode::Shuffle
                                | DragMode::SplitTrim
                        ) =>
                    {
                        Vec::new()
                    }
                    _ => edit::edge_mates(project, &clip.id, !right, frame),
                };
                let others: Vec<(Clip, Option<f64>)> = mates
                    .iter()
                    .filter_map(|id| project.find_clip(id).filter(|r| !is_locked(project, r)).and(project.clip(id)))
                    .map(|c| (c.clone(), edit::media_limit(project, c)))
                    .collect();
                let ids = if mode == DragMode::Move {
                    sel.clips.clone()
                } else {
                    std::iter::once(clip.id.clone()).chain(others.iter().map(|o| o.0.id.clone())).collect()
                };
                let moving: Vec<&str> = ids.iter().map(String::as_str).collect();
                let refs = project.find_clips(&ids);
                let mut tracks: Vec<String> = refs.iter().map(|r| project.timeline.tracks(r.is_video)[r.track_idx].id.clone()).collect();
                tracks.sort();
                tracks.dedup();
                let from =
                    refs.iter().map(|r| project.timeline.tracks(r.is_video)[r.track_idx].clips[r.clip_idx].position).fold(f64::INFINITY, f64::min);
                *drag_state = Some(DragState {
                    id: clip.id.clone(),
                    mode,
                    grab_offset: g.to_time(p.x) - edge,
                    limit: edit::media_limit(project, &clip),
                    // Snap to All Events off: only the edges on the dragged events' own tracks. The grabbed event's own
                    // start and end are the Drag Origin.
                    snaps: g.snaps({
                        let mut v = edit::snap_points_except(project, &moving, (!opts.snap_all).then_some(&tracks[..]));
                        v.extend([(clip.position, edit::SnapKind::DragOrigin), (clip.position + clip.duration, edit::SnapKind::DragOrigin)]);
                        v
                    }),
                    ids,
                    original: clip,
                    others,
                    op: Vec::new(),
                    tracks,
                    from,
                    at,
                    before: project.clone(),
                    changed: false,
                });
            }
        }
    }
    if response.drag_started_by(PointerButton::Secondary) {
        if let Some(p) = press.filter(|p| hit_clip(project, *p).is_none()) {
            let t0 = ruler::snapped(ui, project, g.to_time(p.x).max(0.0), &g, snapping, &mut st);
            st.loop_drag = Some(LoopDrag::Create(t0));
        }
    }
    if let Some(ds) = drag_state.as_mut() {
        if let Some(p) = response.interact_pointer_pos().filter(|_| response.dragged()) {
            let thr = SNAP_PX / g.pps;
            let edge = g.to_time(p.x) - ds.grab_offset;
            let snap = if snap_on { ds.snaps.nearest(edge, thr) } else { None };
            let snapped_edge = snap.unwrap_or(edge);
            let q = |t: f64| if quantize { edit::quantize(t, fps) } else { t };
            let trim_edge = snap.unwrap_or_else(|| q(edge));
            // Every frame starts from the project as it was before the drag, so ripples and crossfades never stack.
            restore_edits(&mut project.timeline, &ds.before.timeline);
            let o = ds.original.clone();
            let tracks = ds.tracks.clone();
            let mut op = Vec::new();
            // Where a move or slide puts the grabbed event: it snaps, or else quantizes (a snapped edge stays on its
            // target even off the frame grid).
            let mut span_start = || {
                let mut pos = edge.max(0.0);
                let mut hit = None;
                if snap_on {
                    // R16a: the event's snap offset snaps as its edges do.
                    let off = edit::snap_offset(&o);
                    pos = ds.snaps.span_with(pos, o.duration, off, thr).max(0.0);
                    hit = [Some(pos), Some(pos + o.duration), off.map(|f| pos + f)].into_iter().flatten().find(|v| ds.snaps.hits(*v));
                    st.snap = hit.and_then(|v| Some((v, ds.snaps.kind_at(v)?)));
                }
                if hit.is_some() { pos } else { q(pos) }
            };

            if ds.mode == DragMode::Shuffle {
                // R58: the Shuffle tool: the event changes places with the ones its dragged edge passes.
                let to = span_start();
                ds.changed = edit::shuffle(project, &ds.id, to);
            } else if ds.mode == DragMode::SplitTrim {
                // R58: the Split Trim tool: split where pressed, the dragged side trimmed back to the pointer.
                st.snap = snap.and_then(|v| Some((v, ds.snaps.kind_at(v)?)));
                ds.changed = edit::split_trim(project, &ds.ids, ds.at, trim_edge, frame);
            } else if ds.mode == DragMode::Move {
                // Every selected event gets the grabbed one's delta.
                let dt = span_start() - o.position;
                let from = ds.before.find_clip(&ds.id);
                let dtrack =
                    row_at(p.y).zip(from).filter(|(r, f)| r.is_video == f.is_video).map_or(0, |(r, f)| r.idx as isize - f.track_idx as isize);
                // A hop onto a missing or locked track still moves in time.
                // Lock Envelopes to Events: points go with the events (a ripple already moves them along their tracks).
                let lock = opts.lock_envelopes;
                let hopped = dtrack != 0 && edit::move_clips(project, &ds.ids, dt, dtrack, lock);
                ds.changed = hopped || edit::move_clips(project, &ds.ids, dt, 0, lock && opts.ripple.is_none());
                // A move along its tracks ripples from where the events were; one to other tracks does not.
                let moved = project.clip(&ds.id).map_or(0.0, |c| c.position - o.position);
                if !hopped && moved != 0.0 {
                    // R58: the events sync-linked to them moved with them already.
                    let exclude = ds.ids.iter().cloned().chain(edit::sync_children(&ds.before, &ds.ids)).collect();
                    op = vec![edit::RippleOp { from: ds.from, delta: moved, tracks, exclude, keys_from: None }];
                }
            } else {
                use DragMode::*;
                let mode = ds.mode;
                // Slip and slide move by the pointer's travel (whole frames with Quantize to Frames); a slide snaps the
                // event like a move. Edges snap or quantize as trims do.
                let d = match mode {
                    Slide => span_start() - o.position,
                    _ => q(edge - o.position),
                };
                if !matches!(mode, Slip | Slide | Level) {
                    st.snap = snap.and_then(|v| Some((v, ds.snaps.kind_at(v)?)));
                }
                let press_y = ui.input(|i| i.pointer.press_origin()).map_or(p.y, |s| s.y);
                let put = |project: &mut Project, c: Clip| {
                    if let Some(r) = project.find_clip(&c.id) {
                        project.timeline.tracks_mut(r.is_video)[r.track_idx].clips[r.clip_idx] = c;
                    }
                };
                if matches!(mode, RollLeft | RollRight) {
                    // Each edit point (the grabbed one, then its group mates'): the left event and the right one,
                    // each with its media limit. The incoming event starts at the dragged edge (a right edge only
                    // meets its neighbour, so there is no crossfade to keep).
                    let all: Vec<(&Clip, Option<f64>)> =
                        std::iter::once((&ds.original, ds.limit)).chain(ds.others.iter().map(|(c, l)| (c, *l))).collect();
                    for pair in all.chunks_exact(2) {
                        let ((oa, la), (ob, lb)) = if mode == RollRight { (pair[0], pair[1]) } else { (pair[1], pair[0]) };
                        let (mut a, mut b) = (oa.clone(), ob.clone());
                        edit::roll(&mut a, oa, la, &mut b, ob, lb, trim_edge, frame);
                        put(project, a);
                        put(project, b);
                    }
                } else {
                    for (orig, limit) in std::iter::once((&ds.original, ds.limit)).chain(ds.others.iter().map(|(c, l)| (c, *l))) {
                        let Some(cr) = project.find_clip(&orig.id) else { continue };
                        let lane_h = rows.iter().find(|r| r.is_video == cr.is_video && r.idx == cr.track_idx).map_or(1.0, |r| (r.h - 3.0).max(1.0));
                        let clip = &mut project.timeline.tracks_mut(cr.is_video)[cr.track_idx].clips[cr.clip_idx];
                        match mode {
                            Move | Shuffle | SplitTrim => {}
                            TrimLeft | RollLeft => edit::trim_left(clip, orig, trim_edge, frame, limit),
                            TrimRight | RollRight => edit::trim_right(clip, orig, trim_edge, frame, limit),
                            SlipTrimLeft => edit::slip_trim_left(clip, orig, trim_edge, frame, limit),
                            SlipTrimRight => edit::slip_trim_right(clip, orig, trim_edge, frame, limit),
                            // A stretch or slide stopped by a limit is pulled back onto the frame grid, inside the limit.
                            StretchLeft | StretchRight => {
                                let left = mode == StretchLeft;
                                edit::stretch(clip, orig, trim_edge, left, frame);
                                if quantize && (clip.rate == edit::MIN_RATE || clip.rate == edit::MAX_RATE) {
                                    let fixed = if left { orig.position + orig.duration } else { orig.position };
                                    let e = if left { clip.position } else { clip.position + clip.duration };
                                    // At the top rate the event may only grow; at the bottom one only shrink.
                                    let toward = if clip.rate == edit::MAX_RATE { 2.0 * e - fixed } else { fixed };
                                    edit::stretch(clip, orig, edit::quantize_toward(e, fps, toward), left, frame);
                                }
                            }
                            Slip => edit::slip(clip, orig, d, limit),
                            Slide => {
                                edit::slide(clip, orig, d, limit);
                                if quantize && (clip.position - orig.position - d).abs() > 1e-9 {
                                    let to = edit::quantize_toward(clip.position, fps, orig.position) - orig.position;
                                    edit::slide(clip, orig, if to * d > 0.0 { to } else { 0.0 }, limit);
                                }
                            }
                            FadeIn => {
                                let len = ((snapped_edge - clip.position) / frame).round() * frame;
                                clip.fade_in = len.clamp(0.0, (clip.duration - clip.fade_out).max(0.0));
                            }
                            FadeOut => {
                                let len = ((clip.position + clip.duration - snapped_edge) / frame).round() * frame;
                                clip.fade_out = len.clamp(0.0, (clip.duration - clip.fade_in).max(0.0));
                            }
                            Level => {
                                let f = (level_of(orig, cr.is_video).unwrap_or(1.0) - (p.y - press_y) / lane_h).clamp(0.0, 1.0);
                                if cr.is_video {
                                    clip.set_opacity(f);
                                } else {
                                    clip.gain_db = edit::level_db(f);
                                }
                            }
                        }
                        // R58: Options › Slip All Takes: the inactive takes slip along with the active one.
                        if opts.slip_all_takes && matches!(mode, Slip | SlipTrimLeft | SlipTrimRight) {
                            edit::slip_takes_along(clip, orig);
                        }
                    }
                }
                if let Some(c) = project.clip(&ds.id) {
                    ds.changed = *c != o;
                    if matches!(mode, TrimLeft | TrimRight | SlipTrimLeft | SlipTrimRight | StretchLeft | StretchRight) {
                        op = edit::trim_ripple(&ds.before, &o, c, &ds.ids, &tracks);
                    }
                }
            }
            if let Some(mode) = opts.ripple {
                edit::ripple_all(project, &op, mode);
            }
            // A fade handle on a crossfade sets that fade by hand: it is not reset to the overlap. A slip or a level
            // change leaves the events where they are.
            if opts.auto_crossfade && !matches!(ds.mode, DragMode::FadeIn | DragMode::FadeOut | DragMode::Slip | DragMode::Level) {
                edit::auto_crossfade(project, &ds.before, &ds.ids);
            }
            ds.op = op;
            project.modified = ds.before.modified; // marked on release, if anything changed
        }
    }
    // Envelope drag: Ctrl fine-adjusts values (a tenth as fast) and keeps the time; a point's time snaps (Shift: off)
    // or lands on a frame.
    if let Some(ed) = env_drag.as_mut() {
        if let Some(p) = response.interact_pointer_pos().filter(|_| response.dragged()) {
            let row = owner_row(project, &ed.track).and_then(|(v, i)| rows.iter().find(|r| r.is_video == v && r.idx == i));
            let mut df = row.map_or(0.0, |r| -envelopes::frac_of(r, p.y - ed.press_y));
            let fine = ui.input(|i| i.modifiers.command);
            if fine {
                df /= 10.0;
            }
            // Key times are the envelope's own (event- or transition-relative); snapping works on the timeline.
            let (start, scale) = edit::envelope_of(project, &ed.track, ed.kind).map_or((0.0, 1.0), |e| (e.1, e.2));
            let mut dt = 0.0;
            if !ed.segment && !fine {
                let k0 = start + ed.orig.points.keys.get(ed.grab).map_or(0.0, |k| k.t) * scale;
                let want = k0 + g.to_time(p.x) - ed.press_t;
                // Not to envelope points: the dragged ones are among them, where the last frame put them.
                let mut pts = edit::snap_points(project, None);
                pts.retain(|p| p.1 != edit::SnapKind::EnvelopePoint);
                let snap = if snap_on { g.snaps(pts).nearest_kind(want, SNAP_PX / g.pps) } else { None };
                st.snap = snap;
                let snap = snap.map(|s| s.0);
                dt = (snap.unwrap_or(if quantize && !shift { edit::quantize(want.max(0.0), fps) } else { want }) - k0) / scale;
            }
            let (orig, keys) = (&ed.orig, &ed.keys);
            ed.changed = edit::with_envelope(project, &ed.track, ed.kind, |e| edit::env_move(e, orig, keys, dt, df));
        }
    }
    // Empty-lane time selection (a right-drag), or scrubbing a drag that started on the ruler.
    if drag_state.is_none() && env_drag.is_none() && response.dragged() {
        let origin = ui.input(|i| i.pointer.press_origin());
        if let (Some(o), Some(p)) = (origin, response.interact_pointer_pos()) {
            if let Some(d) = st.loop_drag {
                let tp = ruler::snapped(ui, project, g.to_time(p.x), &g, snapping, &mut st);
                ruler::loop_drag_to(&mut project.timeline, d, tp);
            } else if g.band.contains(o) {
                project.timeline.cursor_position = cursor_at(g.to_time(p.x.clamp(g.lanes.min.x, g.lanes.max.x)));
            }
        }
    }
    if response.drag_stopped() {
        if let Some(ed) = env_drag.take() {
            if ed.changed {
                history.push(ed.before);
                project.mark_modified();
            }
        }
        // Envelope tool span: the points of the track's top envelope in its time span become the selection.
        if let (Some(o), Some(p)) = (st.env_span.take(), ui.input(|i| i.pointer.latest_pos())) {
            let (a, b) = (g.to_time(o.x.min(p.x)), g.to_time(o.x.max(p.x)));
            let tr = row_at(o.y).map(|r| &project.timeline.tracks(r.is_video)[r.idx]).filter(|t| !t.locked);
            let top = tr.and_then(|t| {
                let s = envelopes::shown(t, opts.hidden_envs, (a, b)).into_iter().rfind(|s| !s.locked && s.from <= b && s.to >= a)?;
                Some(EnvSel { keys: edit::keys_in_span(&s.env, s.key_t(a), s.key_t(b)), track: s.owner, kind: s.env.kind })
            });
            sel.env = top.filter(|s| !s.keys.is_empty());
        }
        if let Some(ds) = drag_state.take() {
            if ds.changed {
                history.push(ds.before);
                project.mark_modified();
                released_op = Some(ds.op).filter(|op| !op.is_empty());
            } else {
                // Nothing moved in the end: crossfades made on the way are dropped too.
                restore_edits(&mut project.timeline, &ds.before.timeline);
            }
        }
        // Rubber band: the events it touches become the selection (Ctrl adds them); the Selection tool also makes
        // its time span the time selection.
        if let (Some((o, add)), Some(p)) = (st.rubber.take(), ui.input(|i| i.pointer.latest_pos())) {
            let r = Rect::from_two_pos(o, p);
            let mut hits = clips_in_rect(project, &rows, &g, r);
            if click_groups {
                hits = edit::expand_groups(project, &hits);
            }
            if add {
                hits.retain(|h| !sel.clips.contains(h));
                sel.clips.extend(hits);
            } else {
                sel.clips = hits;
            }
            (sel.list_focus, sel.env) = (false, None);
            if tool == EditTool::Selection && r.width() >= 1.0 {
                project.timeline.loop_region = Some((g.to_time(r.min.x).max(0.0), g.to_time(r.max.x).max(0.0)));
            }
        }
        // R58: the Zoom tool's band: its time span fills the view, and the track it starts on scrolls to the top.
        if let (Some(o), Some(p)) = (st.zoom.take(), ui.input(|i| i.pointer.latest_pos())) {
            let r = Rect::from_two_pos(o, p);
            let (a, b) = (g.to_time(r.min.x).max(0.0), g.to_time(r.max.x));
            let tl = &mut project.timeline;
            if r.width() >= 4.0 && b > a {
                set_zoom(tl, g.lanes.width() as f64 / ((b - a) * BASE_PPS));
                tl.scroll_x = a;
            }
            if let Some(row) = row_at(r.min.y).filter(|_| r.height() >= 4.0) {
                *scroll_y = (row.top - g.lanes.min.y + *scroll_y).max(0.0);
            }
        }
        if st.loop_drag.take().is_some() && project.timeline.loop_region.is_some_and(|(a, b)| b - a < frame) {
            project.timeline.loop_region = None;
        }
    }

    // Media dragged from Project Media, the Trimmer, the Explorer window or Windows: the events the drop will add are
    // planned every frame for the ghost, at the start time snapped (or quantized) once, as the drop itself is.
    let drop_time = |project: &Project, x: f32| {
        let t = g.to_time(x).max(0.0);
        let s = if snapping { g.snaps(edit::snap_points(project, None)).nearest(t, SNAP_PX / g.pps) } else { None };
        s.unwrap_or(if quantize { edit::quantize(t, fps) } else { t })
    };
    let payload = response.dnd_hover_payload::<super::MediaDrag>();
    let pointer = if payload.is_some() { ui.input(|i| i.pointer.latest_pos()) } else { drops.os_pos };
    let mut ghost = pointer.filter(|p| g.lanes.contains(*p)).map(|p| {
        let target = row_at(p.y).map(|row| (row.is_video, row.idx));
        let time = drop_time(project, p.x);
        let items: Vec<(&MediaItem, Option<(f64, f64)>)> = match payload.as_deref() {
            Some(super::MediaDrag::Pool(idxs, range)) => idxs.iter().filter_map(|&i| project.media_pool.get(i)).map(|m| (m, *range)).collect(),
            // Files show once probed; until then only the indicator line.
            _ => drops.items.iter().flatten().map(|m| (m, None)).collect(),
        };
        (target, time, edit::plan_drop(&project.timeline, &items, target, time, drops.still_len))
    });
    if ghost.as_ref().is_some_and(|gh| gh.2.refused) && payload.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
    }
    // A plug-in tile dropped on the lanes: video FX on the video event under it, a transition on the edge or overlap
    // there, generated media at the drop time. One undo step; the FX window then opens on what it made.
    if let Some(d) = super::plugin_dropped(&response) {
        if let Some(p) = ui.input(|i| i.pointer.latest_pos()).filter(|p| g.lanes.contains(*p)) {
            use crate::engine::plugins::PluginKind;
            let (before, row) = (project.clone(), row_at(p.y).filter(|r| r.is_video));
            let track = row.map(|r| project.timeline.video_tracks[r.idx].id.clone());
            let (target, refused) = match d.kind {
                PluginKind::VideoFx => {
                    let ev = hit_clip(project, p)
                        .filter(|(cr, _)| cr.is_video)
                        .map(|(cr, _)| edit::FxTarget::Event(project.timeline.video_tracks[cr.track_idx].clips[cr.clip_idx].id.clone()));
                    (ev.filter(|t| d.add_to(project, t)), "Drop video FX on an unlocked video event, a video track header or the Video Preview.")
                }
                PluginKind::Transition => {
                    let tr = edit::transition_of(&d.fx);
                    let done = track.as_ref().is_some_and(|t| {
                        edit::set_transition(project, t, g.to_time(p.x).max(0.0), tr.clone(), opts.cut_overlap, opts.auto_crossfade)
                    });
                    // The event that took it: the last one whose transition is now this one and that changed.
                    let tl = &project.timeline;
                    let changed = |c: &&Clip| before.clip(&c.id) != Some(*c);
                    let clips = row.filter(|_| done).map_or(&[][..], |r| &tl.video_tracks[r.idx].clips[..]);
                    let into = clips.iter().rev().filter(changed).find(|c| c.transition.as_ref() == Some(&tr)).map(|c| c.id.clone());
                    let out = || {
                        clips
                            .iter()
                            .rev()
                            .filter(changed)
                            .find(|c| c.transition_out.as_ref() == Some(&tr))
                            .map(|c| format!("{}{}", c.id, edit::TRANSITION_OUT))
                    };
                    let why = "A transition goes on an event's start or end, a cut (with Automatic Crossfades on) or a crossfade on an unlocked video track.";
                    (into.or_else(out).map(edit::FxTarget::Transition), why)
                }
                PluginKind::Generator => {
                    let at = drop_time(project, p.x);
                    // Over a video track: on it; below the last track: on a new one; over an audio track: refused.
                    let track = match row_at(p.y) {
                        Some(r) if !r.is_video => None,
                        r => Some(r.map_or(project.timeline.video_tracks.len(), |r| r.idx)),
                    };
                    let id = track.and_then(|i| edit::insert_generated(project, Some(i), at, d.fx.clone(), &d.name, drops.still_len));
                    if let Some(id) = &id {
                        (sel.clips, sel.list_focus, sel.env) = (vec![id.clone()], false, None);
                    }
                    let why = if track.is_some() { "The track is locked." } else { "Drop generated media on a video track." };
                    (id.and_then(|id| project.clip(&id)?.media_id.clone()).map(edit::FxTarget::Media), why)
                }
                PluginKind::Compositor => {
                    let done = track.clone().filter(|id| edit::set_compositor(project, std::slice::from_ref(id), &d.fx));
                    (done.map(edit::FxTarget::Compositor), "Drop a compositor on an unlocked video track.")
                }
                PluginKind::AudioFx => (None, "Audio plug-ins are added with fx+ in an FX window."),
            };
            match target {
                Some(t) => {
                    history.push(before);
                    super::open_tool(ui.ctx(), super::ToolWin::Fx(t));
                }
                None => super::hint(ui.ctx(), refused),
            }
        }
    }
    let released = response.dnd_release_payload::<super::MediaDrag>();
    let right_drop = ui.input(|i| i.pointer.button_released(PointerButton::Secondary));
    let mut drop_menu = None;
    if released.is_some() || drops.os_dropped {
        if let Some((target, time, plan)) = ghost.take() {
            drops.os_dropped = false;
            match released.as_deref() {
                // A right-drag asks how to add the media first (VEGAS's drop menu).
                Some(drag @ (super::MediaDrag::Pool(..) | super::MediaDrag::File(_))) if right_drop && !plan.refused => {
                    let at = pointer.unwrap_or(g.lanes.center());
                    let (still_len, xfade) = (drops.still_len, opts.auto_crossfade);
                    let (idxs, range, files) = match drag {
                        super::MediaDrag::Pool(idxs, range) => (idxs.clone(), *range, Vec::new()),
                        super::MediaDrag::File(_) => (Vec::new(), None, drops.files.clone()),
                    };
                    drop_menu = Some((at, ctx::DropReq { target, time, idxs, range, files, still_len, xfade }));
                }
                Some(super::MediaDrag::Pool(..)) => {
                    let before = project.clone();
                    let ids = edit::apply_drop(project, plan, opts.auto_crossfade);
                    if !ids.is_empty() {
                        history.push(before);
                        (sel.clips, sel.list_focus, sel.env) = (ids, false, None);
                    }
                }
                // Files are placed by the app once probed, on the track (by id) and at the time of the drop.
                _ if !plan.refused => {
                    let track = target.map(|(v, i)| project.timeline.tracks(v)[i].id.clone());
                    drops.dropped_at = Some((drops.files.clone(), track, time, edit::DropMode::AcrossTime));
                }
                _ => {}
            }
        }
    }

    // Click: select the event under the pointer (Ctrl toggles, Shift adds the range on its track) and put the
    // cursor there, as VEGAS does; the clicked track gets the focus. A right-click on an unselected event selects
    // it, so the context menu acts on the clicked event.
    // A click on an envelope point selects it (Ctrl toggles it; a right-click keeps a selection it is in). A
    // double-click on the line (a click, with the Envelope tool) adds a point there. Events and the cursor stay.
    let clicks = response.clicked() || response.secondary_clicked() || response.double_clicked();
    let env_click = response.interact_pointer_pos().filter(|_| clicks).and_then(|p| env_hit(project, p).map(|h| (p, h)));
    // The event edge under the pointer (a trim zone): (event, its end edge, the edge's time).
    let edge_at = |project: &Project| {
        let (cr, mode) = hit_clip(project, response.interact_pointer_pos()?)?;
        let c = &project.timeline.tracks(cr.is_video)[cr.track_idx].clips[cr.clip_idx];
        match mode {
            DragMode::TrimLeft => Some((c.id.clone(), false, c.position)),
            DragMode::TrimRight => Some((c.id.clone(), true, c.position + c.duration)),
            _ => None,
        }
    };
    if let Some((p, h)) = env_click {
        let (id, kind) = (h.owner.clone(), h.kind);
        let mut keys = sel.env.take().filter(|s| s.track == id && s.kind == kind).map_or(Vec::new(), |s| s.keys);
        if let Some(k) = h.point {
            if response.clicked() && ui.input(|i| i.modifiers.command) {
                if let Some(j) = keys.iter().position(|x| *x == k) {
                    keys.remove(j);
                } else {
                    keys.push(k);
                }
            } else if !(response.secondary_clicked() && keys.contains(&k)) {
                keys = vec![k];
            }
            sel.env = Some(EnvSel { track: id, kind, keys }).filter(|s| !s.keys.is_empty());
        } else if response.double_clicked() || (tool == EditTool::Envelope && response.clicked()) {
            let (start, scale) = edit::envelope_of(project, &id, kind).map_or((0.0, 1.0), |e| (e.1, e.2));
            let t = (cursor_at(g.to_time(p.x)) - start) / scale;
            let (before, mut k) = (project.clone(), 0);
            if edit::edit_envelope(project, &id, kind, |e| {
                k = edit::env_insert(e, t, e.at(t));
                true
            }) {
                history.push(before);
                sel.env = Some(EnvSel { track: id, kind, keys: vec![k] });
            }
        }
    } else if tool == EditTool::Zoom && response.clicked() && response.interact_pointer_pos().is_some_and(|p| g.lanes.contains(p)) {
        // R58: a Zoom tool click zooms in twice around the pointer.
        if let Some(pos) = response.interact_pointer_pos() {
            let tl = &mut project.timeline;
            let px = (pos.x - g.lanes.min.x) as f64;
            let anchor = g.scroll_x + px / g.pps;
            set_zoom(tl, tl.zoom * 2.0);
            tl.scroll_x = (anchor - px / (tl.zoom * BASE_PPS)).max(0.0);
        }
    } else if let Some(owner) = response
        .interact_pointer_pos()
        .filter(|_| response.double_clicked() && tool.normal())
        .and_then(|p| expanded_transition_at(project, &g, &rows, p))
    {
        // R2: a double-click on a transition in an expanded track's transition row opens its properties (its FX
        // window), as a click on the transition does in VEGAS's expanded view.
        crate::ui::open_tool(ui.ctx(), crate::ui::ToolWin::Fx(edit::FxTarget::Transition(owner)));
    } else if response.double_clicked() && tool.normal() && edge_at(project).is_some() {
        // VEGAS: a double-click on an event's edge enters edge-trimming mode on that edge (as [ or ] would), with the
        // event selected and the cursor on the edge.
        if let Some((id, end, at)) = edge_at(project) {
            project.timeline.cursor_position = at;
            (sel.clips, sel.env, sel.list_focus) = (vec![id.clone()], None, false);
            sel.edge = Some(super::EdgeSel { clip: id, end, expanded: false });
        }
    } else if response.clicked() || response.secondary_clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            if g.lanes.contains(pos) || (response.secondary_clicked() && !g.band.contains(pos)) {
                let hit = hit_clip(project, pos).map(|(cr, _)| cr).filter(|_| tool != EditTool::Envelope);
                let m = ui.input(|i| i.modifiers);
                if g.lanes.contains(pos) {
                    // Any click in the lanes (also below the last track) takes the focus from the track list and
                    // drops the envelope point selection.
                    sel.list_focus = false;
                    sel.env = None;
                    if let Some(row) = row_at(pos.y) {
                        sel.tracks = vec![project.timeline.tracks(row.is_video)[row.idx].id.clone()];
                    }
                }
                match &hit {
                    Some(cr) if response.secondary_clicked() => {
                        let id = &project.timeline.tracks(cr.is_video)[cr.track_idx].clips[cr.clip_idx].id;
                        // A selected event stays selected and becomes the focus (last), so the menu acts on it.
                        if let Some(k) = sel.clips.iter().position(|c| c == id) {
                            let f = sel.clips.remove(k);
                            sel.clips.push(f);
                        } else {
                            sel.clips = vec![id.clone()];
                        }
                    }
                    Some(cr) => click_select(project, sel, cr, m.command, m.shift, click_groups),
                    None if !(m.command || m.shift) => sel.clips.clear(),
                    None => {}
                }
                // An event's fx button and a video event's Pan/Crop and Generated Media buttons open their windows.
                if let (Some(cr), Some(row), true) = (&hit, row_at(pos.y), response.clicked()) {
                    use super::icons::Icon;
                    let track = &project.timeline.tracks(cr.is_video)[cr.track_idx];
                    let c = &track.clips[cr.clip_idx];
                    let (x0, x1) = (g.to_x(c.position).round(), g.to_x(c.position + c.duration).round());
                    let (top, bottom) = ev_span(&row, track_layers(track).map(|l| l[cr.clip_idx]));
                    let r = Rect::from_min_max(pos2(x0, top), pos2(x1.max(x0 + 1.0), bottom));
                    let generated = generated_media(project, c);
                    let win =
                        events::buttons(&t, r, cr.is_video, generated.is_some()).into_iter().find(|(_, b)| b.contains(pos)).and_then(|(icon, _)| {
                            match icon {
                                Icon::PanCrop => Some(super::ToolWin::PanCrop(c.id.clone())),
                                Icon::TrackFx => Some(super::ToolWin::Fx(edit::FxTarget::Event(c.id.clone()))),
                                Icon::GeneratedMedia => generated.map(|m| super::ToolWin::Fx(edit::FxTarget::Media(m))),
                                _ => None,
                            }
                        });
                    if let Some(w) = win {
                        super::open_tool(ui.ctx(), w);
                    } else if tool == EditTool::SplitTrim && !is_locked(project, cr) {
                        // R58: a Split Trim click splits the event (and its group) there; one undo step.
                        let id = project.timeline.tracks(cr.is_video)[cr.track_idx].clips[cr.clip_idx].id.clone();
                        let ids = if click_groups { edit::expand_groups(project, &[id]) } else { vec![id] };
                        let (before, at) = (project.clone(), cursor_at(g.to_time(pos.x)));
                        if edit::split_trim(project, &ids, at, at, frame) {
                            history.push(before);
                        }
                    }
                }
                if response.clicked() {
                    project.timeline.cursor_position = cursor_at(g.to_time(pos.x));
                }
            } else if response.clicked() && g.band.contains(pos) {
                project.timeline.cursor_position = cursor_at(g.to_time(pos.x));
            } else if response.clicked() && g.list.contains(pos) {
                sel.tracks.clear();
            }
        }
    }
    // 1–9, 0 jump to marker N through the keymap (§7).

    // Right-click menus for every part of the timeline (§6.8–6.10).
    ctx::menu(
        ui,
        &response,
        &g,
        &rows,
        &heads,
        project,
        history,
        sel,
        &mut st,
        env_on.then_some(opts.hidden_envs),
        (opts.cut_overlap, opts.auto_crossfade),
        drop_menu,
        drops,
    );

    let (mut rows, mut heads, content) = rows_of(project, &g, scroll_y);
    // A drop that adds video tracks: the audio rows move down to show where they will go.
    if let Some((_, _, plan)) = &ghost {
        let dy = added_tracks(&project.timeline, plan, true) as f32 * t.m.video_track_h;
        rows.iter_mut().filter(|r| !r.is_video).for_each(|r| r.top += dy);
        heads.iter_mut().filter(|h| !h.is_video).for_each(|h| h.top += dy);
    }

    // ---- Painting ----

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.frame);
    // Dotted splitter between the track list and the lanes (Vegas 6).
    super::widgets::dotted_splitter(&painter, split, false, &t.metal);
    let pl = painter.with_clip_rect(g.lanes);
    pl.rect_filled(g.lanes, 0.0, t.empty_lane_bg);
    for row in &rows {
        let lane = Rect::from_x_y_ranges(g.lanes.x_range(), Rangef::new(row.top, row.top + row.h - 2.0));
        pl.rect_filled(lane, 0.0, t.lane_bg);
        pl.rect_filled(Rect::from_x_y_ranges(g.lanes.x_range(), Rangef::new(lane.max.y, lane.max.y + 1.0)), 0.0, t.track_separator);
        pl.rect_filled(Rect::from_x_y_ranges(g.lanes.x_range(), Rangef::new(lane.max.y + 1.0, lane.max.y + 2.0)), 0.0, t.track_separator_2);
    }
    for h in &heads {
        let y = h.top + GROUP_H - 2.0;
        pl.rect_filled(Rect::from_x_y_ranges(g.lanes.x_range(), Rangef::new(y, y + 1.0)), 0.0, t.track_separator);
        pl.rect_filled(Rect::from_x_y_ranges(g.lanes.x_range(), Rangef::new(y + 1.0, y + 2.0)), 0.0, t.track_separator_2);
    }
    ruler::paint_grid(&pl, &g);

    let hover_ref = hovered_clip.map(|(cr, _)| cr).or_else(|| drag_state.as_ref().and_then(|d| project.find_clip(&d.id)));
    let selected: std::collections::HashSet<&str> = sel.clips.iter().map(String::as_str).collect();
    let links = edit::sync_link_marks(project); // R58
    for row in &rows {
        if row.top > g.lanes.max.y || row.top + row.h < g.lanes.min.y {
            continue;
        }
        let track = &project.timeline.tracks(row.is_video)[row.idx];
        // Muted by itself or its group; a video track out of the preview (Show in Preview off) looks muted too.
        let track_dim = project.timeline.switches(track).0 || !track.visible;
        let lane = Rect::from_x_y_ranges(g.lanes.x_range(), Rangef::new(row.top, row.top + row.h - 2.0)).intersect(g.lanes);
        let pe = pl.with_clip_rect(lane);
        let layers = track_layers(track);
        if layers.is_some() {
            // R58 / R2: Expand Track Layers: the A row, the transition row (shaded) and the B row, with lines between.
            let (a, b) = xfade_row(row);
            pe.rect_filled(Rect::from_x_y_ranges(lane.x_range(), Rangef::new(a, b)), 0.0, t.track_separator.gamma_multiply(0.35));
            for y in [a, b] {
                pe.hline(lane.x_range(), y, Stroke::new(1.0_f32, t.track_separator));
            }
        }
        for (j, clip) in track.clips.iter().enumerate() {
            let (x0, x1) = (g.to_x(clip.position), g.to_x(clip.position + clip.duration));
            if x1 < g.lanes.min.x || x0 > g.lanes.max.x {
                continue;
            }
            let same = |c: &ClipRef| c.is_video == row.is_video && c.track_idx == row.idx && c.clip_idx == j;
            let media = clip.media_id.as_deref().and_then(|id| project.media_pool.iter().find(|m| m.id == id));
            let wave = media.filter(|m| !row.is_video && m.sample_rate.is_some()).and_then(|m| waves.get(m));
            let pic = media.filter(|m| matches!(m.media_type, MediaType::Video | MediaType::Image));
            let aspect = pic.and_then(|m| Some(m.width? as f32 / m.height?.max(1) as f32)).unwrap_or(16.0 / 9.0);
            let (top, bottom) = ev_span(row, layers.as_ref().map(|l| l[j]));
            let ev = Ev {
                rect: Rect::from_min_max(pos2(x0.round(), top), pos2(x1.round().max(x0.round() + 1.0), bottom)),
                clip,
                color: t.track_color_of(track.color, row.num),
                is_video: row.is_video,
                still: pic.is_some_and(|m| m.media_type == MediaType::Image),
                aspect,
                selected: selected.contains(clip.id.as_str()),
                hovered: hover_ref.as_ref().is_some_and(same),
                ripple: opts.ripple.is_some(),
                level: level_of(clip, row.is_video),
                dim: track_dim || clip.muted,
                generated: media.is_some_and(|m| m.generator.is_some()),
                pps: g.pps,
                fps,
                wave_zoom: opts.wave_zoom,
                loop_len: media.and_then(|m| edit::loop_len(clip, m)),
                offset: media.map_or(0.0, |m| m.file_time(0.0)),
                empty: clip.media_id.is_none() && !clip.adjustment,
                offline: media.is_some_and(|m| m.generator.is_none() && m.offline()),
                marks: media
                    .filter(|m| opts.media_markers && (!m.markers.is_empty() || m.scenes.is_some()))
                    .map_or(Vec::new(), |m| events::media_marks(clip, m)),
                regions: media.filter(|m| opts.media_markers && !m.regions.is_empty()).map_or(Vec::new(), |m| events::media_region_marks(clip, m)),
                labels: opts.marker_labels,
                length: opts.event_length.then(|| ruler::short_tc(clip.duration, fps)),
                sync_off: events::sync_tag(project, clip, fps),
                link: links.get(&clip.id).copied(),
            };
            let mut thumb = |src: f64| pic.and_then(|m| thumbs.get(m, src)).map(|tex| tex.id());
            paint_event(&pe, &t, &ev, t.lane_bg, wave, &mut thumb);
        }
        if row.is_video {
            paint_transitions(&pe, &t, &g, row, &track.clips, layers.is_some());
        }
    }
    paint_edge_bracket(&pl, &g, &rows, project, sel.edge.as_ref());
    if opts.show_envelopes {
        envelopes::paint(&pl, &t, &g, &rows, project, sel.env.as_ref(), hovered_env.as_ref(), opts.hidden_envs);
        // The value of the point being dragged (or hovered); the context menu may have removed it this frame.
        let point = |owner: &str, kind, k: usize| {
            let (v, i) = owner_row(project, owner)?;
            let (e, start, scale) = edit::envelope_of(project, owner, kind)?;
            let key = e.points.keys.get(k)?;
            Some((v, i, kind, start + key.t * scale, key.v, owner.to_string()))
        };
        let tip = env_drag.as_ref().and_then(|ed| point(&ed.track, ed.kind, ed.grab));
        let tip = tip.or_else(|| hovered_env.as_ref().and_then(|h| point(&h.owner, h.kind, h.point?)));
        if let Some((v, i, kind, kt, kv, owner)) = tip {
            if let Some(row) = rows.iter().find(|r| r.is_video == v && r.idx == i) {
                paint_fade_tag(
                    &pl,
                    &t,
                    pos2(g.to_x(kt) + 6.0, envelopes::y_of(row, kind, kv) - 18.0),
                    envelopes::value_label(project, &owner, kind, kv),
                );
            }
        }
    }
    if let (Some(o), Some(p), Some(r)) = (st.env_span, ui.input(|i| i.pointer.latest_pos()), st.env_span.and_then(|o| row_at(o.y))) {
        let x = Rangef::new(o.x.min(p.x), o.x.max(p.x));
        pl.rect_filled(Rect::from_x_y_ranges(x, Rangef::new(r.top, r.top + r.h - 2.0)), 0.0, t.accent.gamma_multiply(0.25));
    }
    ruler::paint_marker_lines(&pl, &g, project);
    if let (Some(o), Some(p)) = (st.rubber.map(|r| r.0).or(st.zoom), ui.input(|i| i.pointer.latest_pos())) {
        let r = Rect::from_two_pos(o, p);
        let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        pl.extend(Shape::dashed_line(&pts, Stroke::new(1.0_f32, t.accent), 4.0, 3.0));
    }
    if let Some(s) = st.snap {
        paint_snap(&painter, &g, &rows, project, s, drag_state.as_ref().map_or(&[], |d| d.ids.as_slice()));
    }
    if let Some((target, time, plan)) = &ghost {
        paint_ghost(&pl, &g, &rows, project, *target, plan);
        let x = g.to_x(*time).floor();
        pl.rect_filled(Rect::from_min_max(pos2(x - 1.0, g.lanes.min.y), pos2(x + 1.0, g.lanes.max.y)), 0.0, t.accent);
    }

    tracks::paint(&painter, &g, &rows, &heads, project, sel);
    tracks::paint_reorder(&painter, &g, &rows, &st);
    let display = Rect::from_min_size(rect.min, vec2(header_w, t.m.time_display_h.min(t.m.band_h)));
    ruler::draw_time_display(&painter, display, project, crumbs.len() > 1, opts.time_colors, crate::ui::time_text(ui.ctx()).as_deref());
    if crumbs.len() > 1 {
        breadcrumb(ui, display, crumbs);
    }
    ruler::paint_band(&painter, &g, project, st.loop_drag.is_some());
    ruler::paint_selection(&painter, &g, project.timeline.loop_region);
    ruler::paint_playhead(&painter, &g, project.timeline.cursor_position, opts.ripple.is_some());
    // Length tag while dragging a fade; the level ("-3.2 dB", "48.1%") or the rate while dragging those.
    if let Some(ds) = drag_state.as_ref() {
        if let Some((cr, c)) = project.find_clip(&ds.id).zip(project.clip(&ds.id)) {
            let mid = g.to_x(c.position + c.duration * 0.5);
            let tag = match ds.mode {
                DragMode::FadeIn => Some((ruler::short_tc(c.fade_in, fps), g.to_x(c.position + c.fade_in) + 4.0)),
                DragMode::FadeOut => Some((ruler::short_tc(c.fade_out, fps), g.to_x(c.position + c.duration - c.fade_out) - 44.0)),
                DragMode::Level if cr.is_video => Some((format!("{:.1}%", c.opacity() * 100.0), mid)),
                DragMode::Level if c.gain_db <= -120.0 => Some(("-Inf dB".into(), mid)),
                DragMode::Level => Some((format!("{:.1} dB", c.gain_db), mid)),
                DragMode::StretchLeft | DragMode::StretchRight => Some((format!("Rate {:.1}%", c.rate * 100.0), mid)),
                _ => None,
            };
            if let (Some((text, x)), Some(row)) = (tag, rows.iter().find(|r| r.is_video == cr.is_video && r.idx == cr.track_idx)) {
                paint_fade_tag(&pl, &t, pos2(x, row.top + row.h * 0.5 - 7.0), text);
            }
        }
    }
    scroll::paint(&painter, &g, content, project, *scroll_y);
    // The timeline is a framed chrome panel on the slate, as the dock windows (UI_SPEC.md §5 Panel frame).
    super::widgets::frame_edge(&painter, rect, t.m.r_frame as f32, t.frame);
    if bus_h > 0.0 {
        bus::show(ui, &g, project, history, opts.hidden_envs, &bus_rows, bus_h);
    }

    rename_box(ui, &g, &rows, &heads, project, history, &mut st);
    ui.data_mut(|d| d.insert_temp(sid, st));
    released_op
}

/// (is video, index) of the track an envelope's owner (a track, or an event: `edit::envelope_of`) is on.
fn owner_row(project: &Project, owner: &str) -> Option<(bool, usize)> {
    let owner = edit::owner_base(owner); // R8c: an FX envelope is on its track
    project.find_track(owner).or_else(|| project.find_clip(edit::split_owner(owner).0).map(|r| (r.is_video, r.track_idx)))
}

/// The id of event `c`'s media when it is generated.
fn generated_media(project: &Project, c: &Clip) -> Option<String> {
    let id = c.media_id.as_ref()?;
    project.media_pool.iter().find(|m| m.id == *id && m.generator.is_some()).map(|m| m.id.clone())
}

/// The Transition Progress colour (spec §2 envelope colours).
const TRANSITION: Color32 = Color32::from_rgb(0xBF, 0x7F, 0xD3);

/// Each transition on a video row: its overlap (or a lone one's fade-in, or the fade-out of one out to nothing)
/// tinted, with the plug-in's name.
fn paint_transitions(p: &Painter, t: &Theme, g: &Geo, row: &Row, clips: &[Clip], expanded: bool) {
    let (t0, t1) = (g.to_time(p.clip_rect().min.x), g.to_time(p.clip_rect().max.x));
    // R2: with expanded layers they sit in the transition row between the A and B rows.
    let (top, bottom) = if expanded { xfade_row(row) } else { (row.top + 1.0, row.top + row.h - 2.0) };
    // Off-screen events are skipped before the overlap search, which scans the track.
    for c in clips.iter().filter(|c| c.position <= t1 && c.position + c.duration >= t0) {
        for (tr, out) in [(&c.transition, false), (&c.transition_out, true)] {
            let Some((start, len)) = edit::transition_span(clips, c, out) else { continue };
            let r = Rect::from_min_max(pos2(g.to_x(start), top), pos2(g.to_x(start + len), bottom));
            if !r.intersects(p.clip_rect()) {
                continue;
            }
            let Some(tr) = tr else {
                // R2: a crossfade with no transition on it shows as one in the transition row: the fade-out and fade-in
                // lines crossing, as VEGAS draws an overlap there.
                let overlap = !out && clips.iter().any(|a| a.position < c.position && a.position + a.duration > c.position);
                if expanded && overlap {
                    let s = Stroke::new(1.0_f32, t.text);
                    p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, t.track_separator), StrokeKind::Inside);
                    p.line_segment([r.left_top(), r.right_bottom()], s);
                    p.line_segment([r.left_bottom(), r.right_top()], s);
                }
                continue;
            };
            p.rect_filled(r, 0.0, TRANSITION.gamma_multiply(0.45));
            p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, TRANSITION), StrokeKind::Inside);
            let name = crate::engine::plugins::find(&tr.plugin).map_or(tr.plugin.as_str(), |i| i.name);
            p.with_clip_rect(r.intersect(p.clip_rect())).text(r.center(), Align2::CENTER_CENTER, name, t.font(t.font.ui), t.text_bright);
        }
    }
}

/// The level handle's height (0..=1): gain as an amplitude (audio) or opacity (video). None when an opacity envelope
/// with several keys hides it.
fn level_of(c: &Clip, video: bool) -> Option<f32> {
    if !video {
        return Some(crate::engine::keyframes::db_to_gain(c.gain_db).min(1.0));
    }
    let keys = c.envelopes.iter().find(|e| e.kind == EnvKind::Opacity).map_or(0, |e| e.points.keys.len());
    (keys <= 1).then(|| c.opacity())
}

/// Left-click on event `cr`: replace the selection, Ctrl toggles it, Shift selects every event on its track between
/// the focus event and it (a plain click when the focus is on another track). The clicked event becomes the focus.
/// With `group`, the clicked events' groups come along.
fn click_select(project: &Project, sel: &mut Selection, cr: &ClipRef, ctrl: bool, shift: bool, group: bool) {
    let track = &project.timeline.tracks(cr.is_video)[cr.track_idx];
    let id = track.clips[cr.clip_idx].id.clone();
    let with_mates = |ids: Vec<String>| if group { edit::expand_groups(project, &ids) } else { ids };
    let focus = sel.clips.last().and_then(|f| track.clips.iter().find(|c| c.id == *f));
    if ctrl {
        let (members, was) = (with_mates(vec![id.clone()]), sel.clips.contains(&id));
        sel.clips.retain(|s| !members.contains(s));
        if !was {
            sel.clips.extend(members);
        }
    } else if let Some(f) = focus.filter(|_| shift) {
        let c = &track.clips[cr.clip_idx];
        let (a, b) = (f.position.min(c.position), f.position.max(c.position));
        let mut range: Vec<String> = track.clips.iter().filter(|e| e.position >= a && e.position <= b && e.id != id).map(|e| e.id.clone()).collect();
        range.push(id);
        sel.clips = with_mates(range);
    } else {
        sel.clips = with_mates(vec![id]);
    }
}

/// Events whose rectangles meet `rect` (the rubber band) on the rows shown; an empty rectangle meets none.
fn clips_in_rect(project: &Project, rows: &[Row], g: &Geo, rect: Rect) -> Vec<String> {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for row in rows {
        for c in &project.timeline.tracks(row.is_video)[row.idx].clips {
            let ev = Rect::from_min_max(pos2(g.to_x(c.position), row.top + 1.0), pos2(g.to_x(c.position + c.duration), row.top + row.h - 2.0));
            if ev.intersects(rect) {
                out.push(c.id.clone());
            }
        }
    }
    out
}

/// The colour of snap type `k` (Preferences › Display › Snap Colors).
fn snap_color(t: &theme::Theme, k: edit::SnapKind) -> Color32 {
    use edit::SnapKind as K;
    let s = &t.snap;
    match k {
        K::Cursor => s.cursor,
        K::EnvelopePoint => s.envelope_point,
        K::Loop => s.loop_,
        K::DragOrigin => s.drag_origin,
        K::Marker => s.marker,
        K::Region => s.region,
        K::CdIndex => s.cd_index,
        K::CdTrack => s.cd_track,
        K::CommandMarker => s.command_marker,
        K::Event => s.event,
        K::EventFade => s.event_fade,
        K::Grid => s.grid,
    }
}

/// Where the snap indicator of `(s, kind)` runs: across the target's tracks for an event edge or fade (the tracks with
/// such a point there), else (and when none is shown) the full height (§5.9.7).
fn snap_spans(rows: &[Row], project: &Project, (s, kind): (f64, edit::SnapKind), exclude: &[String], full: Rangef) -> Vec<Rangef> {
    let near = |v: f64| (v - s).abs() < 1e-9;
    let hit = |c: &Clip| match kind {
        edit::SnapKind::Event => near(c.position) || near(c.position + c.duration),
        _ => (c.fade_in > 0.0 && near(c.position + c.fade_in)) || (c.fade_out > 0.0 && near(c.position + c.duration - c.fade_out)),
    };
    let spans: Vec<Rangef> = rows
        .iter()
        .filter(|r| kind.on_track() && project.timeline.tracks(r.is_video)[r.idx].clips.iter().any(|c| !exclude.contains(&c.id) && hit(c)))
        .map(|r| Rangef::new(r.top, r.top + r.h - 2.0))
        .collect();
    if spans.is_empty() { vec![full] } else { spans }
}

/// Vertical snap indicator in the colour of the kind of point snapped to (each of the 12 Snap Colors): across the
/// target track for event edges and fades, the full height for the rest (§5.9.7).
fn paint_snap(p: &Painter, g: &Geo, rows: &[Row], project: &Project, snap: (f64, edit::SnapKind), exclude: &[String]) {
    let t = theme::get();
    let s = snap.0;
    let full = Rangef::new(g.band.max.y - t.m.ruler_h, g.lanes.max.y);
    let (color, spans) = (snap_color(&t, snap.1), snap_spans(rows, project, snap, exclude, full));
    let x = g.to_x(s).floor();
    let p = p.with_clip_rect(Rect::from_x_y_ranges(g.lanes.x_range(), full).intersect(p.clip_rect()));
    for span in spans {
        p.rect_filled(Rect::from_x_y_ranges(Rangef::new(x - 1.5, x + 2.5), span), 0.0, color.gamma_multiply(0.35));
        p.rect_filled(Rect::from_x_y_ranges(Rangef::new(x, x + 1.0), span), 0.0, color);
    }
}

/// How many tracks of kind `v` (video when true) the drop `plan` adds.
fn added_tracks(tl: &Timeline, plan: &edit::DropPlan, v: bool) -> usize {
    plan.events.iter().filter(|e| e.0 == v).map(|e| e.1 + 1).max().unwrap_or(0).saturating_sub(tl.tracks(v).len())
}

/// Red for a drop that a locked track refuses (no theme token: VEGAS itself shows only the "no" cursor).
const REFUSED: Color32 = Color32::from_rgb(0xD0, 0x40, 0x38);

/// Ghost of a media drop: a translucent event (track colour, name, real length) on each row it lands on and a
/// dashed row below the last track for each track it adds; red, with the target row tinted, when a locked track
/// refuses it.
fn paint_ghost(p: &Painter, g: &Geo, rows: &[Row], project: &Project, target: Option<(bool, usize)>, plan: &edit::DropPlan) {
    let t = theme::get();
    let tl = &project.timeline;
    // New video tracks go after the last video track (the audio rows were moved down for them), new audio tracks
    // after the last row; `num` is the row number each will have, for its colour.
    let nv = added_tracks(tl, plan, true);
    let bottom = |v: bool| rows.iter().rev().find(|r| r.is_video == v).map(|r| r.top + r.h);
    let video_end = bottom(true).or(rows.first().map(|r| r.top - nv as f32 * t.m.video_track_h)).unwrap_or(g.lanes.min.y);
    let audio_end = bottom(false).unwrap_or(video_end + nv as f32 * t.m.video_track_h);
    let mut extra: Vec<Row> = Vec::new();
    for (v, mut y, num, h) in [(true, video_end, tl.video_tracks.len(), t.m.video_track_h), (false, audio_end, rows.len() + nv, t.m.audio_track_h)] {
        for k in 0..added_tracks(tl, plan, v) {
            extra.push(Row { is_video: v, idx: tl.tracks(v).len() + k, num: num + k, top: y, h });
            y += h;
        }
    }
    let lane = |r: &Row| Rect::from_x_y_ranges(g.lanes.x_range(), Rangef::new(r.top, r.top + r.h - 2.0));
    let stroke = Stroke::new(1.0_f32, if plan.refused { REFUSED } else { t.text_dim });
    for r in &extra {
        let b = lane(r).shrink(1.0);
        p.extend(Shape::dashed_line(&[b.left_top(), b.right_top(), b.right_bottom(), b.left_bottom(), b.left_top()], stroke, 6.0, 4.0));
    }
    if let Some(r) = target.filter(|_| plan.refused).and_then(|(v, i)| rows.iter().find(|r| r.is_video == v && r.idx == i)) {
        p.rect_filled(lane(r), 0.0, REFUSED.gamma_multiply(0.25));
    }
    for (v, i, c) in &plan.events {
        let Some(r) = rows.iter().chain(&extra).find(|r| r.is_video == *v && r.idx == *i) else { continue };
        let color =
            if plan.refused { REFUSED } else { t.track_color_of(project.timeline.tracks(r.is_video).get(r.idx).and_then(|t| t.color), r.num) };
        let x0 = g.to_x(c.position);
        let ev = Rect::from_min_max(pos2(x0, r.top + 1.0), pos2(g.to_x(c.position + c.duration).max(x0 + 1.0), r.top + r.h - 2.0));
        p.rect_filled(ev, 0.0, color.gamma_multiply(0.5));
        p.rect_stroke(ev, 0.0, Stroke::new(1.0_f32, color), StrokeKind::Inside);
        p.with_clip_rect(ev.intersect(p.clip_rect())).text(ev.min + vec2(4.0, 3.0), Align2::LEFT_TOP, &c.name, t.font(t.font.ui), t.text_bright);
    }
}

/// Inline rename box for a track name (double-click the header's top-left), a marker (double-click its tag) or an
/// event's active take (over its label).
fn rename_box(ui: &mut Ui, g: &Geo, rows: &[Row], heads: &[Head], project: &mut Project, history: &mut History, st: &mut TlState) {
    if let Some(c) = ui.data_mut(|d| d.remove_temp::<String>(rename_id())).and_then(|id| project.clip(&id)) {
        (st.rename, st.rename_focused) = (Some((Rename::Event(c.id.clone()), c.name.clone())), false);
    }
    let Some((target, mut buf)) = st.rename.take() else {
        st.rename_focused = false;
        return;
    };
    let t = theme::get();
    let at = match &target {
        &Rename::Track(v, i) => rows.iter().find(|r| r.is_video == v && r.idx == i).map(|r| {
            let x = g.rect.min.x + t.m.color_strip_w + 4.0;
            Rect::from_min_size(pos2(x, r.top + 2.0), vec2((g.header_w - t.m.color_strip_w - 80.0).max(60.0), 18.0))
        }),
        Rename::Group(id) => heads
            .iter()
            .find(|h| project.timeline.track_groups[h.group].id == *id)
            .map(|h| Rect::from_min_size(pos2(g.rect.min.x + 20.0, h.top + 1.0), vec2((g.header_w - 80.0).max(60.0), 18.0))),
        &Rename::Marker(i) => project.timeline.markers.get(i).map(|m| {
            let (_, marker_r, _) = ruler::band_rows(g.band);
            Rect::from_min_size(pos2(g.to_x(m.position) + 14.0, marker_r.min.y - 2.0), vec2(160.0, 18.0))
        }),
        &Rename::Region(i) => project.timeline.regions.get(i).map(|r| {
            let (_, marker_r, _) = ruler::band_rows(g.band);
            Rect::from_min_size(pos2(g.to_x(r.start).floor() + 14.0, marker_r.min.y - 2.0), vec2(160.0, 18.0))
        }),
        Rename::Event(id) => project.find_clip(id).zip(project.clip(id)).and_then(|(r, c)| {
            let row = rows.iter().find(|w| w.is_video == r.is_video && w.idx == r.track_idx)?;
            let x = g.to_x(c.position).max(g.lanes.min.x) + 2.0;
            Some(Rect::from_min_size(pos2(x, row.top + 2.0), vec2(200.0, 18.0)))
        }),
    };
    let Some(at) = at else { return };
    let resp = ui.put(at, TextEdit::singleline(&mut buf).font(t.font(t.font.ui)).margin(vec2(2.0, 1.0)));
    if !st.rename_focused {
        resp.request_focus();
        st.rename_focused = true;
    }
    if resp.lost_focus() {
        st.rename_focused = false;
        let clip = |id: &str| project.find_clip(id).map(|r| (r.is_video, r.track_idx, r.clip_idx));
        let old = match &target {
            &Rename::Track(v, i) => project.timeline.tracks(v).get(i).map(|t| &t.name),
            Rename::Group(id) => project.timeline.track_groups.iter().find(|g| g.id == *id).map(|g| &g.name),
            &Rename::Marker(i) => project.timeline.markers.get(i).map(|m| &m.name),
            &Rename::Region(i) => project.timeline.regions.get(i).map(|r| &r.name),
            Rename::Event(id) => project.clip(id).map(|c| &c.name),
        };
        // An unchanged name is no edit (no undo step).
        if !ui.input(|i| i.key_pressed(Key::Escape)) && old.is_some_and(|o| *o != buf) {
            let at = if let Rename::Event(id) = &target { clip(id) } else { None };
            history.push(project.clone());
            match target {
                Rename::Track(v, i) => project.timeline.tracks_mut(v)[i].name = buf,
                Rename::Group(id) => {
                    if let Some(g) = project.timeline.track_groups.iter_mut().find(|g| g.id == id) {
                        g.name = buf;
                    }
                }
                Rename::Marker(i) => project.timeline.markers[i].name = buf,
                Rename::Region(i) => project.timeline.regions[i].name = buf,
                Rename::Event(_) => {
                    if let Some((v, i, j)) = at {
                        project.timeline.tracks_mut(v)[i].clips[j].name = buf;
                    }
                }
            }
            project.mark_modified();
        }
    } else {
        st.rename = Some((target, buf));
    }
}

/// R6b: where a breadcrumb click asks to go (0 = the top project), for the app.
const CRUMB: &str = "milan_nested_crumb";

/// R6b (Preferences › General, off by default; VEGAS names the nested timeline in the title bar only): the projects
/// from the top one to the nested timeline shown, along the top of the time display; a click on one goes up to it.
fn breadcrumb(ui: &Ui, r: Rect, crumbs: &[String]) {
    let t = theme::get();
    let font = t.font(t.font.ui);
    let p = ui.painter().with_clip_rect(r);
    let mut x = r.min.x + 10.0;
    for (k, name) in crumbs.iter().enumerate() {
        let last = k + 1 == crumbs.len();
        if k > 0 {
            let g = p.layout_no_wrap(" \u{203A} ".into(), font.clone(), t.lcd.text_dim);
            let w = g.size().x;
            p.galley(pos2(x, r.min.y + 5.0), g, t.lcd.text_dim);
            x += w;
        }
        // Inside the time display's LCD well: LCD text, the timeline shown brightest.
        let g = p.layout_no_wrap(name.clone(), font.clone(), if last { t.lcd.text_hi } else { t.lcd.text });
        let at = Rect::from_min_size(pos2(x, r.min.y + 5.0), g.size());
        x += g.size().x;
        p.galley(at.min, g, t.text);
        if !last {
            let resp = ui
                .interact(at.intersect(r), ui.id().with(("nested_crumb", k)), Sense::click())
                .on_hover_text(format!("Open {name} (Open Parent Timeline)"));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(Id::new(CRUMB), k));
            }
        }
    }
}

/// R6b: the breadcrumb clicked this frame, if any.
pub fn take_crumb(ctx: &Context) -> Option<usize> {
    ctx.data_mut(|d| d.remove_temp::<usize>(Id::new(CRUMB)))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rig {
        ctx: Context,
        project: Project,
        sel: Selection,
        drag: Option<DragState>,
        env_drag: Option<EnvDrag>,
        scroll_y: f32,
        history: History,
        waves: Waveforms,
        thumbs: Thumbs,
        track_w: f32,
        quantize: bool,
        drops: crate::ui::FileDrag,
        /// Cursor the last frame asked for.
        cursor: CursorIcon,
        /// Tool, grouping, crossfade and ripple options (snapping is on; `quantize` overrides).
        opts: EditOpts,
        /// The ripple of the last drag released.
        released: Option<Vec<edit::RippleOp>>,
    }

    impl Rig {
        fn new() -> Self {
            let ctx = Context::default();
            crate::ui::fonts::install(&ctx);
            let mut project = Project::new("t");
            project.timeline.video_tracks[0].clips.push(Clip::new("c", 2.0, 4.0));
            let (waves, thumbs) = (Waveforms::new(&crate::repaint(&ctx)), crate::decode::thumbs(&ctx));
            let drops = crate::ui::FileDrag { still_len: 5.0, ..Default::default() };
            let opts = EditOpts { auto_crossfade: true, ..Default::default() };
            // Track list 249 + 6 px gap: the lanes start at x 255, as the coordinates below have them.
            Rig {
                ctx,
                project,
                sel: Selection::default(),
                drag: None,
                env_drag: None,
                scroll_y: 0.0,
                history: History::default(),
                waves,
                thumbs,
                track_w: 249.0,
                quantize: false,
                drops,
                cursor: CursorIcon::Default,
                opts,
                released: None,
            }
        }
        fn frame(&mut self, events: Vec<Event>) {
            self.frame_mod(events, Modifiers::NONE);
        }
        fn frame_mod(&mut self, events: Vec<Event>, modifiers: Modifiers) {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 400.0)));
            let raw = RawInput { events, screen_rect, modifiers, ..Default::default() };
            let ctx = self.ctx.clone();
            // The geometry the tests' coordinates are written for: video tracks 64 px and audio tracks 68 px tall
            // unless a test sets a height.
            let tl = &mut self.project.timeline;
            for t in tl.video_tracks.iter_mut().filter(|t| t.height == 0.0) {
                t.height = 64.0;
            }
            for t in tl.audio_tracks.iter_mut().filter(|t| t.height == 0.0) {
                t.height = 68.0;
            }
            let out = ctx.run(raw, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    // 6 px down, so the 42 px band ends at y 48 where the tracks start in the coordinates below.
                    let mut child = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(0.0, 6.0), vec2(1200.0, 394.0))));
                    let r = &mut *self;
                    let opts = EditOpts { snapping: true, quantize: r.quantize, ..r.opts };
                    r.released = draw_timeline(
                        &mut child,
                        &mut r.project,
                        &mut r.sel,
                        &mut r.drag,
                        &mut r.env_drag,
                        &mut r.scroll_y,
                        &mut r.history,
                        opts,
                        &mut r.waves,
                        &mut r.thumbs,
                        false,
                        &mut r.track_w,
                        &mut r.drops,
                        &[],
                    )
                    .or(r.released.take());
                });
            });
            self.cursor = out.platform_output.cursor_icon;
        }
        /// A Project Media drag of pool items `idxs` held over `at`, then released there; returns the cursor while
        /// it hovered.
        fn media_drop(&mut self, idxs: Vec<usize>, at: Pos2) -> CursorIcon {
            self.frame(vec![Event::PointerMoved(at)]);
            DragAndDrop::set_payload(&self.ctx, crate::ui::MediaDrag::Pool(idxs, None));
            self.frame(vec![Event::PointerMoved(at)]);
            let hover = self.cursor;
            self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
            self.frame(vec![]);
            hover
        }
        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.drag_mod(from, to, Modifiers::NONE);
        }
        fn drag_mod(&mut self, from: Pos2, to: Pos2, modifiers: Modifiers) {
            let press = |p: Pos2, pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers };
            self.frame_mod(vec![Event::PointerMoved(from)], modifiers);
            self.frame_mod(vec![press(from, true)], modifiers);
            for k in 1..=4 {
                self.frame_mod(vec![Event::PointerMoved(from + (to - from) * k as f32 / 4.0)], modifiers);
            }
            self.frame_mod(vec![press(to, false)], modifiers);
            self.frame(vec![]);
        }
        fn clip(&self) -> &Clip {
            &self.project.timeline.video_tracks[0].clips[0]
        }
        fn click(&mut self, p: Pos2, modifiers: Modifiers) {
            let press = |pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers };
            self.frame_mod(vec![Event::PointerMoved(p)], modifiers);
            self.frame_mod(vec![press(true)], modifiers);
            self.frame_mod(vec![press(false)], modifiers);
            self.frame(vec![]);
        }
        /// A double-click at `p`, after a pause long enough that no earlier click counts with it (egui counts a third
        /// click within 0.6 s of the first as a triple-click).
        fn double_click(&mut self, p: Pos2) {
            for _ in 0..60 {
                self.frame(vec![]);
            }
            self.click(p, Modifiers::NONE);
            self.click(p, Modifiers::NONE);
        }
        fn right_click(&mut self, p: Pos2) {
            let press = |pressed| Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
            self.frame(vec![Event::PointerMoved(p)]);
            self.frame(vec![press(true)]);
            self.frame(vec![press(false)]);
            self.frame(vec![]);
        }
    }

    /// R5 (2026-12-01 sweep): a drag of a group's header moves its tracks as a block (one undo step); member headers
    /// are indented.
    #[test]
    fn a_group_header_drags_its_tracks() {
        let mut r = Rig::new();
        r.project.timeline.add_video_track();
        r.project.timeline.add_video_track();
        let ids: Vec<String> = r.project.timeline.video_tracks.iter().map(|t| t.id.clone()).collect();
        assert!(edit::group_tracks(&mut r.project, &ids[..2]));
        assert_eq!(tracks::GROUP_INDENT, 10.0);
        // Header 48..70 above Video 1 (70..134) and Video 2 (134..198); Video 3 198..262. Below Video 3's middle.
        r.drag(pos2(120.0, 58.0), pos2(120.0, 250.0));
        let order: Vec<String> = r.project.timeline.video_tracks.iter().map(|t| t.id.clone()).collect();
        assert_eq!(order, [ids[2].clone(), ids[0].clone(), ids[1].clone()]);
        assert_eq!((r.history.lens().0, r.project.timeline.track_groups[0].tracks.len()), (1, 2));
    }

    /// R5: a group header row sits above its tracks; its body selects them, ▾ collapses them (no undo step), M mutes
    /// the group (one undo step) and a right-click opens the group menu. Hidden tracks have no row.
    #[test]
    fn group_header_row() {
        let mut r = Rig::new();
        r.project.timeline.add_video_track();
        let ids: Vec<String> = r.project.timeline.video_tracks.iter().map(|t| t.id.clone()).collect();
        assert!(edit::group_tracks(&mut r.project, &ids));
        let t = theme::get();
        let (rows, heads, h) = layout_rows(&r.project.timeline, &t);
        assert_eq!((rows.len(), heads.len(), heads[0].top, rows[0].top), (3, 1, 0.0, GROUP_H));
        // Header 48..70 above Video 1 (70..134) and Video 2.
        r.click(pos2(120.0, 58.0), Modifiers::NONE);
        assert_eq!(r.sel.tracks, ids);
        r.click(pos2(12.0, 58.0), Modifiers::NONE);
        assert!(r.project.timeline.track_groups[0].collapsed && r.history.lens().0 == 0);
        let (rows, _, h2) = layout_rows(&r.project.timeline, &t);
        assert_eq!((rows.len(), rows[0].num, rows[0].is_video), (1, 2, false), "the audio track keeps its number");
        assert!(h2 < h);
        r.click(pos2(213.0, 58.0), Modifiers::NONE);
        assert!(r.project.timeline.track_groups[0].muted && r.history.lens().0 == 1);
        r.right_click(pos2(120.0, 58.0));
        assert!(r.ctx.is_context_menu_open(), "group header menu");
        r.project.timeline.audio_tracks[0].hidden = true;
        let (rows, heads, _) = layout_rows(&r.project.timeline, &t);
        assert!(rows.is_empty() && heads.len() == 1);
    }

    /// Right-clicks open the matching context menu (§6.8–6.10), including on child widgets like headers.
    #[test]
    fn right_click_menus() {
        let mut r = Rig::new();
        r.right_click(pos2(575.0, 90.0));
        assert!(r.ctx.is_context_menu_open(), "event menu");
        assert_eq!(r.sel.clips.len(), 1, "right-click selects the event");
        r.right_click(pos2(100.0, 80.0));
        assert!(r.ctx.is_context_menu_open(), "track header menu");
        r.right_click(pos2(400.0, 15.0));
        assert!(r.ctx.is_context_menu_open(), "marker bar menu");
    }

    /// Simulated mouse input against the rig's layout: lanes start at x = 255, 80 px/s, Video 1 at y 48..112.
    #[test]
    fn move_fade_trim_and_loop_drags() {
        let mut r = Rig::new();
        r.drag(pos2(575.0, 90.0), pos2(655.0, 90.0));
        assert!((r.clip().position - 3.0).abs() < 1e-6, "moved to {}", r.clip().position);
        assert_eq!(r.history.lens().0, 1);
        assert_eq!(r.sel.clips, [r.clip().id.clone()]);

        // Top-left corner of the event (now at x 495) sets the fade-in length, frame-quantised.
        r.drag(pos2(497.0, 51.0), pos2(577.0, 51.0));
        assert!((r.clip().fade_in - 1.0).abs() < 0.02, "fade in {}", r.clip().fade_in);
        assert_eq!(r.clip().position, 3.0);

        // Right edge (x 815) trims, and the fade stays inside the event.
        r.drag(pos2(814.0, 90.0), pos2(734.0, 90.0));
        assert!((r.clip().duration - 3.0).abs() < 1e-6, "duration {}", r.clip().duration);
        assert_eq!(r.history.lens().0, 3);

        // Loop bar (rows 2..8 of the band, which starts at y 6) drags out a selection.
        r.drag(pos2(300.0, 11.0), pos2(460.0, 11.0));
        let (a, b) = r.project.timeline.loop_region.expect("loop region");
        assert!((a - 0.5625).abs() < 1e-6 && (b - 2.5625).abs() < 1e-6, "loop {a}..{b}");

        // Its ends are caught the band's full height: the end from the marker bar, the start from the time ruler
        // (no scrub), carried past the other end.
        let cursor = r.project.timeline.cursor_position;
        r.drag(pos2(460.0, 22.0), pos2(540.0, 22.0));
        let (a, b) = r.project.timeline.loop_region.expect("loop region");
        assert!((a - 0.5625).abs() < 1e-6 && (b - 3.5625).abs() < 1e-6, "end from the marker bar: {a}..{b}");
        r.drag(pos2(300.0, 38.0), pos2(620.0, 38.0));
        let (a, b) = r.project.timeline.loop_region.expect("loop region");
        assert!((a - 3.5625).abs() < 1e-6 && (b - 4.5625).abs() < 1e-6, "start from the ruler, past the end: {a}..{b}");
        assert_eq!(r.project.timeline.cursor_position, cursor, "a grip drag does not scrub");
    }

    /// Ctrl+click three events on two tracks, drag one: all three move by the same delta, in one undo step.
    #[test]
    fn ctrl_click_select_and_group_move() {
        let mut r = Rig::new();
        r.project.timeline.video_tracks[0].clips.push(Clip::new("c2", 8.0, 2.0));
        r.project.timeline.audio_tracks[0].clips.push(Clip::new("a", 3.0, 2.0));
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        // Lanes start at x 255, 80 px/s; Video 1 at y 48..112, Audio 1 below it.
        for p in [pos2(575.0, 90.0), pos2(935.0, 90.0), pos2(575.0, 150.0)] {
            r.click(p, ctrl);
        }
        assert_eq!(r.sel.clips.len(), 3);
        r.click(pos2(935.0, 90.0), ctrl); // Ctrl+click again deselects
        assert_eq!(r.sel.clips.len(), 2);
        r.click(pos2(935.0, 90.0), ctrl);
        r.drag(pos2(575.0, 90.0), pos2(655.0, 90.0));
        let tl = &r.project.timeline;
        let pos: Vec<f64> = tl.video_tracks[0].clips.iter().chain(&tl.audio_tracks[0].clips).map(|c| c.position).collect();
        assert!(pos.iter().zip([3.0, 9.0, 4.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{pos:?}");
        assert_eq!(r.history.lens().0, 1);
        // A plain click replaces the selection.
        r.click(pos2(575.0, 150.0), Modifiers::NONE);
        assert_eq!(r.sel.clips, [r.project.timeline.audio_tracks[0].clips[0].id.clone()]);
    }

    /// Header clicks give the track list the focus (Delete then removes tracks); any lane click takes it back, also
    /// below the last track. Ctrl+drag of a bottom edge sizes every selected track without an undo step; a drag
    /// from the colour strip reorders in one undo step.
    #[test]
    fn track_focus_heights_and_reorder() {
        let mut r = Rig::new();
        r.project.timeline.add_video_track(); // V1 48..112, V2 112..176, A1 176..244
        let ids: Vec<String> = r.project.timeline.video_tracks.iter().map(|t| t.id.clone()).collect();
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        // Header clicks below the name row (sliders at +27..+41), so the quick clicks don't open a rename.
        r.click(pos2(575.0, 90.0), Modifiers::NONE); // the event
        r.click(pos2(100.0, 100.0), Modifiers::NONE);
        r.click(pos2(100.0, 165.0), ctrl);
        assert!(r.sel.list_focus && r.sel.clips.len() == 1);
        assert_eq!(r.sel.tracks, ids);
        r.click(pos2(600.0, 300.0), Modifiers::NONE); // empty space below the tracks
        assert!(!r.sel.list_focus && r.sel.clips.is_empty());
        r.click(pos2(100.0, 100.0), Modifiers::NONE);
        r.click(pos2(100.0, 165.0), ctrl);
        assert_eq!(r.history.lens().0, 0);

        r.drag_mod(pos2(100.0, 111.0), pos2(100.0, 131.0), ctrl);
        let h: Vec<f32> = r.project.timeline.video_tracks.iter().chain(&r.project.timeline.audio_tracks).map(|t| t.height).collect();
        assert_eq!(h, [84.0, 84.0, 68.0]);
        assert!(r.project.modified && r.history.lens().0 == 0);

        // V1 is now 48..132 and V2 132..216: select V1 alone and drag its strip past V2's middle.
        r.click(pos2(100.0, 120.0), Modifiers::NONE);
        r.drag(pos2(12.0, 90.0), pos2(12.0, 190.0));
        let order: Vec<String> = r.project.timeline.video_tracks.iter().map(|t| t.id.clone()).collect();
        assert_eq!(order, [ids[1].clone(), ids[0].clone()]);
        assert_eq!(r.history.lens().0, 1);
    }

    /// With Quantize to Frames on, a move whose edge snaps to an off-grid event edge stays on that edge.
    #[test]
    fn snapped_move_is_not_quantized_off_its_target() {
        let mut r = Rig::new();
        r.quantize = true;
        r.project.timeline.video_tracks[0].clips.push(Clip::new("b", 10.0213, 2.0));
        // Drag the 2..6 s event right by ~4 s: its right edge (now ~10) snaps to 10.0213.
        r.drag(pos2(575.0, 90.0), pos2(575.0 + 4.0 * 80.0 + 1.0, 90.0));
        let c = r.clip();
        assert!((c.position + c.duration - 10.0213).abs() < 1e-9, "end {}", c.position + c.duration);
    }

    /// Each of the 12 snap types draws in its own Preferences › Display colour (a user's colour included), across the
    /// target's track for event edges and fades and the full height otherwise.
    #[test]
    fn the_snap_line_takes_the_colour_of_its_kind() {
        use edit::SnapKind as K;
        let mut t = theme::get();
        for k in K::ALL {
            assert_eq!(Some(snap_color(&t, k)), t.snap_slot(k.name()).copied(), "{}", k.name());
        }
        *t.snap_slot("Region").unwrap() = Color32::from_rgb(1, 2, 3);
        assert_eq!(snap_color(&t, K::Region), Color32::from_rgb(1, 2, 3));
        let mut p = Project::new("t");
        let mut c = Clip::new("v", 2.0, 4.0);
        (c.fade_in, c.fade_out) = (1.0, 0.5);
        p.timeline.video_tracks[0].clips.push(c);
        let rows = [Row { is_video: true, idx: 0, num: 0, top: 0.0, h: 50.0 }, Row { is_video: false, idx: 0, num: 1, top: 50.0, h: 50.0 }];
        let full = Rangef::new(-20.0, 300.0);
        let track = vec![Rangef::new(0.0, 48.0)];
        assert_eq!(snap_spans(&rows, &p, (6.0, K::Event), &[], full), track, "an edge: its track");
        assert_eq!(snap_spans(&rows, &p, (3.0, K::EventFade), &[], full), track, "a fade: its track");
        assert_eq!(snap_spans(&rows, &p, (5.5, K::EventFade), &[], full), track);
        assert_eq!(snap_spans(&rows, &p, (3.0, K::Marker), &[], full), vec![full], "the rest: full height");
        assert_eq!(snap_spans(&rows, &p, (6.0, K::DragOrigin), &[], full), vec![full]);
    }

    #[test]
    fn clips_in_rect_picks_events_the_band_touches() {
        let mut p = Project::new("t");
        p.timeline.video_tracks[0].clips.push(Clip::new("v", 2.0, 4.0)); // x 20..60, row y 0..50
        p.timeline.audio_tracks[0].clips.push(Clip::new("a", 2.0, 4.0)); // row y 50..100
        let lanes = Rect::from_min_max(Pos2::ZERO, pos2(1000.0, 300.0));
        let g = Geo {
            rect: lanes,
            header_w: 0.0,
            list: Rect::ZERO,
            band: Rect::ZERO,
            lanes,
            vscroll: Rect::ZERO,
            hscroll: Rect::ZERO,
            pps: 10.0,
            scroll_x: 0.0,
            grid: (1.0, 0.0),
            grid_snap: false,
        };
        let rows = [Row { is_video: true, idx: 0, num: 0, top: 0.0, h: 50.0 }, Row { is_video: false, idx: 0, num: 1, top: 50.0, h: 50.0 }];
        let v = p.timeline.video_tracks[0].clips[0].id.clone();
        // Partly inside on the video row; the audio row below is not touched.
        assert_eq!(clips_in_rect(&p, &rows, &g, Rect::from_min_max(pos2(50.0, 10.0), pos2(100.0, 30.0))), [v]);
        assert!(clips_in_rect(&p, &rows, &g, Rect::from_min_max(pos2(30.0, 10.0), pos2(30.0, 80.0))).is_empty());
        assert_eq!(clips_in_rect(&p, &rows, &g, Rect::from_min_max(pos2(30.0, 10.0), pos2(40.0, 80.0))).len(), 2);
    }

    /// The Selection tool: a drag (even over an event) rubber-bands the events it touches and sets the time selection
    /// to its span; nothing moves.
    #[test]
    fn selection_tool_rubber_band() {
        let mut r = Rig::new();
        r.opts.tool = EditTool::Selection;
        r.project.timeline.audio_tracks[0].clips.push(Clip::new("a", 8.0, 1.0));
        r.drag(pos2(300.0, 60.0), pos2(495.0, 100.0));
        assert_eq!(r.sel.clips, [r.clip().id.clone()]);
        assert_eq!(r.clip().position, 2.0);
        let (a, b) = r.project.timeline.loop_region.expect("time selection");
        assert!((a - 45.0 / 80.0).abs() < 1e-6 && (b - 3.0).abs() < 1e-6, "{a}..{b}");
        assert_eq!(r.history.lens().0, 0);
    }

    /// A click selects the event's group; a trim takes the grouped event whose edge lines up with it along.
    #[test]
    fn group_click_and_trim() {
        let mut r = Rig::new();
        let mut a = Clip::new("a", 2.0, 4.0);
        a.group = Some("g".into());
        r.project.timeline.video_tracks[0].clips[0].group = Some("g".into());
        r.project.timeline.audio_tracks[0].clips.push(a);
        r.click(pos2(575.0, 90.0), Modifiers::NONE);
        assert_eq!(r.sel.clips.len(), 2);
        assert_eq!(r.sel.clips.last(), Some(&r.clip().id), "the clicked event is the focus");
        r.drag(pos2(734.0, 90.0), pos2(654.0, 90.0));
        let d = [&r.project.timeline.video_tracks[0], &r.project.timeline.audio_tracks[0]].map(|t| t.clips[0].duration);
        assert!(d.iter().all(|d| (d - 3.0).abs() < 1e-6), "{d:?}");
        assert_eq!(r.history.lens().0, 1);
        // Ignore Event Grouping: a click takes the event alone.
        r.opts.ignore_grouping = true;
        r.click(pos2(575.0, 90.0), Modifiers::NONE);
        assert_eq!(r.sel.clips.len(), 1);
    }

    /// Auto Ripple: trimming an event's right edge moves what follows on its track, and the drag reports its ripple.
    #[test]
    fn auto_ripple_trim_moves_later_events() {
        let mut r = Rig::new();
        r.opts.ripple = Some(edit::RippleMode::Affected);
        r.project.timeline.video_tracks[0].clips.push(Clip::new("d", 7.0, 1.0));
        r.drag(pos2(734.0, 90.0), pos2(814.0, 90.0));
        let tr = &r.project.timeline.video_tracks[0];
        assert!((tr.clips[0].duration - 5.0).abs() < 1e-6 && (tr.clips[1].position - 8.0).abs() < 1e-6, "{:?}", starts(tr));
        let op = r.released.take().expect("ripple");
        assert!(op.len() == 1 && (op[0].from - 2.0).abs() < 1e-9 && (op[0].delta - 1.0).abs() < 1e-6, "{op:?}");
    }

    /// Auto Ripple: a move along its track moves what follows by as much; extending a left edge keeps the event's
    /// start and pushes what follows.
    #[test]
    fn auto_ripple_move_and_left_trim() {
        let mut r = Rig::new();
        r.opts.ripple = Some(edit::RippleMode::Affected);
        r.project.timeline.video_tracks[0].clips[0].in_point = 2.0;
        r.project.timeline.video_tracks[0].clips.push(Clip::new("d", 7.0, 1.0));
        r.drag(pos2(575.0, 90.0), pos2(655.0, 90.0)); // the 2..6 event right by 1 s
        assert_eq!(starts(&r.project.timeline.video_tracks[0]), [3.0, 8.0]);
        r.drag(pos2(496.0, 90.0), pos2(416.0, 90.0)); // its left edge out by 1 s
        let tr = &r.project.timeline.video_tracks[0];
        assert_eq!((starts(tr), tr.clips[0].duration), (vec![3.0, 9.0], 5.0));
        assert_eq!(r.history.lens().0, 2);
    }

    /// R58 with Auto Ripple: an event sync-linked to the dragged one moves with it once; the ripple moved it a second
    /// time (by twice the drag) when it sat after it on a rippled track.
    #[test]
    fn auto_ripple_moves_a_sync_child_once() {
        let mut r = Rig::new();
        r.opts.ripple = Some(edit::RippleMode::Affected);
        let mut d = Clip::new("d", 7.0, 1.0);
        d.sync_parent = Some(r.clip().id.clone());
        r.project.timeline.video_tracks[0].clips.push(d);
        r.drag(pos2(575.0, 90.0), pos2(655.0, 90.0)); // the 2..6 event right by 1 s
        assert_eq!(starts(&r.project.timeline.video_tracks[0]), [3.0, 8.0]);
        assert_eq!(r.history.lens().0, 1);
    }

    /// A drag out and back to where it started leaves no crossfade, no undo step and no change behind.
    #[test]
    fn zero_net_drag_changes_nothing() {
        let mut r = Rig::new();
        r.project.timeline.video_tracks[0].clips.push(Clip::new("d", 5.0, 3.0)); // x 655..895, over 2..6 without fades
        let p = pos2(850.0, 90.0);
        let press = |pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        r.frame(vec![Event::PointerMoved(p)]);
        r.frame(vec![press(true)]);
        for x in [900.0, 1010.0, 900.0, 850.0] {
            r.frame(vec![Event::PointerMoved(pos2(x, 90.0))]);
        }
        r.frame(vec![press(false)]);
        r.frame(vec![]);
        let tr = &r.project.timeline.video_tracks[0];
        assert_eq!((starts(tr), tr.clips[0].fade_out, tr.clips[1].fade_in, r.history.lens().0), (vec![2.0, 5.0], 0.0, 0.0, 0));
        assert!(!r.project.modified);
    }

    /// Automatic Crossfades: dragging one event onto another crossfades them for the overlap.
    #[test]
    fn dragging_onto_an_event_crossfades() {
        let mut r = Rig::new();
        r.project.timeline.video_tracks[0].clips.push(Clip::new("d", 7.0, 2.0));
        r.drag(pos2(895.0, 90.0), pos2(735.0, 90.0)); // d to 5..7, over 2..6
        let tr = &r.project.timeline.video_tracks[0];
        assert!((tr.clips[0].fade_out - 1.0).abs() < 1e-6 && (tr.clips[1].fade_in - 1.0).abs() < 1e-6);
        assert_eq!(r.history.lens().0, 1);
    }

    /// Alt+drag inside slips, Ctrl+Alt+drag of an edit point rolls, Ctrl+drag of an edge stretches (on the frame grid
    /// with Quantize to Frames), each in one undo step. The event (2..6 s) is at x 415..735 on Video 1 (y 48..112).
    #[test]
    fn slip_roll_and_stretch_drags() {
        let alt = Modifiers { alt: true, ..Default::default() };
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        let mut r = Rig::new();
        r.project.timeline.video_tracks[0].clips[0].in_point = 3.0;
        r.drag_mod(pos2(575.0, 90.0), pos2(655.0, 90.0), alt);
        assert!(r.clip().position == 2.0 && (r.clip().in_point - 2.0).abs() < 1e-6, "slip: in {}", r.clip().in_point);

        r.project.timeline.video_tracks[0].clips.push(Clip::new("d", 6.0, 2.0));
        r.drag_mod(pos2(735.0, 90.0), pos2(815.0, 90.0), ctrl | alt);
        let tr = &r.project.timeline.video_tracks[0];
        let (a, b) = (&tr.clips[0], &tr.clips[1]);
        assert!((a.duration - 5.0).abs() < 1e-6 && a.position + a.duration == b.position && (b.duration - 1.0).abs() < 1e-6, "roll {a:?} {b:?}");

        r.quantize = true;
        r.drag_mod(pos2(416.0, 90.0), pos2(335.0, 90.0), ctrl); // the left edge (x 415) out by ~1 s
        let c = r.clip();
        assert!((c.position - edit::quantize(c.position, 29.97)).abs() < 1e-9 && (c.position + c.duration - 7.0).abs() < 1e-6, "{c:?}");
        assert!((c.rate * c.duration - 5.0).abs() < 1e-6 && c.rate < 1.0);
        assert_eq!(r.history.lens().0, 3);
    }

    /// With Quantize to Frames, a slip moves the media by whole frames and slip-trim, slide and roll edges land on the
    /// frame grid; a slide stopped by the media start (in_point off the grid) is pulled back onto it.
    #[test]
    fn quantized_drags_land_on_frames() {
        let fps = 30000.0 / 1001.0; // the project's 29.97, exactly
        let on_grid = |t: f64| (t * fps - (t * fps).round()).abs() < 1e-6;
        let alt = Modifiers { alt: true, ..Default::default() };
        let ctrl_alt = Modifiers { ctrl: true, command: true, alt: true, ..Default::default() };
        let mut r = Rig::new();
        r.quantize = true;
        r.project.timeline.video_tracks[0].clips[0].in_point = 3.0;
        r.drag_mod(pos2(575.0, 90.0), pos2(658.0, 90.0), alt);
        assert!(on_grid(3.0 - r.clip().in_point) && r.clip().in_point < 3.0, "slip: in {}", r.clip().in_point);
        r.drag_mod(pos2(734.0, 90.0), pos2(693.0, 90.0), alt);
        let c = r.clip();
        assert!(on_grid(c.position + c.duration) && c.duration < 4.0, "slip-trim {c:?}");
        r.drag_mod(pos2(575.0, 90.0), pos2(640.0, 90.0), ctrl_alt);
        assert!(on_grid(r.clip().position) && r.clip().position > 2.5, "slide {:?}", r.clip());

        let end = r.clip().position + r.clip().duration;
        r.project.timeline.video_tracks[0].clips.push(Clip::new("d", end, 2.0));
        let x = 255.0 + end as f32 * 80.0;
        r.drag_mod(pos2(x - 1.0, 90.0), pos2(x + 36.0, 90.0), ctrl_alt);
        let tr = &r.project.timeline.video_tracks[0];
        let (a, b) = (&tr.clips[0], &tr.clips[1]);
        assert!(a.position + a.duration == b.position && on_grid(b.position) && b.position > end, "roll {a:?} {b:?}");

        r.project.media_pool.push(MediaItem { id: "m".into(), media_type: MediaType::Audio, duration: 10.0, ..Default::default() });
        let mut au = Clip::new("a", 90.0 / fps, 4.0); // Audio 1, y 112..180
        (au.media_id, au.in_point) = (Some("m".into()), 1.234);
        r.project.timeline.audio_tracks[0].clips.push(au);
        let x = 255.0 + (90.0 / fps as f32 + 1.0) * 80.0;
        r.drag_mod(pos2(x, 160.0), pos2(x - 240.0, 160.0), ctrl_alt);
        let au = &r.project.timeline.audio_tracks[0].clips[0];
        assert!(on_grid(au.position) && au.in_point >= 0.0 && au.in_point < 1.0 / fps, "clamped slide {au:?}");
        assert_eq!(r.history.lens().0, 5);
    }

    /// The Slide tool on an edge with no neighbour trims like the Normal tool: the grouped audio comes along and Auto
    /// Ripple moves what follows.
    #[test]
    fn roll_without_a_neighbour_trims_the_group_and_ripples() {
        let mut r = Rig::new();
        r.opts.tool = EditTool::Slide;
        r.opts.ripple = Some(edit::RippleMode::Affected);
        let mut a = Clip::new("a", 2.0, 4.0);
        a.group = Some("g".into());
        r.project.timeline.video_tracks[0].clips[0].group = Some("g".into());
        r.project.timeline.audio_tracks[0].clips.push(a);
        r.project.timeline.video_tracks[0].clips.push(Clip::new("d", 8.0, 1.0));
        r.drag(pos2(734.0, 90.0), pos2(654.0, 90.0));
        let tl = &r.project.timeline;
        let d = [tl.video_tracks[0].clips[0].duration, tl.audio_tracks[0].clips[0].duration];
        assert!(d.iter().all(|d| (d - 3.0).abs() < 1e-6), "{d:?}");
        assert!((tl.video_tracks[0].clips[1].position - 7.0).abs() < 1e-6, "{:?}", starts(&tl.video_tracks[0]));
    }

    /// Ctrl+Alt on a grouped A/V edit point rolls both cuts; Ctrl+Alt inside a crossfade slides it, keeping its length.
    #[test]
    fn group_roll_and_crossfade_slide() {
        let ctrl_alt = Modifiers { ctrl: true, command: true, alt: true, ..Default::default() };
        let grouped = |name: &str, pos, dur, g: &str| {
            let mut c = Clip::new(name, pos, dur);
            c.group = Some(g.into());
            c
        };
        let mut r = Rig::new();
        let tl = &mut r.project.timeline;
        tl.video_tracks[0].clips[0].group = Some("g1".into());
        tl.video_tracks[0].clips.push(grouped("e", 6.0, 3.0, "g2"));
        tl.audio_tracks[0].clips.extend([grouped("a", 2.0, 4.0, "g1"), grouped("b", 6.0, 3.0, "g2")]);
        r.drag_mod(pos2(735.0, 90.0), pos2(815.0, 90.0), ctrl_alt); // the cut at 6 s to 7 s
        for t in [&r.project.timeline.video_tracks[0], &r.project.timeline.audio_tracks[0]] {
            let (a, b) = (&t.clips[0], &t.clips[1]);
            assert!((a.duration - 5.0).abs() < 1e-6 && a.position + a.duration == b.position && (b.duration - 2.0).abs() < 1e-6, "{a:?} {b:?}");
        }

        let mut r = Rig::new();
        r.project.timeline.video_tracks[0].clips.push(Clip::new("e", 5.0, 4.0)); // over 2..6 from 5 s
        r.drag_mod(pos2(695.0, 90.0), pos2(735.0, 90.0), ctrl_alt); // inside the overlap, right by 0.5 s
        let tr = &r.project.timeline.video_tracks[0];
        let (a, b) = (&tr.clips[0], &tr.clips[1]);
        assert!((b.position - 5.5).abs() < 1e-6 && (b.position + b.duration - 9.0).abs() < 1e-6, "{b:?}");
        assert!((a.position + a.duration - 6.5).abs() < 1e-6 && (a.fade_out - 1.0).abs() < 1e-6, "{a:?}");
    }

    /// The level line at an event's top edge: dragging it halfway down gives an audio event -6 dB and a video event
    /// 50 % opacity.
    #[test]
    fn level_handle_sets_gain_and_opacity() {
        let mut r = Rig::new();
        r.project.timeline.audio_tracks[0].clips.push(Clip::new("a", 2.0, 4.0)); // Audio 1 y 112..180
        r.drag(pos2(575.0, 115.0), pos2(575.0, 147.5));
        let a = &r.project.timeline.audio_tracks[0].clips[0];
        assert!((a.gain_db + 6.0206).abs() < 0.01 && a.position == 2.0, "gain {}", a.gain_db);
        r.drag(pos2(575.0, 51.0), pos2(575.0, 81.5));
        assert!((r.clip().opacity() - 0.5).abs() < 0.01 && r.clip().position == 2.0, "opacity {}", r.clip().opacity());
        assert_eq!(r.history.lens().0, 2);
        // With several opacity keys there is no handle: the drag moves the event.
        let env = &mut r.project.timeline.video_tracks[0].clips[0].envelopes[0];
        env.points.keys.push(Keyframe { t: 1.0, v: 1.0, curve: Curve::Linear });
        r.drag(pos2(575.0, 51.0), pos2(655.0, 51.0));
        assert_eq!(r.clip().position, 3.0);
    }

    /// Audio 1 (y 112..180; its envelope lane 114..176) with a volume envelope 0 dB at 0 and a point at 4 s (x 575):
    /// the point drags down in one undo step, an Envelope tool click on the line adds a point, and with Lock
    /// Envelopes to Events a moved event takes its points along.
    #[test]
    fn envelope_points_drag_add_and_follow_events() {
        let mut r = Rig::new();
        (r.opts.show_envelopes, r.opts.lock_envelopes) = (true, true);
        let a = &mut r.project.timeline.audio_tracks[0];
        edit::toggle_envelope(a, EnvKind::Volume);
        a.envelopes[0].points.keys.push(Keyframe { t: 4.0, v: 0.0, curve: Curve::Linear });
        let y = |db: f32| 176.0 - edit::lane_frac(EnvKind::Volume, db) * 62.0;
        let key = |r: &Rig, k: usize| r.project.timeline.audio_tracks[0].envelopes[0].points.keys[k].clone();
        r.drag(pos2(575.0, y(0.0)), pos2(575.0, y(0.0) + 0.35 * 62.0));
        assert!(key(&r, 1).t == 4.0 && (key(&r, 1).v + 12.04).abs() < 0.3, "{:?}", key(&r, 1));
        assert_eq!(r.history.lens().0, 1);
        assert_eq!(r.sel.env.as_ref().map(|s| s.keys.clone()), Some(vec![1]));

        r.opts.tool = EditTool::Envelope;
        let mid = r.project.timeline.audio_tracks[0].envelopes[0].at(2.0);
        r.click(pos2(415.0, y(mid)), Modifiers::NONE);
        assert_eq!(r.project.timeline.audio_tracks[0].envelopes[0].points.keys.len(), 3);
        assert!((key(&r, 1).t - 2.0).abs() < 1e-6 && (key(&r, 1).v - mid).abs() < 1e-4, "{:?}", key(&r, 1));
        assert_eq!(r.history.lens().0, 2);

        r.opts.tool = EditTool::Normal;
        let low = key(&r, 2).v;
        r.project.timeline.audio_tracks[0].clips.push(Clip::new("a", 3.0, 2.0)); // x 495..655, under the 4 s point
        r.drag(pos2(520.0, 172.0), pos2(600.0, 172.0));
        assert_eq!(r.project.timeline.audio_tracks[0].clips[0].position, 4.0);
        let e = &r.project.timeline.audio_tracks[0].envelopes[0];
        assert!(e.points.keys.iter().any(|k| k.t == 5.0 && k.v == low) && (e.at(2.0) - mid).abs() < 1e-4, "{e:?}");
        assert_eq!(r.history.lens().0, 3);
        assert!(r.sel.env.is_none(), "an event drag drops the point selection, so Delete takes the events");
    }

    fn starts(t: &Track) -> Vec<f64> {
        t.clips.iter().map(|c| c.position).collect()
    }

    /// Video with audio (2 s) and a still.
    fn pool() -> Vec<MediaItem> {
        let m = |id: &str, media_type, sample_rate| MediaItem {
            id: id.into(),
            path: id.into(),
            name: id.into(),
            media_type,
            duration: 2.0,
            sample_rate,
            ..Default::default()
        };
        vec![m("v.mp4", MediaType::Video, Some(48_000)), m("s.png", MediaType::Image, None)]
    }

    /// (track index, position, duration) of every event on the tracks of one kind.
    fn events(p: &Project, video: bool) -> Vec<(usize, f64, f64)> {
        p.timeline.tracks(video).iter().enumerate().flat_map(|(i, t)| t.clips.iter().map(move |c| (i, c.position, c.duration))).collect()
    }

    /// Drags from Project Media: onto Video 1 (its audio on the free Audio 1), several items below the last track (new
    /// tracks, across time), and onto a locked track (the "no" cursor, nothing added). Lanes start at x 255, 80 px/s;
    /// Video 1 is y 48..112 and Audio 1 112..180.
    #[test]
    fn media_drops_onto_a_track_and_below_the_last_track() {
        let mut r = Rig::new();
        r.project.media_pool = pool();
        assert_ne!(r.media_drop(vec![0], pos2(255.0 + 8.0 * 80.0, 80.0)), CursorIcon::NotAllowed);
        assert_eq!(events(&r.project, true), [(0, 2.0, 4.0), (0, 8.0, 2.0)]);
        assert_eq!(events(&r.project, false), [(0, 8.0, 2.0)]);
        assert_eq!((r.history.lens().0, r.sel.clips.len()), (1, 2), "one undo step; the new events are selected");

        r.media_drop(vec![0, 1], pos2(255.0 + 80.0, 300.0));
        assert_eq!(events(&r.project, true)[2..], [(1, 1.0, 2.0), (1, 3.0, 5.0)]);
        assert_eq!(events(&r.project, false)[1..], [(1, 1.0, 2.0)]);
        assert_eq!((r.history.lens().0, r.sel.clips.len()), (2, 3));

        r.project.timeline.video_tracks[0].locked = true;
        assert_eq!(r.media_drop(vec![1], pos2(255.0 + 10.0 * 80.0, 80.0)), CursorIcon::NotAllowed);
        assert_eq!((events(&r.project, true).len(), r.history.lens().0), (4, 2));
    }

    /// A right-drag from Project Media asks how to add the media: the drop menu opens and nothing is added yet.
    #[test]
    fn right_drag_drop_opens_the_drop_menu() {
        let mut r = Rig::new();
        r.project.media_pool = pool();
        let at = pos2(255.0 + 8.0 * 80.0, 80.0);
        r.frame(vec![Event::PointerMoved(at)]);
        DragAndDrop::set_payload(&r.ctx, crate::ui::MediaDrag::Pool(vec![0], None));
        r.frame(vec![Event::PointerMoved(at)]);
        r.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
        r.frame(vec![]);
        assert!(r.ctx.is_context_menu_open(), "drop menu");
        assert_eq!((events(&r.project, true).len(), r.history.lens().0), (1, 0));
        // A right-drag from the Explorer asks too; nothing goes to the app until a choice is made.
        let mut r = Rig::new();
        (r.drops.files, r.drops.items) = (vec!["v.mp4".into()], Some(pool()[..1].to_vec()));
        r.frame(vec![Event::PointerMoved(at)]);
        DragAndDrop::set_payload(&r.ctx, crate::ui::MediaDrag::File("v.mp4".into()));
        r.frame(vec![Event::PointerMoved(at)]);
        r.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
        r.frame(vec![]);
        assert!(r.ctx.is_context_menu_open() && r.drops.dropped_at.is_none(), "drop menu for files");
    }

    /// Take › Rename Active opens a rename box on the event; typing a name and Enter renames it in one undo step.
    #[test]
    fn rename_active_take() {
        let mut r = Rig::new();
        let id = r.clip().id.clone();
        rename_event(&r.ctx, &id);
        r.frame(vec![]);
        r.frame(vec![Event::Key { key: Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]); // the old name, "c"
        r.frame(vec![Event::Text("Take 2".into())]);
        r.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        r.frame(vec![]);
        assert_eq!((r.clip().name.as_str(), r.history.lens().0), ("Take 2", 1));
    }

    /// Files from Windows: the timeline reports where they were dropped (by track id) for the app to place once probed;
    /// a drop outside the lanes is left to the app (import only).
    #[test]
    fn file_drops_report_track_and_time() {
        let mut r = Rig::new();
        r.drops.files = vec!["v.mp4".into()];
        r.drops.items = Some(pool()[..1].to_vec());
        r.drops.os_pos = Some(pos2(255.0 + 8.0 * 80.0, 150.0)); // over Audio 1
        r.frame(vec![]);
        assert!(r.drops.dropped_at.is_none() && events(&r.project, false).is_empty());
        r.drops.os_dropped = true;
        r.frame(vec![]);
        let a1 = r.project.timeline.audio_tracks[0].id.clone();
        assert_eq!(r.drops.dropped_at.take(), Some((vec!["v.mp4".into()], Some(a1), 8.0, edit::DropMode::AcrossTime)));
        assert!(!r.drops.os_dropped);
        r.drops.os_pos = Some(pos2(100.0, 150.0)); // over the track list
        r.drops.os_dropped = true;
        r.frame(vec![]);
        assert!(r.drops.dropped_at.is_none() && r.drops.os_dropped);
    }

    /// R58: the Shuffle tool: dragging an event past the middle of the next one swaps them, in one undo step.
    #[test]
    fn shuffle_tool_swaps_events() {
        let mut r = Rig::new();
        r.opts.tool = EditTool::Shuffle;
        r.project.timeline.video_tracks[0].clips.push(Clip::new("d", 6.0, 2.0));
        // c is 2..6 (x 415..735): dragged 2 s later, its end (8) passes d's middle (7).
        r.drag(pos2(575.0, 90.0), pos2(735.0, 90.0));
        let at: Vec<(String, f64)> = r.project.timeline.video_tracks[0].clips.iter().map(|c| (c.name.clone(), c.position)).collect();
        assert_eq!(at, [("d".to_string(), 2.0), ("c".to_string(), 4.0)]);
        assert_eq!(r.history.lens().0, 1);
    }

    /// R58: the Split Trim tool: a click splits the event there; a drag splits where pressed and trims the dragged side.
    #[test]
    fn split_trim_tool_splits_and_trims() {
        let mut r = Rig::new();
        r.opts.tool = EditTool::SplitTrim;
        r.click(pos2(575.0, 90.0), Modifiers::NONE); // 4 s
        let spans = |r: &Rig| r.project.timeline.video_tracks[0].clips.iter().map(|c| (c.position, c.duration)).collect::<Vec<_>>();
        assert_eq!(spans(&r), [(2.0, 2.0), (4.0, 2.0)]);
        assert_eq!(r.history.lens().0, 1);
        // Pressed at 3 s inside the first part, dragged back to 2.5 s: it splits at 3 and the part before ends at 2.5.
        r.drag(pos2(495.0, 90.0), pos2(455.0, 90.0));
        assert_eq!(spans(&r), [(2.0, 0.5), (3.0, 1.0), (4.0, 2.0)]);
        assert_eq!(r.history.lens().0, 2);
    }

    /// R58: the Zoom tool: a band zooms to its time span without moving or selecting events; a click zooms in.
    #[test]
    fn zoom_tool_zooms_to_the_band() {
        let mut r = Rig::new();
        r.opts.tool = EditTool::Zoom;
        let zoom = r.project.timeline.zoom;
        r.drag(pos2(415.0, 60.0), pos2(575.0, 100.0)); // 2 s .. 4 s, over the event
        let tl = &r.project.timeline;
        assert!((tl.scroll_x - 2.0).abs() < 1e-6 && tl.zoom > zoom * 2.0, "{} {}", tl.scroll_x, tl.zoom);
        assert_eq!((r.clip().position, r.history.lens().0), (2.0, 0));
        assert!(r.sel.clips.is_empty());
        let z = r.project.timeline.zoom;
        r.click(pos2(600.0, 90.0), Modifiers::NONE);
        assert!((r.project.timeline.zoom - z * 2.0).abs() < 1e-9 && r.sel.clips.is_empty());
    }

    /// R58: Slip All Takes: an Alt+drag slips the inactive takes with the active one.
    #[test]
    fn slip_all_takes_drag() {
        let mut r = Rig::new();
        r.project.timeline.video_tracks[0].clips[0].in_point = 5.0;
        r.project.timeline.video_tracks[0].clips[0].takes = vec![crate::project::Take { media_id: "m2".into(), in_point: 8.0, name: "B".into() }];
        let alt = Modifiers { alt: true, ..Default::default() };
        r.drag_mod(pos2(575.0, 90.0), pos2(495.0, 90.0), alt); // the media moves 1 s left under the event
        assert_eq!((r.clip().in_point, r.clip().takes[0].in_point), (6.0, 8.0), "off: the active take alone");
        r.opts.slip_all_takes = true;
        r.drag_mod(pos2(575.0, 90.0), pos2(495.0, 90.0), alt);
        assert_eq!((r.clip().in_point, r.clip().takes[0].in_point), (7.0, 9.0), "on: every take");
    }

    /// R58: Expand Track Layers: an event overlapping the one before it sits on the B row and is hit there.
    #[test]
    fn expanded_layers_hit_their_own_row() {
        let mut r = Rig::new();
        r.project.timeline.video_tracks[0].clips.push(Clip::new("e", 5.0, 3.0)); // overlaps c (2..6) from 5 s
        let (c, e) = (r.project.timeline.video_tracks[0].clips[0].id.clone(), r.project.timeline.video_tracks[0].clips[1].id.clone());
        r.click(pos2(695.0, 60.0), Modifiers::NONE); // 5.5 s, upper half
        assert_eq!(r.sel.clips, std::slice::from_ref(&e), "not expanded: the later event is on top");
        r.project.timeline.video_tracks[0].expanded = true;
        r.click(pos2(695.0, 60.0), Modifiers::NONE);
        assert_eq!(r.sel.clips, [c], "the A row");
        r.click(pos2(695.0, 100.0), Modifiers::NONE);
        assert_eq!(r.sel.clips, [e], "the B row");
    }

    /// VEGAS: a double-click on an event's edge enters edge-trimming mode on that edge (the event selected, the cursor
    /// there); a double-click inside the event does not, and no undo step is made.
    #[test]
    fn expanded_view_has_a_transition_row() {
        let mut r = Rig::new();
        let mut e = Clip::new("e", 5.0, 3.0); // crossfades with c (2..6) from 5 s
        e.transition =
            Some(crate::project::Transition { plugin: "milan.tr.dissolve".into(), params: Default::default(), progress: Default::default() });
        let eid = e.id.clone();
        r.project.timeline.video_tracks[0].clips.push(e);
        r.project.timeline.video_tracks[0].expanded = true;
        // The lane is 49..110: A row 49..72, the transition row 72..87, B row 87..110.
        let row = Row { is_video: true, idx: 0, num: 0, top: 48.0, h: 64.0 };
        assert_eq!((ev_span(&row, Some(0)), xfade_row(&row), ev_span(&row, Some(1))), ((49.0, 72.0), (72.0, 87.0), (87.0, 110.0)));
        r.click(pos2(695.0, 80.0), Modifiers::NONE); // 5.5 s, in the transition row: no event there
        assert!(r.sel.clips.is_empty());
        let _ = crate::ui::take_tool(&r.ctx);
        r.double_click(pos2(695.0, 80.0));
        assert!(
            matches!(crate::ui::take_tool(&r.ctx), Some(crate::ui::ToolWin::Fx(edit::FxTarget::Transition(o))) if o == eid),
            "a double-click on the transition opens its properties"
        );
        r.double_click(pos2(800.0, 80.0)); // 7 s: no transition there
        assert!(crate::ui::take_tool(&r.ctx).is_none());
        r.project.timeline.video_tracks[0].clips[1].transition = None;
        assert_eq!(transition_at(&r.project.timeline.video_tracks[0].clips, &geo_for_test(), 695.0), None, "a plain crossfade has no properties");
        assert_eq!(r.history.lens().0, 0, "a view: no undo step");
    }

    /// The time mapping `Rig` lays out: lanes from x 255, 80 px per second at zoom 1, no scroll.
    fn geo_for_test() -> Geo {
        let r = Rect::from_min_max(pos2(255.0, 48.0), pos2(1180.0, 380.0));
        Geo {
            rect: r,
            header_w: 249.0,
            list: r,
            band: r,
            lanes: r,
            vscroll: r,
            hscroll: r,
            pps: BASE_PPS,
            scroll_x: 0.0,
            grid: (1.0, 0.0),
            grid_snap: false,
        }
    }

    #[test]
    fn double_click_on_an_edge_enters_edge_trimming() {
        let mut r = Rig::new();
        let id = r.clip().id.clone();
        r.double_click(pos2(600.0, 90.0));
        assert_eq!(r.sel.edge, None, "inside the event");
        r.double_click(pos2(733.0, 90.0)); // the end edge at 6 s (x 735)
        assert_eq!(r.sel.edge, Some(crate::ui::EdgeSel { clip: id.clone(), end: true, expanded: false }));
        assert_eq!((r.sel.clips.as_slice(), r.project.timeline.cursor_position), (std::slice::from_ref(&id), 6.0));
        r.double_click(pos2(417.0, 90.0)); // the start edge at 2 s
        assert_eq!((r.sel.edge.as_ref().map(|e| e.end), r.project.timeline.cursor_position), (Some(false), 2.0));
        assert_eq!((r.clip().position, r.clip().duration, r.history.lens().0), (2.0, 4.0, 0));
    }
}
