//! R58: VEGAS's event long tail. The Shuffle and Split Trim tools' edits, Options › Slip All Takes, the fade handles'
//! start levels and Reset ASR, sync links, Synchronize by Moving / by Slipping, Add Missing Stream for Selected Event,
//! Expand Track Layers' A/B rows, Track Display Color, the Trimmer's Fit to Fill and what Apply Non-Real-Time Event FX
//! renders and keeps. Each `fn` here is one edit: the caller pushes the project before it to the history when it
//! returns true (or something non-empty).
use super::*;

const EPS: f64 = 1e-9;

// ---- Slip All Takes ----

/// Options › Slip All Takes: after a slip or slip-trim of `clip` (from `orig`), its inactive takes slip by as much as
/// the active take did, so they stay lined up with it (off, VEGAS's default, the active take slips alone).
pub fn slip_takes_along(clip: &mut Clip, orig: &Clip) {
    shift_takes(clip, orig, clip.in_point - orig.in_point);
}

// ---- Fade levels and Reset ASR ----

/// The fade handle menu's Fade In from 6.0 dB / 0 dB / -Inf dB (Fade Out to ...): the level, relative to the event's,
/// the fade-in of event `id` starts at (`is_in`) or its fade-out ends at; None = -Inf dB, the default. Audio events
/// only. False when nothing changes.
pub fn set_fade_level(project: &mut Project, id: &str, is_in: bool, db: Option<f32>) -> bool {
    if project.find_clip(id).is_none_or(|r| r.is_video) {
        return false;
    }
    edit_clips(project, &[id.to_string()], |c| {
        let f = if is_in { &mut c.fade_in_db } else { &mut c.fade_out_db };
        std::mem::replace(f, db) != db
    })
}

/// The gain a fade starts from (fade-in) or ends at (fade-out), linear: 0 for -Inf dB.
pub fn fade_floor(db: Option<f32>) -> f32 {
    db.map_or(0.0, |d| 10f32.powf(d / 20.0))
}

/// The fade handle menu's Reset ASR (attack, sustain, release): event `id` loses its fades (their curves back to
/// Smooth and their levels to -Inf dB) and its level goes back to 0 dB (audio) or full opacity (video). False when it
/// already is so.
pub fn reset_asr(project: &mut Project, id: &str) -> bool {
    let video = project.find_clip(id).is_some_and(|r| r.is_video);
    edit_clips(project, &[id.to_string()], |c| {
        let before = c.clone();
        (c.fade_in, c.fade_out, c.fade_in_curve, c.fade_out_curve) = (0.0, 0.0, Curve::Smooth, Curve::Smooth);
        (c.fade_in_db, c.fade_out_db) = (None, None);
        if video {
            c.set_opacity(1.0);
        } else {
            c.gain_db = 0.0;
        }
        *c != before
    })
}

// ---- Shuffle ----

/// The Shuffle tool: event `id` moves along its track to start near `to`, and the events it passes close up behind it,
/// so the order on the track changes and its gaps stay where they were. Dragged later, the events it passes move back
/// by its length and it lands after the last of them; dragged earlier, they move on by its length and it lands where
/// the first of them started. It passes an event once its dragged edge crosses that event's middle. Its group mates
/// with the same start and length (the other half of an A/V pair) shuffle the same way on their tracks. Nothing moves
/// on a locked track or past a locked event; false when the order stays.
pub fn shuffle(project: &mut Project, id: &str, to: f64) -> bool {
    let Some(c) = project.clip(id).cloned() else { return false };
    let same = |m: &Clip| {
        m.id == id || (c.group.is_some() && m.group == c.group && (m.position - c.position).abs() < EPS && (m.duration - c.duration).abs() < EPS)
    };
    let mut done = false;
    for t in tracks_mut(&mut project.timeline).filter(|t| !t.locked) {
        let ids: Vec<String> = t.clips.iter().filter(|m| same(m) && !m.locked).map(|m| m.id.clone()).collect();
        for m in ids {
            done |= shuffle_track(t, &m, to);
        }
    }
    changed(project, done)
}

fn shuffle_track(t: &mut Track, id: &str, to: f64) -> bool {
    let Some(k) = t.clips.iter().position(|c| c.id == id) else { return false };
    let (p, l) = (t.clips[k].position, t.clips[k].duration);
    let mid = |c: &Clip| c.position + c.duration * 0.5;
    let later = to > p;
    let passed: Vec<usize> = (0..t.clips.len())
        .filter(|&j| j != k)
        .filter(|&j| {
            let c = &t.clips[j];
            if later { c.position >= p + l - EPS && mid(c) < to + l } else { c.position + c.duration <= p + EPS && mid(c) > to }
        })
        .collect();
    if passed.is_empty() || passed.iter().any(|&j| t.clips[j].locked) {
        return false;
    }
    let at = if later {
        let end = passed.iter().map(|&j| t.clips[j].position + t.clips[j].duration).fold(f64::MIN, f64::max);
        passed.iter().for_each(|&j| t.clips[j].position -= l);
        end - l
    } else {
        let start = passed.iter().map(|&j| t.clips[j].position).fold(f64::MAX, f64::min);
        passed.iter().for_each(|&j| t.clips[j].position += l);
        start
    };
    t.clips[k].position = at.max(0.0);
    t.clips.sort_by(|a, b| a.position.total_cmp(&b.position));
    true
}

// ---- Split Trim ----

/// The Split Trim tool: events `ids` (the one clicked, with its group mates) split at `at`; dragged on to `to`, the
/// part on that side is trimmed back to it: earlier, the first part ends at `to`; later, the second part starts at
/// `to` (a gap opens either way, as VEGAS's tool does). `to` == `at` only splits. Locked events and tracks stay; the
/// second parts of a group form a group of their own, as a split makes them. False when nothing was split.
pub fn split_trim(project: &mut Project, ids: &[String], at: f64, to: f64, frame: f64) -> bool {
    let limits: HashMap<String, Option<f64>> = ids.iter().filter_map(|id| Some((id.clone(), media_limit(project, project.clip(id)?)))).collect();
    let mut groups: HashMap<String, String> = HashMap::new();
    let mut done = false;
    for t in tracks_mut(&mut project.timeline).filter(|t| !t.locked) {
        let mut j = 0;
        while j < t.clips.len() {
            let c = &t.clips[j];
            if !c.locked && ids.contains(&c.id) {
                if let Some((mut a, mut b)) = split_clip(c, at) {
                    let limit = limits.get(&c.id).copied().flatten();
                    if to < at - EPS {
                        let o = a.clone();
                        trim_right(&mut a, &o, to, frame, limit);
                    } else if to > at + EPS {
                        let o = b.clone();
                        trim_left(&mut b, &o, to, frame, limit);
                    }
                    b.group = b.group.map(|g| groups.entry(g).or_insert_with(|| uuid::Uuid::new_v4().to_string()).clone());
                    t.clips[j] = a;
                    t.clips.insert(j + 1, b);
                    j += 1;
                    done = true;
                }
            }
            j += 1;
        }
    }
    if done {
        dissolve_lone_groups(&mut project.timeline);
    }
    changed(project, done)
}

// ---- Sync links ----

/// Create Sync Link with Selected Events: the other events of `ids` become sync-linked to `parent` (the event the menu
/// was opened on): moving it moves them by as much (`move_clips`), while each of them still moves on its own. An event
/// linked to another parent is linked to this one instead; an event `parent` is itself linked to (through any chain)
/// stays as it is, so links never loop. False when nothing changes.
pub fn create_sync_link(project: &mut Project, parent: &str, ids: &[String]) -> bool {
    if project.clip(parent).is_none() {
        return false;
    }
    let mut above = HashSet::new();
    let mut cur = project.clip(parent).and_then(|c| c.sync_parent.clone());
    while let Some(a) = cur.filter(|a| above.insert(a.clone())) {
        cur = project.clip(&a).and_then(|c| c.sync_parent.clone());
    }
    let mut done = false;
    for c in tracks_mut(&mut project.timeline).flat_map(|t| &mut t.clips) {
        if c.id != parent && ids.contains(&c.id) && !above.contains(&c.id) && c.sync_parent.as_deref() != Some(parent) {
            c.sync_parent = Some(parent.to_string());
            done = true;
        }
    }
    changed(project, done)
}

/// Remove Sync Link from Selected Events: events `ids` are no longer linked to their parent, nor their children to
/// them. False when none was linked.
pub fn remove_sync_links(project: &mut Project, ids: &[String]) -> bool {
    let mut done = false;
    for c in tracks_mut(&mut project.timeline).flat_map(|t| &mut t.clips) {
        if c.sync_parent.as_ref().is_some_and(|p| ids.contains(&c.id) || ids.contains(p)) {
            c.sync_parent = None;
            done = true;
        }
    }
    changed(project, done)
}

/// The events sync-linked to `ids`, to those, and so on (not `ids` themselves): they move when `ids` move.
pub fn sync_children(project: &Project, ids: &[String]) -> Vec<String> {
    let tl = &project.timeline;
    if !all_clips(tl).any(|c| c.sync_parent.is_some()) {
        return Vec::new();
    }
    let mut seen: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let (mut out, mut frontier): (Vec<String>, Vec<&str>) = (Vec::new(), seen.iter().copied().collect());
    while !frontier.is_empty() {
        let next: Vec<&str> = all_clips(tl)
            .filter(|c| c.sync_parent.as_deref().is_some_and(|p| frontier.contains(&p)) && !seen.contains(c.id.as_str()))
            .map(|c| c.id.as_str())
            .collect();
        seen.extend(next.iter().copied());
        out.extend(next.iter().map(|s| s.to_string()));
        frontier = next;
    }
    out
}

// ---- Synchronize ----

/// The event Synchronize lines event `id` up with: a group mate playing the same media, of the other kind first (the
/// other half of an A/V pair).
pub fn sync_partner(project: &Project, id: &str) -> Option<String> {
    let r = project.find_clip(id)?;
    let c = project.clip(id)?;
    let (g, m) = (c.group.as_ref()?, c.media_id.as_ref()?);
    let mates = |video: bool| {
        project
            .timeline
            .tracks(video)
            .iter()
            .flat_map(|t| &t.clips)
            .find(|x| x.id != id && x.group.as_ref() == Some(g) && x.media_id.as_ref() == Some(m))
    };
    mates(!r.is_video).or_else(|| mates(r.is_video)).map(|x| x.id.clone())
}

/// How far event `id` is out of sync with its partner (`sync_partner`), in seconds of timeline: positive when its
/// media plays late against the partner's. None without a partner, or when either is reversed or their rates differ.
pub fn sync_offset(project: &Project, id: &str) -> Option<f64> {
    let c = project.clip(id)?;
    let f = project.clip(&sync_partner(project, id)?)?;
    if c.reverse || f.reverse || (c.rate - f.rate).abs() > EPS {
        return None;
    }
    // Where the partner shows this event's first frame.
    Some(c.position - (f.position + (c.in_point - f.in_point) / f.rate))
}

/// The event menu's Synchronize › By Moving (`slip` false) or By Slipping: each of events `ids` that is out of sync
/// with its partner moves (or its media slips) so the two play their media in step again; the partner stays. The
/// focus event (the last of `ids`) goes first, and of a pair both selected only one is changed. An event that would
/// move before 0 or slip outside its media stays. False when nothing changes.
pub fn synchronize(project: &mut Project, ids: &[String], slip_media: bool) -> bool {
    let mut seen: Vec<String> = Vec::new();
    let mut done = false;
    for id in ids.iter().rev() {
        let Some(p) = sync_partner(project, id) else { continue };
        if seen.contains(&p) {
            continue;
        }
        seen.push(id.clone());
        let Some(off) = sync_offset(project, id).filter(|o| o.abs() > EPS) else { continue };
        let Some(r) = project.find_clip(id) else { continue };
        let t = &project.timeline.tracks(r.is_video)[r.track_idx];
        let c = &t.clips[r.clip_idx];
        if t.locked || c.locked {
            continue;
        }
        if slip_media {
            let (orig, limit) = (c.clone(), media_limit(project, c));
            let want = orig.in_point + off * orig.rate;
            if want < -EPS || want > max_in(&orig, limit) + EPS {
                continue;
            }
            let c = &mut project.timeline.tracks_mut(r.is_video)[r.track_idx].clips[r.clip_idx];
            slip(c, &orig, -off, limit);
            done = true;
        } else if c.position - off >= -EPS {
            done |= move_clips(project, std::slice::from_ref(id), -off, 0, false);
        }
    }
    changed(project, done)
}

// ---- Add Missing Stream ----

/// Add Missing Stream for Selected Event (VEGAS 23): each of events `ids` whose media has the other kind of stream
/// (sound for a video event, pictures for an audio event) and no event of it grouped with it gets one: the same span
/// of the same media, grouped with it, on the first unlocked track of the other kind with room there (a new track at
/// the end of that kind when none has). The new events' ids.
pub fn add_missing_stream(project: &mut Project, ids: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for id in ids {
        let Some(r) = project.find_clip(id) else { continue };
        let c = project.timeline.tracks(r.is_video)[r.track_idx].clips[r.clip_idx].clone();
        let Some(m) = media_of(project, &c).cloned() else { continue };
        let has = if r.is_video { m.sample_rate.is_some() || m.audio_streams > 0 } else { m.media_type == MediaType::Video };
        let paired = c.group.is_some()
            && project.timeline.tracks(!r.is_video).iter().flat_map(|t| &t.clips).any(|x| x.group == c.group && x.media_id == c.media_id);
        if !has || paired || m.generator.is_some() {
            continue;
        }
        let g = c.group.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let mut e = Clip::from_media(&m, c.position);
        (e.duration, e.in_point, e.rate, e.reverse, e.looping, e.name) = (c.duration, c.in_point, c.rate, c.reverse, c.looping, c.name.clone());
        (e.takes, e.take_no, e.muted, e.group) = (c.takes.clone(), c.take_no, c.muted, Some(g.clone()));
        sync_out(&mut e);
        let tl = &mut project.timeline;
        let free = |t: &Track| {
            !t.locked && !t.clips.iter().any(|x| x.position < e.position + e.duration - EPS && e.position < x.position + x.duration - EPS)
        };
        let i = match tl.tracks(!r.is_video).iter().position(free) {
            Some(i) => i,
            None => {
                tl.add_track(!r.is_video);
                tl.tracks(!r.is_video).len() - 1
            }
        };
        let clips = &mut tl.tracks_mut(!r.is_video)[i].clips;
        out.push(e.id.clone());
        clips.push(e);
        clips.sort_by(|a, b| a.position.total_cmp(&b.position));
        tl.tracks_mut(r.is_video)[r.track_idx].clips[r.clip_idx].group = Some(g);
    }
    changed(project, !out.is_empty());
    out
}

// ---- Expand Track Layers, Track Display Color ----

/// Expand Track Layers: the row each event of a track (in track order) is drawn on: 0 the A row, 1 the B row. An event
/// that overlaps the one before it goes on the other row from that one; every other event on the A row.
pub fn layers(clips: &[Clip]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(clips.len());
    for (j, c) in clips.iter().enumerate() {
        let over = j > 0 && clips[j - 1].position + clips[j - 1].duration > c.position + EPS;
        out.push(if over { 1 - out[j - 1] } else { 0 });
    }
    out
}

/// The video track header's Expand Track Layers: on or off for track `id`. False for an audio track.
pub fn toggle_expanded(project: &mut Project, id: &str) -> bool {
    let Some(t) = project.timeline.video_tracks.iter_mut().find(|t| t.id == id) else { return false };
    t.expanded = !t.expanded;
    changed(project, true)
}

/// Track Display Color: tracks `ids` take `color` (None: the colour of their number again). False when unchanged.
pub fn set_track_color(project: &mut Project, ids: &[String], color: Option<TrackColor>) -> bool {
    let mut done = false;
    for t in tracks_mut(&mut project.timeline).filter(|t| ids.contains(&t.id)) {
        done |= std::mem::replace(&mut t.color, color) != color;
    }
    changed(project, done)
}

// ---- Fit to Fill ----

/// The Trimmer's Fit to Fill: events `ids` (the ones just added from the Trimmer) play their whole source span in
/// `len` seconds: their rate changes (within 0.25x to 4x, so a span that needs more ends short of, or past, `len`); a
/// still image just takes the length. False when nothing changes.
pub fn fit_to_fill(project: &mut Project, ids: &[String], len: f64) -> bool {
    if len <= EPS {
        return false;
    }
    let stills: Vec<String> = ids
        .iter()
        .filter(|id| project.clip(id).and_then(|c| media_of(project, c)).is_some_and(|m| m.media_type == MediaType::Image))
        .cloned()
        .collect();
    edit_clips(project, ids, |c| {
        let before = (c.duration, c.rate);
        if stills.contains(&c.id) {
            c.duration = len;
            c.clamp_fades();
            sync_out(c);
        } else {
            apply_rate(c, c.duration * c.rate / len);
        }
        (c.duration, c.rate) != before
    })
}

// ---- Apply Non-Real-Time Event FX ----

/// What Apply Non-Real-Time Event FX renders for audio event `id`: a copy of the project holding that event alone, on
/// one plain audio track (no track FX, sends or busses, no master FX, unity levels, a stereo master), playing the
/// source span of its active take at rate 1 from time 0 through its Audio Event FX. Its fades, level, envelopes,
/// Normalize, pitch, reverse and channel switches are left out: they stay on the event and apply to the new take as
/// they did to the old one. FX keyframes are event-relative, so on an event with a rate other than 1 their times are
/// scaled by the rate: a key 2 s into a 2x event lands 4 s into the rate-1 copy, where the same sound plays. With the
/// render range. None unless it is an unlocked audio event with media and an enabled FX.
pub fn nrt_fx_snapshot(project: &Project, id: &str) -> Option<(Project, (f64, f64))> {
    let r = project.find_clip(id).filter(|r| !r.is_video)?;
    let t = &project.timeline.audio_tracks[r.track_idx];
    let c = &t.clips[r.clip_idx];
    if t.locked || c.locked || c.media_id.is_none() || !c.fx.iter().any(|f| f.enabled) {
        return None;
    }
    let mut e = c.clone();
    (e.position, e.duration, e.rate, e.reverse, e.pitch_cents) = (0.0, c.duration * c.rate, 1.0, false, 0.0);
    (e.fade_in, e.fade_out, e.fade_in_db, e.fade_out_db, e.gain_db) = (0.0, 0.0, None, None, 0.0);
    (e.normalize, e.auto_normalize, e.normalized, e.channels, e.invert, e.muted) = (false, false, None, ChannelMap::Both, false, false);
    (e.envelopes, e.transition, e.transition_out, e.sync_parent) = (Vec::new(), None, None, None);
    if c.rate > 0.0 && c.rate != 1.0 {
        for k in e.fx.iter_mut().flat_map(|f| f.params.values_mut()).flat_map(|kf| kf.keys.iter_mut()) {
            k.t *= c.rate;
        }
    }
    sync_out(&mut e);
    let mut q = project.clone();
    let mut track = Track::new("Non-Real-Time Event FX", TrackKind::Audio);
    track.fx.clear();
    track.clips.push(e);
    let tl = &mut q.timeline;
    (tl.video_tracks, tl.audio_tracks, tl.track_groups) = (Vec::new(), vec![track], Vec::new());
    (tl.master, tl.audio, tl.audio_follows_velocity) = (MasterBus::default(), AudioSettings::default(), false);
    q.settings.layout = BusMode::Stereo;
    let len = c.duration * c.rate;
    Some((q, (0.0, len)))
}

/// Apply Non-Real-Time Event FX, once rendered: media `media_id` (the rendered file, in the media pool) becomes event
/// `id`'s active take from its start (the old take stays as an inactive one) and the event's FX are bypassed, as
/// their sound is in the file now. False when the event or the media is gone or locked.
pub fn apply_nrt_take(project: &mut Project, id: &str, media_id: &str) -> bool {
    let Some(m) = project.media_pool.iter().find(|m| m.id == media_id).cloned() else { return false };
    edit_clips(project, &[id.to_string()], |c| {
        add_as_take(c, &m, 0.0);
        c.fx.iter_mut().for_each(|f| f.enabled = false);
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: f64 = 1.0 / 30.0;

    fn project_with(clips: &[(&str, f64, f64)]) -> (Project, Vec<String>) {
        let mut p = Project::new("t");
        let ids = clips
            .iter()
            .map(|&(name, pos, dur)| {
                let c = Clip::new(name, pos, dur);
                let id = c.id.clone();
                p.timeline.video_tracks[0].clips.push(c);
                id
            })
            .collect();
        (p, ids)
    }

    fn order(p: &Project) -> Vec<(String, f64)> {
        p.timeline.video_tracks[0].clips.iter().map(|c| (c.name.clone(), c.position)).collect()
    }

    fn named(v: &[(&str, f64)]) -> Vec<(String, f64)> {
        v.iter().map(|(n, t)| (n.to_string(), *t)).collect()
    }

    /// Slip All Takes: the inactive takes slip with the active one; without it they stay.
    #[test]
    fn slip_all_takes_slips_every_take() {
        let mut c = Clip::new("c", 0.0, 4.0);
        c.in_point = 2.0;
        c.takes = vec![Take { media_id: "m2".into(), in_point: 5.0, name: "B".into() }];
        let o = c.clone();
        slip(&mut c, &o, -1.0, None); // the media moves left: a later frame shows
        assert_eq!((c.in_point, c.takes[0].in_point), (3.0, 5.0), "off: the active take alone");
        slip_takes_along(&mut c, &o);
        assert_eq!(c.takes[0].in_point, 6.0, "on: every take by as much");
        let mut s = o.clone();
        slip_trim_right(&mut s, &o, 3.0, F, None);
        slip_takes_along(&mut s, &o);
        assert_eq!((s.in_point, s.takes[0].in_point), (3.0, 6.0), "a slip-trim of the right edge slips them too");
    }

    /// Fade In from 6 / 0 / -Inf dB set the fade's floor on audio events; Reset ASR clears fades and level.
    #[test]
    fn fade_levels_and_reset_asr() {
        let mut p = Project::new("t");
        let mut a = Clip::new("a", 0.0, 4.0);
        (a.fade_in, a.fade_out, a.gain_db, a.fade_in_curve) = (1.0, 0.5, -6.0, Curve::Fast);
        let id = a.id.clone();
        p.timeline.audio_tracks[0].clips.push(a);
        assert!(set_fade_level(&mut p, &id, true, Some(6.0)));
        assert!(!set_fade_level(&mut p, &id, true, Some(6.0)), "unchanged: no undo step");
        assert!(set_fade_level(&mut p, &id, false, Some(0.0)));
        let c = p.clip(&id).unwrap();
        assert_eq!((c.fade_in_db, c.fade_out_db), (Some(6.0), Some(0.0)));
        assert!((fade_floor(Some(6.0)) - 1.995).abs() < 1e-3 && fade_floor(Some(0.0)) == 1.0 && fade_floor(None) == 0.0);
        assert!(reset_asr(&mut p, &id));
        let c = p.clip(&id).unwrap();
        assert_eq!((c.fade_in, c.fade_out, c.gain_db, c.fade_in_curve, c.fade_in_db, c.fade_out_db), (0.0, 0.0, 0.0, Curve::Smooth, None, None));
        assert!(!reset_asr(&mut p, &id));
        // Video: no dB levels; Reset ASR brings the opacity back.
        let (mut p, ids) = project_with(&[("v", 0.0, 4.0)]);
        assert!(!set_fade_level(&mut p, &ids[0], true, Some(0.0)));
        p.timeline.video_tracks[0].clips[0].set_opacity(0.5);
        assert!(reset_asr(&mut p, &ids[0]) && p.clip(&ids[0]).unwrap().opacity() == 1.0);
    }

    /// Shuffle: an event dragged past others swaps places with them, gaps staying put; its A/V mate goes along.
    #[test]
    fn shuffle_reorders_the_track() {
        let (mut p, ids) = project_with(&[("a", 0.0, 2.0), ("b", 2.0, 3.0), ("c", 5.0, 1.0), ("d", 8.0, 1.0)]);
        // a's end (2 -> to + 2) has to pass b's middle (3.5): to 1.0 is not enough.
        assert!(!shuffle(&mut p, &ids[0], 1.0));
        assert!(shuffle(&mut p, &ids[0], 2.0));
        assert_eq!(order(&p), named(&[("b", 0.0), ("a", 3.0), ("c", 5.0), ("d", 8.0)]));
        // c dragged before b: b and a move on by c's length, c takes b's place.
        assert!(shuffle(&mut p, &ids[2], 0.0));
        assert_eq!(order(&p), named(&[("c", 0.0), ("b", 1.0), ("a", 4.0), ("d", 8.0)]));
        // A locked event in the way refuses the shuffle.
        p.timeline.video_tracks[0].clips[1].locked = true;
        assert!(!shuffle(&mut p, &ids[2], 3.0));
        // A/V pair: the audio half shuffles the same way.
        let (mut p, ids) = project_with(&[("a", 0.0, 2.0), ("b", 2.0, 2.0)]);
        let mut sound = Clip::new("a sound", 0.0, 2.0);
        (sound.group, p.timeline.video_tracks[0].clips[0].group) = (Some("g".into()), Some("g".into()));
        p.timeline.audio_tracks[0].clips = vec![sound, Clip::new("b sound", 2.0, 2.0)];
        assert!(shuffle(&mut p, &ids[0], 2.0));
        let audio: Vec<(String, f64)> = p.timeline.audio_tracks[0].clips.iter().map(|c| (c.name.clone(), c.position)).collect();
        assert_eq!(audio, named(&[("b sound", 0.0), ("a sound", 2.0)]));
    }

    /// Split Trim: a click splits; a drag left trims the first part's end back, a drag right the second part's start.
    #[test]
    fn split_trim_splits_and_trims_the_dragged_side() {
        let (mut p, ids) = project_with(&[("a", 0.0, 6.0)]);
        assert!(split_trim(&mut p, &ids, 3.0, 3.0, F));
        assert_eq!(order(&p), named(&[("a", 0.0), ("a", 3.0)]));
        let (mut p, ids) = project_with(&[("a", 0.0, 6.0)]);
        assert!(split_trim(&mut p, &ids, 3.0, 2.0, F));
        let cl = &p.timeline.video_tracks[0].clips;
        assert_eq!((cl[0].duration, cl[1].position, cl[1].in_point), (2.0, 3.0, 3.0), "earlier: the first part ends at 2");
        let (mut p, ids) = project_with(&[("a", 0.0, 6.0)]);
        assert!(split_trim(&mut p, &ids, 3.0, 4.5, F));
        let cl = &p.timeline.video_tracks[0].clips;
        assert_eq!((cl[0].duration, cl[1].position, cl[1].in_point, cl[1].duration), (3.0, 4.5, 4.5, 1.5), "later: the second starts at 4.5");
        // Outside the event: nothing to split.
        assert!(!split_trim(&mut p, &ids, 9.0, 9.0, F));
    }

    /// Sync links: moving the parent moves its children (and theirs); a child moves alone; links never loop; Remove
    /// unlinks both ways; links survive a save.
    #[test]
    fn sync_links_move_children_with_their_parent() {
        let (mut p, ids) = project_with(&[("parent", 0.0, 2.0), ("child", 4.0, 1.0)]);
        let grand = Clip::new("grandchild", 1.0, 1.0);
        let gid = grand.id.clone();
        p.timeline.audio_tracks[0].clips.push(grand);
        assert!(create_sync_link(&mut p, &ids[0], &ids));
        assert!(create_sync_link(&mut p, &ids[1], &[ids[1].clone(), gid.clone()]));
        assert!(!create_sync_link(&mut p, &gid, &[ids[0].clone(), gid.clone()]), "the parent's own parents stay: no loop");
        assert_eq!(sync_children(&p, &ids[..1]), [ids[1].clone(), gid.clone()]);
        assert!(move_clips(&mut p, &ids[..1], 3.0, 0, false));
        let at = |p: &Project, id: &str| p.clip(id).unwrap().position;
        assert_eq!((at(&p, &ids[0]), at(&p, &ids[1]), at(&p, &gid)), (3.0, 7.0, 4.0));
        // Moved back past 0, everyone stops together where the earliest of them reaches 0.
        assert!(move_clips(&mut p, &ids[..1], -10.0, 0, false));
        assert_eq!((at(&p, &ids[0]), at(&p, &ids[1]), at(&p, &gid)), (0.0, 4.0, 1.0));
        // The child alone (with its own child): the parent stays.
        assert!(move_clips(&mut p, &ids[1..2], 1.0, 0, false));
        assert_eq!((at(&p, &ids[0]), at(&p, &ids[1]), at(&p, &gid)), (0.0, 5.0, 2.0));
        let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.clip(&ids[1]).unwrap().sync_parent.as_deref(), Some(ids[0].as_str()));
        assert!(remove_sync_links(&mut p, &ids[1..2]));
        assert!(sync_children(&p, &ids[..1]).is_empty() && p.clip(&gid).unwrap().sync_parent.is_none());
        assert!(!remove_sync_links(&mut p, &ids[1..2]));
        // A copy pasted alone is not linked; pasted with its parent, it is linked to the parent's copy.
        create_sync_link(&mut p, &ids[0], &ids);
        let copied = copy_clips(&p, &ids);
        let both = paste_clips(&mut p, &copied, 20.0, None);
        assert_eq!(p.clip(&both[1]).unwrap().sync_parent.as_deref(), Some(both[0].as_str()));
        let copied = copy_clips(&p, &ids[1..2]);
        let alone = paste_clips(&mut p, &copied, 30.0, None);
        assert!(p.clip(&alone[0]).unwrap().sync_parent.is_none());
    }

    /// Synchronize by Moving puts an out-of-sync event back in step with its A/V partner; by Slipping its media slips.
    #[test]
    fn synchronize_by_moving_and_by_slipping() {
        let mut p = Project::new("t");
        let m = MediaItem {
            id: "m".into(),
            name: "m".into(),
            duration: 20.0,
            media_type: MediaType::Video,
            sample_rate: Some(48000),
            ..Default::default()
        };
        p.media_pool.push(m.clone());
        let mut v = Clip::from_media(&m, 2.0);
        (v.duration, v.in_point, v.group) = (4.0, 1.0, Some("g".into()));
        let mut a = v.clone();
        a.id = "a".into();
        // The audio was nudged 0.5 s late.
        a.position = 2.5;
        let vid = v.id.clone();
        p.timeline.video_tracks[0].clips.push(v);
        p.timeline.audio_tracks[0].clips.push(a);
        assert_eq!(sync_partner(&p, "a").as_deref(), Some(vid.as_str()));
        assert!((sync_offset(&p, "a").unwrap() - 0.5).abs() < 1e-9 && (sync_offset(&p, &vid).unwrap() + 0.5).abs() < 1e-9);
        let mut q = p.clone();
        assert!(synchronize(&mut q, &["a".into()], false));
        assert_eq!((q.clip("a").unwrap().position, q.clip(&vid).unwrap().position), (2.0, 2.0));
        assert!(sync_offset(&q, "a").unwrap().abs() < 1e-9 && !synchronize(&mut q, &["a".into()], false), "in sync: nothing to do");
        assert!(synchronize(&mut p, &["a".into(), vid.clone()], true), "both selected: the focus (video) slips");
        let (a, v) = (p.clip("a").unwrap(), p.clip(&vid).unwrap());
        assert_eq!((a.position, a.in_point, v.position, v.in_point), (2.5, 1.0, 2.0, 0.5));
        assert!(sync_offset(&p, &vid).unwrap().abs() < 1e-9);
        // 0.5 s early from its media's start: slipping would need an in point before 0, so it stays; moving works.
        let mut q = p.clone();
        (q.timeline.audio_tracks[0].clips[0].position, q.timeline.audio_tracks[0].clips[0].in_point) = (1.0, 0.0);
        assert!((sync_offset(&q, "a").unwrap() + 0.5).abs() < 1e-9);
        assert!(!synchronize(&mut q, &["a".into()], true));
        assert!(synchronize(&mut q, &["a".into()], false) && q.clip("a").unwrap().position == 1.5);
    }

    /// Add Missing Stream: a video event of a file with sound gets its audio event, grouped, on a free audio track.
    #[test]
    fn add_missing_stream_adds_the_other_half() {
        let mut p = Project::new("t");
        let m = MediaItem {
            id: "m".into(),
            name: "clip".into(),
            duration: 20.0,
            media_type: MediaType::Video,
            sample_rate: Some(48000),
            ..Default::default()
        };
        let still = MediaItem { id: "s".into(), name: "still".into(), duration: 5.0, media_type: MediaType::Image, ..Default::default() };
        p.media_pool.extend([m.clone(), still.clone()]);
        let mut v = Clip::from_media(&m, 3.0);
        (v.duration, v.in_point) = (4.0, 2.0);
        let vid = v.id.clone();
        let s = Clip::from_media(&still, 8.0);
        let sid = s.id.clone();
        p.timeline.video_tracks[0].clips = vec![v, s];
        p.timeline.audio_tracks[0].clips.push(Clip::new("busy", 0.0, 5.0));
        let ids = add_missing_stream(&mut p, &[vid.clone(), sid]);
        assert_eq!(ids.len(), 1, "a still has no sound");
        assert_eq!(p.timeline.audio_tracks.len(), 2, "the first audio track is busy there: a new one");
        let a = p.clip(&ids[0]).unwrap();
        assert_eq!((a.position, a.duration, a.in_point, a.media_id.as_deref()), (3.0, 4.0, 2.0, Some("m")));
        assert!(a.group.is_some() && a.group == p.clip(&vid).unwrap().group);
        assert!(add_missing_stream(&mut p, std::slice::from_ref(&vid)).is_empty(), "nothing missing any more");
        // An audio event of that file gets a video event.
        let mut q = Project::new("t");
        q.media_pool.push(m.clone());
        let a = Clip::from_media(&m, 1.0);
        let aid = a.id.clone();
        q.timeline.audio_tracks[0].clips.push(a);
        let ids = add_missing_stream(&mut q, &[aid]);
        assert_eq!((ids.len(), q.timeline.video_tracks.len()), (1, 1));
        assert_eq!(q.timeline.video_tracks[0].clips[0].position, 1.0);
    }

    /// Expand Track Layers' rows; Track Display Color; both kept in the project.
    #[test]
    fn layers_and_track_colors() {
        let (mut p, _) = project_with(&[("a", 0.0, 3.0), ("b", 2.0, 3.0), ("c", 4.0, 2.0), ("d", 7.0, 1.0)]);
        assert_eq!(layers(&p.timeline.video_tracks[0].clips), [0, 1, 0, 0]);
        let id = p.timeline.video_tracks[0].id.clone();
        assert!(toggle_expanded(&mut p, &id) && p.timeline.video_tracks[0].expanded);
        let aid = p.timeline.audio_tracks[0].id.clone();
        assert!(!toggle_expanded(&mut p, &aid), "audio tracks have no layers");
        assert!(set_track_color(&mut p, &[id.clone(), aid.clone()], Some(TrackColor::Custom([1, 2, 3]))));
        assert!(!set_track_color(&mut p, std::slice::from_ref(&id), Some(TrackColor::Custom([1, 2, 3]))));
        assert!(set_track_color(&mut p, std::slice::from_ref(&aid), Some(TrackColor::Palette(2))));
        let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(back.timeline.video_tracks[0].expanded);
        assert_eq!(
            (back.timeline.video_tracks[0].color, back.timeline.audio_tracks[0].color),
            (Some(TrackColor::Custom([1, 2, 3])), Some(TrackColor::Palette(2)))
        );
    }

    /// Fit to Fill: the source span plays in the time selection's length.
    #[test]
    fn fit_to_fill_changes_the_rate() {
        let (mut p, ids) = project_with(&[("a", 1.0, 4.0)]);
        assert!(fit_to_fill(&mut p, &ids, 2.0));
        let c = p.clip(&ids[0]).unwrap();
        assert_eq!((c.duration, c.rate, c.out_point), (2.0, 2.0, 4.0));
        assert!(!fit_to_fill(&mut p, &ids, 2.0));
        assert!(fit_to_fill(&mut p, &ids, 100.0));
        assert_eq!(p.clip(&ids[0]).unwrap().rate, MIN_RATE, "within VEGAS's 0.25x");
    }

    /// Apply Non-Real-Time Event FX: the snapshot holds the event alone with its FX, at rate 1 from 0; the rendered
    /// file becomes its active take and its FX are bypassed.
    #[test]
    fn nrt_fx_snapshot_and_new_take() {
        let mut p = Project::new("t");
        let m = MediaItem {
            id: "m".into(),
            name: "voice".into(),
            duration: 20.0,
            media_type: MediaType::Audio,
            sample_rate: Some(48000),
            ..Default::default()
        };
        p.media_pool.push(m.clone());
        let mut c = Clip::from_media(&m, 5.0);
        (c.duration, c.in_point, c.rate, c.gain_db, c.fade_in) = (4.0, 2.0, 0.5, -6.0, 1.0);
        c.fx = vec![Fx {
            id: "fx".into(),
            plugin: "milan.afx.eq".into(),
            enabled: true,
            params: [("gain".to_string(), Keyframes { keys: vec![Keyframe { t: 3.0, v: 1.0, curve: Curve::Linear }] })].into(),
            text: Default::default(),
            auto: Default::default(),
            blob: Default::default(),
        }];
        let id = c.id.clone();
        p.timeline.audio_tracks[0].clips.push(c);
        p.timeline.audio_tracks.push(Track::new("other", TrackKind::Audio));
        p.timeline.audio_tracks[1].clips.push(Clip::new("other", 0.0, 9.0));
        p.timeline.master.gain = [0.5, 0.5];
        let (q, range) = nrt_fx_snapshot(&p, &id).unwrap();
        assert_eq!(range, (0.0, 2.0), "the source span: 4 s at half speed");
        assert!(q.timeline.video_tracks.is_empty() && q.timeline.audio_tracks.len() == 1 && q.timeline.audio_tracks[0].fx.is_empty());
        let e = &q.timeline.audio_tracks[0].clips[0];
        assert_eq!((e.position, e.duration, e.in_point, e.rate, e.gain_db, e.fade_in), (0.0, 2.0, 2.0, 1.0, 0.0, 0.0));
        assert!(e.fx[0].enabled && q.timeline.master.gain == [1.0, 1.0]);
        assert_eq!(e.fx[0].params["gain"].keys[0].t, 1.5, "a key 3 s into a half-speed event is 1.5 s into its source");
        // Nothing to apply: no enabled FX, a video event.
        let mut none = p.clone();
        none.timeline.audio_tracks[0].clips[0].fx[0].enabled = false;
        assert!(nrt_fx_snapshot(&none, &id).is_none());
        let rendered = MediaItem { id: "r".into(), name: "voice FX".into(), duration: 2.0, media_type: MediaType::Audio, ..Default::default() };
        p.media_pool.push(rendered);
        assert!(apply_nrt_take(&mut p, &id, "r"));
        let c = p.clip(&id).unwrap();
        assert_eq!((c.media_id.as_deref(), c.in_point, c.takes[0].media_id.as_str(), c.takes[0].in_point), (Some("r"), 0.0, "m", 2.0));
        assert!(!c.fx[0].enabled && c.rate == 0.5 && c.position == 5.0);
        assert!(!apply_nrt_take(&mut p, &id, "missing"));
    }
}
