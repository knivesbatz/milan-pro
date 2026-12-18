//! R16a: the Edit Details window (View › Window › Edit Details): the project as tables, chosen with Show (VEGAS's
//! views: Audio CD Track List, Commands, Events, Markers, Regions, Selected Events). A heading click sorts by that
//! column (again: the other way), a double-click edits a cell, a click toggles a check cell. Edits go through the same
//! edit functions as the timeline (`apply`), so locks, grouping, Auto Ripple and auto crossfades behave the same, and
//! each is one undo step. 2026-12-01 sweep: a heading dragged sideways moves its column, the headings' right-click menu
//! shows and hides columns, and the toolbar's Preset box saves and recalls a view's columns (`ColumnPrefs`, kept in
//! the preferences: a view, not an edit, so no undo step).
use eframe::egui::*;
use crate::edit::{self, RippleOp};
use crate::history::History;
use crate::project::{Clip, Project, exact_fps, format_timecode};
use super::{EditOpts, Selection, theme, widgets};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Show {
    AudioCd,
    Commands,
    Events,
    Markers,
    Regions,
    SelectedEvents,
}

impl Show {
    const ALL: [Show; 6] = [Show::AudioCd, Show::Commands, Show::Events, Show::Markers, Show::Regions, Show::SelectedEvents];

    fn name(self) -> &'static str {
        ["Audio CD Track List", "Commands", "Events", "Markers", "Regions", "Selected Events"][self as usize]
    }

    fn cols(self) -> &'static [Col] {
        use Col::*;
        match self {
            Show::AudioCd => &[CdTrack, Start, End, Length, Name, Isrc, Prot, Emph],
            Show::Commands => &[Position, Command, Parameter, Comment],
            // R16a: Snap Offset after File Path (assumption: VEGAS's column order there was not checked).
            Show::Events | Show::SelectedEvents => {
                &[Track, Start, End, Length, Takes, TakeName, TakeStart, FilePath, SnapOffset, TcIn, TcOut, Tape, Select, Mute, Loop, Lock, Normalize]
            }
            Show::Markers => &[Position, Name],
            Show::Regions => &[Start, End, Length, Name],
        }
    }
}

/// A column of some view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Col {
    Track,
    Start,
    End,
    Length,
    Takes,
    TakeName,
    TakeStart,
    FilePath,
    /// R16a: the event's snap offset (`Clip::snap_offset`), a length into it.
    SnapOffset,
    /// The source timecode where the event's active take starts and ends playing (`source_tc`); the reel or tape.
    TcIn,
    TcOut,
    Tape,
    Select,
    Mute,
    Loop,
    Lock,
    Normalize,
    Position,
    Name,
    Command,
    Parameter,
    Comment,
    CdTrack,
    Isrc,
    Prot,
    Emph,
}

impl Col {
    fn title(self) -> &'static str {
        use Col::*;
        match self {
            Track | CdTrack => "Track",
            Start => "Start",
            End => "End",
            Length => "Length",
            Takes => "Number of Takes",
            TakeName => "Active Take Name",
            TakeStart => "Take Start",
            FilePath => "File Path",
            SnapOffset => "Snap Offset",
            TcIn => "Timecode In",
            TcOut => "Timecode Out",
            Tape => "Tape Name",
            Select => "Select",
            Mute => "Mute",
            Loop => "Loop",
            Lock => "Lock",
            Normalize => "Normalize",
            Position => "Position",
            Name => "Name",
            Command => "Command",
            Parameter => "Parameter",
            Comment => "Comment",
            Isrc => "ISRC",
            Prot => "Prot.",
            Emph => "Emph.",
        }
    }

    fn width(self) -> f32 {
        use Col::*;
        match self {
            Track | CdTrack | Prot | Emph => 50.0,
            Select | Mute | Loop | Lock => 52.0,
            Normalize => 72.0,
            Takes => 112.0,
            TakeName | Name | Parameter | Comment | Tape => 170.0,
            FilePath => 280.0,
            Isrc | Command => 110.0,
            _ => 100.0,
        }
    }
}

/// What a row shows: an event (by id), a marker, a region, a command marker or a CD track region (by index).
#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    Event(String),
    Marker(usize),
    Region(usize),
    Command(usize),
    CdTrack(usize),
}

/// How a cell is edited.
#[derive(Clone, Copy, PartialEq)]
enum Edit {
    No,
    Text,
    Check(bool),
}

/// A cell's sort value.
#[derive(Clone, PartialEq)]
enum Sort {
    N(f64),
    T(String),
}

impl Sort {
    fn cmp(&self, o: &Sort) -> std::cmp::Ordering {
        match (self, o) {
            (Sort::N(a), Sort::N(b)) => a.total_cmp(b),
            (Sort::T(a), Sort::T(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Sort::N(_), Sort::T(_)) => std::cmp::Ordering::Less,
            (Sort::T(_), Sort::N(_)) => std::cmp::Ordering::Greater,
        }
    }
}

struct Row {
    key: Item,
    cells: Vec<(String, Sort, Edit)>,
}

/// A cell edit: typed text, or a check cell clicked.
pub enum Input {
    Text(String),
    Toggle,
}

/// The columns of the views as the user arranged them, and the saved column presets (Preferences: `Prefs::edit_details`).
/// Columns are named as `Col` writes them ("TakeName"); names a later version drops are ignored, columns it adds show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnPrefs {
    /// By view name: its columns in the order shown, and those hidden.
    pub views: BTreeMap<String, ViewColumns>,
    /// The toolbar's Preset box: named column arrangements of a view.
    pub presets: Vec<ColumnPreset>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewColumns {
    pub order: Vec<String>,
    pub hidden: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnPreset {
    pub name: String,
    pub view: String,
    pub columns: ViewColumns,
}

fn col_name(c: Col) -> String {
    format!("{c:?}")
}

/// The columns `show` displays with `prefs`, in order, as indexes into `show.cols()`: the saved order (columns it does
/// not name after it, in VEGAS's order), less the hidden ones. Never empty.
pub fn shown_cols(show: Show, prefs: &ColumnPrefs) -> Vec<usize> {
    let all = show.cols();
    let idx = |n: &String| all.iter().position(|c| col_name(*c) == *n);
    let Some(v) = prefs.views.get(show.name()) else { return (0..all.len()).collect() };
    let mut out: Vec<usize> = v.order.iter().filter_map(idx).collect();
    out.dedup();
    let rest: Vec<usize> = (0..all.len()).filter(|k| !out.contains(k)).collect();
    out.extend(rest);
    let hidden: Vec<usize> = v.hidden.iter().filter_map(idx).collect();
    let shown: Vec<usize> = out.iter().copied().filter(|k| !hidden.contains(k)).collect();
    if shown.is_empty() { out } else { shown }
}

/// Keep `cols` (indexes into `show.cols()`, in order; the rest hidden) as `show`'s columns.
fn set_cols(show: Show, prefs: &mut ColumnPrefs, cols: &[usize]) {
    let all = show.cols();
    let mut order: Vec<String> = cols.iter().map(|k| col_name(all[*k])).collect();
    let hidden: Vec<String> = (0..all.len()).filter(|k| !cols.contains(k)).map(|k| col_name(all[k])).collect();
    order.extend(hidden.iter().cloned());
    prefs.views.insert(show.name().to_string(), ViewColumns { order, hidden });
}

/// Move shown column `from` to before shown column `to` (`cols.len()`: last). False when nothing moves.
pub fn move_col(show: Show, prefs: &mut ColumnPrefs, from: usize, to: usize) -> bool {
    let mut cols = shown_cols(show, prefs);
    if from >= cols.len() || to == from || to == from + 1 {
        return false;
    }
    let c = cols.remove(from);
    cols.insert(if to > from { to - 1 } else { to }.min(cols.len()), c);
    set_cols(show, prefs, &cols);
    true
}

/// Show or hide column `k` of `show.cols()` (the last shown one stays).
pub fn toggle_col(show: Show, prefs: &mut ColumnPrefs, k: usize) -> bool {
    let mut cols = shown_cols(show, prefs);
    match cols.iter().position(|c| *c == k) {
        Some(_) if cols.len() == 1 => return false,
        Some(i) => {
            cols.remove(i);
        }
        None => {
            // Back where VEGAS's order has it among the shown columns.
            let at = cols.iter().position(|c| *c > k).unwrap_or(cols.len());
            cols.insert(at, k);
        }
    }
    set_cols(show, prefs, &cols);
    true
}

/// Save `show`'s columns as preset `name` (replacing one of that name for that view).
pub fn save_preset(show: Show, prefs: &mut ColumnPrefs, name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let cols = shown_cols(show, prefs);
    set_cols(show, prefs, &cols);
    let columns = prefs.views[show.name()].clone();
    prefs.presets.retain(|p| !(p.view == show.name() && p.name == name));
    prefs.presets.push(ColumnPreset { name: name.to_string(), view: show.name().to_string(), columns });
    true
}

/// Recall preset `name` of `show`. False when there is none.
pub fn load_preset(show: Show, prefs: &mut ColumnPrefs, name: &str) -> bool {
    let Some(p) = prefs.presets.iter().find(|p| p.view == show.name() && p.name == name) else { return false };
    let columns = p.columns.clone();
    prefs.views.insert(show.name().to_string(), columns);
    true
}

/// The window's state (the column arrangement lives in the preferences).
pub struct EditDetails {
    show: Show,
    /// The column sorted by, descending when true.
    sort: Option<(Col, bool)>,
    /// The cell being typed in, its text, and whether it has had the focus yet.
    editing: Option<(Item, Col, String, bool)>,
    /// The row clicked last (highlighted).
    row: Option<Item>,
    /// The heading being dragged (shown column index) and where it was pressed.
    col_drag: Option<(usize, f32)>,
    /// The Preset box's name field.
    preset: String,
    /// The column preferences changed: the app saves them.
    pub prefs_changed: bool,
}

impl Default for EditDetails {
    fn default() -> Self {
        Self { show: Show::Events, sort: None, editing: None, row: None, col_drag: None, preset: String::new(), prefs_changed: false }
    }
}

const ROW_H: f32 = 20.0;

impl EditDetails {
    /// R18a (screenshot harness): open on the Audio CD Track List (`cd`) or the Commands view.
    pub fn show_markers(&mut self, cd: bool) {
        *self = Self { show: if cd { Show::AudioCd } else { Show::Commands }, ..Self::default() };
    }
}

/// The toolbar: Show ▾, and the Preset box (a saved column arrangement of this view: pick one to recall it, type a
/// name and Save, or Delete the one named).
pub fn edit_details_toolbar(ui: &mut Ui, v: &mut EditDetails, prefs: &mut ColumnPrefs) {
    ui.add_space(6.0);
    ui.label("Show:");
    let before = v.show;
    widgets::combo(ui, "ed_show", 170.0, v.show.name(), |ui| {
        for s in Show::ALL {
            ui.selectable_value(&mut v.show, s, s.name());
        }
    });
    if v.show != before {
        (v.sort, v.editing, v.row, v.col_drag) = (None, None, None, None);
        v.preset.clear();
    }
    ui.add_space(12.0);
    ui.label("Preset:");
    let names: Vec<String> = prefs.presets.iter().filter(|p| p.view == v.show.name()).map(|p| p.name.clone()).collect();
    let mut pick = None;
    widgets::combo(ui, "ed_preset", 90.0, "Presets", |ui| {
        if names.is_empty() {
            ui.label("No presets saved for this view");
        }
        for n in &names {
            if ui.selectable_label(v.preset == *n, n.as_str()).clicked() {
                pick = Some(n.clone());
            }
        }
    });
    widgets::edit(ui, TextEdit::singleline(&mut v.preset).desired_width(120.0).hint_text("Preset name"));
    if let Some(n) = pick {
        v.prefs_changed |= load_preset(v.show, prefs, &n);
        v.preset = n;
    }
    if widgets::push_button_enabled(ui, !v.preset.trim().is_empty(), "Save").on_hover_text("Save this view's columns as the preset named").clicked() {
        v.prefs_changed |= save_preset(v.show, prefs, &v.preset);
    }
    let named = names.iter().any(|n| *n == v.preset.trim());
    if widgets::push_button_enabled(ui, named, "Delete").on_hover_text("Delete the preset named").clicked() {
        let (view, name) = (v.show.name(), v.preset.trim().to_string());
        prefs.presets.retain(|p| !(p.view == view && p.name == name));
        v.preset.clear();
        v.prefs_changed = true;
    }
}

/// The table. Some(ripple) after an edit (one undo step): what Post-Edit Ripple may still apply (empty when Auto
/// Ripple already did, or for an edit that does not ripple).
#[allow(clippy::too_many_arguments)]
pub fn edit_details(
    ui: &mut Ui,
    v: &mut EditDetails,
    prefs: &mut ColumnPrefs,
    project: &mut Project,
    history: &mut History,
    sel: &mut Selection,
    opts: &EditOpts,
) -> Option<Vec<RippleOp>> {
    let t = theme::get();
    let all = v.show.cols();
    let shown = shown_cols(v.show, prefs);
    let cols: Vec<Col> = shown.iter().map(|k| all[*k]).collect();
    let mut rows = rows(project, &sel.clips, v.show);
    // The cells in the order shown.
    for r in &mut rows {
        let mut cells: Vec<_> = std::mem::take(&mut r.cells).into_iter().map(Some).collect();
        r.cells = shown.iter().filter_map(|k| cells.get_mut(*k).and_then(Option::take)).collect();
    }
    if let Some(k) = v.sort.and_then(|(c, _)| cols.iter().position(|x| *x == c)) {
        let desc = v.sort.is_some_and(|s| s.1);
        rows.sort_by(|a, b| if desc { b.cells[k].1.cmp(&a.cells[k].1) } else { a.cells[k].1.cmp(&b.cells[k].1) });
    }
    let mut pending: Option<(Item, Col, Input)> = None;
    ScrollArea::both().id_salt("edit_details").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let titles: Vec<String> = cols
            .iter()
            .map(|c| match v.sort {
                Some((s, desc)) if s == *c => format!("{} {}", c.title(), if desc { '▼' } else { '▲' }),
                _ => c.title().to_string(),
            })
            .collect();
        let head: Vec<(&str, f32)> = titles.iter().zip(&cols).map(|(s, c)| (s.as_str(), c.width())).collect();
        let origin = ui.cursor().min;
        widgets::header_row(ui, &head);
        // The headings: a click sorts, a sideways drag moves the column, a right-click shows or hides columns.
        let width: f32 = head.iter().map(|h| h.1).sum();
        let bar = Rect::from_min_size(origin, vec2(width, 20.0));
        let resp = ui.interact(bar, ui.id().with("ed_headings"), Sense::click_and_drag());
        let col_at = |x: f32| {
            let mut end = bar.min.x;
            head.iter().position(|h| {
                end += h.1;
                x < end
            })
        };
        // The gap nearest `x`: before column k (k = the count: after the last).
        let gap_at = |x: f32| {
            let mut end = bar.min.x;
            let mut best = (0, f32::INFINITY);
            for k in 0..=head.len() {
                if (x - end).abs() < best.1 {
                    best = (k, (x - end).abs());
                }
                end += head.get(k).map_or(0.0, |h| h.1);
            }
            best.0
        };
        if resp.clicked() {
            if let Some(k) = resp.interact_pointer_pos().and_then(|p| col_at(p.x)) {
                v.sort = Some((cols[k], v.sort == Some((cols[k], false))));
            }
        }
        if resp.drag_started() {
            v.col_drag = ui.input(|i| i.pointer.press_origin()).and_then(|p| Some((col_at(p.x)?, p.x)));
        }
        if let (Some((from, x0)), Some(p)) = (v.col_drag, ui.input(|i| i.pointer.latest_pos())) {
            let moved = (p.x - x0).abs() > 4.0;
            let gap = gap_at(p.x);
            if moved && gap != from && gap != from + 1 {
                let x = bar.min.x + head[..gap].iter().map(|h| h.1).sum::<f32>();
                ui.painter().rect_filled(Rect::from_min_max(pos2(x - 1.0, bar.min.y), pos2(x + 1.0, bar.max.y)), 0.0, t.accent);
            }
            if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                if moved {
                    v.prefs_changed |= move_col(v.show, prefs, from, gap);
                }
                v.col_drag = None;
            }
        }
        resp.context_menu(|ui| {
            for (k, c) in all.iter().enumerate() {
                let on = shown.contains(&k);
                if super::menus::entry(ui, c.title(), "", !on || shown.len() > 1, super::menus::Mark::Check(on)) {
                    v.prefs_changed |= toggle_col(v.show, prefs, k);
                }
            }
            super::menus::sep(ui);
            if super::menus::entry(ui, "&Reset Columns", "", prefs.views.contains_key(v.show.name()), super::menus::Mark::None) {
                prefs.views.remove(v.show.name());
                v.prefs_changed = true;
            }
        });
        for row in &rows {
            let selected = v.row.as_ref() == Some(&row.key);
            let r = widgets::list_row(ui, ROW_H, selected);
            widgets::grid_lines(ui.painter(), r.rect, &head);
            if r.clicked() {
                v.row = Some(row.key.clone());
            }
            let color = if selected { Color32::WHITE } else { t.text };
            let mut x = r.rect.min.x;
            for (col, (text, _, how)) in cols.iter().zip(&row.cells) {
                let cell = Rect::from_min_size(pos2(x, r.rect.min.y), vec2(col.width(), ROW_H));
                x += col.width();
                match *how {
                    Edit::Check(on) => {
                        let mut b = on;
                        let at = Rect::from_center_size(cell.center(), vec2(18.0, 18.0));
                        let r = ui.put(at, Checkbox::without_text(&mut b));
                        super::widgets::paint_check_over(ui, &r, b, true);
                        if r.clicked() {
                            pending = Some((row.key.clone(), *col, Input::Toggle));
                        }
                        continue;
                    }
                    Edit::Text if r.double_clicked() && r.interact_pointer_pos().is_some_and(|p| cell.contains(p)) => {
                        v.editing = Some((row.key.clone(), *col, text.clone(), false));
                    }
                    _ => {}
                }
                match &mut v.editing {
                    Some((k, c, buf, focused)) if *k == row.key && c == col => {
                        let resp = ui.put(cell.shrink2(vec2(1.0, 0.0)), TextEdit::singleline(buf).font(t.font(t.font.ui)).margin(vec2(4.0, 1.0)));
                        if !*focused {
                            resp.request_focus();
                            *focused = true;
                        } else if resp.lost_focus() {
                            if !ui.input(|i| i.key_pressed(Key::Escape)) && *buf != *text {
                                pending = Some((row.key.clone(), *col, Input::Text(buf.clone())));
                            }
                            v.editing = None;
                        }
                    }
                    _ => {
                        let clip = cell.shrink2(vec2(2.0, 0.0)).intersect(ui.clip_rect());
                        ui.painter().with_clip_rect(clip).text(
                            pos2(cell.min.x + 6.0, cell.center().y),
                            Align2::LEFT_CENTER,
                            text,
                            t.font(t.font.ui),
                            color,
                        );
                    }
                }
            }
        }
    });
    let (key, col, input) = pending?;
    if col == Col::Select {
        if let Item::Event(id) = key {
            match sel.clips.iter().position(|c| *c == id) {
                Some(i) => {
                    sel.clips.remove(i);
                }
                None => sel.clips.push(id),
            }
            sel.env = None;
        }
        return None;
    }
    let before = project.clone();
    let ops = apply(project, &key, col, input, opts)?;
    history.push(before);
    Some(ops)
}

/// The rows of `show` in timeline order: events by track, then by start; markers and regions as kept.
fn rows(p: &Project, sel: &[String], show: Show) -> Vec<Row> {
    let s = &p.settings;
    let tl = &p.timeline;
    let time = |t: f64| (s.ruler_time(t), Sort::N(t), Edit::Text);
    let len = |d: f64| (s.ruler_len(d), Sort::N(d), Edit::Text);
    let text = |x: &str, how: Edit| (x.to_string(), Sort::T(x.to_string()), how);
    let check = |on: bool| (String::new(), Sort::N(on as u8 as f64), Edit::Check(on));
    match show {
        // R18a: track numbers count the track regions from the first (VEGAS's "First track number on disc" is 1).
        Show::AudioCd => tl
            .cd_tracks
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let n = tl.cd_tracks.iter().filter(|o| o.start < c.start).count() + 1;
                let cells = vec![
                    (n.to_string(), Sort::N(n as f64), Edit::No),
                    time(c.start),
                    time(c.end),
                    len(c.end - c.start),
                    text(&c.name, Edit::Text),
                    text(&c.isrc, Edit::Text),
                    check(c.protect),
                    check(c.emphasis),
                ];
                Row { key: Item::CdTrack(i), cells }
            })
            .collect(),
        Show::Commands => tl
            .commands
            .iter()
            .enumerate()
            .map(|(i, c)| Row {
                key: Item::Command(i),
                cells: vec![time(c.position), text(&c.command, Edit::Text), text(&c.parameter, Edit::Text), text(&c.comment, Edit::Text)],
            })
            .collect(),
        Show::Markers => tl
            .markers
            .iter()
            .enumerate()
            .map(|(i, m)| Row { key: Item::Marker(i), cells: vec![time(m.position), text(&m.name, Edit::Text)] })
            .collect(),
        Show::Regions => tl
            .regions
            .iter()
            .enumerate()
            .map(|(i, r)| Row { key: Item::Region(i), cells: vec![time(r.start), time(r.end), len(r.end - r.start), text(&r.name, Edit::Text)] })
            .collect(),
        Show::Events | Show::SelectedEvents => {
            let mut out = Vec::new();
            for (n, (is_video, c)) in tl
                .video_tracks
                .iter()
                .map(|t| (true, t))
                .chain(tl.audio_tracks.iter().map(|t| (false, t)))
                .enumerate()
                .flat_map(|(n, (v, t))| t.clips.iter().map(move |c| (n, (v, c))))
            {
                if show == Show::SelectedEvents && !sel.contains(&c.id) {
                    continue;
                }
                let file =
                    edit::media_of(p, c).map_or(String::new(), |m| if m.generator.is_some() { String::new() } else { m.path.display().to_string() });
                let takes = c.takes.len() + c.media_id.is_some() as usize;
                let (tc_in, tc_out) = source_tc(p, c).unzip();
                let tc = |v: Option<f64>| v.map_or_else(|| text("", Edit::No), |v| (format_timecode(v, s.frame_rate), Sort::N(v), Edit::No));
                let tape = edit::media_of(p, c).and_then(|m| m.reel.clone()).unwrap_or_default();
                let cells = vec![
                    ((n + 1).to_string(), Sort::N((n + 1) as f64), Edit::Text),
                    time(c.position),
                    time(c.position + c.duration),
                    len(c.duration),
                    (takes.to_string(), Sort::N(takes as f64), Edit::No),
                    text(&c.name, Edit::Text),
                    len(c.in_point),
                    text(&file, Edit::No),
                    len(c.snap_offset),
                    tc(tc_in),
                    tc(tc_out),
                    text(&tape, Edit::No),
                    check(sel.contains(&c.id)),
                    check(c.muted),
                    check(c.looping),
                    check(c.locked),
                    if is_video { text("", Edit::No) } else { check(c.normalize) },
                ];
                out.push(Row { key: Item::Event(c.id.clone()), cells });
            }
            out
        }
    }
}

/// VEGAS's Timecode In / Out of event `c`: the source time its active take plays first and last, counted from the
/// media's own start timecode (`MediaItem::timecode`, 00:00:00:00 without one), in seconds. None for an event without
/// timed media (empty, generated, a still).
fn source_tc(p: &Project, c: &Clip) -> Option<(f64, f64)> {
    let m = edit::media_of(p, c).filter(|m| m.generator.is_none() && m.media_type != crate::project::MediaType::Image)?;
    let base = m.timecode.unwrap_or(0.0);
    // shortcut: at the event's plain rate (a Velocity envelope is not integrated) and not wrapped for a looping event.
    let (a, b) = (m.file_time(c.in_point), m.file_time(c.in_point + c.duration * c.rate));
    Some(if c.reverse { (base + b, base + a) } else { (base + a, base + b) })
}

/// Carry out one cell edit as the timeline would. Some(ripple) when something changed (see `edit_details`).
pub fn apply(p: &mut Project, key: &Item, col: Col, input: Input, opts: &EditOpts) -> Option<Vec<RippleOp>> {
    let s = p.settings.clone();
    let text = match &input {
        Input::Text(t) => Some(t.trim()),
        Input::Toggle => None,
    };
    match key {
        Item::Marker(i) => {
            let m = p.timeline.markers.get_mut(*i)?;
            match col {
                Col::Position => {
                    let at = s.parse_ruler_time(text?)?.max(0.0);
                    (m.position != at).then(|| m.position = at)?;
                }
                Col::Name => (m.name != text?).then(|| m.name = text.unwrap_or_default().to_string())?,
                _ => return None,
            }
            p.mark_modified();
            Some(Vec::new())
        }
        Item::Command(i) => {
            let c = p.timeline.commands.get_mut(*i)?;
            let t = text?;
            match col {
                Col::Position => {
                    let at = s.parse_ruler_time(t)?.max(0.0);
                    (c.position != at).then(|| c.position = at)?;
                }
                Col::Command | Col::Parameter | Col::Comment => {
                    let f = match col {
                        Col::Command => &mut c.command,
                        Col::Parameter => &mut c.parameter,
                        _ => &mut c.comment,
                    };
                    (*f != t).then(|| *f = t.to_string())?;
                }
                _ => return None,
            }
            p.mark_modified();
            Some(Vec::new())
        }
        Item::CdTrack(i) => {
            let c = p.timeline.cd_tracks.get_mut(*i)?;
            let (a, b) = match col {
                Col::Prot => (c.protect = !c.protect, (c.start, c.end)).1,
                Col::Emph => (c.emphasis = !c.emphasis, (c.start, c.end)).1,
                Col::Name | Col::Isrc => {
                    let f = if col == Col::Name { &mut c.name } else { &mut c.isrc };
                    (*f != text?).then(|| *f = text.unwrap_or_default().to_string())?;
                    (c.start, c.end)
                }
                Col::Start => {
                    let a = s.parse_ruler_time(text?)?.max(0.0);
                    (a, a + c.end - c.start)
                }
                Col::End => (c.start, s.parse_ruler_time(text?)?),
                Col::Length => (c.start, c.start + s.parse_ruler_len(text?)?),
                _ => return None,
            };
            if matches!(col, Col::Start | Col::End | Col::Length) {
                ((b > a) && (a, b) != (c.start, c.end)).then(|| (c.start, c.end) = (a, b))?;
            }
            p.mark_modified();
            Some(Vec::new())
        }
        Item::Region(i) => {
            let r = p.timeline.regions.get_mut(*i)?;
            let (a, b) = match col {
                // A new start moves the region (its length stays), as Start does to an event.
                Col::Start => {
                    let a = s.parse_ruler_time(text?)?.max(0.0);
                    (a, a + r.end - r.start)
                }
                Col::End => (r.start, s.parse_ruler_time(text?)?),
                Col::Length => (r.start, r.start + s.parse_ruler_len(text?)?),
                Col::Name => {
                    (r.name != text?).then(|| r.name = text.unwrap_or_default().to_string())?;
                    p.mark_modified();
                    return Some(Vec::new());
                }
                _ => return None,
            };
            ((b > a) && (a, b) != (r.start, r.end)).then(|| (r.start, r.end) = (a, b))?;
            p.mark_modified();
            Some(Vec::new())
        }
        Item::Event(id) => {
            let r = p.find_clip(id)?;
            let c = p.clip(id)?.clone();
            // A locked event, or any event on a locked track, keeps everything but its Lock switch (as on the timeline).
            if col != Col::Lock && (c.locked || p.timeline.tracks(r.is_video)[r.track_idx].locked) {
                return None;
            }
            match col {
                Col::Start => move_event(p, id, &c, s.parse_ruler_time(text?)?.max(0.0), opts),
                Col::End => trim_end(p, id, &c, s.parse_ruler_time(text?)?, opts),
                Col::Length => trim_end(p, id, &c, c.position + s.parse_ruler_len(text?)?, opts),
                Col::Track => {
                    // Track numbers count the video tracks, then the audio tracks, from 1; an event stays its kind.
                    let n: usize = text?.parse().ok()?;
                    let nv = p.timeline.video_tracks.len();
                    let to = if r.is_video {
                        n.checked_sub(1).filter(|&i| i < nv)?
                    } else {
                        n.checked_sub(nv + 1).filter(|&i| i < p.timeline.audio_tracks.len())?
                    };
                    let ids = with_group(p, id, opts);
                    let before = p.clone();
                    edit::move_clips(p, &ids, 0.0, to as isize - r.track_idx as isize, opts.lock_envelopes).then_some(())?;
                    Some(finish(p, &before, &ids, Vec::new(), opts))
                }
                _ => {
                    let mut d = c.clone();
                    match col {
                        Col::TakeName => d.name = text?.to_string(),
                        Col::TakeStart => d.in_point = s.parse_ruler_len(text?)?,
                        // R16a: within the event (0 = none).
                        Col::SnapOffset => d.snap_offset = s.parse_ruler_len(text?)?.clamp(0.0, d.duration),
                        Col::Mute => d.muted = !d.muted,
                        Col::Loop => d.looping = !d.looping,
                        Col::Lock => d.locked = !d.locked,
                        Col::Normalize if !r.is_video => d.normalize = !d.normalize,
                        _ => return None,
                    }
                    edit::apply_props(p, id, d).then(Vec::new)
                }
            }
        }
    }
}

/// `id` and, unless Ignore Event Grouping is on, its group mates.
fn with_group(p: &Project, id: &str, opts: &EditOpts) -> Vec<String> {
    if opts.ignore_grouping { vec![id.to_string()] } else { edit::expand_groups(p, &[id.to_string()]) }
}

/// The ids' tracks (ids, deduplicated) in `p`.
fn tracks_of(p: &Project, ids: &[String]) -> Vec<String> {
    let mut t: Vec<String> = p.find_clips(ids).iter().map(|r| p.timeline.tracks(r.is_video)[r.track_idx].id.clone()).collect();
    t.sort();
    t.dedup();
    t
}

/// Start: the event (and its group) moves to `to`, rippling from where they were, as a Move drag.
fn move_event(p: &mut Project, id: &str, o: &Clip, to: f64, opts: &EditOpts) -> Option<Vec<RippleOp>> {
    let ids = with_group(p, id, opts);
    let before = p.clone();
    let from = before
        .find_clips(&ids)
        .iter()
        .map(|r| before.timeline.tracks(r.is_video)[r.track_idx].clips[r.clip_idx].position)
        .fold(f64::INFINITY, f64::min);
    edit::move_clips(p, &ids, to - o.position, 0, opts.lock_envelopes && opts.ripple.is_none()).then_some(())?;
    let moved = p.clip(id).map_or(0.0, |c| c.position - o.position);
    let ops = if moved != 0.0 {
        // R58: the events sync-linked to them moved with them already.
        let exclude = ids.iter().cloned().chain(edit::sync_children(&before, &ids)).collect();
        vec![RippleOp { from, delta: moved, tracks: tracks_of(&before, &ids), exclude, keys_from: None }]
    } else {
        Vec::new()
    };
    Some(finish(p, &before, &ids, ops, opts))
}

/// End or Length: the right edge (and its group mates' that line up with it) moves to `end`, as a trim drag.
fn trim_end(p: &mut Project, id: &str, o: &Clip, end: f64, opts: &EditOpts) -> Option<Vec<RippleOp>> {
    let frame = 1.0 / exact_fps(p.settings.frame_rate.max(1.0));
    let d = end - (o.position + o.duration);
    let mut ids = vec![id.to_string()];
    if !opts.ignore_grouping {
        ids.extend(edit::edge_mates(p, id, false, frame));
    }
    let before = p.clone();
    let done = ids.iter().fold(false, |done, k| edit::trim_edge(p, k, true, d) | done);
    done.then_some(())?;
    let ops = edit::trim_ripple(&before, o, p.clip(id).unwrap_or(o), &ids, &tracks_of(&before, &ids));
    Some(finish(p, &before, &ids, ops, opts))
}

/// Auto Ripple and auto crossfades after a move or trim; the ripple left for Post-Edit Ripple.
fn finish(p: &mut Project, before: &Project, ids: &[String], ops: Vec<RippleOp>, opts: &EditOpts) -> Vec<RippleOp> {
    if let Some(m) = opts.ripple {
        edit::ripple_all(p, &ops, m);
    }
    if opts.auto_crossfade {
        edit::auto_crossfade(p, before, ids);
    }
    if opts.ripple.is_some() { Vec::new() } else { ops }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::RippleMode;
    use crate::project::Marker;

    /// Shown in Seconds, so typed times are exact.
    fn new() -> Project {
        let mut p = Project::new("t");
        p.settings.ruler.format = crate::project::RulerFormat::Seconds;
        p
    }

    fn project() -> (Project, String, String) {
        let mut p = new();
        let (a, b) = (Clip::new("a", 0.0, 2.0), Clip::new("b", 2.0, 3.0));
        let ids = (a.id.clone(), b.id.clone());
        p.timeline.video_tracks[0].clips = vec![a, b];
        (p, ids.0, ids.1)
    }

    fn t(p: &Project, secs: f64) -> Input {
        Input::Text(p.settings.ruler_time(secs))
    }

    /// Acceptance: editing Start in the table moves the event, one undo step; with Auto Ripple what followed moves too.
    #[test]
    fn editing_start_moves_the_event_in_one_undo_step() {
        let (mut p, a, b) = project();
        let mut h = History::default();
        let before = p.clone();
        let input = t(&p, 4.0);
        assert!(apply(&mut p, &Item::Event(b.clone()), Col::Start, input, &EditOpts::default()).is_some());
        h.push(before);
        assert_eq!((p.clip(&b).unwrap().position, p.clip(&a).unwrap().position), (4.0, 0.0));
        assert!(p.modified && h.lens() == (1, 0));
        assert!(h.undo(&mut p));
        assert_eq!(p.clip(&b).unwrap().position, 2.0);

        // Auto Ripple: moving the first event 1 s later pushes the next one along.
        let opts = EditOpts { ripple: Some(RippleMode::Affected), ..Default::default() };
        let input = t(&p, 1.0);
        assert_eq!(apply(&mut p, &Item::Event(a.clone()), Col::Start, input, &opts), Some(Vec::new()));
        assert_eq!((p.clip(&a).unwrap().position, p.clip(&b).unwrap().position), (1.0, 3.0));
        // Without it, the ripple is left for Post-Edit Ripple.
        let input = t(&p, 1.5);
        let ops = apply(&mut p, &Item::Event(a.clone()), Col::Start, input, &EditOpts::default()).unwrap();
        assert_eq!((ops.len(), ops[0].delta), (1, 0.5));
    }

    /// R58 with Auto Ripple: an event sync-linked to the one moved moves once, not by the link and again by the ripple.
    #[test]
    fn editing_start_moves_a_sync_child_once() {
        let (mut p, a, b) = project();
        p.timeline.video_tracks[0].clips[1].sync_parent = Some(a.clone());
        let opts = EditOpts { ripple: Some(RippleMode::Affected), ..Default::default() };
        let input = t(&p, 1.0);
        assert!(apply(&mut p, &Item::Event(a.clone()), Col::Start, input, &opts).is_some());
        assert_eq!((p.clip(&a).unwrap().position, p.clip(&b).unwrap().position), (1.0, 3.0));
        // Left for Post-Edit Ripple, the ripple leaves it out too.
        let input = t(&p, 1.5);
        let ops = apply(&mut p, &Item::Event(a.clone()), Col::Start, input, &EditOpts::default()).unwrap();
        assert!(ops[0].exclude.contains(&b), "{ops:?}");
    }

    #[test]
    fn locks_groups_tracks_and_lengths_follow_the_timeline() {
        let (mut p, a, b) = project();
        let o = EditOpts::default();
        // A locked event keeps its place; only its Lock switch changes.
        p.timeline.video_tracks[0].clips[0].locked = true;
        let input = t(&p, 5.0);
        assert!(apply(&mut p, &Item::Event(a.clone()), Col::Start, input, &o).is_none());
        assert!(apply(&mut p, &Item::Event(a.clone()), Col::Lock, Input::Toggle, &o).is_some());
        assert!(!p.clip(&a).unwrap().locked);
        // Grouped events move together, unless grouping is ignored.
        assert!(edit::group(&mut p, &[a.clone(), b.clone()]));
        let input = t(&p, 1.0);
        apply(&mut p, &Item::Event(a.clone()), Col::Start, input, &o).unwrap();
        assert_eq!(p.clip(&b).unwrap().position, 3.0);
        let input = t(&p, 0.0);
        apply(&mut p, &Item::Event(a.clone()), Col::Start, input, &EditOpts { ignore_grouping: true, ..o }).unwrap();
        assert_eq!((p.clip(&a).unwrap().position, p.clip(&b).unwrap().position), (0.0, 3.0));
        // Length trims the right edge; Track moves to another track of the same kind only (audio is track 3 here).
        let input = Input::Text(p.settings.ruler_len(1.0));
        apply(&mut p, &Item::Event(b.clone()), Col::Length, input, &EditOpts { ignore_grouping: true, ..o }).unwrap();
        assert_eq!(p.clip(&b).unwrap().duration, 1.0);
        p.timeline.add_video_track();
        assert!(apply(&mut p, &Item::Event(b.clone()), Col::Track, Input::Text("3".into()), &o).is_none(), "not onto an audio track");
        apply(&mut p, &Item::Event(b.clone()), Col::Track, Input::Text("2".into()), &EditOpts { ignore_grouping: true, ..o }).unwrap();
        assert_eq!(p.find_clip(&b).unwrap().track_idx, 1);
        assert_eq!(apply(&mut p, &Item::Event(b.clone()), Col::TakeName, Input::Text("Take 2".into()), &o), Some(Vec::new()));
        assert_eq!(p.clip(&b).unwrap().name, "Take 2");
    }

    #[test]
    fn markers_and_regions_edit() {
        let mut p = new();
        p.timeline.markers.push(Marker { position: 1.0, name: "a".into(), color: [0; 3] });
        p.timeline.regions.push(crate::project::Region { start: 1.0, end: 3.0, name: String::new() });
        let o = EditOpts::default();
        let input = t(&p, 2.0);
        apply(&mut p, &Item::Marker(0), Col::Position, input, &o).unwrap();
        let input = t(&p, 5.0);
        apply(&mut p, &Item::Region(0), Col::Start, input, &o).unwrap();
        assert_eq!((p.timeline.markers[0].position, p.timeline.regions[0].start, p.timeline.regions[0].end), (2.0, 5.0, 7.0));
        let input = t(&p, 4.0);
        assert!(apply(&mut p, &Item::Region(0), Col::End, input, &o).is_none(), "an end before the start");
        apply(&mut p, &Item::Region(0), Col::Name, Input::Text("Intro".into()), &o).unwrap();
        assert!(apply(&mut p, &Item::Region(0), Col::Name, Input::Text("Intro".into()), &o).is_none(), "no change, no undo step");
        assert_eq!(p.timeline.regions[0].name, "Intro");
    }

    /// R18a: the Audio CD Track List and Commands views list their markers and edit them, each edit one undo step.
    #[test]
    fn audio_cd_tracks_and_commands_show_and_edit() {
        use crate::project::{CdTrack, CommandMarker};
        let mut p = new();
        p.timeline.cd_tracks =
            vec![CdTrack { start: 4.0, end: 6.0, ..Default::default() }, CdTrack { start: 1.0, end: 4.0, name: "One".into(), ..Default::default() }];
        p.timeline.commands =
            vec![CommandMarker { position: 2.0, command: "URL".into(), parameter: "https://example.com".into(), comment: String::new() }];
        let cd = rows(&p, &[], Show::AudioCd);
        assert_eq!(cd.iter().map(|r| r.cells[0].0.as_str()).collect::<Vec<_>>(), ["2", "1"], "numbered in time order");
        assert_eq!((cd[1].cells[4].0.as_str(), cd[1].cells.len()), ("One", Show::AudioCd.cols().len()));
        let cm = rows(&p, &[], Show::Commands);
        assert_eq!((cm.len(), cm[0].cells[1].0.as_str(), cm[0].cells[2].0.as_str()), (1, "URL", "https://example.com"));
        let o = EditOpts::default();
        let mut h = History::default();
        let before = p.clone();
        apply(&mut p, &Item::CdTrack(0), Col::Isrc, Input::Text("USRC17607839".into()), &o).unwrap();
        h.push(before);
        apply(&mut p, &Item::CdTrack(0), Col::Prot, Input::Toggle, &o).unwrap();
        let input = t(&p, 5.0);
        apply(&mut p, &Item::CdTrack(0), Col::Start, input, &o).unwrap();
        let c = &p.timeline.cd_tracks[0];
        assert!(c.isrc == "USRC17607839" && c.protect && !c.emphasis && (c.start, c.end) == (5.0, 7.0));
        apply(&mut p, &Item::Command(0), Col::Comment, Input::Text("Shop".into()), &o).unwrap();
        let input = t(&p, 3.0);
        apply(&mut p, &Item::Command(0), Col::Position, input, &o).unwrap();
        assert_eq!((p.timeline.commands[0].comment.as_str(), p.timeline.commands[0].position), ("Shop", 3.0));
        assert!(apply(&mut p, &Item::Command(0), Col::Comment, Input::Text("Shop".into()), &o).is_none(), "no change, no undo step");
        assert!(h.undo(&mut p) && p.timeline.cd_tracks[0].isrc.is_empty());
    }

    /// Lengths are typed as shown: in Measures & Beats they count from 0.0.000 (a position from 1.1.000).
    #[test]
    fn lengths_round_trip_in_every_ruler_format() {
        let mut s = crate::project::ProjectSettings::default();
        for f in crate::project::RulerFormat::ALL {
            s.ruler.format = f;
            let back = s.parse_ruler_len(&s.ruler_len(3.25)).unwrap();
            assert!((back - 3.25).abs() < 0.025, "{f:?}: {back}"); // within half a frame
        }
        s.ruler.format = crate::project::RulerFormat::MeasuresBeats;
        assert_eq!((s.ruler_len(3.25).as_str(), s.parse_ruler_len("2")), ("1.2.384", Some(4.0)));
    }

    /// R16a (2026-12-01 sweep): Snap Offset is an editable length into the event, kept within it, one undo step through
    /// `apply_props`; read back in the column.
    #[test]
    fn snap_offset_column_edits_the_event() {
        let (mut p, a, _) = project();
        let k = Show::Events.cols().iter().position(|c| *c == Col::SnapOffset).unwrap();
        assert_eq!(k, Show::Events.cols().iter().position(|c| *c == Col::FilePath).unwrap() + 1, "after File Path");
        let input = Input::Text(p.settings.ruler_len(0.5));
        assert!(apply(&mut p, &Item::Event(a.clone()), Col::SnapOffset, input, &EditOpts::default()).is_some());
        assert_eq!(p.clip(&a).unwrap().snap_offset, 0.5);
        assert_eq!(rows(&p, &[], Show::Events)[0].cells[k].0, p.settings.ruler_len(0.5));
        let input = Input::Text(p.settings.ruler_len(9.0));
        assert!(apply(&mut p, &Item::Event(a.clone()), Col::SnapOffset, input, &EditOpts::default()).is_some());
        assert_eq!(p.clip(&a).unwrap().snap_offset, 2.0, "kept within the event");
        p.timeline.video_tracks[0].clips[0].locked = true;
        assert!(apply(&mut p, &Item::Event(a), Col::SnapOffset, Input::Text("0".into()), &EditOpts::default()).is_none(), "locked");
    }

    /// R16a (2026-12-01 sweep): columns move, hide and come back; a preset recalls a view's arrangement; a column a
    /// saved arrangement does not name still shows.
    #[test]
    fn columns_move_hide_and_presets_recall_them() {
        let mut prefs = ColumnPrefs::default();
        let n = Show::Events.cols().len();
        assert_eq!(shown_cols(Show::Events, &prefs), (0..n).collect::<Vec<_>>());
        assert!(move_col(Show::Events, &mut prefs, 0, 4), "Track after Length");
        assert_eq!(shown_cols(Show::Events, &prefs)[..5], [1, 2, 3, 0, 4]);
        assert!(!move_col(Show::Events, &mut prefs, 3, 4), "onto its own place");
        assert!(save_preset(Show::Events, &mut prefs, " Mine "));
        assert!(toggle_col(Show::Events, &mut prefs, 7), "File Path hidden");
        assert!(!shown_cols(Show::Events, &prefs).contains(&7));
        assert!(toggle_col(Show::Events, &mut prefs, 7), "and back, after Take Start");
        let s = shown_cols(Show::Events, &prefs);
        assert_eq!(s.iter().position(|k| *k == 7), s.iter().position(|k| *k == 6).map(|i| i + 1));
        assert!(move_col(Show::Events, &mut prefs, 0, n));
        assert!(load_preset(Show::Events, &mut prefs, "Mine"));
        assert_eq!(shown_cols(Show::Events, &prefs)[..5], [1, 2, 3, 0, 4]);
        assert!(!load_preset(Show::Markers, &mut prefs, "Mine"), "presets are per view");
        // A saved arrangement from before a column existed: the new column still shows, at the end.
        prefs.views.get_mut(Show::Events.name()).unwrap().order.retain(|c| c != "SnapOffset");
        assert_eq!(shown_cols(Show::Events, &prefs).last(), Some(&8));
        // The last shown column cannot be hidden.
        for k in 1..Show::Markers.cols().len() {
            assert!(toggle_col(Show::Markers, &mut prefs, k));
        }
        assert!(!toggle_col(Show::Markers, &mut prefs, 0));
        let back: ColumnPrefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(back, prefs);
    }

    /// R16a (2026-12-01 sweep): a heading dragged sideways moves its column (no undo step: a view); a click still sorts.
    #[test]
    fn a_heading_drags_sideways() {
        let (mut p, _, _) = project();
        let (mut v, mut prefs, mut h, mut sel) = (EditDetails::default(), ColumnPrefs::default(), History::default(), Selection::default());
        {
            let mut d = crate::ui::input::Driver::new();
            let mut draw = |ctx: &Context| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    edit_details(ui, &mut v, &mut prefs, &mut p, &mut h, &mut sel, &EditOpts::default());
                });
            };
            d.frame(vec![], &mut draw);
            // Track (0..50) dragged to the gap after Length (350).
            d.drag(pos2(25.0, 10.0), pos2(352.0, 10.0), 6, &mut draw);
            d.click(pos2(60.0, 10.0), &mut draw); // now Start's heading
        }
        assert_eq!(shown_cols(Show::Events, &prefs)[..4], [1, 2, 3, 0]);
        assert!(v.prefs_changed && h.lens() == (0, 0));
        assert_eq!(v.sort, Some((Col::Start, false)));
    }

    /// Acceptance: sort by length.
    #[test]
    fn sort_by_length() {
        let (mut p, a, b) = project();
        p.timeline.video_tracks[0].clips[1].duration = 1.0;
        let mut r = rows(&p, &[], Show::Events);
        let k = Show::Events.cols().iter().position(|c| *c == Col::Length).unwrap();
        r.sort_by(|x, y| x.cells[k].1.cmp(&y.cells[k].1));
        assert_eq!(r.iter().map(|r| r.key.clone()).collect::<Vec<_>>(), [Item::Event(b.clone()), Item::Event(a.clone())]);
        assert_eq!(rows(&p, std::slice::from_ref(&a), Show::SelectedEvents).len(), 1);
    }

    /// VEGAS's Timecode In / Out and Tape Name columns: the source timecode the event plays from and to (the media's
    /// start timecode plus the in and out points; reversed, the other way round) and the media's reel; read-only, and
    /// empty for an event without media.
    #[test]
    fn timecode_in_out_and_tape_name() {
        let (mut p, a, _) = project();
        p.settings.frame_rate = 25.0;
        p.media_pool.push(crate::project::MediaItem {
            id: "m".into(),
            media_type: crate::project::MediaType::Video,
            duration: 60.0,
            timecode: Some(36_000.0), // 10:00:00:00
            reel: Some("A001".into()),
            ..Default::default()
        });
        let c = &mut p.timeline.video_tracks[0].clips[0];
        (c.media_id, c.in_point) = (Some("m".into()), 4.0);
        let cols = Show::Events.cols();
        let cell = |p: &Project, col: Col| rows(p, &[], Show::Events)[0].cells[cols.iter().position(|c| *c == col).unwrap()].0.clone();
        assert_eq!(
            (cell(&p, Col::TcIn), cell(&p, Col::TcOut), cell(&p, Col::Tape)),
            (format_timecode(36_004.0, 25.0), format_timecode(36_006.0, 25.0), "A001".into())
        );
        assert!(format_timecode(36_004.0, 25.0).starts_with("10:00:04"));
        p.timeline.video_tracks[0].clips[0].reverse = true;
        assert_eq!(cell(&p, Col::TcIn), format_timecode(36_006.0, 25.0));
        assert_eq!(cell(&p, Col::TcIn), rows(&p, &[], Show::Events)[0].cells[9].0, "after File Path and Snap Offset");
        assert!(apply(&mut p, &Item::Event(a), Col::TcIn, Input::Text("1".into()), &EditOpts::default()).is_none(), "read-only");
        assert_eq!(rows(&p, &[], Show::Events)[1].cells[9].0, "", "no media");
    }
}
