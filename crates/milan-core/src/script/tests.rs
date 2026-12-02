use super::*;
use crate::project::{Clip, MediaItem, MediaType};

/// A project with one 20 s video file (with sound) named "clip" in Project Media and one event of it on Video 1.
fn project() -> (Project, String) {
    let mut p = Project::new("Script test");
    let m = MediaItem {
        id: "m".into(),
        name: "clip".into(),
        path: "clip.mp4".into(),
        duration: 20.0,
        media_type: MediaType::Video,
        width: Some(1280),
        height: Some(720),
        frame_rate: Some(25.0),
        sample_rate: Some(48000),
        ..Default::default()
    };
    let c = Clip::from_media(&m, 0.0);
    let id = c.id.clone();
    p.timeline.video_tracks[0].clips.push(c);
    p.media_pool.push(m);
    (p, id)
}

fn go(src: &str, p: &Project) -> Outcome {
    run(src, p, &[], Rc::new(RefCell::new(NoHost)), Limits::default())
}

/// The calls a script made of its host.
#[derive(Default)]
struct Rec(Vec<String>);

impl Host for Rec {
    fn export(&mut self, p: &Project, format: &str, path: &Path) -> Result<Vec<String>, String> {
        self.0.push(format!("export {format} {} {}", path.display(), p.timeline.markers.len()));
        Ok(vec!["a note".into()])
    }
    fn export_subtitles(&mut self, _: &Project, track: Option<usize>, path: &Path) -> Result<usize, String> {
        self.0.push(format!("subtitles {track:?} {}", path.display()));
        Ok(2)
    }
    fn export_region_subtitles(&mut self, p: &Project, path: &Path) -> Result<usize, String> {
        self.0.push(format!("region subtitles {}", path.display()));
        Ok(p.timeline.regions.len())
    }
    fn insert_subtitles(&mut self, _: &mut Project, path: &Path) -> Result<usize, String> {
        self.0.push(format!("insert {}", path.display()));
        Ok(0)
    }
    fn insert_region_subtitles(&mut self, p: &mut Project) -> Result<usize, String> {
        p.timeline.add_video_track();
        p.mark_modified();
        Ok(1)
    }
    fn render_templates(&self) -> Vec<String> {
        vec!["WAV audio only".into()]
    }
    fn render(&mut self, _: &Project, template: &str, out: &Path, range: (f64, f64)) -> Result<PathBuf, String> {
        self.0.push(format!("render {template} {} {range:?}", out.display()));
        Ok(out.to_path_buf())
    }
    fn batch_render(&mut self, _: &Project, templates: &[String], base: &Path, mode: &str) -> Result<Vec<PathBuf>, String> {
        self.0.push(format!("batch {templates:?} {} {mode}", base.display()));
        Ok(vec![base.with_extension("wav")])
    }
}

/// A script adds a track and events, moves, trims and splits them, adds markers and a region, selects, and reads the
/// project's properties; all of it comes back as one edited project.
#[test]
fn a_script_adds_tracks_events_and_markers() {
    let (p, first) = project();
    let src = r#"
        let v = project.add_video_track("Script V");
        let m = project.find_media("clip");
        let a = v.add_event(m, 1, 4);
        let b = v.add_event(m, 10);
        a.start = 2;            // an integer time
        b.move_by(-1.5);
        a.length = 3.0;
        let right = a.split(3.5);
        right.name = "right half";
        project.add_marker(2, "Start");
        project.add_marker(9.5);
        project.add_region(2, 5, "Intro");
        a.selected = true;
        let audio = project.add_audio_track();
        let c = audio.add_event(m, 0, 2);
        c.fade_in = 0.5;
        project.cursor = 4;
        print(`${project.tracks().len()} tracks, ${project.width}x${project.height} at ${project.frame_rate}`);
        print(`${project.events().len()} events, first ${project.video_tracks()[0].events()[0].name}, ${project.media()[0].kind}`);
        if v.index != 1 || !v.is_video || a.track != v || a.media != m { throw "handles" }
        if project.markers()[1].name != "Marker 2" || project.regions()[0].length != 3.0 { throw "markers" }
    "#;
    let out = go(src, &p);
    assert_eq!(out.error, None);
    assert_eq!(out.output, ["4 tracks, 1920x1080 at 29.97", "5 events, first clip, video"]);
    let q = out.project.expect("edited");
    assert!(q.modified);
    let v = &q.timeline.video_tracks[1];
    assert_eq!(v.name, "Script V");
    let spans: Vec<(f64, f64, &str)> = v.clips.iter().map(|c| (c.position, c.duration, c.name.as_str())).collect();
    assert_eq!(spans, [(2.0, 1.5, "clip"), (3.5, 1.5, "right half"), (8.5, 20.0, "clip")]);
    assert_eq!(q.timeline.audio_tracks[1].clips[0].fade_in, 0.5);
    assert_eq!(q.timeline.markers.iter().map(|m| (m.position, m.name.as_str())).collect::<Vec<_>>(), [(2.0, "Start"), (9.5, "Marker 2")]);
    assert_eq!((q.timeline.regions[0].start, q.timeline.regions[0].end), (2.0, 5.0));
    assert_eq!(out.selection, Some(vec![v.clips[0].id.clone()]));
    assert_eq!(out.cursor, Some(4.0));
    // The event that was there is untouched, and the live project is too.
    assert_eq!(q.clip(&first).map(|c| c.position), Some(0.0));
    assert_eq!(p.timeline.video_tracks.len(), 1);
}

/// A script that only reads (or moves the cursor) changes no project: nothing for the undo history.
#[test]
fn reading_is_no_edit() {
    let (p, id) = project();
    let out = run(
        "let e = project.selected_events()[0]; print(e.name + ' ' + e.length); project.cursor = e.end; project.selection = [1, 2];",
        &p,
        std::slice::from_ref(&id),
        Rc::new(RefCell::new(NoHost)),
        Limits::default(),
    );
    assert_eq!(out.error, None);
    assert!(out.project.is_none() && out.selection.is_none());
    assert_eq!((out.cursor, out.time_selection, out.output), (Some(20.0), Some(Some((1.0, 2.0))), vec!["clip 20.0".to_string()]));
}

/// An error rolls the whole script back and says where it happened: the line and column, inside the function.
#[test]
fn an_error_rolls_back_and_says_where() {
    let (p, id) = project();
    let src = "project.add_marker(1);\nfn bad(e) {\n    e.start = -1;\n}\nbad(project.events()[0]);\n";
    let out = go(src, &p);
    let e = out.error.expect("an error");
    assert!(out.project.is_none());
    assert_eq!((e.line, e.message.as_str()), (Some(3), "the start cannot be before 0 (-1) (in function bad)"), "{e}");
    assert!(e.to_string().starts_with("Line 3, column "), "{e}");
    // A thrown error, a syntax error, a locked event and a deleted one.
    let e = go("project.add_video_track();\nthrow \"stop here\";", &p).error.unwrap();
    assert_eq!((e.line, e.column, e.message.as_str()), (Some(2), Some(1), "stop here"));
    let e = go("let x = ;", &p).error.unwrap();
    assert!(e.line == Some(1) && e.message.starts_with("Syntax error"), "{e}");
    assert_eq!(check("let x = ;").unwrap_err(), e);
    assert!(check("let x = 1;").is_ok());
    let mut locked = p.clone();
    locked.timeline.video_tracks[0].clips[0].locked = true;
    let e = go("project.events()[0].move_by(1);", &locked).error.unwrap();
    assert_eq!(e.message, "event \"clip\" is locked");
    let e = go("let e = project.events()[0]; e.delete(); e.name", &p).error.unwrap();
    assert!(e.message.contains("the event is gone"), "{e}");
    assert!(go(&format!("if project.events()[0].id != \"{id}\" {{ throw 1 }}"), &p).error.is_none());
}

/// An endless loop stops at the operation limit, or at the time limit, with an error rather than a frozen app.
#[test]
fn limits_stop_an_endless_loop() {
    let (p, _) = project();
    let few = Limits { max_operations: 10_000, max_time: Duration::from_secs(60) };
    let out = run("let n = 0; loop { n += 1; }", &p, &[], Rc::new(RefCell::new(NoHost)), few);
    assert!(out.error.unwrap().message.contains("stopped after 10000 operations"));
    let quick = Limits { max_operations: 0, max_time: Duration::from_millis(50) };
    let t = Instant::now();
    let out = run("project.add_marker(1); while true {}", &p, &[], Rc::new(RefCell::new(NoHost)), quick);
    assert!(out.error.unwrap().message.contains("stopped after 0.05 seconds") && out.project.is_none());
    assert!(t.elapsed() < Duration::from_secs(5));
    // A string that keeps doubling hits the size limit.
    let out = go("let s = \"x\"; loop { s += s; }", &p);
    assert!(out.error.is_some());
}

/// What `print`, `debug` and `message` say is capped: a script printing a big string in a loop kept every copy (20 MB
/// here; a `loop` filled gigabytes before the time limit stopped it). Past the cap one line says the rest is left out.
#[test]
fn output_is_capped() {
    let (p, _) = project();
    let out = go("let s = \"\"; s.pad(10000, 'x'); for i in 0..2000 { print(s); debug(s); } message(\"done\");", &p);
    assert_eq!(out.error, None);
    let bytes: usize = out.output.iter().map(String::len).sum();
    assert!(bytes <= MAX_OUTPUT.0 + 100 && out.output.len() < 200, "{bytes} bytes in {} lines", out.output.len());
    assert!(out.show && out.output.last().is_some_and(|l| l.contains("left out")));
    // Many short lines stop at the line cap.
    let out = go("for i in 0..20000 { print(i); }", &p);
    assert_eq!((out.output.len(), out.output[9_999].as_str()), (MAX_OUTPUT.1 + 1, "9999"));
}

/// The sandbox: no modules, no file or process functions; exports only write files of their own type, relative to the
/// project's folder; a host that cannot export says so.
#[test]
fn the_sandbox_has_no_file_access_but_the_exports() {
    let (mut p, _) = project();
    for src in ["import \"other\" as o;", "read_file(\"C:/Windows/win.ini\")", "open(\"x.txt\")", "system(\"cmd\")", "exec(\"cmd\")"] {
        assert!(go(src, &p).error.is_some(), "{src} ran");
    }
    let e = go("export_edl(\"C:/Windows/win.ini\")", &p).error.unwrap();
    assert!(e.message.contains("must be a .edl file"), "{e}");
    let e = go("export_edl(\"cut.edl\")", &p).error.unwrap();
    assert!(e.message.contains("not saved"), "{e}");
    let e = go("export_edl(\"C:/cut.edl\")", &p).error.unwrap();
    assert!(e.message.contains("not available here"), "{e}");
    // A saved project: relative names land beside it; the host gets the project as the script left it.
    let dir = std::env::temp_dir().join("milan-agent").join("r60").join("sandbox");
    p.path = Some(dir.join("show.mnle"));
    let rec = Rc::new(RefCell::new(Rec::default()));
    let src = r#"
        project.add_marker(1);
        let notes = export_as("EDL", "cut.edl");
        export_as("xmeml", "cut.xml");
        export_subtitles("subs.srt");
        export_subtitles("subs.vtt", project.video_tracks()[0]);
        project.add_region(1, 2, "R");
        let n = export_region_subtitles("regions.srt");
        render("WAV audio only", "mix.wav");
        render("WAV audio only", "part.wav", 1, 3);
        let outs = batch_render(render_templates(), "out/show_", "regions");
        print(`${notes[0]} ${n} ${outs.len()}`);
    "#;
    let out = run(src, &p, &[], rec.clone(), Limits::default());
    assert_eq!(out.error, None);
    assert_eq!(out.output, ["a note 1 1"]);
    let d = dir.display();
    assert_eq!(
        rec.borrow().0,
        [
            format!("export edl {d}\\cut.edl 1"),
            format!("export xmeml {d}\\cut.xml 1"),
            format!("subtitles None {d}\\subs.srt"),
            format!("subtitles Some(0) {d}\\subs.vtt"),
            format!("region subtitles {d}\\regions.srt"),
            format!("render WAV audio only {d}\\mix.wav (0.0, 20.0)"),
            format!("render WAV audio only {d}\\part.wav (1.0, 3.0)"),
            format!("batch [\"WAV audio only\"] {d}\\out/show_ regions"),
        ]
    );
    for bad in
        ["export_as(\"aaf\", \"x.aaf\")", "export_subtitles(\"x.txt\")", "insert_subtitles(\"missing.srt\")", "batch_render([], \"x_\", \"project\")"]
    {
        assert!(run(bad, &p, &[], rec.clone(), Limits::default()).error.is_some(), "{bad}");
    }
    // A host's edit is part of the run (one undo step with the script's own).
    let out = run("insert_region_subtitles()", &p, &[], rec, Limits::default());
    assert_eq!(out.project.map(|q| q.timeline.video_tracks.len()), Some(2));
}

/// The script menu: .rhai files of each folder by name, a user's copy hiding a bundled one; ids follow the file name.
#[test]
fn scan_lists_scripts_by_name() {
    let root = std::env::temp_dir().join("milan-agent").join("r60").join(format!("scan-{}", std::process::id()));
    let (user, bundled) = (root.join("user"), root.join("bundled"));
    for (d, f) in [(&user, "b script.rhai"), (&user, "Zed.RHAI"), (&user, "notes.txt"), (&bundled, "B Script.rhai"), (&bundled, "a.rhai")] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join(f), "print(1);").unwrap();
    }
    let s = scan(&[user.clone(), bundled.clone(), root.join("missing")]);
    let names: Vec<(&str, bool)> = s.iter().map(|m| (m.name.as_str(), m.path.starts_with(&user))).collect();
    assert_eq!(names, [("a", false), ("b script", true), ("Zed", true)]);
    assert_eq!(s[1].id, menu_id(Path::new("C:/elsewhere/B SCRIPT.rhai")));
    assert_ne!(s[0].id, s[1].id);
    for f in ["b script.rhai", "Zed.RHAI", "notes.txt"] {
        std::fs::remove_file(user.join(f)).unwrap();
    }
    for f in ["B Script.rhai", "a.rhai"] {
        std::fs::remove_file(bundled.join(f)).unwrap();
    }
    for d in [&user, &bundled, &root] {
        std::fs::remove_dir(d).unwrap();
    }
}

/// The examples of docs/SCRIPTING.md run (those that need no host).
#[test]
fn the_documented_examples_run() {
    let (p, id) = project();
    // A Windows checkout (core.autocrlf) has CRLF line endings.
    let doc = include_str!("../../../../docs/SCRIPTING.md").replace("\r\n", "\n");
    let blocks: Vec<&str> = doc.split("```rhai\n").skip(1).map(|b| &b[..b.find("```").unwrap()]).collect();
    assert_eq!(blocks.len(), 5);
    // The language tour ends in a throw.
    let tour = go(blocks[0], &p);
    assert_eq!((tour.error.map(|e| e.message), tour.output.len()), (Some("Select an event first.".into()), 6));
    for b in &blocks[1..3] {
        let out = run(b, &p, std::slice::from_ref(&id), Rc::new(RefCell::new(NoHost)), Limits::default());
        assert!(out.error.is_none() && out.project.is_some(), "{b}: {:?}", out.error);
    }
    // Split at the cursor: the right half muted.
    let mut q = p.clone();
    q.timeline.cursor_position = 5.0;
    let out = go(blocks[3], &q).project.unwrap();
    let c = &out.timeline.video_tracks[0].clips;
    assert!(c.len() == 2 && !c[0].muted && c[1].muted && c[1].position == 5.0);
    // The exports and renders, through a host.
    q.path = Some(std::env::temp_dir().join("milan-agent").join("r60").join("doc.mnle"));
    let rec = Rc::new(RefCell::new(Rec::default()));
    let out = run(blocks[4], &q, &[], rec.clone(), Limits::default());
    assert!(out.error.is_none() && out.show && out.output == ["1 renders queued"], "{out:?}");
    assert_eq!(rec.borrow().0.len(), 3);
}
