// SPDX-License-Identifier: GPL-2.0-only
//
// Milan VHS, an OFX plug-in for NTSC composite and VHS tape emulation. Provenance: joncampbell123/composite-video-
// simulator (GPL-2.0) -> zhuker/ntsc (its Python rewrite) -> JargeZ/ntscqt (a Qt application around that) -> this
// Rust port by the Milan Pro contributors. Licensed under the GNU General Public License version 2 only; see LICENSE
// beside Cargo.toml. This program comes with ABSOLUTELY NO WARRANTY.

//! Bands of rows on scoped threads (Milan Pro's `composite::par_bands`, MIT, by the same contributors): every
//! function the port runs in parallel computes each row from its inputs alone, so the result is the same on any
//! number of threads.

/// `f(first_row, rows)` over bands of whole rows (`w` items each), every band but the last a multiple of `align` rows,
/// on up to `k` scoped threads (one band when `k` is 1).
pub fn par_bands<T: Send>(px: &mut [T], w: usize, align: usize, k: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let rows = px.len() / w.max(1);
    if k <= 1 || rows < 2 * k * align.max(1) {
        f(0, px);
        return;
    }
    let align = align.max(1);
    let per = rows.div_ceil(k).div_ceil(align) * align;
    let f = &f;
    std::thread::scope(|s| {
        for (i, chunk) in px.chunks_mut(per * w).enumerate() {
            s.spawn(move || f(i * per, chunk));
        }
    });
}

/// The threads a frame runs on: the machine's, at most 16.
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 16)
}
