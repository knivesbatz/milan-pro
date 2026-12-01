//! R57: VEGAS's media long tail. Media FX on a file of Project Media, Rotate 90° (Media Properties › Rotation), Add at
//! Project Frame Rate, Select Timeline Events, Match Project Video Settings, Rename, Open Parent Media in Trimmer's
//! parent, Tempo / Beat Detection's result, and where File › Import › Broadcast Wave Format places its files. Each `fn`
//! here that changes the project is one edit: the caller pushes the project before it to the history when it returns
//! true (or something non-empty).
use super::*;

// ---- Media FX ----

/// Media that can hold Media FX: a file (or a nested timeline) of Project Media; generated media has its generator
/// instead (VEGAS shows that chain as Media Generators).
pub fn media_fx_ok(m: &MediaItem) -> bool {
    m.generator.is_none()
}

/// Media FX of `m` are Audio FX: sound-only media. Media with a picture takes Video FX (VEGAS's Media FX are video
/// plug-ins; the sound of a file with both is left alone).
pub fn media_fx_audio(m: &MediaItem) -> bool {
    m.media_type == MediaType::Audio
}

// ---- Rotate 90° ----

/// Media Rotate 90° can turn: a video or still file (not generated media or a nested timeline, which are drawn at the
/// project's orientation).
pub fn can_rotate(m: &MediaItem) -> bool {
    matches!(m.media_type, MediaType::Video | MediaType::Image) && m.generator.is_none() && !m.nested
}

/// Project Media › Rotate 90° Clockwise (`cw`) / Counterclockwise: media `ids` turn a quarter (`MediaItem::turn`), their
/// width and height swap, and every event of them shows the turned picture (it is turned as it is decoded). Media that
/// cannot turn is left alone. False when nothing turned.
pub fn rotate_media(project: &mut Project, ids: &[String], cw: bool) -> bool {
    let mut done = false;
    for m in project.media_pool.iter_mut().filter(|m| ids.contains(&m.id) && can_rotate(m)) {
        m.turn = (m.turn + if cw { 90 } else { 270 }) % 360;
        (m.width, m.height) = (m.height, m.width);
        done = true;
    }
    changed(project, done)
}

/// The FFmpeg filters that turn a picture by `turn` degrees clockwise ("" for none), each ending in a comma as the
/// decoders' filter chains expect.
pub fn turn_filter(turn: u32) -> &'static str {
    match turn % 360 {
        90 => "transpose=clock,",
        180 => "hflip,vflip,",
        270 => "transpose=cclock,",
        _ => "",
    }
}

// ---- Add at Project Frame Rate ----

/// Project Media › Add at Project Frame Rate: media `idxs` are added at `at` as Add to Video Track does (`target` as
/// `drop_media` takes it), and each event
/// of a moving picture plays one source frame per project frame (its rate is the project's frame rate over the
/// media's, within the event rate limits of 0.25x-4x), its grouped audio at the same rate so the two stay together.
/// The new event ids.
pub fn add_at_project_rate(
    project: &mut Project,
    idxs: &[usize],
    target: Option<(bool, usize)>,
    at: f64,
    still_len: f64,
    xfade: bool,
) -> Vec<String> {
    let ids = drop_media(project, idxs, None, target, at, still_len, xfade);
    let fps = project.settings.frame_rate;
    let rates: Vec<(String, f64)> = ids
        .iter()
        .filter_map(|id| {
            let c = project.clip(id)?;
            let m = media_of(project, c)?;
            let src = m.frame_rate.filter(|f| *f > 0.0 && m.media_type == MediaType::Video)?;
            ((fps - src).abs() > 1e-6).then(|| (c.group.clone().unwrap_or_else(|| c.id.clone()), fps / src))
        })
        .collect();
    let group = |c: &Clip| c.group.clone().unwrap_or_else(|| c.id.clone());
    edit_clips(project, &ids, |c| {
        let Some(r) = rates.iter().find(|r| r.0 == group(c)).map(|r| r.1) else { return false };
        apply_rate(c, r);
        true
    });
    // A slower event is longer: the events after it on its track, added with it across time, move to its new end.
    let mut tracks: HashSet<(bool, usize)> = HashSet::new();
    for r in project.find_clips(&ids) {
        tracks.insert((r.is_video, r.track_idx));
    }
    for (v, i) in tracks {
        let clips = &mut project.timeline.tracks_mut(v)[i].clips;
        let mut mine: Vec<usize> = (0..clips.len()).filter(|&k| ids.contains(&clips[k].id)).collect();
        mine.sort_by(|&a, &b| clips[a].position.total_cmp(&clips[b].position));
        for w in mine.windows(2) {
            let end = clips[w[0]].position + clips[w[0]].duration;
            if clips[w[1]].position < end - 1e-9 {
                clips[w[1]].position = end;
            }
        }
    }
    ids
}

// ---- Select Timeline Events ----

/// Project Media › Select Timeline Events: the events whose active take is one of media `ids`, in timeline order
/// (video tracks first). Selection only: no undo step.
pub fn events_of_media(project: &Project, ids: &[String]) -> Vec<String> {
    let tl = &project.timeline;
    tl.video_tracks
        .iter()
        .chain(&tl.audio_tracks)
        .flat_map(|t| &t.clips)
        .filter(|c| c.media_id.as_ref().is_some_and(|m| ids.contains(m)))
        .map(|c| c.id.clone())
        .collect()
}

// ---- Match Project Video Settings ----

/// Project Media › Match Project Video Settings: the project takes media `id`'s frame size (rounded to even), frame
/// rate and field order (an interlaced file as upper field first, VEGAS's default for HD), and square pixels. False
/// for media without a picture size or when the project already matches.
pub fn match_project_video(project: &mut Project, id: &str) -> bool {
    let Some(m) = project.media_pool.iter().find(|m| m.id == id) else { return false };
    let (Some(w), Some(h)) = (m.width.filter(|w| *w > 0), m.height.filter(|h| *h > 0)) else { return false };
    let s = &project.settings;
    let want = (
        (w.max(2) + 1) & !1,
        (h.max(2) + 1) & !1,
        m.frame_rate.filter(|f| *f > 0.0).unwrap_or(s.frame_rate),
        if m.interlaced { FieldOrder::Upper } else { FieldOrder::Progressive },
    );
    let now = (s.width, s.height, s.frame_rate, s.field_order);
    if now == want && s.par == 1.0 {
        return false;
    }
    let s = &mut project.settings;
    (s.width, s.height, s.frame_rate, s.field_order, s.par) = (want.0, want.1, want.2, want.3, 1.0);
    changed(project, true)
}

// ---- Rename ----

/// Project Media › Rename: media `id` is shown as `name` (trimmed; the file keeps its name). False for an empty name
/// or no change.
pub fn rename_media(project: &mut Project, id: &str, name: &str) -> bool {
    let name = name.trim();
    let Some(m) = project.media_pool.iter_mut().find(|m| m.id == id) else { return false };
    if name.is_empty() || m.name == name {
        return false;
    }
    m.name = name.to_string();
    changed(project, true)
}

// ---- Open Parent Media in Trimmer ----

/// Open Parent Media in Trimmer: the file a subclip was made from, as the whole file (the parent item in the pool,
/// when it is still there, and its file). None for media that is not a subclip.
pub fn parent_media(project: &Project, id: &str) -> Option<(Option<String>, std::path::PathBuf)> {
    let m = project.media_pool.iter().find(|m| m.id == id)?;
    let s = m.subclip.as_ref()?;
    let whole = project.media_pool.iter().find(|p| p.subclip.is_none() && p.path == m.path).map(|p| p.id.clone());
    Some((whole.or_else(|| project.media_pool.iter().any(|p| p.id == s.parent && p.subclip.is_none()).then(|| s.parent.clone())), m.path.clone()))
}

// ---- Refresh ----

/// Project Media › Refresh (and a file saved by the audio editor): `fresh`, the file probed again, into `old`. What the
/// file is changes (length, size, rate, streams, codec, colour tags, markers...); its place in the project stays (id,
/// name, tags, Media FX, Rotate 90°'s turn, which applies to the new size too, a subclip's span). A file that changed
/// loses what was measured of it (loudness is measured again; scenes and tempo are detected on request) and its
/// pictures are decoded anew (`reread`). True when anything changed.
pub fn reread(old: &mut MediaItem, fresh: MediaItem) -> bool {
    let before = serde_json::to_value(&*old).ok();
    let (w, h) = if old.turn % 180 == 90 { (fresh.height, fresh.width) } else { (fresh.width, fresh.height) };
    if old.subclip.is_none() {
        old.duration = fresh.duration;
    }
    (old.width, old.height, old.frame_rate, old.sample_rate, old.codec, old.has_alpha, old.rotation) =
        (w, h, fresh.frame_rate, fresh.sample_rate, fresh.codec, fresh.has_alpha, fresh.rotation);
    (old.color_matrix, old.interlaced, old.transfer, old.primaries, old.bit_depth, old.mastering) =
        (fresh.color_matrix, fresh.interlaced, fresh.transfer, fresh.primaries, fresh.bit_depth, fresh.mastering);
    (old.audio_streams, old.video_streams, old.channels, old.markers, old.timecode, old.created) =
        (fresh.audio_streams, fresh.video_streams, fresh.channels, fresh.markers, fresh.timecode, fresh.created);
    (old.camera, old.reel, old.unsupported, old.file_size, old.planes) = (fresh.camera, fresh.reel, fresh.unsupported, fresh.file_size, fresh.planes);
    old.regions = fresh.regions;
    let changed = serde_json::to_value(&*old).ok() != before;
    if changed {
        (old.loudness, old.scenes, old.tempo) = (Vec::new(), None, None);
    }
    old.reread += 1;
    changed
}

// ---- Tempo and Beat Detection ----

/// Tempo Detection's (`markers` false) or Beat Detection's (`markers` true: the beats show as media markers on the
/// events) result for media `id`. Beat Detection keeps an earlier Beat Detection's markers shown. False when nothing
/// changes.
pub fn set_tempo(project: &mut Project, id: &str, bpm: f64, beats: Vec<f64>, markers: bool) -> bool {
    let Some(m) = project.media_pool.iter_mut().find(|m| m.id == id) else { return false };
    let markers = markers || m.tempo.as_ref().is_some_and(|t| t.markers);
    let t = Some(Tempo { bpm, beats, markers });
    if m.tempo == t {
        return false;
    }
    m.tempo = t;
    changed(project, true)
}

// ---- Broadcast Wave Format import ----

/// File › Import › Broadcast Wave Format: media `idxs` laid out on new tracks of their own (as Lay Out Tracks Using
/// Media Timecode does) at the time each file's `bext` time reference names (`stamp`: seconds since midnight), less the
/// ruler's offset, so a file stamped 01:00:10:00 lands at 10 s on a ruler starting at 01:00:00:00. A file stamped
/// before the ruler's start moves them all later together (none goes before 0). Files without a stamp are skipped.
/// The new event ids and how many were skipped.
pub fn place_broadcast_wave(project: &mut Project, idxs: &[usize], stamp: impl Fn(&MediaItem) -> Option<f64>) -> (Vec<String>, usize) {
    let t0 = idxs.iter().filter_map(|&i| project.media_pool.get(i)).filter_map(&stamp).reduce(f64::min);
    let at = t0.map_or(0.0, |t| (t - project.settings.ruler.offset).max(0.0));
    lay_out_tracks(project, idxs, at, stamp)
}

// ---- Clean Project Media ----

/// R45b: Tools › Clean Project Media: the media no event uses, in Project Media's order. In use: the media of every
/// event's takes (an inactive take's too), a used subclip's parent, and a nested timeline's project file (the media
/// inside it belong to that project); `library::Ctx::of` decides, as Project Media's "is:unused" search does.
pub fn unused_media(project: &Project) -> Vec<String> {
    let cx = crate::library::Ctx::of(project);
    project.media_pool.iter().filter(|m| !cx.used.contains(&m.id)).map(|m| m.id.clone()).collect()
}

/// R45b: Clean Project Media (and Project Media's Remove All Unused Media): media `ids` that are still unused leave
/// Project Media and their bins. Only the project changes: the files, and their proxies and peaks, stay on disk. Media
/// an event took up after the list was made stays. False when nothing was removed.
pub fn clean_project_media(project: &mut Project, ids: &[String]) -> bool {
    let gone: HashSet<String> = unused_media(project).into_iter().filter(|id| ids.contains(id)).collect();
    if gone.is_empty() {
        return false;
    }
    project.media_pool.retain(|m| !gone.contains(&m.id));
    crate::library::forget_media(project, &gone);
    changed(project, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(plugin: &str) -> Fx {
        Fx {
            id: "f".into(),
            plugin: plugin.into(),
            enabled: true,
            params: Default::default(),
            text: Default::default(),
            auto: Default::default(),
            blob: Default::default(),
        }
    }

    fn video(id: &str, fps: f64, len: f64) -> MediaItem {
        MediaItem {
            id: id.into(),
            name: id.into(),
            path: format!("C:/m/{id}.mp4").into(),
            media_type: MediaType::Video,
            duration: len,
            width: Some(1920),
            height: Some(1080),
            frame_rate: Some(fps),
            sample_rate: Some(48_000),
            ..Default::default()
        }
    }

    /// R45b: Clean Project Media keeps what any event uses, an inactive take's media and a used subclip's parent
    /// included, removes the rest from the pool and its bins, and keeps media an event took up after the list was made.
    #[test]
    fn clean_project_media_keeps_what_events_use() {
        let mut p = Project::new("t");
        for id in ["used", "take", "parent", "sub", "loose", "late", "nested"] {
            p.media_pool.push(video(id, 25.0, 4.0));
        }
        p.media_pool[3].subclip = Some(Subclip { parent: "parent".into(), start: 1.0 });
        p.media_pool[6].nested = true;
        p.bins.push(crate::library::Bin { name: "B".into(), media: vec!["loose".into(), "used".into()], ..Default::default() });
        let mut c = Clip::from_media(&p.media_pool[0], 0.0);
        c.takes = vec![
            Take { media_id: "used".into(), in_point: 0.0, name: "Take 1".into() },
            Take { media_id: "take".into(), in_point: 0.0, name: "Take 2".into() },
        ];
        p.timeline.video_tracks[0].clips.push(c);
        p.timeline.video_tracks[0].clips.push(Clip::from_media(&p.media_pool[3], 5.0));
        p.timeline.video_tracks[0].clips.push(Clip::from_media(&p.media_pool[6], 10.0));
        let list = unused_media(&p);
        assert_eq!(list, ["loose", "late"]);
        // "late" goes on the timeline before the dialog's Remove: it stays.
        p.timeline.video_tracks[0].clips.push(Clip::from_media(&p.media_pool[5], 20.0));
        p.modified = false;
        assert!(clean_project_media(&mut p, &list) && p.modified);
        let left: Vec<&str> = p.media_pool.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(left, ["used", "take", "parent", "sub", "late", "nested"]);
        assert_eq!(p.bins[0].media, ["used"]);
        assert!(!clean_project_media(&mut p, &list), "nothing left to remove");
        assert!(unused_media(&p).is_empty());
    }

    /// Media FX: a chain on the file, Video FX on a picture and Audio FX on sound alone; generated media has none.
    #[test]
    fn media_fx_chain_on_the_file() {
        let mut p = Project::new("t");
        p.media_pool.push(video("v", 25.0, 4.0));
        p.media_pool.push(MediaItem { id: "a".into(), media_type: MediaType::Audio, sample_rate: Some(48_000), ..Default::default() });
        p.media_pool.push(MediaItem { id: "g".into(), media_type: MediaType::Image, generator: Some(fx("milan.gen.color")), ..Default::default() });
        let (v, a, g) = (FxTarget::MediaFx("v".into()), FxTarget::MediaFx("a".into()), FxTarget::MediaFx("g".into()));
        assert!(add_fx(&mut p, &v, fx("milan.fx.invert")) && add_fx(&mut p, &a, fx("milan.afx.eq")));
        assert!(!add_fx(&mut p, &g, fx("milan.fx.invert")), "generated media has its generator");
        assert_eq!((p.media_pool[0].fx.len(), p.media_pool[1].fx.len(), p.media_pool[2].fx.len()), (1, 1, 0));
        assert!(!fx_is_audio(&p, &v) && fx_is_audio(&p, &a));
        assert!(set_fx_enabled(&mut p, &v, 0, false) && !p.media_pool[0].fx[0].enabled);
        assert_eq!(fx_list(&p, &v).map(|l| l.0.len()), Some(1));
        assert!(fx_list(&p, &g).is_none());
        assert!(remove_fx(&mut p, &v, 0) && p.media_pool[0].fx.is_empty());
    }

    /// Rotate 90°: a quarter turn each way, the size swapped; audio and generated media stay.
    #[test]
    fn rotate_turns_and_swaps_the_size() {
        let mut p = Project::new("t");
        p.media_pool.push(video("v", 25.0, 4.0));
        p.media_pool.push(MediaItem { id: "a".into(), media_type: MediaType::Audio, ..Default::default() });
        let ids = vec!["v".to_string(), "a".to_string()];
        assert!(rotate_media(&mut p, &ids, true));
        let m = &p.media_pool[0];
        assert_eq!((m.turn, m.width, m.height, turn_filter(m.turn)), (90, Some(1080), Some(1920), "transpose=clock,"));
        assert!(rotate_media(&mut p, &ids, false) && rotate_media(&mut p, &ids, false));
        let m = &p.media_pool[0];
        assert_eq!((m.turn, m.width, m.height, turn_filter(m.turn)), (270, Some(1080), Some(1920), "transpose=cclock,"));
        assert_eq!((turn_filter(180), turn_filter(0)), ("hflip,vflip,", ""));
        assert!(!rotate_media(&mut p, &["a".to_string()], true), "sound has nothing to turn");
    }

    /// Add at Project Frame Rate: a 50p file in a 25p project plays at half speed, its audio with it; a still and a
    /// file at the project's rate are added as they are.
    #[test]
    fn add_at_project_rate_plays_frame_for_frame() {
        let mut p = Project::new("t");
        p.settings.frame_rate = 25.0;
        p.media_pool.push(video("fast", 50.0, 4.0));
        p.media_pool.push(video("same", 25.0, 2.0));
        let ids = add_at_project_rate(&mut p, &[0, 1], Some((true, 0)), 1.0, 5.0, false);
        assert_eq!(ids.len(), 4, "video and audio of each");
        let v = &p.timeline.video_tracks[0].clips;
        assert_eq!((v[0].rate, v[0].duration, v[0].position), (0.5, 8.0, 1.0));
        assert_eq!((v[1].rate, v[1].duration, v[1].position), (1.0, 2.0, 9.0), "the next event moves to its end");
        let a = &p.timeline.audio_tracks[0].clips;
        assert_eq!((a[0].rate, a[0].duration, a[1].position), (0.5, 8.0, 9.0));
    }

    /// Select Timeline Events, Rename, Match Project Video Settings, Open Parent Media's parent and Tempo Detection.
    #[test]
    fn select_rename_match_parent_and_tempo() {
        let mut p = Project::new("t");
        p.media_pool.push(MediaItem { width: Some(1279), height: Some(720), interlaced: true, frame_rate: Some(50.0), ..video("v", 50.0, 9.0) });
        let ids = drop_media(&mut p, &[0], None, None, 0.0, 5.0, false);
        let mut found = events_of_media(&p, &["v".to_string()]);
        found.sort();
        let mut want = ids.clone();
        want.sort();
        assert_eq!(found, want);
        assert!(events_of_media(&p, &["x".to_string()]).is_empty());
        assert!(rename_media(&mut p, "v", "  Interview  ") && p.media_pool[0].name == "Interview");
        assert!(!rename_media(&mut p, "v", " ") && !rename_media(&mut p, "v", "Interview"));
        assert!(match_project_video(&mut p, "v"));
        let s = &p.settings;
        assert_eq!((s.width, s.height, s.frame_rate, s.field_order, s.par), (1280, 720, 50.0, FieldOrder::Upper, 1.0));
        assert!(!match_project_video(&mut p, "v"), "already matching");
        let sub = create_subclip(&mut p, "v", 2.0, 3.0).unwrap();
        assert_eq!(parent_media(&p, &sub), Some((Some("v".to_string()), std::path::PathBuf::from("C:/m/v.mp4"))));
        assert!(parent_media(&p, "v").is_none(), "a whole file has no parent");
        p.media_pool.remove(0);
        assert_eq!(parent_media(&p, &sub), Some((None, std::path::PathBuf::from("C:/m/v.mp4"))), "the parent gone: its file");
        assert!(set_tempo(&mut p, &sub, 120.0, vec![2.5, 3.0], false));
        assert!(p.media_pool[0].media_markers().is_empty(), "Tempo Detection adds no markers");
        assert!(set_tempo(&mut p, &sub, 120.0, vec![2.5, 3.0], true));
        assert_eq!(p.media_pool[0].media_markers(), [(2.5, "Beat 1".to_string()), (3.0, "Beat 2".into())]);
        assert!(!set_tempo(&mut p, &sub, 120.0, vec![2.5, 3.0], false), "Beat Detection's markers stay");
    }

    /// Refresh: the file's properties change (the turn applied to its new size), its place in the project stays, what
    /// was measured of it goes, and its pictures are decoded anew.
    #[test]
    fn refresh_reads_the_file_again() {
        let mut old = MediaItem { turn: 90, tags: vec!["A".into()], tempo: Some(Tempo::default()), ..video("v", 25.0, 4.0) };
        (old.width, old.height, old.name, old.fx) = (Some(1080), Some(1920), "Shot".into(), vec![fx("milan.fx.invert")]);
        let fresh = MediaItem { id: "new".into(), name: "x".into(), width: Some(3840), height: Some(2160), ..video("x", 50.0, 6.0) };
        assert!(reread(&mut old, fresh.clone()));
        assert_eq!((old.id.as_str(), old.name.as_str(), old.width, old.height, old.frame_rate), ("v", "Shot", Some(2160), Some(3840), Some(50.0)));
        assert!(old.duration == 6.0 && old.tags == ["A"] && old.fx.len() == 1 && old.tempo.is_none() && old.reread == 1);
        assert!(!reread(&mut old, fresh), "nothing new");
        assert_eq!(old.reread, 2, "decoded anew all the same");
    }

    /// Broadcast Wave: each file at its stamp less the ruler's offset, on tracks of its own; one without a stamp skipped.
    #[test]
    fn broadcast_wave_lands_at_its_time_reference() {
        let mut p = Project::new("t");
        p.settings.ruler.offset = 3600.0;
        for (id, len) in [("a", 4.0), ("b", 4.0), ("c", 1.0)] {
            p.media_pool.push(MediaItem {
                id: id.into(),
                media_type: MediaType::Audio,
                duration: len,
                sample_rate: Some(48_000),
                ..Default::default()
            });
        }
        let stamps = HashMap::from([("a", 3610.0), ("b", 3612.5)]);
        let (ids, skipped) = place_broadcast_wave(&mut p, &[0, 1, 2], |m| stamps.get(m.id.as_str()).copied());
        assert_eq!((ids.len(), skipped), (2, 1));
        let at: Vec<(String, f64)> = ids.iter().map(|id| p.clip(id).map(|c| (c.media_id.clone().unwrap(), c.position)).unwrap()).collect();
        assert_eq!(at, [("a".to_string(), 10.0), ("b".to_string(), 12.5)]);
        let tracks: HashSet<usize> = p.find_clips(&ids).iter().map(|r| r.track_idx).collect();
        assert_eq!(tracks.len(), 2, "a track each");
        // Stamped before the ruler's start: the earliest at 0, the rest after it.
        let mut q = Project::new("t");
        q.settings.ruler.offset = 3600.0;
        q.media_pool = p.media_pool.clone();
        let early = HashMap::from([("a", 3590.0), ("b", 3592.0)]);
        let (ids, _) = place_broadcast_wave(&mut q, &[0, 1], |m| early.get(m.id.as_str()).copied());
        let pos: Vec<f64> = ids.iter().map(|id| q.clip(id).unwrap().position).collect();
        assert_eq!(pos, [0.0, 2.0]);
    }
}
