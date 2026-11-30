<!-- SPDX-License-Identifier: GPL-3.0-only -->
# Milan VHS (OFX plug-in)

NTSC composite and VHS tape emulation as an OpenFX filter: identifier `org.milanpro.vhs`, version 1.0, label "VHS",
grouping "Milan". It is a Rust port of the emulation in [ntscqt](https://github.com/JargeZ/ntscqt) (`app/ntsc.py` and
the frame step of `app/Renderer.py`) with every ntscqt parameter, a camcorder date stamp and a Seed as OFX parameters,
and ntscqt's four built-in templates plus three tape looks as presets.

Milan Pro installs it in `<install folder>\OFX Plugins\Milan VHS.ofx.bundle` and runs it in its plug-in host process,
like any OFX plug-in. Any other OFX host that takes 8-bit or 32-bit float RGBA can run it too.

## Why it is a separate program

Milan Pro is MIT. This plug-in is **GPL-3.0-only** (`LICENSE`, the GNU General Public License version 3) because of
where its code comes from:

1. [joncampbell123/composite-video-simulator](https://github.com/joncampbell123/composite-video-simulator), C++, the
   original, under the GPL-2.0. It had no licence file in 2019 and has carried a bare GPL-2.0 `LICENSE` since
   2026-05-14.
2. [zhuker/ntsc](https://github.com/zhuker/ntsc), labelled Apache-2.0, describes itself as a Python 3.6 rewrite of
   composite-video-simulator.
3. [JargeZ/ntscqt](https://github.com/JargeZ/ntscqt), labelled Apache-2.0, a Qt application built on zhuker/ntsc.
4. This Rust port, by the Milan Pro contributors.

Why version 3: the original's `LICENSE` is the bare GPL-2.0 text, and none of its files nor its README carries a
licence notice or says which version of the licence applies. GPL-2.0 section 9 lets a recipient choose any version
the Free Software Foundation has published when the program specifies none, so the port is distributed under
GPL-3.0, which (unlike GPL-2.0) is compatible with the Apache-2.0 that zhuker/ntsc and ntscqt put on their changes
(the ports of those changes are `src/ntsc.rs`, `src/ntsc_ring.rs` and the templates in `src/params.rs`). The residual
risk: if the original's bare licence file were read as "version 2 only", that choice would not be available.

The port is kept out of Milan Pro's own code: it is its own Cargo workspace, its own binary, and it talks to Milan Pro
only through the OpenFX interface across a process boundary (Milan Pro's plug-in host). Milan Pro and this plug-in are
shipped side by side in one installer (an aggregate, GPL-3.0 section 5); Milan Pro works without it (its own MIT
"VHS (Classic)" effect is unchanged), and the plug-in works in other hosts.

Every source file starts with `SPDX-License-Identifier: GPL-3.0-only` and this provenance, except `src/ofx.rs`: Milan
Pro's own OpenFX declarations (MIT, copied unchanged; MIT code may be part of a GPL-3.0 work).

## Source

The installer puts this whole folder (without `target`) in `Milan VHS.ofx.bundle\Contents\Source\` beside the binary,
and the licence in `Contents\LICENSE.txt`: the complete corresponding source travels with every copy of the binary
(GPL-3.0 section 6). It has no dependencies; `cargo build --release` builds it offline.

## Layout

| File | What |
| --- | --- |
| `src/lib.rs` | The OFX entry points: describe, parameters and groups, render (8-bit and float, any row order) |
| `src/params.rs` | Parameters (names, ranges, defaults), presets, and the settings of a frame |
| `src/vhs.rs` | A frame through the emulation at ntscqt's 600-line working height, the date stamp, alpha |
| `src/ntsc.rs`, `src/ntsc_ring.rs` | The emulation (from ntscqt's `ntsc.py`) and its ringing pattern |
| `src/fft.rs` | Radix-2 and Bluestein transforms for the ringing |
| `src/par.rs` | Rows on threads |
| `src/ofx.rs` | Milan Pro's OpenFX declarations (MIT) |
| `resources/org.milanpro.vhs.presets.json` | The presets for hosts that read them from the bundle (Milan Pro does) |
| `examples/bundle.rs` | Makes the bundle from a build |
| `examples/render_raw.rs` | One frame without a host (Milan Pro's end-to-end test compares with it) |

Determinism: every random number is a function of the Seed, the frame number (the OFX render time, which counts frames)
and the sample's position, so a frame renders the same alone or in sequence, on any number of threads, in a preview or
a render.

## Building and testing

```
cargo build --release          # target/release/milan_vhs.dll: rename to "Milan VHS.ofx" in a bundle
cargo test --release           # determinism, fixed hashes, resolution independence, ringing, presets file
cargo run --release --example bundle -- "<folder>"   # after the build: writes <folder>\Milan VHS.ofx.bundle
```

From Milan Pro's repository, `cargo build --release --manifest-path plugins/milan-vhs/Cargo.toml --target-dir
target/milan-vhs` and then `cargo run --release --manifest-path plugins/milan-vhs/Cargo.toml --target-dir
target/milan-vhs --example bundle` write `target/milan-vhs/OFX Plugins`, which Milan Pro searches when it runs from
`target/<profile>` (a development build). `MILAN_VHS_WRITE_PRESETS=1 cargo test` rewrites the presets file from
`src/params.rs`.
