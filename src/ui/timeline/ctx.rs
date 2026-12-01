//! Timeline right-click menus (§6.8 tracks and lanes, §6.9 events, §6.10 marker bar, ruler and time display).
//! One handler sees every right-click in the timeline, including ones a child widget (track header, marker tag,
//! loop bar) took, works out what was clicked and shows that menu. Global actions go to the command bus;
//! actions on the clicked track / marker / region are done here.
use eframe::egui::*;
use crate::edit;
use crate::engine::plugins::{self, PluginKind};
use crate::history::History;
use crate::project::*;
use crate::ui::{EnvSel, Selection};
use super::super::keymap::Command::*;
use super::super::menus::{self, Fixed, M, M::*, Mark, cmd, entry, off, sep, sub};
use super::super::theme;
use crate::settings::TimeShown;
use super::ruler::band_rows;
use super::{FADE_PX, GROUP_H, Geo, Head, Rename, Row, TlState, envelopes};

#[derive(Clone, PartialEq, Debug)]
enum Target {
    TrackHeader(bool, usize),
    /// A track group's header row, by index in `Timeline::track_groups`.
    GroupHeader(usize),
    ListEmpty,
    /// The overlap of two events on a track: (outgoing, incoming) ids.
    Crossfade(String, String),
    /// An event's fade handle: (id, fade in).
    Fade(String, bool),
    /// A track envelope's point, or its line at a time (with the point starting that segment): track id, kind.
    EnvPoint(String, EnvKind, usize),
    EnvLine(String, EnvKind, f64, usize),
    /// The selected events; with the incoming event's id and the cut time when the click was on a cut's edge; the time
    /// clicked.
    Event(Option<(String, f64)>, f64),
    Lane(bool, usize),
    Selection,
    MarkerBar,
    Marker(usize),
    RegionStart(usize),
    RegionEnd(usize),
    /// R18a: a tag on the CD layout bar or the command bar.
    Bar(super::ruler::BarTag),
    LoopBar,
    Ruler,
    TimeDisplay,
    /// The menu after a right-drag of media onto the lanes.
    Drop(DropReq),
}

/// A right-drag media drop waiting on its menu: where it lands, what it adds and how.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct DropReq {
    pub target: Option<(bool, usize)>,
    pub time: f64,
    /// Media pool indices and their source range.
    pub idxs: Vec<usize>,
    /// Or files from the Explorer window, imported and placed by the app once a choice is made.
    pub files: Vec<std::path::PathBuf>,
    pub range: Option<(f64, f64)>,
    pub still_len: f64,
    pub xfade: bool,
}

const TAG: Vec2 = vec2(13.0, 14.0);
/// How near a cut a right-click offers Transition ▸ for it.
const CUT_PX: f32 = 8.0;

/// `env` is the View › Envelopes rows hidden (`EditOpts::hidden_envs`), None while envelopes are not shown.
fn target(g: &Geo, rows: &[Row], heads: &[Head], project: &Project, sel: &Selection, p: Pos2, env: Option<u16>) -> Option<Target> {
    let tl = &project.timeline;
    if Rect::from_min_size(g.rect.min, vec2(g.header_w, g.band.height())).contains(p) {
        return Some(Target::TimeDisplay);
    }
    if g.band.contains(p) {
        if let Some((b, _)) = super::ruler::bar_tags(g, tl).into_iter().find(|(_, r)| r.contains(p)) {
            return Some(Target::Bar(b));
        }
        let (loop_r, marker_r, _) = band_rows(g.band);
        if marker_r.contains(p) {
            let tag = |x: f32| Rect::from_min_size(pos2(x, marker_r.min.y), TAG).contains(p);
            if let Some(i) = tl.markers.iter().position(|m| tag(g.to_x(m.position).floor())) {
                return Some(Target::Marker(i));
            }
            if let Some(i) = tl.regions.iter().position(|r| tag(g.to_x(r.start).floor())) {
                return Some(Target::RegionStart(i));
            }
            if let Some(i) = tl.regions.iter().position(|r| tag(g.to_x(r.end).floor() - 12.0)) {
                return Some(Target::RegionEnd(i));
            }
            return Some(Target::MarkerBar);
        }
        return Some(if loop_r.expand2(vec2(0.0, 1.0)).contains(p) { Target::LoopBar } else { Target::Ruler });
    }
    let row = rows.iter().find(|r| p.y >= r.top && p.y < r.top + r.h);
    if g.list.contains(p) {
        if let Some(h) = heads.iter().find(|h| p.y >= h.top && p.y < h.top + GROUP_H) {
            return Some(Target::GroupHeader(h.group));
        }
        return Some(row.map_or(Target::ListEmpty, |r| Target::TrackHeader(r.is_video, r.idx)));
    }
    if g.lanes.contains(p) {
        let time = g.to_time(p.x);
        // A fade handle: the top corner zone `hit_clip` drags the fade from (R58: of the event's own row when the
        // track's layers are expanded).
        let fade = row.and_then(|r| {
            let track = &tl.tracks(r.is_video)[r.idx];
            let layers = super::track_layers(track);
            track.clips.iter().enumerate().rev().find_map(|(j, c)| {
                let top = super::ev_span(r, layers.as_ref().map(|l| l[j])).0;
                if p.y < top || p.y - top > FADE_PX {
                    return None;
                }
                let (x0, x1) = (g.to_x(c.position), g.to_x(c.position + c.duration));
                let (fi, fo) = (x0 + (c.fade_in * g.pps) as f32, x1 - (c.fade_out * g.pps) as f32);
                if p.x < x0 || p.x > x1 {
                    None
                } else if (p.x - fi).abs() <= FADE_PX && p.x - x0 < x1 - p.x {
                    Some(Target::Fade(c.id.clone(), true))
                } else {
                    ((p.x - fo).abs() <= FADE_PX).then(|| Target::Fade(c.id.clone(), false))
                }
            })
        });
        // An envelope point, else its line unless a fade handle is there.
        if let Some(h) = env.and_then(|hidden| envelopes::hit(g, rows, project, p, hidden)).filter(|h| h.point.is_some() || fade.is_none()) {
            if !tl.tracks(h.is_video)[h.track].locked {
                return Some(match h.point {
                    Some(k) => Target::EnvPoint(h.owner, h.kind, k),
                    None => Target::EnvLine(h.owner, h.kind, time, h.seg),
                });
            }
        }
        let mut cut = None;
        if let Some(r) = row {
            let clips = &tl.tracks(r.is_video)[r.idx].clips;
            let xfade = clips.iter().enumerate().find_map(|(i, a)| {
                let b = clips[i + 1..].iter().find(|b| b.position < a.position + a.duration && b.position >= a.position)?;
                (time >= b.position && time <= a.position + a.duration).then(|| Target::Crossfade(a.id.clone(), b.id.clone()))
            });
            if xfade.is_some() {
                return xfade;
            }
            if fade.is_some() {
                return fade;
            }
            // Near a video cut (two events butting): the cut can become a transition.
            let tol = 0.5 / project.settings.frame_rate.max(1.0);
            let end = |c: &Clip| c.position + c.duration;
            cut = clips
                .iter()
                .filter(|b| r.is_video && (p.x - g.to_x(b.position)).abs() <= CUT_PX)
                .find(|b| clips.iter().any(|a| a.position < b.position && (end(a) - b.position).abs() <= tol))
                .map(|b| (b.id.clone(), b.position));
        }
        if !sel.clips.is_empty() {
            return Some(Target::Event(cut, time));
        }
        if tl.loop_region.is_some_and(|(a, b)| b > a && time >= a && time <= b) {
            return Some(Target::Selection);
        }
        return row.map(|r| Target::Lane(r.is_video, r.idx));
    }
    None
}

/// Open the menu for a right-click anywhere in the timeline (or `drop`, a right-drag of media released at a point)
/// and keep showing it while open.
#[allow(clippy::too_many_arguments)]
pub(super) fn menu(
    ui: &Ui,
    response: &Response,
    g: &Geo,
    rows: &[Row],
    heads: &[Head],
    project: &mut Project,
    history: &mut History,
    sel: &mut Selection,
    st: &mut TlState,
    env: Option<u16>,
    xf: (f64, bool),
    drop: Option<(Pos2, DropReq)>,
    drops: &mut crate::ui::FileDrag,
) {
    let tid = ui.id().with("ctx_target");
    let clicked = ui.input(|i| i.pointer.button_clicked(PointerButton::Secondary).then(|| i.pointer.interact_pos()).flatten());
    // R18a: Shift+F10 opens the focus event's menu (at its middle, where it is on screen), else the one under the pointer.
    let key = ui.ctx().data_mut(|d| d.remove_temp::<bool>(super::context_key_id())).unwrap_or(false);
    let at_event = || {
        let id = sel.clips.last()?;
        let (r, c) = (project.find_clip(id)?, project.clip(id)?);
        let row = rows.iter().find(|w| w.is_video == r.is_video && w.idx == r.track_idx)?;
        let (x0, x1) = (g.to_x(c.position).max(g.lanes.min.x), g.to_x(c.position + c.duration).min(g.lanes.max.x));
        let p = pos2((x0 + x1) / 2.0, row.top + row.h / 2.0);
        (x0 < x1 && g.lanes.contains(p)).then_some(p)
    };
    let clicked = clicked.or_else(|| if key { at_event().or_else(|| ui.input(|i| i.pointer.hover_pos())) } else { None });
    let open_at = drop.map(|(p, r)| (p, Target::Drop(r))).or_else(|| {
        clicked
            .filter(|p| g.rect.contains(*p) && ui.ctx().layer_id_at(*p) == Some(ui.layer_id()))
            .and_then(|p| target(g, rows, heads, project, sel, p, env).map(|t| (p, t)))
    });
    if let Some((_, tg)) = &open_at {
        ui.data_mut(|d| d.insert_temp(tid, tg.clone()));
        st.env_text = None;
    }
    let Some(tg) = ui.data(|d| d.get_temp::<Target>(tid)) else { return };
    menus::context_at(response, open_at.map(|o| o.0), |ui| match tg {
        Target::TrackHeader(v, i) => track_header(ui, project, history, &sel.tracks, st, v, i),
        Target::GroupHeader(k) => {
            let gid = project.timeline.track_groups.get(k).map(|g| g.id.clone());
            track_group(ui, project, history, &sel.tracks, st, gid);
        }
        Target::ListEmpty => {
            cmd(ui, "&Open...", Open);
            cmd(ui, "&Insert Audio Track", InsertAudioTrack);
            cmd(ui, "Insert &Video Track", InsertVideoTrack);
            sep(ui);
            cmd(ui, "&Preferences...", Preferences);
            // Milan Pro's own: the way back from a track header's Hide.
            let tl = &project.timeline;
            let hidden = tl.video_tracks.iter().chain(&tl.audio_tracks).filter(|t| t.hidden).count();
            if hidden > 0 {
                sep(ui);
                if entry(ui, &format!("Show &Hidden Tracks ({hidden})"), "", true, Mark::None) {
                    project.timeline.video_tracks.iter_mut().chain(project.timeline.audio_tracks.iter_mut()).for_each(|t| t.hidden = false);
                    project.mark_modified(); // a view change: no undo step
                }
            }
        }
        Target::Crossfade(ref a, ref b) => {
            // Inside the overlap, so a transition lands on it.
            let mid = project.clip(a).zip(project.clip(b)).map_or(0.0, |(a, b)| (b.position + a.position + a.duration) * 0.5);
            transition_items(ui, project, history, b, mid, xf);
            sub(ui, "&Fade Type", true, |ui| {
                // A curve pair: the outgoing event's fade-out, then the incoming one's fade-in.
                const CURVES: [(&str, Curve); 5] =
                    [("Linear", Curve::Linear), ("Fast", Curve::Fast), ("Slow", Curve::Slow), ("Smooth", Curve::Smooth), ("Sharp", Curve::Sharp)];
                let cur = project.clip(a).map(|c| c.fade_out_curve).zip(project.clip(b).map(|c| c.fade_in_curve));
                for (out_name, out) in CURVES {
                    sub(ui, &format!("{out_name} Out"), true, |ui| {
                        for (in_name, inc) in CURVES {
                            if entry(ui, &format!("{out_name} Out, {in_name} In"), "", true, Mark::Radio(cur == Some((out, inc)))) {
                                let before = project.clone();
                                if edit::set_crossfade_curve(project, a, b, out, inc) {
                                    history.push(before);
                                }
                            }
                        }
                    });
                }
            });
        }
        Target::Fade(ref id, is_in) => {
            sub(ui, if is_in { "Fade &In" } else { "Fade &Out" }, true, |ui| {
                let dir = if is_in { "in from" } else { "out to" };
                // R58: an audio fade's start (fade-in) or end (fade-out) level, relative to the event's level.
                if project.find_clip(id).is_some_and(|r| !r.is_video) {
                    let cur = project.clip(id).map(|c| if is_in { c.fade_in_db } else { c.fade_out_db });
                    for (label, db) in [("6.0 dB", Some(6.0)), ("0 dB", Some(0.0)), ("-Inf dB", None)] {
                        if entry(ui, &format!("Fade {dir} {label}"), "", true, Mark::Radio(cur == Some(db))) {
                            let before = project.clone();
                            if edit::set_fade_level(project, id, is_in, db) {
                                history.push(before);
                            }
                        }
                    }
                    sep(ui);
                }
                let cur = project.clip(id).map(|c| if is_in { c.fade_in_curve } else { c.fade_out_curve });
                for (name, curve) in
                    [("&Linear", Curve::Linear), ("S&mooth", Curve::Smooth), ("&Fast", Curve::Fast), ("&Slow", Curve::Slow), ("S&harp", Curve::Sharp)]
                {
                    if entry(ui, name, "", true, Mark::Radio(cur == Some(curve))) {
                        let before = project.clone();
                        if edit::set_fade_curve(project, id, is_in, curve) {
                            history.push(before);
                        }
                    }
                }
                sep(ui);
                // R58: attack, sustain and release back to their defaults: no fades, 0 dB (or full opacity).
                if entry(ui, "Reset ASR", "", true, Mark::None) {
                    let before = project.clone();
                    if edit::reset_asr(project, id) {
                        history.push(before);
                    }
                }
            });
        }
        Target::EnvPoint(ref track, kind, k) => env_point(ui, project, history, sel, st, track, kind, k),
        Target::EnvLine(ref track, kind, t, seg) => env_line(ui, project, history, sel, track, kind, t, seg),
        Target::Event(ref cut, time) => {
            let is_video = sel.clips.last().and_then(|id| project.find_clip(id)).is_some_and(|c| c.is_video);
            menus::show(ui, if is_video { VIDEO_EVENT } else { AUDIO_EVENT });
            if let Some((b, at)) = cut {
                sep(ui);
                transition_items(ui, project, history, b, *at, xf);
            } else if let Some(c) = sel.clips.last().and_then(|id| project.clip(id)) {
                // A transition with nothing before it (a fade-in) or after it (a fade-out) is removed from its event's
                // menu: the one in the half clicked, else the other.
                let (has_in, has_out) = (c.transition.is_some(), c.transition_out.is_some());
                let out = has_out && (!has_in || time >= c.position + c.duration * 0.5);
                let owner = if out { format!("{}{}", c.id, edit::TRANSITION_OUT) } else { c.id.clone() };
                if has_in || has_out {
                    sep(ui);
                    transition_tail(ui, project, history, &owner, true);
                }
            }
        }
        Target::Lane(v, i) => lane(ui, project, history, &sel.tracks, st, v, i),
        Target::Selection => {
            cmd(ui, "&Insert Empty Event", InsertEmptyEvent);
            cmd(ui, "&Zoom Selection", ZoomSelection);
        }
        Target::MarkerBar => marker_bar(ui, project, history),
        Target::Marker(i) => {
            let Some(m) = project.timeline.markers.get(i).cloned() else { return };
            if entry(ui, "&Go To", "", true, Mark::None) {
                project.timeline.cursor_position = m.position;
            }
            if entry(ui, "&Rename", "", true, Mark::None) {
                st.rename = Some((Rename::Marker(i), m.name));
            }
            sep(ui);
            if entry(ui, "&Delete", "", true, Mark::None) {
                history.push(project.clone());
                project.timeline.markers.remove(i);
                project.mark_modified();
            }
        }
        Target::RegionStart(i) | Target::RegionEnd(i) => {
            let Some(r) = project.timeline.regions.get(i).cloned() else { return };
            let start = matches!(tg, Target::RegionStart(_));
            if entry(ui, "&Go To", "", true, Mark::None) {
                project.timeline.cursor_position = if start { r.start } else { r.end };
            }
            let (other, at) = if start { ("Go to &End", r.end) } else { ("Go to S&tart", r.start) };
            if entry(ui, other, "", true, Mark::None) {
                project.timeline.cursor_position = at;
            }
            if entry(ui, "&Select Region", "", true, Mark::None) {
                project.timeline.loop_region = Some((r.start, r.end));
            }
            if start && entry(ui, "&Rename", "", true, Mark::None) {
                st.rename = Some((Rename::Region(i), r.name));
            }
            sep(ui);
            off(ui, "&Create Subclip", Fixed("timeline regions are not media: create subclips in the Trimmer or from an event"));
            sep(ui);
            if entry(ui, "&Delete", "", true, Mark::None) {
                history.push(project.clone());
                project.timeline.regions.remove(i);
                project.mark_modified();
            }
        }
        Target::Bar(b) => {
            use super::ruler::BarTag;
            let Some(at) = b.time(&project.timeline) else { return };
            if entry(ui, "&Go To", "", true, Mark::None) {
                project.timeline.cursor_position = at;
            }
            match b {
                BarTag::Command(i) if entry(ui, "&Edit...", "", true, Mark::None) => super::edit_command(ui.ctx(), i),
                BarTag::CdTrack(i, _) if entry(ui, "&Select Track", "", true, Mark::None) => {
                    project.timeline.loop_region = project.timeline.cd_tracks.get(i).map(|c| (c.start, c.end));
                }
                _ => {}
            }
            sep(ui);
            if entry(ui, "&Delete", "", true, Mark::None) {
                history.push(project.clone());
                let tl = &mut project.timeline;
                match b {
                    BarTag::Command(i) => _ = tl.commands.remove(i),
                    BarTag::CdTrack(i, _) => _ = tl.cd_tracks.remove(i),
                    BarTag::CdIndex(i) => _ = tl.cd_indexes.remove(i),
                }
                project.mark_modified();
            }
        }
        Target::LoopBar => menus::show(ui, LOOP_BAR),
        Target::Ruler => menus::show(ui, menus::RULER_MENU),
        Target::TimeDisplay => {
            menus::show(ui, TIME_DISPLAY);
            time_display_colors(ui);
        }
        Target::Drop(ref req) => drop_menu(ui, project, history, sel, drops, req),
    });
}

/// Right-drag drop menu: the media is added only once a choice is made (one undo step; the new events selected).
/// Add as Takes over an event adds the media to it as takes; elsewhere it makes a new event with them. Explorer
/// files go to the app (`dropped_at`), which places them the same way once probed.
fn drop_menu(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &mut Selection, drops: &mut crate::ui::FileDrag, req: &DropReq) {
    use edit::DropMode::*;
    for (label, mode) in [("Add Across &Time", AcrossTime), ("Add Across T&racks", AcrossTracks), ("Add as Ta&kes", AsTakes)] {
        if entry(ui, label, "", true, Mark::None) {
            if !req.files.is_empty() {
                let track = req.target.and_then(|(v, i)| project.timeline.tracks(v).get(i)).map(|t| t.id.clone());
                drops.dropped_at = Some((req.files.clone(), track, req.time, mode));
                continue;
            }
            let before = project.clone();
            let ids = edit::drop_media_as(project, &req.idxs, req.range, req.target, req.time, req.still_len, req.xfade, mode);
            if !ids.is_empty() {
                history.push(before);
                (sel.clips, sel.list_focus, sel.env) = (ids, false, None);
            }
        }
    }
    sep(ui);
    entry(ui, "&Cancel", "", true, Mark::None);
}

/// Transition ▸ (the transitions, the one into event `b` checked; one picked goes on at time `at`, a cut converted
/// with `xf` = (cut-to-overlap, Automatic Crossfades)) and Remove Transition. Audio crossfades have no transitions.
fn transition_items(ui: &mut Ui, project: &mut Project, history: &mut History, b: &str, at: f64, xf: (f64, bool)) {
    let Some(r) = project.find_clip(b) else { return };
    let track = project.timeline.tracks(r.is_video)[r.track_idx].id.clone();
    let cur = project.clip(b).and_then(|c| c.transition.as_ref()).map(|t| t.plugin.clone());
    if !r.is_video {
        return off(ui, "&Transition", Fixed("audio crossfades have no transitions (use Fade Type)"));
    }
    sub(ui, "&Transition", true, |ui| {
        for info in plugins::catalog(PluginKind::Transition) {
            if entry(ui, info.name, "", true, Mark::Radio(cur.as_deref() == Some(info.id))) {
                let tr = edit::transition_of(&plugins::new_fx(info, info.presets.first()));
                let before = project.clone();
                if edit::set_transition(project, &track, at, tr, xf.0, xf.1) {
                    history.push(before);
                } else if !xf.1 && cur.is_none() {
                    crate::ui::hint(ui.ctx(), "Turn on Automatic Crossfades to convert a cut to a transition.");
                }
            }
        }
    });
    transition_tail(ui, project, history, b, cur.is_some());
}

/// Transition Properties... (its FX window) and Remove Transition, for the transition into event `owner` (or out of
/// it, with `edit::TRANSITION_OUT`).
fn transition_tail(ui: &mut Ui, project: &mut Project, history: &mut History, owner: &str, has: bool) {
    if entry(ui, "Transition &Properties...", "", has, Mark::None) {
        crate::ui::open_tool(ui.ctx(), crate::ui::ToolWin::Fx(edit::FxTarget::Transition(owner.to_string())));
    }
    if entry(ui, "&Remove Transition", "", has, Mark::None) {
        let before = project.clone();
        let (id, out) = edit::split_owner(owner);
        if edit::remove_transition(project, id, out) {
            history.push(before);
        }
    }
}

/// Mute / Solo / Lock (and Show in Preview on video) for one track.
fn switches(ui: &mut Ui, project: &mut Project, history: &mut History, v: bool, i: usize) {
    let tr = project.timeline.tracks(v)[i].clone();
    let mut toggle = |ui: &mut Ui, label: &str, on: bool, f: fn(&mut Track)| {
        if entry(ui, label, "", true, Mark::Check(on)) {
            history.push(project.clone());
            f(&mut project.timeline.tracks_mut(v)[i]);
            project.mark_modified();
        }
    };
    toggle(ui, "&Mute", tr.muted, |t| t.muted = !t.muted);
    toggle(ui, "&Solo", tr.solo, |t| t.solo = !t.solo);
    if !v {
        toggle(ui, "&Invert Phase", tr.invert, |t| t.invert = !t.invert);
    }
    // Milan Pro's own switches.
    toggle(ui, "&Lock", tr.locked, |t| t.locked = !t.locked);
    if v {
        toggle(ui, "Show in &Preview", tr.visible, |t| t.visible = !t.visible);
    }
}

/// Insert/Remove Envelope ▸ for one track: a check per envelope it has.
fn env_toggles(ui: &mut Ui, project: &mut Project, history: &mut History, v: bool, i: usize) {
    let items = if v {
        [("&Mute", EnvKind::Mute), ("&Composite Level", EnvKind::CompositeLevel), ("&Fade to Color", EnvKind::FadeToColor)]
    } else {
        [("&Mute", EnvKind::Mute), ("&Volume", EnvKind::Volume), ("&Pan", EnvKind::Pan)]
    };
    for (label, kind) in items {
        let Some(tr) = project.timeline.tracks(v).get(i) else { continue };
        let (id, has) = (tr.id.clone(), tr.envelopes.iter().any(|e| e.kind == kind));
        if entry(ui, label, "", !tr.locked, Mark::Check(has)) {
            let before = project.clone();
            if edit::set_envelope(project, &[id], kind, !has) {
                history.push(before);
            }
        }
    }
}

const ENV_CURVES: [(&str, Curve); 6] = [
    ("&Linear Fade", Curve::Linear),
    ("&Fast Fade", Curve::Fast),
    ("&Slow Fade", Curve::Slow),
    ("S&mooth Fade", Curve::Smooth),
    ("S&harp Fade", Curve::Sharp),
    ("H&old", Curve::Hold),
];

fn env_of(project: &Project, owner: &str, kind: EnvKind) -> Option<Envelope> {
    edit::envelope_of(project, owner, kind).map(|e| e.0)
}

/// One undo step for an edit of envelope `kind` on track `track`.
fn env_edit(project: &mut Project, history: &mut History, track: &str, kind: EnvKind, f: impl FnOnce(&mut Envelope) -> bool) {
    let before = project.clone();
    if edit::edit_envelope(project, track, kind, f) {
        history.push(before);
    }
}

/// The curve items, checked by point `k`'s curve; they set the curve after each of points `keys`.
fn env_curves(ui: &mut Ui, project: &mut Project, history: &mut History, track: &str, kind: EnvKind, k: usize, keys: &[usize]) {
    let cur = env_of(project, track, kind).and_then(|e| e.points.keys.get(k).map(|x| x.curve));
    for (name, curve) in ENV_CURVES {
        if entry(ui, name, "", true, Mark::Radio(cur == Some(curve))) {
            env_edit(project, history, track, kind, |e| edit::env_set_curve(e, keys, curve));
        }
    }
}

/// R8c: the envelope menus' Properties: an FX envelope's opens its plug-in's settings (the track's or bus's FX window).
fn env_properties(ui: &mut Ui, project: &Project, owner: &str, kind: EnvKind) {
    let parent = (kind == EnvKind::FxParam).then(|| edit::fx_owner_parts(owner)).flatten().map(|p| p.0);
    let Some(parent) = parent else {
        return off(ui, "&Properties", Fixed("only an FX envelope has properties: its plug-in's settings"));
    };
    if entry(ui, "&Properties", "", true, Mark::None) {
        let target = if project.find_track(parent).is_some() { edit::FxTarget::Track(parent.into()) } else { edit::FxTarget::Bus(parent.into()) };
        crate::ui::open_tool(ui.ctx(), crate::ui::ToolWin::Fx(target));
    }
}

/// Envelope point menu (§6.7). It acts on the selected points when the clicked one is among them.
#[allow(clippy::too_many_arguments)]
fn env_point(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &mut Selection, st: &mut TlState, track: &str, kind: EnvKind, k: usize) {
    let keys = sel.env.as_ref().filter(|s| s.track == track && s.kind == kind && s.keys.contains(&k)).map_or(vec![k], |s| s.keys.clone());
    let lane_end = |f: f32| edit::env_clamp(kind, edit::lane_value(kind, f));
    let (above, below) = envelopes::presets(kind);
    let named = |v: f32| (format!("Set to {}", envelopes::value_label(project, track, kind, v)), v);
    // R8c: an FX envelope's default is its parameter's.
    let default = edit::fx_default_unit(project, track).filter(|_| kind == EnvKind::FxParam).unwrap_or(edit::env_default(kind));
    let items = std::iter::once(("Set to Ma&ximum".to_string(), lane_end(1.0)))
        .chain(above.into_iter().map(named))
        .chain([("Set to D&efault".to_string(), default)])
        .chain(below.into_iter().map(named))
        .chain([("Set to M&inimum".to_string(), lane_end(0.0))]);
    let items: Vec<(String, f32)> = items.collect();
    for (label, v) in items {
        if entry(ui, &label, "", true, Mark::None) {
            env_edit(project, history, track, kind, |e| edit::env_set_values(e, &keys, v));
        }
    }
    sep(ui);
    sub(ui, "Set &To", true, |ui| {
        let now = env_of(project, track, kind).and_then(|e| e.points.keys.get(k).map(|x| x.v)).unwrap_or(0.0);
        let text = st.env_text.get_or_insert_with(|| envelopes::value_text(kind, now));
        let r = ui.add(TextEdit::singleline(text).desired_width(140.0));
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Some(v) = envelopes::parse_value(kind, text) {
                env_edit(project, history, track, kind, |e| edit::env_set_values(e, &keys, v));
                ui.close_menu();
            }
        }
    });
    sep(ui);
    if entry(ui, "&Delete", "", keys.iter().any(|&i| i > 0), Mark::None) {
        env_edit(project, history, track, kind, |e| edit::env_delete(e, &keys));
        sel.env = None; // the indices after the deleted points have moved
    }
    sep(ui);
    env_curves(ui, project, history, track, kind, k, &keys);
    sep(ui);
    env_properties(ui, project, track, kind);
}

/// Envelope line menu (§6.7): `t` is where it was clicked, `seg` the point starting that segment.
#[allow(clippy::too_many_arguments)]
fn env_line(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &mut Selection, track: &str, kind: EnvKind, t: f64, seg: usize) {
    if entry(ui, "Add &Point", "", true, Mark::None) {
        let mut k = None;
        let t = edit::envelope_of(project, track, kind).map_or(t, |e| (t - e.1) / e.2); // the envelope's own time
        env_edit(project, history, track, kind, |e| {
            k = Some(edit::env_insert(e, t, e.at(t)));
            true
        });
        if let Some(k) = k {
            sel.env = Some(EnvSel { track: track.to_string(), kind, keys: vec![k] });
        }
    }
    sep(ui);
    env_curves(ui, project, history, track, kind, seg, &[seg]);
    sep(ui);
    let all: [(&str, fn(&mut Envelope) -> bool); 3] =
        [("Fl&ip All Points", edit::env_flip), ("Thi&n All Points", edit::env_thin), ("&Reset All", edit::env_reset)];
    for (label, f) in all {
        if entry(ui, label, "", true, Mark::None) {
            env_edit(project, history, track, kind, f);
            sel.env = None; // Thin moves the indices
        }
    }
    sep(ui);
    env_properties(ui, project, track, kind);
}

/// Track ≡ / ⋯ button menu: the switches, default height and the button-set entry.
pub(super) fn more_menu(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &mut Selection, v: bool, i: usize) {
    if i >= project.timeline.tracks(v).len() {
        return;
    }
    if v {
        // The hidden video buttons (§5.9.3): Bypass Motion Blur and Track Motion; then Make Compositing Parent / Child,
        // and a parent's Parent Composite Mode and Parent Motion.
        let tr = &project.timeline.video_tracks[i];
        let (id, locked, bypass, child, pmode) = (tr.id.clone(), tr.locked, tr.bypass_blur, tr.child, tr.parent_mode);
        let parent = edit::is_parent(&project.timeline, i);
        if entry(ui, "&Bypass Motion Blur", "", !locked, Mark::Check(bypass)) {
            history.push(project.clone());
            project.timeline.video_tracks[i].bypass_blur = !bypass;
            project.mark_modified();
        }
        if entry(ui, "Track &Motion...", "", true, Mark::None) {
            crate::ui::open_tool(ui.ctx(), crate::ui::ToolWin::TrackMotion(id.clone()));
        }
        // The fx and Comp buttons are on the header (R49: unless the button set hides them, then here).
        hidden_buttons(ui, project, history, true, i);
        // Make Compositing Child joins the parent above (the top track has none); Make Compositing Parent leaves it.
        let ids = if sel.tracks.contains(&id) { sel.tracks.clone() } else { vec![id.clone()] };
        for (label, to_child, on) in [("Make Compositing &Parent", false, child), ("Make Compositing &Child", true, !child && i > 0)] {
            if entry(ui, label, "", on && !locked, Mark::None) {
                let before = project.clone();
                if edit::set_child(project, &ids, to_child) {
                    history.push(before);
                }
            }
        }
        if parent {
            sub(ui, "Parent Composite Mo&de", !locked, |ui| {
                if let Some(m) = crate::ui::trackmotion::composite_menu(ui, pmode, !locked) {
                    let before = project.clone();
                    if edit::set_parent_mode(project, &id, m) {
                        history.push(before);
                    }
                }
            });
            if entry(ui, "Parent M&otion...", "", true, Mark::None) {
                crate::ui::open_tool(ui.ctx(), crate::ui::ToolWin::ParentMotion(id.clone()));
            }
        }
        sep(ui);
    } else {
        // Arm for Record leads the hidden audio buttons. Through the app (it owns the input device): this track
        // becomes the focus, then Arm toggles it, as the header's Arm button does.
        let (id, armed) = (project.timeline.audio_tracks[i].id.clone(), project.timeline.audio_tracks[i].armed);
        let st = menus::state(ui.ctx());
        if entry(ui, "&Arm for Record", &super::super::keymap::shortcut_text(Arm), !st.recording, Mark::Check(armed)) {
            (sel.tracks, sel.list_focus, sel.env) = (vec![id.clone()], true, None);
            menus::send(ui.ctx(), Arm);
        }
        sep(ui);
    }
    if !v {
        hidden_buttons(ui, project, history, false, i);
    }
    switches(ui, project, history, v, i);
    if entry(ui, "Default Track &Height", "Ctrl+`", project.timeline.tracks(v)[i].height > 0.0, Mark::None) {
        project.timeline.tracks_mut(v)[i].height = 0.0;
        project.mark_modified(); // a view change: no undo step
    }
    sep(ui);
    // R49 (VEGAS 19): which buttons the headers of this kind show.
    if entry(ui, "Edit Visible Button Set...", "", true, Mark::None) {
        menus::send(ui.ctx(), super::super::keymap::Command::EditButtonSet(v));
    }
}

/// R49: the header buttons Edit Visible Button Set hid, as More menu rows: Compositing Mode ▸, Track FX..., Mute and
/// Solo (Arm for Record is always in the audio menu).
fn hidden_buttons(ui: &mut Ui, project: &mut Project, history: &mut History, v: bool, i: usize) {
    let set = super::tracks::header_buttons(ui.ctx());
    let tr = &project.timeline.tracks(v)[i];
    let (id, locked, comp, muted, solo) = (tr.id.clone(), tr.locked, tr.composite, tr.muted, tr.solo);
    if v && set.hides(true, "comp") {
        sub(ui, "Compositing &Mode", !locked, |ui| {
            if let Some(m) = crate::ui::trackmotion::composite_menu(ui, comp, !locked) {
                let before = project.clone();
                if edit::set_composite(project, &id, m) {
                    history.push(before);
                }
            }
        });
    }
    if set.hides(v, "fx") && entry(ui, "Track &FX...", "", true, Mark::None) {
        crate::ui::open_tool(ui.ctx(), crate::ui::ToolWin::Fx(edit::FxTarget::Track(id.clone())));
    }
    for (key, label, on) in [("mute", "M&ute", muted), ("solo", "S&olo", solo)] {
        if set.hides(v, key) && entry(ui, label, "", true, Mark::Check(on)) {
            history.push(project.clone());
            let tr = &mut project.timeline.tracks_mut(v)[i];
            if key == "mute" {
                tr.muted = !tr.muted
            } else {
                tr.solo = !tr.solo
            }
            project.mark_modified();
        }
    }
}

fn duplicate_track(project: &mut Project, history: &mut History, v: bool, i: usize) {
    history.push(project.clone());
    let mut tr = project.timeline.tracks(v)[i].clone();
    tr.id = uuid::Uuid::new_v4().to_string();
    // The copies form groups of their own, not with the originals' mates.
    let mut groups = std::collections::HashMap::new();
    for c in &mut tr.clips {
        c.id = uuid::Uuid::new_v4().to_string();
        c.group = c.group.take().map(|g| groups.entry(g).or_insert_with(|| uuid::Uuid::new_v4().to_string()).clone());
    }
    project.timeline.tracks_mut(v).insert(i + 1, tr);
    edit::dissolve_lone_groups(&mut project.timeline); // a copy whose mates were on other tracks is alone
    edit::tidy_track_groups(&mut project.timeline); // a copy inside a track group joins it
    project.mark_modified();
}

/// Delete track `i`, or every selected track when it is one of them.
fn delete_track(project: &mut Project, history: &mut History, sel: &[String], st: &mut TlState, v: bool, i: usize) {
    let before = project.clone();
    let id = project.timeline.tracks(v)[i].id.clone();
    let ids = if sel.contains(&id) { sel.to_vec() } else { vec![id] };
    if edit::delete_tracks(project, &ids) {
        history.push(before);
    }
    // Row numbers after the removed track shift (selections are ids and drop the gone ones themselves).
    st.anchor = None;
}

fn track_rows(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &[String], st: &mut TlState, v: bool, i: usize) {
    if entry(ui, "D&uplicate Track", "", true, Mark::None) {
        duplicate_track(project, history, v, i);
    }
    if entry(ui, "&Delete Track", "", true, Mark::None) {
        delete_track(project, history, sel, st, v, i);
    }
}

/// Track Group ▸ for the selected tracks; `gid` is the group of the track (or header) clicked.
fn track_group(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &[String], st: &mut TlState, gid: Option<String>) {
    let grp = gid.as_ref().and_then(|id| project.timeline.track_groups.iter().find(|g| g.id == *id)).cloned();
    if entry(ui, "&Rename Track Group", "", grp.is_some(), Mark::None) {
        if let Some(g) = &grp {
            st.rename = Some((Rename::Group(g.id.clone()), g.name.clone()));
        }
    }
    sep(ui);
    let undoable = |project: &mut Project, history: &mut History, f: &dyn Fn(&mut Project) -> bool| {
        let before = project.clone();
        if f(project) {
            history.push(before);
        }
    };
    if entry(ui, "&Group Selected Tracks", "", !sel.is_empty(), Mark::None) {
        undoable(project, history, &|p| edit::group_tracks(p, sel));
    }
    let any = sel.iter().any(|id| project.timeline.group_of(id).is_some());
    if entry(ui, "&Ungroup Selected Tracks", "", any, Mark::None) {
        undoable(project, history, &|p| edit::ungroup_tracks(p, sel));
    }
    for (label, collapse) in [("&Collapse", true), ("E&xpand", false)] {
        if entry(ui, label, "", grp.as_ref().is_some_and(|g| g.collapsed != collapse), Mark::None) {
            if let Some(g) = project.timeline.track_groups.iter_mut().find(|g| Some(&g.id) == gid.as_ref()) {
                g.collapsed = collapse;
                project.mark_modified(); // a view change: no undo step
            }
        }
    }
    sep(ui);
    let first = grp.as_ref().and_then(|g| g.tracks.first().cloned());
    for (label, solo, c, on) in [
        ("&Mute Track Group", false, GroupMute, grp.as_ref().is_some_and(|g| g.muted)),
        ("&Solo Track Group", true, GroupSolo, grp.as_ref().is_some_and(|g| g.solo)),
    ] {
        if entry(ui, label, &super::super::keymap::shortcut_text(c), first.is_some(), Mark::Check(on)) {
            if let Some(f) = &first {
                undoable(project, history, &|p| edit::toggle_track_groups(p, std::slice::from_ref(f), solo));
            }
        }
    }
}

fn track_group_and_color(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &[String], st: &mut TlState, v: bool, i: usize) {
    let gid = project.timeline.tracks(v).get(i).and_then(|t| project.timeline.group_of(&t.id)).map(|g| g.id.clone());
    sub(ui, "Track &Group", true, |ui| track_group(ui, project, history, sel, st, gid));
    // R58: Color A-H or a custom colour, on the clicked track (every selected track when it is one of them); one undo
    // step for a pick, and one for a drag in the custom colour picker.
    sub(ui, "Trac&k Display Color", true, |ui| {
        let t = theme::get();
        let Some(tr) = project.timeline.tracks(v).get(i) else { return };
        let ids = if sel.contains(&tr.id) { sel.to_vec() } else { vec![tr.id.clone()] };
        let (cur, num) = (tr.color, if v { i } else { project.timeline.video_tracks.len() + i });
        let mut pick = None;
        for (k, name) in ["Color A", "Color B", "Color C", "Color D", "Color E", "Color F", "Color G", "Color H"].into_iter().enumerate() {
            let resp = ui.add(Button::new(format!("        {name}")));
            let swatch = Rect::from_min_size(resp.rect.left_center() + vec2(8.0, -6.0), vec2(16.0, 12.0));
            ui.painter().rect_filled(swatch, 0.0, t.track_colors[k]);
            if cur == Some(TrackColor::Palette(k as u8)) {
                ui.painter().rect_stroke(swatch.expand(2.0), 0.0, Stroke::new(1.0_f32, t.text), StrokeKind::Outside);
            }
            if resp.clicked() {
                pick = Some(TrackColor::Palette(k as u8));
                ui.close_menu();
            }
        }
        sep(ui);
        sub(ui, "&Custom", true, |ui| {
            if !ui.input(|i| i.pointer.any_down()) {
                st.fade_edit = false;
            }
            let mut c = t.track_color_of(cur, num);
            if color_picker::color_picker_color32(ui, &mut c, color_picker::Alpha::Opaque) {
                let [r, g, b, _] = c.to_srgba_unmultiplied();
                let before = project.clone();
                if edit::set_track_color(project, &ids, Some(TrackColor::Custom([r, g, b]))) && !st.fade_edit {
                    history.push(before);
                    st.fade_edit = true;
                }
            }
        });
        if let Some(c) = pick {
            let before = project.clone();
            if edit::set_track_color(project, &ids, Some(c)) {
                history.push(before);
            }
        }
    });
}

/// R58: the time display menu's Text Color and Background Color: Default, or a colour picked in Custom (a preference,
/// sent to the app; no undo step).
fn time_display_colors(ui: &mut Ui) {
    let st = menus::state(ui.ctx());
    for (text, label) in [(true, "Te&xt Color"), (false, "&Background Color")] {
        sub(ui, label, true, |ui| {
            let cur = st.time_colors[!text as usize];
            if entry(ui, "&Default", "", true, Mark::Radio(cur.is_none())) {
                menus::send(ui.ctx(), TimeDisplayColor(text, None));
            }
            sub(ui, "&Custom", true, |ui| {
                let t = theme::get();
                let mut c = cur.map_or(if text { t.lcd.digits } else { t.lcd.deep }, |[r, g, b]| Color32::from_rgb(r, g, b));
                if color_picker::color_picker_color32(ui, &mut c, color_picker::Alpha::Opaque) {
                    let [r, g, b, _] = c.to_srgba_unmultiplied();
                    menus::send(ui.ctx(), TimeDisplayColor(text, Some([r, g, b])));
                }
            });
        });
    }
}

fn track_header(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &[String], st: &mut TlState, v: bool, i: usize) {
    if i >= project.timeline.tracks(v).len() {
        return;
    }
    let rename = |ui: &mut Ui, project: &Project, st: &mut TlState| {
        if entry(ui, "&Rename", "F2", true, Mark::None) {
            st.rename = Some((Rename::Track(v, i), project.timeline.tracks(v)[i].name.clone()));
        }
    };
    if v {
        rename(ui, project, st);
        sep(ui);
        cmd(ui, "Insert &Video Track", InsertVideoTrack);
        track_rows(ui, project, history, sel, st, v, i);
        if i >= project.timeline.tracks(v).len() {
            return;
        }
        sep(ui);
        sub(ui, "Insert/Remove &Envelope", true, |ui| env_toggles(ui, project, history, v, i));
        sep(ui);
        sub(ui, "&Switches", true, |ui| switches(ui, project, history, v, i));
        sub(ui, "Fade &Colors", true, |ui| fade_colors(ui, project, history, st, i));
        // R58: the events on an A and a B row (VEGAS's A/B roll view); one undo step.
        if entry(ui, "E&xpand Track Layers", "", true, Mark::Check(project.timeline.video_tracks[i].expanded)) {
            let (before, id) = (project.clone(), project.timeline.video_tracks[i].id.clone());
            if edit::toggle_expanded(project, &id) {
                history.push(before);
            }
        }
        sep(ui);
        cmd(ui, "Set De&fault Track Properties...", DefaultTrackFx);
        sep(ui);
        track_group_and_color(ui, project, history, sel, st, v, i);
        cmd(ui, "Select All After Cursor", SelectAfterCursor);
    } else {
        if entry(ui, "Hide", "", true, Mark::None) {
            // The clicked track, or every selected track when it is one of them; a view change (no undo step).
            let id = project.timeline.audio_tracks[i].id.clone();
            let ids = if sel.contains(&id) { sel.to_vec() } else { vec![id] };
            for t in project.timeline.video_tracks.iter_mut().chain(project.timeline.audio_tracks.iter_mut()).filter(|t| ids.contains(&t.id)) {
                t.hidden = true;
            }
            project.mark_modified();
        }
        sep(ui);
        rename(ui, project, st);
        sep(ui);
        cmd(ui, "&Insert Audio Track", InsertAudioTrack);
        track_rows(ui, project, history, sel, st, v, i);
        if i >= project.timeline.tracks(v).len() {
            return;
        }
        sep(ui);
        menus::show(ui, AUDIO_HEADER_MID);
        routing(ui, project, history, sel, i);
        sep(ui);
        sub(ui, "Insert/Remove &Envelope", true, |ui| env_toggles(ui, project, history, v, i));
        if entry(ui, "F&X Automation Envelopes...", "", true, Mark::None) {
            crate::ui::automation::open_chooser(ui.ctx(), &project.timeline.audio_tracks[i].id);
        }
        sep(ui);
        sub(ui, "&Switches", true, |ui| switches(ui, project, history, v, i));
        menus::show(ui, AUDIO_HEADER_END);
        track_group_and_color(ui, project, history, sel, st, v, i);
        menus::show(ui, AUDIO_HEADER_METERS);
    }
}

fn lane(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &[String], st: &mut TlState, v: bool, i: usize) {
    if i >= project.timeline.tracks(v).len() {
        return;
    }
    cmd(ui, "&Paste", Paste);
    sep(ui);
    menus::show(ui, &[C("&Delete", Delete), C("Tri&m", Trim), C("Trim &Start", TrimStart), C("Trim &End", TrimEnd), C("Spl&it", Split)]);
    sep(ui);
    if v {
        cmd(ui, "Insert &Video Track", InsertVideoTrack);
    } else {
        cmd(ui, "Insert &Audio Track", InsertAudioTrack);
    }
    track_rows(ui, project, history, sel, st, v, i);
    sep(ui);
    sub(ui, "Insert/Remove Envelope", true, |ui| env_toggles(ui, project, history, v, i));
    if v {
        sep(ui);
        sub(ui, "Fade Colors", true, |ui| fade_colors(ui, project, history, st, i));
        menus::show(ui, &[C("Insert Slideshow", InsertSlideshow)]);
    } else {
        if entry(ui, "FX Automation Envelopes", "", true, Mark::None) {
            crate::ui::automation::open_chooser(ui.ctx(), &project.timeline.audio_tracks[i].id);
        }
        sep(ui);
        cmd(ui, "Use Vertical Meters", VerticalMeters);
        cmd(ui, "Show Output Meters", OutputMeters);
    }
}

/// Fade Colors ▸ Top / Bottom: the colours the track's Fade to Color envelope fades to, picked in place. One undo step
/// per pick (a drag in the picker is one).
fn fade_colors(ui: &mut Ui, project: &mut Project, history: &mut History, st: &mut TlState, i: usize) {
    let Some(tr) = project.timeline.video_tracks.get(i) else { return };
    let (locked, cur) = (tr.locked, tr.fade_colors);
    if !ui.input(|i| i.pointer.any_down()) {
        st.fade_edit = false;
    }
    for (k, label) in ["&Top", "&Bottom"].into_iter().enumerate() {
        sub(ui, label, !locked, |ui| {
            let [r, g, b] = cur[k];
            let mut c = Color32::from_rgb(r, g, b);
            let changed = ui.add_enabled_ui(!locked, |ui| color_picker::color_picker_color32(ui, &mut c, color_picker::Alpha::Opaque)).inner;
            if changed && c.to_srgba_unmultiplied()[..3] != cur[k] {
                if !st.fade_edit {
                    history.push(project.clone());
                    st.fade_edit = true;
                }
                let [r, g, b, _] = c.to_srgba_unmultiplied();
                project.timeline.video_tracks[i].fade_colors[k] = [r, g, b];
                project.mark_modified();
            }
        });
    }
}

fn marker_bar(ui: &mut Ui, project: &mut Project, history: &mut History) {
    menus::show(ui, MARKER_BAR_TOP);
    sub(ui, "&Markers/Regions", true, |ui| {
        cmd(ui, "Insert Marker", InsertMarker);
        cmd(ui, "Insert Region", InsertRegion);
        sep(ui);
        let tl = &project.timeline;
        let any = !tl.markers.is_empty() || !tl.regions.is_empty();
        if entry(ui, "Delete All", "", any, Mark::None) {
            history.push(project.clone());
            project.timeline.markers.clear();
            project.timeline.regions.clear();
            project.mark_modified();
        }
        let sel = project.timeline.loop_region.filter(|(a, b)| b > a);
        if entry(ui, "Delete All in Selection", "", any && sel.is_some(), Mark::None) {
            if let Some((a, b)) = sel {
                history.push(project.clone());
                let tl = &mut project.timeline;
                tl.markers.retain(|m| m.position < a || m.position > b);
                tl.regions.retain(|r| r.end < a || r.start > b);
                project.mark_modified();
            }
        }
    });
    menus::show(ui, MARKER_BAR_BOTTOM);
}

const AUDIO_HEADER_MID: &[M] = &[
    // The Edit commands, as in VEGAS: on the selected events (Delete on the selected tracks from the track list).
    C("Cu&t", Cut),
    C("&Copy", Copy),
    C("&Paste", Paste),
    C("&Delete", Delete),
    S,
    C("&Arm for Record", Arm),
];

/// R8a: Output ▸ (Master and the busses) and Pan Type ▸ for audio track `i`, or every selected track when it is one of
/// them. One undo step each.
fn routing(ui: &mut Ui, project: &mut Project, history: &mut History, sel: &[String], i: usize) {
    let tr = &project.timeline.audio_tracks[i];
    let ids = if sel.contains(&tr.id) { sel.to_vec() } else { vec![tr.id.clone()] };
    let (cur, pt, mon, lay) = (tr.out.clone(), tr.pan_type, tr.monitor, tr.layout);
    // R9: Input ▸ Input Monitoring Off / On / Auto (the record input is the one in Preferences › Audio Device).
    let mut monitor = None;
    sub(ui, "I&nput", true, |ui| {
        for m in Monitor::ALL {
            if entry(ui, m.name(), "", true, Mark::Radio(mon == m)) {
                monitor = Some(m);
            }
        }
    });
    if let Some(m) = monitor {
        let before = project.clone();
        if edit::set_monitor(project, &ids, m) {
            history.push(before);
        }
    }
    let outs: Vec<(String, Out)> = std::iter::once(("Master".to_string(), Out::Master))
        .chain(project.timeline.audio.buses.iter().map(|b| (b.name.replace('&', "&&"), Out::Bus(b.id.clone()))))
        .collect();
    let mut to = None;
    sub(ui, "&Output", true, |ui| {
        for (name, out) in outs {
            if entry(ui, &name, "", true, Mark::Radio(cur == out)) {
                to = Some(out);
            }
        }
    });
    crate::ui::automation::menu(ui, project, history, &ids);
    let mut ptype = None;
    sub(ui, "&Pan Type", true, |ui| {
        for t in PanType::ALL {
            if entry(ui, t.name(), "", true, Mark::Radio(pt == t)) {
                ptype = Some(t);
            }
        }
    });
    // R10b: the Surround Panner (it places a stereo track in a 5.1 / 7.1 project; a 5.1 / 7.1 track goes channel for
    // channel).
    if entry(ui, "Surround Pa&nner...", "", true, Mark::None) {
        crate::ui::open_tool(ui.ctx(), crate::ui::ToolWin::Surround(project.timeline.audio_tracks[i].id.clone()));
    }
    // R10a: Channel Layout ▸ (Stereo, as VEGAS's tracks; a 5.1 / 7.1 track decodes its media to that layout).
    let mut layout = None;
    sub(ui, "Channel &Layout", true, |ui| {
        for l in AudioLayout::ALL {
            if entry(ui, l.name(), "", true, Mark::Radio(lay == l)) {
                layout = Some(l);
            }
        }
    });
    if to.is_none() && ptype.is_none() && layout.is_none() {
        return;
    }
    let before = project.clone();
    if to.is_some_and(|o| edit::set_track_out(project, &ids, &o))
        || ptype.is_some_and(|t| edit::set_pan_type(project, &ids, t))
        || layout.is_some_and(|l| edit::set_track_layout(project, &ids, l))
    {
        history.push(before);
    }
}

const AUDIO_HEADER_END: &[M] = &[S, C("Set De&fault Track Properties...", DefaultTrackFx), S];

const AUDIO_HEADER_METERS: &[M] = &[
    S,
    C("Use &Vertical Meters", VerticalMeters),
    C("Show Output &Meters", OutputMeters),
    S,
    Sub("Channel Width", &[C("Narrow", MeterWidth(0)), C("Default", MeterWidth(1)), C("Wide", MeterWidth(2))]),
];

const EVENT_SHARED: &[M] = &[
    S,
    C("Cu&t", Cut),
    C("&Copy", Copy),
    C("Paste E&vent Attributes", PasteAttributes),
    C("Selectively Paste Event Attributes...", PasteAttributesSelect),
    S,
    C("&Delete", Delete),
    C("Tri&m", Trim),
    C("Trim &Start", TrimStart),
    C("Trim &End", TrimEnd),
    C("Spl&it", Split),
    S,
];

const EVENT_SWITCHES: &[M] = &[C("&Mute", EventMute), C("&Lock", EventLock), C("L&oop", EventLoop), S];

const EVENT_TAIL: &[M] = &[
    Sub("T&ake", menus::TAKE),
    Sub("&Group", menus::GROUP),
    Sub("&Stream", menus::STREAM),
    Sub("&Synchronize", &[C("By &Moving", SyncByMoving), C("By &Slipping", SyncBySlipping)]),
    C("Create Sync &Link with Selected Events", SyncLinkCreate),
    C("Remove Sync Link from Selected Events", SyncLinkRemove),
    S,
    C("&Properties...", EventProperties),
    S,
    C("Motion Tracking", MotionTracking),
    C("Add Missing Stream for Selected Event", AddMissingStream),
    C("Open Nested Timeline", NestedOpen),
    C("Beat Detection", BeatDetection),
];

const VIDEO_EVENT: &[M] = &[
    C("Open in Tri&mmer", EventOpenInTrimmer),
    C("Open Parent Media in Tri&mmer", OpenParentInTrimmer),
    C("Select &in Project Media List", EventSelectInMedia),
    C("Edit Source Pro&ject", NestedOpen),
    S,
    C("Media &FX...", MediaFx),
    S,
    C("Video Event Pan/C&rop...", EventPanCrop),
    C("Video &Event FX...", VideoEventFx),
    C("Red E&ye Reduction...", RedEyeReduction),
    Inline(EVENT_SHARED),
    C("Create Su&bclip...", CreateSubclip),
    C("Detect Scenes and Split...", DetectScenesSplit),
    C("Rever&se", EventReverse),
    S,
    C("Select Events to E&nd", SelectEventsToEnd),
    Sub(
        "Insert/Remove &Envelope",
        &[C("Velocity", EventVelocity), C("Freeze Frame at Cursor", FreezeFrame), C("Transition Progress", TransitionProgress)],
    ),
    S,
    Sub("Switc&hes", &[Inline(EVENT_SWITCHES), Inline(menus::VIDEO_SWITCHES)]),
    Inline(EVENT_TAIL),
];

const AUDIO_EVENT: &[M] = &[
    C("Open in Tri&mmer", EventOpenInTrimmer),
    C("Open Parent Media in Tri&mmer", OpenParentInTrimmer),
    C("Open in Audio Editor", OpenInAudioEditor),
    C("Open Copy in Audio Editor", OpenCopyInAudioEditor),
    C("Edit Source Pro&ject", NestedOpen),
    C("Select &in Project Media List", EventSelectInMedia),
    S,
    C("Audio Event &FX...", AudioEventFx),
    C("Apply Non-Real-Time Event FX...", ApplyNrtFx),
    Inline(EVENT_SHARED),
    C("Create Su&bclip...", CreateSubclip),
    C("&Reverse", EventReverse),
    S,
    C("Select Events to E&nd", SelectEventsToEnd),
    Sub(
        "Insert/Remove &Envelope",
        &[C("&Volume", EventEnvelope(EnvKind::Volume)), C("&Pan", EventEnvelope(EnvKind::Pan)), C("&Mute", EventEnvelope(EnvKind::Mute))],
    ),
    Sub("Channe&ls", menus::CHANNELS),
    S,
    Sub("Switc&hes", &[Inline(EVENT_SWITCHES), Inline(menus::AUDIO_SWITCHES)]),
    Inline(EVENT_TAIL),
];

const MARKER_BAR_TOP: &[M] = &[
    C("&Loop Playback", Loop),
    S,
    C("Set Selection to &View", SelectionToView),
    C("Set Selection to &Project", SelectionToProject),
    C("Set Selection to &All", SelectionToProject),
    C("&Select Loop Region", SelectLoopRegion),
    S,
];

const MARKER_BAR_BOTTOM: &[M] = &[
    S,
    C("&Quantize to Frames", Quantize),
    S,
    C("&Enable Snapping", Snapping),
    C("&Snap to Grid", SnapGrid),
    C("S&nap to Markers", SnapMarkers),
    C("Snap to All Even&ts", SnapAllEvents),
    S,
    Sub("Gr&id Spacing", menus::GRID_SPACING),
    S,
    C("Selectively Pre&render Video...", Prerender),
    C("&Clean Up Prerendered Video...", CleanPrerender),
];

const LOOP_BAR: &[M] = &[
    C("Insert &Region", InsertRegion),
    S,
    C("&Loop Playback", Loop),
    S,
    C("&Zoom Selection", ZoomSelection),
    C("Set Selection to &View", SelectionToView),
    C("Set Selection to &Project", SelectionToProject),
    C("&Select Loop Region", SelectLoopRegion),
    S,
    C("Render to New &Track...", RenderToNewTrack),
    C("Selectively Prerender V&ideo...", Prerender),
];

// R59: what the time display shows: the cursor, or (Preferences › Sync's ports) the MIDI timecode coming in, the timecode
// going out, the clock going out.
const TIME_DISPLAY: &[M] = &[
    C("Time at &Cursor", TimeDisplayShows(TimeShown::Cursor)),
    C("MIDI Timecode &In", TimeDisplayShows(TimeShown::MidiIn)),
    C("MIDI Timecode &Out", TimeDisplayShows(TimeShown::MidiOut)),
    C("MIDI Cl&ock Out", TimeDisplayShows(TimeShown::ClockOut)),
    S,
    Sub("Time Format", menus::RULER_FORMATS),
    S,
    // Text Color and Background Color follow (`time_display_colors`).
];

/// The tables of the timeline's right-click menus, for the Unfinished Features list.
pub(crate) const MENUS: &[(&str, &[M])] = &[
    ("Track header", AUDIO_HEADER_MID),
    ("Track header", AUDIO_HEADER_METERS),
    ("Video event", VIDEO_EVENT),
    ("Audio event", AUDIO_EVENT),
    ("Marker bar", MARKER_BAR_TOP),
    ("Marker bar", MARKER_BAR_BOTTOM),
    ("Time selection", LOOP_BAR),
    ("Time display", TIME_DISPLAY),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A right-click on a fade handle or an envelope gets their menus; with envelopes hidden, the lane's.
    #[test]
    fn right_click_targets_fades_and_envelopes() {
        let mut p = Project::new("t");
        let mut c = Clip::new("v", 2.0, 4.0); // x 20..60, fade-in handle at 30
        c.fade_in = 1.0;
        let id = c.id.clone();
        p.timeline.video_tracks[0].clips.push(c);
        edit::toggle_envelope(&mut p.timeline.audio_tracks[0], EnvKind::Pan); // centre: y 74 on the row 50..100
        let a1 = p.timeline.audio_tracks[0].id.clone();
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
        let sel = Selection::default();
        let on = Some(0);
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(30.0, 3.0), on), Some(Target::Fade(id.clone(), true)));
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(59.0, 3.0), on), Some(Target::Fade(id.clone(), false)));
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(2.0, 74.0), on), Some(Target::EnvPoint(a1.clone(), EnvKind::Pan, 0)));
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(500.0, 75.0), on), Some(Target::EnvLine(a1.clone(), EnvKind::Pan, 50.0, 0)));
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(500.0, 75.0), None), Some(Target::Lane(false, 0)));
        // View › Audio Envelopes › Track Pan off: the line is not there to click.
        let no_pan = Some(crate::settings::EnvView::AudioPan.bit());
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(500.0, 75.0), no_pan), Some(Target::Lane(false, 0)));
        // A Composite Level envelope at 100% runs along the top (y 2): the fade handles still win over its line.
        edit::toggle_envelope(&mut p.timeline.video_tracks[0], EnvKind::CompositeLevel);
        let v1 = p.timeline.video_tracks[0].id.clone();
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(30.0, 3.0), on), Some(Target::Fade(id.clone(), true)));
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(500.0, 3.0), on), Some(Target::EnvLine(v1, EnvKind::CompositeLevel, 50.0, 0)));
        // R4a: an event's Velocity envelope (100% sits mid-lane, y 24) is hit on the event, by the event's id.
        p.timeline.video_tracks[0].envelopes.clear();
        edit::toggle_velocity(&mut p, std::slice::from_ref(&id));
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(40.0, 24.0), on), Some(Target::EnvLine(id.clone(), EnvKind::Velocity, 4.0, 0)));
        assert_eq!(target(&g, &rows, &[], &p, &sel, pos2(20.5, 24.0), on), Some(Target::EnvPoint(id, EnvKind::Velocity, 0)));
    }
}
