# Changelog

What changed in each Milan Pro release. Entries 0.2.0 to 0.7.0 are taken from the GitHub release notes; 0.8.0 from the
batches it merged (its release notes are written when it is published). Batch numbers (R..) refer to
[docs/REMAINING.md](docs/REMAINING.md). Versions follow [semantic versioning](https://semver.org) while below 1.0:
the minor number for feature releases, the patch number for fixes.

## Unreleased

### Added
- **OFX 1.5 colour management:** Milan Pro tells colour-managed OFX plug-ins (the Basic and Core styles of the
  native ACES 1.3 config) the colourspace of its pictures: Gamma 2.2 Rec.709 in 8-bit projects, Linear Rec.709,
  ACEScg, ACES2065-1, ACEScc or ACEScct in 32-bit float ones. A plug-in that prefers another of these gets its
  pictures converted at its float depths, and its output converted back.
- **OFX OpenGL render:** plug-ins that render only with OpenGL now work. The plug-in host gives them an OpenGL
  context (on a window that is never shown) and their pictures as textures, and reads their output back.
- **Set Default Track Properties** on an audio track now also saves Volume, Pan Type, Input Monitor, Height and
  Automation Mode for new audio tracks, as well as Track FX.
- **Slideshow Creator:** Rotate Left / Right buttons on the Pictures tab, and Pan/Zoom styles on the Settings tab
  (Zoom In, Zoom Out, Pan Left to Right, Pan Right to Left, Random) that move each picture slowly with Pan/Crop.
- **Skin tone line** on the vectorscope (Video Scopes › the vectorscope's Skin Line setting): the 123° line where
  skin of every complexion falls once the picture is balanced.

### Changed
- The user manual (features, installing, updates, plug-ins, building) moved from the README to
  [docs/MANUAL.md](docs/MANUAL.md); Help › Download User Manual opens it.

### Fixed
- Synchronize Audio to Align Events now matches reversed events as they play, instead of reporting that they have
  no audio.
- Multicamera editing: a Ctrl choice now crossfades the multicamera audio too (with Edit Multicamera Audio with
  Video on), instead of cutting the sound where the picture dissolves.
- In a 32-bit float project, an OFX plug-in that reads other frames (denoisers, echoes, frame blends) now gets them
  in float, in the project's working space. It used to get them as 8-bit video, which looked wrong in linear-light
  and ACES projects.
- Apply Non-Real-Time Event FX on an event with a playback rate other than 1 now keeps its FX keyframes where they
  were heard (they were stretched by the rate).

## 0.20.1

### Fixed
- **Full-screen preview (Preview on External Monitor, Alt+Shift+4) fills the screen.** "Scale output to fit
  display" is now on by default, so a 4:3 (or any) project is shown as large as the display allows in its own shape,
  with black bars at the sides, never stretched or cropped. Before, it was off and a 640×480 or 720×480 project
  showed one video pixel per screen pixel, a small box in the middle. Preferences saved with the old default open
  fitted; Options › Preferences › Preview Device still turns it off.
- **Non-square pixels on the full-screen preview:** projects with a pixel aspect ratio other than 1 (720×480 DV) are
  shown in their true shape instead of slightly too wide.

## 0.20.0

### Changed
- **1993 branding:** Milan Pro's icon, startup splash, Help › About banner, installer pictures and README header
  are redone as 1993 Windows retail software, to match the 1993 look of the app.
  - **Icon:** the Milan reel and play button redrawn as pixel art in the 16 Windows 3.1 colours (blue reel, yellow
    play button, black outline), drawn separately at 16 and 32 pixels. The large sizes are the 32-pixel icon
    enlarged by whole pixels, so they stay blocky like a real 1993 icon.
  - **Splash and panels:** a raised silver panel with a ray-traced still life in a sunken frame, "Milan Pro" in navy
    bold italic with a hard shadow, and "This copy is licensed to: Open-source edition".
  - **The still life:** a blue reel, a chrome ball and a strip of film on a checkerboard, rendered the way 1993 desktop
    ray tracers did it (jagged edges, hard shadows, plastic highlights) and reduced to 256 colours.
  - **Startup progress:** the splash shows the version, a status line and the navy Windows 3.1 Setup gauge with its
    percentage.
- **About box credits** describe the 1993 interface instead of the 2005-2007 one.
- **Japanese headings with English subtitles:** the menu bar (ファイル(F) / File, 編集(E) / Edit…), window and
  dialog titles, dialog page tabs, docked-window tabs and title pills, dialog group headings (Start, Recent
  projects…) and the Pan/Crop and Track Motion categories show their Japanese name with the English name in small
  type under or beside it. Japanese titles and active tabs are emboldened the way Japanese Windows did. The
  Japanese face is MS Gothic, else Yu Gothic or Meiryo, loaded from Windows; without one everything stays English.
  The menu bar, title bars and tab rows are 10 px taller, and every window grows by the same amount, so no dialog
  loses room.

### Fixed
- **Project Properties scaling:** at 125-200 % on a 768-line or 4:3 display the dialog's page ran under its OK /
  Cancel / Apply row and the Apply button was cut off. The page now fits above the buttons and scrolls when the
  window is too short, the buttons always line up with the window's right edge, and combo boxes never get wider
  than their row (a long choice ends in "…"). Every tabbed dialog gets the same fix.
- **Welcome dialog:** its "Show this dialog at startup" box and Close button were cut off under the new splash.

## 0.19.1

### Fixed
- **Text and controls no longer run past a window's edge:** in a narrow FX window the Preset row wraps (Animate and
  Automation... move to a second line, the preset list gives up width first), the parameter names' column narrows
  (down to 80 points) so each value and its arrows stay inside, and the plug-in notes wrap at the window's width.
  No dialog or tool window draws past its own edges any more.
- **Values clear their spin arrows:** number fields leave a gap between the value and the up/down arrows.
- **Every checkbox has the 1993 X:** the FX chain's bypass boxes, the Edit Details grid, the AE-format switch in the
  Plug-In Manager and a greyed preference still drew a tick.

## 0.19.0

### Changed
- **Scaling on small and 4:3 screens:** on a narrow window (1024x768, 1280x960) the Project Media and Explorer
  column keeps a usable share of the width (up to 30 %, at most 320 points); the wide columns beside it give way and
  the Master Bus keeps its width. Wide screens look as before.
- **Render As templates follow the dialog's size:** as many columns as fit, tiles sharing the width, and a
  description too long for its tile ends in "…" instead of being cut through a line. Making the dialog taller makes
  the template list and the category tree taller.
- **Resizing is easier to catch:** the edges a dialog or tool window resizes by are 6 points wide (4 before) and its
  size box 18 (15).
- **A more authentic 1993 look:** checkboxes are plain white boxes with a black outline, ticked with an X as on a
  1993 Macintosh; radio buttons are a black ring with a solid black dot; dialogs, menus and pop-ups cast a hard black
  shadow down and to the right. Nothing moves: only how things are drawn changed.

## 0.18.0

### Added
- **Highlight Glow** (Video FX › Light): glows the brightest parts of the picture (light beams, the sun, sparks)
  over a radius you set in pixels, while **Protect skin tones** keeps bright faces from glowing. **Glow from** keys on
  brightness, or on the brightest channel for saturated coloured beams (a blue sky does not glow with Brightness);
  **Show what glows** shows only the glow source while you set the threshold. Presets: 90s Anime Beam, Coloured
  Energy Beam, 90s Anime Sun, Tight Sparkle and Dreamy Bloom. Runs on the GPU, matching the CPU exactly.

### Fixed
- **Large commercial OFX suites (such as NewBlueFX TotalFX 7) are no longer dropped by the plug-in scan:** a suite
  that starts its engine or checks its licence while loading had 10 s to load and 2 s per effect, and was listed as
  failed when it took longer. It now gets 2 minutes to load, a minute for the first effect and 15 s for each one
  after; a file whose effects keep not answering is left out after three. Plug-in folders are searched 6 levels
  deep (4 before). Plug-ins that failed in an earlier scan are read again once after updating.

## 0.17.0

### Added
- **Resizable windows:** every dialog and tool window (Render As, Preferences, Project Properties, the FX window,
  Pan/Crop, Track Motion and the rest) resizes by its right and bottom edges and by the size box in its bottom-right
  corner. It keeps its size while Milan Pro runs; double-click the size box for the default. Dialogs never shrink
  below their designed size, their pages grow with them, and tool windows lay out to the room they have.
- **AE-format effects with their own data:** effects that keep a look or preset as arbitrary data (as commercial
  suites for Premiere Pro do) now get it: each instance has its own copy, saved with the project and restored when it
  is opened again.

### Changed
- **AE-format effects are on by default:** effect suites installed for Premiere Pro or After Effects are scanned
  from the shared Adobe plug-in folders and show in the Video FX window, without turning on the experimental switch
  first (it can still be turned off in Plug-In Manager › Folders). Commercial suites such as NewBlueFX TotalFX 7 for
  Adobe have not been tested with Milan Pro yet: an effect that needs something Milan Pro does not provide says so in
  the FX window.
- **Loop (render) region ends are easier to catch:** each end can be dragged anywhere above it on the ruler band (the
  loop bar, the marker bar and the time ruler), with a resize pointer; dragging one end past the other carries on.

## 0.16.0

### Added
- **FX Packages everywhere a chain is:** the FX window's fx+ menu lists FX Packages (built-in and yours), so a package
  goes on any video chain: an event, a track, Video Output or Media FX. A Video FX tile or package dropped on a video
  file in Project Media goes on its Media FX; a package double-clicked in the Video FX window with no video event
  selected goes on the selected video track.

### Changed
- **The 1993 look:** Milan Pro now looks like a 1993 video editor on a Macintosh: Avid-grey chrome with hard square
  bevels and black outlines, white value fields and bins with black type, the inverted black selection, slate-blue
  timeline lanes and troughs, flat pinstriped captions, square corners. Window layouts are unchanged.
- **One look, no themes:** the Dark theme and Preferences › Display › Theme are gone (preferences saved with either
  theme still load).
- **Filter Packages by date created:** FX Packages list oldest first (the built-in ones, then yours in the order you
  saved them; saving over one keeps its place).
- **The FX window sizes itself to the window:** the chain's plug-ins wrap onto more rows beside Save As / fx+ / fx×
  instead of running under them (at 150 % and up), and the parameter sliders take the window's width.

## 0.15.0

### Added
- **Expanded A/B track view (VEGAS):** Expand Track Layers now shows VEGAS's transition row between the A and B rows:
  transitions sit there with their names, a plain crossfade shows as two crossing fade lines, and a double-click on a
  transition there opens its properties.
- **Numpad keys (VEGAS):** the numeric keypad's keys work apart from the digit row (with NumLock off everywhere, and
  on Windows with NumLock on too), so Num 1 / 3 / 4 / 6 nudge and trim, Num 7 / 9 pick edges and Num 5 enters Expanded
  Edit Mode; in edge-trimming mode Ctrl, Alt and Ctrl+Alt with Num 1 / 3 / 4 / 6 time-stretch, slip-trim and roll the
  selected edge (one undo step each).
- **Drag a track group by its header (VEGAS):** the group's tracks of that kind move as one block (a drop never
  splits another group); member track headers are indented under the group's header.
- **Time stretch/pitch shift Method (VEGAS):** Event Properties › Method on audio events: Time stretch (the pitch
  stays) or None (resample: the pitch follows the playback rate).
- **Sync link mark:** events in a sync link show a chain mark, gold on the parent and white on its linked events.
- **Edit Details columns and Snap Offset (VEGAS):** drag a heading to move its column, right-click the headings to
  show or hide columns, save and recall column presets per view; the Snap Offset column sets a point inside an event
  that snaps when it is moved, as its edges do.
- **Mask feather types and the Mask Generator (VEGAS):** each Pan/Crop mask path's feather lies In, Out or across
  (Both) its edge; the Mask Generator compositor masks the tracks below by the layer's luminance, alpha or a colour
  channel, with Low / High in and Invert.
- **Bus Solo (VEGAS):** busses and assignable FX chains have a Solo on the Mixing Console and the Audio Bus Tracks;
  while one is soloed the master hears only what goes through it.
- **Out-of-sync offset on events (VEGAS):** an event out of step with the other half of its grouped A/V pair shows
  the offset, signed, in short timecode ("+0:05") white on red at its upper left, on both halves.
- **Edge-trimming mode by double-click (VEGAS):** a double-click on an event's edge selects that edge for trimming,
  as [ and ] do, with the cursor on it.
- **Reset Pitch (Ctrl+Shift+=, VEGAS):** the selected audio events play at their own pitch again (one undo step); a
  pitch-shifted event's name shows the change in semitones, "(pitch +2.00)".
- **Create Subclip names the subclip (VEGAS's dialog):** the event menu's and the Trimmer's Create Subclip ask for the
  name first (opening with "<media> Subclip n"); OK makes and names it in one undo step.
- **WAV cue points and media regions:** a WAV file's cue points import as its media markers with their labels, and
  its regions (cue points with a length, as Sound Forge and VEGAS write them) as media regions, drawn on its events
  and in the Trimmer; kept in the project and read again by Refresh.
- **Edit Details Timecode In / Out and Tape Name (VEGAS):** the Events views show the source timecode each event
  plays from and to (from the media's start timecode) and the media's reel or tape name.
- Open in / Open Copy in Audio Editor name the preferred audio editor once one is chosen ("Open in Sound Forge").
- **OFX parameter interacts and curves:** an OFX plug-in's own parameter controls (`kOfxParamPropInteractV1`) are
  drawn in the FX window at the size they ask for and take the pen, keys and focus (one undo step per drag); OFX
  parametric (curve) parameters run (the whole parametric parameter suite) with a curve editor in the FX window (the
  plug-in's own background behind the curves), are kept in the project and keyed as whole curves when they animate.
  A crash in a parameter interact bypasses the plug-in like any other.
- **Side-chain inputs for VST3 and CLAP effects:** an effect with a side-chain input (a VST3 aux bus, a CLAP input
  port that is not main) shows Side-chain: None / Track 2 / Bus A... in the audio FX window on a track, bus or the
  master; it hears that track or bus after its FX and before its fader, rendered first and lined up sample-exactly by
  plug-in delay compensation. A loop is refused with the reason. Kept in the project.
- **Sample-accurate automation for VST3 and CLAP effects:** keyframes and FX automation envelopes move a plug-in's
  parameters within a block (a point every 32 samples and at every key: VST3 parameter-change queue points, CLAP value
  events at their sample), no longer once per 1024-sample block.
- **External Control (R59):** a Mackie Control surface over MIDI (Preferences › External Control & Automation: the
  device type and its MIDI input and output; Options › External Control turns it on). Play, Stop, Record, Rewind,
  Fast Forward and Cycle (Loop Playback); the jog wheel moves the cursor a frame a click (a second with Scrub lit);
  eight strips on a bank of the tracks: fader = volume (a video track's level), V-Pot = pan, Mute, Solo, Select, Bank
  and Channel ◄ ►, the master fader; motor faders, lamps, pan rings, track names and the timecode go back to it. A
  fader move is one undo step.
- **Clean Project Media (R45b):** Tools › Clean Project Media... lists the media no event uses (an inactive take's
  media and a used subclip's parent count as used) and removes them from Project Media as one undo step; the files
  stay on disk.
- **Master display (R40b):** Project Properties › Advanced › Master display (None, P3-D65 1000 nits, BT.2020 1000
  nits, BT.2020 4000 nits, Custom...) with MaxCLL / MaxFALL: the mastering display metadata HDR10 renders write to
  HEVC (x265) and AV1 (SVT-AV1). ProRes and the hardware encoders cannot carry it and are tagged only.
- **Media long tail (R57):** Media FX on a file of Project Media (run before every event's Event FX; Video FX, or
  Audio FX on sound-only media), from Project Media, the video event menu and Tools › Video; Rotate 90° Clockwise /
  Counterclockwise; Add at Project Frame Rate, Select Timeline Events, Match Project Video Settings, Rename, Refresh,
  Open Parent Media in Trimmer and View › Auto-Size Columns in Project Media's item menu. Every edit is one undo step.
- **The preview bus:** Project Media's and the Explorer's Start Preview, Stop Preview and Auto Preview play media
  beside the timeline (the picture in the Video Preview); the Trimmer plays its sound there, with Loop Playback and
  Show Video in Preview; View › Mixer Preview Fader adds its strip (Mute, Solo, meter, fader) to the Mixing Console;
  the Master Bus's Solo solos against it. The Explorer's Favorites.
- **Tempo Detection and Beat Detection** (VEGAS 23): the tempo of a file's sound (onset envelope and
  autocorrelation) kept with the media; Beat Detection marks the beats on its events.
- **File › Import › Broadcast Wave Format...:** WAV files placed at their `bext` time reference.
- **Event long tail (R58):** Edit › Editing Tool › Shuffle (drag an event past others to change places with them),
  Split Trim (click to split, drag to split and trim the dragged side) and Zoom (drag a band to zoom to it, click to
  zoom in), also on the transport; Options › Slip All Takes; the fade handle menu's Fade In from 6.0 dB / 0 dB /
  -Inf dB (Fade Out to ...) on audio events and Reset ASR; Create Sync Link with Selected Events and Remove Sync Link
  (moving the parent event moves the linked ones; kept in the project); Synchronize › By Moving / By Slipping (an A/V
  pair back in step); Add Missing Stream for Selected Event (VEGAS 23); Apply Non-Real-Time Event FX (the audio event
  rendered with its FX to a WAV beside its media, which becomes its active take with the FX bypassed); Expand Track
  Layers (A and B rows); Track Display Color › Color A-H and Custom; the time display's Text Color and Background Color;
  the Trimmer's Fit to Fill (the in/out range fills the timeline's time selection at a new rate). Every edit is one
  undo step.
- **Scripting (R60):** Tools › Scripting › Run Script... runs a script written in Rhai (an embedded language, MIT OR
  Apache-2.0) against the open project: it reads and edits tracks, events, Project Media, markers, regions, the
  selection, the cursor and the project's properties, exports an EDL / OTIO / FCP XML or subtitles, and queues renders
  (Batch Render included). The whole script is one undo step; an error changes nothing and shows its line and column;
  a script that loops forever is stopped. Scripts in `%APPDATA%\MilanPro\Script Menu` and the install's `Script Menu`
  folder are listed under Tools › Scripting (Rescan Script Menu Folder reads them again) and can be given keys in
  Customize Keyboard. Six example scripts ship with the installer; [docs/SCRIPTING.md](docs/SCRIPTING.md) is the
  reference. VEGAS's own .NET scripts cannot run in Milan Pro.
- **Red Eye Reduction:** a video FX (one or two keyframable eye circles), added by the video event menu's Red Eye
  Reduction... with its FX window open.
- **Audio CD (R59):** Tools › Lay Out Audio CD from Events (a CD track region over each run of audio events) and
  Project Media's Add as CD Track; Project Properties › Audio CD (UPC/MCN, first track number); Tools › Burn Disc ›
  Track-at-Once and Disc-at-Once Audio CD, rendered at 44.1 kHz/16-bit and written through Windows IMAPI2 (Disc-at-Once
  with the layout's gaps, indexes, ISRCs, emphasis, copy protection and UPC); File › Extract Audio from CD (the chosen
  tracks to WAV files in the project's folder, added to Project Media); Preferences › CD Settings. The dialogs list the
  drives in the background and say when there is no writable drive or no disc.
- **MIDI timecode and clock (R59):** Options › Timecode › Generate MIDI Timecode (24, 25, 29.97 drop-frame or 30 fps),
  Generate MIDI Clock (at the ruler's tempo, with Song Position Pointer) and Trigger from MIDI Timecode (the timeline
  chases incoming MTC, with a freewheel); Preferences › MIDI and › Sync choose the ports; the time display can show the
  timecode in or out and the clock out. Through the `midir` crate (MIT).
- **Text to Speech (R59):** View › Window › Text to Speech (also Tools › Text to Speech...): type the text, choose an
  installed Windows voice (SAPI 5), the rate and the volume; Generate speaks it into a WAV in the project's folder
  (Documents\Milan Pro\Text to Speech for an unsaved project) on a background job with Cancel, never through the
  speakers, then imports it and places it at the cursor on the selected audio track as one undo step.
- **Dashboard (R59, VEGAS 23):** View › Window › Dashboard shows the processor's load and Milan Pro's share, memory in
  use and Milan Pro's working set, the display adapter and what composes the video, each graphics adapter's memory and
  what Milan Pro uses of it, free space on the project's and the temp folder's drives, the playback's frame rate and
  dropped frames, and the RAM preview and disk cache use. Read about once a second on a thread of its own, only while
  the window is open.
- **Device Explorer (R59):** View › Window › Device Explorer lists the removable drives (camera cards) and portable
  devices (phones and cameras over MTP, through Windows Portable Devices) with their video, audio and pictures as clips
  (AVCHD, XDCAM, XAVC, P2, Canon XF and GoPro / DCIM folders recognised; a recording split into parts is one clip), with
  thumbnails for files on a drive. Import copies the checked clips into the project's folder (Documents\Milan
  Pro\Imported for an unsaved project), in a folder named after the device, with progress and Cancel, numbering names
  already taken and reusing clips imported before, then adds them to Project Media. Nothing is written to a device.
- **Motion Tracking (R59):** Tools › Video › Motion Tracking (Alt+M) for the selected video event: drag a rectangle or
  ellipse over what to follow in the Video Preview, then Track Forward / Backward from the cursor or a frame at a time,
  following position or position, scale and rotation. A pure-Rust KLT tracker (Shi-Tomasi corners, pyramidal
  Lucas-Kanade with a forward-backward check, RANSAC similarity, corners found again when the target leaves in part)
  runs on a worker with progress and Cancel over the event's own decoded frames; the track and its path show over the
  picture and are kept with the event. Apply writes it as ordinary keyframes, one undo step, onto Bezier Masking,
  Cookie Cutter or a new Bezier Masking on the event, its Pan/Crop masks, another track's Track Motion or another
  event's Pan/Crop, so a mask, a title or a picture-in-picture follows (preview and render play the same keys).
- **Media analysis in the background (14.14):** the loudness of every audio stream of imported media is measured on
  a worker thread with the Loudness Meters' meter (EBU R 128 / BS.1770-4: integrated loudness, loudness range, true
  peak, sample peak; within 0.01 LU of FFmpeg's `ebur128`), kept with the media, shown in Media Properties and as
  optional Project Media columns (item menu › View, the details view's column checklist), and searchable (`lufs<-20`,
  `lra>`, `tp>`). The status bar shows it and cancels it; Preferences › Audio can turn it off; Project Media › Measure
  Loudness measures again. Normalize takes the peak from it for an event that plays a whole stream.
- **Detect Scenes (VEGAS 23):** Project Media's Detect Scenes..., Detect Scenes and Add to Timeline (from Cursor) and
  Detect Scenes and Create Subclips, and the video event menu's Detect Scenes and Split, through FFmpeg's scene detector
  with a threshold dialog, in the background; the scene changes are media markers on events and in the Trimmer, and
  each command is one undo step.
- **CLAP editor windows (10.24):** Show plug-in UI opens a CLAP plug-in's GUI in a window of the plug-in host, as
  VST3 editors open; what is changed in it is written to the project (as automation while recording). Plug-in
  editors are told the display's DPI scale, and VST3 editors get the keys pressed in them.
- **OFX temporal access:** an OFX plug-in that reads its input at other times (`clipGetImage` at another time,
  `getFramesNeeded`) gets Milan Pro's own frames there, on events, tracks and the Video Output, identical in the preview,
  when seeking, in the RAM preview and in renders (up to 8 frames either side, 16 per frame, composed once and kept for
  the next frames); `paramGetValueAtTime` evaluates the parameter's keyframes at that time.
- **OFX on-screen controls (10.24):** an OFX plug-in's overlay draws over the Video Preview while it is selected in the
  FX window and takes pen drags and keys there (one undo step per drag, keyed at the cursor when animated), drawn
  through the OFX 1.5 draw suite. Overlays that draw with OpenGL alone show nothing; the FX window says so.
- The Trimmer shows the media's markers (chapters and scene changes); a click moves its cursor there.
- Choosers: OFX plug-ins' preset tiles (VHS's eight presets among them) and FX Package tiles with OFX FX in them
  (Camcorder 2003) show the real effect, rendered in the background through the plug-in host at tile size and kept in
  `%LOCALAPPDATA%\MilanPro\thumbs` by plug-in, version, preset and sample; a tile shows the plain sample, with three
  small dots, until its picture arrives, and keeps it when the plug-in fails or is missing.

### Changed
- A numeric keypad digit no longer runs the digit row's command (Num 3 was Go to Marker 3): the "Num" keys are the
  keypad's own, as in VEGAS.
- The Mixing Console's master fader follows the master's automation (shows and writes its Volume envelope with the
  automation controls shown), as the Master Bus window and the Master bus track do.
- **GPU upload:** while the GPU composes, a source drawn at its own size from an 8-bit 4:2:0 or 4:2:2 picture streams
  from its decoder as its planes (1.5 or 2 bytes a pixel instead of 4) and is drawn straight from them on the GPU,
  converted exactly as FFmpeg converts it (bit-exact on BT.601/709/2020, SMPTE 240M and FCC, limited and full range).
  Four full 1080p layers now compose under the 4 ms gate (5.0 to 2.6 ms in an A/B on this machine; 4K 29 to 9 ms), and
  the decoders deliver such frames 2.5 times as fast (`docs/PERFORMANCE.md`). The CPU compositor, scaled pictures and
  float projects decode RGBA as before; frame caches, held layers and the disk cache keep and count planes.
- **GPU upload at the preview's sizes:** in the preview at Draft and Preview quality (the default Preview (Auto)), such
  a source's scaled pictures (picture-in-pictures and proxies too) stream as 4:2:2 planes at their size, half the
  bytes of RGBA, within 6 in 255 of the RGBA picture (mean under 1). Four 1080p layers at Preview (Auto) compose in
  about 0.56 ms instead of 0.8-0.9 and the worker makes 170 frames/s unpaced instead of 132 (Draft: about 239
  instead of 213). Renders, Good and Best are unchanged, bit for bit.
- Plug-ins are always listed alphabetically, built-in and third-party together: the Video FX, Transitions and Media
  Generators windows, the Audio FX menu and its vendor submenus, the timeline's Transition menu, the slideshow's
  effects, the command palette, the Plug-In Manager (by name within each kind) and FX Packages.
- **VST3 and CLAP effects on mono, 5.1 and 7.1 tracks and busses:** an effect runs in the layout of the event, track,
  bus or master it is on when it takes it (VST3 `setBusArrangements` with mono, stereo, 5.1 and 7.1 arrangements;
  CLAP configurable audio ports or port configurations with the surround channel map), its channels matched to
  Milan's order by speaker. Otherwise a stereo effect on 5.1 / 7.1 processes the front pair and the other channels
  pass through in time, a mono-only effect runs once per channel, and a stereo-only effect on a mono track gets the
  mono signal on both inputs (before, every external effect processed the front pair only, and mono- or surround-only
  ones were refused). The FX window says how an effect runs there, and the Plug-In Manager lists the layouts each
  takes (Rescan to fill in plug-ins scanned before). Side-chain inputs are not supported.
- **Film Emulation runs on the GPU:** its develop and print stages as Vulkan compute passes (event, track, adjustment
  and output FX in 8-bit projects, and the events of float projects), within 1 in 255 of the CPU's picture with the
  same grain. A 1080p frame takes about 14-17 ms instead of 70-100 ms, a Preview frame about 5 ms. Without a GPU the
  CPU path is about a fifth faster (it keeps its working planes between frames).

### Fixed
- Scripting: a script printing in a loop (`print`, `debug`, `message`) could fill the memory before its time limit
  stopped it; the output is now capped at 1 MB or 10,000 lines, and one line says the rest was left out.
- Sync links with Auto Ripple: moving an event (dragging it, or editing Start in Edit Details) moved an event
  sync-linked to it twice when that one sat later on a rippled track; it now moves once. Post-Edit Ripple leaves it
  out too.
- Options › Slip All Takes now applies to edge-trimming mode's Alt+numpad slip-trims as it does to an Alt+drag (the
  inactive takes were left behind).
- Snapping: the snap line takes the colour of the kind of point snapped to, so all 12 Snap Colors of Preferences ›
  Display are used (7 never were); regions, event fade ends, track envelope points and the dragged event's own start
  (Drag Origin) are snap targets.
- Project Media › Replace... with a file already in Project Media no longer does nothing: the item takes that file at
  once; picking the item's own file says so.
- Preferences › Audio › "Open editor when new loudness log is generated" is labelled for what it does: it opens
  the log of Tools › Generate Loudness Log (a render's log is not opened).
- Importing an OTIO, FCP7 XML or FCPXML file whose media URL has a `%` before a non-ASCII character no longer crashes
  the import (which then never finished).
- EDL import: record timecodes starting at an hour put the first event at the timeline's start at 29.97 drop-frame
  (it landed an hour in) and at 23.976 (it landed 3.6 s in).
- FCPXML export: clips of camera files with a start timecode start inside their asset (the timecode is added), so Final
  Cut Pro no longer misplaces or offlines them and Milan Pro reads them back at the right offset.
- Subtitle export (SRT, WebVTT): a title with an empty line no longer loses the text after it; empty lines are left
  out, since they end a cue in both formats.
- VEGAS import: curly quotes, dashes, the euro sign and the like in Titles & Text no longer become invisible control
  characters (their RTF escapes are read as Windows-1252).
- VEGAS export and import: emoji and characters past U+7FFF in Titles & Text are written as RTF's signed UTF-16 units
  (surrogate pairs past U+FFFF) and read back whole, instead of turning into other characters.
- Save and autosave no longer write a project that cannot be opened again when a time in it is NaN or infinite: the
  value is repaired as Open would repair it (JSON has no such numbers; they were written as null).
- Project Media: renaming a bin to the same name in another case ("Interviews" to "interviews") no longer adds " 2".
- Project Media tags ignore case beyond ASCII: `tag=ÉTÉ` finds "été", and "Été" and "été" typed together are one tag.
- Project Media: a damaged project whose bins are inside each other in a loop no longer hangs Delete Bin or Move Bin
  until memory runs out.
- Missing Media › Search Folder: offline files of the same name from different folders (C0001.MP4 from two cards) are
  relinked to the file under the folders of the same names, not all to the first match.
- A project from a newer Milan Pro, once saved with Save As, no longer turns read-only again when an earlier edit is
  undone (Save became Save As again).
- Recover Projects no longer offers an autosave left by an earlier session that was closed with Don't Save (edits the
  user threw away) when a later session of the same project crashes before its first autosave.
- Video preview: changing Project Properties › Deinterlace method or Color management, or a file's colour matrix,
  shows at once (the preview kept decoded frames, running decoders and disk-cached frames made the old way, unlike the
  render).
- A media file rewritten on disk (a re-exported graphic or clip) no longer plays its old picture from the Dynamic RAM
  Preview or, in a later session too, from the disk frame cache.
- A damaged file in the disk frame cache is dropped as a miss instead of stopping the video preview (a size overflow)
  or showing an empty frame.
- Draft and Preview quality no longer show a video proxy made before its source was rewritten on disk; they read the
  source until a new proxy is made.
- Loudness log of a 5.1 / 7.1 project: "Maximum true peak" covers every channel, as the per-second rows do (it read
  the front pair only, so a loud centre channel showed as -Inf. and was never "over the maximum").
- Plug-in delay compensation leaves out a VST3 / CLAP plug-in that failed or is turned off (it passes the sound
  through undelayed), so its track no longer plays early against the others by the plug-in's latency.
- Plug-in delay compensation pre-rolls the whole latency after a seek, a loop wrap or a render start however short the
  first block is (it stopped after eight blocks, so the delayed tracks started with silence).
- Plug-in delay compensation: a track without FX, delayed to meet a latent plug-in elsewhere, plays its events to the
  end instead of losing up to the latency's last samples (a click) when an event ends near a block's end.
- Preferences › Display: envelope colours, snap colours and icon colour strength take effect on OK / Apply and after
  Import Preferences, as the page says (they showed only after a restart).
- The crashes folder keeps the newest 20 crash reports and minidumps (it grew by a report and a dump per crash for
  good), and a second crash in the same second is the one offered as newest.
- "Crash reports leave out file names and paths" keeps its promise: paths are left out of a crash report's log lines
  and of a diagnostic report's logs, crash reports and preferences (folders included), and its minidumps are left out.
- Project Media: Remove All Unused Media keeps the file a used subclip was made from (and `is:unused` no longer lists
  it), so the subclip can still be relinked through it.
- Project Media: a search or smart bin on `is:offline` / `is:online` updates as soon as Find Missing Media finds files
  again or loses them (it waited for the next edit).
- Missing Media: Leave Offline (or Relink) stops a Search Folder still running instead of letting it walk the drive in
  the background.
- An import whose reader fails unexpectedly now ends with an error message instead of staying "Importing..." for good.
- Recover Projects: opening a recovered project asks to save the project shown first (a second recovered project
  replaced the first, unsaved one without asking), and a recovered project's autosave is offered again at the next start
  until it is saved or discarded.
- Plug-in delay compensation: with a latent VST3 or CLAP effect in the project, track and bus envelopes, FX automation
  and event fades and envelopes line up with the compensated sound sample-exactly (they came early by the plug-in's
  latency), and an event delayed to meet a latent one plays its last samples.
- 5.1 / 7.1 projects: playback (and shuttle, and a surround nested timeline) applies unequal left and right master
  faders to the master bus's channels before the stereo fold-down, as the render does, so what is heard matches the
  render (they were applied after the fold-down, putting the centre and surrounds on the wrong fader).
- EDL import: a source timecode counted from 01:00:00:00 on a file without its own start timecode loses an hour of
  timecode, not 3600 s, so events of a 23.976 EDL no longer start 3.6 s late in their source (and drop-frame ones a
  tenth of a frame off).
- FCP7 XML import: a transition lying across the cut between two clips that meet there (Premiere's centred transitions)
  is read as a transition between them, the clips overlapping over it, instead of a fade from black into the second
  clip.
- Project Archive with trimming: a file trimmed from its start (the timeline uses its first seconds) gets the trimmed
  copy's duration and codec in the archived project, not the source's.
- Surround Panner: a click on a speaker switches it on or off and a double-click on the pan point returns it to the
  front centre; both went to the room under them, which moved the pan point to the click.
- Preferences: the folder and program boxes (temporary files, overlay library, prerendered files, audio editor) keep
  spaces as they are typed ("My Folder" came out "MyFolder") and can be emptied to type a new path; the path is trimmed
  when the preferences are applied.
- Import Preferences: the plug-ins the file turns off or on and its OFX and plug-in folders take effect at once (the
  choosers and renders followed them only after a rescan or a restart).
- Project Media › Media Tags on several items: OK adds the tags added in the dialog to each item and takes off the ones
  removed, keeping each item's other tags (every item got the first one's tags); the box shows the tags all of them
  have, and the tags only some have are listed apart, each left alone unless set for all or none.
- Selectively Prerender Video: a prerendered section becomes inactive when one of its source files changes on disk
  (another length or modification time) while staying active when a source is only offline, as on an unplugged
  drive, since its frames are already rendered; its hash is taken the same way in every build (a fixed, versioned FNV-1a
  instead of Rust's DefaultHasher), so sections made by this version stay active after later updates. Sections made by
  earlier versions show as inactive once.
- View › Event Length shows each event's length in its lower right corner; it only checked the menu item.
- Project Media: Replace... is greyed for generated media (it did nothing there), and Explore Containing Folder for
  items without a file (it opened Explorer on an empty path).
- Preferences › General: lowering "Recently used project list" shortens File › Recent and the Welcome screen's list at
  once (it waited for the next project opened).
- Generate MIDI Clock: starting playback past the Song Position Pointer's range (about 34 minutes at 120 bpm, so
  anywhere under a one-hour ruler offset) no longer sends a burst of tens of thousands of clocks that ran clocked
  devices far ahead; the clock starts where playback is.
- File › Extract Audio from CD: a drive that reports an empty table of contents gets "the table of contents has no
  lead-out" instead of crashing Milan Pro.
- Side-chain delay compensation: a ducker on a track whose events have a long-latency plug-in (thousands of samples)
  keyed by a source a little later than that lines up with its source again (it gave up and heard the source early).
- OFX parametric (curve) parameters: a plug-in that reads a curve at a NaN position gets the curve's first value
  instead of crashing the plug-in host (which bypassed the effect).
- Trimmer with Loop Playback: a file whose sound cannot be read (or a loop past the end of its sound) no longer starts
  FFmpeg over and over in the background with the playback never ending; it ends.
- Detect Scenes: Cancel while one request ran and another waited no longer left the status bar's progress frozen
  while the running request went on (the cancelled request was counted off twice).
- Loudness: an item cancelled and then measured again at once (Project Media › Measure Loudness), or whose project
  was opened again while it was being measured, is measured instead of being skipped for the rest of the session.
- OFX plug-ins that read other frames (R33 temporal) get those frames at the preview's current quality: after a
  switch (Good to Best, Preview to Good) at the same size they no longer got the frames made at the old quality, so
  the preview matches the render again.
- Device Explorer: listing drives while a card reader has an empty slot no longer pops a Windows "No Disk" message box.

## 0.14.0

### Added
- **VHS** (bundled OFX plug-in): NTSC composite and VHS tape emulation, a Rust port of ntscqt (JargeZ/ntscqt, from
  zhuker/ntsc, a rewrite of joncampbell123/composite-video-simulator): every ntscqt parameter (composite preemphasis and
  chroma lowpass, ringing with its ring pattern or frequency noise, colour bleed, video and chroma noise, chroma phase
  noise and loss, tape speed SP / LP / EP, sharpening, chroma vertical blend, S-Video out, head switching, edge wave,
  subcarrier and scanline phase), a date stamp and a Seed; ntscqt's four templates (Noisy S-Video, Clean S-Video,
  Rental Tape, Noisy Composite) and Camcorder 2003, Clean Tape and Worn Tape as presets. It works at ntscqt's 600-line
  height whatever the project's size and takes its noise from the Seed and the frame number, so preview, seeking, RAM
  preview, prerender and render agree. It is a separate **GPL-3.0-only** program (Milan VHS, `plugins/milan-vhs`), not
  part of Milan Pro: the installer puts it in `OFX Plugins` beside `MilanPro.exe` with its licence and complete source,
  and Milan Pro runs it in its plug-in host like any OFX plug-in (`docs/LICENSES.md`).
- OFX: Milan Pro searches the `OFX Plugins` folder beside `MilanPro.exe` first (the Plug-In Manager marks what it finds
  there as bundled, with its licence), and shows presets an OFX bundle carries in
  `Contents\Resources\<identifier>.presets.json` as preset tiles.
- **Film Emulation:** a spectral film simulation in Video FX > Film, ported from the Fotufilm engine (fotufilm.com):
  47 film stocks (one preset each) exposed through their spectral sensitivities, developed with their curves, DIR
  couplers, grain and halation, and printed on Ektacolor Edge paper, Vision 2383 or ETERNA-CP print film, viewed
  directly, shown as the negative or scanned to Cineon log. Works in 8-bit and float projects; the film profiles ship
  in the install's `film-profiles` folder under CC BY-SA 4.0.

### Changed
- The Camcorder 2003 FX Package uses the VHS plug-in's Camcorder 2003 preset (with Add Noise as before). A built-in FX
  Package whose plug-in is turned off or missing still lists, says what it needs ("needs VHS"), and applies with that
  FX added bypassed.
- Project files are format 2 (VHS (Classic) became the VHS plug-in, below); older builds open them read-only.
- Internal: the code is a Cargo workspace of six crates (core model, engine, interchange, updater, plug-in host, app); the engine builds without the UI (R50).
- Internal: CI checks formatting (rustfmt), clippy, licences and advisories (cargo-deny), the FFmpeg end-to-end tests
  and the Rust 1.85 build, and runs the benchmarks weekly (R51).

### Removed
- Milan Pro's own VHS effect (`milan.fx.vhs`, "VHS (Classic)"): the bundled **VHS** plug-in is the only VHS. Projects
  that used it open with the plug-in in its place (event, track and Video Output FX; enabled state, keyframes and
  presets kept), as do user presets, saved FX Packages and default track FX: Chroma bleed becomes Color bleed horiz,
  Tracking noise Head switching, Line jitter Edge wave, Noise Video noise and Video chroma noise; Date stamp, Stamp
  text and Seed carry over; Scan lines and Color shift have no counterpart and are dropped.

## 0.13.0

### Added
- **Drag plug-ins by name:** in the Video FX, Transitions and Media Generators windows, a plug-in's name in the list
  drags straight onto an event, a track header, the Video Preview (video output) or the FX window with its default
  settings, and a double-click applies it to the current target; no preset tile needs to be picked first. FX Package
  names drag the same way.

## 0.12.0

### Added
- **Compatibility matrix:** `docs/COMPATIBILITY.md` lists every plug-in of the VEGAS Pro 15 install (OFX, DirectX audio,
  legacy video) and every plug-in Milan Pro has been tested with, each as Native equivalent, Standard interface,
  Adapter, Unsupported or Needs investigation, with the tests behind each claim; it is written from data and a test
  fails when it is stale. Also the tested VEGAS version (15.0 build 177), the VST2, DirectX and ASIO statements, and
  the ten VEGAS behaviours still to confirm in VEGAS (R55).
- **Example VEGAS projects:** eleven example exports in `tests/vegas/` with expected results, imported by a test. They
  are written by hand to the export script's format, not exported from VEGAS (R55).
- **Dark theme:** Options › Preferences › Display › Theme: Silver (the default) or Dark, applied on OK / Apply
  without a restart, saved with the preferences and carried by Export / Import Preferences. Dark is the same design
  system on a second token set (docs/UI_SPEC.md §2.9): gunmetal brushed chrome with thin light lips, near-black LCD
  wells with azure read-outs and list text, dark fields with light ink, a steel-grey selection, azure lit toggles and
  glyphs, the same amber. Icons draw their black ink light on dark chrome; event headers, event bodies, markers and
  pictures keep their colours. Every text / background pair meets WCAG AA in both themes (the contrast test checks
  both); Silver is unchanged. The harness takes `MILAN_THEME=dark`.

### Fixed
- **VEGAS import:** a VEGAS project with a 5.1 master bus now opens with Milan Pro's 5.1 master instead of a stereo one
  and a warning (R55).

## 0.11.0

### Added
- **Bins, tags and smart bins:** Project Media's Custom Bins (nested; drag media or bins onto a bin; an item can
  be in several), Smart Bins (saved searches), Media Tags with the Tagged Media node listing each tag, and Search
  Media Bins with criteria rows. The search field takes words or fields (`type:video`, `tag:interview`,
  `res>=1920x1080`, `fps:25`, `length<1:30`, `is:unused`, `-` to exclude). Project Media draws only what is on
  screen, so 10,000 items scroll like ten (R45a).
- **Missing media and relinking:** a file missing on Open marks its media offline (hatched "Media Offline" events
  and tiles) and opens the Media Offline dialog: Search Folder looks through a folder tree by name and size, Browse
  picks one file, Relink fixes every item found in one undo step (also Project Media > Find Missing Media) (R45b).
- **File Format Properties** lists every format, stream, chapter and program field and tag ffprobe reports, with
  Copy as Text (R45b).
- **Duplicates and import progress:** importing a file already in the project under another name or folder (same
  size and SHA-256 of its first and last 4 MB) asks "Use Existing / Add Anyway"; the status bar counts "Importing
  3 of 40" with Cancel (R45b).
- **High-DPI:** View > Interface Scale (Auto or 100-200 %, also in Preferences > Display); bevels, rules and icons
  stay sharp at 125, 150, 175 and 200 % (whole physical pixels, no blurred half pixels), dialogs fit small windows
  and scroll their pages; Windows' "Show animations" setting turns every transition off (R48).
- **Preferences:** Options > Export / Import Preferences (`.milanprefs`); "Automatically open last project on
  startup", the temporary files folder, Normalize peak level, envelope and snap colours, icon colour strength, Identify
  Displays and "Start all new projects with these settings" work; the track header's Edit Visible Button Set chooses
  which buttons headers show; every other Preferences control says why it is greyed (R49).
- **Master bus envelopes:** a Master bus track (View > Audio Bus Tracks) with Volume and Mute envelopes, played and
  rendered alike, and the Master Bus window's Automation Settings badge (Off, Read, Write (Touch), Write (Latch)); with
  automation controls shown, the master faders write the Volume envelope (R10c).
- **High bit depth and HDR:** Project Properties > Video's Pixel format (8-bit, 32-bit floating point video levels
  or full range), HDR Mode (HDR10, HLG), Compositing gamma (2.222, 1.000), ACES version, ACES color space
  (ACES2065-1, ACEScg, ACEScc, ACEScct) and View transform (sRGB, Rec.709, Rec.2020 PQ and HLG 1000 nits, or a .cube
  LUT) as VEGAS has them. A float project decodes 10-bit and wider sources at 16 bits (OpenEXR and float TIFF in
  float, highlights above 1.0 kept), composes in float on the CPU or the GPU (`Rgba16Float`), runs its colour FX,
  Color Grading, Gaussian Blur, masks, dissolves and OFX plug-ins in float, and renders 16 bits to the encoder: a
  10-bit source comes back within one code value from a 10-bit render. New templates: MP4 HEVC Main10, HEVC HDR10
  (PQ, with mastering display and content light level metadata), HEVC HLG, ProRes 4444 XQ and ProRes 4444 XQ HDR10;
  an HDR project's preview is tone-mapped to SDR. 8-bit projects compose and render bit for bit as before (R40b).

### Changed
- **A designed look:** the interface is redrawn on one design system shared with the brand (docs/UI_SPEC.md):
  brushed silver chrome with rounded corners and one top-left light (bars, buttons, tabs, knobs), deep navy LCD
  wells with light-blue text for every live read-out, list and tree (seven-segment digits for the time display,
  the Trimmer and the keyframe time), paper wells for typing, black wells for video and thumbnails, the selection
  blue of the brand's reel and one amber accent (the active dock tab's lamp, favourites, LCD warnings). Dialogs get
  slate captions with grooved ridges, chrome tabs and section title tabs; menus light their rows; transport buttons
  are round; sliders have lozenge knobs and a value fill; chooser categories are toggle pills. Layout, windows,
  menus and shortcuts are unchanged; every text / background pair meets WCAG AA (a test checks them), and the
  painters keep R48's whole-pixel edges at 125-200 %. A second pass made the chrome glossy and thick-rimmed: framed
  dock panels with a pill title tab, 26 px round transport buttons, raised rounded toolbar buttons, chrome slider slots
  with lozenge knobs, solid glowing LCD digits and Mixing Console strips as chrome cards with LCD name plates.
- A paused, idle window no longer repaints at the display's refresh rate (up to 144 times a second): the title was
  sent to Windows every frame (R48).

## 0.10.0

### Added
- Documentation for contributors and users: [docs/REFERENCE_ANALYSIS.md](docs/REFERENCE_ANALYSIS.md) (R52),
  [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/DEVELOPING.md](docs/DEVELOPING.md) (R53), a refreshed README
  with screenshots, a feature table, system requirements and the roadmap (R53).
- Help > Contents and Index opens the documentation on GitHub; Help > Download User Manual opens the README
  (R53).
- [CONTRIBUTING.md](CONTRIBUTING.md), [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md), issue forms for bugs, feature requests,
  plug-in compatibility and media formats, and a pull request template (R54).
- [docs/LICENSES.md](docs/LICENSES.md), generated from `Cargo.lock` by `tools/licenses.ps1`, with the FFmpeg, codec
  patent, plug-in SDK, font and installer notes; the installer now ships `THIRD-PARTY-NOTICES.txt` (R56).
- **Format capability system:** the bundled FFmpeg's demuxers, decoders, encoders, muxers, pixel formats and filters
  are read once per FFmpeg version; a codec it cannot decode imports offline with the reason (a red "!" badge), and
  Media Properties says what decodes, proxies and renders each file. A generated, legal test corpus
  (`tools/make-test-media.ps1`) checks decoding of every listed format; [docs/FORMAT_SUPPORT.md](docs/FORMAT_SUPPORT.md)
  has the results (R37).
- **Image sequences and stills:** numbered stills open as one clip at the project rate (with VEGAS's "Open still
  image sequence" question), animated GIF/WebP play as video, more still formats (16-bit TIFF, TGA, DPX, JPEG 2000,
  PSD, OpenEXR, Radiance HDR), and PNG, TIFF, OpenEXR and DPX sequence renders (R38).
- **HDR detection:** PQ and HLG sources are detected (transfer, primaries, bit depth, HDR10 metadata) and shown on the
  SDR timeline through a view transform that the preview, proxies and renders share, chosen in Project Properties >
  Color management; BT.2020 SDR is converted to Rec.709; an "HDR" badge in Project Media (R40a).
- **Camera cards:** File > Import > Camera Card Folder (or a dropped folder) imports AVCHD, XDCAM, XAVC, P2, Canon XF
  and GoPro clips, joins spanned recordings into one clip and seeks transport streams exactly; camera, reel and
  timecode in Media Properties; an MXF DNxHD render template; camera RAW formats import offline with the reason (R41).
- **Multichannel audio:** mono, stereo, 5.1 and 7.1 tracks and busses (Track > Channel Layout), a Stereo, 5.1 or
  7.1 master bus (Project Properties > Audio, monitored as its stereo fold-down), Resample and stretch quality, and
  5.1 / 7.1 renders (WAV, FLAC, AAC, AC-3, E-AC-3); loudness measured with the BS.1770 channel weights (R10a).
- **Surround Panner** (View > Window) with keyframes, a surround pan control in the track headers, per-channel
  meters in the Mixing Console, Channels > pair selection for multichannel streams, Stream > Add All Streams as
  Tracks, and a note on dropping media with several audio streams (R10b).
- **Subtitles:** Insert > Subtitles from File (SRT, WebVTT, ASS with its styles) and from Regions as Titles & Text
  events, File > Export > Subtitles (SRT, WebVTT), and Render As burning them in, writing them beside the render or
  as a soft stream (MP4, MOV, MKV, WebM). CEA-608/708 closed captions are not feasible with the bundled FFmpeg (R39).
- **Music-video FX (2001-2009):** 32 video FX and 19 transitions after the looks, lens tricks, temporal effects and
  cuts of emo and hip-hop videos of the time (researched in `docs/research/MUSIC_VIDEO_2000S.md`), each on the CPU
  and the GPU with the same picture; VEGAS's built-ins of the same purpose import onto them with their parameters.
- **FX Packages:** the Video FX window's Filter Packages chip lists 15 built-in looks, applied in one step by drag or
  double-click; Save As... in the FX window's chain bar saves your own chain as a package.
- **AE-format effects (experimental, off by default):** Plug-In Manager > Folders can turn on hosting of effect
  plug-ins written for the Adobe After Effects effect API (`.aex`) that you have installed and licensed, in 8-bit
  with standard controls, in the separate plug-in host. Only Milan Pro's own test plug-in has been run so far; every
  other plug-in shows "Untested". Adobe's own effects are blocked. See [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md).

### Fixed
- The video preview flickered during playback and scrubbing on the GPU path (0.8.0 and later): each replaced frame's
  texture was freed while the preview was still drawing it, so the frame was skipped. Replaced frames now stay until
  the next frame is shown.
- Preset thumbnails in Media Generators, Video FX and Transitions sit in a black well, so titles and other presets
  with transparent areas are readable instead of blending into the tile's brushed metal.

### Changed
- Help > What's This?, Show Me How and Interactive Tutorials are no longer marked as waiting for a batch: Milan Pro
  answers them with hover text and the documentation instead (R53).

## 0.9.0

### Changed
- New branding in the style of 2002-2006 Windows software: app icon, startup splash (now with the version number),
  About banner and installer art, rendered from `tools/brand`.
- One interface look: the VEGAS 16 and VEGAS 23 looks and the Interface Look preference are removed. Window layouts,
  toolbars and keyboard shortcuts carry over from whichever look was used.

### Removed
- The VEGAS 14 "Classic" layout command, the "timeline at bottom" option and the Space/F12 play setting (VEGAS 16
  look only).

## 0.8.0 (2026-11-26)

### Added
- **Interchange with other editors:** OpenTimelineIO import and export (lossless for Milan Pro's own projects), CMX
  3600 and VEGAS-style EDLs (R28); Final Cut Pro 7 XML for Premiere Pro and DaVinci Resolve, FCPXML 1.10, AAF through
  OpenTimelineIO's adapter, and an interchange report of what each format could not carry (R29).
- **VEGAS round trip:** VEGAS import with FX, transitions, generators, Track Motion and project settings (R25); sending
  a project back to VEGAS through its scripting API (R26); a research note on the `.veg` format (R27).
- **Project archive** (File > Export > Milan Pro Project Archive, optionally trimmed) and File > Import > Media from
  Project (R30).
- **GPU compositing** on wgpu/Vulkan, matching the CPU compositor's picture, with the video FX, transitions and
  generators ported to WGSL and a zero-copy preview (R21a-c).
- **Hardware acceleration table:** hardware decoders and encoders are tested at startup and chosen in Preferences
  (R22).
- **Dynamic RAM Preview, Selectively Prerender Video** with Clean Up, and a disk cache for decoded frames of heavy
  sources (R23).
- **Reliability:** project format versions with migrations, `.mnle.bak`, validation and Save Version (R42);
  configurable autosave and Recover Projects (R43); a file logger, crash reports with minidumps and a diagnostic
  report (R44).
- **Updates:** Stable and Preview channels, minisign verification (once the key exists), rollback to the previous
  version, and the Update preferences page (R46).
- **Command palette** over every command, plug-in and layout (R47).

### Fixed
- The GPU stack's per-frame driver warnings no longer fill the log (R44).

## 0.7.0 (2026-11-26)

### Added
- **VST3 and CLAP audio plug-ins** from the standard and per-user folders and folders added in Preferences > VST
  Effects, on events, tracks, busses and the master, in preview and render, with keyframes and automation. VST3
  editor windows (changes recorded as automation while the track records), `.vstpreset` files and program lists.
  Plug-in latency is compensated sample-exactly. Not yet: CLAP editor windows, mono or surround plug-ins; VST2 is not
  possible (no licence) and DirectX audio plug-ins were investigated and not pursued.
- **OFX:** push buttons (Save Preset, Export LUT and the like) run in the plug-in host and their changes are saved; the
  FX window follows the plug-in's pages, groups and dynamic labels; OFX transitions and generators render; 16-bit and
  half-float plug-ins; a red "!" badge on events whose plug-in failed; a hint for plug-ins whose input defaults to a log
  curve. A 1080p float round trip went from 31 ms to 10.5 ms.
- **Classic 2006 look**, the new default: brushed metal, 3D bevels, Tahoma 8 pt, Windows 2000 dialogs and a black LCD
  time display on the VEGAS 23 layout. New branding: icon, splash, About banner and installer art.

### Known limits
- VEGAS Pro's own OFX plug-ins do not run in Milan Pro or any other host: they need VEGAS's private suites and host
  key ([docs/compat/ofx-vegas15.md](docs/compat/ofx-vegas15.md)).

## 0.6.0 (2026-11-13)

### Added
- **OFX plug-ins** from `C:\Program Files\Common Files\OFX\Plugins`, `OFX_PLUGIN_PATH` and added folders, in the Video
  FX window under their own group, on events, tracks and the video output, with keyframes, in preview and render. The
  Plug-In Manager (View > Window, Ctrl+Alt+1) lists them with their status, turns them off and rescans. Plug-ins run in
  a separate process: a crash or hang bypasses the effect, and missing plug-ins keep their settings.
- **Overlays** window for overlay packs (light leaks, grain, dust, frames, keyed elements), imported from folders or
  `.zip` files and dropped on the timeline with the right blend.
- Smooth scrubbing, complete reverse playback, adaptive preview quality.
- Multicamera editing, nested timelines, Video Scopes, Loudness Meters, Edit Details, floating windows, customizable
  keyboard and toolbars, adjustment tracks, slideshows, Smart Split.
- App icon and a branded installer.

### Known limits
- Spektrafilm needs its input colour space set to sRGB or Rec.709 and a Vulkan 1.1 driver; OFX transitions,
  generators, push buttons and custom on-screen controls were not yet supported (transitions, generators and buttons
  came in 0.7.0).

## 0.5.0 (2026-11-13)

### Fixed
- Milan Pro runs on any Windows PC: 0.2.0-0.4.0 needed the Visual C++ runtime (VCRUNTIME140.dll); it is now built in.
- About 50 fixes from a full bug hunt: shortcuts on German and French keyboards, paste, ripple editing of envelopes
  and markers, transparent media edges, anamorphic footage, 60p slow motion, mono levels, audio dropouts and fader
  clicks, damaged MP3 renders, `:` in render names, MP3/AAC sample rates.
- Moved media is found again, Project Media's Replace works, and `.MTS`, `.M2TS`, `.m4a`, `.3gp` and `.tif` import.

### Added
- Timeline: grid snapping, the 15 VEGAS ruler formats, Go To Time, exact 30000/1001 timing.
- Editing: edge trimming (`[` / `]`), Expanded Edit, Paste Repeat, nudges, selection history, event looping, empty
  events, subclips, Paste Event Attributes.
- Speed: velocity envelopes, Freeze Frame at Cursor, audible J/L shuttle, pitch shift, frame resampling (blend and
  optical flow).
- Compositing: all VEGAS compositing modes, parent/child compositing, Bezier masks, Exposure, 2D shadow and glow, 3D
  Track Motion, motion blur, a video bus track.
- Tracks: groups with group mute and solo, hidden tracks, Fade to Color and Mute envelopes.
- Audio: busses, assignable FX chains, sends, the six VEGAS pan types, the Mixing Console with live meters, automation
  (Off, Read, Touch, Latch), FX parameter envelopes, input busses and monitoring, a choice of audio device and buffer.
- Help > Unfinished Features lists everything still being built; every greyed control says which update adds it.

## 0.4.0 (2026-11-12)

### Added
- Video FX (Brightness and Contrast, Color Corrector, Levels, HSL Adjust, Black and White, Sepia, Invert, Gaussian
  Blur, Sharpen, Vignette, Mirror, Crop, Border, Chroma Keyer) on events, tracks and the video output.
- Transitions (Crossfade, Dip to Black/White, Linear Wipe, Push, Slide, Iris, Clock Wipe, Zoom).
- Media generators (Solid Color, Color Gradient, Checkerboard, Noise Texture, Titles & Text).
- Color Grading: lift/gamma/gain wheels, curves and `.cube` LUTs.
- The FX window with presets, parameter sections and keyframes.
- Audio FX (parametric EQ, compressor, noise gate, reverb, delay) on events, tracks and the master; Set Default Track
  Properties.
- Audio recording into armed tracks.
- Updater: old downloads are cleaned up and Setup waits for Milan Pro to close.

## 0.3.0 (2026-11-12)

### Added
- The real editing engine: all video tracks composited in real time with persistent decoders and frame caches.
- Drag to the timeline from Project Media, the Explorer, the Trimmer or Windows File Explorer, with a ghost of each
  event.
- Editing: multi-select and rubber band, track insert/delete/reorder, grouping, automatic crossfades, Auto Ripple and
  Post-Edit Ripple, slip/slide/roll/stretch, playback rate and reverse, event mute and level, quantize to frames.
- Volume, pan, composite level and mute envelopes; takes; Event Properties; Event Pan/Crop and Track Motion with
  keyframes.
- Window layouts per look with Alt+D shortcuts; video proxies; import from VEGAS Pro through an export script.
- A streaming audio mixer: editing during playback, seamless loops, recovery when the audio device changes. Render
  through the preview's engine.

### Fixed
- Save errors are shown and saves are atomic; imports land in the right project after New/Open; FFmpeg processes
  cannot outlive Milan Pro.

## 0.2.0 (2026-11-12)

First public build.

### Added
- VEGAS 16 and VEGAS 23 (dark and white) looks with VEGAS menus, keyboard shortcuts, context menus and the transport
  bar.
- Multitrack timeline editing: move, trim, split, snapping, fades, markers, regions, loop region, cut/copy/paste,
  undo/redo.
- Video preview from Draft to Best quality; audio playback with waveforms and meters.
- Render As through FFmpeg with progress and cancel.
- Autosave every 2 minutes and safe saving.
- The auto-updater: checks GitHub, verifies the download's SHA-256, installs and restarts.
- The installer bundles FFmpeg 9.0.2 (GPL v3; source links in `FFMPEG-SOURCE.txt`).
