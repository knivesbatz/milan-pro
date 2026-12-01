//! R59: the image side of the motion tracker: grey pictures, Gaussian pyramids with their gradients, Shi-Tomasi
//! corners and pyramidal Lucas-Kanade. Written from the papers (Lucas and Kanade 1981; Shi and Tomasi, "Good Features
//! to Track", 1994; Bouguet's pyramidal formulation, 2000): each level refines the displacement the coarser one
//! found, every window sample shares one bilinear weight set, and the template side is sampled once per level.
//! Coordinates: pixel (x, y) of a picture sits at (x, y); pixel j of a pyramid level sits on pixel 2j of the level below.
use crate::Rgba8Image;

/// A single-channel picture, 0..255, row by row.
#[derive(Clone, Debug, Default)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Gray {
    pub fn new(w: usize, h: usize) -> Self {
        Gray { w, h, px: vec![0.0; w * h] }
    }

    #[inline]
    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.px[y * self.w + x]
    }

    /// The `w` x `h` part at (`x0`, `y0`) (inside the picture).
    pub fn crop(&self, x0: usize, y0: usize, w: usize, h: usize) -> Gray {
        let mut px = Vec::with_capacity(w * h);
        for y in y0..y0 + h {
            px.extend_from_slice(&self.px[y * self.w + x0..y * self.w + x0 + w]);
        }
        Gray { w, h, px }
    }

    /// Bilinear at (`x`, `y`), held at the edges.
    pub fn sample(&self, x: f64, y: f64) -> f32 {
        let (x, y) = (x.clamp(0.0, (self.w - 1) as f64), y.clamp(0.0, (self.h - 1) as f64));
        let (x0, y0) = ((x.floor() as usize).min(self.w.saturating_sub(2)), (y.floor() as usize).min(self.h.saturating_sub(2)));
        let (fx, fy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let top = self.at(x0, y0) * (1.0 - fx) + self.at(x1, y0) * fx;
        let bottom = self.at(x0, y1) * (1.0 - fx) + self.at(x1, y1) * fx;
        top * (1.0 - fy) + bottom * fy
    }

    /// Half the size: a 1-4-6-4-1 binomial blur each way, then every other pixel.
    pub fn half(&self) -> Gray {
        const K: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
        let (w, h) = (self.w, self.h);
        let (w2, h2) = (w.div_ceil(2), h.div_ceil(2));
        let clamp = |v: isize, n: usize| v.clamp(0, n as isize - 1) as usize;
        let mut rows = vec![0.0f32; w2 * h];
        for y in 0..h {
            let row = &self.px[y * w..(y + 1) * w];
            for j in 0..w2 {
                let x = 2 * j as isize;
                rows[y * w2 + j] = (0..5).map(|k| K[k] * row[clamp(x + k as isize - 2, w)]).sum();
            }
        }
        let mut out = Gray::new(w2, h2);
        for j in 0..h2 {
            let y = 2 * j as isize;
            let src: [usize; 5] = std::array::from_fn(|k| clamp(y + k as isize - 2, h) * w2);
            for i in 0..w2 {
                out.px[j * w2 + i] = (0..5).map(|k| K[k] * rows[src[k] + i]).sum();
            }
        }
        out
    }

    /// The Scharr gradients (x, y), in grey levels a pixel, held at the edges.
    pub fn gradients(&self) -> (Gray, Gray) {
        let (w, h) = (self.w, self.h);
        let (mut gx, mut gy) = (Gray::new(w, h), Gray::new(w, h));
        for y in 0..h {
            let (u, d) = (y.saturating_sub(1), (y + 1).min(h - 1));
            for x in 0..w {
                let (l, r) = (x.saturating_sub(1), (x + 1).min(w - 1));
                let p = |xx: usize, yy: usize| self.px[yy * w + xx];
                gx.px[y * w + x] = (3.0 * (p(r, u) - p(l, u)) + 10.0 * (p(r, y) - p(l, y)) + 3.0 * (p(r, d) - p(l, d))) / 32.0;
                gy.px[y * w + x] = (3.0 * (p(l, d) - p(l, u)) + 10.0 * (p(x, d) - p(x, u)) + 3.0 * (p(r, d) - p(r, u))) / 32.0;
            }
        }
        (gx, gy)
    }
}

/// Luma (Rec. 601 weights, 0..255) of `img`'s `w` x `h` part at (`x0`, `y0`).
pub fn luma(img: &Rgba8Image, x0: usize, y0: usize, w: usize, h: usize) -> Gray {
    let iw = img.size[0];
    let mut px = Vec::with_capacity(w * h);
    for y in y0..y0 + h {
        px.extend(img.pixels[y * iw + x0..y * iw + x0 + w].iter().map(|p| 0.299 * p.r() as f32 + 0.587 * p.g() as f32 + 0.114 * p.b() as f32));
    }
    Gray { w, h, px }
}

/// The luma plane of `img`'s `w` x `h` part at (`x0`, `y0`), 0..255 (a limited-range plane stretched).
pub fn luma_plane(img: &crate::yuv::YuvImage, x0: usize, y0: usize, w: usize, h: usize) -> Gray {
    let iw = img.size[0];
    let (gain, lift) = if img.yuv.full { (1.0, 0.0) } else { (255.0 / 219.0, -16.0 * 255.0 / 219.0) };
    let mut px = Vec::with_capacity(w * h);
    for y in y0..y0 + h {
        px.extend(img.data[y * iw + x0..y * iw + x0 + w].iter().map(|&v| v as f32 * gain + lift));
    }
    Gray { w, h, px }
}

/// One pyramid level: the picture and its gradients.
pub struct Level {
    pub img: Gray,
    pub gx: Gray,
    pub gy: Gray,
}

impl Level {
    fn new(img: Gray) -> Level {
        let (gx, gy) = img.gradients();
        Level { img, gx, gy }
    }
}

/// A Gaussian pyramid of a part of a frame whose pixel (0, 0) is the frame's (`x0`, `y0`).
pub struct Pyramid {
    pub x0: f64,
    pub y0: f64,
    pub levels: Vec<Level>,
}

impl Pyramid {
    /// Up to `max` levels, each half the one below, while the top stays 24 pixels or more.
    pub fn new(base: Gray, x0: usize, y0: usize, max: usize) -> Pyramid {
        let mut levels = vec![Level::new(base)];
        while levels.len() < max {
            let top = &levels[levels.len() - 1].img;
            if top.w.min(top.h) < 48 {
                break;
            }
            let next = top.half();
            levels.push(Level::new(next));
        }
        Pyramid { x0: x0 as f64, y0: y0 as f64, levels }
    }
}

/// Lucas-Kanade settings: the window's half size, the iterations a level and when they stop, the flattest window
/// that can be placed, and how unlike (mean absolute grey levels) the found window may be.
#[derive(Clone, Copy, Debug)]
pub struct Lk {
    pub half: usize,
    pub iters: usize,
    pub eps: f64,
    pub min_eig: f64,
    pub max_residual: f32,
}

impl Default for Lk {
    fn default() -> Self {
        Lk { half: 7, iters: 30, eps: 0.01, min_eig: 1.0, max_residual: 24.0 }
    }
}

/// The window of `img` around (`x`, `y`) (side `2 r + 1`), bilinear, into `out`; positions held inside the picture.
fn window(img: &Gray, x: f64, y: f64, r: usize, out: &mut [f32]) {
    let side = 2 * r + 1;
    let (fx, fy) = (x.floor(), y.floor());
    let (ax, ay) = ((x - fx) as f32, (y - fy) as f32);
    let (w00, w10, w01, w11) = ((1.0 - ax) * (1.0 - ay), ax * (1.0 - ay), (1.0 - ax) * ay, ax * ay);
    let (mw, mh) = (img.w.saturating_sub(2) as isize, img.h.saturating_sub(2) as isize);
    let xs: Vec<usize> = (0..side).map(|i| (fx as isize + i as isize - r as isize).clamp(0, mw) as usize).collect();
    for j in 0..side {
        let yy = (fy as isize + j as isize - r as isize).clamp(0, mh) as usize;
        let (r0, r1) = (&img.px[yy * img.w..(yy + 1) * img.w], &img.px[(yy + 1) * img.w..(yy + 2) * img.w]);
        for (i, &xx) in xs.iter().enumerate() {
            out[j * side + i] = w00 * r0[xx] + w10 * r0[xx + 1] + w01 * r1[xx] + w11 * r1[xx + 1];
        }
    }
}

/// Whether a window of half size `r` around (`x`, `y`) lies inside `img` with its bilinear neighbours.
fn inside(img: &Gray, x: f64, y: f64, r: usize) -> bool {
    let r = r as f64;
    x - r >= 0.0 && y - r >= 0.0 && x + r < (img.w - 1) as f64 && y + r < (img.h - 1) as f64
}

/// Where point `p` (frame pixels) of `a`'s picture is in `b`'s, starting from the displacement `guess`; None when
/// it is lost: off the picture, too flat to place, or not alike there.
pub fn track_point(a: &Pyramid, b: &Pyramid, p: [f64; 2], guess: [f64; 2], o: &Lk) -> Option<[f64; 2]> {
    let n = a.levels.len().min(b.levels.len());
    let r = o.half;
    let cnt = (2 * r + 1) * (2 * r + 1);
    let (mut tpl, mut tx, mut ty, mut cur) = (vec![0f32; cnt], vec![0f32; cnt], vec![0f32; cnt], vec![0f32; cnt]);
    let top = (1u32 << (n - 1)) as f64;
    let mut d = [guess[0] / top, guess[1] / top];
    for l in (0..n).rev() {
        let s = (1u32 << l) as f64;
        let (la, lb) = (&a.levels[l], &b.levels[l]);
        let u = [(p[0] - a.x0) / s, (p[1] - a.y0) / s];
        let off = [(a.x0 - b.x0) / s, (a.y0 - b.y0) / s];
        let mut v = [0.0f64; 2];
        let ok = (l > 0 || inside(&la.img, u[0], u[1], r)) && {
            window(&la.img, u[0], u[1], r, &mut tpl);
            window(&la.gx, u[0], u[1], r, &mut tx);
            window(&la.gy, u[0], u[1], r, &mut ty);
            let (mut gxx, mut gxy, mut gyy) = (0f64, 0f64, 0f64);
            for i in 0..cnt {
                let (x, y) = (tx[i] as f64, ty[i] as f64);
                gxx += x * x;
                gxy += x * y;
                gyy += y * y;
            }
            let det = gxx * gyy - gxy * gxy;
            let min_eig = ((gxx + gyy) - ((gxx - gyy).powi(2) + 4.0 * gxy * gxy).sqrt()) / 2.0 / cnt as f64;
            min_eig >= o.min_eig && det > 0.0 && {
                for _ in 0..o.iters {
                    let q = [u[0] + off[0] + d[0] + v[0], u[1] + off[1] + d[1] + v[1]];
                    if l == 0 && !inside(&lb.img, q[0], q[1], r) {
                        return None;
                    }
                    window(&lb.img, q[0], q[1], r, &mut cur);
                    let (mut bx, mut by) = (0f64, 0f64);
                    for i in 0..cnt {
                        let e = (tpl[i] - cur[i]) as f64;
                        bx += e * tx[i] as f64;
                        by += e * ty[i] as f64;
                    }
                    let eta = [(gyy * bx - gxy * by) / det, (gxx * by - gxy * bx) / det];
                    v = [v[0] + eta[0], v[1] + eta[1]];
                    if !(v[0].is_finite() && v[1].is_finite()) {
                        return None;
                    }
                    if eta[0] * eta[0] + eta[1] * eta[1] < o.eps * o.eps {
                        break;
                    }
                }
                true
            }
        };
        if !ok && l == 0 {
            return None;
        }
        d = if l > 0 { [2.0 * (d[0] + v[0]), 2.0 * (d[1] + v[1])] } else { [d[0] + v[0], d[1] + v[1]] };
    }
    // The found window must look like the template.
    let (la, lb) = (&a.levels[0], &b.levels[0]);
    let q = [p[0] + d[0] - b.x0, p[1] + d[1] - b.y0];
    if !inside(&lb.img, q[0], q[1], r) {
        return None;
    }
    window(&la.img, p[0] - a.x0, p[1] - a.y0, r, &mut tpl);
    window(&lb.img, q[0], q[1], r, &mut cur);
    let err = tpl.iter().zip(&cur).map(|(a, b)| (a - b).abs()).sum::<f32>() / cnt as f32;
    (err <= o.max_residual).then_some([p[0] + d[0], p[1] + d[1]])
}

/// Shi-Tomasi corners of level `l` (a pyramid's base, pixels relative to it) inside the box `area` (x0, y0, x1, y1)
/// where `keep` says yes: the smaller eigenvalue of the gradients' structure tensor over a 7 x 7 window, local
/// maxima at least 2 % of the strongest, strongest first, `gap` pixels from each other and from `taken`, at most `n`.
pub fn corners(l: &Level, area: [usize; 4], keep: &dyn Fn(f64, f64) -> bool, taken: &[[f64; 2]], n: usize, gap: f64) -> Vec<[f64; 2]> {
    const R: usize = 3;
    // Room for the tracking window (and the box filter) around each corner.
    let edge = 9;
    let (w, h) = (l.img.w, l.img.h);
    if w <= 2 * edge || h <= 2 * edge {
        return Vec::new();
    }
    let (x0, y0) = (area[0].max(edge), area[1].max(edge));
    let (x1, y1) = (area[2].min(w - edge), area[3].min(h - edge));
    if x1 <= x0 + 2 || y1 <= y0 + 2 {
        return Vec::new();
    }
    // Summed-area tables of the tensor's three products over the box and its window margin.
    let (bx0, by0) = (x0 - R, y0 - R);
    let (bw, bh) = (x1 + R - bx0, y1 + R - by0);
    let mut sat = vec![[0f64; 3]; (bw + 1) * (bh + 1)];
    for y in 0..bh {
        let mut row = [0f64; 3];
        for x in 0..bw {
            let i = (by0 + y) * w + bx0 + x;
            let (gx, gy) = (l.gx.px[i] as f64, l.gy.px[i] as f64);
            row = [row[0] + gx * gx, row[1] + gx * gy, row[2] + gy * gy];
            let above = sat[y * (bw + 1) + x + 1];
            sat[(y + 1) * (bw + 1) + x + 1] = [above[0] + row[0], above[1] + row[1], above[2] + row[2]];
        }
    }
    let sum = |x: usize, y: usize| -> [f64; 3] {
        // Window centred on box pixel (x + R, y + R).
        let (a, b, c, d) =
            (y * (bw + 1) + x, y * (bw + 1) + x + 2 * R + 1, (y + 2 * R + 1) * (bw + 1) + x, (y + 2 * R + 1) * (bw + 1) + x + 2 * R + 1);
        std::array::from_fn(|k| sat[d][k] - sat[b][k] - sat[c][k] + sat[a][k])
    };
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut eig = vec![0f64; cw * ch];
    for y in 0..ch {
        for x in 0..cw {
            let [a, b, c] = sum(x0 + x - bx0 - R, y0 + y - by0 - R);
            eig[y * cw + x] = ((a + c) - ((a - c).powi(2) + 4.0 * b * b).sqrt()) / 2.0;
        }
    }
    // Flat windows (noise at a few grey levels) are no corners whatever the picture's contrast.
    let floor = 49.0 * 4.0;
    let best = eig.iter().cloned().fold(0.0, f64::max);
    let min = (0.02 * best).max(floor);
    let mut cand: Vec<(f64, usize, usize)> = Vec::new();
    for y in 1..ch.saturating_sub(1) {
        for x in 1..cw.saturating_sub(1) {
            let e = eig[y * cw + x];
            if e < min || !keep((x0 + x) as f64, (y0 + y) as f64) {
                continue;
            }
            let peak = (0..3).all(|j| (0..3).all(|i| eig[(y + j - 1) * cw + x + i - 1] <= e));
            if peak {
                cand.push((e, x0 + x, y0 + y));
            }
        }
    }
    cand.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Greedy spacing on a grid of `gap`-sized cells.
    let cell = gap.max(1.0);
    let (gw, gh) = ((w as f64 / cell) as usize + 1, (h as f64 / cell) as usize + 1);
    let mut grid: Vec<Vec<[f64; 2]>> = vec![Vec::new(); gw * gh];
    let cell_of = |p: [f64; 2]| ((p[0].max(0.0) / cell) as usize).min(gw - 1) + ((p[1].max(0.0) / cell) as usize).min(gh - 1) * gw;
    for &p in taken {
        grid[cell_of(p)].push(p);
    }
    let mut out = Vec::new();
    for (_, x, y) in cand {
        if out.len() >= n {
            break;
        }
        let p = [x as f64, y as f64];
        let (cx, cy) = ((p[0] / cell) as isize, (p[1] / cell) as isize);
        let near = (-1..=1).any(|j| {
            (-1..=1).any(|i| {
                let (gx, gy) = (cx + i, cy + j);
                gx >= 0
                    && gy >= 0
                    && (gx as usize) < gw
                    && (gy as usize) < gh
                    && grid[gy as usize * gw + gx as usize].iter().any(|q| (q[0] - p[0]).hypot(q[1] - p[1]) < gap)
            })
        });
        if !near {
            grid[cell_of(p)].push(p);
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A smooth random picture: values on a grid `cell` pixels apart, bilinear in between.
    fn texture(w: usize, h: usize, cell: f64, seed: u64) -> impl Fn(f64, f64) -> f32 {
        let (gw, gh) = ((w as f64 / cell) as usize + 3, (h as f64 / cell) as usize + 3);
        let mut s = seed;
        let vals: Vec<f32> = (0..gw * gh)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                40.0 + (s % 1000) as f32 * 0.18
            })
            .collect();
        move |x: f64, y: f64| {
            let (u, v) = ((x / cell).clamp(0.0, (gw - 2) as f64), (y / cell).clamp(0.0, (gh - 2) as f64));
            let (i, j) = ((u as usize).min(gw - 2), (v as usize).min(gh - 2));
            let (a, b) = ((u - i as f64) as f32, (v - j as f64) as f32);
            let g = |i: usize, j: usize| vals[j * gw + i];
            (g(i, j) * (1.0 - a) + g(i + 1, j) * a) * (1.0 - b) + (g(i, j + 1) * (1.0 - a) + g(i + 1, j + 1) * a) * b
        }
    }

    fn picture(w: usize, h: usize, f: &dyn Fn(f64, f64) -> f32) -> Gray {
        Gray { w, h, px: (0..w * h).map(|i| f((i % w) as f64, (i / w) as f64)).collect() }
    }

    #[test]
    fn halves_and_gradients() {
        let ramp = picture(9, 6, &|x, y| (2.0 * x + 3.0 * y) as f32);
        let half = ramp.half();
        assert_eq!((half.w, half.h), (5, 3));
        // Pixel j sits on pixel 2j: a ramp keeps its values away from the edges.
        assert!((half.at(2, 1) - ramp.at(4, 2)).abs() < 1e-4, "{} {}", half.at(2, 1), ramp.at(4, 2));
        let (gx, gy) = ramp.gradients();
        assert!((gx.at(4, 3) - 2.0).abs() < 1e-5 && (gy.at(4, 3) - 3.0).abs() < 1e-5);
        assert!((ramp.sample(4.25, 2.5) - (8.5 + 7.5)).abs() < 1e-4);
    }

    /// A shift of 3.3, -2.6 pixels is found to a hundredth of a pixel, from no guess, through the pyramid.
    #[test]
    fn lucas_kanade_finds_a_subpixel_shift() {
        let f = texture(260, 200, 4.0, 7);
        let (dx, dy) = (3.3, -2.6);
        let a = Pyramid::new(picture(200, 150, &|x, y| f(x + 20.0, y + 20.0)), 0, 0, 3);
        let b = Pyramid::new(picture(200, 150, &|x, y| f(x + 20.0 - dx, y + 20.0 - dy)), 0, 0, 3);
        let corners = corners(&a.levels[0], [30, 30, 170, 120], &|_, _| true, &[], 40, 8.0);
        assert!(corners.len() >= 20, "{}", corners.len());
        let mut errs = Vec::new();
        for p in corners {
            let q = track_point(&a, &b, p, [0.0, 0.0], &Lk::default()).expect("tracked");
            errs.push((q[0] - p[0] - dx).hypot(q[1] - p[1] - dy));
        }
        let rms = (errs.iter().map(|e| e * e).sum::<f64>() / errs.len() as f64).sqrt();
        assert!(rms < 0.05, "{rms}");
        // Pyramids of different parts of the frame (offsets) agree.
        let c = Pyramid::new(picture(180, 140, &|x, y| f(x + 30.0 - dx, y + 25.0 - dy)), 10, 5, 3);
        let q = track_point(&a, &c, [100.0, 80.0], [0.0, 0.0], &Lk::default()).unwrap();
        assert!((q[0] - 100.0 - dx).abs() < 0.05 && (q[1] - 80.0 - dy).abs() < 0.05, "{q:?}");
    }

    /// A flat picture has no corners, and a point on it cannot be placed.
    #[test]
    fn flat_pictures_have_nothing_to_track() {
        let flat = Pyramid::new(Gray { w: 100, h: 100, px: vec![128.0; 10_000] }, 0, 0, 3);
        assert!(corners(&flat.levels[0], [0, 0, 100, 100], &|_, _| true, &[], 10, 5.0).is_empty());
        assert!(track_point(&flat, &flat, [50.0, 50.0], [0.0, 0.0], &Lk::default()).is_none());
    }
}
