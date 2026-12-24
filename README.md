<p align="center"><img src="assets/brand/readme-banner-960x260.png" width="720" alt="Milan Pro: Nonlinear Editing System"></p>

# Milan Pro

An open-source nonlinear video editor written in Rust, with a workflow modeled on Sony VEGAS Pro.

> Early development (v0.20). Editing, preview, effects, transitions, titles, audio FX, OFX video plug-ins, VST3 and CLAP audio plug-ins, recording, rendering and interchange with other editors work. What is still being built is listed under [Roadmap](#roadmap).

<p align="center"><img src="docs/images/screenshot.png" width="860" alt="Milan Pro: Project Properties with its Japanese title over the Project Media, Video Preview, Master Bus and a five-track timeline"></p>
<p align="center"><sub>Taken by the screenshot harness on its demo project.</sub></p>

## Roadmap

Every batch of the plan (R0-R56) is done; [docs/REMAINING.md](docs/REMAINING.md) opens with what is left (its section 5 has the scope and acceptance tests per batch). Still open after 0.21.0:

- **Maintainer actions:** confirm the open VEGAS behaviours in VEGAS and export real example projects from it ([docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)); the minisign key pair and a code-signing certificate for signed updates ([SECURITY.md](SECURITY.md)).
- **Plug-ins:** OFX overlays and interacts drawn with OpenGL, and the CUDA, OpenCL and Metal render suites (OpenGL render is built); the rest of AE-format effect hosting beyond today's experimental 8-bit filters: float, transitions and SmartFX ([docs/AE_PREMIERE_PLUGINS.md](docs/AE_PREMIERE_PLUGINS.md)).
- **Speed:** Film Emulation runs on the CPU only (about 70-100 ms per 1080p frame).
- **VEGAS long tail**: the media long tail (R57), the event long tail (R58) and scripting (R60: Milan Pro's own Rhai scripts under Tools › Scripting, [docs/SCRIPTING.md](docs/SCRIPTING.md); VEGAS's .NET scripts cannot run) are built; R59 is built in part (audio CD burning and extraction, MIDI timecode and clock, Text to Speech, the Dashboard, Device Explorer's import from cameras and phones, Motion Tracking, External Control with a Mackie Control surface), its other items (DVD, capture, Speech to Text...) not planned.

## Contributing

Bug reports, plug-in compatibility reports and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

MIT. See [LICENSE](LICENSE). Third-party licences, including FFmpeg's GPL v3, are in [docs/LICENSES.md](docs/LICENSES.md) and, in the install folder, `THIRD-PARTY-NOTICES.txt`. Milan Pro isn't affiliated with or endorsed by VEGAS Creative Software or Sony. VEGAS is a trademark of its owner; VST is a trademark of Steinberg Media Technologies GmbH. Adobe, After Effects and Premiere Pro are trademarks of Adobe Inc. Milan Pro is not affiliated with, endorsed or sponsored by Adobe.

The OFX C API bindings in `crates/milan-plugin-host/src/ofx.rs` were written from the OpenFX 1.4 headers (with `ofxParametricParam.h`) and OpenFX 1.5's `ofxDrawSuite.h`, Copyright (c) 2003-2015 (the draw suite 2003-2023) The Open Effects Association Ltd, used under the BSD 3-Clause licence.
