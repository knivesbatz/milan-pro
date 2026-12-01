<p align="center"><img src="assets/brand/readme-banner-960x260.png" width="720" alt="Milan Pro: Nonlinear Editing System"></p>

# Milan Pro

An open-source nonlinear video editor written in Rust, with a workflow modeled on Sony VEGAS Pro.

> Early development (v0.14). Editing, preview, effects, transitions, titles, audio FX, OFX video plug-ins, VST3 and CLAP audio plug-ins, recording, rendering and interchange with other editors work. What is still being built is listed under [Roadmap](#roadmap).

<p align="center"><img src="docs/images/screenshot.png" width="860" alt="Milan Pro: Project Media, Video Preview, Master Bus and a five-track timeline"></p>
<p align="center"><sub>Taken by the screenshot harness on its demo project.</sub></p>

## Features

| Area | Status in 0.14 |
|---|---|
| Interface | One designed look (silver chrome, navy LCD read-outs, an amber accent) in the idiom of the 2002-2006 media software, in a Silver and a Dark theme, on VEGAS Pro's window layout, with VEGAS menus, shortcuts, toolbars, docking and saved window layouts; floating windows; customizable keyboard and toolbars; a command palette; sharp at 100-200 % display scaling (View > Interface Scale); preferences export and import |
| Editing | Multitrack video and audio; move, trim, split, snapping and grid; ripple; slip, slide, roll and stretch; takes; groups; subclips; nested timelines; multicamera editing; Expanded Edit and edge trimming; markers, regions and command markers; adjustment tracks and events; undo/redo |
| Effects and compositing | Video FX, transitions and generators (Titles & Text, Credit Roll, Test Pattern and more) with presets and keyframes; subtitles (SRT, WebVTT and ASS with its styles) as Titles & Text events, exported as SRT or WebVTT; the looks, lens tricks, temporal effects and transitions of 2001-2009 music videos ([below](#music-video-fx-2001-2009)) and FX Packages (saved FX chains applied in one step); Color Grading with `.cube` LUTs; Event Pan/Crop with Bezier masks; Track Motion in 2D and 3D; parent/child compositing and all VEGAS compositing modes; Video Scopes |
| Media | Any format the bundled FFmpeg can read, checked against its capabilities: a codec it cannot decode imports offline with the reason, and Media Properties says what decodes, proxies and renders each file ([docs/FORMAT_SUPPORT.md](docs/FORMAT_SUPPORT.md) is the tested matrix); still image sequences as one clip, animated GIF/WebP, and PNG, JPEG, 16-bit TIFF, BMP, WebP, TGA, DPX, JPEG 2000, PSD, OpenEXR and Radiance HDR stills; HDR (PQ, HLG) sources detected and shown on the SDR timeline through a view transform shared by preview, proxies and renders; 32-bit floating point projects (VEGAS's pixel formats, linear compositing, ACES color spaces and view transforms) that keep 10-bit and float sources' precision and render 10-bit, HDR10 and HLG; camera cards (AVCHD, XDCAM, XAVC, P2, Canon XF, GoPro) with spanned recordings joined; MXF, ProRes, DNxHD/DNxHR and CineForm; Project Media with nested Custom Bins, Smart Bins, media tags and a search over names, paths, codecs, tags and frame sizes that stays quick at 10,000 items; File Format Properties with every stream field and tag; moved media relinked by a folder search; duplicate files caught on import; the loudness of every imported file measured in the background (EBU R 128 integrated loudness, range and true peak, in Media Properties, as optional columns and in the search: `lufs<-20`) and VEGAS 23's Detect Scenes (scene changes as media markers, to split events, make subclips or add events) |
| Preview | Real-time multi-layer preview composited on the GPU (wgpu on Vulkan) or the CPU; persistent decoders and frame caches; proxies; Dynamic RAM Preview and Selectively Prerender Video; a disk cache for heavy sources; hardware decoding when it measures faster |
| Audio | Streaming mixer with busses, assignable FX chains, sends, six pan types and automation (master bus envelopes included); mono, stereo, 5.1 and 7.1 tracks and busses on a Stereo, 5.1 or 7.1 master bus, with a Surround Panner (keyframed), per-channel meters, and stream and channel-pair selection; Mixing Console and Loudness Meters; built-in audio FX; recording and input monitoring; cpal or WASAPI exclusive output |
| Plug-ins | Third-party OFX video effects, transitions and generators; VST3 and CLAP audio effects with presets and latency compensation, and their own editor windows (scaled to the display's DPI); all in a separate process, so a crash cannot take the editor down |
| Render | Render As through the preview's own engine with built-in templates and your own; PNG, TIFF, OpenEXR and DPX image sequences; 5.1 / 7.1 audio (WAV, FLAC, AAC, AC-3, E-AC-3); subtitles burned in, beside the file or as a soft stream (MP4, MOV, MKV, WebM); render queue, Batch Render, Render to New Track; NVENC, Quick Sync, AMF and Media Foundation encoders after a startup test |
| Interchange | VEGAS Pro both ways through scripts; OpenTimelineIO; CMX 3600 EDL; FCP7 XML (Premiere Pro, DaVinci Resolve); FCPXML 1.10; AAF through OpenTimelineIO's adapter; project archive ([docs/INTERCHANGE.md](docs/INTERCHANGE.md)) |
| Reliability | `.mnle` JSON project files with versioned migrations and `.mnle.bak`; autosave and crash recovery; logs, crash reports and a diagnostic report; an auto-updater with channels, verification and rollback |
| Not yet | Closed captions (CEA-608/708), OpenColorIO (ACES is Milan Pro's own fit, or a .cube LUT): see [Roadmap](#roadmap) |

## System requirements

- Windows 10 or 11, 64-bit.
- A GPU with Vulkan drivers for GPU compositing (without one, Milan Pro composites on the CPU).
- 8 GB of memory or more; 16 GB for 4K. A multi-core CPU: decoding and CPU compositing use every core.
- Disk space for the program and its bundled FFmpeg (a few hundred MB), plus room for proxies, caches and renders.
- Hardware decoding and encoding (optional): an NVIDIA, Intel or AMD GPU whose drivers FFmpeg supports. Milan Pro tests them at first start and uses only what works.

## Interface

Milan Pro's interface has one design language, shared with its 2002-2006 brand: brushed silver chrome with rounded corners and one top-left light for everything you press, drag or frame; deep navy LCD wells with light-blue text and segmented digits for every live read-out, list and tree; paper wells for typing; black wells for pictures; one selection blue and a single amber accent. Dialogs have slate captions, chrome tabs and section title tabs; every text meets WCAG AA contrast. Two themes share it: **Silver** (the default) and **Dark** (gunmetal chrome, near-black LCD wells with azure read-outs, a steel-grey selection), switched in Options › Preferences › Display › Theme without a restart. It sits on VEGAS Pro's window layout, with VEGAS's menus, shortcuts and docking areas (Tahoma 8 pt keeps the layout as dense). Window layouts can be saved and recalled as in VEGAS. The design system is [docs/UI_SPEC.md](docs/UI_SPEC.md).

## Music-video FX (2001-2009)

Researched in `docs/research/MUSIC_VIDEO_2000S.md` (emo / pop-punk / post-hardcore and hip-hop / crunk videos of 2001-2009, and the bedroom editors who cut them). Where VEGAS Pro has a built-in of the same purpose, Milan Pro's has its name, parameters and presets, and a VEGAS project's FX import onto it:

- **Video FX:** Glow, Soft Contrast, Starburst, Light Rays, Film Effects (dust, hair, scratches, flicker, gate weave), Film Grain, Add Noise, TV Simulator, Newsprint, Pixelate, Threshold, Gradient Map, Spherize (fisheye), Pinch/Punch, Radial Blur, Linear Blur; and Bleach Bypass, Cross Process, Posterize, Light Leak, Film Burn, RGB Split, Glitch, Webcam, Night Vision, Letterbox, Camera Shake (steady or on the beat), Strobe, Echo, Stutter and Datamosh (an approximation: a held picture dragged by the next frames' block motion).
- **Transitions:** Flash, Cross Effect (zoom, pixelate or blur), Page Peel, Page Roll, Barn Door, Venetian Blinds, Spiral, Squeeze, Star Wipe, Portals; and Zoom Blur, Whip Pan, Film Burn, Light Leak, Glitch, Shake Cut, Strobe Cut, 3D Cube Spin and Explosion.
- **FX Packages:** the Video FX window's **Filter Packages** chip lists 15 built-in looks (Emo Bleach 2005, Super 8 Memory, Camcorder 2003, Webcam 2007, Datamosh 2009, Crunk Bling Glow, Club Strobe, Fisheye Widescreen and more); drag one onto an event, track or the preview, or double-click it. **Save As...** in the FX window's chain bar saves your own chain as a package.

Every one runs on the CPU and on the GPU with the same picture, keyframes like any FX, and is a pure function of the frame (grain, flicker and shake come from a seed and the frame number; Echo, Stutter and Datamosh read earlier frames through the decoder), so preview, RAM preview, prerender and render agree. Light leaks, burns and dust are generated; footage packs of them belong in the Overlays window.

## Film Emulation

**Video FX > Film > Film Emulation** simulates photographic film the way the open-source [Fotufilm](https://fotufilm.com) engine does, ported to Rust: the picture's light exposes a film stock's three layers through their measured spectral sensitivities, develops through its characteristic curves, couplers and grain (in the film's own dimensions for the chosen gauge), spreads into halation around bright light, and is then printed on photo paper (Kodak Ektacolor Edge) or release print film (Kodak Vision 2383, Fujifilm ETERNA-CP), viewed directly (slides, instant film), shown as the negative, or scanned to Cineon log for grading. 47 film profiles come with it, one preset each (colour and motion-picture negatives, slides, black and white, instant and creative stocks); every control (exposure, source illuminant, grain, halation, couplers, push/pull, film age, output medium, viewing light, printer lights) keyframes. The grain is a pure function of the seed and the frame, so preview, RAM preview, prerender and render agree. With a Vulkan GPU it runs there (about 15 ms per 1080p frame on an integrated GPU; 60-80 ms on a 16-thread CPU). The film profiles are Fotufilm's, under CC BY-SA 4.0 in the `film-profiles` folder of the install; film names identify the profiles only and belong to their makers, who are not affiliated with Milan Pro. Details: `docs/research/FILM_EMULATION.md`.

## Overlay packs

**View > Window > Overlays** keeps your overlay video packs (light leaks, film grain, dust and scratches, bokeh, flares, frames, keyed elements) in a library folder, by default `Documents\Milan Pro\Overlay Packs` (change it in **Options > Preferences > General**). Each pack is a subfolder: **Import Pack...** copies a folder or extracts a `.zip` into the library, or links an existing folder where it is. Browse by pack, favourites, recent or search (names and tags), with thumbnails that scrub as you hover. Drag an overlay onto the timeline, or double-click it to add it at the cursor on a new track; the new track gets the overlay's blend (Normal, Screen, Add, Multiply, Overlay, or a green/blue screen key), set per pack in **Pack Properties** or per overlay from its right-click menu. Removing a copied pack moves its folder to the Recycle Bin; nothing is deleted for good. Milan Pro ships no third-party overlays; **Create Sample Pack** makes a few with FFmpeg.

## Install (Windows)

Download `MilanPro-<version>-Setup.exe` from [Releases](../../releases) and run it. It installs per-user by default (no admin needed), adds a Start Menu shortcut, and can be removed from Settings > Apps.

The installer bundles [FFmpeg](https://ffmpeg.org/) 9.0.2 (GPL v3, build by Gyan Doshi), installed next to `MilanPro.exe`. Source links are in `FFMPEG-SOURCE.txt` in the install folder. When building from source, run `installer/fetch-ffmpeg.ps1` or have FFmpeg on `PATH`.

## Updates

A few seconds after startup Milan Pro asks GitHub for the latest release (it sends only a `MilanPro-Updater/<version>` user agent). When a newer version exists it shows the release notes with **Download and install**, **Remind me later** and **Skip this version**. The installer is downloaded over HTTPS, checked against its SHA-256 (`MilanPro-<version>-Setup.exe.sha256`, or the release's asset digest), and run silently; Milan Pro asks to save your project, closes, updates and starts again. Check by hand with **Help > Check for Updates...**, or turn the startup check off in **Options > Preferences > Update**.

The Update page also has the channel (**Stable**, or **Preview** for pre-releases), the skipped version, and **Keep the previous version's installer**: with it on, the current version's own installer is fetched from its release (verified the same way) before an update, and **Help > Roll Back to Previous Version** reinstalls it. A version that fails to start twice after an update offers the roll back by itself. Updates are never installed while a render or a recording is running.

Verification: the download's SHA-256 must match the release. Once the maintainer's minisign key pair exists, the checksum file is signed (`.minisig`) and the public key is compiled into Milan Pro, which then refuses unsigned updates; until then the update dialog says "SHA-256 only". Code signing: not yet (certificate pending). See [SECURITY.md](SECURITY.md).

## Import from VEGAS Pro

Milan Pro cannot read `.veg` files directly (`docs/research/VEG_FORMAT.md`). In VEGAS, choose **Tools > Scripting > Run Script...** and pick `Export to Milan Pro.cs` from the `vegas` folder of the Milan Pro install (`tools/vegas` in the source; use the `(VEGAS 13)` copy in VEGAS Pro 13 and earlier). It writes `<project>.milan.json`; open that in Milan Pro with **File > Import > VEGAS Project...**. Tracks, events (Pan/Crop, subclips, reversed events, velocity), fades, takes, groups, envelopes, Track Motion, parent/child compositing, transitions, generated media, event/track/media/output FX with their keyframes, audio FX by name, markers, regions and the project settings come across; VEGAS plug-ins that have a Milan Pro counterpart become it with their settings converted, the rest are kept as disabled OFX placeholders (they play once the plug-in is installed) and Milan Pro lists them. Picking a `.veg` there instead only adds the media it uses to Project Media.

The other way, **File > Export > VEGAS Project (via script)...** writes the same kind of file, and `Import from Milan Pro.cs` (same folder) rebuilds the project inside VEGAS through its scripting API; Milan Pro never writes `.veg` files. **File > Export > Milan Pro Project Archive...** copies a project with its media into one folder (optionally trimmed to the used ranges), and **File > Import > Media from Project...** pulls another project's media in. `docs/INTERCHANGE.md` has the details.

## OFX plug-ins

Milan Pro runs third-party OFX video effects, transitions and generators (Filter, General, Transition and Generator contexts; 8-bit, 16-bit, half or 32-bit float) in **milan-plugin-host.exe**, a separate process installed next to `MilanPro.exe`: a plug-in that crashes or hangs is stopped and bypassed with a message, and Milan Pro keeps running. Its settings stay in the project, so nothing is lost.

- **Bundled:** Milan Pro installs one OFX plug-in of its own, **VHS** (Milan VHS, NTSC composite and VHS tape emulation, a Rust port of ntscqt, with its templates as presets), in `OFX Plugins` beside `MilanPro.exe`. It is a separate program under **GPL-3.0-only** (its code derives from GPL-2.0 work by an author who named no version, which lets it be taken under GPL-3.0), with its source in `OFX Plugins\Milan VHS.ofx.bundle\Contents\Source` and in `plugins/milan-vhs`; Milan Pro itself stays MIT. It is on by default; the Plug-In Manager shows it as bundled and can turn it off. It is the only VHS: Milan Pro's own former VHS effect (VHS (Classic), `milan.fx.vhs`) is gone, and projects, presets, FX Packages and default track FX that used it open with the plug-in instead, their values mapped to its nearest parameters; the Camcorder 2003 FX Package uses its Camcorder 2003 preset. A development build run from `target\<profile>` also finds `target\milan-vhs\OFX Plugins`, which `cargo run --release --manifest-path plugins/milan-vhs/Cargo.toml --target-dir target/milan-vhs --example bundle` writes.
- **Where Milan Pro looks:** the bundled `OFX Plugins` folder first, then `C:\Program Files\Common Files\OFX\Plugins` (the standard folder, where installers put `*.ofx.bundle` folders), every folder in the `OFX_PLUGIN_PATH` environment variable (separated by `;`), and folders you add in **View > Window > Plug-In Manager > Folders > Add Folder...**.
- **Using them:** found effects appear in the Video FX window under their own grouping (for example "spektrafilm OFX"), transitions in the Transitions window and generators in Media Generators, and apply like the built-in ones, with their parameters and keyframes in the FX window. Their preset tiles (and FX Package tiles that use them) show the effect itself, rendered in the background through the plug-in host and kept in `%LOCALAPPDATA%\MilanPro\thumbs`. The FX window lays out an OFX plug-in's controls as the plug-in defines them (pages, groups, hidden and greyed parameters, labels and choice options it changes at run time) and runs its push buttons (Save Preset, Export LUT and the like) in the plug-in host; what the plug-in changes itself is written to the project. Projects store them as `ofx:<identifier>@<major version>`; a project that uses a plug-in you do not have keeps its settings and shows the FX as missing, with a red "!" on the event's fx button.
- **Other frames (temporal access):** a plug-in that reads its input at other times (denoisers, echoes, frame blends) gets Milan Pro's own frames there, the same in the preview, when seeking, in the RAM preview and in renders: on an **event** the event's source at that time through the FX before it in the chain; on a **track** the track's own picture at that time (its events, before Track Motion) through the track FX before it; on the **Video Output** the composed frame at that time through the output FX before it. It reaches 8 frames either side (further asks get the 8th) and at most 16 other frames per frame; before an event starts or after it ends it gets the nearest frame that has the event. Frames it says it needs (`getFramesNeeded`) are fetched once, before it renders, and kept for the next frames. Its parameters at other times (`paramGetValueAtTime`) are Milan's keyframes evaluated there. A transition's inputs and a nested timeline's own temporal plug-ins get their current frame; in a 32-bit float project the other frames reach a plug-in at 8 bits.
- **On-screen controls (overlays):** a plug-in's overlay (OFX `OverlayInteract`) draws over the Video Preview while it is selected in the FX window, through the event's Pan/Crop and the track's Track Motion, and takes the pen (drag) and keys there; what it changes is written to the project, one undo step per drag, keyed at the cursor when the parameter is animated. Overlays draw through the OFX 1.5 draw suite (lines, polygons, rectangles, ellipses, text, colours, line widths and stipples); one that draws with OpenGL alone shows nothing (the plug-in host has no OpenGL context), and the FX window says so.
- **Plug-In Manager** (View > Window, Ctrl+Alt+1): every plug-in with its status (OK, Failed with the reason, Disabled), a check box to turn one off, and **Rescan** (reads every plug-in again and tries failed ones again). Results are cached in `%LOCALAPPDATA%\MilanPro\plugins.json`.
- **Limits:** Milan Pro does not provide GPU render suites (CUDA, OpenCL, Metal, OpenGL), OpenGL overlays, custom parameter UIs (a parameter's own interact), parametric (curve) parameters or OFX 1.5 colour management. Plug-ins that need these, or that only run in a particular host (DaVinci Resolve-only plug-ins; the VEGAS Pro OFX bundles, which need VEGAS's private suites and DLLs: see `docs/compat/ofx-vegas15.md`), fail with the reason shown. See `docs/compat/ofx-spektrafilm.md` for Spektrafilm.

The OFX C API bindings in `crates/milan-plugin-host/src/ofx.rs` were written from the OpenFX 1.4 headers and OpenFX 1.5's `ofxDrawSuite.h`, Copyright (c) 2003-2015 (the draw suite 2003-2023) The Open Effects Association Ltd, used under the BSD 3-Clause licence.

## VST3 and CLAP plug-ins

Milan Pro runs third-party **VST3** and **CLAP** audio effects (mono, stereo, 5.1 or 7.1, 32-bit float, at the project's 48 kHz) in the same **milan-plugin-host.exe** process as OFX: a plug-in that crashes or hangs is stopped and bypassed with a message, and Milan Pro keeps running. Its settings stay in the project.

- **Where Milan Pro looks:** `C:\Program Files\Common Files\VST3` and `%LOCALAPPDATA%\Programs\Common\VST3` (`.vst3` bundles or single files), `C:\Program Files\Common Files\CLAP` and `%LOCALAPPDATA%\Programs\Common\CLAP` (`.clap` files), and folders you add in **Options > Preferences > VST Effects** (or Plug-In Manager > Folders). A VST3 bundle's `moduleinfo.json` is cross-checked against what its factory reports.
- **Using them:** found effects appear in the Audio FX menu (fx+ in the FX window) under their vendor and apply to events, tracks, busses and the master like the built-in audio FX, in preview and in renders, with their parameters, keyframes and FX automation envelopes in the FX window. A plug-in's latency is compensated in the mixer (plug-in delay compensation, sample-exact: every other path is delayed to match, and the mix runs that far ahead). **Show plug-in UI** opens the plug-in's own editor (a VST3 IPlugView, or a CLAP plug-in's GUI embedded through `clap.gui`) in a window of the plug-in host (resizable, told the display's scale, VST3 editors given the keys pressed in them; it closes with Milan Pro); what you change there is written to the project, as FX automation keys while the track records automation (Write Touch/Latch) and plays, else as values. **Load/Save .vstpreset** read and write Steinberg's preset file format; program lists appear as a Program parameter. Projects store them as `vst3:<class id>` or `clap:<id>` with the parameter values and the plug-in's own state; a project that uses a plug-in you do not have keeps its settings and shows the FX as missing, with a red "!" on the event's fx button.
- **Channels:** an effect runs in the layout of the track, bus or master it is on (mono, stereo, 5.1, 7.1) when it takes it (VST3 speaker arrangements, CLAP audio-port configurations and surround channel maps; channels are matched to Milan's order L R C LFE BL BR SL SR by speaker). Otherwise: a stereo effect on 5.1 / 7.1 processes the front pair (L R) and the other channels pass through, kept in time; a mono-only effect runs once per channel; a stereo-only effect on a mono track gets the mono signal on both inputs. The FX window says which ("Channels: Runs in 5.1...").
- **Plug-In Manager** (View > Window, Ctrl+Alt+1): VST3 and CLAP effects with their status, the layouts each takes, a check box to turn one off, and **Rescan**; results are cached in `%LOCALAPPDATA%\MilanPro\plugins.json` with the OFX plug-ins.
- **Limits:** effects only (instruments and MIDI effects are listed as unsupported; Milan Pro has no MIDI tracks); no side-chain inputs; layouts other than mono, stereo, 5.1 and 7.1 (5.0, quad, Atmos, ambisonics) are not offered, and an effect that takes none of those that fit a track (a 5.1-only one on a 7.1 bus) is bypassed there with the reason; parameter changes are sent once per block (1024 frames); the editor's controls are not shown in Milan's generic parameter grid beyond the plug-in's own parameter list. **VST2** is not supported: Steinberg no longer licenses its SDK. **DirectX (DMO)** audio plug-ins were investigated and not pursued (`docs/compat/dx-audio.md`).

VST3 is hosted through the `vst3` crate (coupler-rs, MIT OR Apache-2.0; Steinberg's VST 3 SDK is MIT-licensed from version 3.8, and Milan Pro ships no SDK code: see [docs/LICENSES.md](docs/LICENSES.md)) and CLAP through `clap-sys` (MIT OR Apache-2.0). The test plug-ins in `tools/vst3-test-plugin` and `tools/clap-test-plugin` are Milan Pro's own.

## AE-format effects (experimental)

**AE-format effects (experimental).** Milan Pro can load some effect plug-ins written for the Adobe After Effects effect API (`.aex` files) that you have installed and licensed yourself. Milan Pro includes no Adobe software and no third-party plug-ins. It implements only a basic part of the interface, similar to what video editors (rather than After Effects itself) provide: simple filters with standard controls, in 8-bit. Plug-ins that need After Effects features such as compositions, cameras, lights, masks, their own drawn controls, GPU rendering, 32-bit float or SmartFX will not work, and many commercial plug-ins check for an Adobe host or are licensed only for specific hosts; Milan Pro does not bypass any such check. Each plug-in runs in a separate process, so a failing plug-in cannot crash the editor; the Plug-In Manager shows what loaded, what did not, and why. If a vendor offers an OpenFX version, use that instead. Check your plug-in's licence before using it in Milan Pro. Adobe does not support third-party hosts of its plug-in interface.

- **Off by default.** Turn it on in **View > Window > Plug-In Manager > Folders > Experimental: AE-format effects**. Milan Pro then searches the shared plug-in folders After Effects and Premiere Pro name in the registry, `C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore` (and `...\Plugins\...`), and folders you add there (**Add AE-format Folder...**). Adobe application folders are never searched, and Adobe's own effects are listed as Blocked.
- **What runs:** effects whose PiPL says they are video effects; they appear in the Video FX window under their own category, with generic controls for sliders, angles, checkboxes, colours, points, popups, groups and layer parameters (None or this event), keyframes and presets. Effects that read other frames of their input get them. Projects store them as `aex:<match name>`, each parameter under `p<its id>`, and their flattened sequence data in the project; a project that uses an effect you do not have keeps its settings and shows it as missing.
- **Status:** every effect is **Untested** until a test of it is recorded in `docs/compat/aex.csv` (so far only Milan Pro's own test plug-in). Milan Pro reports itself to plug-ins as a third-party host (`'PrMr'`) with no serial number.
- **Limits:** 8-bit only (Premiere's float pixel-format suite is not documented publicly); no transitions (the transition suite is not documented publicly); no SmartFX, audio, custom drawn controls, options dialogs, masks, cameras or AEGP suites. The interface declarations are Milan Pro's own, written from public documentation (`docs/compat/aex-provenance.md`); they are proven only against Milan Pro's own test plug-in so far, not yet against a third-party plug-in.

Adobe, After Effects and Premiere Pro are trademarks of Adobe Inc. Milan Pro is not affiliated with, endorsed or sponsored by Adobe.

## Build from source

```bash
cargo build --release
cargo test --workspace --release
```

Requires Rust 1.85+ (edition 2024) on Windows. The repository is a Cargo workspace: the app at the root and its crates in `crates/` (`milan-core`, the data model; `milan-engine`, the timeline engine, which builds without the UI; `milan-interchange`; `milan-updater`; `milan-plugin-host`). The binaries are written to `target/release/milan-pro.exe` and `target/release/milan-plugin-host.exe` (the OFX / VST3 / CLAP plug-in host, which must sit beside it). FFmpeg comes from `installer/fetch-ffmpeg.ps1` or `PATH`. [docs/DEVELOPING.md](docs/DEVELOPING.md) covers tests, the screenshot harness, benchmarks and releases.

## Documentation

| Document | What it covers |
|---|---|
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Modules, threads, the engine's data flow, the plug-in host, theming, the test strategy and the technology decisions |
| [docs/DEVELOPING.md](docs/DEVELOPING.md) | Building, testing, the screenshot harness, adding commands, dialogs and plug-ins, releasing |
| [docs/REFERENCE_ANALYSIS.md](docs/REFERENCE_ANALYSIS.md) | The VEGAS Pro reference installation and how VEGAS's model maps onto Milan Pro's |
| [docs/REMAINING.md](docs/REMAINING.md) | Every requirement with its status, and the batches still to build (the roadmap) |
| [docs/FEATURE_PLAN.md](docs/FEATURE_PLAN.md) | The original engine design and its reasoning |
| [Look specification](docs/UI_SPEC.md) | How the interface is drawn |
| [docs/VEGAS_UI_SPEC.md](docs/VEGAS_UI_SPEC.md) | VEGAS Pro's interface, measured: the reference for layout, menus and keys |
| [docs/INTERCHANGE.md](docs/INTERCHANGE.md) | VEGAS, OTIO, EDL, FCP XML and FCPXML import and export, field by field |
| [docs/SCRIPTING.md](docs/SCRIPTING.md) | Tools › Scripting: Milan Pro's scripts (Rhai), the script API, the script menu and examples |
| [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) | The plug-in matrix (every VEGAS Pro 15 plug-in and every tested plug-in, one status each), tested VEGAS versions, example VEGAS projects, audio devices and interchange formats |
| [docs/FORMAT_SUPPORT.md](docs/FORMAT_SUPPORT.md) | Media and render formats |
| [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Playback and compositing benchmarks |
| [docs/AE_PREMIERE_PLUGINS.md](docs/AE_PREMIERE_PLUGINS.md) | The plan for hosting After Effects / Premiere Pro effect plug-ins |
| [docs/LICENSES.md](docs/LICENSES.md) | Every dependency's licence, FFmpeg's GPL, codec patents, plug-in SDKs |
| [docs/compat/](docs/compat/) | Plug-in compatibility reports (VEGAS's OFX bundles, Spektrafilm, DirectX audio) |
| [CHANGELOG.md](CHANGELOG.md) | What changed in each release |
| [CONTRIBUTING.md](CONTRIBUTING.md), [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md), [SECURITY.md](SECURITY.md) | How to contribute, how we behave, how to report a security problem |

## Roadmap

Every batch of the plan (R0-R56) is done; [docs/REMAINING.md](docs/REMAINING.md) opens with what is left (its section 5 has the scope and acceptance tests per batch). Still open after 0.14.0:

- **Maintainer actions:** confirm the open VEGAS behaviours in VEGAS and export real example projects from it ([docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)); the minisign key pair and a code-signing certificate for signed updates ([SECURITY.md](SECURITY.md)).
- **Plug-ins:** OFX overlays, temporal access (frames at other times) and GPU render suites; the rest of AE-format effect hosting beyond today's experimental 8-bit filters: float, transitions and SmartFX ([docs/AE_PREMIERE_PLUGINS.md](docs/AE_PREMIERE_PLUGINS.md)).
- **Speed:** Film Emulation runs on the CPU only (about 70-100 ms per 1080p frame).
- **VEGAS long tail**: the media long tail (R57), the event long tail (R58) and scripting (R60: Milan Pro's own Rhai scripts under Tools › Scripting, [docs/SCRIPTING.md](docs/SCRIPTING.md); VEGAS's .NET scripts cannot run) are built; R59 is built in part (audio CD burning and extraction, MIDI timecode and clock, Text to Speech, the Dashboard, Device Explorer's import from cameras and phones, Motion Tracking, External Control with a Mackie Control surface), its other items (DVD, capture, Speech to Text...) not planned.

## Contributing

Bug reports, plug-in compatibility reports and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

MIT. See [LICENSE](LICENSE). Third-party licences, including FFmpeg's GPL v3, are in [docs/LICENSES.md](docs/LICENSES.md) and, in the install folder, `THIRD-PARTY-NOTICES.txt`. Milan Pro isn't affiliated with or endorsed by VEGAS Creative Software or Sony. VEGAS is a trademark of its owner; VST is a trademark of Steinberg Media Technologies GmbH.
