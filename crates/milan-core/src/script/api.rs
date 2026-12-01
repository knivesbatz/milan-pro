//! R60: the script API (docs/SCRIPTING.md). Handles name what they stand for by id (`Track`, `Event`, `Media`), so a
//! handle kept across edits still finds its track or event, and one whose event was deleted says so. Times are seconds
//! (integers or decimals); every edit goes through the `edit` functions the menus use and marks the project modified,
//! which makes the run one undo step.
use std::path::PathBuf;
use rhai::{Array, Dynamic, Engine, EvalAltResult, Map};
use super::{Shared, State, resolve};
use crate::edit;
use crate::project::{Clip, MediaItem, MediaType, Project, Region, TrackKind};

type R<T> = Result<T, Box<EvalAltResult>>;

/// The open project (`project`, or `project()` inside a function).
#[derive(Clone, Copy)]
pub struct ProjectH;

/// A track, by id.
#[derive(Clone)]
pub struct TrackH(String);

/// An event, by id.
#[derive(Clone)]
pub struct EventH(String);

/// A Project Media item, by id.
#[derive(Clone)]
pub struct MediaH(String);

fn fail<T>(msg: impl Into<String>) -> R<T> {
    Err(msg.into().into())
}

/// A time or other number as a script writes it: an integer or a decimal.
fn num(v: &Dynamic, what: &str) -> R<f64> {
    let x = v.as_float().ok().or_else(|| v.as_int().ok().map(|i| i as f64));
    match x {
        Some(x) if x.is_finite() => Ok(x),
        _ => fail(format!("{what} must be a number, not {}", v.type_name())),
    }
}

fn time(v: &Dynamic, what: &str) -> R<f64> {
    let t = num(v, what)?;
    if t < 0.0 { fail(format!("{what} cannot be before 0 ({t})")) } else { Ok(t) }
}

fn text(v: &Dynamic, what: &str) -> R<String> {
    v.clone().into_string().or_else(|_| fail(format!("{what} must be a string, not {}", v.type_name())))
}

fn flag(v: &Dynamic, what: &str) -> R<bool> {
    v.as_bool().or_else(|_| fail(format!("{what} must be true or false, not {}", v.type_name())))
}

fn edited(p: &mut Project) {
    p.mark_modified();
}

/// The end of the last event (0 with none).
fn content_end(p: &Project) -> f64 {
    p.timeline.video_tracks.iter().chain(&p.timeline.audio_tracks).flat_map(|t| &t.clips).map(|c| c.position + c.duration).fold(0.0, f64::max)
}

// ---- Lookups ----

fn clip<'a>(p: &'a Project, id: &str) -> R<&'a Clip> {
    p.clip(id).map_or_else(|| fail("the event is gone (deleted, or never added)"), Ok)
}

fn clip_mut<'a>(p: &'a mut Project, id: &str) -> R<&'a mut Clip> {
    let Some(r) = p.find_clip(id) else { return fail("the event is gone (deleted, or never added)") };
    Ok(&mut p.timeline.tracks_mut(r.is_video)[r.track_idx].clips[r.clip_idx])
}

/// The event `id` when neither it nor its track is locked (for moves and trims).
fn free_clip<'a>(p: &'a mut Project, id: &str) -> R<&'a mut Clip> {
    let Some(r) = p.find_clip(id) else { return fail("the event is gone (deleted, or never added)") };
    let t = &mut p.timeline.tracks_mut(r.is_video)[r.track_idx];
    if t.locked {
        return fail(format!("track \"{}\" is locked", t.name));
    }
    let c = &mut t.clips[r.clip_idx];
    if c.locked { fail(format!("event \"{}\" is locked", c.name)) } else { Ok(c) }
}

fn track<'a>(p: &'a Project, id: &str) -> R<&'a crate::project::Track> {
    let Some((v, i)) = p.find_track(id) else { return fail("the track is gone (deleted)") };
    Ok(&p.timeline.tracks(v)[i])
}

fn track_mut<'a>(p: &'a mut Project, id: &str) -> R<&'a mut crate::project::Track> {
    let Some((v, i)) = p.find_track(id) else { return fail("the track is gone (deleted)") };
    Ok(&mut p.timeline.tracks_mut(v)[i])
}

fn media<'a>(p: &'a Project, id: &str) -> R<&'a MediaItem> {
    p.media_pool.iter().find(|m| m.id == id).map_or_else(|| fail("the media is gone from Project Media"), Ok)
}

fn events_of(tracks: &[crate::project::Track]) -> Array {
    tracks.iter().flat_map(|t| &t.clips).map(|c| Dynamic::from(EventH(c.id.clone()))).collect()
}

fn tracks_of(tracks: &[crate::project::Track]) -> Array {
    tracks.iter().map(|t| Dynamic::from(TrackH(t.id.clone()))).collect()
}

fn has_video(m: &MediaItem) -> bool {
    matches!(m.media_type, MediaType::Video | MediaType::Image) && m.width.is_some_and(|w| w > 0) || m.generator.is_some()
}

fn has_audio(m: &MediaItem) -> bool {
    m.media_type == MediaType::Audio || (m.media_type == MediaType::Video && m.sample_rate.is_some())
}

// ---- Edits ----

fn add_track(st: &mut State, video: bool, name: Option<String>) -> TrackH {
    let p = &mut st.project;
    let n = p.timeline.tracks(video).len();
    let at = edit::insert_track(p, video, Some(n));
    let t = &mut p.timeline.tracks_mut(video)[at];
    if let Some(name) = name {
        t.name = name;
    }
    TrackH(t.id.clone())
}

fn add_event(st: &mut State, track_id: &str, m: &MediaH, start: &Dynamic, len: Option<&Dynamic>) -> R<EventH> {
    let start = time(start, "the start")?;
    let len = len.map(|l| num(l, "the length")).transpose()?;
    let p = &mut st.project;
    let item = media(p, &m.0)?.clone();
    let t = track(p, track_id)?;
    let video = t.kind == TrackKind::Video;
    if t.locked {
        return fail(format!("track \"{}\" is locked", t.name));
    }
    if video && !has_video(&item) {
        return fail(format!("\"{}\" has no picture for video track \"{}\"", item.name, t.name));
    }
    if !video && !has_audio(&item) {
        return fail(format!("\"{}\" has no sound for audio track \"{}\"", item.name, t.name));
    }
    let mut c = Clip::from_media(&item, start);
    match len {
        Some(l) if l <= 0.0 => return fail(format!("the length must be more than 0 ({l})")),
        Some(l) => (c.duration, c.out_point) = (l, c.in_point + l * c.rate),
        None if c.duration <= 0.0 => return fail(format!("\"{}\" has no length of its own: give one", item.name)),
        None => {}
    }
    let id = c.id.clone();
    let t = track_mut(p, track_id)?;
    t.clips.push(c);
    t.clips.sort_by(|a, b| a.position.total_cmp(&b.position));
    edited(p);
    Ok(EventH(id))
}

fn set_start(st: &mut State, id: &str, to: f64) -> R<()> {
    let from = free_clip(&mut st.project, id)?.position;
    if (to - from).abs() > 1e-12 && !edit::move_clips(&mut st.project, &[id.to_string()], to - from, 0, false) {
        return fail("the event cannot move there");
    }
    Ok(())
}

fn set_length(st: &mut State, id: &str, len: f64) -> R<()> {
    if len <= 0.0 {
        return fail(format!("the length must be more than 0 ({len})"));
    }
    let p = &mut st.project;
    let frame = 1.0 / p.settings.frame_rate.max(1.0);
    let orig = clip(p, id)?.clone();
    let limit = edit::media_limit(p, &orig);
    let c = free_clip(p, id)?;
    edit::trim_right(c, &orig, orig.position + len.max(frame), frame, limit);
    edited(p);
    Ok(())
}

fn set_offset(st: &mut State, id: &str, to: f64) -> R<()> {
    let p = &mut st.project;
    let orig = clip(p, id)?.clone();
    let limit = edit::media_limit(p, &orig);
    let d = if orig.reverse { to - orig.in_point } else { orig.in_point - to } / orig.rate.max(1e-9);
    edit::slip(free_clip(p, id)?, &orig, d, limit);
    edited(p);
    Ok(())
}

fn move_to_track(st: &mut State, id: &str, to: &TrackH) -> R<()> {
    let p = &st.project;
    let Some(r) = p.find_clip(id) else { return fail("the event is gone (deleted, or never added)") };
    let Some((v, i)) = p.find_track(&to.0) else { return fail("the track is gone (deleted)") };
    if v != r.is_video {
        return fail(if v { "an audio event cannot go on a video track" } else { "a video event cannot go on an audio track" });
    }
    free_clip(&mut st.project, id)?;
    let d = i as isize - r.track_idx as isize;
    if d != 0 && !edit::move_clips(&mut st.project, &[id.to_string()], 0.0, d, false) {
        return fail("the event cannot move to that track (is it locked?)");
    }
    Ok(())
}

fn split(st: &mut State, id: &str, at: f64) -> R<Dynamic> {
    let c = clip(&st.project, id)?;
    if at <= c.position || at >= c.position + c.duration {
        return Ok(Dynamic::UNIT);
    }
    free_clip(&mut st.project, id)?;
    let r = st.project.find_clip(id).expect("found above");
    let before: Vec<String> = st.project.timeline.tracks(r.is_video)[r.track_idx].clips.iter().map(|c| c.id.clone()).collect();
    if !edit::split_ids(&mut st.project, &[id.to_string()], at) {
        return Ok(Dynamic::UNIT);
    }
    let t = &st.project.timeline.tracks(r.is_video)[r.track_idx];
    let right = t.clips.iter().find(|c| !before.contains(&c.id) && (c.position - at).abs() < 1e-6);
    Ok(right.map_or(Dynamic::UNIT, |c| Dynamic::from(EventH(c.id.clone()))))
}

fn markers(p: &Project) -> Array {
    let mut v: Vec<(usize, &crate::project::Marker)> = p.timeline.markers.iter().enumerate().collect();
    v.sort_by(|a, b| a.1.position.total_cmp(&b.1.position));
    v.into_iter()
        .map(|(i, m)| {
            let mut o = Map::new();
            o.insert("index".into(), Dynamic::from(i as i64));
            o.insert("position".into(), Dynamic::from(m.position));
            o.insert("name".into(), Dynamic::from(m.name.clone()));
            Dynamic::from_map(o)
        })
        .collect()
}

fn regions(p: &Project) -> Array {
    let mut v: Vec<(usize, &Region)> = p.timeline.regions.iter().enumerate().collect();
    v.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
    v.into_iter()
        .map(|(i, r)| {
            let mut o = Map::new();
            o.insert("index".into(), Dynamic::from(i as i64));
            o.insert("start".into(), Dynamic::from(r.start));
            o.insert("end".into(), Dynamic::from(r.end));
            o.insert("length".into(), Dynamic::from(r.end - r.start));
            o.insert("name".into(), Dynamic::from(r.name.clone()));
            Dynamic::from_map(o)
        })
        .collect()
}

/// The marker colour: the project's first marker's, else the timeline's marker orange.
fn marker_color(p: &Project) -> [u8; 3] {
    p.timeline.markers.first().map_or([0xE0, 0x8A, 0x2A], |m| m.color)
}

fn add_marker(st: &mut State, at: &Dynamic, name: Option<String>) -> R<i64> {
    let position = time(at, "the marker's position")?;
    let p = &mut st.project;
    let name = name.unwrap_or_else(|| format!("Marker {}", p.timeline.markers.len() + 1));
    let color = marker_color(p);
    p.timeline.markers.push(crate::project::Marker { position, name, color });
    edited(p);
    Ok(p.timeline.markers.len() as i64 - 1)
}

fn index(i: i64, len: usize, what: &str) -> R<usize> {
    usize::try_from(i).ok().filter(|&i| i < len).map_or_else(|| fail(format!("there is no {what} {i} (there are {len})")), Ok)
}

fn add_region(st: &mut State, a: &Dynamic, b: &Dynamic, name: Option<String>) -> R<i64> {
    let (start, end) = (time(a, "the region's start")?, time(b, "the region's end")?);
    if end <= start {
        return fail(format!("a region must end after it starts ({start} to {end})"));
    }
    let p = &mut st.project;
    let name = name.unwrap_or_else(|| format!("Region {}", p.timeline.regions.len() + 1));
    p.timeline.regions.push(Region { start, end, name });
    edited(p);
    Ok(p.timeline.regions.len() as i64 - 1)
}

fn select(st: &mut State, events: &Array) -> R<()> {
    let mut ids = Vec::new();
    for e in events {
        match e.clone().try_cast::<EventH>() {
            Some(EventH(id)) if st.project.clip(&id).is_some() => ids.push(id),
            Some(_) => return fail("select: an event in the list is gone"),
            None => return fail(format!("select takes a list of events, not of {}", e.type_name())),
        }
    }
    st.selection = ids;
    st.selection_changed = true;
    Ok(())
}

// ---- Host calls ----

fn host_err<T>(what: &str, e: String) -> R<T> {
    fail(format!("{what}: {e}"))
}

fn export(st: &mut State, format: &str, path: &str) -> R<Array> {
    let ext: &[&str] = match format.to_ascii_lowercase().as_str() {
        "edl" => &["edl"],
        "otio" => &["otio"],
        "xmeml" | "fcp7" => &["xml"],
        "fcpxml" => &["fcpxml"],
        f => return fail(format!("export_as: unknown format \"{f}\" (edl, otio, xmeml or fcpxml)")),
    };
    let file = resolve(&st.project, path, ext).or_else(|e| host_err("export", e))?;
    let host = st.host.clone();
    let notes = host.borrow_mut().export(&st.project, &format.to_ascii_lowercase(), &file).or_else(|e| host_err("export", e))?;
    Ok(notes.into_iter().map(Dynamic::from).collect())
}

/// Register the API on `e`; every function works on `state`.
pub fn register(e: &mut Engine, state: &Shared) {
    e.register_type_with_name::<ProjectH>("Project");
    e.register_type_with_name::<TrackH>("Track");
    e.register_type_with_name::<EventH>("Event");
    e.register_type_with_name::<MediaH>("Media");
    e.register_fn("project", || ProjectH);
    for_project(e, state);
    for_tracks(e, state);
    for_events(e, state);
    for_media(e, state);
    for_host(e, state);
}

/// A closure on the shared state: `s!(state, |st, args...| body)`.
macro_rules! s {
    ($state:expr, |$st:ident $(, $a:ident : $t:ty)*| -> $r:ty $body:block) => {{
        let sh = $state.clone();
        move |$($a: $t),*| -> $r {
            let mut g = sh.borrow_mut();
            #[allow(unused_variables)]
            let $st: &mut State = &mut g;
            $body
        }
    }};
    ($state:expr, |$st:ident $(, $a:ident : $t:ty)*| $body:expr) => {{
        let sh = $state.clone();
        move |$($a: $t),*| {
            let mut g = sh.borrow_mut();
            #[allow(unused_variables)]
            let $st: &mut State = &mut g;
            $body
        }
    }};
}

fn for_project(e: &mut Engine, state: &Shared) {
    e.register_get("name", s!(state, |st, _p: &mut ProjectH| st.project.name.clone()));
    e.register_get("path", s!(state, |st, _p: &mut ProjectH| st.project.path.as_ref().map_or(String::new(), |p| p.display().to_string())));
    e.register_get("width", s!(state, |st, _p: &mut ProjectH| st.project.settings.width as i64));
    e.register_get("height", s!(state, |st, _p: &mut ProjectH| st.project.settings.height as i64));
    e.register_get("frame_rate", s!(state, |st, _p: &mut ProjectH| st.project.settings.frame_rate));
    e.register_get("sample_rate", s!(state, |st, _p: &mut ProjectH| st.project.settings.sample_rate as i64));
    e.register_get("duration", s!(state, |st, _p: &mut ProjectH| content_end(&st.project)));
    for (name, video) in [("width", true), ("height", false)] {
        e.register_set(
            name,
            s!(state, |st, _p: &mut ProjectH, v: Dynamic| -> R<()> {
                let n = num(&v, "the frame size")?;
                if !(16.0..=16384.0).contains(&n) || n.fract() != 0.0 {
                    return fail(format!("the frame size must be a whole number from 16 to 16384 ({n})"));
                }
                let s = &mut st.project.settings;
                *(if video { &mut s.width } else { &mut s.height }) = n as u32;
                edited(&mut st.project);
                Ok(())
            }),
        );
    }
    e.register_set(
        "frame_rate",
        s!(state, |st, _p: &mut ProjectH, v: Dynamic| -> R<()> {
            let r = num(&v, "the frame rate")?;
            if !(1.0..=300.0).contains(&r) {
                return fail(format!("the frame rate must be from 1 to 300 ({r})"));
            }
            st.project.settings.frame_rate = r;
            edited(&mut st.project);
            Ok(())
        }),
    );
    // Project Properties › Summary.
    for field in ["title", "artist", "engineer", "copyright", "comments"] {
        fn pick<'a>(s: &'a mut crate::project::Summary, f: &str) -> &'a mut String {
            match f {
                "title" => &mut s.title,
                "artist" => &mut s.artist,
                "engineer" => &mut s.engineer,
                "copyright" => &mut s.copyright,
                _ => &mut s.comments,
            }
        }
        e.register_get(field, s!(state, |st, _p: &mut ProjectH| pick(&mut st.project.settings.summary, field).clone()));
        e.register_set(
            field,
            s!(state, |st, _p: &mut ProjectH, v: Dynamic| -> R<()> {
                *pick(&mut st.project.settings.summary, field) = text(&v, field)?;
                edited(&mut st.project);
                Ok(())
            }),
        );
    }
    e.register_get("cursor", s!(state, |st, _p: &mut ProjectH| st.project.timeline.cursor_position));
    e.register_set(
        "cursor",
        s!(state, |st, _p: &mut ProjectH, v: Dynamic| -> R<()> {
            st.project.timeline.cursor_position = time(&v, "the cursor")?;
            Ok(())
        }),
    );
    e.register_get(
        "selection",
        s!(state, |st, _p: &mut ProjectH| match st.project.timeline.loop_region.filter(|(a, b)| b > a) {
            Some((a, b)) => Dynamic::from_array(vec![Dynamic::from(a), Dynamic::from(b)]),
            None => Dynamic::UNIT,
        }),
    );
    e.register_set(
        "selection",
        s!(state, |st, _p: &mut ProjectH, v: Dynamic| -> R<()> {
            if v.is_unit() {
                st.project.timeline.loop_region = None;
                return Ok(());
            }
            let Some(a) = v.clone().try_cast::<Array>().filter(|a| a.len() == 2) else {
                return fail("the time selection is [start, end], or () for none");
            };
            let (s, e) = (time(&a[0], "the selection's start")?, time(&a[1], "the selection's end")?);
            if e <= s {
                return fail(format!("the time selection must end after it starts ({s} to {e})"));
            }
            st.project.timeline.loop_region = Some((s, e));
            Ok(())
        }),
    );
    e.register_fn(
        "format_time",
        s!(state, |st, _p: &mut ProjectH, t: Dynamic| -> R<String> { Ok(st.project.settings.ruler_time(num(&t, "the time")?)) }),
    );
    e.register_fn(
        "tracks",
        s!(state, |st, _p: &mut ProjectH| {
            let tl = &st.project.timeline;
            let mut v = tracks_of(&tl.video_tracks);
            v.extend(tracks_of(&tl.audio_tracks));
            v
        }),
    );
    e.register_fn("video_tracks", s!(state, |st, _p: &mut ProjectH| tracks_of(&st.project.timeline.video_tracks)));
    e.register_fn("audio_tracks", s!(state, |st, _p: &mut ProjectH| tracks_of(&st.project.timeline.audio_tracks)));
    e.register_fn("add_video_track", s!(state, |st, _p: &mut ProjectH| add_track(st, true, None)));
    e.register_fn("add_audio_track", s!(state, |st, _p: &mut ProjectH| add_track(st, false, None)));
    e.register_fn(
        "add_video_track",
        s!(state, |st, _p: &mut ProjectH, n: Dynamic| -> R<TrackH> { Ok(add_track(st, true, Some(text(&n, "the name")?))) }),
    );
    e.register_fn(
        "add_audio_track",
        s!(state, |st, _p: &mut ProjectH, n: Dynamic| -> R<TrackH> { Ok(add_track(st, false, Some(text(&n, "the name")?))) }),
    );
    e.register_fn(
        "find_track",
        s!(state, |st, _p: &mut ProjectH, n: &str| {
            let tl = &st.project.timeline;
            tl.video_tracks.iter().chain(&tl.audio_tracks).find(|t| t.name == n).map_or(Dynamic::UNIT, |t| Dynamic::from(TrackH(t.id.clone())))
        }),
    );
    e.register_fn(
        "events",
        s!(state, |st, _p: &mut ProjectH| {
            let tl = &st.project.timeline;
            let mut v = events_of(&tl.video_tracks);
            v.extend(events_of(&tl.audio_tracks));
            v
        }),
    );
    e.register_fn(
        "selected_events",
        s!(state, |st, _p: &mut ProjectH| -> Array {
            st.selection.iter().filter(|id| st.project.clip(id).is_some()).map(|id| Dynamic::from(EventH(id.clone()))).collect()
        }),
    );
    e.register_fn("select", s!(state, |st, _p: &mut ProjectH, events: Array| select(st, &events)));
    e.register_fn(
        "select_none",
        s!(state, |st, _p: &mut ProjectH| {
            st.selection.clear();
            st.selection_changed = true;
        }),
    );
    e.register_fn(
        "media",
        s!(state, |st, _p: &mut ProjectH| -> Array { st.project.media_pool.iter().map(|m| Dynamic::from(MediaH(m.id.clone()))).collect() }),
    );
    e.register_fn(
        "find_media",
        s!(state, |st, _p: &mut ProjectH, n: &str| {
            st.project.media_pool.iter().find(|m| m.name == n).map_or(Dynamic::UNIT, |m| Dynamic::from(MediaH(m.id.clone())))
        }),
    );
    // Markers and regions are maps (#{index, position, name} / #{index, start, end, length, name}) in time order;
    // `index` is what remove_ and set_ take.
    e.register_fn("markers", s!(state, |st, _p: &mut ProjectH| markers(&st.project)));
    e.register_fn("add_marker", s!(state, |st, _p: &mut ProjectH, at: Dynamic| add_marker(st, &at, None)));
    e.register_fn(
        "add_marker",
        s!(state, |st, _p: &mut ProjectH, at: Dynamic, n: Dynamic| -> R<i64> {
            let n = text(&n, "the marker's name")?;
            add_marker(st, &at, Some(n))
        }),
    );
    e.register_fn(
        "set_marker",
        s!(state, |st, _p: &mut ProjectH, i: i64, at: Dynamic, n: Dynamic| -> R<()> {
            let (at, n) = (time(&at, "the marker's position")?, text(&n, "the marker's name")?);
            let k = index(i, st.project.timeline.markers.len(), "marker")?;
            let m = &mut st.project.timeline.markers[k];
            (m.position, m.name) = (at, n);
            edited(&mut st.project);
            Ok(())
        }),
    );
    e.register_fn(
        "remove_marker",
        s!(state, |st, _p: &mut ProjectH, i: i64| -> R<()> {
            let k = index(i, st.project.timeline.markers.len(), "marker")?;
            st.project.timeline.markers.remove(k);
            edited(&mut st.project);
            Ok(())
        }),
    );
    e.register_fn(
        "clear_markers",
        s!(state, |st, _p: &mut ProjectH| {
            if !st.project.timeline.markers.is_empty() {
                st.project.timeline.markers.clear();
                edited(&mut st.project);
            }
        }),
    );
    e.register_fn("regions", s!(state, |st, _p: &mut ProjectH| regions(&st.project)));
    e.register_fn("add_region", s!(state, |st, _p: &mut ProjectH, a: Dynamic, b: Dynamic| add_region(st, &a, &b, None)));
    e.register_fn(
        "add_region",
        s!(state, |st, _p: &mut ProjectH, a: Dynamic, b: Dynamic, n: Dynamic| -> R<i64> {
            let n = text(&n, "the region's name")?;
            add_region(st, &a, &b, Some(n))
        }),
    );
    e.register_fn(
        "set_region",
        s!(state, |st, _p: &mut ProjectH, i: i64, a: Dynamic, b: Dynamic, n: Dynamic| -> R<()> {
            let (s, t, n) = (time(&a, "the region's start")?, time(&b, "the region's end")?, text(&n, "the region's name")?);
            if t <= s {
                return fail(format!("a region must end after it starts ({s} to {t})"));
            }
            let k = index(i, st.project.timeline.regions.len(), "region")?;
            st.project.timeline.regions[k] = Region { start: s, end: t, name: n };
            edited(&mut st.project);
            Ok(())
        }),
    );
    e.register_fn(
        "remove_region",
        s!(state, |st, _p: &mut ProjectH, i: i64| -> R<()> {
            let k = index(i, st.project.timeline.regions.len(), "region")?;
            st.project.timeline.regions.remove(k);
            edited(&mut st.project);
            Ok(())
        }),
    );
    e.register_fn(
        "clear_regions",
        s!(state, |st, _p: &mut ProjectH| {
            if !st.project.timeline.regions.is_empty() {
                st.project.timeline.regions.clear();
                edited(&mut st.project);
            }
        }),
    );
    e.register_fn("to_string", |_p: &mut ProjectH| "Project".to_string());
}

fn for_tracks(e: &mut Engine, state: &Shared) {
    e.register_get("id", |t: &mut TrackH| t.0.clone());
    e.register_get("name", s!(state, |st, t: &mut TrackH| -> R<String> { Ok(track(&st.project, &t.0)?.name.clone()) }));
    e.register_set(
        "name",
        s!(state, |st, t: &mut TrackH, v: Dynamic| -> R<()> {
            track_mut(&mut st.project, &t.0)?.name = text(&v, "the name")?;
            edited(&mut st.project);
            Ok(())
        }),
    );
    e.register_get(
        "index",
        s!(state, |st, t: &mut TrackH| -> R<i64> {
            st.project.find_track(&t.0).map_or_else(|| fail("the track is gone (deleted)"), |(_, i)| Ok(i as i64))
        }),
    );
    e.register_get("is_video", s!(state, |st, t: &mut TrackH| -> R<bool> { Ok(track(&st.project, &t.0)?.kind == TrackKind::Video) }));
    e.register_get("is_audio", s!(state, |st, t: &mut TrackH| -> R<bool> { Ok(track(&st.project, &t.0)?.kind == TrackKind::Audio) }));
    for field in ["muted", "solo", "locked"] {
        fn pick<'a>(t: &'a mut crate::project::Track, f: &str) -> &'a mut bool {
            match f {
                "muted" => &mut t.muted,
                "solo" => &mut t.solo,
                _ => &mut t.locked,
            }
        }
        e.register_get(field, s!(state, |st, t: &mut TrackH| -> R<bool> { Ok(*pick(track_mut(&mut st.project, &t.0)?, field)) }));
        e.register_set(
            field,
            s!(state, |st, t: &mut TrackH, v: Dynamic| -> R<()> {
                let on = flag(&v, field)?;
                let b = pick(track_mut(&mut st.project, &t.0)?, field);
                if std::mem::replace(b, on) != on {
                    edited(&mut st.project);
                }
                Ok(())
            }),
        );
    }
    e.register_fn("events", s!(state, |st, t: &mut TrackH| -> R<Array> { Ok(events_of(std::slice::from_ref(track(&st.project, &t.0)?))) }));
    e.register_fn("add_event", s!(state, |st, t: &mut TrackH, m: MediaH, at: Dynamic| add_event(st, &t.0, &m, &at, None)));
    e.register_fn("add_event", s!(state, |st, t: &mut TrackH, m: MediaH, at: Dynamic, len: Dynamic| add_event(st, &t.0, &m, &at, Some(&len))));
    e.register_fn(
        "delete",
        s!(state, |st, t: &mut TrackH| -> R<()> {
            track(&st.project, &t.0)?;
            edit::delete_tracks(&mut st.project, std::slice::from_ref(&t.0));
            Ok(())
        }),
    );
    e.register_fn(
        "to_string",
        s!(state, |st, t: &mut TrackH| match st.project.find_track(&t.0) {
            Some((v, i)) => format!("{} track {} \"{}\"", if v { "Video" } else { "Audio" }, i + 1, st.project.timeline.tracks(v)[i].name),
            None => "deleted track".into(),
        }),
    );
    e.register_fn("==", |a: &mut TrackH, b: TrackH| a.0 == b.0);
    e.register_fn("!=", |a: &mut TrackH, b: TrackH| a.0 != b.0);
}

fn for_events(e: &mut Engine, state: &Shared) {
    e.register_get("id", |c: &mut EventH| c.0.clone());
    e.register_get("name", s!(state, |st, c: &mut EventH| -> R<String> { Ok(clip(&st.project, &c.0)?.name.clone()) }));
    e.register_set(
        "name",
        s!(state, |st, c: &mut EventH, v: Dynamic| -> R<()> {
            clip_mut(&mut st.project, &c.0)?.name = text(&v, "the name")?;
            edited(&mut st.project);
            Ok(())
        }),
    );
    e.register_get("start", s!(state, |st, c: &mut EventH| -> R<f64> { Ok(clip(&st.project, &c.0)?.position) }));
    e.register_set("start", s!(state, |st, c: &mut EventH, v: Dynamic| -> R<()> { set_start(st, &c.0, time(&v, "the start")?) }));
    e.register_get("length", s!(state, |st, c: &mut EventH| -> R<f64> { Ok(clip(&st.project, &c.0)?.duration) }));
    e.register_set("length", s!(state, |st, c: &mut EventH, v: Dynamic| -> R<()> { set_length(st, &c.0, num(&v, "the length")?) }));
    e.register_get(
        "end",
        s!(state, |st, c: &mut EventH| -> R<f64> {
            let c = clip(&st.project, &c.0)?;
            Ok(c.position + c.duration)
        }),
    );
    e.register_get("offset", s!(state, |st, c: &mut EventH| -> R<f64> { Ok(clip(&st.project, &c.0)?.in_point) }));
    e.register_set("offset", s!(state, |st, c: &mut EventH, v: Dynamic| -> R<()> { set_offset(st, &c.0, time(&v, "the offset")?) }));
    e.register_get("rate", s!(state, |st, c: &mut EventH| -> R<f64> { Ok(clip(&st.project, &c.0)?.rate) }));
    e.register_get("is_video", s!(state, |st, c: &mut EventH| st.project.find_clip(&c.0).is_some_and(|r| r.is_video)));
    e.register_get("is_audio", s!(state, |st, c: &mut EventH| st.project.find_clip(&c.0).is_some_and(|r| !r.is_video)));
    e.register_get(
        "track",
        s!(state, |st, c: &mut EventH| -> R<TrackH> {
            let Some(r) = st.project.find_clip(&c.0) else { return fail("the event is gone (deleted, or never added)") };
            Ok(TrackH(st.project.timeline.tracks(r.is_video)[r.track_idx].id.clone()))
        }),
    );
    e.register_get(
        "media",
        s!(state, |st, c: &mut EventH| -> R<Dynamic> {
            let c = clip(&st.project, &c.0)?;
            Ok(edit::media_of(&st.project, c).map_or(Dynamic::UNIT, |m| Dynamic::from(MediaH(m.id.clone()))))
        }),
    );
    e.register_get("selected", s!(state, |st, c: &mut EventH| st.selection.contains(&c.0)));
    e.register_set(
        "selected",
        s!(state, |st, c: &mut EventH, v: Dynamic| -> R<()> {
            let on = flag(&v, "selected")?;
            clip(&st.project, &c.0)?;
            if on != st.selection.contains(&c.0) {
                if on {
                    st.selection.push(c.0.clone())
                } else {
                    st.selection.retain(|i| *i != c.0)
                }
                st.selection_changed = true;
            }
            Ok(())
        }),
    );
    for field in ["muted", "locked"] {
        e.register_get(
            field,
            s!(state, |st, c: &mut EventH| -> R<bool> {
                let c = clip(&st.project, &c.0)?;
                Ok(if field == "muted" { c.muted } else { c.locked })
            }),
        );
        e.register_set(
            field,
            s!(state, |st, c: &mut EventH, v: Dynamic| -> R<()> {
                let on = flag(&v, field)?;
                let c = clip_mut(&mut st.project, &c.0)?;
                let b = if field == "muted" { &mut c.muted } else { &mut c.locked };
                if std::mem::replace(b, on) != on {
                    edited(&mut st.project);
                }
                Ok(())
            }),
        );
    }
    for field in ["fade_in", "fade_out"] {
        e.register_get(
            field,
            s!(state, |st, c: &mut EventH| -> R<f64> {
                let c = clip(&st.project, &c.0)?;
                Ok(if field == "fade_in" { c.fade_in } else { c.fade_out })
            }),
        );
        e.register_set(
            field,
            s!(state, |st, c: &mut EventH, v: Dynamic| -> R<()> {
                let len = time(&v, "a fade's length")?;
                let c = clip_mut(&mut st.project, &c.0)?;
                *(if field == "fade_in" { &mut c.fade_in } else { &mut c.fade_out }) = len;
                c.clamp_fades();
                edited(&mut st.project);
                Ok(())
            }),
        );
    }
    e.register_get("gain_db", s!(state, |st, c: &mut EventH| -> R<f64> { Ok(clip(&st.project, &c.0)?.gain_db as f64) }));
    e.register_set(
        "gain_db",
        s!(state, |st, c: &mut EventH, v: Dynamic| -> R<()> {
            let db = num(&v, "the level")?;
            if st.project.find_clip(&c.0).is_some_and(|r| r.is_video) {
                return fail("a video event has no level in dB (audio events only)");
            }
            clip_mut(&mut st.project, &c.0)?.gain_db = db.clamp(-96.0, 24.0) as f32;
            edited(&mut st.project);
            Ok(())
        }),
    );
    e.register_fn("split", s!(state, |st, c: &mut EventH, at: Dynamic| -> R<Dynamic> { split(st, &c.0, time(&at, "the split point")?) }));
    e.register_fn(
        "delete",
        s!(state, |st, c: &mut EventH| -> R<()> {
            free_clip(&mut st.project, &c.0)?;
            edit::delete_clips(&mut st.project, std::slice::from_ref(&c.0));
            st.selection.retain(|i| *i != c.0);
            Ok(())
        }),
    );
    e.register_fn(
        "move_by",
        s!(state, |st, c: &mut EventH, d: Dynamic| -> R<()> {
            let d = num(&d, "the move")?;
            let from = clip(&st.project, &c.0)?.position;
            set_start(st, &c.0, (from + d).max(0.0))
        }),
    );
    e.register_fn("move_to", s!(state, |st, c: &mut EventH, t: TrackH| move_to_track(st, &c.0, &t)));
    e.register_fn(
        "to_string",
        s!(state, |st, c: &mut EventH| match st.project.clip(&c.0) {
            Some(c) => format!("event \"{}\" at {} s ({} s)", c.name, c.position, c.duration),
            None => "deleted event".into(),
        }),
    );
    e.register_fn("==", |a: &mut EventH, b: EventH| a.0 == b.0);
    e.register_fn("!=", |a: &mut EventH, b: EventH| a.0 != b.0);
}

fn for_media(e: &mut Engine, state: &Shared) {
    e.register_get("id", |m: &mut MediaH| m.0.clone());
    e.register_get("name", s!(state, |st, m: &mut MediaH| -> R<String> { Ok(media(&st.project, &m.0)?.name.clone()) }));
    e.register_get("path", s!(state, |st, m: &mut MediaH| -> R<String> { Ok(media(&st.project, &m.0)?.path.display().to_string()) }));
    e.register_get("duration", s!(state, |st, m: &mut MediaH| -> R<f64> { Ok(media(&st.project, &m.0)?.duration) }));
    e.register_get(
        "kind",
        s!(state, |st, m: &mut MediaH| -> R<String> {
            Ok(match media(&st.project, &m.0)?.media_type {
                MediaType::Video => "video",
                MediaType::Audio => "audio",
                MediaType::Image => "image",
                MediaType::Unknown => "unknown",
            }
            .into())
        }),
    );
    e.register_get("has_video", s!(state, |st, m: &mut MediaH| -> R<bool> { Ok(has_video(media(&st.project, &m.0)?)) }));
    e.register_get("has_audio", s!(state, |st, m: &mut MediaH| -> R<bool> { Ok(has_audio(media(&st.project, &m.0)?)) }));
    e.register_get("width", s!(state, |st, m: &mut MediaH| -> R<i64> { Ok(media(&st.project, &m.0)?.width.unwrap_or(0) as i64) }));
    e.register_get("height", s!(state, |st, m: &mut MediaH| -> R<i64> { Ok(media(&st.project, &m.0)?.height.unwrap_or(0) as i64) }));
    e.register_get("frame_rate", s!(state, |st, m: &mut MediaH| -> R<f64> { Ok(media(&st.project, &m.0)?.frame_rate.unwrap_or(0.0)) }));
    e.register_fn(
        "to_string",
        s!(state, |st, m: &mut MediaH| st
            .project
            .media_pool
            .iter()
            .find(|x| x.id == m.0)
            .map_or("removed media".into(), |x| format!("media \"{}\"", x.name))),
    );
    e.register_fn("==", |a: &mut MediaH, b: MediaH| a.0 == b.0);
    e.register_fn("!=", |a: &mut MediaH, b: MediaH| a.0 != b.0);
}

fn for_host(e: &mut Engine, state: &Shared) {
    // `message` lines are shown in a box when the script ends (`print` lines too, in the status bar otherwise).
    e.register_fn(
        "message",
        s!(state, |st, v: Dynamic| {
            st.output.push(v.to_string());
            st.show = true;
        }),
    );
    // `export` is a Rhai keyword.
    e.register_fn("export_as", s!(state, |st, f: &str, path: &str| export(st, f, path)));
    e.register_fn("export_edl", s!(state, |st, path: &str| export(st, "edl", path)));
    e.register_fn(
        "export_subtitles",
        s!(state, |st, path: &str| -> R<i64> {
            let file = resolve(&st.project, path, &["srt", "vtt"]).or_else(|e| host_err("export_subtitles", e))?;
            let host = st.host.clone();
            let n = host.borrow_mut().export_subtitles(&st.project, None, &file).or_else(|e| host_err("export_subtitles", e))?;
            Ok(n as i64)
        }),
    );
    e.register_fn(
        "export_subtitles",
        s!(state, |st, path: &str, track: TrackH| -> R<i64> {
            let Some((true, i)) = st.project.find_track(&track.0) else { return fail("export_subtitles: subtitles come from a video track") };
            let file = resolve(&st.project, path, &["srt", "vtt"]).or_else(|e| host_err("export_subtitles", e))?;
            let host = st.host.clone();
            let n = host.borrow_mut().export_subtitles(&st.project, Some(i), &file).or_else(|e| host_err("export_subtitles", e))?;
            Ok(n as i64)
        }),
    );
    e.register_fn(
        "export_region_subtitles",
        s!(state, |st, path: &str| -> R<i64> {
            let file = resolve(&st.project, path, &["srt", "vtt"]).or_else(|e| host_err("export_region_subtitles", e))?;
            let host = st.host.clone();
            let n = host.borrow_mut().export_region_subtitles(&st.project, &file).or_else(|e| host_err("export_region_subtitles", e))?;
            Ok(n as i64)
        }),
    );
    e.register_fn(
        "insert_subtitles",
        s!(state, |st, path: &str| -> R<i64> {
            let file = resolve(&st.project, path, &["srt", "vtt", "ass", "ssa"]).or_else(|e| host_err("insert_subtitles", e))?;
            if !file.is_file() {
                return fail(format!("insert_subtitles: there is no file {}", file.display()));
            }
            let host = st.host.clone();
            let n = host.borrow_mut().insert_subtitles(&mut st.project, &file).or_else(|e| host_err("insert_subtitles", e))?;
            Ok(n as i64)
        }),
    );
    e.register_fn(
        "insert_region_subtitles",
        s!(state, |st| -> R<i64> {
            let host = st.host.clone();
            let n = host.borrow_mut().insert_region_subtitles(&mut st.project).or_else(|e| host_err("insert_region_subtitles", e))?;
            Ok(n as i64)
        }),
    );
    e.register_fn("render_templates", s!(state, |st| -> Array { st.host.borrow().render_templates().into_iter().map(Dynamic::from).collect() }));
    let render = |st: &mut State, template: &str, path: &str, range: Option<(f64, f64)>| -> R<String> {
        let file = resolve(&st.project, path, &[]).or_else(|e| host_err("render", e))?;
        let range = match range {
            Some((a, b)) if b > a => (a, b),
            Some((a, b)) => return fail(format!("render: the range must end after it starts ({a} to {b})")),
            None if content_end(&st.project) > 0.0 => (0.0, content_end(&st.project)),
            None => return fail("render: the project has no events"),
        };
        let host = st.host.clone();
        let out = host.borrow_mut().render(&st.project, template, &file, range).or_else(|e| host_err("render", e))?;
        Ok(out.display().to_string())
    };
    e.register_fn("render", s!(state, |st, t: &str, path: &str| render(st, t, path, None)));
    e.register_fn(
        "render",
        s!(state, |st, t: &str, path: &str, a: Dynamic, b: Dynamic| -> R<String> {
            let range = (time(&a, "the render's start")?, time(&b, "the render's end")?);
            render(st, t, path, Some(range))
        }),
    );
    e.register_fn(
        "batch_render",
        s!(state, |st, templates: Array, base: &str, mode: &str| -> R<Array> {
            let names = templates.iter().map(|t| text(t, "a template name")).collect::<R<Vec<String>>>()?;
            if names.is_empty() {
                return fail("batch_render: no templates given");
            }
            if !["project", "selection", "regions"].contains(&mode) {
                return fail(format!("batch_render: the mode is \"project\", \"selection\" or \"regions\", not \"{mode}\""));
            }
            let base: PathBuf = resolve(&st.project, base, &[]).or_else(|e| host_err("batch_render", e))?;
            let host = st.host.clone();
            let outs = host.borrow_mut().batch_render(&st.project, &names, &base, mode).or_else(|e| host_err("batch_render", e))?;
            Ok(outs.into_iter().map(|p| Dynamic::from(p.display().to_string())).collect())
        }),
    );
}
