//! Film Emulation tests: parity with the fotufilm engine's own tests where they state numbers (each test names the
//! fotufilm test it ports), the effect's invariants, determinism, and the registry.
use super::*;
use crate::plugins::{Val, preset_eval};

fn eval(vals: &[(&'static str, f32)]) -> FxEval {
    let info = crate::plugins::find(ID).expect("registered");
    let mut e = preset_eval(info, None);
    for (k, v) in vals {
        e.vals.retain(|x| x.0 != *k);
        e.vals.push((*k, Val::F(*v)));
    }
    e
}

fn stock_index(id: &str) -> f32 {
    STOCKS.iter().position(|s| s.0 == id).expect("listed") as f32
}

fn close(a: f32, b: f32, tol: f32, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a} vs {b} (tolerance {tol})");
}

// ---- parity with fotufilm's tests ----

/// IlluminantTests: illuminant A is at the CIE's (0.4476, 0.4074) within 3e-3; the daylight series at 6504 K sits on
/// D65's own chromaticity within 2e-3; every illuminant is 1 at its 560 nm anchor.
#[test]
fn illuminants_match_fotufilm() {
    let a = spectral::chromaticity(&spectral::illuminant_a());
    close(a[0], 0.4476, 3e-3, "A x");
    close(a[1], 0.4074, 3e-3, "A y");
    let d = spectral::chromaticity(&spectral::daylight(6504.0));
    let d65 = spectral::chromaticity(&spectral::d65());
    close(d[0], d65[0], 2e-3, "D x");
    close(d[1], d65[1], 2e-3, "D y");
    for s in [spectral::planckian(3200.0), spectral::daylight(5500.0), spectral::xenon_projection(), spectral::at_locus(4500.0)] {
        close(s[36], 1.0, 1e-6, "anchor");
    }
}

/// HalationTests: an acetate base's critical angle (42.51 degrees) and halo radius (0.238 mm), the Fresnel limits,
/// the transmittance/return round trip, half the scattered light each side of an edge, the mix, and the return
/// matrix's rows summing to each record's mix.
#[test]
fn halation_matches_fotufilm() {
    let base = halation::Base::acetate(0.13);
    close(base.critical_angle().to_degrees(), 42.51, 0.02, "critical angle");
    close(base.halo_radius_mm(), 0.238, 0.002, "halo radius");
    let n = 1.48f32;
    close(halation::reflectance(1.0, n), ((n - 1.0) / (n + 1.0)).powi(2), 1e-6, "normal incidence");
    let critical = (1.0 / n).asin();
    close(halation::reflectance((critical + 0.2).cos(), n), 1.0, 1e-6, "total internal reflection");
    for f in [0.001f32, 0.01, 0.05, 0.2] {
        let t = halation::transmittance(f, n);
        close(halation::returned_fraction(t, n), f, f * 1e-3, "round trip");
    }
    let p = halation::Profile::new(0.055, &base, 1.48);
    close(p.edge_spread(0.0), 0.5, 1e-4, "edge spread at 0");
    close(halation::mix(0.055), 0.055 / 1.055, 1e-6, "mix");
    close(halation::mix(0.0), 0.0, 1e-9, "mix 0");
    let sheet = [[1.0, 0.0, 0.3], [0.2, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let k = halation::kernel([0.05, 0.02, 0.01], &base, 0.0, Some(sheet));
    for (r, row) in k.matrix.iter().enumerate() {
        close(row.iter().sum(), k.mix[r], 1e-6, "row sum");
    }
    close(k.matrix[0][2] / k.matrix[0][0], 0.3, 1e-4, "row shape");
    let hazed = halation::kernel([0.05, 0.02, 0.01], &base, 0.01, None);
    let plain = halation::kernel([0.05, 0.02, 0.01], &base, 0.0, None);
    for (h, p) in hazed.sigma_mm.iter().zip(plain.sigma_mm) {
        close(*h, (p * p + 0.0001f32).sqrt(), 1e-6, "haze");
    }
}

/// DensitometryTests: the Status A bands peak at 620, 530 and 440 nm at 1 and read clear film as 0; the RA-4 paper's
/// neutral runs from 0.45 to 1.15 over 400-700 nm; clear paper is display white (each channel 1) and a release print's
/// clear film has its brightest channel on white, warmer than grey; a reflection print's setup prints the paper's
/// anchor density as an exact grey, as a shift of log exposure under 0.05.
#[test]
fn print_media_match_fotufilm() {
    let sa = spectral::status_a();
    for (band, peak) in sa.iter().zip([620.0, 530.0, 440.0]) {
        let i = (0..spectral::N).max_by(|a, b| band[*a].total_cmp(&band[*b])).unwrap_or(0);
        close(spectral::nm(i), peak, 0.0, "Status A peak");
        close(band[i], 1.0, 1e-6, "Status A max");
    }
    let edge = Paper::EktacolorEdge.data();
    let unmix = print::Unmix::new(&edge.analytical);
    let read = unmix.read([0.0; 3]);
    read.iter().for_each(|v| close(*v, 0.0, 1e-6, "clear read"));
    assert_eq!(unmix.amounts([0.0; 3]), [0.0; 3]);
    let (mut lo, mut hi) = (f32::MAX, 0.0f32);
    for i in 4..=64 {
        let s = edge.analytical[0][i] + edge.analytical[1][i] + edge.analytical[2][i];
        (lo, hi) = (lo.min(s), hi.max(s));
    }
    close(lo, 0.45, 0.02, "RA-4 neutral low");
    close(hi, 1.15, 0.02, "RA-4 neutral high");
    for paper in [Paper::EktacolorEdge, Paper::Vision2383, Paper::EternaCp] {
        let p = paper.data();
        let r = print::receiver(&p, false, print::reference_light(&p));
        let white = r.rgb([0.0; 3]);
        if p.lad.is_some() {
            close(white[0].max(white[1]).max(white[2]), 1.0, 1e-4, "release print white");
            assert!(white[2] < white[0], "{paper:?}: clear print film reads warmer than grey");
        } else {
            white.iter().for_each(|v| close(*v, 1.0, 1e-4, "paper white"));
        }
    }
    let mids = print::midpoints(&edge, false);
    let r = print::receiver(&edge, false, print::reference_light(&edge));
    let d: V3 = std::array::from_fn(|c| edge.curves[c].density(mids[c]) - edge.curves[c].d_min);
    let rgb = r.rgb(d);
    for c in 0..3 {
        close(rgb[c], 10f32.powf(-0.744), 1e-4, "setup grey");
        let untrimmed = edge.curves[c].log_exposure(edge.curves[c].d_min + 0.744);
        assert!((mids[c] - untrimmed).abs() < 0.05, "setup is a log exposure shift");
    }
}

/// SampledCharacteristicCurveTests: the sampled record round-trips through its inverse and its slope is continuous;
/// ExpiredFilmTests: a decade of age is one stop of speed and its fog on the green layer, blue goes first, and grain
/// rises with the fog.
#[test]
fn curves_and_ageing_match_fotufilm() {
    let st = stock::load("portra400").expect("profile");
    let c = &st.curves[1];
    assert!(c.sampled.is_some());
    for target in [c.d_min + 0.1, c.d_min + 0.7, c.d_min + 1.5] {
        close(c.density(c.log_exposure(target)), target, 1e-5, "inverse");
    }
    let s = c.sampled.as_ref().expect("sampled");
    for i in (s.x.len() / 4..3 * s.x.len() / 4).step_by(37) {
        let x = s.x[i];
        let h = 0.0005;
        let left = (s.value(x) - s.value(x - h)) / h;
        let right = (s.value(x + h) - s.value(x)) / h;
        close(left, right, 0.005, "slope continuity");
    }
    let ex = stock::load("example-negative-400").expect("example");
    let aged = ex.expired(10.0);
    let stop = 2f32.log10();
    for x in [-1.5f32, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5] {
        close(aged.curves[1].density(x + stop), ex.curves[1].density(x) + 0.08, 1e-5, "decade");
    }
    let fog: Vec<f32> = (0..3).map(|l| aged.curves[l].d_min - ex.curves[l].d_min).collect();
    assert!(fog[2] > fog[1] && fog[1] > fog[0]);
    close(aged.grain_strength / ex.grain_strength, 1.0 + 0.08, 1e-5, "grain rises with fog");
}

/// CouplerTests: the release law's threshold, midpoint and saturation (and the competitive QDI-Hill midpoint
/// 1/(1 + kappa)); the legacy warp table inverts the neutral inhibition to 5e-4 log exposure (2e-3 on a digitised
/// profile); a stock without couplers
/// gets an identity warp.
#[test]
fn couplers_match_fotufilm() {
    close(develop::release(0.0, 1.0, 1.8), 0.0, 0.0, "release 0");
    close(develop::release(0.5, 1.0, 1.8), 0.5, 1e-7, "release mid");
    close(develop::release(1.0, 1.0, 1.8), 1.0, 0.0, "release 1");
    assert!(develop::release(0.25, 1.0, 1.8) < 0.25 && develop::release(0.75, 1.0, 1.8) > 0.75);
    for kappa in [0.15f32, 0.5, 1.0, 2.5] {
        for gamma in [0.8f32, 1.0, 1.6] {
            close(develop::release(0.5, kappa, gamma), 1.0 / (1.0 + kappa), 1e-6, "QDI midpoint");
        }
    }
    for id in ["example-negative-400", "portra400", "vision250d", "superia400"] {
        let st = stock::load(id).expect("profile");
        let w = develop::coupler_warp(&st.curves, &st.inhibition, 1.0, [1.0; 3], st.release_gamma);
        for ch in 0..3 {
            for step in 0..=48 {
                let l = -3.0 + step as f32 * (6.0 / 48.0);
                let released: f32 = (0..3)
                    .map(|d| {
                        let c = &st.curves[d];
                        st.inhibition[ch][d] * develop::release((c.density(l) - c.d_min) / c.range(), 1.0, st.release_gamma[d])
                    })
                    .sum();
                let u = l - released;
                let cubic = st.release_gamma.iter().any(|g| *g != 1.0);
                // fotufilm checks its synthetic stocks to 5e-4; a digitised record's kinks cost a little more.
                close(u + develop::warp_at(&w, ch, u, cubic), l, if id.starts_with("example") { 5e-4 } else { 2e-3 }, id);
            }
        }
    }
    let mono = stock::load("example-monochrome-100").expect("example");
    assert!(develop::coupler_warp(&mono.curves, &mono.inhibition, 1.0, [1.0; 3], [1.0; 3]).iter().all(|v| *v == 0.0));
}

/// FilmStock: the 48 um aperture keeps all of a vanishing clump's granularity, and the granularity law reads 1 at the
/// density the published figure is read at; the grain sampler's table is centred and unit-variance.
#[test]
fn grain_law_matches_fotufilm() {
    close(develop::aperture_response(0.0), 1.0, 0.0, "no clump");
    close(develop::aperture_response(1e-5), 1.0, 1e-3, "tiny clump");
    assert!(develop::aperture_response(0.024) < 0.9);
    for id in ["portra400", "trix400", "velvia50", "phoenix200"] {
        let st = stock::load(id).expect("profile");
        for l in 0..3 {
            close(st.grain_modulation(l, st.granularity_anchor(l)), 1.0, 1e-5, id);
        }
    }
    let q = develop::quantiles(3.0, false);
    let mean = q.iter().sum::<f32>() / q.len() as f32;
    let var = q.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / q.len() as f32;
    close(mean, 0.0, 1e-5, "quantile mean");
    close(var, 1.0, 1e-4, "quantile variance");
}

// ---- the model's invariants ----

/// Every shipped profile reads, and mid-grey develops and prints as fotufilm calibrates it: 18% on photo paper (its
/// 0.744 D setup under D50) and on a directly viewed transparency (its mid-grey balance), neutral within 1%.
#[test]
fn every_profile_prints_mid_grey_where_fotufilm_puts_it() {
    for (i, (id, name)) in STOCKS.iter().enumerate() {
        let st = stock::load(id).unwrap_or_else(|| panic!("{id} reads"));
        assert_eq!(&st.name, name, "{id}");
        let e = eval(&[("stock", i as f32), ("grain", 0.0), ("halation", 0.0), ("medium", 1.0)]);
        let (out, code) = render(&[[0.18; 3]], 1, 1, &e, 1).expect("renders");
        assert!(!code);
        let m = medium_for(&st, 1);
        let want = if m == Medium::Direct && st.reflection_print { 0.167 } else { 0.18 };
        for c in &out {
            close(c[0], want, 0.01, name);
        }
    }
}

/// CouplerTests: couplers are transparent to neutrals through the print.
#[test]
fn couplers_leave_neutrals_alone() {
    let ramp: Vec<V3> = (-2..=3).map(|s| [0.18 * 2f32.powi(s); 3]).collect();
    for id in ["portra400", "gold200", "vision250d"] {
        let on = render(&ramp, 6, 1, &eval(&[("stock", stock_index(id)), ("grain", 0.0), ("halation", 0.0)]), 1).expect("renders").0;
        let off =
            render(&ramp, 6, 1, &eval(&[("stock", stock_index(id)), ("grain", 0.0), ("halation", 0.0), ("couplers", 0.0)]), 1).expect("renders").0;
        for c in 0..3 {
            for i in 0..6 {
                close(on[c][i], off[c][i], 2e-3, id);
            }
        }
    }
}

/// A colour develops as more than its grey: a saturated scene colour stays chromatic, on a negative the couplers change
/// it (inter-image effects), and a monochrome stock is neutral.
#[test]
fn colour_behaves() {
    let red = [[0.4, 0.05, 0.05]];
    let on = render(&red, 1, 1, &eval(&[("grain", 0.0), ("halation", 0.0)]), 1).expect("renders").0;
    assert!(on[0][0] > 2.0 * on[1][0], "red stays red: {on:?}");
    let off = render(&red, 1, 1, &eval(&[("grain", 0.0), ("halation", 0.0), ("couplers", 0.0)]), 1).expect("renders").0;
    assert!((0..3).any(|c| (on[c][0] - off[c][0]).abs() > 1e-3), "couplers act on colour");
    let bw = render(&red, 1, 1, &eval(&[("stock", stock_index("trix400")), ("grain", 0.0)]), 1).expect("renders").0;
    close(bw[0][0], bw[1][0], 1e-6, "mono");
    close(bw[1][0], bw[2][0], 1e-6, "mono");
}

/// Exposure moves the image along the film's curve, and a tungsten stock under daylight is blue where it is neutral
/// under its own light.
#[test]
fn exposure_and_source_light() {
    let g = [[0.18; 3]];
    let base = render(&g, 1, 1, &eval(&[("grain", 0.0)]), 1).expect("renders").0;
    let up = render(&g, 1, 1, &eval(&[("grain", 0.0), ("exposure", 1.0)]), 1).expect("renders").0;
    assert!(up[1][0] > base[1][0] * 1.3);
    let t = stock_index("vision500t");
    let native = render(&g, 1, 1, &eval(&[("stock", t), ("grain", 0.0)]), 1).expect("renders").0;
    let day = render(&g, 1, 1, &eval(&[("stock", t), ("grain", 0.0), ("source", 1.0)]), 1).expect("renders").0;
    close(native[0][0], native[2][0], 0.01, "tungsten native neutral");
    assert!(day[2][0] > day[0][0] * 1.2, "a tungsten stock in daylight is blue: {day:?}");
}

/// Halation lights the dark side of an edge, red first on a colour negative.
#[test]
fn halation_glows_red() {
    let (w, h) = (64usize, 16usize);
    let img: Vec<V3> = (0..w * h).map(|i| if i % w < 32 { [8.0; 3] } else { [0.01; 3] }).collect();
    let e = |s: f32| eval(&[("stock", stock_index("cinestill800t")), ("grain", 0.0), ("halation", s), ("format", 1.0)]);
    let on = render(&img, w, h, &e(1.0), 1).expect("renders").0;
    let off = render(&img, w, h, &e(0.0), 1).expect("renders").0;
    let at = 8 * w + 34;
    assert!(on[0][at] > off[0][at] * 1.05, "glow beside the edge: {} vs {}", on[0][at], off[0][at]);
    assert!(on[0][at] - off[0][at] > on[2][at] - off[2][at], "red halo");
}

// ---- determinism ----

fn frame(e: &mut FxEval, n: f32) {
    e.vals.retain(|v| v.0 != crate::mvfx::N);
    e.vals.push((crate::mvfx::N, Val::F(n)));
}

fn hash(planes: &[Vec<f32>; 3]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in planes {
        for v in p {
            for b in v.to_bits().to_le_bytes() {
                h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    h
}

fn test_picture(w: usize, h: usize) -> Vec<V3> {
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
            [x * 1.5, y, (1.0 - x) * 0.7].map(|v| v * v)
        })
        .collect()
}

/// The same frame twice, on any number of threads, after any other frame (a seek), is the same picture; the grain
/// moves with the frame number (and holds when frozen); and a fixed seed and frame give a fixed picture.
#[test]
fn deterministic() {
    let (w, h) = (96usize, 54usize);
    let img = test_picture(w, h);
    let mut e = eval(&[("seed", 7.0)]);
    frame(&mut e, 12.0);
    let a = render(&img, w, h, &e, 1).expect("renders").0;
    let b = render(&img, w, h, &e, 4).expect("renders").0;
    assert_eq!(hash(&a), hash(&b), "threads");
    let mut other = e.clone();
    for n in 0..12 {
        frame(&mut other, n as f32);
        let _ = render(&img, w, h, &other, 3);
    }
    assert_eq!(hash(&render(&img, w, h, &e, 2).expect("renders").0), hash(&a), "sequential vs seek");
    frame(&mut other, 13.0);
    assert_ne!(hash(&render(&img, w, h, &other, 2).expect("renders").0), hash(&a), "grain moves");
    let mut frozen = eval(&[("seed", 7.0), ("grain_animation", 1.0)]);
    frame(&mut frozen, 3.0);
    let f3 = hash(&render(&img, w, h, &frozen, 2).expect("renders").0);
    frame(&mut frozen, 40.0);
    assert_eq!(hash(&render(&img, w, h, &frozen, 2).expect("renders").0), f3, "frozen grain");
    // The pinned picture: Portra 400 on Ektacolor Edge, seed 7, frame 12, the 96x54 test picture.
    assert_eq!(hash(&a), PINNED, "pinned frame hash: {:#x}", hash(&a));
}

const PINNED: u64 = 0xb822_f2c3_0240_fea1;

// ---- the effect in the engine ----

/// The registry row: 48 presets (Default and one per profile, named as the profile), the GPU's own port, not named
/// Fotufilm.
#[test]
fn registry_row() {
    let info = crate::plugins::find(ID).expect("registered");
    assert_eq!(info.name, "Film Emulation");
    assert_eq!(info.gpu, Some(crate::plugins::GpuPort::Film));
    assert_eq!(info.presets.len(), STOCKS.len() + 1);
    assert_eq!(info.presets[0].name, "Default");
    for (p, s) in info.presets[1..].iter().zip(STOCKS.iter()) {
        assert_eq!(p.name, s.1);
    }
    assert!(crate::plugins::builtins().any(|p| p.id == ID));
    assert!(!info.name.to_lowercase().contains("fotufilm"));
}

/// The 8-bit effect keeps alpha and leaves transparent pixels alone; the float effect on a video-coded Rec.709 working
/// space matches it within an 8-bit step or two.
#[test]
fn applies_in_both_pipelines() {
    let (w, h) = (48usize, 27usize);
    let src = crate::generate::fill(w, h, |x, y| {
        let a = if x == 0 {
            0
        } else if x == 1 {
            128
        } else {
            255
        };
        let v = |c: usize| (c.min(255) as u32 * a / 255) as u8;
        Rgba8::from_rgba_premultiplied(v(x * 5), v(y * 9), v(90), a as u8)
    });
    let e = eval(&[("grain", 0.0)]);
    let mut img = src.clone();
    apply(&mut img, &e, 2);
    assert_ne!(img.pixels, src.pixels);
    for (a, b) in img.pixels.iter().zip(&src.pixels) {
        assert_eq!(a.a(), b.a());
        if b.a() == 0 {
            assert_eq!(a, b);
        }
    }
    let wk = crate::wide::Working::sdr(Default::default());
    let mut wide = crate::wide::from8(&src);
    apply_wide(&mut wide, &e, &wk, 2);
    let back = crate::wide::to8(&wide);
    for (a, b) in back.pixels.iter().zip(&img.pixels) {
        for c in 0..3 {
            assert!((a.to_array()[c] as i32 - b.to_array()[c] as i32).abs() <= 2, "{a:?} vs {b:?}");
        }
    }
}

#[test]
#[ignore]
fn explore() {
    for (i, (id, name)) in STOCKS.iter().enumerate() {
        let t = std::time::Instant::now();
        let e = eval(&[("stock", i as f32), ("grain", 0.0), ("halation", 0.0)]);
        let grey: Vec<V3> = [0.0f32, 0.0045, 0.018, 0.045, 0.09, 0.18, 0.36, 0.72, 1.44, 2.88].iter().map(|v| [*v; 3]).collect();
        let (out, _) = render(&grey, 10, 1, &e, 1).expect(id);
        let m = medium_for(&stock::load(id).expect("profile"), 0);
        println!(
            "{name:24} {m:?} {:?} {:?}",
            t.elapsed(),
            (0..10).map(|i| format!("{:.3},{:.3},{:.3}", out[0][i], out[1][i], out[2][i])).collect::<Vec<_>>()
        );
    }
}

/// `cargo test --release -p milan-engine --lib film::tests::bench -- --ignored --nocapture`: ms per frame, per stage.
#[test]
#[ignore]
fn bench() {
    let all = std::thread::available_parallelism().map_or(4, |n| n.get());
    for (w, h, k) in [(1920usize, 1080usize, all), (960, 540, all), (960, 540, 1)] {
        let img = test_picture(w, h);
        for (i, name) in [(0usize, "Portra 400"), (16, "Vision3 250D"), (23, "Ektachrome E100"), (33, "Tri-X 400")] {
            let e = eval(&[("stock", i as f32)]);
            let _ = render(&img, w, h, &e, k);
            if let Ok(mut p) = develop::PROFILE.lock() {
                p.clear();
            }
            let t = std::time::Instant::now();
            for _ in 0..5 {
                let _ = render(&img, w, h, &e, k);
            }
            println!("{name} {w}x{h}: {:.1} ms per frame ({k} threads)", t.elapsed().as_secs_f64() * 1000.0 / 5.0);
            let mut sums: Vec<(&str, f64)> = Vec::new();
            if let Ok(mut p) = develop::PROFILE.lock() {
                for (s, v) in p.drain(..) {
                    match sums.iter_mut().find(|x| x.0 == s) {
                        Some(x) => x.1 += v,
                        None => sums.push((s, v)),
                    }
                }
            }
            println!("  {}", sums.iter().map(|(s, v)| format!("{s} {:.1}", v / 5.0)).collect::<Vec<_>>().join(", "));
        }
    }
}
