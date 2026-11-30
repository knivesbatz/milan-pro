// SPDX-License-Identifier: GPL-3.0-only
//
// Milan VHS, an OFX plug-in for NTSC composite and VHS tape emulation. Provenance: joncampbell123/composite-video-
// simulator (https://github.com/joncampbell123/composite-video-simulator, GPL-2.0) -> zhuker/ntsc
// (https://github.com/zhuker/ntsc, its Python rewrite, labelled Apache-2.0) -> JargeZ/ntscqt
// (https://github.com/JargeZ/ntscqt, a Qt application around that, labelled Apache-2.0) -> this Rust port by the Milan
// Pro contributors. Licensed under the GNU General Public License version 3 only; see LICENSE beside Cargo.toml. This
// program comes with ABSOLUTELY NO WARRANTY.

//! Makes the OFX bundle from this build, laid out as Milan Pro's installer lays it out:
//! `Milan VHS.ofx.bundle\Contents\Win64\Milan VHS.ofx` (the library, renamed), `Contents\Resources\` (the presets
//! file), `Contents\LICENSE.txt` and `Contents\Source\` (this folder without `target`).
//!
//! `cargo run --release --example bundle [-- <folder>]` builds the library and writes the bundle into `<folder>`, by
//! default `OFX Plugins` in the target folder. From Milan Pro's repository,
//! `cargo run --release --manifest-path plugins/milan-vhs/Cargo.toml --target-dir target/milan-vhs --example bundle`
//! writes `target/milan-vhs/OFX Plugins`, which Milan Pro run from `target/<profile>` searches.
use std::path::{Path, PathBuf};

fn copy_tree(from: &Path, to: &Path, skip: &dyn Fn(&Path) -> bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let p = e?.path();
        if skip(&p) {
            continue;
        }
        let dest = to.join(p.file_name().unwrap_or_default());
        if p.is_dir() { copy_tree(&p, &dest, skip)? } else { std::fs::copy(&p, &dest).map(|_| ())? }
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    // <target>/<profile>/examples/bundle(.exe)
    let profile = exe.parent().and_then(Path::parent).expect("the example runs from <target>/<profile>/examples").to_path_buf();
    // The library as this run built it (`deps`: cargo copies it up only when the library itself is the target).
    let name = format!("{}milan_vhs{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let lib = [profile.join("deps").join(&name), profile.join(&name)]
        .into_iter()
        .filter(|p| p.is_file())
        .max_by_key(|p| modified(p))
        .expect("the library is built: run `cargo build --release` (same --target-dir) before this example");
    let out = std::env::args_os().nth(1).map(PathBuf::from).unwrap_or_else(|| profile.parent().unwrap_or(&profile).join("OFX Plugins"));
    let src = Path::new(env!("CARGO_MANIFEST_DIR"));
    let contents = out.join("Milan VHS.ofx.bundle").join("Contents");
    let arch = if cfg!(windows) {
        "Win64"
    } else if cfg!(target_os = "macos") {
        "MacOS"
    } else {
        "Linux-x86-64"
    };
    std::fs::create_dir_all(contents.join(arch))?;
    std::fs::copy(&lib, contents.join(arch).join("Milan VHS.ofx"))?;
    std::fs::create_dir_all(contents.join("Resources"))?;
    std::fs::copy(src.join("resources").join(milan_vhs::params::PRESETS_FILE), contents.join("Resources").join(milan_vhs::params::PRESETS_FILE))?;
    std::fs::copy(src.join("LICENSE"), contents.join("LICENSE.txt"))?;
    let _ = std::fs::remove_dir_all(contents.join("Source"));
    copy_tree(src, &contents.join("Source"), &|p| p.parent() == Some(src) && p.file_name().is_some_and(|n| n == "target"))?;
    println!("{}", out.display());
    Ok(())
}
