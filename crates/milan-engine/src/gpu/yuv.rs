//! GPU upload: a picture decoded as planes (`engine/yuv.rs`) goes up as they are (1.5 or 2 bytes a pixel) into one
//! `R8Uint` texture, and `yuv.wgsl` converts each texel the draw reads, the RGBA its decoder would have given, bit for
//! bit (a preview's scaled 4:2:2 planes: what `YuvImage::to_rgba` gives, within a few in 255 of that RGBA). A source
//! drawn as it was decoded (no resampling, flicker filter or FX before the draw: the common case) is drawn straight from
//! its planes (`draw_planes`), so it never exists as RGBA on the GPU; any other step gets the planes converted into a
//! picture first (`upload_decoded`).
use super::{Frame, GpuCompositor, Tex, lock};
use crate::composite::Affine;
use crate::yuv::{Decoded, Sub, YuvImage};
use wgpu::util::DeviceExt;

/// Plane textures kept between frames for reuse, at most this many bytes.
const POOL_BYTES: usize = 64 << 20;

/// The passes reading planes: composite.wgsl's draw with yuv.wgsl's `texel`, and the conversion.
pub(super) struct Pipe {
    layout: wgpu::BindGroupLayout,
    draw: wgpu::RenderPipeline,
    convert: wgpu::RenderPipeline,
}

/// A picture's planes in an `R8Uint` texture: Y at the top left, U and V side by side under it.
pub(super) struct Planes {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    w: u32,
    rows: u32,
}

impl Pipe {
    pub(super) fn new(device: &wgpu::Device, math: &str) -> Pipe {
        let src = format!("{math}\n{}\n{}", include_str!("yuv.wgsl"), include_str!("composite.wgsl"));
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("yuv.wgsl"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let stage = wgpu::ShaderStages::FRAGMENT;
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: stage,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let buf = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: stage,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        // The composite passes' layout (dst, src, uniform, rows) and the planes' own uniform.
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("yuv"),
            entries: &[
                tex(0),
                tex(1),
                buf(2, wgpu::BufferBindingType::Uniform),
                buf(3, wgpu::BufferBindingType::Storage { read_only: true }),
                buf(4, wgpu::BufferBindingType::Uniform),
            ],
        });
        let pl =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let pipe = |fs: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState { format: super::FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        Pipe { draw: pipe("fs_draw"), convert: pipe("fs_yuv"), layout }
    }
}

impl GpuCompositor {
    /// A plane texture `w` x `rows` from the pool, or a new one.
    fn planes_tex(&self, w: u32, rows: u32) -> Planes {
        let mut pool = lock(&self.ppool);
        if let Some(i) = pool.iter().position(|p| (p.w, p.rows) == (w, rows)) {
            return pool.remove(i);
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("milan-planes"),
            size: wgpu::Extent3d { width: w, height: rows, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        Planes { tex, view, w, rows }
    }

    /// Plane textures back to the pool, the oldest dropped past `POOL_BYTES`.
    pub(super) fn give_planes(&self, ps: impl IntoIterator<Item = Planes>) {
        let mut pool = lock(&self.ppool);
        pool.extend(ps);
        let mut bytes: usize = pool.iter().map(|p| p.w as usize * p.rows as usize).sum();
        while bytes > POOL_BYTES {
            let p = pool.remove(0);
            bytes -= p.w as usize * p.rows as usize;
        }
    }
}

impl Frame<'_> {
    /// A decoded picture as a texture: RGBA uploaded, planes uploaded and converted. None when the device cannot hold
    /// it.
    pub(super) fn upload_decoded(&mut self, d: &Decoded) -> Option<Tex> {
        match d {
            Decoded::Rgba(img) => self.upload(img),
            Decoded::Yuv(y) => {
                let Some((planes, k)) = self.planes_up(&y.img) else { return self.upload(&d.rgba()) };
                let [w, h] = y.img.size.map(|v| v as u32);
                Some(self.pass_planes(&self.g.yuv.convert, None, [w, h], planes, &[0; 20], &[], &k, None))
            }
        }
    }

    /// `draw_with` of the planes `img` (a source as decoded) through `m` at `alpha` onto `dst`, converted as the draw
    /// reads them.
    pub(super) fn draw_planes(&mut self, dst: Tex, img: &YuvImage, m: Affine, alpha: f32) -> Tex {
        let Some((p, rows)) = self.draw_params(img.size, [dst.w as usize, dst.h as usize], m, alpha, self.bilinear) else { return dst };
        let Some((planes, k)) = self.planes_up(img) else {
            let Some(t) = self.upload(&img.to_rgba(self.k)) else { return dst };
            let out = self.draw_with(dst, &t, m, alpha, self.bilinear);
            self.give(t);
            return out;
        };
        let rect = Some([p[0], p[1], p[2], p[3]]);
        let out = self.pass_planes(&self.g.yuv.draw, Some(&dst), [dst.w, dst.h], planes, &p, bytemuck::cast_slice(&rows), &k, rect);
        self.give(dst);
        out
    }

    /// `img`'s planes into a plane texture, kept until the frame is done (written from the CPU, the write lands before
    /// the frame's passes run), and the uniform `yuv.wgsl` reads them with. None when the device cannot hold them.
    fn planes_up(&mut self, img: &YuvImage) -> Option<(usize, [u32; 12])> {
        let [w, h] = img.size.map(|v| v as u32);
        let [cw, ch] = img.yuv.chroma(w as usize, h as usize).map(|v| v as u32);
        // Y on top, U and V side by side below it: each plane addressed in two dimensions.
        let (tw, rows) = (w.max(2 * cw), h + ch);
        if w == 0 || h == 0 || tw.max(rows) > self.g.max || img.data.len() != img.yuv.len(w as usize, h as usize) {
            return None;
        }
        let g = self.g;
        let _step = lock(&g.record);
        let p = g.planes_tex(tw, rows);
        let (luma, chroma) = img.data.split_at((w * h) as usize);
        let (us, vs) = chroma.split_at((cw * ch) as usize);
        for (data, x, y, pw, ph) in [(luma, 0, 0, w, h), (us, 0, h, cw, ch), (vs, cw, h, cw, ch)] {
            let at =
                wgpu::TexelCopyTextureInfo { texture: &p.tex, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All };
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pw), rows_per_image: None };
            g.queue.write_texture(at, data, layout, wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: 1 });
        }
        self.planes.push(p);
        let k = img.yuv.coefficients().map(|v| v as u32);
        let sy = (img.yuv.sub == Sub::S420) as u32;
        Some((self.planes.len() - 1, [w, h, cw, sy, k[0], k[1], k[2], k[3], k[4], k[5], 0, 0]))
    }

    /// One pass of `pipe` (composite.wgsl over yuv.wgsl) into a new `w` x `h` target, reading `dst` (None: nothing)
    /// and the planes `self.planes[planes]` with `uniform`, `data` and the planes' uniform `yuv`, changing only `rect`
    /// (`Frame::keep`).
    #[allow(clippy::too_many_arguments)] // a pass and its bindings
    fn pass_planes(
        &mut self,
        pipe: &wgpu::RenderPipeline,
        dst: Option<&Tex>,
        [w, h]: [u32; 2],
        planes: usize,
        uniform: &[u32],
        data: &[u32],
        yuv: &[u32; 12],
        rect: Option<[u32; 4]>,
    ) -> Tex {
        let g = self.g;
        let _step = lock(&g.record);
        let out = self.target(w, h);
        let buf = |contents: &[u32], usage| {
            g.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(contents), usage })
        };
        let (uniform, yuv) = (buf(uniform, wgpu::BufferUsages::UNIFORM), buf(yuv, wgpu::BufferUsages::UNIFORM));
        let data = (!data.is_empty()).then(|| buf(data, wgpu::BufferUsages::STORAGE));
        let bind = g.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &g.yuv.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&dst.unwrap_or(&g.none).view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.planes[planes].view) },
                wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: data.as_ref().unwrap_or(&g.no_rows).as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: yuv.as_entire_binding() },
            ],
        });
        {
            let (ops, scissor) = self.keep(&out, dst, rect);
            let at = wgpu::RenderPassColorAttachment { view: &out.view, resolve_target: None, ops };
            let mut rp = self.enc.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(at)], ..Default::default() });
            if let Some([x, y, w, h]) = scissor {
                rp.set_scissor_rect(x, y, w, h);
            }
            rp.set_pipeline(pipe);
            rp.set_bind_group(0, &bind, &[]);
            rp.draw(0..3, 0..1);
        }
        out
    }
}
