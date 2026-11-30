//! R50: tests of `milan-core`'s edits and project file that check what the engine makes of them (the plan, the
//! content hash, timecode parsing, audio FX defaults). They moved here with the workspace split: `milan-core` cannot
//! depend on the engine.

mod edit {
    use crate::edit::*;
    use crate::project::*;

    // The helpers of `milan-core`'s edit tests these use.
    const F: f64 = 1.0 / 30.0;

    fn clip(pos: f64, dur: f64, inp: f64) -> Clip {
        let mut c = Clip::new("c", pos, dur);
        c.in_point = inp;
        c.out_point = inp + dur;
        c
    }

    fn media_project() -> Project {
        let mut p = Project::new("t");
        let m = |id: &str, media_type, duration, sample_rate| MediaItem {
            id: id.into(),
            path: id.into(),
            name: id.into(),
            media_type,
            duration,
            sample_rate,
            ..Default::default()
        };
        p.media_pool =
            vec![m("v", MediaType::Video, 10.0, Some(48_000)), m("i", MediaType::Image, 0.04, None), m("a", MediaType::Audio, 4.0, Some(48_000))];
        p
    }

    /// (track index, position, duration, media id) of each event on the tracks of one kind.
    fn laid_out(p: &Project, video: bool) -> Vec<(usize, f64, f64, String)> {
        let tracks = p.timeline.tracks(video).iter().enumerate();
        tracks.flat_map(|(i, t)| t.clips.iter().map(move |c| (i, c.position, c.duration, c.media_id.clone().unwrap_or_default()))).collect()
    }

    /// R3a: Insert › Empty Event fills the time selection on the chosen unlocked tracks.
    #[test]
    fn empty_events_fill_the_selection() {
        let mut p = Project::new("t");
        p.timeline.audio_tracks[0].locked = true;
        let tracks: Vec<String> = [&p.timeline.video_tracks[0], &p.timeline.audio_tracks[0]].map(|t| t.id.clone()).to_vec();
        let ids = insert_empty(&mut p, &tracks, (2.0, 5.0));
        assert_eq!(ids.len(), 1, "not on the locked track");
        let c = p.clip(&ids[0]).unwrap();
        assert_eq!((c.position, c.duration, c.media_id.as_ref()), (2.0, 3.0, None));
        assert!(insert_empty(&mut p, &tracks, (5.0, 5.0)).is_empty());
        // No media: nothing to draw or hear.
        assert!(crate::plan::frame_plan(&crate::plan::compile(&p), 90).layers.is_empty());
    }

    /// R3a: a subclip is a stretch of its file used as a whole file: events made from it, and an event turned into
    /// one, play the same source frames.
    #[test]
    fn subclips_play_their_stretch_of_the_file() {
        let mut p = Project::new("t");
        p.settings.frame_rate = 30.0;
        let m = MediaItem {
            id: "v".into(),
            path: "v.mp4".into(),
            name: "v.mp4".into(),
            media_type: MediaType::Video,
            duration: 10.0,
            width: Some(64),
            height: Some(64),
            sample_rate: Some(48_000),
            ..Default::default()
        };
        p.media_pool.push(m.clone());
        let sid = create_subclip(&mut p, "v", 2.0, 3.0).unwrap();
        let s = p.media_pool[1].clone();
        assert_eq!(
            (s.name.as_str(), s.duration, s.path.as_path(), s.subclip.as_ref().map(|x| (x.parent.as_str(), x.start))),
            ("v.mp4 Subclip 1", 3.0, std::path::Path::new("v.mp4"), Some(("v", 2.0)))
        );
        // A subclip of the subclip is of the same file, its start counted in the file.
        let s2 = create_subclip(&mut p, &sid, 1.0, 5.0).unwrap();
        let s2 = p.media_pool.iter().find(|x| x.id == s2).unwrap();
        assert_eq!((s2.duration, s2.subclip.as_ref().map(|x| (x.parent.as_str(), x.start))), (2.0, Some(("v", 3.0))));
        assert!(create_subclip(&mut p, "v", 10.0, 1.0).is_none(), "nothing left past the end");
        // An event from the subclip shows file frame 60 + k at its frame k (2 s in, at 30 fps), and loops over 3 s.
        let mut c = Clip::from_media(&s, 0.0);
        c.duration = 4.0;
        p.timeline.video_tracks[0].clips.push(c);
        let sf = |p: &Project, n: i64| match &crate::plan::frame_plan(&crate::plan::compile(p), n).layers[0].items[0] {
            crate::plan::Item::Event(e) => e.src.sf,
            other => panic!("{other:?}"),
        };
        assert_eq!((sf(&p, 0), sf(&p, 45), sf(&p, 95)), (Some(60), Some(105), Some(65)));
        // Its sound is read from the same stretch of the file, one stream per pass.
        let mut c = Clip::from_media(&s, 0.0);
        c.duration = 4.0;
        p.timeline.audio_tracks[0].clips.push(c);
        let a = crate::plan::compile_audio(&p);
        let passes: Vec<(f64, f64, f64)> = a.tracks[0].events[0].passes.iter().map(|s| (s.pos, s.dur, s.in_point)).collect();
        assert_eq!(passes, [(0.0, 3.0, 2.0), (3.0, 1.0, 2.0)]);
        // An event of the file turned into a subclip keeps showing the same frames.
        let mut q = Project::new("t");
        q.settings.frame_rate = 30.0;
        q.media_pool.push(m.clone());
        let mut e = Clip::from_media(&m, 1.0);
        (e.in_point, e.duration) = (4.0, 2.0);
        let id = e.id.clone();
        q.timeline.video_tracks[0].clips.push(e);
        let before: Vec<_> = (30..90).map(|n| sf(&q, n)).collect();
        let sub = subclip_event(&mut q, &id).unwrap();
        let e = q.clip(&id).unwrap();
        assert_eq!((e.media_id.as_deref(), e.in_point), (Some(sub.as_str()), 0.0));
        assert_eq!((30..90).map(|n| sf(&q, n)).collect::<Vec<_>>(), before);
    }

    /// R4a: Velocity. Constant 200% plays 2 s of media a second; a ramp 100% -> 0% over 1 s plays half a second; a
    /// freeze holds the frame at the cursor; a forward trim and a split keep each frame where it was.
    #[test]
    fn velocity_drives_the_source_time() {
        let key = |t, v, curve| Keyframe { t, v, curve };
        let mut c = clip(10.0, 6.0, 1.0);
        c.envelopes.push(Envelope { kind: EnvKind::Velocity, points: Keyframes { keys: vec![key(0.0, 2.0, Curve::Linear)] } });
        assert_eq!([src_time(&c, 10.0), src_time(&c, 11.0), src_time(&c, 13.0)], [1.0, 3.0, 7.0]);
        c.envelopes[0].points.keys = vec![key(0.0, 1.0, Curve::Linear), key(1.0, 0.0, Curve::Linear)];
        assert!((src_time(&c, 11.0) - 1.5).abs() < 1e-12 && (src_time(&c, 15.0) - 1.5).abs() < 1e-12);
        // Reversed: the same span, played from its end.
        c.reverse = true;
        assert!((src_time(&c, 10.0) - 1.5).abs() < 1e-12 && (src_time(&c, 16.0) - 1.0).abs() < 1e-12);
        c.reverse = false;
        // Freeze Frame at Cursor on a plain event: 100% up to the cursor, then the frame there holds.
        let mut p = Project::new("t");
        let mut e = clip(10.0, 6.0, 1.0);
        let id = e.id.clone();
        e.envelopes.clear();
        p.timeline.video_tracks[0].clips.push(e);
        assert!(freeze_frame(&mut p, std::slice::from_ref(&id), 12.0));
        let e = p.clip(&id).unwrap();
        assert_eq!([src_time(e, 11.0), src_time(e, 12.0), src_time(e, 13.0), src_time(e, 15.9)], [2.0, 3.0, 3.0, 3.0]);
        let fps = 30.0;
        let frame = |p: &Project, t: f64| crate::plan::frame_at(src_time(p.clip(&id).unwrap(), t), fps);
        assert!((360..480).all(|n| frame(&p, n as f64 / fps) == 90), "frame 90 (3 s) holds");
        // A second freeze earlier keeps the speed before it and holds from there on (the first freeze point stays).
        assert!(freeze_frame(&mut p, std::slice::from_ref(&id), 11.0) && src_time(p.clip(&id).unwrap(), 14.0) == 2.0);
        // Trim the start 1 s later and split: the frames stay where they were on the timeline.
        let before = p.clip(&id).unwrap().clone();
        let mut t = before.clone();
        trim_left(&mut t, &before, 10.5, F, None);
        for x in [10.5, 10.9, 11.0, 12.0, 15.0] {
            assert!((src_time(&t, x) - src_time(&before, x)).abs() < 1e-9, "{x}");
        }
        let (a, b) = split_clip(&before, 10.5).unwrap();
        assert!([10.0, 10.25].iter().all(|&x| (src_time(&a, x) - src_time(&before, x)).abs() < 1e-9));
        assert!([10.5, 10.75, 11.0, 14.0].iter().all(|&x| (src_time(&b, x) - src_time(&before, x)).abs() < 1e-9));
        // Remove: Insert/Remove Envelope › Velocity toggles.
        assert!(toggle_velocity(&mut p, std::slice::from_ref(&id)) && crate::velocity::of(p.clip(&id).unwrap()).is_none());
        assert!(toggle_velocity(&mut p, std::slice::from_ref(&id)) && p.clip(&id).unwrap().envelopes[0].points.keys[0].v == 1.0);
    }

    #[test]
    fn composite_mode_is_stored_and_replans() {
        let mut p = Project::new("t");
        let id = p.timeline.video_tracks[0].id.clone();
        let h = crate::content_hash(&p);
        assert!(set_composite(&mut p, &id, Composite::Screen));
        assert_eq!(p.timeline.video_tracks[0].composite, Composite::Screen);
        assert_ne!(crate::content_hash(&p), h);
        assert!(!set_composite(&mut p, &id, Composite::Screen), "unchanged");
        let audio = p.timeline.audio_tracks[0].id.clone();
        assert!(!set_composite(&mut p, &audio, Composite::Add), "audio tracks have no mode");
        p.timeline.video_tracks[0].locked = true;
        assert!(!set_composite(&mut p, &id, Composite::Add), "locked");
        // Saved and loaded with the project.
        let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.timeline.video_tracks[0].composite, Composite::Screen);
    }

    /// R17a acceptance: three clips with known start timecodes laid out on tracks of their own, lined up by timecode,
    /// the earliest at the cursor; a still and a clip without timecode are skipped.
    #[test]
    fn lay_out_tracks_by_timecode() {
        let mut p = media_project();
        let tc = |s: &str| crate::sync::parse_timecode(s, 25.0);
        p.media_pool[0].timecode = tc("01:00:02:00");
        p.media_pool[2].timecode = tc("00:59:59:12");
        let w = MediaItem {
            id: "w".into(),
            path: "w".into(),
            name: "w".into(),
            media_type: MediaType::Video,
            duration: 3.0,
            timecode: tc("01:00:10:06"),
            ..Default::default()
        };
        let none =
            MediaItem { id: "n".into(), path: "n".into(), name: "n".into(), media_type: MediaType::Video, duration: 3.0, ..Default::default() };
        p.media_pool.extend([w, none]);
        let (ids, skipped) = lay_out_tracks(&mut p, &[0, 1, 2, 3, 4], 1.0, |m| m.timecode);
        assert_eq!((ids.len(), skipped), (4, 2));
        let close = |got: Vec<(usize, f64, f64, String)>, want: &[(usize, f64, &str)]| {
            assert_eq!(got.len(), want.len(), "{got:?}");
            for (g, w) in got.iter().zip(want) {
                assert!(g.0 == w.0 && (g.1 - w.1).abs() < 1e-9 && g.3 == w.2, "{got:?}");
            }
        };
        // v (01:00:02:00) 2.52 s after a (00:59:59:12), w (01:00:10:06) 10.76 s after; each on new tracks.
        close(laid_out(&p, true), &[(1, 3.52, "v"), (2, 11.76, "w")]);
        close(laid_out(&p, false), &[(1, 3.52, "v"), (2, 1.0, "a")]);
        assert!(p.modified);
        let (ids, skipped) = lay_out_tracks(&mut p, &[4], 0.0, |m| m.timecode);
        assert!(ids.is_empty() && skipped == 1);
    }
}

mod project {
    use crate::project::*;

    /// R1: 29.97 is 30000/1001 exactly, so frame n lands on n after hours, and an hour holds 107892 frames.
    #[test]
    fn exact_rates_do_not_drift() {
        assert_eq!(
            [rate_ratio(29.97), rate_ratio(23.976), rate_ratio(59.94), rate_ratio(25.0), rate_ratio(12.5)],
            [(30000, 1001), (24000, 1001), (60000, 1001), (25, 1), (25, 2)]
        );
        assert_eq!(rate_ratio(exact_fps(29.97)), (30000, 1001));
        for n in [0, 1, 107_892, 323_676, 323_677, 1_000_003] {
            let t = frame_time(n, 29.97); // 323 676 is 3 h
            assert!((t * 30000.0 / 1001.0 - n as f64).abs() < 1e-6, "{n}");
            assert_eq!(crate::plan::frame_at(t, exact_fps(29.97)), n);
        }
        assert_eq!(format_timecode(frame_time(323_676, 29.97), 29.97), "03:00:00;00");
        // A render of 1 h at 29.97 writes 107892 frames; the 3 h point is frame 323 676 of the video plan.
        assert_eq!(crate::plan::frame_range((0.0, 3600.0), 29.97), (0, 107_892));
        assert_eq!(crate::plan::frame_range((0.0, 10_800.0), 29.97).1, 323_676);
        let mut p = Project::new("t");
        p.timeline.video_tracks[0].clips.push(Clip::new("c", 0.0, 1.0));
        assert_eq!(crate::plan::compile(&p).fps, 30000.0 / 1001.0);
    }

    #[test]
    fn new_audio_tracks_get_the_default_chain() {
        let t = Track::new("A", TrackKind::Audio);
        let ids: Vec<&str> = t.fx.iter().map(|f| f.plugin.as_str()).collect();
        assert_eq!(ids, ["milan.afx.gate", "milan.afx.eq", "milan.afx.compressor"]);
        // Neutral: each plug-in's DSP would pass the signal through.
        for f in &t.fx {
            let p = crate::plugins::eval(f, 0.0).unwrap();
            assert!(crate::afx::new(&f.plugin).unwrap().neutral(&p), "{}", f.plugin);
        }
        assert!(Track::new("V", TrackKind::Video).fx.is_empty());
        // A saved chain comes back with new instance ids (each track's FX state is its own).
        let saved = default_track_chain(Some(&t.fx));
        assert!(saved.iter().zip(&t.fx).all(|(a, b)| a.id != b.id && Fx { id: b.id.clone(), ..a.clone() } == *b));
        assert!(default_track_chain(Some(&[])).is_empty());
        // R18b: the video defaults set a new video track's height, compositing mode and FX (fresh instance ids).
        let fx = crate::plugins::new_fx(crate::plugins::find("milan.fx.gaussian_blur").unwrap(), None);
        let d = VideoDefaults { height: Some(90.0), composite: Some(Composite::Multiply), fx: Some(vec![fx.clone()]) };
        let mut v = Track::new("V", TrackKind::Video);
        d.apply(&mut v);
        assert!(v.height == 90.0 && v.composite == Composite::Multiply && v.fx.len() == 1 && v.fx[0].plugin == fx.plugin && v.fx[0].id != fx.id);
        let mut v2 = Track::new("V", TrackKind::Video);
        VideoDefaults::default().apply(&mut v2);
        assert!(v2.height == 0.0 && v2.composite == Composite::SourceAlpha && v2.fx.is_empty());
    }
}
