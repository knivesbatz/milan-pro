# Scripting

Milan Pro runs scripts from **Tools › Scripting**, as VEGAS Pro does. VEGAS's scripts are C# or JScript programs written
against VEGAS's .NET API (ScriptPortal.Vegas); Milan Pro cannot run them, since that API exists only inside VEGAS on
.NET (docs/REMAINING.md, R60: not feasible). Milan Pro's scripts are written in [Rhai](https://rhai.rs), a small
scripting language embedded in Rust (MIT OR Apache-2.0), against Milan Pro's own API below. Scripts that move events,
add markers and regions, export an EDL or subtitles, or queue renders are a few lines long; the bundled examples
(`assets/script-menu` in the source, the `Script Menu` folder of the install) show each part.

## Running scripts

- **Tools › Scripting › Run Script...** runs any `.rhai` file.
- The **script menu** (Tools › Scripting, under Rescan) lists the `.rhai` files of two folders by name: the user's
  `%APPDATA%\MilanPro\Script Menu` (create it and put scripts there) and the `Script Menu` folder beside
  `MilanPro.exe` (the examples the installer ships). A user's script with the same name as a bundled one replaces it.
  **Rescan Script Menu Folder** reads the folders again after a script was added or removed.
- A script of the script menu is a command like any other: **Options › Customize Keyboard** lists it as
  `Tools.Scripting.<name>` and can give it keys (kept by file name), and the **Command Palette** finds it.
- A script runs on the open project, on the UI thread. **Everything it changes is one undo step**; Edit › Undo takes
  the whole script back. The status bar says `Run Script: <name>` (with the last line the script printed).
- **When a script fails** (a mistake in it, a `throw`, an edit that cannot be made), nothing it did is kept: the
  project stays as it was, and a box shows the error with its line and column. Exports it had already written stay
  written; renders it asked for are not queued.
- A script that runs longer than **10 seconds** or **200 million operations** is stopped the same way (an endless
  loop cannot freeze Milan Pro).

## The sandbox

A script can read and edit the open project and use the functions below. It cannot open, read, write or delete files
of its own, start programs, reach the network or load other scripts (`import` is refused). The exceptions are the
functions that use Milan Pro's own features on files the script names: the exports (only to files of their own type:
`.edl`, `.otio`, `.xml`, `.fcpxml`, `.srt`, `.vtt`), `insert_subtitles` (reads an `.srt`, `.vtt`, `.ass` or `.ssa`
file) and the renders (through the render queue, to files of the template's type). A relative file name is taken
from the project's folder; a project that was never saved needs full paths. Strings, arrays and maps have size limits
and calls nest at most 64 deep.

## The language in brief

```rhai
let n = 3;                       // variables; numbers are integers (3) or decimals (3.5)
const GAP = 0.5;                 // a constant
let names = ["a", "b"];          // arrays: names.len(), names.push("c"), names[0]
let m = #{ start: 1, end: 2 };   // maps (object literals): m.start
if n > 2 { print("big"); } else { print("small"); }
for e in project.events() { print(e.name); }
for i in 0..n { print(i); }      // 0, 1, 2
fn twice(x) { x * 2 }            // functions (they see only their arguments: use project() inside them)
print(`${n} events`);            // interpolation (back-ticks)
throw "Select an event first.";  // stop the script with an error (nothing is kept)
```

Arrays have `filter`, `map`, `sort`, `contains`, `is_empty`, `len` and more; see the
[Rhai book](https://rhai.rs/book/) for the whole language. Times are in seconds from the start of the timeline;
integers and decimals are both accepted wherever a number is.

## API reference

### `project` (`project()` inside a function)

| Property | | |
|---|---|---|
| `name`, `path` | read | The project's name and file (`""` when never saved) |
| `width`, `height`, `frame_rate` | read, write | Project Properties › Video (16-16384 pixels, 1-300 fps) |
| `sample_rate` | read | Project Properties › Audio |
| `duration` | read | The end of the last event |
| `title`, `artist`, `engineer`, `copyright`, `comments` | read, write | Project Properties › Summary |
| `cursor` | read, write | The edit cursor |
| `selection` | read, write | The time selection, `[start, end]`, or `()` for none |

| Method | Returns | |
|---|---|---|
| `tracks()`, `video_tracks()`, `audio_tracks()` | array of Track | Video tracks first, top to bottom |
| `add_video_track()`, `add_video_track(name)` | Track | Added below the other video tracks |
| `add_audio_track()`, `add_audio_track(name)` | Track | Added below the other audio tracks |
| `find_track(name)` | Track or `()` | |
| `events()` | array of Event | Every event, track by track |
| `selected_events()` | array of Event | The selected events |
| `select(events)`, `select_none()` | | Change the selection |
| `media()`, `find_media(name)` | array of Media / Media or `()` | Project Media |
| `markers()` | array of maps | `#{index, position, name}`, in time order |
| `add_marker(position)`, `add_marker(position, name)` | index | |
| `set_marker(index, position, name)`, `remove_marker(index)`, `clear_markers()` | | `index` as `markers()` gives it |
| `regions()` | array of maps | `#{index, start, end, length, name}`, in time order |
| `add_region(start, end)`, `add_region(start, end, name)` | index | |
| `set_region(index, start, end, name)`, `remove_region(index)`, `clear_regions()` | | |
| `format_time(t)` | string | `t` as the ruler shows it (its format and start time) |

### Track

| Member | | |
|---|---|---|
| `id`, `index`, `is_video`, `is_audio` | read | `index` counts from 0 among the tracks of its kind |
| `name`, `muted`, `solo`, `locked` | read, write | |
| `events()` | array of Event | In time order |
| `add_event(media, start)`, `add_event(media, start, length)` | Event | An event of `media` (its whole length unless given); a video track takes media with a picture, an audio track media with sound. Only this track gets an event (no grouped A/V pair) |
| `delete()` | | The track and its events |

### Event

| Member | | |
|---|---|---|
| `id`, `is_video`, `is_audio`, `end`, `rate` | read | |
| `track`, `media` | read | Its Track; its Media (`()` for generated media without a file) |
| `name`, `muted`, `locked`, `selected` | read, write | |
| `start` | read, write | Moves the event (and the events sync-linked to it), as a drag does |
| `length` | read, write | Trims its end (within its media, unless it loops) |
| `offset` | read, write | Where in its media it starts (a slip) |
| `fade_in`, `fade_out` | read, write | Fade lengths in seconds |
| `gain_db` | read, write | Audio events' level in dB (-96 to +24) |
| `split(at)` | Event or `()` | Splits it at timeline time `at`; returns the right half |
| `move_by(seconds)`, `move_to(track)` | | Along its track; to another track of its kind |
| `delete()` | | |

A locked event, or one on a locked track, cannot move, trim, split or be deleted (the script stops with an error).
A handle to an event that was deleted says so when used.

### Media

`id`, `name`, `path`, `duration`, `kind` (`"video"`, `"audio"`, `"image"`, `"unknown"`), `has_video`, `has_audio`,
`width`, `height`, `frame_rate`: all read only.

### Messages, exports, subtitles and renders

| Function | Returns | |
|---|---|---|
| `print(text)` | | A line of output: the last one shows in the status bar |
| `message(text)` | | A line shown in a box when the script ends |
| `export_edl(file)` | notes | File › Export › EDL (CMX 3600) |
| `export_as(format, file)` | notes | `"edl"`, `"otio"`, `"xmeml"` (FCP7 XML: `.xml`) or `"fcpxml"`; the notes list what did not translate (docs/INTERCHANGE.md) |
| `export_subtitles(file)`, `export_subtitles(file, track)` | count | File › Export › Subtitles: the Titles & Text events of `track` (else the first video track that has some) as `.srt` or `.vtt` |
| `export_region_subtitles(file)` | count | The named regions as subtitles (VEGAS's Export Regions as Subtitles script) |
| `insert_subtitles(file)` | count | Insert › Subtitles from File, on a new track |
| `insert_region_subtitles()` | count | Insert › Subtitles from Regions, on a new track |
| `render_templates()` | array of names | The render templates (built in, then yours) |
| `render(template, file)`, `render(template, file, start, end)` | file | Queues a render of the project (or of `start`-`end`) in the render queue |
| `batch_render(templates, base, mode)` | array of files | Tools › Scripting › Batch Render: each template over `"project"`, `"selection"` or each of the `"regions"`, to files named from `base` (a folder and a name prefix) as the dialog names them |

Renders are queued once the script has ended without an error, from the project as it was when the script asked;
the Render Queue window shows them (or the status bar, with Render in the background on).

## Examples

Markers at the start of the selected events:

```rhai
for e in project.selected_events() {
    project.add_marker(e.start, e.name);
}
```

A new track with the first media file three times, one second apart, faded in:

```rhai
let m = project.media()[0];
let t = project.add_video_track("Repeats");
let at = 0.0;
for i in 0..3 {
    let e = t.add_event(m, at, 2);
    e.fade_in = 0.25;
    at = e.end + 1;
}
```

Split every event under the cursor and mute the right halves:

```rhai
let at = project.cursor;
for e in project.events() {
    let right = e.split(at);
    if right != () { right.muted = true; }
}
```

Export the regions as subtitles and the timeline as an EDL beside the project, then render each region:

```rhai
if project.path == "" { throw "Save the project first."; }
export_region_subtitles(project.name + ".srt");
export_edl(project.name + ".edl");
let files = batch_render(["MP4 H.264 (AAC)"], project.name + "_", "regions");
message(`${files.len()} renders queued`);
```

The bundled examples: **Add Markers at Event Starts**, **Lay Out Selected Events End to End**, **Regions from
Markers**, **Export EDL**, **Export Regions as Subtitles** and **Batch Render Regions**.

## VEGAS scripts

VEGAS Pro 15 ships 17 scripts in its `Script Menu` folder (docs/REMAINING.md, section 4). The ones that matter are
built into Milan Pro as commands, and scripts can call them:

| VEGAS script | In Milan Pro |
|---|---|
| Batch Render | Tools › Scripting › Batch Render (R12); `batch_render` |
| Render Audio Tracks | Tools › Scripting › Render Audio Tracks (R12) |
| Resize Generated Media | Tools › Scripting › Resize Generated Media (R18b) |
| Export EDL | File › Export › EDL (R28); `export_edl`, and the Export EDL example |
| Export Regions as Subtitles | Insert › Subtitles from Regions, then File › Export › Subtitles (R39); `export_region_subtitles`, and the example of that name |
| Export Closed Captioning (DVD Architect, QuickTime, Windows Media Player, YouTube) | SRT and WebVTT subtitles (R39), which YouTube and current players take; CEA-608/708 captions are not feasible (section 6 of docs/REMAINING.md) |
| Group Video and Audio Events, Stereo to Mono | Edit › Group (Ctrl+G) and the audio event's Channels › Combine: commands, not script functions |
| Export Chapters, Promote Media Markers, Promote Closed Captioning, Remove Letterboxing, Add / Remove Timecode | Not ported |

A VEGAS script itself has to be rewritten in Rhai; no VEGAS script source is included here.

## For developers

The engine is `crates/milan-core/src/script.rs` (limits, errors, the script menu's folders scan) and
`crates/milan-core/src/script/api.rs` (the API); the app's part (menu, exports, renders) is `src/app/scripting.rs`.
Tests: `script::tests` (the API, rollback, limits, the sandbox, the folder scan) and `app::scripting::tests` (a menu
script as one undo step, and every bundled example run against the demo project).
