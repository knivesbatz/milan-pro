//! Film Emulation on the GPU: `film::develop::run` and `film::render`'s display step as compute passes (`film.wgsl`)
//! over f32 planes in storage buffers. The baked tables (the 33^3 exposure, film and paper tables, the curves, the
//! warp) are uploaded once per prepared setting and kept (`GpuCompositor::ftables`); every per-frame decision (which
//! stages run, the Gaussians' taps, the decimated grids, the grain's quantile table and lattice blur) is the CPU code's
//! own, so the two give the same picture within float rounding, and the grain the same draws (seed, frame, pixel).
//!
//! Two ways in: an 8-bit event, track, adjustment or output FX the GPU compositor runs (`Frame::film`: from the
//! picture's texture into a new one, nothing read back), and `offload`: a piece the CPU code makes inside a frame the
//! GPU composes (a masked event, a float project's events) hands its film to the GPU and reads the planes back.
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: the develop and print graphs of `FotufilmHalide/Graph/Frame.h`, as Milan's Rust port states
//! them (`film/develop.rs`), driven as wgpu compute passes.
use std::cell::RefCell;
use std::sync::{Arc, mpsc};
use wgpu::util::DeviceExt;
use super::{Frame, GpuCompositor, Tex, lock};
use crate::film::develop::{self, Develop, GrainPlan};
use crate::film::lut::Lut3;
use crate::film::print::Output;
use crate::film::spectral::{self, V3};
use crate::film::{self, Prepared};
use crate::plugins::FxEval;

/// The film's buffers kept between frames, at most this many bytes.
const POOL_BYTES: usize = 384 << 20;

#[derive(Clone, Copy)]
enum E {
    Expose,
    Expose8,
    GaussH,
    GaussV,
    Down,
    Up,
    Add,
    Halation,
    Activate,
    Noise,
    Develop,
    Transmit,
    Print,
    Print8,
    DevelopPrint,
    DevelopPrint8,
}

const ENTRIES: [&str; 16] = [
    "cs_expose",
    "cs_expose8",
    "cs_gauss_h",
    "cs_gauss_v",
    "cs_down",
    "cs_up",
    "cs_add",
    "cs_halation",
    "cs_activate",
    "cs_noise",
    "cs_develop",
    "cs_transmit",
    "cs_print",
    "cs_print8",
    "cs_develop_print",
    "cs_develop_print8",
];

/// film.wgsl with the Rust code's constants in front of it, digit for digit (`{:?}` prints the shortest decimal that
/// reads back as the same f32).
pub(super) fn source() -> String {
    let v3 = |v: V3| format!("vec3<f32>({:?}, {:?}, {:?})", v[0], v[1], v[2]);
    let m3 = |m: &spectral::M3| format!("mat3x3<f32>({}, {}, {})", v3(m[0]), v3(m[1]), v3(m[2]));
    let gamma = crate::wide::VIDEO_GAMMA;
    format!(
        "const FILM_LUMA: vec3<f32> = {};\nconst FILM_TO_DOMAIN: mat3x3<f32> = {};\nconst FILM_SRGB_TO_2020: mat3x3<f32> = {};\n\
         const FILM_P3_TO_SRGB: mat3x3<f32> = {};\nconst FILM_LOG10_2: f32 = {:?};\nconst FILM_VIDEO_GAMMA: f32 = {:?};\n\
         const FILM_INV_VIDEO_GAMMA: f32 = {:?};\n{}",
        v3(spectral::LUMA_2020),
        m3(&spectral::REC2020_TO_DOMAIN),
        m3(&spectral::SRGB_TO_2020),
        m3(&spectral::P3_TO_SRGB),
        std::f32::consts::LOG10_2,
        gamma,
        1.0 / gamma,
        include_str!("film.wgsl")
    )
}

pub(super) struct Pipes {
    layout: wgpu::BindGroupLayout,
    pipes: Vec<wgpu::ComputePipeline>,
    /// Bound where a pass reads no buffer, writes no second one, or writes no picture.
    dummy_r: wgpu::Buffer,
    dummy_w: wgpu::Buffer,
    dummy_w2: wgpu::Buffer,
    tout: wgpu::TextureView,
}

impl Pipes {
    pub fn new(device: &wgpu::Device) -> Pipes {
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("film.wgsl"), source: wgpu::ShaderSource::Wgsl(source().into()) });
        let stage = wgpu::ShaderStages::COMPUTE;
        let buf = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: stage,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let read = wgpu::BufferBindingType::Storage { read_only: true };
        let write = wgpu::BufferBindingType::Storage { read_only: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film"),
            entries: &[
                buf(0, wgpu::BufferBindingType::Uniform),
                buf(1, read),
                buf(2, read),
                buf(3, read),
                buf(4, write),
                buf(5, write),
                buf(6, read),
                buf(7, read),
                buf(8, wgpu::BufferBindingType::Uniform),
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: stage,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: stage,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: super::FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let pl =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let pipes = ENTRIES
            .iter()
            .map(|e| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(e),
                    layout: Some(&pl),
                    module: &module,
                    entry_point: Some(e),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
            .collect();
        let small = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16, usage, mapped_at_creation: false });
        let tout = super::new_tex(device, 1, 1, false).view;
        Pipes {
            layout,
            pipes,
            dummy_r: small(wgpu::BufferUsages::STORAGE),
            dummy_w: small(wgpu::BufferUsages::STORAGE),
            dummy_w2: small(wgpu::BufferUsages::STORAGE),
            tout,
        }
    }
}

/// Where the baked tables sit in a table buffer.
#[derive(Clone, Copy)]
pub(super) struct Offsets {
    lut: [u32; 4],
    dims: [u32; 3],
    curves: u32,
    paper: u32,
    warp: u32,
}

/// A prepared setting's tables on the GPU, kept while its parts are (the `Arc`s held, so no new setting can reuse
/// their addresses).
pub(super) struct Tables {
    dev: Arc<Develop>,
    exposure: Arc<Lut3>,
    out: Arc<Output>,
    buf: wgpu::Buffer,
    at: Offsets,
}

fn table_data(p: &Prepared) -> (Vec<f32>, Offsets) {
    let mut v: Vec<f32> = (0..256).map(|c| crate::wide::video_to_lin(c as f32 / 255.0)).collect();
    let lut = |v: &mut Vec<f32>, l: &Lut3| {
        let at = v.len() as u32;
        v.extend(l.v.iter().flatten());
        at
    };
    let exposure = lut(&mut v, &p.exposure);
    let filmt = lut(&mut v, &p.out.film);
    let paper = p.out.paper.as_ref().map_or(0, |s| lut(&mut v, &s.lut));
    let curves = v.len() as u32;
    for t in &p.dev.curves {
        v.extend_from_slice(t.values());
    }
    let pcurves = v.len() as u32;
    if let Some(s) = &p.out.paper {
        for t in &s.tables {
            v.extend_from_slice(t.values());
        }
    }
    let warp = v.len() as u32;
    v.extend_from_slice(&p.dev.warp);
    let dims = [p.exposure.d as u32, p.out.film.d as u32, p.out.paper.as_ref().map_or(2, |s| s.lut.d as u32)];
    (v, Offsets { lut: [exposure, filmt, paper, 0], dims, curves, paper: pcurves, warp })
}

/// film.wgsl's `K`.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct K {
    size: [u32; 4],
    misc: [u32; 4],
    lut: [u32; 4],
    tab: [u32; 4],
    tab2: [u32; 4],
    cre: [f32; 4],
    cre2: [f32; 4],
    dmin: [f32; 4],
    range: [f32; 4],
    rinv: [f32; 4],
    ck0: [f32; 4],
    ck1: [f32; 4],
    ck2: [f32; 4],
    kap: [f32; 4],
    gam: [f32; 4],
    amp: [f32; 4],
    gmix: [f32; 4],
    grange: [f32; 4],
    mid: [f32; 4],
    shift: [f32; 4],
    pdmin: [f32; 4],
    pran: [f32; 4],
    mx0: [f32; 4],
    mx1: [f32; 4],
    mx2: [f32; 4],
}

/// film.wgsl's `P`.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct U {
    dims: [u32; 4],
    src: [u32; 4],
    r: [u32; 4],
    toff: [u32; 4],
    wt: [f32; 4],
    on: [u32; 4],
}

const F_COUPLERS: u32 = 1;
const F_ADJACENCY: u32 = 2;
const F_GRAIN: u32 = 4;
const F_FIELDS: u32 = 8;
const F_GRAIN_MONO: u32 = 16;
const F_REVERSAL: u32 = 32;
const F_CUBIC: u32 = 64;
const F_ENLARGER: u32 = 128;
const F_PAPER: u32 = 256;
const F_MONO: u32 = 512;
const F_CODE: u32 = 1024;
const F_KNEE: u32 = 2048;
const F_TONE: u32 = 4096;
const F_SAT: u32 = 8192;
const F_SCATTER: u32 = 16384;

fn entry(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }
}

fn v4(v: V3) -> [f32; 4] {
    [v[0], v[1], v[2], 0.0]
}

/// The bindings of one pass (None: a dummy).
#[derive(Default, Clone, Copy)]
struct Binds<'b> {
    a: Option<&'b wgpu::Buffer>,
    b: Option<&'b wgpu::Buffer>,
    c: Option<&'b wgpu::Buffer>,
    o: Option<&'b wgpu::Buffer>,
    o2: Option<&'b wgpu::Buffer>,
    f: Option<&'b wgpu::Buffer>,
}

/// What a frame's film decided, as `develop::run` decides it.
struct Plan {
    px_mm: f32,
    mtf: V3,
    halation: Option<[bool; 3]>,
    couplers: bool,
    coupler_sigma: f32,
    adjacency: bool,
    adj_sigma: f32,
    grain: Option<GrainPlan>,
    enlarger: Option<f32>,
}

impl Plan {
    fn new(dev: &Develop, fr: &develop::Frame) -> Plan {
        let st = &dev.stock;
        let mx = dev.halation.matrix;
        let es = (fr.enlarger_mm * fr.px_mm).max(develop::SIGMA_FLOOR);
        let adj_sigma = st.adjacency_radius_mm * fr.px_mm;
        Plan {
            px_mm: fr.px_mm,
            mtf: st.emulsion_diffusion_mm.map(|s| s * fr.px_mm),
            halation: dev.halation_on.then(|| std::array::from_fn(|c| (0..3).any(|r| mx[r][c] != 0.0))),
            couplers: dev.coupler_scale > 0.0,
            coupler_sigma: st.coupler_diffusion_mm * fr.px_mm,
            adjacency: dev.adjacency > 0.0 && develop::blurs(adj_sigma),
            adj_sigma,
            grain: (fr.grain > 0.0 && st.grain_strength > 0.0).then(|| GrainPlan::new(dev, fr)),
            enlarger: (fr.enlarger_mm > 0.0 && fr.out.paper.is_some() && !fr.out.code_values && develop::blurs(es)).then_some(es),
        }
    }
}

/// One frame's film being recorded into `enc`.
struct Rec<'a> {
    g: &'a GpuCompositor,
    pipes: &'a Pipes,
    enc: &'a mut wgpu::CommandEncoder,
    k: wgpu::Buffer,
    t: wgpu::Buffer,
    /// The grain's quantile and modulation tables, and its lattice Gaussians' taps (`grain_taps`).
    fdata: Option<wgpu::Buffer>,
    grain_taps: Taps,
    tin: &'a wgpu::TextureView,
    tout: &'a wgpu::TextureView,
    w: u32,
    h: u32,
    plan: Plan,
    taken: Vec<wgpu::Buffer>,
    /// Taken buffers this recording no longer reads: later passes reuse them (the GPU runs the passes in order).
    free: Vec<wgpu::Buffer>,
}

/// Per record: a Gaussian's radius (0: none), its taps' offset, its interior normalisation.
#[derive(Default, Clone, Copy)]
struct Taps {
    r: [u32; 4],
    toff: [u32; 4],
    total: [f32; 4],
}

impl Taps {
    /// `develop::taps` of each of `sigmas` (records `on`), appended to `data`.
    fn add(data: &mut Vec<f32>, sigmas: V3, on: [bool; 3]) -> Taps {
        let mut t = Taps::default();
        for c in 0..3 {
            if !on[c] {
                continue;
            }
            if let Some(v) = develop::taps(sigmas[c]) {
                (t.toff[c], t.r[c]) = (data.len() as u32, v.len() as u32 - 1);
                t.total[c] = 1.0 / (v[0] + 2.0 * v[1..].iter().sum::<f32>());
                data.extend(v);
            }
        }
        t
    }
}

impl<'a> Rec<'a> {
    fn new(
        g: &'a GpuCompositor,
        pipes: &'a Pipes,
        enc: &'a mut wgpu::CommandEncoder,
        p: &Prepared,
        fr: &develop::Frame,
        tin: &'a wgpu::TextureView,
        tout: &'a wgpu::TextureView,
    ) -> Rec<'a> {
        let (t, at) = g.film_tables(p);
        let dev = &p.dev;
        let st = &dev.stock;
        let plan = Plan::new(dev, fr);
        let out = fr.out;
        let mut flags = 0;
        let mut set = |on: bool, f: u32| {
            if on {
                flags |= f;
            }
        };
        set(plan.couplers, F_COUPLERS);
        set(plan.adjacency, F_ADJACENCY);
        set(plan.grain.is_some(), F_GRAIN);
        set(plan.grain.as_ref().is_some_and(|g| g.blurred()), F_FIELDS);
        set(plan.grain.as_ref().is_some_and(|g| g.mono), F_GRAIN_MONO);
        set(st.reversal, F_REVERSAL);
        set(dev.warp_cubic, F_CUBIC);
        set(plan.enlarger.is_some(), F_ENLARGER);
        set(out.paper.is_some(), F_PAPER);
        set(out.mono, F_MONO);
        set(out.code_values, F_CODE);
        set(out.knee.is_some(), F_KNEE);
        set(fr.highlights != 0.0 || fr.shadows != 0.0, F_TONE);
        set(fr.saturation != 1.0 || fr.vibrance != 0.0, F_SAT);
        for (c, on) in plan.halation.unwrap_or_default().into_iter().enumerate() {
            set(on, F_SCATTER << c);
        }
        let (w, h) = (fr.w as u32, fr.h as u32);
        let gp = plan.grain.as_ref();
        let paper = out.paper.as_ref();
        let mx = dev.halation.matrix;
        let k = K {
            size: [w, h, w * h, flags],
            misc: [gp.map_or(fr.seed, |g| g.seed), at.dims[0], at.dims[1], at.dims[2]],
            lut: at.lut,
            tab: [at.curves, at.paper, at.warp, 0],
            tab2: [1024, 0, 0, 0],
            cre: [fr.gain, fr.highlights, fr.shadows, fr.saturation],
            cre2: [fr.vibrance, out.knee.unwrap_or(0.0), dev.coupler_scale, dev.adjacency],
            dmin: v4(dev.d_min),
            range: v4(dev.range),
            rinv: v4(dev.range.map(|r| 1.0 / r)),
            ck0: v4(dev.coupler_k[0]),
            ck1: v4(dev.coupler_k[1]),
            ck2: v4(dev.coupler_k[2]),
            kap: v4(st.release_kappa),
            gam: v4(st.release_gamma),
            amp: gp.map_or([0.0; 4], |g| v4(g.amp)),
            gmix: gp.map_or([0.0; 4], |g| [g.own, g.shared, 0.0, 0.0]),
            grange: gp.map_or([1.0; 4], |g| v4(std::array::from_fn(|c| g.mods[c].range))),
            mid: paper.map_or([0.0; 4], |p| v4(p.mid)),
            shift: v4(fr.print_shift),
            pdmin: paper.map_or([0.0; 4], |p| v4(std::array::from_fn(|c| p.curves[c].d_min))),
            pran: paper.map_or([1.0; 4], |p| v4(p.ranges)),
            mx0: v4(mx[0]),
            mx1: v4(mx[1]),
            mx2: v4(mx[2]),
        };
        let device = &g.device;
        let (kbuf, fdata, grain_taps) = {
            let _step = lock(&g.record);
            let kbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::bytes_of(&k),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let mut taps = Taps::default();
            let fdata = gp.map(|g| {
                let mut v = g.table.clone();
                for m in &g.mods {
                    v.extend_from_slice(&m.v);
                }
                if g.blurred() {
                    taps = Taps::add(&mut v, g.sigmas, [true; 3]);
                }
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: bytemuck::cast_slice(&v),
                    usage: wgpu::BufferUsages::STORAGE,
                })
            });
            (kbuf, fdata, taps)
        };
        Rec { g, pipes, enc, k: kbuf, t, fdata, grain_taps, tin, tout, w, h, plan, taken: Vec::new(), free: Vec::new() }
    }

    /// A pooled buffer of `floats` floats, back to the pool after the recording (`finish`).
    fn take(&mut self, floats: usize) -> wgpu::Buffer {
        let size = (floats.max(4) * 4) as u64;
        if let Some(i) = self.free.iter().position(|b| b.size() == size) {
            return self.free.swap_remove(i);
        }
        let b = self.g.film_buffer(floats);
        self.taken.push(b.clone());
        b
    }

    /// `b` free for the passes recorded after this.
    fn give(&mut self, b: wgpu::Buffer) {
        self.free.push(b);
    }

    fn run(&mut self, e: E, u: &U, grid: [u32; 2], bind: Binds) {
        let g = self.g;
        let pipes = self.pipes;
        let _step = lock(&g.record);
        let ub = g.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(u),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let r = &pipes.dummy_r;
        let fdata = bind.f.or(self.fdata.as_ref()).unwrap_or(r);
        let bg = g.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipes.layout,
            entries: &[
                entry(0, &ub),
                entry(1, bind.a.unwrap_or(r)),
                entry(2, bind.b.unwrap_or(r)),
                entry(3, bind.c.unwrap_or(r)),
                entry(4, bind.o.unwrap_or(&pipes.dummy_w)),
                entry(5, bind.o2.unwrap_or(&pipes.dummy_w2)),
                entry(6, &self.t),
                entry(7, fdata),
                entry(8, &self.k),
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(self.tin) },
                wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::TextureView(self.tout) },
            ],
        });
        let mut cp = self.enc.begin_compute_pass(&Default::default());
        cp.set_pipeline(&pipes.pipes[e as usize]);
        cp.set_bind_group(0, &bg, &[]);
        cp.dispatch_workgroups(grid[0].div_ceil(16), grid[1].div_ceil(16), 1);
        drop(cp);
        #[cfg(test)]
        if tests::PROFILE.with(|p| p.borrow().is_some()) {
            let at = std::time::Instant::now();
            let enc = std::mem::replace(self.enc, g.device.create_command_encoder(&Default::default()));
            g.queue.submit([enc.finish()]);
            g.device.poll(wgpu::Maintain::Wait);
            let ms = at.elapsed().as_secs_f64() * 1000.0;
            tests::PROFILE.with(|p| p.borrow_mut().as_mut().map(|v| v.push((ENTRIES[e as usize], ms))));
        }
    }

    fn full(&self) -> [u32; 2] {
        [self.w, self.h]
    }

    /// `develop::gauss_planes` of `src` (`w` x `h`) into `dst` (which may be `src`), stored as `mode` says
    /// (film.wgsl's `put_mode`, with the weights `wt`).
    #[allow(clippy::too_many_arguments)]
    fn gauss(&mut self, src: &wgpu::Buffer, dst: &wgpu::Buffer, [w, h]: [u32; 2], sigmas: V3, on: [bool; 3], mode: u32, wt: [f32; 3]) {
        let mut data: Vec<f32> = Vec::new();
        let t = Taps::add(&mut data, sigmas, on);
        // In place, a record without a Gaussian is left alone (not copied there and back).
        let on: [bool; 3] = std::array::from_fn(|c| on[c] && (t.r[c] > 0 || src != dst || mode != 0));
        if !on.contains(&true) {
            return;
        }
        if data.is_empty() {
            data.push(0.0);
        }
        let tb = {
            let _step = lock(&self.g.record);
            self.g.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&data),
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        let n = w * h;
        let tmp = self.take(3 * n as usize);
        let on4 = [on[0] as u32, on[1] as u32, on[2] as u32, 0];
        let u = U { dims: [w, h, n, 0], r: t.r, toff: t.toff, wt: t.total, on: on4, ..Default::default() };
        self.run(E::GaussH, &u, [w, h], Binds { a: Some(src), o: Some(&tmp), f: Some(&tb), ..Default::default() });
        let u = U { dims: [w, h, n, mode], r: t.r, toff: t.toff, wt: v4(wt), on: on4, ..Default::default() };
        self.run(E::GaussV, &u, [w, h], Binds { a: Some(&tmp), o: Some(dst), f: Some(&tb), ..Default::default() });
        self.give(tmp);
    }

    /// `develop::blur_add_planes` (mode 1, weights `wt`), `blur_planes` (mode 0) or the adjacency residual (mode 2)
    /// of the frame-sized `src` into `dst`: the Gaussian, or on the decimated grid a wide one blurs on.
    fn blur(&mut self, src: &wgpu::Buffer, dst: &wgpu::Buffer, sigma: f32, on: [bool; 3], mode: u32, wt: [f32; 3]) {
        let [w, h] = self.full();
        let n = w * h;
        let on4 = [on[0] as u32, on[1] as u32, on[2] as u32, 0];
        let stride = develop::stride_for(sigma, w as usize, h as usize) as u32;
        if !develop::blurs(sigma) || stride == 1 {
            if develop::blurs(sigma) {
                self.gauss(src, dst, [w, h], [sigma; 3], on, mode, wt);
            } else {
                let u = U { dims: [w, h, n, mode], wt: v4(wt), on: on4, ..Default::default() };
                self.run(E::Add, &u, [w, h], Binds { a: Some(src), o: Some(dst), ..Default::default() });
            }
            return;
        }
        let (dw, dh) = (w.div_ceil(stride), h.div_ceil(stride));
        let down = self.take(3 * (dw * dh) as usize);
        let u = U { dims: [dw, dh, dw * dh, 0], src: [w, h, n, stride], on: on4, ..Default::default() };
        self.run(E::Down, &u, [dw, dh], Binds { a: Some(src), o: Some(&down), ..Default::default() });
        let ds = (sigma * sigma / (stride * stride) as f32 - 0.25).max(0.0625).sqrt();
        self.gauss(&down, &down, [dw, dh], [ds; 3], on, 0, [1.0; 3]);
        let u = U { dims: [w, h, n, mode], src: [dw, dh, dw * dh, stride], wt: v4(wt), on: on4, ..Default::default() };
        self.run(E::Up, &u, [w, h], Binds { a: Some(&down), o: Some(dst), ..Default::default() });
        self.give(down);
    }

    /// The film from `input` (the 8-bit picture `tin` when None): into `tout` (`planes` false), or into three planes
    /// of display light or code values (returned).
    fn record(&mut self, dev: &Develop, input: Option<&wgpu::Buffer>, planes: bool) -> Option<wgpu::Buffer> {
        let full = self.full();
        let n = (self.w * self.h) as usize;
        let all = [true; 3];
        // 1. Exposure.
        let e = self.take(3 * n);
        let u = U::default();
        match input {
            Some(i) => self.run(E::Expose, &u, full, Binds { a: Some(i), o: Some(&e), ..Default::default() }),
            None => self.run(E::Expose8, &u, full, Binds { o: Some(&e), ..Default::default() }),
        }
        // 2. Emulsion MTF, halation.
        let mtf = self.plan.mtf;
        if mtf.iter().any(|&s| develop::blurs(s)) {
            self.gauss(&e, &e, full, mtf, all, 0, [1.0; 3]);
        }
        if let Some(needed) = self.plan.halation {
            let hk = &dev.halation;
            let acc = self.take(3 * n);
            {
                let _step = lock(&self.g.record);
                self.enc.clear_buffer(&acc, 0, None);
            }
            for (s, sigma) in hk.sigma_mm.iter().enumerate() {
                let wts: V3 = std::array::from_fn(|c| hk.weights[c][s]);
                if (0..3).any(|c| needed[c] && wts[c] > 0.0) {
                    self.blur(&e, &acc, sigma * self.plan.px_mm, needed, 1, wts);
                }
            }
            self.run(E::Halation, &U::default(), full, Binds { a: Some(&acc), o: Some(&e), ..Default::default() });
            self.give(acc);
        }
        // 3. Activation and release.
        let (mut rel, mut resid) = (None, None);
        if self.plan.couplers || self.plan.adjacency {
            let a = self.plan.adjacency.then(|| self.take(3 * n));
            let r = self.plan.couplers.then(|| self.take(3 * n));
            self.run(E::Activate, &U::default(), full, Binds { a: Some(&e), o: a.as_ref(), o2: r.as_ref(), ..Default::default() });
            if let Some(r) = r {
                let cs = self.plan.coupler_sigma;
                if develop::blurs(cs) {
                    self.blur(&r, &r, cs, all, 0, [1.0; 3]);
                }
                rel = Some(r);
            }
            if let Some(a) = a {
                self.blur(&a, &a, self.plan.adj_sigma, all, 2, [1.0; 3]);
                resid = Some(a);
            }
        }
        // 4. Grain draws, blurred along x (`cs_develop` blurs them along y as it reads them).
        let fields = match &self.plan.grain {
            Some(gp) if gp.blurred() => {
                let g = self.take(3 * n);
                self.run(E::Noise, &U::default(), full, Binds { o: Some(&g), ..Default::default() });
                let tmp = self.take(3 * n);
                let t = self.grain_taps;
                let u = U { dims: [self.w, self.h, self.w * self.h, 0], r: t.r, toff: t.toff, wt: t.total, on: [1, 1, 1, 0], ..Default::default() };
                self.run(E::GaussH, &u, full, Binds { a: Some(&g), o: Some(&tmp), ..Default::default() });
                self.give(g);
                Some(tmp)
            }
            _ => None,
        };
        let t = self.grain_taps;
        let du = U { r: t.r, toff: t.toff, ..Default::default() };
        let ins = Binds { a: rel.as_ref(), b: resid.as_ref(), c: fields.as_ref(), o: Some(&e), ..Default::default() };
        // 5. Develop, and print with it unless the enlarger blurs between (6, 7).
        let Some(es) = self.plan.enlarger else {
            if !planes {
                self.run(E::DevelopPrint8, &du, full, ins);
                return None;
            }
            let out = self.take(3 * n);
            self.run(E::DevelopPrint, &du, full, Binds { o2: Some(&out), ..ins });
            return Some(out);
        };
        self.run(E::Develop, &du, full, ins);
        for b in [rel, resid, fields].into_iter().flatten() {
            self.give(b);
        }
        self.run(E::Transmit, &U::default(), full, Binds { o: Some(&e), ..Default::default() });
        self.gauss(&e, &e, full, [es; 3], all, 0, [1.0; 3]);
        if !planes {
            self.run(E::Print8, &U::default(), full, Binds { a: Some(&e), ..Default::default() });
            return None;
        }
        let out = self.take(3 * n);
        self.run(E::Print, &U::default(), full, Binds { a: Some(&e), o: Some(&out), ..Default::default() });
        Some(out)
    }

    fn finish(self) -> Vec<wgpu::Buffer> {
        self.taken
    }
}

impl GpuCompositor {
    /// A frame of `w` x `h` fits the device's storage buffers (three planes of f32).
    fn film_fits(&self, w: usize, h: usize) -> bool {
        let bytes = 12 * w as u64 * h as u64;
        let l = self.device.limits();
        w > 0 && h > 0 && bytes <= l.max_storage_buffer_binding_size as u64 && bytes <= l.max_buffer_size
    }

    fn film_buffer(&self, floats: usize) -> wgpu::Buffer {
        let size = (floats.max(4) * 4) as u64;
        let mut pool = lock(&self.fpool);
        if let Some(i) = pool.iter().position(|b| b.size() == size) {
            return pool.swap_remove(i);
        }
        drop(pool);
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("milan-film"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn give_film_buffers(&self, bufs: Vec<wgpu::Buffer>) {
        let mut pool = lock(&self.fpool);
        pool.extend(bufs);
        let mut total: u64 = pool.iter().map(|b| b.size()).sum();
        while total > POOL_BYTES as u64 {
            total -= pool.remove(0).size();
        }
    }

    /// The tables of `p` on the GPU (uploaded the first time).
    fn film_tables(&self, p: &Prepared) -> (wgpu::Buffer, Offsets) {
        let mut cache = lock(&self.ftables);
        if let Some(t) = cache.iter().find(|t| Arc::ptr_eq(&t.dev, &p.dev) && Arc::ptr_eq(&t.exposure, &p.exposure) && Arc::ptr_eq(&t.out, &p.out)) {
            return (t.buf.clone(), t.at);
        }
        let (data, at) = table_data(p);
        let buf = {
            let _step = lock(&self.record);
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("milan-film-tables"),
                contents: bytemuck::cast_slice(&data),
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        cache.insert(0, Tables { dev: p.dev.clone(), exposure: p.exposure.clone(), out: p.out.clone(), buf: buf.clone(), at });
        cache.truncate(6);
        (buf, at)
    }

    /// `film::render`'s planes for `input` (linear Rec.2020 scene light) on this GPU, read back; None when it cannot.
    fn film_planes(&self, p: &Prepared, fr: &develop::Frame, input: &[V3]) -> Option<[Vec<f32>; 3]> {
        let pipes = self.film.as_ref()?;
        let (w, h) = (fr.w, fr.h);
        if self.broken() || !self.film_fits(w, h) || input.len() != w * h {
            return None;
        }
        let run = || -> Option<[Vec<f32>; 3]> {
            let n = w * h;
            let mut enc = self.device.create_command_encoder(&Default::default());
            let inbuf = {
                let _step = lock(&self.record);
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: bytemuck::cast_slice(input),
                    usage: wgpu::BufferUsages::STORAGE,
                })
            };
            let mut rec = Rec::new(self, pipes, &mut enc, p, fr, &self.none.view, &pipes.tout);
            let out = rec.record(&p.dev, Some(&inbuf), true)?;
            let taken = rec.finish();
            let bytes = 12 * n as u64;
            let rb = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            {
                let _step = lock(&self.record);
                enc.copy_buffer_to_buffer(&out, 0, &rb, 0, bytes);
                self.queue.submit([enc.finish()]);
            }
            self.give_film_buffers(taken);
            self.readbacks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (tx, rx) = mpsc::channel();
            rb.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            self.device.poll(wgpu::Maintain::Wait);
            rx.recv().ok()?.ok()?;
            if self.broken() {
                return None;
            }
            let data = rb.slice(..).get_mapped_range();
            let all: &[f32] = bytemuck::cast_slice(&data);
            Some(std::array::from_fn(|c| all[c * n..(c + 1) * n].to_vec()))
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_| {
            self.broken.store(true, std::sync::atomic::Ordering::Relaxed);
            None
        })
    }
}

impl Frame<'_> {
    /// Film Emulation on `t` (a new texture): `film::apply` on the GPU.
    pub(super) fn film(&mut self, t: &Tex, e: &FxEval) -> Tex {
        let s = film::Settings::of(e);
        let Some(p) = film::prepare(&s) else {
            film::missing(s.stock);
            return self.copy(t);
        };
        let (w, h) = (t.w as usize, t.h as usize);
        let g = self.g;
        match g.film.as_ref().filter(|_| g.film_fits(w, h)) {
            Some(pipes) => {
                let fr = film::frame(&p, &s, e, w, h, self.k);
                let out = self.target(t.w, t.h);
                let mut rec = Rec::new(g, pipes, &mut self.enc, &p, &fr, &t.view, &out.view);
                rec.record(&p.dev, None, false);
                g.give_film_buffers(rec.finish());
                out
            }
            None => {
                // Too large for the device's buffers: the CPU's film on the picture.
                let k = self.k;
                let Some(mut img) = self.read(t) else { return self.copy(t) };
                film::apply(&mut img, e, k);
                self.upload(&img).unwrap_or_else(|| self.copy(t))
            }
        }
    }
}

thread_local! {
    /// The GPU compositor composing a frame on this thread (`scope`), which a film made by the CPU code inside it uses.
    static OFFLOAD: RefCell<Option<Arc<GpuCompositor>>> = const { RefCell::new(None) };
}

/// While alive, the film of a piece the CPU code makes on this thread runs on `g` (`offload`).
pub(super) struct Scope(Option<Arc<GpuCompositor>>);

pub(super) fn scope(g: Option<Arc<GpuCompositor>>) -> Scope {
    Scope(OFFLOAD.with(|o| o.replace(g)))
}

impl Drop for Scope {
    fn drop(&mut self) {
        let prev = self.0.take();
        OFFLOAD.with(|o| *o.borrow_mut() = prev);
    }
}

/// `film::render`'s planes on the GPU composing this thread's frame, if any (and it can).
pub fn offload(p: &Prepared, fr: &develop::Frame, input: &[V3]) -> Option<[Vec<f32>; 3]> {
    let g = OFFLOAD.with(|o| o.borrow().clone())?;
    g.film_planes(p, fr, input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::gpu_or_skip;
    use crate::plugins::{Val, find, preset_eval};
    use crate::{Rgba8, Rgba8Image};
    use std::time::Instant;

    thread_local! {
        /// Benches: each pass submitted and waited for alone, its time noted.
        pub(super) static PROFILE: RefCell<Option<Vec<(&'static str, f64)>>> = const { RefCell::new(None) };
    }

    /// `cargo test --release -p milan-engine --lib gpu::film::tests::profile_film -- --ignored --nocapture`: ms per
    /// pass at 1920x1080 (each submitted alone, so the sum is above a frame's time).
    #[test]
    #[ignore]
    fn profile_film() {
        let Some(g) = super::super::test_gpu() else { return };
        let (w, h) = (1920usize, 1080usize);
        let img = picture(w, h);
        for id in ["portra400", "ektachromee100"] {
            let e = eval(&[("stock", stock(id))], 3.0);
            let _ = gpu8(&g, &img, &e);
            PROFILE.with(|p| *p.borrow_mut() = Some(Vec::new()));
            let _ = gpu8(&g, &img, &e);
            let v = PROFILE.with(|p| p.borrow_mut().take()).unwrap_or_default();
            println!("{id}: {:.2} ms in all", v.iter().map(|x| x.1).sum::<f64>());
            for (name, ms) in v {
                println!("  {name} {ms:.2}");
            }
            // The CPU's share: settings, the grain's plan, the upload, the recording.
            let ms = |f: &mut dyn FnMut()| {
                let at = Instant::now();
                for _ in 0..10 {
                    f();
                }
                at.elapsed().as_secs_f64() * 100.0
            };
            let s = film::Settings::of(&e);
            let prep = ms(&mut || {
                std::hint::black_box(film::prepare(&s));
            });
            let p = film::prepare(&s).expect("a profile");
            let fr = film::frame(&p, &s, &e, w, h, 1);
            let grain = ms(&mut || {
                std::hint::black_box(GrainPlan::new(&p.dev, &fr));
            });
            let upload = ms(&mut || {
                let enc = g.device.create_command_encoder(&Default::default());
                let mut f =
                    Frame { g: &g, enc, w: w as u32, h: h as u32, spare: Vec::new(), written: Vec::new(), planes: Vec::new(), bilinear: true, k: 1 };
                let t = f.upload(&img).expect("uploaded");
                let enc = std::mem::replace(&mut f.enc, g.device.create_command_encoder(&Default::default()));
                g.queue.submit([enc.finish()]);
                g.device.poll(wgpu::Maintain::Wait);
                f.give(t);
                f.done();
            });
            let record = ms(&mut || {
                let enc = g.device.create_command_encoder(&Default::default());
                let mut f =
                    Frame { g: &g, enc, w: w as u32, h: h as u32, spare: Vec::new(), written: Vec::new(), planes: Vec::new(), bilinear: true, k: 1 };
                let t = f.upload(&img).expect("uploaded");
                let out = f.film(&t, &e);
                f.give(t);
                f.give(out);
                f.done();
            });
            println!("  CPU: prepare {prep:.3}, grain plan {grain:.3}, upload+submit {upload:.2}, upload+record (no submit) {record:.2}");
        }
    }

    /// The film's shader parses and validates (naga, as wgpu compiles it), with or without a graphics adapter, and has
    /// every entry point the recorder runs.
    #[test]
    fn film_shader_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let src = source();
        let module = wgpu::naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        for entry in ENTRIES {
            assert!(module.entry_points.iter().any(|e| e.name == entry), "{entry}");
        }
    }

    fn stock(id: &str) -> f32 {
        film::STOCKS.iter().position(|s| s.0 == id).expect("listed") as f32
    }

    /// Film Emulation with `vals` over its defaults, at frame `n`.
    fn eval(vals: &[(&'static str, f32)], n: f32) -> FxEval {
        let mut e = preset_eval(find(film::ID).expect("registered"), None);
        for (k, v) in vals.iter().chain(&[(crate::mvfx::N, n)]) {
            e.vals.retain(|x| x.0 != *k);
            e.vals.push((k, Val::F(*v)));
        }
        e
    }

    /// The parameter sets: the defaults; a strong one (exposure, tone, colour, heavy grain and halation, couplers past
    /// 1, push, printer lights, tungsten light); a muted one on a small gauge (wide blurs on the decimated grid, aged
    /// film, another viewing light, a cropped frame).
    fn set(k: usize) -> Vec<(&'static str, f32)> {
        match k {
            0 => vec![],
            1 => vec![
                ("exposure", 1.0),
                ("highlights", -0.5),
                ("shadows", 0.4),
                ("saturation", 1.3),
                ("vibrance", 0.3),
                ("grain", 2.0),
                ("grain_size", 1.5),
                ("seed", 42.0),
                ("halation", 4.0),
                ("halo_colour", 0.5),
                ("couplers", 1.5),
                ("push", 1.0),
                ("print_exposure", 0.5),
                ("printer_red", 30.0),
                ("printer_green", 22.0),
                ("printer_blue", 26.0),
                ("source", 3.0),
            ],
            _ => vec![
                ("exposure", -1.5),
                ("saturation", 0.6),
                ("vibrance", -0.4),
                ("grain", 0.5),
                ("grain_size", 3.0),
                ("halation", 0.0),
                ("couplers", 0.0),
                ("age", 10.0),
                ("viewing", 2.0),
                ("format", 1.0),
                ("coverage", 50.0),
            ],
        }
    }

    /// Stocks and output media that between them take every path: the three print papers, direct view, a
    /// black-and-white stock, CineStill's halation, an instant film, the negative and the Cineon scan.
    const CASES: [(&str, f32); 10] = [
        ("portra400", 1.0),
        ("vision250d", 2.0),
        ("eterna500", 3.0),
        ("ektachromee100", 4.0),
        ("kodachrome64", 4.0),
        ("trix400", 1.0),
        ("cinestill800t", 1.0),
        ("instaxmini", 0.0),
        ("portra400", 5.0),
        ("portra400", 6.0),
    ];

    /// An 8-bit picture: ramps, saturated patches, a light in a dark field, a soft alpha edge and clear pixels.
    fn picture(w: usize, h: usize) -> Rgba8Image {
        crate::generate::fill(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let a = if x < 3 {
                0
            } else if x < 12 {
                (x * 28).min(255) as u32
            } else {
                255
            };
            let mut c = [(u * 255.0) as u32, (v * 255.0) as u32, ((1.0 - u) * 200.0) as u32];
            if (x / 24 + y / 24) % 5 == 0 {
                c = [[230, 20, 30], [20, 200, 40], [30, 40, 220], [240, 220, 20], [250, 250, 250]][(x / 24) % 5];
            }
            let (dx, dy) = (x as i32 - w as i32 * 3 / 4, y as i32 - h as i32 / 2);
            if dx.abs() < 30 && dy.abs() < 20 {
                c = if dx.abs() < 5 && dy.abs() < 5 { [255; 3] } else { [3, 3, 4] };
            }
            let p = |v: u32| (v.min(255) * a / 255) as u8;
            Rgba8::from_rgba_premultiplied(p(c[0]), p(c[1]), p(c[2]), a as u8)
        })
    }

    /// Linear Rec.2020 scene light up to 4x reference white (a float project's HDR highlights).
    fn scene(w: usize, h: usize) -> Vec<V3> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                let hot = if (x - 0.7).abs() < 0.03 && (y - 0.4).abs() < 0.05 { 4.0 } else { 1.0 };
                [x * 1.5, y, (1.0 - x) * 0.7].map(|v| v * v * hot)
            })
            .collect()
    }

    /// The 8-bit film on `g` through `Frame::film`.
    fn gpu8(g: &GpuCompositor, img: &Rgba8Image, e: &FxEval) -> Rgba8Image {
        let enc = g.device.create_command_encoder(&Default::default());
        let [w, h] = img.size.map(|v| v as u32);
        let mut f = Frame { g, enc, w, h, spare: Vec::new(), written: Vec::new(), planes: Vec::new(), bilinear: true, k: 1 };
        let t = f.upload(img).expect("uploaded");
        let out = f.film(&t, e);
        let r = f.read(&out).expect("read back");
        f.give(t);
        f.give(out);
        f.done();
        r
    }

    fn diff8(a: &Rgba8Image, b: &Rgba8Image) -> u8 {
        a.pixels.iter().zip(&b.pixels).flat_map(|(x, y)| x.to_array().into_iter().zip(y.to_array())).map(|(x, y)| x.abs_diff(y)).max().unwrap_or(0)
    }

    /// (largest relative difference, channels over 2e-3) of two sets of planes, R40b's measure.
    fn diff_f(a: &[Vec<f32>; 3], b: &[Vec<f32>; 3]) -> (f32, usize) {
        let (mut worst, mut far) = (0.0f32, 0);
        for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
            let d = (x - y).abs() / x.abs().max(1.0);
            worst = worst.max(d);
            far += (d > 2e-3) as usize;
        }
        (worst, far)
    }

    /// The acceptance test: for ten stock and medium pairs at three parameter sets, the 8-bit film on the GPU is within
    /// 2 in 255 of the CPU's (`film::apply`) and its float planes (`film::render`, a float project's path) within 2e-3
    /// (relative above 1) on all but 0.1 % of the channels; per pass, the same with the later passes off (exposure and
    /// print; then halation; couplers and adjacency; grain; the enlarger is part of every print).
    #[test]
    fn gpu_film_matches_cpu() {
        let Some(g) = gpu_or_skip("gpu_film_matches_cpu") else { return };
        let (w, h) = (320usize, 180usize);
        let img = picture(w, h);
        let input = scene(w, h);
        let passes: [(&str, &[(&str, f32)]); 4] = [
            ("exposure+print", &[("grain", 0.0), ("halation", 0.0), ("couplers", 0.0)]),
            ("+halation", &[("grain", 0.0), ("couplers", 0.0)]),
            ("+couplers/adjacency", &[("grain", 0.0)]),
            ("+grain (all)", &[]),
        ];
        let (mut worst8, mut worst_f, mut far_all, mut n_all) = (0u8, 0.0f32, 0usize, 0usize);
        for (id, medium) in CASES {
            for k in 0..3 {
                for (pass, off) in passes {
                    let mut vals = set(k);
                    vals.push(("stock", stock(id)));
                    vals.push(("medium", medium));
                    for (key, v) in off {
                        vals.retain(|x| x.0 != *key);
                        vals.push((key, *v));
                    }
                    let e = eval(&vals, 17.0);
                    let mut cpu = img.clone();
                    film::apply(&mut cpu, &e, 4);
                    let gpu = gpu8(&g, &img, &e);
                    let d8 = diff8(&cpu, &gpu);
                    let s = film::Settings::of(&e);
                    let p = film::prepare(&s).expect("a profile");
                    let fr = film::frame(&p, &s, &e, w, h, 4);
                    let want = film::render(&input, w, h, &e, 4).expect("renders").0;
                    let got = g.film_planes(&p, &fr, &input).expect("on the GPU");
                    let (df, far) = diff_f(&want, &got);
                    println!("{id} medium {medium} set {k} {pass}: 8-bit {d8}, float {df:.2e} ({far} channels over 2e-3)");
                    assert!(d8 <= 2, "{id} medium {medium} set {k} {pass}: the 8-bit film differs by {d8}");
                    assert!(far * 1000 <= 3 * w * h, "{id} medium {medium} set {k} {pass}: {far} channels over 2e-3 (largest {df})");
                    (worst8, worst_f, far_all, n_all) = (worst8.max(d8), worst_f.max(df), far_all + far, n_all + 3 * w * h);
                }
            }
        }
        println!("gpu_film_matches_cpu on {}: 8-bit within {worst8}, float within {worst_f:.2e} ({far_all} of {n_all} channels over 2e-3)", g.name);
    }

    /// The film inside frames the compositors make, within 2 in 255 of the CPU's frame: as an event FX on a
    /// picture-in-picture with alpha, a track FX, an Adjustment FX and a Video Output FX (texture to texture), and on a
    /// masked event (a piece the CPU code makes: its film handed to the GPU, one readback more); in a 32-bit float
    /// project (its events made by the CPU's float code, their film on the GPU) within 2e-3 (relative above 1) on all
    /// but 0.1 % of the channels.
    #[test]
    fn gpu_film_in_the_compositors() {
        use super::super::tests::{Noise, Rng, check_within, ev};
        use crate::composite::Compositor;
        use crate::composite::tests::layer;
        use crate::plan::{FramePlan, Item};
        use crate::project::{Composite, Motion};
        if gpu_or_skip("gpu_film_in_the_compositors").is_none() {
            return;
        }
        // Its own device: its readback counter is this test's alone.
        let Some(g) = super::super::detect("").1.ok() else { return };
        let mut r = Rng(31);
        let e = eval(&[("stock", stock("cinestill800t")), ("medium", 2.0), ("halation", 4.0)], 9.0);
        let pip = Motion { w: 0.7, h: 0.7, x: 0.05, rot: 5.0, ..Default::default() };
        let bg = |r: &mut Rng| layer(vec![Item::Event(ev(r, "m0".into()))], Composite::SourceAlpha, 1.0, Motion::default());
        let frame = |layers| FramePlan { alpha: false, fade: None, samples: Vec::new(), around: None, out_fx: Vec::new(), layers };
        let size = [320, 180];
        let mut top = ev(&mut r, "a1".into());
        top.fx = vec![e.clone()];
        let fp = frame(vec![bg(&mut r), layer(vec![Item::Event(top.clone())], Composite::SourceAlpha, 0.9, pip)]);
        let before = g.readbacks();
        println!("event FX: {:?}", check_within(&g, &fp, size, true, 2, "film as an event FX"));
        assert_eq!(g.readbacks() - before, 1, "the event's film stays on the GPU: only the frame is read back");
        let mut l = layer(vec![Item::Event(ev(&mut r, "a1".into()))], Composite::Screen, 0.8, pip);
        l.fx = vec![e.clone()];
        println!("track FX: {:?}", check_within(&g, &frame(vec![bg(&mut r), l]), size, true, 2, "film as a track FX"));
        let mut l = layer(vec![Item::Event(ev(&mut r, "a1".into()))], Composite::SourceAlpha, 1.0, pip);
        l.adjust = vec![(vec![e.clone()], 0.6)];
        println!("adjustment: {:?}", check_within(&g, &frame(vec![bg(&mut r), l]), size, true, 2, "film as an adjustment"));
        let mut fp = frame(vec![bg(&mut r), layer(vec![Item::Event(ev(&mut r, "a1".into()))], Composite::SourceAlpha, 1.0, pip)]);
        fp.out_fx = vec![e.clone()];
        println!("output FX: {:?}", check_within(&g, &fp, size, true, 2, "film as an output FX"));
        let mut masked = top.clone();
        masked.masks = vec![crate::raster::MaskPlan {
            path: [(0.1, 0.1), (0.8, 0.15), (0.7, 0.9), (0.2, 0.8)].iter().map(|&(x, y)| [x, y, 0.0, 0.0, 0.0, 0.0]).collect(),
            negative: false,
            opacity: 1.0,
            feather: 0.05,
            feather_type: Default::default(),
        }];
        let fp = frame(vec![bg(&mut r), layer(vec![Item::Event(masked)], Composite::SourceAlpha, 0.9, pip)]);
        let before = g.readbacks();
        println!("masked event: {:?}", check_within(&g, &fp, size, true, 2, "film on a masked event"));
        assert_eq!(g.readbacks() - before, 2, "the masked event's film ran on the GPU (its planes and the frame read back)");
        // A 32-bit floating point (full range, linear) project.
        let mut ps = crate::project::ProjectSettings::default();
        ps.pixel.set_format(crate::project::pixel::PixelFormat::FloatFull);
        let wk = Arc::new(crate::wide::Working::of(&ps).expect("float"));
        let fp = frame(vec![bg(&mut r), layer(vec![Item::Event(top)], Composite::SourceAlpha, 0.9, pip)]);
        let cpu = crate::wide::compose::compose(&fp, &mut Noise::default(), size[0], size[1], true, 2, &wk);
        let before = g.readbacks();
        let pic = g.compose_wide(&fp, &mut Noise::default(), size[0], size[1], true, 2, &wk).expect("composed on the GPU");
        let gpu = pic.wide_image().expect("a float frame").0;
        assert!(g.readbacks() - before >= 2, "the float event's film ran on the GPU");
        let (mut worst, mut far, mut n) = (0.0f32, 0usize, 0usize);
        for (a, b) in cpu.px.iter().zip(&gpu.px) {
            for (x, y) in a.iter().zip(b) {
                let d = (x - y).abs() / x.abs().max(1.0);
                worst = worst.max(d);
                far += (d > 2e-3) as usize;
                n += 1;
            }
        }
        println!("float project: largest difference {worst:.2e}, {far} of {n} channels over 2e-3");
        assert!(far * 1000 <= n, "{far} of {n} channels over 2e-3 (largest {worst})");
    }

    /// The grain is the CPU's: the same draws (seed, frame, pixel), so its pattern on the GPU (the grained picture less
    /// the clean one) follows the CPU's to float rounding, and moves with the frame.
    #[test]
    fn gpu_film_grain_is_the_cpus() {
        let Some(g) = gpu_or_skip("gpu_film_grain_is_the_cpus") else { return };
        let (w, h) = (192usize, 108usize);
        let input = scene(w, h);
        for (id, medium) in [("portra400", 1.0), ("trix400", 1.0), ("ektachromee100", 4.0)] {
            for size in [0.5, 1.0, 3.0] {
                let base = [("stock", stock(id)), ("medium", medium), ("grain_size", size), ("seed", 9.0), ("halation", 0.0)];
                let planes = |grain: f32, n: f32, gpu: bool| {
                    let mut v = base.to_vec();
                    v.push(("grain", grain));
                    let e = eval(&v, n);
                    let s = film::Settings::of(&e);
                    let p = film::prepare(&s).expect("a profile");
                    let fr = film::frame(&p, &s, &e, w, h, 2);
                    if gpu { g.film_planes(&p, &fr, &input).expect("on the GPU") } else { film::render(&input, w, h, &e, 2).expect("renders").0 }
                };
                let field = |gpu: bool, n: f32| {
                    let (a, b) = (planes(2.0, n, gpu), planes(0.0, n, gpu));
                    a.iter().flatten().zip(b.iter().flatten()).map(|(x, y)| x - y).collect::<Vec<f32>>()
                };
                let (c, gp, later) = (field(false, 5.0), field(true, 5.0), field(true, 6.0));
                let rms = (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt();
                let off = (c.iter().zip(&gp).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() / c.len() as f32).sqrt();
                let moved = (c.iter().zip(&later).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() / c.len() as f32).sqrt();
                println!("{id} grain size {size}: grain rms {rms:.4}, GPU-CPU rms {off:.2e}, next frame rms {moved:.4}");
                assert!(rms > 1e-3 && off < rms * 1e-3, "{id} size {size}: the grain differs ({off} against {rms})");
                assert!(moved > rms * 0.5, "{id} size {size}: the grain moves with the frame");
            }
        }
    }

    /// `cargo test --release -p milan-engine --lib gpu::film::tests::bench_film -- --ignored --nocapture`: ms per frame
    /// at 1920x1080 (Best) and 960x540 (Preview of a 1080p project), the four stocks of FILM_EMULATION.md section 7: the
    /// CPU (`film::apply`, all threads), the GPU's 8-bit FX (`Frame::film`: upload, the passes, waited for; then with the
    /// readback a render adds), and the planes a float project's piece hands over (`offload`, upload and readback).
    #[test]
    #[ignore]
    fn bench_film() {
        let g = super::super::test_gpu();
        match &g {
            Some(g) => println!("BENCH adapter adapter={}", g.name.replace(' ', "_")),
            None => println!("SKIPPED the GPU runs: no Vulkan graphics adapter"),
        }
        let all = std::thread::available_parallelism().map_or(4, |n| n.get());
        let median = |f: &mut dyn FnMut()| {
            f();
            f();
            let mut t: Vec<f64> = (0..15)
                .map(|_| {
                    let at = Instant::now();
                    f();
                    at.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            t.sort_by(f64::total_cmp);
            t[7]
        };
        for (w, h, size) in [(1920usize, 1080usize, "1080p"), (960, 540, "540p")] {
            let img = picture(w, h);
            let input = scene(w, h);
            for id in ["portra400", "vision250d", "ektachromee100", "trix400"] {
                let e = eval(&[("stock", stock(id))], 3.0);
                let cpu = median(&mut || {
                    let mut i = img.clone();
                    film::apply(&mut i, &e, all);
                    std::hint::black_box(i);
                });
                println!("BENCH film size={size} stock={id} path=cpu ms={cpu:.2}");
                let Some(g) = &g else { continue };
                let gpu = median(&mut || {
                    let enc = g.device.create_command_encoder(&Default::default());
                    let mut f = Frame {
                        g,
                        enc,
                        w: w as u32,
                        h: h as u32,
                        spare: Vec::new(),
                        written: Vec::new(),
                        planes: Vec::new(),
                        bilinear: true,
                        k: all,
                    };
                    let t = f.upload(&img).expect("uploaded");
                    let out = f.film(&t, &e);
                    let enc = std::mem::replace(&mut f.enc, g.device.create_command_encoder(&Default::default()));
                    g.queue.submit([enc.finish()]);
                    g.device.poll(wgpu::Maintain::Wait);
                    f.give(t);
                    f.give(out);
                    f.done();
                });
                let gpu_rb = median(&mut || {
                    std::hint::black_box(gpu8(g, &img, &e));
                });
                let s = film::Settings::of(&e);
                let p = film::prepare(&s).expect("a profile");
                let fr = film::frame(&p, &s, &e, w, h, all);
                let planes = median(&mut || {
                    std::hint::black_box(g.film_planes(&p, &fr, &input).expect("on the GPU"));
                });
                println!("BENCH film size={size} stock={id} path=gpu ms={gpu:.2} ms_readback={gpu_rb:.2} ms_float_offload={planes:.2}");
            }
        }
    }
}
