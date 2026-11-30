// Film Emulation on the GPU: the passes of `film::develop::run` (and `film::render`'s display step) as compute passes
// over f32 planes, driven by `gpu/film.rs`. The CPU code is the reference; `gpu::film::tests` hold the two together.
//
// Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
// Apache-2.0; changes: the stage expressions of `FotufilmHalide/Stages/{Exposure,Curves,Couplers,Development,Halation,
// Grain,Random,Print}.h` as Milan's Rust port (`film/develop.rs`, `film/lut.rs`, `film/recon.rs`) states them,
// rewritten in WGSL, each step in the Rust code's order of operations. The constants (`FILM_*`) are written in front
// of this file from the Rust ones (`gpu/film.rs`).
//
// Planes: record c of pixel (x, y) at c * n + y * w + x. Tables (`t`): the 8-bit decode, the 33^3 tables (node
// (x, y, z) at ((z * d + y) * d + x) * 3), the 8192-entry curves and the 128-entry warp tables of `film::develop`.

struct P {
    // The grid this pass runs over: w, h, n = w * h, mode.
    dims: vec4<u32>,
    // The source grid of a resampling pass: w, h, n, stride.
    src: vec4<u32>,
    // Per record: the Gaussian's radius (0: copied), and its taps' offset in `f`.
    r: vec4<u32>,
    toff: vec4<u32>,
    // Per record: the interior normalisation (`cs_gauss_h`) or the weight a pass adds with.
    wt: vec4<f32>,
    // Per record: 1 = this pass works on it.
    on: vec4<u32>,
}

struct K {
    // w, h, n, flags (`F_*`).
    size: vec4<u32>,
    // seed, then the dimensions of the exposure, film and paper tables.
    misc: vec4<u32>,
    // Offsets in `t`: exposure table, film table, paper table, the 8-bit decode.
    lut: vec4<u32>,
    // Offsets in `t`: the develop's curves (3 x 8192), the paper's curves (3 x 8192), the warp (3 x 128); in `f`: the
    // grain draws' quantiles.
    tab: vec4<u32>,
    // In `f`: the grain modulation tables (3 x 513).
    tab2: vec4<u32>,
    // gain, highlights, shadows, saturation.
    cre: vec4<f32>,
    // vibrance, the highlight knee, the couplers' scale, the adjacency strength.
    cre2: vec4<f32>,
    dmin: vec4<f32>,
    range: vec4<f32>,
    // 1 / range, as the CPU rounds it.
    rinv: vec4<f32>,
    ck0: vec4<f32>,
    ck1: vec4<f32>,
    ck2: vec4<f32>,
    kap: vec4<f32>,
    gam: vec4<f32>,
    // Grain amplitude per record; the own and shared shares of the draws.
    amp: vec4<f32>,
    gmix: vec4<f32>,
    // The grain modulation tables' ranges.
    grange: vec4<f32>,
    // The paper stage: midpoints, the print shift, the paper curves' D-min and ranges.
    mid: vec4<f32>,
    shift: vec4<f32>,
    pdmin: vec4<f32>,
    pran: vec4<f32>,
    // The halation return matrix's rows.
    mx0: vec4<f32>,
    mx1: vec4<f32>,
    mx2: vec4<f32>,
}

const F_COUPLERS: u32 = 1u;
const F_ADJACENCY: u32 = 2u;
const F_GRAIN: u32 = 4u;
const F_FIELDS: u32 = 8u;
const F_GRAIN_MONO: u32 = 16u;
const F_REVERSAL: u32 = 32u;
const F_CUBIC: u32 = 64u;
const F_ENLARGER: u32 = 128u;
const F_PAPER: u32 = 256u;
const F_MONO: u32 = 512u;
const F_CODE: u32 = 1024u;
const F_KNEE: u32 = 2048u;
const F_TONE: u32 = 4096u;
const F_SAT: u32 = 8192u;
// Bits 14..16: the records halation scatters from (`cs_halation`).
const F_SCATTER: u32 = 16384u;

@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> sa: array<f32>;
@group(0) @binding(2) var<storage, read> sb: array<f32>;
@group(0) @binding(3) var<storage, read> sc: array<f32>;
@group(0) @binding(4) var<storage, read_write> o: array<f32>;
@group(0) @binding(5) var<storage, read_write> o2: array<f32>;
@group(0) @binding(6) var<storage, read> t: array<f32>;
@group(0) @binding(7) var<storage, read> f: array<f32>;
@group(0) @binding(8) var<uniform> k: K;
@group(0) @binding(9) var tin: texture_2d<u32>;
@group(0) @binding(10) var tout: texture_storage_2d<rgba8uint, write>;

fn flag(b: u32) -> bool {
    return (k.size.w & b) != 0u;
}

// Not a NaN or an infinity (a bit test, which no compiler folds away).
fn finite(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7f800000u) != 0x7f800000u;
}

fn mul3(m: mat3x3<f32>, v: vec3<f32>) -> vec3<f32> {
    // `spectral::mul`: row i of the Rust matrix is column i here.
    return vec3<f32>(
        m[0].x * v.x + m[0].y * v.y + m[0].z * v.z,
        m[1].x * v.x + m[1].y * v.y + m[1].z * v.z,
        m[2].x * v.x + m[2].y * v.y + m[2].z * v.z,
    );
}

fn log10(x: f32) -> f32 {
    return log2(x) * FILM_LOG10_2;
}

// x^y for x >= 0 (0 at 0, as Rust's powf for y > 0).
fn pw(x: f32, y: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    return exp2(y * log2(x));
}

// ---- tables ----

fn node(base: u32, d: u32, x: u32, y: u32, z: u32) -> vec3<f32> {
    let i = base + ((z * d + y) * d + x) * 3u;
    return vec3<f32>(t[i], t[i + 1u], t[i + 2u]);
}

fn lerp4(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>, wa: f32, wb: f32, wc: f32) -> vec3<f32> {
    return a + wa * (b - a) + wb * (c - b) + wc * (d - c);
}

// `Lut3::sample`: tetrahedral interpolation.
fn lut3(base: u32, d: u32, q0: vec3<f32>) -> vec3<f32> {
    if !(finite(q0.x) && finite(q0.y) && finite(q0.z)) {
        return vec3<f32>(0.0);
    }
    let s = f32(d - 1u);
    let q = clamp(q0, vec3<f32>(0.0), vec3<f32>(1.0)) * s;
    let x0 = min(u32(q.x), d - 2u);
    let y0 = min(u32(q.y), d - 2u);
    let z0 = min(u32(q.z), d - 2u);
    let fx = q.x - f32(x0);
    let fy = q.y - f32(y0);
    let fz = q.z - f32(z0);
    let c000 = node(base, d, x0, y0, z0);
    let c111 = node(base, d, x0 + 1u, y0 + 1u, z0 + 1u);
    if fx >= fy {
        if fy >= fz {
            return lerp4(c000, node(base, d, x0 + 1u, y0, z0), node(base, d, x0 + 1u, y0 + 1u, z0), c111, fx, fy, fz);
        } else if fx >= fz {
            return lerp4(c000, node(base, d, x0 + 1u, y0, z0), node(base, d, x0 + 1u, y0, z0 + 1u), c111, fx, fz, fy);
        }
        return lerp4(c000, node(base, d, x0, y0, z0 + 1u), node(base, d, x0 + 1u, y0, z0 + 1u), c111, fz, fx, fy);
    } else if fx >= fz {
        return lerp4(c000, node(base, d, x0, y0 + 1u, z0), node(base, d, x0 + 1u, y0 + 1u, z0), c111, fy, fx, fz);
    } else if fy >= fz {
        return lerp4(c000, node(base, d, x0, y0 + 1u, z0), node(base, d, x0, y0 + 1u, z0 + 1u), c111, fy, fz, fx);
    }
    return lerp4(c000, node(base, d, x0, y0, z0 + 1u), node(base, d, x0, y0 + 1u, z0 + 1u), c111, fz, fy, fx);
}

// `develop::Table::at`: a curve over log exposure -8..8 in 8192 entries.
fn curve(base: u32, x: f32) -> f32 {
    let q = clamp((x - -8.0) * 511.9375, 0.0, 8191.0);
    let i = min(u32(q), 8190u);
    let fr = q - f32(i);
    let lo = t[base + i];
    return lo + fr * (t[base + i + 1u] - lo);
}

// `develop::warp_at`.
fn warp(ch: u32, u: f32) -> f32 {
    let q = clamp((u - -4.0) * 15.875, 0.0, 127.0);
    let i = min(u32(q), 126u);
    let fr = q - f32(i);
    let b = k.tab.z + ch * 128u;
    let lo = t[b + i];
    let hi = t[b + i + 1u];
    if !flag(F_CUBIC) {
        return lo + fr * (hi - lo);
    }
    let prev = t[b + select(i - 1u, 0u, i == 0u)];
    let next = t[b + min(i + 2u, 127u)];
    let delta = max(hi - lo, 0.0);
    let ls = clamp(0.5 * (hi - prev), 0.0, 3.0 * delta);
    let hs = clamp(0.5 * (next - lo), 0.0, 3.0 * delta);
    let f2 = fr * fr;
    let f3 = fr * fr * fr;
    return (2.0 * f3 - 3.0 * f2 + 1.0) * lo + (f3 - 2.0 * f2 + fr) * ls + (-2.0 * f3 + 3.0 * f2) * hi + (f3 - f2) * hs;
}

// `develop::Table1::at`: a grain modulation table.
fn gmod(ch: u32, net: f32) -> f32 {
    let q = clamp(net / max(k.grange[ch], 1e-6) * 512.0, 0.0, 512.0);
    let i = min(u32(q), 511u);
    let fr = q - f32(i);
    let b = k.tab2.x + ch * 513u;
    let lo = f[b + i];
    return lo + fr * (f[b + i + 1u] - lo);
}

// ---- random draws (`develop::pcg`, `pixel_hash`) ----

fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn draw(x: u32, y: u32, layer: u32) -> f32 {
    let h = pcg(x ^ pcg(y ^ pcg(k.misc.x ^ (layer * 0x9E3779B9u))));
    return f[k.tab.w + (h >> 22u)];
}

// `Grain::row` at one pixel.
fn draws(x: u32, y: u32) -> vec3<f32> {
    let sh = draw(x, y, 3u);
    if flag(F_GRAIN_MONO) {
        return vec3<f32>(sh);
    }
    return vec3<f32>(
        k.gmix.x * draw(x, y, 0u) + k.gmix.y * sh,
        k.gmix.x * draw(x, y, 1u) + k.gmix.y * sh,
        k.gmix.x * draw(x, y, 2u) + k.gmix.y * sh,
    );
}

// ---- 1. exposure ----

// `develop::creative`.
fn creative(rgb: vec3<f32>) -> vec3<f32> {
    var c = rgb;
    if flag(F_TONE) {
        let metered = (FILM_LUMA.x * c.x + FILM_LUMA.y * c.y + FILM_LUMA.z * c.z) * k.cre.x / 0.18;
        let stops = log2(max(metered, 1e-6));
        let hi = clamp(stops / 6.0, 0.0, 1.0);
        let lo = clamp(-stops / 6.0, 0.0, 1.0);
        let ev = 3.0 * (k.cre.y * hi * hi * (3.0 - 2.0 * hi) + k.cre.z * lo * lo * (3.0 - 2.0 * lo));
        c = c * exp2(ev);
    }
    if flag(F_SAT) {
        let luma = FILM_LUMA.x * c.x + FILM_LUMA.y * c.y + FILM_LUMA.z * c.z;
        let peak = max(max(c.x, c.y), c.z);
        let colour = (peak - min(min(c.x, c.y), c.z)) / max(peak, 1e-6);
        let chroma = k.cre.w * (1.0 + k.cre2.x * (1.0 - colour));
        c = luma + chroma * (c - luma);
    }
    return c;
}

// `creative`, `recon::domain` and the exposure table: the three layer exposures of scene light `rgb`.
fn expose(rgb: vec3<f32>) -> vec3<f32> {
    let s = creative(rgb);
    let y = FILM_LUMA.x * s.x + FILM_LUMA.y * s.y + FILM_LUMA.z * s.z;
    let d = mul3(FILM_TO_DOMAIN, s);
    var q = vec3<f32>(0.0);
    var scale = 0.0;
    if !(y <= 0.0) {
        let tt = vec3<f32>(select(1.0, y / (y - d.x), d.x < 0.0), select(1.0, y / (y - d.y), d.y < 0.0), select(1.0, y / (y - d.z), d.z < 0.0));
        let m = min(min(tt.x, tt.y), tt.z);
        let outside = d.x < 0.0 || d.y < 0.0 || d.z < 0.0;
        var w = d;
        if outside {
            w = y + m * (d - y);
        }
        w = max(w, vec3<f32>(0.0));
        let top = max(max(max(w.x, w.y), w.z), 1e-6);
        q = w / top;
        scale = top * k.cre.x / 0.18;
    }
    let v = lut3(k.lut.x, k.misc.y, q);
    return max(v * scale, vec3<f32>(0.0));
}

fn put3(i: u32, v: vec3<f32>) {
    let n = k.size.z;
    o[i] = v.x;
    o[n + i] = v.y;
    o[2u * n + i] = v.z;
}

// From linear Rec.2020 scene light (`sa`, three floats a pixel).
@compute @workgroup_size(16, 16)
fn cs_expose(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let i = id.y * k.size.x + id.x;
    put3(i, expose(vec3<f32>(sa[3u * i], sa[3u * i + 1u], sa[3u * i + 2u])));
}

fn decode(v: u32, a: u32) -> f32 {
    if a == 255u {
        return t[k.lut.w + v];
    }
    return pw(min(f32(v) / f32(a), 1.0), FILM_VIDEO_GAMMA);
}

// From an 8-bit picture (`film::apply`: premultiplied, video-coded Rec.709).
@compute @workgroup_size(16, 16)
fn cs_expose8(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let px = textureLoad(tin, vec2<i32>(id.xy), 0);
    var rgb = vec3<f32>(0.0);
    if px.a != 0u {
        rgb = mul3(FILM_SRGB_TO_2020, vec3<f32>(decode(px.r, px.a), decode(px.g, px.a), decode(px.b, px.a)));
    }
    put3(id.y * k.size.x + id.x, expose(rgb));
}

// ---- blurs (`develop::gauss_planes`, `blur_add_planes`) ----

fn weight_at(to: u32, r: u32, x: u32, len: u32) -> f32 {
    var s = f[to];
    for (var i = 1u; i <= r; i++) {
        s += f[to + i] * f32(u32(x + i < len) + u32(x >= i));
    }
    return s;
}

// How a pass that ends a blur stores `v` at `i` for record `ch` (`p.dims.w`): 0 = set, 1 = add `wt` times, 2 = take
// it away (the adjacency residual).
fn put_mode(i: u32, ch: u32, v: f32) {
    switch p.dims.w {
        case 1u: {
            o[i] = o[i] + p.wt[ch] * v;
        }
        case 2u: {
            o[i] = o[i] - v;
        }
        default: {
            o[i] = v;
        }
    }
}

@compute @workgroup_size(16, 16)
fn cs_gauss_h(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = p.dims.x;
    let x = id.x;
    if x >= w || id.y >= p.dims.y {
        return;
    }
    for (var ch = 0u; ch < 3u; ch++) {
        if p.on[ch] == 0u {
            continue;
        }
        let row = ch * p.dims.z + id.y * w;
        let r = p.r[ch];
        if r == 0u {
            o[row + x] = sa[row + x];
            continue;
        }
        let to = p.toff[ch];
        var acc = f[to] * sa[row + x];
        if x >= r && x + r < w {
            for (var i = 1u; i <= r; i++) {
                acc += f[to + i] * (sa[row + x + i] + sa[row + x - i]);
            }
            o[row + x] = acc * p.wt[ch];
        } else {
            for (var i = 1u; i <= r; i++) {
                if x + i < w {
                    acc += f[to + i] * sa[row + x + i];
                }
                if x >= i {
                    acc += f[to + i] * sa[row + x - i];
                }
            }
            o[row + x] = acc / max(weight_at(to, r, x, w), 1e-12);
        }
    }
}

@compute @workgroup_size(16, 16)
fn cs_gauss_v(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = p.dims.x;
    let h = p.dims.y;
    let y = id.y;
    if id.x >= w || y >= h {
        return;
    }
    for (var ch = 0u; ch < 3u; ch++) {
        if p.on[ch] == 0u {
            continue;
        }
        let base = ch * p.dims.z + id.x;
        let r = p.r[ch];
        if r == 0u {
            put_mode(base + y * w, ch, sa[base + y * w]);
            continue;
        }
        let to = p.toff[ch];
        var v = f[to] * sa[base + y * w];
        for (var i = 1u; i <= r; i++) {
            if y + i < h {
                v += f[to + i] * sa[base + (y + i) * w];
            }
            if y >= i {
                v += f[to + i] * sa[base + (y - i) * w];
            }
        }
        let inv = 1.0 / max(weight_at(to, r, y, h), 1e-12);
        put_mode(base + y * w, ch, v * inv);
    }
}

// The decimated grid: each cell the mean of its `stride` x `stride` block.
@compute @workgroup_size(16, 16)
fn cs_down(@builtin(global_invocation_id) id: vec3<u32>) {
    let dw = p.dims.x;
    if id.x >= dw || id.y >= p.dims.y {
        return;
    }
    let w = p.src.x;
    let h = p.src.y;
    let s = p.src.w;
    let y0 = id.y * s;
    let y1 = min((id.y + 1u) * s, h);
    let x0 = id.x * s;
    let x1 = min((id.x + 1u) * s, w);
    for (var ch = 0u; ch < 3u; ch++) {
        if p.on[ch] == 0u {
            continue;
        }
        var sum = 0.0;
        for (var y = y0; y < y1; y++) {
            var rs = 0.0;
            for (var x = x0; x < x1; x++) {
                rs += sa[ch * p.src.z + y * w + x];
            }
            sum += rs;
        }
        o[ch * p.dims.z + id.y * dw + id.x] = sum / f32(max((y1 - y0) * (x1 - x0), 1u));
    }
}

// Back up from the decimated grid (bilinear), stored as `put_mode` says.
@compute @workgroup_size(16, 16)
fn cs_up(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = p.dims.x;
    if id.x >= w || id.y >= p.dims.y {
        return;
    }
    let dw = p.src.x;
    let dh = p.src.y;
    let inv = 1.0 / f32(p.src.w);
    let gx = clamp((f32(id.x) + 0.5) * inv - 0.5, 0.0, f32(dw - 1u));
    let xa = min(u32(gx), dw - 2u);
    let xb = min(xa + 1u, dw - 1u);
    let fx = gx - f32(xa);
    let gy = clamp((f32(id.y) + 0.5) * inv - 0.5, 0.0, f32(dh - 1u));
    let ya = min(u32(gy), dh - 2u);
    let yb = min(ya + 1u, dh - 1u);
    let fy = gy - f32(ya);
    for (var ch = 0u; ch < 3u; ch++) {
        if p.on[ch] == 0u {
            continue;
        }
        let r0 = ch * p.src.z + ya * dw;
        let r1 = ch * p.src.z + yb * dw;
        let a = sa[r0 + xa] + fx * (sa[r0 + xb] - sa[r0 + xa]);
        let b = sa[r1 + xa] + fx * (sa[r1 + xb] - sa[r1 + xa]);
        put_mode(ch * p.dims.z + id.y * w + id.x, ch, a + fy * (b - a));
    }
}

// A blur that changes nothing: the source itself, stored as `put_mode` says.
@compute @workgroup_size(16, 16)
fn cs_add(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= p.dims.x || id.y >= p.dims.y {
        return;
    }
    for (var ch = 0u; ch < 3u; ch++) {
        if p.on[ch] != 0u {
            let i = ch * p.dims.z + id.y * p.dims.x + id.x;
            put_mode(i, ch, sa[i]);
        }
    }
}

// ---- 2. halation: the scattered light (`sa`) returned into the exposure (`o`) ----

@compute @workgroup_size(16, 16)
fn cs_halation(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let n = k.size.z;
    let i = id.y * k.size.x + id.x;
    let direct = vec3<f32>(o[i], o[n + i], o[2u * n + i]);
    var add = vec3<f32>(0.0);
    for (var c = 0u; c < 3u; c++) {
        if (k.size.w & (F_SCATTER << c)) != 0u {
            let ret = sa[c * n + i] - direct[c];
            add = vec3<f32>(add.x + k.mx0[c] * ret, add.y + k.mx1[c] * ret, add.z + k.mx2[c] * ret);
        }
    }
    put3(i, direct + add);
}

// ---- 3. the records' activation (`o`, for the adjacency effect) and the couplers' release (`o2`) ----

// `develop::release`.
fn release(a0: f32, kap: f32, gam: f32) -> f32 {
    let a = clamp(a0, 0.0, 1.0);
    if gam == 1.0 && kap == 1.0 {
        return a;
    }
    var r = a;
    var q = 1.0 - a;
    if gam != 1.0 {
        r = pw(a, gam);
        q = pw(1.0 - a, gam);
    }
    return r / max(r + kap * q, 1e-8);
}

@compute @workgroup_size(16, 16)
fn cs_activate(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let n = k.size.z;
    let i = id.y * k.size.x + id.x;
    for (var l = 0u; l < 3u; l++) {
        let lg = log10(max(sa[l * n + i], 1e-6));
        let a = (curve(k.tab.x + l * 8192u, lg) - k.dmin[l]) * k.rinv[l];
        if flag(F_ADJACENCY) {
            o[l * n + i] = a;
        }
        if flag(F_COUPLERS) {
            o2[l * n + i] = release(a, k.kap[l], k.gam[l]);
        }
    }
}

// ---- 4. grain draws, for a field that is blurred ----

@compute @workgroup_size(16, 16)
fn cs_noise(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    put3(id.y * k.size.x + id.x, draws(id.x, id.y));
}

// ---- 5. develop: inhibition, adjacency, the curves, grain. `o`: the exposure; `sa`: the release, `sb`: the
// adjacency residual, `sc`: the grain draws blurred along x (`p.r`, `p.toff`: their Gaussians along y, in `f`) ----

// The grain field of record `ch` at (x, y): `sc` blurred along y (`cs_gauss_v`'s sum).
fn field(ch: u32, x: u32, y: u32) -> f32 {
    let w = k.size.x;
    let h = k.size.y;
    let base = ch * k.size.z + x;
    let r = p.r[ch];
    if r == 0u {
        return sc[base + y * w];
    }
    let to = p.toff[ch];
    var v = f[to] * sc[base + y * w];
    for (var i = 1u; i <= r; i++) {
        if y + i < h {
            v += f[to + i] * sc[base + (y + i) * w];
        }
        if y >= i {
            v += f[to + i] * sc[base + (y - i) * w];
        }
    }
    return v * (1.0 / max(weight_at(to, r, y, h), 1e-12));
}

// The developed density of the pixel `id`.
fn develop_px(id: vec2<u32>) -> vec3<f32> {
    let n = k.size.z;
    let i = id.y * k.size.x + id.x;
    var lg = vec3<f32>(log10(max(o[i], 1e-6)), log10(max(o[n + i], 1e-6)), log10(max(o[2u * n + i], 1e-6)));
    if flag(F_COUPLERS) {
        let rv = vec3<f32>(sa[i], sa[n + i], sa[2u * n + i]);
        var ck = array<vec4<f32>, 3>(k.ck0, k.ck1, k.ck2);
        for (var c = 0u; c < 3u; c++) {
            let kc = ck[c];
            let u = lg[c] - k.cre2.z * (kc.x * rv.x + kc.y * rv.y + kc.z * rv.z);
            lg[c] = u + warp(c, u);
        }
    }
    if flag(F_ADJACENCY) {
        for (var c = 0u; c < 3u; c++) {
            lg[c] += k.cre2.w * sb[c * n + i];
        }
    }
    var dr = vec3<f32>(0.0);
    if flag(F_GRAIN) {
        if flag(F_FIELDS) {
            dr = vec3<f32>(field(0u, id.x, id.y), field(1u, id.x, id.y), field(2u, id.x, id.y));
        } else {
            dr = draws(id.x, id.y);
        }
    }
    var out = vec3<f32>(0.0);
    for (var c = 0u; c < 3u; c++) {
        let fv = curve(k.tab.x + c * 8192u, lg[c]);
        var d = fv;
        if flag(F_REVERSAL) {
            d = 2.0 * k.dmin[c] + k.range[c] - fv;
        }
        if flag(F_GRAIN) {
            let net = clamp(d - k.dmin[c], 0.0, k.range[c]);
            d += k.amp[c] * gmod(c, net) * dr[c];
        }
        out[c] = d;
    }
    return out;
}

// Density into `o` (the enlarger blurs it next).
@compute @workgroup_size(16, 16)
fn cs_develop(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    put3(id.y * k.size.x + id.x, develop_px(id.xy));
}

// Developed and printed at once (no enlarger): into planes (`o2`).
@compute @workgroup_size(16, 16)
fn cs_develop_print(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let n = k.size.z;
    let i = id.y * k.size.x + id.x;
    let v = print_d(develop_px(id.xy));
    o2[i] = v.x;
    o2[n + i] = v.y;
    o2[2u * n + i] = v.z;
}

// Developed and printed at once (no enlarger): into the 8-bit picture.
@compute @workgroup_size(16, 16)
fn cs_develop_print8(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let px = textureLoad(tin, vec2<i32>(id.xy), 0);
    if px.a == 0u {
        textureStore(tout, vec2<i32>(id.xy), px);
        return;
    }
    textureStore(tout, vec2<i32>(id.xy), encode8(print_d(develop_px(id.xy)), px.a));
}

// ---- 6. the enlarger blurs the film's transmittance ----

@compute @workgroup_size(16, 16)
fn cs_transmit(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let n = k.size.z;
    let i = id.y * k.size.x + id.x;
    for (var c = 0u; c < 3u; c++) {
        o[c * n + i] = pw(10.0, -o[c * n + i]);
    }
}

// ---- 7. print, and `film::render`'s display step ----

fn shoulder(x: f32, knee: f32) -> f32 {
    if x <= knee {
        return x;
    }
    let over = x - knee;
    let room = 1.0 - knee;
    return knee + room * over / (over + room);
}

// Density `d0` printed: linear Rec.709 display light (or Cineon code values); after the enlarger, `d0` is the
// transmittance.
fn print_d(d0: vec3<f32>) -> vec3<f32> {
    var d = d0;
    if flag(F_ENLARGER) {
        d = vec3<f32>(-log10(max(d.x, 1e-6)), -log10(max(d.y, 1e-6)), -log10(max(d.z, 1e-6)));
    }
    let a = vec3<f32>((d.x - k.dmin.x) / k.range.x, (d.y - k.dmin.y) / k.range.y, (d.z - k.dmin.z) / k.range.z);
    let rel = lut3(k.lut.y, k.misc.z, a);
    var v = rel;
    if flag(F_PAPER) {
        var pa = vec3<f32>(0.0);
        for (var c = 0u; c < 3u; c++) {
            pa[c] = (curve(k.tab.y + c * 8192u, k.mid[c] + k.shift[c] + rel[c]) - k.pdmin[c]) / k.pran[c];
        }
        v = lut3(k.lut.z, k.misc.w, pa);
    }
    if flag(F_MONO) {
        v = vec3<f32>((v.x + v.y + v.z) / 3.0);
    }
    if flag(F_CODE) {
        return v;
    }
    if flag(F_KNEE) {
        v = vec3<f32>(shoulder(v.x, k.cre2.y), shoulder(v.y, k.cre2.y), shoulder(v.z, k.cre2.y));
    }
    return max(mul3(FILM_P3_TO_SRGB, v), vec3<f32>(0.0));
}

// Into planes (`o`): what `film::render` gives.
@compute @workgroup_size(16, 16)
fn cs_print(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let i = id.y * k.size.x + id.x;
    let n = k.size.z;
    put3(i, print_d(vec3<f32>(sa[i], sa[n + i], sa[2u * n + i])));
}

fn encode8(v: vec3<f32>, a8: u32) -> vec4<u32> {
    let a = f32(a8);
    return vec4<u32>(code8(v.x, a), code8(v.y, a), code8(v.z, a), a8);
}

fn code8(v: f32, a: f32) -> u32 {
    var c = v;
    if !flag(F_CODE) {
        c = pw(v, FILM_INV_VIDEO_GAMMA);
    }
    return u32(floor(clamp(c, 0.0, 1.0) * a + 0.5));
}

// Into the 8-bit picture (`film::apply`): coded with the compositing gamma, premultiplied by the source's alpha;
// transparent pixels as they were.
@compute @workgroup_size(16, 16)
fn cs_print8(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.size.x || id.y >= k.size.y {
        return;
    }
    let px = textureLoad(tin, vec2<i32>(id.xy), 0);
    if px.a == 0u {
        textureStore(tout, vec2<i32>(id.xy), px);
        return;
    }
    let n = k.size.z;
    let i = id.y * k.size.x + id.x;
    textureStore(tout, vec2<i32>(id.xy), encode8(print_d(vec3<f32>(sa[i], sa[n + i], sa[2u * n + i])), px.a));
}
