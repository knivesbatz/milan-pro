## Notes

Everything below is a description of what Milan Pro ships and under which terms, written by the project. It is not
legal advice. Anyone who distributes Milan Pro, or products made with it, is responsible for checking that these
terms and the patent position in their country fit what they do.

### Milan Pro

Milan Pro's own code, the three test plug-ins in `tools/` (OFX, VST3, CLAP; each with its own `Cargo.lock`, whose
only direct dependencies are `clap-sys` and `vst3`, listed below) and the VEGAS scripts in `tools/vegas/` are MIT
(`LICENSE`). Contributions are accepted under the same terms (`CONTRIBUTING.md`). "VEGAS" is a trademark of its
owner; Milan Pro is not affiliated with or endorsed by VEGAS Creative Software or Sony.

The bundled OFX plug-in in `plugins/milan-vhs` (Milan VHS) is not part of Milan Pro and not MIT: see the next section.

\\\ Milan VHS, the bundled OFX plug-in (GPL-3.0-only, a separate program)

Milan Pro's installer also ships **Milan VHS** (OFX identifier `org.milanpro.vhs`, shown as "VHS" in the Video FX
window), an NTSC composite and VHS tape emulation. It is a **separate program under the GNU General Public License,
version 3 only**, distributed alongside Milan Pro (an aggregate on one distribution medium, GPL-3.0 section 5); its
licence does not extend to Milan Pro, and Milan Pro's MIT licence does not cover it. It is its own Cargo workspace
(`plugins/milan-vhs`, with no dependencies), its own binary (`OFX Plugins\Milan VHS.ofx.bundle\Contents\Win64\Milan
VHS.ofx` in the install folder), and it runs in Milan Pro's plug-in host process through the OpenFX interface like any
third-party OFX plug-in; none of its code is in `crates/` or `src/`, and Milan Pro works without it (a project that uses
it keeps the FX, bypassed).

Provenance: **joncampbell123/composite-video-simulator** (https://github.com/joncampbell123/composite-video-simulator,
C++, the original, under the GPL-2.0: no licence file in 2019, a bare GPL-2.0 `LICENSE` since 2026-05-14) ->
**zhuker/ntsc** (https://github.com/zhuker/ntsc, "a python3.6 rewrite" of it, labelled Apache-2.0) -> **JargeZ/ntscqt**
(https://github.com/JargeZ/ntscqt, labelled Apache-2.0) -> the Rust port by the Milan Pro contributors. Every source
file carries `SPDX-License-Identifier: GPL-3.0-only` and this chain, except `src/ofx.rs` (Milan Pro's own OpenFX
declarations, MIT, copied).

Why version 3: the original carries a bare GPL-2.0 `LICENSE` and no licence notice or version statement in its files or
README. GPL-2.0 section 9 lets a recipient choose any version the Free Software Foundation has published when the
program specifies none, so the port is distributed under GPL-3.0, which (unlike GPL-2.0) is compatible with the
Apache-2.0 that zhuker/ntsc and ntscqt put on their changes (the ported code of theirs is `src/ntsc.rs`,
`src/ntsc_ring.rs` and the templates in `src/params.rs`). The residual risk: if the original's bare licence file were
read as "version 2 only", that choice would not be available.

Source (GPL-3.0 section 6): the installer puts the plug-in's complete corresponding source, `plugins/milan-vhs`
without its `target` folder, in `OFX Plugins\Milan VHS.ofx.bundle\Contents\Source`, and its licence text in
`Contents\LICENSE.txt`; `plugins/milan-vhs/README.md` says how to build it. It is also in this repository.

### How the acceptance check works

`cargo deny` is not part of the toolchain this project pins (it is a separate install), so the licence check is
`tools/licenses.ps1 -Check`: it reads every crate's `Cargo.toml` from the local registry, compares every licence
expression with the permissive list in the script, and fails when the committed `docs/LICENSES.md` or
`THIRD-PARTY-NOTICES.txt` is stale. A crate with a licence outside that list shows up in the Flagged section above
and is a review item, not a build break. The script also flags git and path dependencies and crates missing from the
local registry (run `cargo build` first). `Cargo.lock` lists the crates of every target platform (macOS, Linux and
Wayland crates among them), so the tables are a superset of what the Windows build compiles.

`THIRD-PARTY-NOTICES.txt` adds, after these notes, the licence files of the crates themselves (for a choice of
licences the MIT file when MIT is offered, else the Apache-2.0 one, and every NOTICE file), each distinct text once
with the crates that carry it, so the copyright and permission notices travel with the binaries.

### FFmpeg (GPL v3)

Milan Pro decodes, encodes and probes media by running `ffmpeg.exe` and `ffprobe.exe` as separate processes
(`crates/milan-engine/src/decode.rs`, `crates/milan-engine/src/render/templates.rs`, `crates/milan-engine/src/media.rs`); it never links FFmpeg's libraries. The installer bundles the
build pinned in `installer/fetch-ffmpeg.ps1`: **FFmpeg 9.0.2, `ffmpeg-9.0.2-full_build-shared`, built by Gyan
Doshi** (https://github.com/GyanD/codexffmpeg/releases/tag/9.0.2). The build's own `README.txt` (installed as
`FFMPEG-README.txt`) states "License: GPL v3", and `fetch-ffmpeg.ps1` writes the same into `FFMPEG-SOURCE.txt`: the
binaries are **GPL v3**. Among the external libraries that README lists are **libx264** and **libx265** (both GPL) and
the other GPL components of Gyan's full build. Milan Pro treats this as aggregation: the MIT program and the GPL programs
sit side by side in one installer and talk through pipes, and the GPL applies to FFmpeg and its source, not to Milan
Pro. The install folder carries `FFMPEG-LICENSE.txt` and `FFMPEG-README.txt` from the build and `FFMPEG-SOURCE.txt`,
which gives the FFmpeg source tarball (https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.xz) and the build's source
repository, as the GPL's written offer. The build contains **no libfdk-aac** (a "nonfree" component Gyan's builds do
not include; AAC comes from FFmpeg's native `aac` encoder, see the encoder list in `docs/REMAINING.md` section 4.3).
Anyone who replaces the bundled FFmpeg with their own build takes on that build's terms.

### Codec patents

FFmpeg implements H.264/AVC, H.265/HEVC, AAC, AC-3 and E-AC-3, MPEG-2, DTS and others. Some of these are covered by
patents in some countries, and patent pools (for example for H.264, HEVC and AAC) licence encoders and decoders.
Milan Pro and its contributors hold no codec patent licences and grant none; the MIT licence covers copyright only.
Whether a given use of these codecs needs a licence depends on the country, the use (personal, commercial,
distribution) and the volume, and is the responsibility of the person distributing or using the software. The
built-in render templates (`docs/FORMAT_SUPPORT.md`) use H.264, HEVC, AAC, AV1, ProRes, DNxHD, FLAC, MP3 and PCM;
DTS encoding is FFmpeg's experimental core-only `dca` encoder and is not offered by a template. Plain-text summary:
Milan Pro gives you the tools; the codec licensing position is yours to check.

### OpenFX (BSD 3-Clause)

`crates/milan-plugin-host/src/ofx.rs` holds hand-written Rust `#[repr(C)]` declarations of the parts of the OpenFX 1.4 C
API that Milan Pro hosts. The names, constants and string values come from the OpenFX headers (`ofxCore.h`,
`ofxProperty.h`, `ofxImageEffect.h`, `ofxParam.h` and others), Copyright (c) 2003-2015 The Open Effects Association
Ltd, under the BSD 3-Clause licence. No header file is vendored; the attribution is in that file and in `README.md`.

### VST 3

VST 3 plug-ins are hosted through the `vst3` crate (coupler-rs, 0.3.0, **MIT OR Apache-2.0**), which ships Rust
bindings pre-generated from the VST 3 API headers (`src/bindings.rs` in the crate; the build runs no generator and
needs no SDK). Before version 3.8, Steinberg licensed the VST 3 SDK under its proprietary VST 3 licence or the GPL v3;
Steinberg announced the move of SDK 3.8 to the **MIT licence** in 2025, which `README.md` repeats. This review did not
download Steinberg's licence text (the `vst3` crate's changelog only records that 0.3.0 builds against SDK 3.8.0), so
that statement is **to verify** against Steinberg's own licence file before it is relied on. Either way, Milan Pro
ships no code from the Steinberg SDK: no SDK sources, headers or binaries are in this repository or the installer,
only the crate's bindings. "VST" is a trademark of
Steinberg Media Technologies GmbH. **VST 2** is not supported, as Steinberg no longer licenses that SDK.

### CLAP (MIT)

CLAP plug-ins are hosted through the `clap-sys` crate (0.6.0, MIT/Apache-2.0), the Rust translation of the CLAP C
headers; the CLAP specification itself is MIT.

### ASIO (not used)

The Steinberg ASIO SDK may not be redistributed, so Milan Pro does not use it: audio runs through WASAPI, via `cpal`
(Apache-2.0, its `asio` feature off: `Cargo.toml` enables none) and the project's own WASAPI exclusive-mode output
(`crates/milan-engine/src/wasapi.rs`). Preferences offer no ASIO device type (`docs/COMPATIBILITY.md`, Audio devices).

### Camera RAW SDKs (not used)

RED R3D, Blackmagic RAW and ARRIRAW decoding need proprietary SDKs whose licences do not allow redistribution with an
MIT project, and FFmpeg has no decoders for them. Milan Pro ships none and reads none of those formats
(`docs/REMAINING.md`, requirement 7.19 and section 6).

### VEGAS's bundled plug-ins (not shipped)

VEGAS Pro's OFX, DirectX audio and FileIO plug-ins are licensed to VEGAS's users with VEGAS. Milan Pro ships none of
them and copies nothing from them. A user who adds VEGAS's OFX folder in the Plug-In Manager has them tried in the
plug-in host under their own VEGAS licence; they do not run outside VEGAS, which they check for
(`docs/compat/ofx-vegas15.md`).

### Contributor Covenant (CC BY 4.0)

`CODE_OF_CONDUCT.md` is the Contributor Covenant, version 2.1 (https://www.contributor-covenant.org), used under the
Creative Commons Attribution 4.0 licence, with the attribution the Covenant asks for kept in the file.

### Fonts

Milan Pro bundles no font files of its own. The interface uses Tahoma, with Segoe UI as its fallback, both
read at run time from the Windows fonts folder on the user's machine (`src/ui/fonts.rs`); they are not redistributed.
When a face is missing, egui's own bundled fonts stand in: these ship inside the `epaint_default_fonts` crate
(licence expression `(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0`), namely Ubuntu-Light (Ubuntu Font Licence
1.0), NotoEmoji-Regular (SIL Open Font Licence 1.1), Hack-Regular (MIT, with Bitstream Vera and DejaVu notices) and
emoji-icon-font (MIT, John Slegers). Their licence texts are in that crate's `fonts/` folder.

### TLS roots (`webpki-roots`, CDLA-Permissive-2.0)

The updater's HTTPS client (`ureq` with `rustls`) trusts the Mozilla CA bundle compiled into the `webpki-roots` crate,
which is distributed under the Community Data License Agreement - Permissive 2.0. `rustls` itself is Apache-2.0 OR
ISC OR MIT.

### Inno Setup

The Windows installer is built with Inno Setup 6 (Jordan Russell, Martijn Laan), under the Inno Setup licence: a
permissive licence that allows commercial use and redistribution of the generated installers while asking that the
copyright notices and web addresses in the installer itself stay in place. Milan Pro's installer changes none of
them. Inno Setup is a build tool: none of its source is in this repository, and the generated `Setup.exe` is the only
part users receive.

### Film Emulation: Fotufilm engine (Apache-2.0), film profiles (CC BY-SA 4.0), xenon spectrum (BSD 3-Clause)

The Film Emulation video FX (`crates/milan-engine/src/film/`, and its GPU passes `crates/milan-engine/src/gpu/film.rs` and
`film.wgsl`) is ported from the Fotufilm engine,
https://github.com/DhaliwalX/fotufilm-engine (Fotufilm, https://fotufilm.com), Copyright 2026 MUAStudio Inc., licensed
under the Apache License, Version 2.0 (https://www.apache.org/licenses/LICENSE-2.0). Every ported file says so in its
header together with what was changed. The engine's NOTICE file reads, in full: "Fotufilm / https://fotufilm.com /
Copyright 2026 MUAStudio Inc. / Project-authored code is licensed under the Apache License, Version 2.0. The 47 film
profiles have separate CC BY-SA 4.0 terms; see licenses/FILM-PROFILES.txt. The editor glyphs have separate CC BY-SA 4.0
terms; see licenses/GLYPHS.txt. Third-party components retain their own licences; see THIRD_PARTY_NOTICES.md. No
trademark rights are granted." Milan Pro uses none of the glyphs. The measured print-media tables it ports (Kodak
Ektacolor Edge, Kodak Vision 2383 and Fujifilm ETERNA-CP 3513DI, digitised by that project from the manufacturers'
datasheets) and its three synthetic example stocks (`crates/milan-engine/src/film/examples/`) are Apache-2.0 there too.
The CIE colour-matching functions and illuminant D65 are the CIE's open data.

The 47 film profiles are not code: they are data files under the Creative Commons Attribution-ShareAlike 4.0
International licence (https://creativecommons.org/licenses/by-sa/4.0/), credited to Fotufilm (https://fotufilm.com),
Copyright 2026 MUAStudio Inc. Milan Pro ships compact adaptations of them (only the fields it renders, numbers rounded
to 6 significant digits, made by `tools/film-profiles.py`), which stay under CC BY-SA 4.0. They live in
`crates/milan-engine/assets/film-profiles/` with the full licence (`LICENSE`) and a notice saying what changed
(`NOTICE.txt`), and the installer puts all three in the `film-profiles` folder beside `MilanPro.exe`. Milan Pro's MIT
licence does not cover them. Pictures rendered with a profile are not brought under its licence and need no
attribution.

One table is neither: the filtered xenon projector spectrum (`crates/milan-engine/src/film/xenon.rs`) is transcribed
from `colour.SDS_LIGHT_SOURCES["Kinoton 75P"]` of the colour-science library, Copyright 2013 Colour Developers, under
the BSD 3-Clause License, whose notice and disclaimer are reproduced in full in that file. Redistribution and use in
source and binary forms, with or without modification, are permitted provided that the copyright notice, the three
conditions and the disclaimer are retained, and the name of the copyright holder and its contributors are not used to
endorse or promote derived products.

"Fotufilm" and "MUA Studio" are their owners' names; no trademark rights are granted, and Milan Pro's effect is called
Film Emulation. Film stock and manufacturer names (Kodak, Fujifilm, Ilford, Agfa, Harman, CineStill, Lomography and
their product names) are the trademarks of their respective owners, used only to identify which profile is which;
Milan Pro is not affiliated with or endorsed by them, by Fotufilm or by MUAStudio Inc.

### What the installer ships

`MilanPro.exe` and `milan-plugin-host.exe` (MIT, built from this repository with the crates above), `LICENSE.txt`
(this project's MIT licence), `THIRD-PARTY-NOTICES.txt` (this file's plain-text form with the licence texts), the FFmpeg programs, DLLs and
their licence, readme and source files, the VEGAS export scripts, and the Film Emulation film profiles in
`film-profiles` (CC BY-SA 4.0, with their `LICENSE` and `NOTICE.txt`), and, as a separate GPL-3.0-only program, the
Milan VHS OFX plug-in in `OFX Plugins\Milan VHS.ofx.bundle` with its licence and complete source. Nothing else.
