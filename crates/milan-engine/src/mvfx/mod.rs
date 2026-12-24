//! MVFX: the looks, optical tricks, temporal effects and transitions of 2001-2009 emo / pop-punk and hip-hop music
//! videos (`docs/research/MUSIC_VIDEO_2000S.md`), and FX Packages (saved chains of FX). Where VEGAS Pro had a
//! built-in of the same purpose the plug-in carries VEGAS's name, parameters and ranges; the era's other techniques
//! have plain descriptive names.
//!
//! Every plug-in has a CPU kernel (the reference, here) and a GPU port (`engine/gpu/mvfx.rs` and its WGSL) that gives
//! the same bits: the kernels are written with `pm`'s portable maths. Temporal plug-ins are pure functions of the
//! frame: their randomness comes from a seed and the frame number (`frame_vals` adds the time to their values), and
//! the ones that look at earlier source frames (Echo, Stutter, Datamosh) read them through the frame's `Sources`
//! (`event_fx`), so seeking, RAM preview, prerendering and rendering agree.
use crate::Rgba8Image;
use std::sync::Arc;
use crate::composite::Sources;
use crate::plan::{EventPlan, SrcAt};
use crate::plugins::{FxEval, Val};
use crate::vfx::{self, ColorOp};

pub mod looks;
pub mod optics;
pub mod packages;
pub mod pm;
#[cfg(test)]
mod review;
pub mod temporal;
#[cfg(test)]
mod temporal_tests;
pub mod trans;

/// R50: the registry rows (`SETS`) live with the plug-in registry in `milan-core`; the kernels are here.
pub use crate::plugins::mvfx::{SETS, all, find};

// ---- dispatch (from `vfx::apply`, `vfx::color_op_for`, `transition::mix`, `plan`) ----

/// An MVFX video FX on `img`; false for an id that is not one.
pub fn apply(img: &mut Rgba8Image, e: &FxEval, k: usize) -> bool {
    if find(e.id).is_none() {
        return false;
    }
    let [w, h] = img.size;
    if w == 0 || h == 0 {
        return true;
    }
    if let Some(op) = color_op_for(e) {
        vfx::color_op(img, &op, k);
    } else if let Some(steps) = recipe(e, w, h) {
        *img = run(&steps, &[img], k);
    }
    true
}

/// The `ColorOp` of an MVFX colour plug-in (`GpuPort::ColorOp`).
pub fn color_op_for(e: &FxEval) -> Option<ColorOp> {
    looks::color_op_for(e)
}

/// An MVFX transition of A into B at 0 < p < 1 (both the same size); None for another id.
pub fn mix(e: &FxEval, a: &Rgba8Image, b: &Rgba8Image, p: f32, k: usize) -> Option<Rgba8Image> {
    let [w, h] = a.size;
    recipe_tr(e, w, h, p).map(|s| run(&s, &[a, b], k))
}

/// Keys the plan adds to a temporal plug-in's values: its time (s), frame number and frame rate.
pub const T: &str = "_t";
pub const N: &str = "_n";
pub const FPS: &str = "_fps";

/// The plug-ins that change with time without a keyframe (grain, flicker, shake, strobe...): the plan gives them
/// their time, so each frame is its own picture (and frames without them keep one key).
pub fn temporal(id: &str) -> bool {
    looks::TEMPORAL.contains(&id)
        || optics::TEMPORAL.contains(&id)
        || temporal::TEMPORAL.contains(&id)
        || trans::TEMPORAL.contains(&id)
        || crate::film::temporal(id)
}

/// `plan::evals`: `e` at time `t` (its own time: event-relative for event FX) on an `fps` grid.
pub fn frame_vals(e: &mut FxEval, t: f64, fps: f64) {
    if temporal(e.id) {
        let fps = if fps > 0.0 { fps } else { 30.0 };
        e.vals.push((T, Val::F(t as f32)));
        e.vals.push((N, Val::F((t * fps + 1e-6).floor() as f32)));
        e.vals.push((FPS, Val::F(fps as f32)));
    }
}

/// The frame number a temporal plug-in was evaluated at (0 without one: a chooser thumbnail, a test).
pub fn frame_no(e: &FxEval) -> i64 {
    e.f(N) as i64
}

/// Some FX in `fx` reads earlier source frames (or, R33 temporal, is an OFX plug-in that reads other frames).
pub fn needs_sources(fx: &[FxEval]) -> bool {
    fx.iter().any(|f| temporal::reads_sources(f.id) || crate::ofx::is_temporal(f.id))
}

/// A chain with an FX that reads earlier source frames on 8 bits (MVFX Echo, Stutter, Datamosh): a float project
/// runs all of it on 8 bits. OFX temporal plug-ins alone do not count (they get float frames).
pub fn needs_8bit_sources(fx: &[FxEval]) -> bool {
    fx.iter().any(|f| temporal::reads_sources(f.id))
}

/// `composite::event_image`'s event FX: `fx` on `img` (event `e`'s source at `size`) in order; an FX that reads
/// earlier source frames gets each through the FX before it (and the flicker filter, when the event has it).
pub fn event_fx(img: &mut Rgba8Image, e: &EventPlan, src: &mut dyn Sources, size: (u32, u32), k: usize) {
    for (i, f) in e.fx.iter().enumerate() {
        match earlier(e, f) {
            Some(offsets) => {
                let raw: Vec<Option<Arc<Rgba8Image>>> = std::iter::once(0).chain(offsets).map(|o| raw_frame(e, o, src, size)).collect();
                let frames: Vec<Option<Arc<Rgba8Image>>> = raw[1..].iter().map(|r| r.clone().map(|r| through(e, &e.fx[..i], r, k))).collect();
                temporal::combine(img, f, &frames, &raw, k);
            }
            None if crate::ofx::is_temporal(f.id) => {
                // R33 temporal: an OFX plug-in's Source at another time is this event's input there, from the frames
                // around this one (`composite::temporal_input`); without them (a chooser tile, a test), the source
                // frame there through the FX before it.
                let (shape, inst, before) = (img.size, f.t("ofx.inst").to_string(), &e.fx[..i]);
                let mut fetch = |layer: i32, offset: f64| {
                    if layer != 0 {
                        return None;
                    }
                    let got = if crate::composite::around().is_some() {
                        crate::composite::temporal_input(src, &inst, offset, [shape[0], shape[1]], true, k, false)
                    } else {
                        raw_frame(e, -(offset.round() as i64), src, size).map(|r| through(e, before, r, k))
                    };
                    got.filter(|i| i.size == shape)
                };
                crate::ofx::apply_with(img, f, &mut fetch);
            }
            None if f.id.starts_with(crate::aex::PREFIX) => {
                // A5: an AE-format effect may check out this event's source at other times (its raw source: the chain
                // before it is not run again, shortcut).
                let shape = img.size;
                let mut fetch = |_layer: i32, offset: f64| raw_frame(e, -(offset.round() as i64), src, size).filter(|i| i.size == shape);
                crate::ofx::apply_with(img, f, &mut fetch);
            }
            None => vfx::apply(img, f, k),
        }
    }
}

/// Source frame `sf - offset` of event `e` (clamped to the media's first frame) at `size`, as decoded.
pub fn raw_frame(e: &EventPlan, offset: i64, src: &mut dyn Sources, (w, h): (u32, u32)) -> Option<Arc<Rgba8Image>> {
    let sf = (e.src.sf? - offset).max(0);
    src.get(&SrcAt { m: e.src.m.clone(), sf: Some(sf), generator: None, nested: None }, w, h).filter(|i| i.size == [w as usize, h as usize])
}

/// A decoded frame through the flicker filter (when the event has it) and `before` (the FX ahead of the one asking).
fn through(e: &EventPlan, before: &[FxEval], mut img: Arc<Rgba8Image>, k: usize) -> Arc<Rgba8Image> {
    if e.flicker {
        crate::composite::reduce_flicker(Arc::make_mut(&mut img), k);
    }
    for f in before {
        vfx::apply(Arc::make_mut(&mut img), f, k);
    }
    img
}

/// The source frames (offsets back from the current one) FX `f` of event `e` reads; None: it reads none (a still,
/// generated media or a nested timeline has no earlier frames: the FX then runs alone).
pub fn earlier(e: &EventPlan, f: &FxEval) -> Option<Vec<i64>> {
    if !temporal::reads_sources(f.id) || e.src.sf.is_none() || e.src.generator.is_some() || e.src.nested.is_some() {
        return None;
    }
    Some(temporal::offsets(f))
}

// ---- recipes: what both compositors run ----

/// A kernel: the pixel at (x, y) from settings `m`, tables `d` and pictures A and B (B is A when a step reads one).
pub type Kernel = fn(m: &pm::M, d: &[u32], x: i32, y: i32, a: pm::Img, b: pm::Img) -> crate::Rgba8;

/// Where a step reads a picture: input `n` (an FX's picture is input 0; a transition's A and B are 0 and 1; Echo's
/// earlier frames follow) or the result of an earlier step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Src {
    In(usize),
    Step(usize),
}

/// One step of a plug-in's recipe. The last step's picture is the result; every picture is the inputs' size.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // a few steps per FX evaluation, never stored in bulk; boxing buys nothing
pub enum Step {
    /// Kernel `entry` (`fs_<entry>` in the WGSL) over A, reading B too.
    K { entry: &'static str, m: pm::M, data: Vec<u32>, a: Src, b: Src },
    /// `vfx::blur`'s three box passes per axis.
    Blur { of: Src, rx: usize, ry: usize },
    /// `composite::draw` onto a transparent picture through `m` (pixels to pixels).
    Draw { of: Src, m: crate::composite::Affine, bilinear: bool },
}

pub(crate) fn k(entry: &'static str, m: pm::M, data: Vec<u32>, a: Src, b: Src) -> Step {
    Step::K { entry, m, data, a, b }
}

/// Every kernel, by entry name.
pub fn kernel(entry: &str) -> Kernel {
    [looks::KERNELS, optics::KERNELS, temporal::KERNELS, trans::KERNELS]
        .iter()
        .flat_map(|s| s.iter())
        .find(|k| k.0 == entry)
        .map(|k| k.1)
        .unwrap_or_else(|| panic!("no MVFX kernel {entry}"))
}

/// A recipe on the CPU: the reference.
pub fn run(steps: &[Step], inputs: &[&Rgba8Image], k: usize) -> Rgba8Image {
    let mut done: Vec<Rgba8Image> = Vec::with_capacity(steps.len());
    for s in steps {
        let pick = |src: Src, done: &[Rgba8Image]| -> Rgba8Image {
            match src {
                Src::In(n) => inputs[n].clone(),
                Src::Step(n) => done[n].clone(),
            }
        };
        let out = match s {
            Step::K { entry, m, data, a, b } => {
                let (pa, pb) = (pick(*a, &done), pick(*b, &done));
                let f = kernel(entry);
                pm::kernel2(&pa, &pb, k, |x, y, ia, ib| f(m, data, x, y, ia, ib))
            }
            Step::Blur { of, rx, ry } => {
                let mut img = pick(*of, &done);
                vfx::blur(&mut img, *rx, *ry, k);
                img
            }
            Step::Draw { of, m, bilinear } => {
                let img = pick(*of, &done);
                let mut out = Rgba8Image::new(img.size, crate::Rgba8::TRANSPARENT);
                crate::composite::draw(&mut out, &img, *m, 1.0, *bilinear, k);
                out
            }
        };
        done.push(out);
    }
    done.pop().unwrap_or_else(|| inputs[0].clone())
}

/// The recipe of video FX `e` on a `w` x `h` picture; None for an id that is not an MVFX kernel FX (the colour ones
/// are `ColorOp`s; Echo, Stutter and Datamosh take theirs from `temporal::recipe_with`).
pub fn recipe(e: &FxEval, w: usize, h: usize) -> Option<Vec<Step>> {
    looks::recipe(e, w, h).or_else(|| optics::recipe(e, w, h)).or_else(|| temporal::recipe(e, w, h))
}

/// The recipe of transition `e` at 0 < p < 1.
pub fn recipe_tr(e: &FxEval, w: usize, h: usize, p: f32) -> Option<Vec<Step>> {
    trans::recipe(e, w, h, p)
}

/// The GPU's parity tolerance for an MVFX plug-in: blurs 3 in 255, the rest 2.
#[cfg(test)]
pub fn tolerance(id: &str) -> u8 {
    if optics::BLURS.contains(&id) || looks::BLURS.contains(&id) || trans::BLURS.contains(&id) { 3 } else { 2 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::{ParamKind, ParamSpec, PluginKind};
    use std::collections::HashSet;

    /// Every row: a unique id (among all built-ins), a description, a "Default" preset first, valid defaults and
    /// preset keys, a GPU port; no artist, director, label or trademark in a name.
    #[test]
    fn registry_rows_are_valid() {
        let mut ids: HashSet<&str> = crate::plugins::PLUGINS.iter().map(|p| p.id).collect();
        for p in all() {
            assert!(ids.insert(p.id), "duplicate id {}", p.id);
            assert!(!p.desc.is_empty() && p.gpu.is_some(), "{}", p.id);
            assert!(p.presets.first().is_some_and(|d| d.name == "Default" && d.vals.is_empty()), "{}: a Default preset first", p.id);
            let keys: HashSet<&str> = p.params.iter().map(|s| s.key).collect();
            assert_eq!(keys.len(), p.params.len(), "{}", p.id);
            for s in p.params {
                assert!(!s.key.starts_with('_'), "{} {}", p.id, s.key);
                match s.kind {
                    ParamKind::Float { min, max, default } => assert!(min < max && min <= default && default <= max, "{} {}", p.id, s.key),
                    ParamKind::Choice { options, default } => assert!(default < options.len(), "{} {}", p.id, s.key),
                    ParamKind::Color { default } => assert!(default.iter().all(|v| (0.0..=1.0).contains(v))),
                    _ => {}
                }
            }
            for pr in p.presets {
                for (k, v) in pr.vals {
                    let base = k.rsplit_once('.').filter(|(_, c)| ["r", "g", "b", "a"].contains(c)).map(|(b, _)| b);
                    let spec = p.params.iter().find(|s| s.key == *k || Some(s.key) == base);
                    assert!(spec.is_some(), "{} preset {}: {k}", p.id, pr.name);
                    if let Some(ParamSpec { kind: ParamKind::Float { min, max, .. }, .. }) = spec {
                        assert!((*min..=*max).contains(v), "{} preset {}: {k} = {v} outside {min}..{max}", p.id, pr.name);
                    }
                }
            }
            for word in packages::BANNED {
                let lower = |s: &str| s.to_lowercase();
                assert!(!lower(p.name).contains(word) && p.presets.iter().all(|pr| !lower(pr.name).contains(word)), "{}: {word}", p.id);
            }
            assert!(crate::plugins::find(p.id).is_some(), "{} is found", p.id);
        }
    }

    /// Highlight Glow: a bright blue beam glows over its radius; a bright peach face beside it does not, unless "Protect
    /// skin tones" is off; "Show what glows" shows the beam and not the face.
    #[test]
    fn highlight_glow_glows_beams_and_not_faces() {
        use crate::plugins::{eval, find, new_fx};
        use crate::project::{Keyframe, Keyframes};
        use crate::vfx::apply;
        use crate::Rgba8;
        let (w, h) = (400usize, 540usize);
        let (face, beam) = (Rgba8::from_rgb(250, 222, 196), Rgba8::from_rgb(200, 240, 255));
        let mut src = Rgba8Image { size: [w, h], pixels: vec![Rgba8::from_rgb(0, 0, 0); w * h] };
        for y in 0..h {
            for x in 0..w {
                if (20..80).contains(&x) {
                    src.pixels[y * w + x] = face;
                } else if (300..320).contains(&x) {
                    src.pixels[y * w + x] = beam;
                }
            }
        }
        let info = find("milan.fx.highlight_glow").unwrap();
        let run = |vals: &[(&str, f32)]| {
            let mut fx = new_fx(info, None);
            for &(k, v) in vals {
                fx.params.insert(k.into(), Keyframes { keys: vec![Keyframe { t: 0.0, v, curve: Default::default() }] });
            }
            let mut img = src.clone();
            apply(&mut img, &eval(&fx, 0.0).unwrap(), 1);
            img
        };
        let lum = |img: &Rgba8Image, x: usize| img.pixels[h / 2 * w + x].to_array()[..3].iter().map(|&c| c as u32).sum::<u32>();
        let on = run(&[]);
        assert!(lum(&on, 325) > 60, "beside the beam: {}", lum(&on, 325));
        assert!(lum(&on, 85) < 6, "beside the face: {}", lum(&on, 85));
        assert_eq!(on.pixels[h / 2 * w + 50], face, "the face itself");
        let off = run(&[("protect_skin", 0.0)]);
        assert!(lum(&off, 85) > 60, "an unprotected face glows: {}", lum(&off, 85));
        let sky = Rgba8Image { size: [w, h], pixels: vec![Rgba8::from_rgb(90, 150, 235); w * h] };
        let mut lit = sky.clone();
        let mut fx = new_fx(info, None);
        fx.params.insert("radius".into(), Keyframes { keys: vec![Keyframe { t: 0.0, v: 10.0, curve: Default::default() }] });
        apply(&mut lit, &eval(&fx, 0.0).unwrap(), 1);
        assert_eq!(lit, sky, "a blue sky does not glow");
        let shown = run(&[("show_source", 1.0)]);
        assert!(lum(&shown, 310) > 200 && lum(&shown, 50) < 6, "{} {}", lum(&shown, 310), lum(&shown, 50));
    }

    /// Every plug-in and preset renders on the chooser's sample, the same on one stripe as on several; every
    /// transition is exactly A at 0 and B at 1 and moves between.
    #[test]
    fn every_entry_renders_striped_as_single() {
        use crate::{thumbs, transition};
        let pic = crate::generate::fill(160, 90, |x, y| {
            crate::Rgba8::from_rgba_premultiplied(
                (x * 3 % 256) as u8 / 2,
                (y * 5 % 256) as u8 / 2,
                ((x + y) % 128) as u8,
                if (x / 20 + y / 20) % 5 == 0 { 128 } else { 255 },
            )
        });
        for info in all() {
            for pr in info.presets {
                let mut e = crate::plugins::preset_eval(info, Some(pr));
                frame_vals(&mut e, 1.3, 30.0);
                assert_eq!(thumbs::preset_thumb(info, Some(pr), 0.4).size, [thumbs::W, thumbs::H], "{}", info.id);
                match info.kind {
                    PluginKind::VideoFx => {
                        let (mut one, mut many) = (pic.clone(), pic.clone());
                        vfx::apply(&mut one, &e, 1);
                        vfx::apply(&mut many, &e, 4);
                        assert!(one.pixels == many.pixels, "{} {}", info.id, pr.name);
                    }
                    _ => {
                        let mut b = pic.clone();
                        b.pixels.reverse();
                        assert!(transition::mix(&e, &pic, &b, 0.0, 2).pixels == pic.pixels, "{} {}", info.id, pr.name);
                        assert!(transition::mix(&e, &pic, &b, 1.0, 2).pixels == b.pixels, "{} {}", info.id, pr.name);
                        let mid = transition::mix(&e, &pic, &b, 0.5, 1);
                        assert!(mid.pixels == transition::mix(&e, &pic, &b, 0.5, 4).pixels, "{} {}", info.id, pr.name);
                        assert!(
                            mid.pixels != pic.pixels || transition::mix(&e, &pic, &b, 0.25, 1).pixels != pic.pixels,
                            "{} {} moves",
                            info.id,
                            pr.name
                        );
                    }
                }
            }
        }
    }
}
