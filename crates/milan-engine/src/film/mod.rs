//! Film Emulation (`milan.fx.film`): a spectral film simulation ported from the Fotufilm engine
//! (https://github.com/DhaliwalX/fotufilm-engine, https://fotufilm.com; Copyright 2026 MUAStudio Inc., Apache-2.0).
//! See docs/research/FILM_EMULATION.md for what maps to what and where Milan's port differs.
//!
//! The model follows fotufilm's stages: scene light (linear Rec.2020) exposes the film's three layers through their
//! spectral sensitivities (`recon`), emulsion diffusion and halation spread it (`halation`), the characteristic curves
//! and DIR couplers develop it into dye density, grain varies that density in film dimensions (`develop`), and the
//! output medium prints, projects, scans or shows it (`print`), ending as display light.
//!
//! Real time, as fotufilm makes it: everything spectral is baked into 33^3 tables when a setting that needs them
//! changes (the exposure table per stock and source light, the film table per stock and medium, the paper table per
//! medium and viewing light), cached, and only sampled per pixel; the curves are 1D tables; grain, halation and the
//! couplers' diffusion are separate spatial passes. Grain is a pure function of the seed, the frame number and the
//! pixel, so seeking, RAM preview, prerendering and rendering agree.
//!
//! The 47 film profiles are CC BY-SA 4.0 data files beside the app (`assets/film-profiles`, `stock::profile_dirs`).
//! Colour: 8-bit projects are display-referred Rec.709 coded with the compositing gamma; the effect decodes them to
//! linear light (white = 1.0, so a mid-grey 0.18 meters as the film's mid-grey), converts to Rec.2020, and brings the
//! print's display light (linear Display P3) back to Rec.709 and the same coding. Float projects convert from and to
//! their working space (`apply_wide`); scene-linear HDR light above 1.0 exposes the film as more light.
pub mod data;
pub mod develop;
pub mod halation;
pub mod lut;
mod pool;
pub mod print;
pub mod recon;
#[cfg(test)]
mod review;
pub mod spectral;
pub mod stock;
#[cfg(test)]
mod tests;
pub mod xenon;

use std::sync::{Arc, Mutex};
use crate::plugins::FxEval;
use crate::{Rgba8, Rgba8Image};
use lut::Lut3;
use print::{Medium, Output, Paper, PaperStage};
use spectral::V3;
use stock::Stock;

pub use crate::plugins::film::{ID, STOCKS, stock_id};

/// Changes every frame without a keyframe (its grain).
pub fn temporal(id: &str) -> bool {
    id == ID
}

/// A gauge: frame height (mm) and its film base.
pub fn format(id: &str) -> (f32, halation::Base) {
    let cine = halation::Base::acetate(0.135);
    match id {
        "super8" => (4.0, cine),
        "16mm" => (7.4, cine),
        "super35" => (18.7, cine),
        "120" => (56.0, halation::Base::acetate(0.10)),
        "4x5" => (95.0, halation::Base::estar(0.19)),
        "instaxmini" => (46.0, halation::Base::estar(0.10)),
        "instaxsquare" => (62.0, halation::Base::estar(0.10)),
        "instaxwide" => (62.0, halation::Base::estar(0.10)),
        _ => (24.0, halation::Base::acetate(0.13)),
    }
}

const FORMAT_IDS: [&str; 9] = ["super8", "16mm", "super35", "35mm", "120", "4x5", "instaxmini", "instaxsquare", "instaxwide"];

/// The effect's values, read from its evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub stock: &'static str,
    pub format: Option<&'static str>,
    pub coverage: f32,
    pub exposure: f32,
    /// None: the stock's own reference light.
    pub source_kelvin: Option<f32>,
    pub highlights: f32,
    pub shadows: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub grain: f32,
    pub grain_size: f32,
    pub seed: u32,
    pub frozen: bool,
    pub halation: f32,
    pub halo_colour: f32,
    pub couplers: f32,
    pub push: f32,
    pub age: f32,
    pub medium: usize,
    pub viewing: Option<f32>,
    pub print_exposure: f32,
    pub lights: V3,
}

impl Settings {
    pub fn of(e: &FxEval) -> Settings {
        let source = e.i("source");
        let src = [None, Some(6504.0), Some(5500.0), Some(3200.0), Some(2856.0), Some(e.f("source_kelvin").clamp(1000.0, 25000.0))];
        Settings {
            stock: stock_id(e.i("stock")),
            format: e.i("format").checked_sub(1).and_then(|i| FORMAT_IDS.get(i).copied()),
            coverage: (e.f("coverage") / 100.0).clamp(0.05, 1.0),
            exposure: e.f("exposure"),
            source_kelvin: src.get(source).copied().flatten(),
            highlights: e.f("highlights").clamp(-1.0, 1.0),
            shadows: e.f("shadows").clamp(-1.0, 1.0),
            saturation: e.f("saturation").max(0.0),
            vibrance: e.f("vibrance").clamp(-1.0, 1.0),
            grain: e.f("grain").max(0.0),
            grain_size: e.f("grain_size").clamp(0.5, 4.0),
            seed: e.f("seed").round().max(0.0) as u32,
            frozen: e.i("grain_animation") == 1,
            halation: e.f("halation").max(0.0),
            halo_colour: e.f("halo_colour").clamp(0.0, 1.0),
            couplers: e.f("couplers").max(0.0),
            push: e.f("push"),
            age: e.f("age").max(0.0),
            medium: e.i("medium"),
            viewing: [None, Some(5003.0), Some(2856.0), Some(6504.0)].get(e.i("viewing")).copied().flatten(),
            print_exposure: e.f("print_exposure"),
            lights: [e.f("printer_red"), e.f("printer_green"), e.f("printer_blue")],
        }
    }
}

/// What a stock lands on for a `medium` choice: its own (its native print, or direct view for a transparency) or the
/// choice where the stock can take it (fotufilm's `PrintPaper.resolved(for:)`).
pub fn medium_for(st: &Stock, choice: usize) -> Medium {
    let positive = st.reversal || st.reflection_print;
    let own = if positive {
        Medium::Direct
    } else {
        match st.native_print.as_deref() {
            Some("vision-2383") => Medium::Print(Paper::Vision2383),
            Some("eterna-cp") => Medium::Print(Paper::EternaCp),
            _ => Medium::Print(Paper::EktacolorEdge),
        }
    };
    let asked = match choice {
        1 => Medium::Print(Paper::EktacolorEdge),
        2 => Medium::Print(Paper::Vision2383),
        3 => Medium::Print(Paper::EternaCp),
        4 => Medium::Direct,
        5 => Medium::Negative,
        6 => Medium::Cineon,
        _ => own,
    };
    match asked {
        // A slide is viewed (positive papers are not ported); a negative has no direct view of its own.
        Medium::Print(_) | Medium::Negative | Medium::Cineon if positive => Medium::Direct,
        Medium::Direct if !positive => own,
        m => m,
    }
}

// ---- caches: a few entries each, newest first ----

struct Cache<K, V> {
    items: Mutex<Vec<(K, Arc<V>)>>,
    limit: usize,
}

impl<K: PartialEq + Clone, V> Cache<K, V> {
    const fn new(limit: usize) -> Self {
        Cache { items: Mutex::new(Vec::new()), limit }
    }
    fn get(&self, key: &K, make: impl FnOnce() -> Option<V>) -> Option<Arc<V>> {
        if let Some(v) = self.items.lock().ok()?.iter().find(|e| &e.0 == key).map(|e| e.1.clone()) {
            return Some(v);
        }
        let v = Arc::new(make()?);
        let mut items = self.items.lock().ok()?;
        items.retain(|e| &e.0 != key);
        items.insert(0, (key.clone(), v.clone()));
        items.truncate(self.limit);
        Some(v)
    }
}

type StockKey = (&'static str, u32, u32);
static STOCK_CACHE: Cache<StockKey, Stock> = Cache::new(16);
static EXPOSURE_CACHE: Cache<(StockKey, u32), Lut3> = Cache::new(12);
static DEVELOP_CACHE: Cache<(StockKey, [u32; 5]), develop::Develop> = Cache::new(8);
static OUTPUT_CACHE: Cache<(StockKey, Medium, u32, [u32; 3], u32), Output> = Cache::new(12);
static PAPER_CACHE: Cache<(Paper, bool, u32), Lut3> = Cache::new(8);

fn bits(v: f32) -> u32 {
    v.to_bits()
}

/// The stock as developed: its push/pull condition, then `age` years of storage.
fn developed_stock(id: &'static str, push: f32, age: f32) -> Option<Arc<Stock>> {
    STOCK_CACHE.get(&(id, bits(push), bits(age)), || Some(stock::load(id)?.pushed(push).expired(age)))
}

/// Everything a frame needs, prepared (cached) for `s`.
pub struct Prepared {
    pub dev: Arc<develop::Develop>,
    pub exposure: Arc<Lut3>,
    pub out: Arc<Output>,
    pub medium: Medium,
    pub frame_mm: f32,
    pub print_shift: V3,
    pub enlarger_mm: f32,
}

pub fn prepare(s: &Settings) -> Option<Prepared> {
    let sk: StockKey = (s.stock, bits(s.push), bits(s.age));
    let st = developed_stock(s.stock, s.push, s.age)?;
    let (frame_mm, base) =
        format(s.format.or(st.native_format.as_deref().and_then(|f| FORMAT_IDS.iter().find(|i| **i == f).copied())).unwrap_or("35mm"));
    let scene_k = s.source_kelvin.unwrap_or(st.reference_kelvin);
    let exposure = EXPOSURE_CACHE.get(&(sk, bits(scene_k)), || {
        let reference = spectral::at_locus(st.reference_kelvin);
        let scene = spectral::at_locus(scene_k);
        Some(recon::exposure_table(&st.sensitivity, &scene, &reference))
    })?;
    let dk = (sk, [bits(s.couplers), bits(s.halation), bits(s.halo_colour), bits(base.thickness_mm), bits(base.index)]);
    let dev = DEVELOP_CACHE.get(&dk, || Some(develop::Develop::new((*st).clone(), s.couplers, s.halation, s.halo_colour, &base)))?;
    let medium = medium_for(&st, s.medium);
    let viewing = s.viewing.map_or(0, bits);
    let lights = match medium {
        Medium::Print(p) if p.data().projected => s.lights.map(|v| v.clamp(1.0, 50.0)),
        _ => [25.0; 3],
    };
    let direct_ev = if medium == Medium::Direct { s.print_exposure.clamp(-6.0, 6.0) } else { 0.0 };
    let out =
        OUTPUT_CACHE.get(&(sk, medium, viewing, lights.map(bits), bits(direct_ev)), || Some(output(&st, medium, s.viewing, lights, direct_ev)))?;
    let ev = s.print_exposure.clamp(-6.0, 6.0) * 2f32.log10();
    // More print exposure makes a negative-working print darker: the control is stated as the picture's lightness.
    let print_shift = match medium {
        Medium::Print(_) | Medium::Cineon => [-ev; 3],
        _ => [0.0; 3],
    };
    let enlarger_mm = match medium {
        Medium::Print(p) if p.data().projected => 0.003,
        Medium::Print(_) => 0.004,
        Medium::Cineon => 0.003,
        _ => 0.0,
    };
    Some(Prepared { dev, exposure, out, medium, frame_mm, print_shift, enlarger_mm })
}

fn output(st: &Stock, medium: Medium, viewing: Option<f32>, lights: V3, direct_ev: f32) -> Output {
    match medium {
        Medium::Print(paper) => {
            let p = paper.data();
            let mono = st.monochrome;
            let lut = PAPER_CACHE
                .get(&(paper, mono, viewing.map_or(0, bits)), || Some(print::paper_lut(paper, mono, viewing.map(spectral::print_light))))
                .unwrap_or_else(|| Arc::new(print::paper_lut(paper, mono, None)));
            let curves = print::print_curves(&p, mono);
            let ranges: V3 = std::array::from_fn(|c| curves[c].range());
            Output {
                film: print::print_film_lut(st, paper, lights),
                paper: Some(PaperStage {
                    mid: print::midpoints(&p, mono),
                    tables: curves.clone().map(|c| develop::Table::of(&c)),
                    curves,
                    ranges,
                    lut,
                }),
                mono,
                code_values: false,
                knee: None,
            }
        }
        Medium::Direct => Output {
            film: print::direct_film_lut(st, direct_ev),
            paper: None,
            mono: st.monochrome,
            code_values: false,
            knee: (!st.reflection_print).then_some(0.7),
        },
        Medium::Negative => Output { film: print::negative_film_lut(st), paper: None, mono: st.monochrome, code_values: false, knee: None },
        Medium::Cineon => {
            let line = print::cineon_line();
            let range = line.range();
            Output {
                film: print::cineon_film_lut(st),
                paper: Some(PaperStage {
                    mid: [0.0; 3],
                    tables: std::array::from_fn(|_| develop::Table::of(&line)),
                    curves: [line.clone(), line.clone(), line],
                    ranges: [range; 3],
                    lut: Arc::new(print::cineon_lut()),
                }),
                mono: false,
                code_values: true,
                knee: None,
            }
        }
    }
}

/// fotufilm's SDR highlight shoulder (`ColorScience.highlightShoulder` with a ceiling of 1).
pub(crate) fn shoulder(x: f32, knee: f32) -> f32 {
    if x <= knee {
        return x;
    }
    let (over, room) = (x - knee, 1.0 - knee);
    knee + room * over / (over + room)
}

/// The frame number grain is drawn for, from the evaluation (0 for a still or a chooser thumbnail).
fn frame_seed(e: &FxEval, s: &Settings) -> u32 {
    let n = if s.frozen { 0 } else { crate::mvfx::frame_no(e) as u64 };
    let mixed = (s.seed as u64 ^ 0x4649_4C4D).wrapping_add(n.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    develop::pcg((mixed ^ (mixed >> 32)) as u32)
}

/// `input` (linear Rec.2020 scene light, `w` x `h`) through the film; None when the stock's profile is missing.
/// The result is three planes of linear Rec.709 display light, or (`true`) of Cineon code values.
pub fn render(input: &[V3], w: usize, h: usize, e: &FxEval, k: usize) -> Option<([Vec<f32>; 3], bool)> {
    let s = Settings::of(e);
    let p = prepare(&s)?;
    let fr = frame(&p, &s, e, w, h, k);
    // Inside a frame the GPU compositor composes, a piece the CPU code makes runs its film there too (`gpu::film`).
    if let Some(out) = crate::gpu::film::offload(&p, &fr, input) {
        return Some((out, p.out.code_values));
    }
    let mut out = develop::run(&p.dev, &fr, input);
    if p.out.code_values {
        return Some((out, true));
    }
    let knee = p.out.knee;
    develop::par_planes(&mut out, w, h, k, |_, [r, g, b]| {
        for x in 0..r.len() {
            let mut c = [r[x], g[x], b[x]];
            if let Some(knee) = knee {
                c = c.map(|v| shoulder(v, knee));
            }
            let v = spectral::mul(&spectral::P3_TO_SRGB, c);
            (r[x], g[x], b[x]) = (v[0].max(0.0), v[1].max(0.0), v[2].max(0.0));
        }
    });
    Some((out, false))
}

/// The develop's per-frame settings for a `w` x `h` picture.
pub(crate) fn frame<'a>(p: &'a Prepared, s: &Settings, e: &FxEval, w: usize, h: usize, k: usize) -> develop::Frame<'a> {
    let px_mm = w.min(h).max(1) as f32 / (p.frame_mm * s.coverage);
    develop::Frame {
        w,
        h,
        px_mm,
        gain: s.exposure.clamp(-10.0, 10.0).exp2(),
        highlights: s.highlights,
        shadows: s.shadows,
        saturation: s.saturation,
        vibrance: s.vibrance,
        grain: s.grain,
        grain_size: s.grain_size,
        seed: frame_seed(e, s),
        exposure: &p.exposure,
        out: &p.out,
        print_shift: p.print_shift,
        enlarger_mm: p.enlarger_mm,
        threads: k.max(1),
    }
}

/// `f(y, row)` over the rows of `v` (`w` wide) on up to `k` threads.
fn par_rows<T: Send>(v: &mut [T], w: usize, k: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let rows = v.len() / w.max(1);
    let per = rows.div_ceil(k.max(1)).max(1);
    let f = &f;
    pool::run(
        v.chunks_mut(per * w.max(1))
            .enumerate()
            .map(|(i, chunk)| {
                Box::new(move || chunk.chunks_mut(w.max(1)).enumerate().for_each(|(j, r)| f(i * per + j, r))) as Box<dyn FnOnce() + Send + '_>
            })
            .collect(),
    );
}

pub(crate) fn missing(id: &str) {
    static WARNED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    if let Ok(mut w) = WARNED.lock() {
        if !w.iter().any(|x| x == id) {
            log::warn!("Film Emulation: film profile '{id}' not found in {:?}; the picture passes through", stock::profile_dirs());
            w.push(id.to_string());
        }
    }
}

/// The effect on an 8-bit picture (premultiplied, Rec.709 coded with the compositing gamma).
pub fn apply(img: &mut Rgba8Image, e: &FxEval, k: usize) {
    let [w, h] = img.size;
    if w == 0 || h == 0 {
        return;
    }
    let decode: [f32; 256] = std::array::from_fn(|v| crate::wide::video_to_lin(v as f32 / 255.0));
    let mut input = INPUTS.take(w * h);
    let px = &img.pixels;
    par_rows(&mut input, w, k, |y, row| {
        for (x, v) in row.iter_mut().enumerate() {
            let [r, g, b, a] = px[y * w + x].to_array();
            if a == 0 {
                *v = [0.0; 3];
                continue;
            }
            let un = |c: u8| if a == 255 { decode[c as usize] } else { crate::wide::video_to_lin((c as f32 / a as f32).min(1.0)) };
            *v = spectral::mul(&spectral::SRGB_TO_2020, [un(r), un(g), un(b)]);
        }
    });
    let rendered = render(&input, w, h, e, k);
    INPUTS.give([input]);
    let Some((out, code)) = rendered else {
        missing(Settings::of(e).stock);
        return;
    };
    par_rows(&mut img.pixels, w, k, |y, row| {
        for (x, p) in row.iter_mut().enumerate() {
            let a = p.a();
            if a == 0 {
                continue;
            }
            let i = y * w + x;
            let q = |v: f32| {
                let c = if code { v } else { crate::wide::lin_to_video(v) };
                (c.clamp(0.0, 1.0) * a as f32).round() as u8
            };
            *p = Rgba8::from_rgba_premultiplied(q(out[0][i]), q(out[1][i]), q(out[2][i]), a);
        }
    });
    develop::PLANES.give(out);
}

/// The effect on a float picture in working space `wk` (premultiplied).
pub fn apply_wide(img: &mut crate::wide::WImage, e: &FxEval, wk: &crate::wide::Working, k: usize) {
    use crate::wide::{Prim, conv, mul};
    let [w, h] = img.size;
    if w == 0 || h == 0 {
        return;
    }
    let to2020 = conv(wk.prim, Prim::Rec2020);
    let mut input = INPUTS.take(w * h);
    let px = &img.px;
    par_rows(&mut input, w, k, |y, row| {
        for (x, v) in row.iter_mut().enumerate() {
            let p = px[y * w + x];
            *v = if p[3] > 0.0 {
                let lin = [p[0], p[1], p[2]].map(|c| wk.decode(c / p[3]));
                to2020.map_or(lin, |m| mul(m, lin))
            } else {
                [0.0; 3]
            };
        }
    });
    let rendered = render(&input, w, h, e, k);
    INPUTS.give([input]);
    let Some((out, code)) = rendered else {
        missing(Settings::of(e).stock);
        return;
    };
    let from709 = conv(Prim::Rec709, wk.prim);
    par_rows(&mut img.px, w, k, |y, row| {
        for (x, p) in row.iter_mut().enumerate() {
            let a = p[3];
            if a <= 0.0 {
                continue;
            }
            let i = y * w + x;
            let v = [out[0][i], out[1][i], out[2][i]];
            let c = if code { v } else { from709.map_or(v, |m| mul(m, v)).map(|x| wk.encode(x)) };
            *p = [c[0] * a, c[1] * a, c[2] * a, a];
        }
    });
    develop::PLANES.give(out);
}

/// The effect's scene-light pictures, kept between frames as the develop's planes are (`develop::Kept`).
static INPUTS: develop::Kept<V3> = develop::Kept::new();
