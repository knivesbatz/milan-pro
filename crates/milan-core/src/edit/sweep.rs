//! The second not-built sweep (2026-12-01, branch `wip-notbuilt2`): edits for VEGAS behaviour that section 8 of
//! `docs/REMAINING.md` had left as large or low value. Edge-trimming mode's numpad trim variants (R2), dragging a
//! track group by its header (R5), the sync link mark's roles (R58), Snap Offset (R16a) and bus Solo (R8b). Each `fn`
//! that edits is one edit: the caller pushes the project before it to the history when it returns true.
use super::*;

// ---- R2: edge-trimming mode's numpad trims ----

/// How edge-trimming mode's keys move the selected edge: Num 1 / 3 / 4 / 6 trim it; with Ctrl they time-stretch the
/// event (as a Ctrl+drag of the edge), with Alt they slip-trim it (as an Alt+drag) and with Ctrl+Alt they roll the
/// edit point with the event beside it (as a Ctrl+Alt+drag), the assumption being that VEGAS's numpad variants follow
/// its mouse modifiers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EdgeTrimKind {
    Trim,
    Stretch,
    Slip,
    Roll,
}

/// Move the `end` (else start) edge of event `id` by `d` seconds the `kind` way. A roll without an event meeting the
/// edge on its track trims, as the drag does. False when nothing changed (a locked event or track, a limit reached).
pub fn trim_edge_as(project: &mut Project, id: &str, end: bool, d: f64, kind: EdgeTrimKind) -> bool {
    let frame = 1.0 / exact_fps(project.settings.frame_rate.max(1.0));
    let (Some(r), Some(orig)) = (project.find_clip(id), project.clip(id).cloned()) else { return false };
    let edge = if end { orig.position + orig.duration } else { orig.position } + d;
    let limit = media_limit(project, &orig);
    let other = (kind == EdgeTrimKind::Roll).then(|| adjacent(project, id, end, frame * 0.5)).flatten();
    let other = other.and_then(|o| Some((project.find_clip(&o)?, project.clip(&o)?.clone())));
    if let Some((ro, oo)) = other {
        let lo = media_limit(project, &oo);
        if oo.locked || ro.track_idx != r.track_idx {
            return false;
        }
        let Some(track) = unlocked_track(project, &r) else { return false };
        // a: the earlier event, b: the later one; b starts where the edit point goes.
        let (ia, ib) = if end { (r.clip_idx, ro.clip_idx) } else { (ro.clip_idx, r.clip_idx) };
        let ((oa, la), (ob, lb)) = if end { ((&orig, limit), (&oo, lo)) } else { ((&oo, lo), (&orig, limit)) };
        let start = ob.position + d;
        let (mut a, mut b) = (track.clips[ia].clone(), track.clips[ib].clone());
        roll(&mut a, oa, la, &mut b, ob, lb, start, frame);
        let done = (a.position, a.duration, b.position, b.duration) != (oa.position, oa.duration, ob.position, ob.duration);
        (track.clips[ia], track.clips[ib]) = (a, b);
        track.clips.sort_by(|x, y| x.position.total_cmp(&y.position));
        return changed(project, done);
    }
    let Some(track) = unlocked_track(project, &r) else { return false };
    let c = &mut track.clips[r.clip_idx];
    match (kind, end) {
        (EdgeTrimKind::Stretch, _) => stretch(c, &orig, edge, !end, frame),
        (EdgeTrimKind::Slip, true) => slip_trim_right(c, &orig, edge, frame, limit),
        (EdgeTrimKind::Slip, false) => slip_trim_left(c, &orig, edge, frame, limit),
        (_, true) => trim_right(c, &orig, edge, frame, limit),
        (_, false) => trim_left(c, &orig, edge, frame, limit),
    }
    let done = (c.position, c.duration, c.in_point, c.rate) != (orig.position, orig.duration, orig.in_point, orig.rate);
    track.clips.sort_by(|a, b| a.position.total_cmp(&b.position));
    changed(project, done)
}

// ---- R4a: the time stretch / pitch shift method ----

/// The pitch change (cents) audio event `c` is decoded with: its Pitch change, plus with Method None (resample) the
/// pitch its playback rate gives a tape (an octave per doubling), so FFmpeg's asetrate plays it that much higher at
/// the same speed. An event with a Velocity envelope is varispeed already (R4b), so its rate adds nothing.
pub fn played_pitch(c: &Clip) -> f32 {
    let tape = c.stretch == StretchMethod::Resample && c.rate > 0.0 && crate::velocity::of(c).is_none();
    c.pitch_cents + if tape { (1200.0 * c.rate.log2()) as f32 } else { 0.0 }
}

// ---- R58: the sync link mark ----

/// What the sync link mark on an event shows: it moves its sync-linked children (Parent), or it is linked to a parent
/// (Child; also for an event in the middle of a chain, which moves with its parent).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SyncLinkMark {
    Parent,
    Child,
}

/// The sync link marks of the project's events, by id: events linked to an event that exists, and the events they are
/// linked to. Empty without sync links.
pub fn sync_link_marks(project: &Project) -> HashMap<String, SyncLinkMark> {
    let tl = &project.timeline;
    let all = || tl.video_tracks.iter().chain(&tl.audio_tracks).flat_map(|t| &t.clips);
    let mut out = HashMap::new();
    if all().all(|c| c.sync_parent.is_none()) {
        return out;
    }
    let ids: HashSet<&str> = all().map(|c| c.id.as_str()).collect();
    for c in all() {
        if let Some(p) = c.sync_parent.as_deref().filter(|p| ids.contains(p)) {
            out.insert(c.id.clone(), SyncLinkMark::Child);
            out.entry(p.to_string()).or_insert(SyncLinkMark::Parent);
        }
    }
    out
}

// ---- R16a: Snap Offset ----

/// The snap offset of event `c` (Edit Details › Snap Offset) when it lies inside the event: seconds from its start.
pub fn snap_offset(c: &Clip) -> Option<f64> {
    (c.snap_offset > 1e-9 && c.snap_offset < c.duration - 1e-9).then_some(c.snap_offset)
}

// ---- R8b: bus Solo ----

/// The busses `out` reaches on its way to the master: `out`'s bus, the bus that one goes to, and so on (a loop a
/// hand-edited project has is cut).
fn bus_path<'a>(audio: &'a AudioSettings, out: &'a Out) -> Vec<&'a str> {
    let mut path: Vec<&str> = Vec::new();
    let mut at = out;
    while let Out::Bus(id) = at {
        let Some(b) = audio.buses.iter().chain(&audio.fx).find(|b| b.id == *id).filter(|_| !path.contains(&id.as_str())) else { break };
        path.push(b.id.as_str());
        at = &b.out;
    }
    path
}

/// What a bus Solo silences (VEGAS's solo on a bus strip; assumption: it works as a track's Solo does, among the
/// busses): while any bus or assignable FX chain is soloed, the master hears only what passes through a soloed one. A
/// bus or chain plays when it is soloed, feeds a soloed one, or is fed by one (it carries the soloed sound on); a
/// track's own output plays when it goes through a soloed bus. Returns (the busses and chains silenced, by id, and
/// whether a track going to `out` is), as a closure over `out`. Nothing is silenced without a soloed bus.
pub fn bus_solo_silences(audio: &AudioSettings) -> (HashSet<String>, impl Fn(&Out) -> bool + '_) {
    let soloed: Vec<&Bus> = audio.buses.iter().chain(&audio.fx).filter(|b| b.solo).collect();
    let any = !soloed.is_empty();
    let solo_on = move |path: &[&str]| path.iter().any(|id| audio.bus(id).is_some_and(|b| b.solo));
    // The busses downstream of a soloed one carry its sound on.
    let carried: HashSet<&str> = soloed.iter().flat_map(|b| bus_path(audio, &b.out)).collect();
    let mut silenced = HashSet::new();
    if any {
        for b in audio.buses.iter().chain(&audio.fx) {
            let own = Out::Bus(b.id.clone());
            if !solo_on(&bus_path(audio, &own)) && !carried.contains(b.id.as_str()) {
                silenced.insert(b.id.clone());
            }
        }
    }
    (silenced, move |out: &Out| any && !solo_on(&bus_path(audio, out)))
}

// ---- R5: dragging a track group by its header ----

/// A drag of track group `group` by its header over the tracks of kind `is_video` (a group holding video and audio
/// tracks has a header above each run): the group's tracks of that kind move, in their order, as one block to before
/// track `to` of that kind (the count of them: after the last). The rule for groups spanning both kinds: the run
/// of the other kind stays where it is (Milan Pro keeps every video track above every audio track, so the two runs
/// cannot move as one), and a gap inside another group's run moves to that run's nearer end, so the drop never splits
/// a group. False when nothing moves.
pub fn move_track_group(project: &mut Project, group: &str, is_video: bool, to: usize) -> bool {
    let tl = &project.timeline;
    let Some(g) = tl.track_groups.iter().find(|g| g.id == group) else { return false };
    let order: Vec<String> = tl.tracks(is_video).iter().map(|t| t.id.clone()).collect();
    let ids: Vec<String> = order.iter().filter(|id| g.tracks.contains(id)).cloned().collect();
    if ids.is_empty() {
        return false;
    }
    let mut to = to.min(order.len());
    for other in tl.track_groups.iter().filter(|o| o.id != group) {
        let at: Vec<usize> = order.iter().enumerate().filter(|(_, id)| other.tracks.contains(id)).map(|(k, _)| k).collect();
        if let (Some(&lo), Some(&hi)) = (at.first(), at.last()) {
            if lo < to && to <= hi {
                to = if to - lo <= hi + 1 - to { lo } else { hi + 1 };
            }
        }
    }
    move_tracks(project, is_video, &ids, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two 4 s events on one video track meeting at 4 s, on 10 s of media each.
    fn two() -> (Project, String, String) {
        let mut p = Project::new("t");
        p.settings.frame_rate = 25.0;
        p.media_pool.push(MediaItem {
            id: "m".into(),
            path: "C:/m/m.mp4".into(),
            media_type: MediaType::Video,
            duration: 10.0,
            ..Default::default()
        });
        let mut a = Clip::new("a", 0.0, 4.0);
        let mut b = Clip::new("b", 4.0, 4.0);
        (a.media_id, b.media_id, a.in_point, b.in_point) = (Some("m".into()), Some("m".into()), 1.0, 2.0);
        let ids = (a.id.clone(), b.id.clone());
        p.timeline.video_tracks[0].clips = vec![a, b];
        (p, ids.0, ids.1)
    }

    /// R4a: Method None (resample) adds the rate's tape pitch to the Pitch change; the time stretch keeps the pitch; a
    /// Velocity envelope is varispeed either way. The method persists and old projects open with the time stretch.
    #[test]
    fn the_resample_method_lets_the_pitch_follow_the_rate() {
        let mut c = Clip::new("a", 0.0, 2.0);
        (c.rate, c.pitch_cents) = (2.0, -100.0);
        assert_eq!(played_pitch(&c), -100.0, "time stretch: the pitch stays");
        c.stretch = StretchMethod::Resample;
        assert_eq!(played_pitch(&c), 1100.0, "an octave up for 2x, then a semitone down");
        c.rate = 0.5;
        assert_eq!(played_pitch(&c), -1300.0);
        c.envelopes.push(Envelope { kind: EnvKind::Velocity, points: Keyframes { keys: vec![Keyframe { t: 0.0, v: 1.0, curve: Curve::Linear }] } });
        assert_eq!(played_pitch(&c), -100.0, "velocity: varispeed already");
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains("\"stretch\":\"Resample\""));
        let plain = serde_json::to_string(&Clip::new("b", 0.0, 1.0)).unwrap();
        assert!(!plain.contains("stretch"), "the default is not written");
        let back: Clip = serde_json::from_str(&plain).unwrap();
        assert_eq!(back.stretch, StretchMethod::Stretch);
    }

    /// R58: the mark's roles: a parent, its children, a child that is a parent too; none for a link to a deleted event.
    #[test]
    fn sync_link_marks_name_parents_and_children() {
        let (mut p, a, b) = two();
        assert!(sync_link_marks(&p).is_empty());
        let mut c = Clip::new("c", 9.0, 1.0);
        c.sync_parent = Some(b.clone());
        let cid = c.id.clone();
        p.timeline.audio_tracks[0].clips.push(c);
        p.timeline.video_tracks[0].clips[1].sync_parent = Some(a.clone());
        let m = sync_link_marks(&p);
        assert_eq!((m.get(&a), m.get(&b), m.get(&cid)), (Some(&SyncLinkMark::Parent), Some(&SyncLinkMark::Child), Some(&SyncLinkMark::Child)));
        p.timeline.video_tracks[0].clips.remove(0);
        let m = sync_link_marks(&p);
        assert_eq!((m.get(&b), m.len()), (Some(&SyncLinkMark::Parent), 2), "a link to a deleted event shows nothing");
    }

    /// R16a: a snap offset snaps a moved span as its edges do, stays on its frame through a start trim and a split, and
    /// persists only when set.
    #[test]
    fn a_snap_offset_snaps_and_stays_on_its_frame() {
        let snaps = Snaps::of(vec![(10.0, SnapKind::Marker)], None);
        assert_eq!(snaps.span(8.5, 3.0, 0.2), 8.5, "no edge near the marker");
        assert!((snaps.span_with(8.5, 3.0, Some(1.4), 0.2) - 8.6).abs() < 1e-9, "the offset point lands on it");
        let (mut p, a, _) = two();
        p.timeline.video_tracks[0].clips[0].snap_offset = 2.5;
        let c = p.clip(&a).unwrap().clone();
        assert_eq!(snap_offset(&c), Some(2.5));
        assert!(trim_edge_as(&mut p, &a, false, 0.5, EdgeTrimKind::Trim));
        assert_eq!(p.clip(&a).unwrap().snap_offset, 2.0, "a start trim keeps it on its frame");
        let (x, y) = split_clip(p.clip(&a).unwrap(), 1.5).unwrap();
        assert_eq!((snap_offset(&x), snap_offset(&y)), (None, Some(1.0)), "past the first half's end; into the second");
        let json = serde_json::to_string(&x).unwrap();
        assert!(json.contains("\"snap_offset\":2.0"));
        assert!(!serde_json::to_string(&Clip::new("b", 0.0, 1.0)).unwrap().contains("snap_offset"));
    }

    /// R8b: a soloed bus: the master hears it, what feeds it and what it feeds; other busses and the tracks going
    /// straight to the master or through them are silenced. No solo, nothing silenced.
    #[test]
    fn a_bus_solo_silences_the_rest() {
        let mut a = AudioSettings::default();
        for n in ["A", "B", "C"] {
            a.buses.push(Bus::new(format!("Bus {n}"), Vec::new()));
        }
        a.fx.push(Bus::new("FX 1".into(), Vec::new()));
        let (b0, b1, b2, fx) = (a.buses[0].id.clone(), a.buses[1].id.clone(), a.buses[2].id.clone(), a.fx[0].id.clone());
        // A goes to B; C and FX 1 to the master.
        a.buses[0].out = Out::Bus(b1.clone());
        {
            let (none, track) = bus_solo_silences(&a);
            assert!(none.is_empty() && !track(&Out::Master));
        }
        a.buses[0].solo = true;
        let (silenced, track) = bus_solo_silences(&a);
        assert!(!silenced.contains(&b0) && !silenced.contains(&b1), "the soloed bus and the bus it feeds play");
        assert!(silenced.contains(&b2) && silenced.contains(&fx), "the rest is silenced");
        assert!(track(&Out::Master) && track(&Out::Bus(b1.clone())) && track(&Out::Bus(b2)), "tracks around the solo");
        assert!(!track(&Out::Bus(b0)), "a track into the soloed bus plays");
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(json.matches("\"solo\":true").count(), 1, "only a soloed bus writes it");
    }

    /// R5: a group's run moves as a block; its other kind stays; a drop never splits another group.
    #[test]
    fn a_group_drags_by_its_header() {
        let mut p = Project::new("t");
        for _ in 0..4 {
            p.timeline.add_track(true);
        }
        p.timeline.add_track(false);
        let v: Vec<String> = p.timeline.video_tracks.iter().map(|t| t.id.clone()).collect(); // 5 video tracks
        let a: Vec<String> = p.timeline.audio_tracks.iter().map(|t| t.id.clone()).collect();
        let order = |p: &Project| p.timeline.video_tracks.iter().map(|t| v.iter().position(|x| *x == t.id).unwrap()).collect::<Vec<_>>();
        // G1 = V1, V2 and A2; G2 = V4, V5.
        assert!(group_tracks(&mut p, &[v[0].clone(), v[1].clone(), a[1].clone()]) && group_tracks(&mut p, &[v[3].clone(), v[4].clone()]));
        let (g1, g2) = (p.timeline.track_groups[0].id.clone(), p.timeline.track_groups[1].id.clone());
        let audio = p.timeline.audio_tracks.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        // G1's video run before V4: after V3.
        assert!(move_track_group(&mut p, &g1, true, 3));
        assert_eq!(order(&p), [2, 0, 1, 3, 4]);
        assert_eq!(p.timeline.audio_tracks.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), audio, "the audio run stays");
        assert_eq!(p.timeline.track_groups[0].tracks.len(), 3, "and stays in the group");
        // Dropped between V4 and V5 (inside G2): G2's nearer end (a tie: before it), where G1 already is.
        assert!(!move_track_group(&mut p, &g1, true, 4));
        assert!(move_track_group(&mut p, &g1, true, 5));
        assert_eq!(order(&p), [2, 3, 4, 0, 1]);
        // G2 dropped at the top; then onto its own place: nothing moves.
        assert!(move_track_group(&mut p, &g2, true, 0));
        assert_eq!(order(&p), [3, 4, 2, 0, 1]);
        assert!(!move_track_group(&mut p, &g2, true, 1));
        assert!(!move_track_group(&mut p, "no such group", true, 0));
        assert_eq!(p.timeline.track_groups.len(), 2);
    }

    #[test]
    fn numpad_trim_variants_follow_the_mouse_modifiers() {
        let span = |p: &Project, id: &str| p.clip(id).map(|c| (c.position, c.duration, c.in_point, c.rate)).unwrap();
        // Trim: the end edge moves, the start keeps its frame.
        let (mut p, a, _) = two();
        assert!(trim_edge_as(&mut p, &a, true, -0.5, EdgeTrimKind::Trim));
        assert_eq!(span(&p, &a), (0.0, 3.5, 1.0, 1.0));
        // Stretch: the same media plays in the new length.
        let (mut p, a, _) = two();
        assert!(trim_edge_as(&mut p, &a, true, 4.0, EdgeTrimKind::Stretch));
        assert_eq!(span(&p, &a), (0.0, 8.0, 1.0, 0.5));
        // Slip: the frame at the dragged edge moves with it (the in point follows a right edge).
        let (mut p, a, _) = two();
        assert!(trim_edge_as(&mut p, &a, true, -1.0, EdgeTrimKind::Slip));
        assert_eq!(span(&p, &a), (0.0, 3.0, 2.0, 1.0));
        // Roll: the edit point moves, both events change, the track's span does not.
        let (mut p, a, b) = two();
        assert!(trim_edge_as(&mut p, &a, true, 1.0, EdgeTrimKind::Roll));
        assert_eq!((span(&p, &a), span(&p, &b)), ((0.0, 5.0, 1.0, 1.0), (5.0, 3.0, 3.0, 1.0)));
        assert!(trim_edge_as(&mut p, &b, false, -2.0, EdgeTrimKind::Roll), "from the later event's start too");
        assert_eq!((span(&p, &a), span(&p, &b)), ((0.0, 3.0, 1.0, 1.0), (3.0, 5.0, 1.0, 1.0)));
        // A roll with nothing beside the edge trims; a locked neighbour refuses it.
        assert!(trim_edge_as(&mut p, &b, true, -1.0, EdgeTrimKind::Roll));
        assert_eq!(span(&p, &b), (3.0, 4.0, 1.0, 1.0));
        p.timeline.video_tracks[0].clips[0].locked = true;
        assert!(!trim_edge_as(&mut p, &b, false, 0.5, EdgeTrimKind::Roll));
    }
}
