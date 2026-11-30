//! Halation: light that crosses the film base, reflects off its back and exposes the emulsion again around bright
//! sources, fitted as a mixture of three Gaussians per record.
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: the legacy model of `Halation.swift` (`FilmBase`, `Halation.kernel(returned:base:hazeMM:
//! returnMatrix:)`, `Profile`, `Optics`, `simplexFit`, `mixMatrix`) rewritten in Rust. fotufilm's calibrated and
//! estimated annular profiles are not ported (its renderer leaves them off by default too).

/// The film base: its thickness and refractive index per record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Base {
    pub thickness_mm: f32,
    pub index: f32,
    pub record_index: Option<[f32; 3]>,
}

impl Base {
    pub const fn acetate(thickness_mm: f32) -> Base {
        Base { thickness_mm, index: 1.48, record_index: Some([1.474, 1.480, 1.489]) }
    }
    pub const fn estar(thickness_mm: f32) -> Base {
        Base { thickness_mm, index: 1.64, record_index: Some([1.635, 1.643, 1.657]) }
    }
    pub fn critical_angle(&self) -> f32 {
        (1.0 / self.index).asin()
    }
    pub fn halo_radius_mm(&self) -> f32 {
        2.0 * self.thickness_mm * self.critical_angle().tan()
    }
    fn index_of(&self, l: usize) -> f32 {
        self.record_index.map_or(self.index, |r| r[l])
    }
}

const SCALE_RATIO: f32 = 1.7;
const BOUNCES: usize = 5;
const ANGLES: usize = 256;

/// The halo as the kernel lays it: three Gaussian scales (mm), each record's weights over them, and the return matrix
/// (receiver rows by source columns) the returned light is mixed back through.
#[derive(Clone, Debug, PartialEq)]
pub struct Kernel {
    pub sigma_mm: [f32; 3],
    pub weights: [[f32; 3]; 3],
    pub mix: [f32; 3],
    pub matrix: [[f32; 3]; 3],
}

struct Optics {
    cos: Vec<f32>,
    sin: Vec<f32>,
    rs: Vec<f32>,
    rp: Vec<f32>,
    lambertian: Vec<f32>,
    step: f32,
}

pub fn polarized_reflectance(cos_theta: f32, n: f32) -> (f32, f32) {
    let ci = cos_theta.clamp(0.0, 1.0);
    let si = (1.0 - ci * ci).sqrt();
    let so = n * si;
    if so >= 1.0 {
        return (1.0, 1.0);
    }
    let co = (1.0 - so * so).sqrt();
    let s = (n * ci - co) / (n * ci + co);
    let p = (n * co - ci) / (n * co + ci);
    (s * s, p * p)
}

pub fn reflectance(cos_theta: f32, n: f32) -> f32 {
    let (s, p) = polarized_reflectance(cos_theta, n);
    0.5 * (s + p)
}

impl Optics {
    fn new(index: f32) -> Optics {
        let n = index.max(1.001);
        let step = std::f32::consts::FRAC_PI_2 / ANGLES as f32;
        let mut o = Optics { cos: vec![], sin: vec![], rs: vec![], rp: vec![], lambertian: vec![], step };
        for i in 0..ANGLES {
            let th = (i as f32 + 0.5) * step;
            let (c, s) = (th.cos(), th.sin());
            let (rs, rp) = polarized_reflectance(c, n);
            o.cos.push(c);
            o.sin.push(s);
            o.rs.push(rs);
            o.rp.push(rp);
            o.lambertian.push(2.0 * c * s);
        }
        o
    }
}

fn survival(t: f32, cos_theta: f32) -> f32 {
    let e = t.max(1e-30).ln() / cos_theta.max(1e-6);
    if e < -80.0 { 0.0 } else { e.exp() }
}

fn returned_fraction_with(t: f32, o: &Optics) -> f32 {
    let mut total = 0.0;
    for i in 0..ANGLES {
        let per = survival(t, o.cos[i]);
        if per <= 0.0 {
            continue;
        }
        let (mut so_far, mut sum) = (per, 0.0);
        for m in 1..=BOUNCES {
            let k = (2 * m - 1) as i32;
            sum += 0.5 * (o.rs[i].powi(k) + o.rp[i].powi(k)) * so_far;
            so_far *= per;
        }
        total += sum * o.lambertian[i];
    }
    total * o.step
}

/// The fraction of exposing light a base of single-pass transmittance `t` returns (`Halation.returnedFraction`).
pub fn returned_fraction(t: f32, n: f32) -> f32 {
    returned_fraction_with(t, &Optics::new(n))
}

fn transmittance_with(fraction: f32, o: &Optics) -> f32 {
    if fraction <= 0.0 {
        return 0.0;
    }
    let (mut lo, mut hi) = (1e-6f32, 0.999f32);
    if returned_fraction_with(hi, o) <= fraction {
        return hi;
    }
    for _ in 0..28 {
        let mid = (lo * hi).sqrt();
        if returned_fraction_with(mid, o) < fraction { lo = mid } else { hi = mid }
    }
    (lo * hi).sqrt()
}

/// The single-pass transmittance that returns `fraction` (`Halation.transmittance(returning:index:)`).
pub fn transmittance(fraction: f32, n: f32) -> f32 {
    transmittance_with(fraction, &Optics::new(n))
}

/// One record's ring profile, as radii and weights per bounce (`Halation.Profile`).
pub struct Profile {
    radii: Vec<f32>,
    weights: Vec<f32>,
    blocks: Vec<usize>,
    halo_mm: f32,
}

impl Profile {
    pub fn new(fraction: f32, base: &Base, index: f32) -> Profile {
        let o = Optics::new(index);
        let t = transmittance_with(fraction, &o);
        let (mut radii, mut weights, mut blocks) = (vec![], vec![], vec![0]);
        let per: Vec<f32> = o.cos.iter().map(|&c| survival(t, c)).collect();
        let mut surv = per.clone();
        let mut total = 0.0;
        for m in 1..=BOUNCES {
            let reach = 2.0 * m as f32 * base.thickness_mm;
            let mut bounce = 0.0;
            for i in 0..ANGLES {
                let k = (2 * m - 1) as i32;
                let rear = 0.5 * (o.rs[i].powi(k) + o.rp[i].powi(k));
                let w = rear * surv[i] * o.lambertian[i];
                bounce += w;
                radii.push(reach * o.sin[i] / o.cos[i]);
                weights.push(w);
                surv[i] *= per[i];
            }
            blocks.push(radii.len());
            total += bounce;
            if bounce < total * 1e-3 {
                break;
            }
        }
        if total > 0.0 {
            weights.iter_mut().for_each(|w| *w /= total);
        }
        Profile { radii, weights, blocks, halo_mm: base.halo_radius_mm() }
    }

    /// The share of the halo's light beyond a straight edge at `distance` mm.
    pub fn edge_spread(&self, distance: f32) -> f32 {
        let mut beyond = 0.0;
        for b in 0..self.blocks.len() - 1 {
            let (start, end) = (self.blocks[b], self.blocks[b + 1]);
            let (mut lo, mut hi) = (start, end);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if self.radii[mid] > distance { hi = mid } else { lo = mid + 1 }
            }
            for s in lo..end {
                let w = self.weights[s];
                if w > 0.0 {
                    beyond += w * (distance / self.radii[s]).min(1.0).acos();
                }
            }
        }
        beyond / std::f32::consts::PI
    }

    fn anchor_sigma_mm(&self) -> f32 {
        if !self.weights.iter().any(|&w| w > 0.0) {
            return 0.0;
        }
        let (mut lo, mut hi) = (0.1 * self.halo_mm, 30.0 * self.halo_mm);
        for _ in 0..14 {
            let mid = (lo * hi).sqrt();
            if self.edge_spread(mid) > 0.25 { lo = mid } else { hi = mid }
        }
        (lo * hi).sqrt() / 0.674_489_7
    }
}

fn gaussian_edge_spread(distance: f32, sigma: f32) -> f32 {
    (0.5 * erfc(distance as f64 / (sigma as f64 * std::f64::consts::SQRT_2))) as f32
}

/// erfc to about 1e-7 (Numerical Recipes' Chebyshev fit).
pub fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let r = t
        * (-z * z - 1.265_512_23
            + t * (1.000_023_68
                + t * (0.374_091_96
                    + t * (0.096_784_18
                        + t * (-0.186_288_06
                            + t * (0.278_868_07 + t * (-1.135_203_98 + t * (1.488_515_87 + t * (-0.822_152_23 + t * 0.170_872_77)))))))))
            .exp();
    if x >= 0.0 { r } else { 2.0 - r }
}

/// The share a record's returned light is mixed in at.
pub fn mix(fraction: f32) -> f32 {
    let s = fraction.max(0.0);
    s / (1.0 + s)
}

fn mix_matrix(mix: [f32; 3], ret: Option<[[f32; 3]; 3]>) -> [[f32; 3]; 3] {
    std::array::from_fn(|r| {
        let row = ret.map(|m| m[r].map(|v| v.max(0.0)));
        match row {
            Some(row) if row.iter().sum::<f32>() > 0.0 => {
                let sum: f32 = row.iter().sum();
                row.map(|v| mix[r] * v / sum)
            }
            _ => std::array::from_fn(|c| if c == r { mix[r] } else { 0.0 }),
        }
    })
}

fn solve_sym(mut a: Vec<f32>, mut b: Vec<f32>, n: usize) -> Option<Vec<f32>> {
    for p in 0..n {
        let mut row = p;
        for c in p + 1..n {
            if a[c * n + p].abs() > a[row * n + p].abs() {
                row = c;
            }
        }
        if a[row * n + p].abs() <= 1e-20 {
            return None;
        }
        if row != p {
            for c in 0..n {
                a.swap(row * n + c, p * n + c);
            }
            b.swap(row, p);
        }
        for r in p + 1..n {
            let f = a[r * n + p] / a[p * n + p];
            for c in p..n {
                a[r * n + c] -= f * a[p * n + c];
            }
            b[r] -= f * b[p];
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let mut s = b[r];
        for c in r + 1..n {
            s -= a[r * n + c] * x[c];
        }
        x[r] = s / a[r * n + r];
    }
    Some(x)
}

fn on_face(basis: &[Vec<f32>], target: &[f32], active: &[usize]) -> Option<[f32; 3]> {
    let mut w = [0.0f32; 3];
    let last = active[active.len() - 1];
    let free = &active[..active.len() - 1];
    if free.is_empty() {
        w[last] = 1.0;
        return Some(w);
    }
    let n = free.len();
    let mut normal = vec![0.0f32; n * n];
    let mut rhs = vec![0.0f32; n];
    for (r, &j) in free.iter().enumerate() {
        for (c, &k) in free.iter().enumerate() {
            normal[r * n + c] = (0..target.len()).map(|i| (basis[j][i] - basis[last][i]) * (basis[k][i] - basis[last][i])).sum();
        }
        rhs[r] = (0..target.len()).map(|i| (basis[j][i] - basis[last][i]) * (target[i] - basis[last][i])).sum();
    }
    let sol = solve_sym(normal, rhs, n)?;
    let mut used = 0.0;
    for (r, &j) in free.iter().enumerate() {
        if sol[r] < -1e-6 {
            return None;
        }
        w[j] = sol[r].max(0.0);
        used += w[j];
    }
    if used > 1.0 + 1e-6 {
        return None;
    }
    w[last] = 1.0 - used;
    Some(w)
}

/// Non-negative weights summing to 1 that best fit `target` with `basis` (`Halation.simplexFit`).
fn simplex_fit(basis: &[Vec<f32>], target: &[f32]) -> [f32; 3] {
    let (mut best, mut best_r) = ([0.0f32; 3], f32::INFINITY);
    for mask in 1..8usize {
        let active: Vec<usize> = (0..3).filter(|i| mask & (1 << i) != 0).collect();
        let Some(c) = on_face(basis, target, &active) else { continue };
        let r: f32 = target
            .iter()
            .enumerate()
            .map(|(i, want)| {
                let v: f32 = (0..3).map(|k| c[k] * basis[k][i]).sum();
                (v - want) * (v - want)
            })
            .sum();
        if r < best_r {
            (best, best_r) = (c, r);
        }
    }
    best
}

/// The legacy halation kernel of `returned` fractions on `base` (`Halation.kernel(returned:base:hazeMM:returnMatrix:)`).
pub fn kernel(returned: [f32; 3], base: &Base, haze_mm: f32, ret: Option<[[f32; 3]; 3]>) -> Kernel {
    let profiles: Vec<Profile> = (0..3).map(|l| Profile::new(returned[l], base, base.index_of(l).max(1.001))).collect();
    let anchor = profiles.iter().map(|p| p.anchor_sigma_mm()).fold(0.0f32, f32::max).max(1e-6);
    let sigmas = [anchor / SCALE_RATIO, anchor, anchor * SCALE_RATIO];
    let (lo, hi) = (0.02 * sigmas[0] as f64, 8.0 * sigmas[2] as f64);
    let step = (hi.ln() - lo.ln()) / 39.0;
    let distances: Vec<f32> = std::iter::once(0.0).chain((0..40).map(|k| (lo.ln() + k as f64 * step).exp() as f32)).collect();
    let basis: Vec<Vec<f32>> = sigmas.iter().map(|&s| distances.iter().map(|&d| gaussian_edge_spread(d, s)).collect()).collect();
    let weights: [[f32; 3]; 3] = std::array::from_fn(|l| {
        let target: Vec<f32> = distances.iter().map(|&d| profiles[l].edge_spread(d)).collect();
        simplex_fit(&basis, &target)
    });
    let mix = returned.map(mix);
    let sigma_mm = if haze_mm > 0.0 { sigmas.map(|s| (s * s + haze_mm * haze_mm).sqrt()) } else { sigmas };
    Kernel { sigma_mm, weights, mix, matrix: mix_matrix(mix, ret) }
}
