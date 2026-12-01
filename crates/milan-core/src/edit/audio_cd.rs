//! R59: the Audio CD layout. Tools › Lay Out Audio CD from Events turns the audio events into CD track regions, and
//! Project Media's Add as CD Track puts a file's sound at the end of the layout with a region over it. Burning the
//! regions (Tools › Burn Disc › Track-at-Once / Disc-at-Once Audio CD) is `milan_engine::cd`. Each `fn` here that
//! changes the project is one edit: the caller pushes the project before it to the history when it returns true (or
//! something).
use super::*;

/// The name a CD track region takes from an event: its active take's name, else its media's.
fn track_name(p: &Project, c: &Clip) -> String {
    if !c.name.trim().is_empty() {
        return c.name.trim().to_string();
    }
    media_of(p, c).map(|m| m.name.clone()).unwrap_or_default()
}

/// Tools › Lay Out Audio CD from Events: one CD track region over each run of audio events that overlap or touch (a
/// crossfade or two events end to end on different tracks stay one track), from the first one's start to the last
/// one's end, named after its first event. The selected audio events (`sel`) when there are any, else every event of
/// the unmuted audio tracks. The old regions go; the CD track indexes and the events stay where they are. False when
/// there is no audio event, or the layout is already that.
pub fn lay_out_audio_cd(p: &mut Project, sel: &[String]) -> bool {
    let tl = &p.timeline;
    let picked = tl.audio_tracks.iter().flat_map(|t| t.clips.iter()).any(|c| sel.contains(&c.id));
    let mut spans: Vec<(f64, f64, String)> = tl
        .audio_tracks
        .iter()
        .filter(|t| picked || !t.muted)
        .flat_map(|t| t.clips.iter())
        .filter(|c| if picked { sel.contains(&c.id) } else { !c.muted } && c.duration > 0.0)
        .map(|c| (c.position, c.position + c.duration, track_name(p, c)))
        .collect();
    if spans.is_empty() {
        return false;
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut tracks: Vec<CdTrack> = Vec::new();
    for (a, b, name) in spans {
        match tracks.last_mut() {
            // 1 µs of slack: events placed end to end by arithmetic touch.
            Some(t) if a <= t.end + 1e-6 => t.end = t.end.max(b),
            _ => tracks.push(CdTrack { start: a, end: b, name, ..Default::default() }),
        }
    }
    // A region kept as it was keeps its ISRC, protection and emphasis.
    for t in &mut tracks {
        if let Some(old) = p.timeline.cd_tracks.iter().find(|o| (o.start - t.start).abs() < 1e-9 && (o.end - t.end).abs() < 1e-9) {
            *t = old.clone();
        }
    }
    if tracks == p.timeline.cd_tracks {
        return false;
    }
    p.timeline.cd_tracks = tracks;
    changed(p, true)
}

/// Media whose sound can be added as a CD track: a file with an audio stream (sound-only or a video's sound).
pub fn cd_track_ok(m: &MediaItem) -> bool {
    m.duration > 0.0 && m.generator.is_none() && (m.media_type == MediaType::Audio || (m.media_type == MediaType::Video && m.sample_rate.is_some()))
}

/// Project Media › Add as CD Track: the sound of media `id` goes on an audio track `gap` seconds after the end of the
/// CD layout or of the last audio event, whichever is later (at 0 on an empty timeline), with a CD track region over
/// it named after the media. The first unlocked audio track free there takes it, else a new one. The new event's id;
/// None for media without sound (or not in Project Media).
pub fn add_as_cd_track(p: &mut Project, id: &str, gap: f64) -> Option<String> {
    let m = p.media_pool.iter().find(|m| m.id == id).filter(|m| cd_track_ok(m))?.clone();
    let tl = &p.timeline;
    let ends = tl.cd_tracks.iter().map(|c| c.end).chain(tl.audio_tracks.iter().flat_map(|t| t.clips.iter()).map(|c| c.position + c.duration));
    let pos = ends.fold(None, |a: Option<f64>, e| Some(a.map_or(e, |a| a.max(e)))).map_or(0.0, |e| e + gap.max(0.0));
    let len = m.duration;
    let free = |t: &Track| !t.locked && !t.clips.iter().any(|c| c.position < pos + len && pos < c.position + c.duration);
    let at = tl.audio_tracks.iter().position(free).unwrap_or(tl.audio_tracks.len());
    let mut c = Clip::from_media(&m, pos);
    (c.in_point, c.out_point, c.duration, c.color) = (0.0, len, len, [100, 180, 100]);
    let cid = c.id.clone();
    apply_drop(p, DropPlan { events: vec![(false, at, c)], refused: false }, false);
    p.timeline.cd_tracks.push(CdTrack { start: pos, end: pos + len, name: m.name.clone(), ..Default::default() });
    p.timeline.cd_tracks.sort_by(|x, y| x.start.total_cmp(&y.start));
    changed(p, true);
    Some(cid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(id: &str, name: &str, len: f64) -> MediaItem {
        MediaItem { id: id.into(), name: name.into(), duration: len, media_type: MediaType::Audio, sample_rate: Some(44100), ..Default::default() }
    }

    fn event(m: &MediaItem, at: f64, len: f64) -> Clip {
        let mut c = Clip::from_media(m, at);
        c.duration = len;
        c
    }

    /// Overlapping and touching events make one track, a gap starts the next; the selection narrows it; muted tracks
    /// and events are left out; an unchanged layout is no edit; regions kept as they were keep their ISRC.
    #[test]
    fn lay_out_audio_cd_from_events() {
        let mut p = Project::new("t");
        let (a, b) = (sound("a", "Intro", 60.0), sound("b", "Song", 60.0));
        p.media_pool = vec![a.clone(), b.clone()];
        p.timeline.add_track(false);
        let x = event(&a, 0.0, 10.0);
        let y = event(&b, 9.0, 11.0); // crossfades into x
        let z = event(&b, 26.0, 5.0);
        let mut muted = event(&b, 40.0, 5.0);
        muted.muted = true;
        p.timeline.audio_tracks[0].clips = vec![x.clone(), z.clone(), muted];
        p.timeline.audio_tracks[1].clips = vec![y.clone(), event(&a, 20.0, 5.0)]; // touches y's end
        assert!(lay_out_audio_cd(&mut p, &[]));
        let spans: Vec<_> = p.timeline.cd_tracks.iter().map(|t| (t.start, t.end, t.name.as_str())).collect();
        assert_eq!(spans, [(0.0, 25.0, "Intro"), (26.0, 31.0, "Song")], "9-20 overlaps 0-10, 20-25 touches it");
        assert!(p.modified);
        // The same layout again: nothing to do.
        assert!(!lay_out_audio_cd(&mut p, &[]));
        // ISRCs survive a new layout of the same spans; the selection narrows it to its events.
        p.timeline.cd_tracks[0].isrc = "USRC17607839".into();
        p.timeline.cd_indexes = vec![3.0];
        assert!(lay_out_audio_cd(&mut p, std::slice::from_ref(&z.id)));
        assert_eq!(p.timeline.cd_tracks.len(), 1);
        assert_eq!((p.timeline.cd_tracks[0].start, p.timeline.cd_tracks[0].end), (26.0, 31.0));
        assert_eq!(p.timeline.cd_indexes, [3.0], "indexes stay");
        assert!(lay_out_audio_cd(&mut p, &[]));
        assert_eq!(p.timeline.cd_tracks[0].isrc, "", "a region that changed is new");
        p.timeline.cd_tracks[1].isrc = "USRC17607840".into();
        p.timeline.audio_tracks[1].muted = true;
        assert!(lay_out_audio_cd(&mut p, &[]));
        let spans: Vec<_> = p.timeline.cd_tracks.iter().map(|t| (t.start, t.end, t.isrc.as_str())).collect();
        assert_eq!(spans, [(0.0, 10.0, ""), (26.0, 31.0, "USRC17607840")], "the muted track is left out");
        // No audio event: nothing.
        let mut empty = Project::new("e");
        assert!(!lay_out_audio_cd(&mut empty, &[]) && !empty.modified);
    }

    /// Add as CD Track: at 0 on an empty timeline, then after the layout's end plus the gap, on the first audio track
    /// free there (a new one when the first is locked), each with a region named after the media; a picture is refused.
    #[test]
    fn add_as_cd_track_appends_to_the_layout() {
        let mut p = Project::new("t");
        p.media_pool = vec![
            sound("a", "One", 30.0),
            sound("b", "Two", 20.0),
            MediaItem { id: "v".into(), name: "Still".into(), duration: 5.0, media_type: MediaType::Image, ..Default::default() },
        ];
        let first = add_as_cd_track(&mut p, "a", 2.0).unwrap();
        let c = p.clip(&first).unwrap();
        assert_eq!((c.position, c.duration, c.out_point), (0.0, 30.0, 30.0));
        assert_eq!((p.timeline.cd_tracks[0].start, p.timeline.cd_tracks[0].end, p.timeline.cd_tracks[0].name.as_str()), (0.0, 30.0, "One"));
        let second = add_as_cd_track(&mut p, "b", 2.0).unwrap();
        assert_eq!(p.clip(&second).unwrap().position, 32.0);
        assert_eq!((p.timeline.cd_tracks[1].start, p.timeline.cd_tracks[1].end), (32.0, 52.0));
        assert!(p.timeline.audio_tracks[0].clips.iter().any(|c| c.id == second), "the first audio track is free there");
        p.timeline.audio_tracks[0].locked = true;
        let n = p.timeline.audio_tracks.len();
        let third = add_as_cd_track(&mut p, "a", 0.0).unwrap();
        assert_eq!(p.clip(&third).unwrap().position, 52.0);
        assert_eq!(p.timeline.audio_tracks.len(), n + 1, "a new track past the locked one");
        assert!(add_as_cd_track(&mut p, "v", 2.0).is_none() && add_as_cd_track(&mut p, "nope", 2.0).is_none());
        assert_eq!(p.timeline.cd_tracks.len(), 3);
    }
}
