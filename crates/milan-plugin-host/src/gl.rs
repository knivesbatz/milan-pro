//! OFX OpenGL render (ofxGPURender.h; declarations in `ofx.rs`): for a plug-in that says it needs OpenGL
//! (`kOfxImageEffectPropOpenGLRenderSupported` "needed"), this process makes an OpenGL context on a window that is never
//! shown, uploads the frame's inputs as textures when the plug-in asks (`clipLoadTexture`), renders into an output
//! texture bound as the framebuffer, and reads it back into the shared memory. A plug-in that can also render on the
//! CPU keeps rendering there (Milan's own path, exact at every depth).
//! Textures are `GL_TEXTURE_2D`, RGBA, bottom row first (as OFX images are), at the frame's depth unless the plug-in
//! asks for another: RGBA8, RGBA16, RGBA16F or RGBA32F.
#![allow(clippy::upper_case_acronyms)]
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::{LazyLock, Mutex};
use crate::colour::{f32_to_half, half_to_f32};
use crate::ofx::*;
use crate::proto::Depth;
use crate::suites::{Clip, Frame, NESTED, Props, V, lock};

type HDC = *mut c_void;
type HGLRC = *mut c_void;

const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_RGBA: u32 = 0x1908;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_UNSIGNED_SHORT: u32 = 0x1403;
const GL_FLOAT: u32 = 0x1406;
const GL_HALF_FLOAT: u32 = 0x140B;
const GL_RGBA8: i32 = 0x8058;
const GL_RGBA16: i32 = 0x805B;
const GL_RGBA16F: i32 = 0x881A;
const GL_RGBA32F: i32 = 0x8814;
const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
const GL_TEXTURE_WRAP_S: u32 = 0x2802;
const GL_TEXTURE_WRAP_T: u32 = 0x2803;
const GL_LINEAR: i32 = 0x2601;
const GL_CLAMP_TO_EDGE: i32 = 0x812F;
const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;
const GL_PACK_ALIGNMENT: u32 = 0x0D05;
const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;

#[repr(C)]
#[derive(Default)]
struct PixelFormat {
    size: u16,
    version: u16,
    flags: u32,
    pixel_type: u8,
    color_bits: u8,
    rgba_bits_shifts: [u8; 8],
    accum: [u8; 5],
    depth_bits: u8,
    stencil_bits: u8,
    aux_buffers: u8,
    layer_type: u8,
    reserved: u8,
    masks: [u32; 3],
}

#[link(name = "opengl32")]
unsafe extern "system" {
    fn wglCreateContext(dc: HDC) -> HGLRC;
    fn wglMakeCurrent(dc: HDC, rc: HGLRC) -> c_int;
    fn wglGetCurrentContext() -> HGLRC;
    fn wglGetProcAddress(name: *const c_char) -> *const c_void;
    fn glGenTextures(n: i32, out: *mut u32);
    fn glDeleteTextures(n: i32, t: *const u32);
    fn glBindTexture(target: u32, t: u32);
    fn glTexImage2D(target: u32, level: i32, internal: i32, w: i32, h: i32, border: i32, format: u32, ty: u32, data: *const c_void);
    fn glTexParameteri(target: u32, name: u32, v: i32);
    fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, data: *mut c_void);
    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    fn glPixelStorei(name: u32, v: i32);
    fn glFinish();
    fn glGetError() -> u32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn ChoosePixelFormat(dc: HDC, pfd: *const PixelFormat) -> c_int;
    fn SetPixelFormat(dc: HDC, format: c_int, pfd: *const PixelFormat) -> c_int;
}

/// The framebuffer-object entry points (OpenGL 3.0 / ARB_framebuffer_object), from the driver.
#[derive(Clone, Copy)]
struct Fbo {
    make: unsafe extern "system" fn(i32, *mut u32),
    del: unsafe extern "system" fn(i32, *const u32),
    bind: unsafe extern "system" fn(u32, u32),
    texture: unsafe extern "system" fn(u32, u32, u32, u32, i32),
    status: unsafe extern "system" fn(u32) -> u32,
}

/// The process's context (made on first use, on the thread that renders).
struct Context {
    dc: usize,
    rc: usize,
    fbo: Fbo,
}

static CONTEXT: Mutex<Option<Result<Context, String>>> = Mutex::new(None);

/// Make the context (once) and make it current here. Err says why OpenGL cannot be had.
pub fn current() -> Result<(), String> {
    let mut g = lock(&CONTEXT);
    let c = g.get_or_insert_with(make).as_ref().map_err(Clone::clone)?;
    // SAFETY: the DC and context were made by `make` and live as long as the process.
    if unsafe { wglGetCurrentContext() } != c.rc as HGLRC && unsafe { wglMakeCurrent(c.dc as HDC, c.rc as HGLRC) } == 0 {
        return Err("its OpenGL context could not be made current".into());
    }
    Ok(())
}

fn fbo() -> Option<Fbo> {
    lock(&CONTEXT).as_ref().and_then(|c| c.as_ref().ok()).map(|c| c.fbo)
}

fn make() -> Result<Context, String> {
    use windows_sys::Win32::Graphics::Gdi::GetDC;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    // A window only for its device context: off-screen, never shown, never activated.
    // SAFETY: plain Win32 calls with valid arguments.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            -32000,
            -32000,
            16,
            16,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err("no window for an OpenGL context".into());
    }
    let dc = unsafe { GetDC(hwnd) } as HDC;
    let pfd = PixelFormat {
        size: std::mem::size_of::<PixelFormat>() as u16,
        version: 1,
        flags: 0x4 | 0x20 | 0x1, // PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER
        color_bits: 32,
        ..Default::default()
    };
    // SAFETY: `dc` is the window's; `pfd` is a valid descriptor.
    let format = unsafe { ChoosePixelFormat(dc, &pfd) };
    if format == 0 || unsafe { SetPixelFormat(dc, format, &pfd) } == 0 {
        return Err("no OpenGL pixel format".into());
    }
    let rc = unsafe { wglCreateContext(dc) };
    if rc.is_null() || unsafe { wglMakeCurrent(dc, rc) } == 0 {
        return Err("no OpenGL context (graphics driver)".into());
    }
    let get = |n: &CStr| {
        // SAFETY: the context is current; a missing entry point is NULL (or 1, 2, 3, -1 on some drivers).
        let p = unsafe { wglGetProcAddress(n.as_ptr()) };
        (p as isize > 3 && p as isize != -1).then_some(p)
    };
    let (Some(make_fn), Some(del), Some(bind), Some(texture), Some(status)) = (
        get(c"glGenFramebuffers"),
        get(c"glDeleteFramebuffers"),
        get(c"glBindFramebuffer"),
        get(c"glFramebufferTexture2D"),
        get(c"glCheckFramebufferStatus"),
    ) else {
        return Err("the graphics driver has no OpenGL framebuffer objects".into());
    };
    // SAFETY: the driver's entry points of these signatures.
    let fbo = unsafe {
        Fbo {
            make: std::mem::transmute::<*const c_void, unsafe extern "system" fn(i32, *mut u32)>(make_fn),
            del: std::mem::transmute::<*const c_void, unsafe extern "system" fn(i32, *const u32)>(del),
            bind: std::mem::transmute::<*const c_void, unsafe extern "system" fn(u32, u32)>(bind),
            texture: std::mem::transmute::<*const c_void, unsafe extern "system" fn(u32, u32, u32, u32, i32)>(texture),
            status: std::mem::transmute::<*const c_void, unsafe extern "system" fn(u32) -> u32>(status),
        }
    };
    Ok(Context { dc: dc as usize, rc: rc as usize, fbo })
}

/// A depth's internal format and pixel type.
fn formats(d: Depth) -> (i32, u32) {
    match d {
        Depth::Byte => (GL_RGBA8, GL_UNSIGNED_BYTE),
        Depth::Short => (GL_RGBA16, GL_UNSIGNED_SHORT),
        Depth::Half => (GL_RGBA16F, GL_HALF_FLOAT),
        Depth::Float => (GL_RGBA32F, GL_FLOAT),
    }
}

fn depth_of(name: &str) -> Option<Depth> {
    [Depth::Byte, Depth::Short, Depth::Half, Depth::Float].into_iter().find(|d| d.ofx() == name)
}

/// A texture of `w` × `h` at depth `d` from `data` (bottom row first; NULL: undefined contents).
fn texture(w: u32, h: u32, d: Depth, data: *const u8) -> u32 {
    let (internal, ty) = formats(d);
    let mut t = 0;
    // SAFETY: the context is current; `data` is NULL or `w * h` pixels at `d`.
    unsafe {
        glGenTextures(1, &mut t);
        glBindTexture(GL_TEXTURE_2D, t);
        for (k, v) in [
            (GL_TEXTURE_MIN_FILTER, GL_LINEAR),
            (GL_TEXTURE_MAG_FILTER, GL_LINEAR),
            (GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE),
            (GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE),
        ] {
            glTexParameteri(GL_TEXTURE_2D, k, v);
        }
        glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
        glTexImage2D(GL_TEXTURE_2D, 0, internal, w as i32, h as i32, 0, GL_RGBA, ty, data as *const c_void);
        glBindTexture(GL_TEXTURE_2D, 0);
    }
    t
}

/// `n` RGBA pixels at depth `from` as depth `to`.
pub fn convert(px: &[u8], from: Depth, to: Depth) -> Vec<u8> {
    let n = px.len() / from.bpp() * 4;
    let get = |i: usize| -> f32 {
        match from {
            Depth::Byte => px[i] as f32 / 255.0,
            Depth::Short => u16::from_le_bytes([px[2 * i], px[2 * i + 1]]) as f32 / 65535.0,
            Depth::Half => half_to_f32(u16::from_le_bytes([px[2 * i], px[2 * i + 1]])),
            Depth::Float => f32::from_le_bytes([px[4 * i], px[4 * i + 1], px[4 * i + 2], px[4 * i + 3]]),
        }
    };
    let mut out = Vec::with_capacity(n * to.bpp() / 4);
    for i in 0..n {
        let v = get(i);
        match to {
            Depth::Byte => out.push((v.clamp(0.0, 1.0) * 255.0).round() as u8),
            Depth::Short => out.extend(((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_le_bytes()),
            Depth::Half => out.extend(f32_to_half(v).to_le_bytes()),
            Depth::Float => out.extend(v.to_le_bytes()),
        }
    }
    out
}

/// The output of a render in OpenGL: a texture bound as the framebuffer's colour, the viewport the frame.
pub struct Target {
    tex: u32,
    fbo: u32,
    f: Frame,
}

/// The output texture of the render under way (what `clipLoadTexture` on the Output clip gives).
static OUTPUT: Mutex<Option<u32>> = Mutex::new(None);

/// Textures handed to the plug-in: their property set, the texture and whether it is the output (kept by the host).
static LIVE: LazyLock<Mutex<HashMap<usize, (u32, bool)>>> = LazyLock::new(Default::default);

impl Target {
    /// Make the context current and bind a new output texture for frame `f` (cleared to transparent black).
    pub fn begin(f: &Frame) -> Result<Target, String> {
        current()?;
        let fbo_fns = fbo().ok_or("no OpenGL context")?;
        let zero = vec![0u8; f.w as usize * f.h as usize * f.depth.bpp()];
        let tex = texture(f.w, f.h, f.depth, zero.as_ptr());
        let mut fbo = 0;
        // SAFETY: the context is current; `tex` is a complete 2D texture.
        unsafe {
            (fbo_fns.make)(1, &mut fbo);
            (fbo_fns.bind)(GL_FRAMEBUFFER, fbo);
            (fbo_fns.texture)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, tex, 0);
            if (fbo_fns.status)(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE {
                (fbo_fns.bind)(GL_FRAMEBUFFER, 0);
                (fbo_fns.del)(1, &fbo);
                glDeleteTextures(1, &tex);
                return Err(format!("the graphics driver cannot render to a {} texture", f.depth.ofx()));
            }
            glViewport(0, 0, f.w as i32, f.h as i32);
            glGetError();
        }
        *lock(&OUTPUT) = Some(tex);
        Ok(Target { tex, fbo, f: *f })
    }

    /// Read the output back into the frame's output memory (when `keep`), and free the textures of the render.
    pub fn end(self, keep: bool) {
        let Some(fbo_fns) = fbo() else { return };
        let ty = formats(self.f.depth).1;
        // SAFETY: the context is current (this thread rendered); `dst` holds `w * h` pixels at the frame's depth.
        unsafe {
            glFinish();
            (fbo_fns.bind)(GL_FRAMEBUFFER, self.fbo);
            if keep {
                glPixelStorei(GL_PACK_ALIGNMENT, 1);
                glReadPixels(0, 0, self.f.w as i32, self.f.h as i32, GL_RGBA, ty, self.f.dst as *mut c_void);
            }
            (fbo_fns.bind)(GL_FRAMEBUFFER, 0);
            (fbo_fns.del)(1, &self.fbo);
            glDeleteTextures(1, &self.tex);
        }
        *lock(&OUTPUT) = None;
        // Textures the plug-in did not free.
        for (h, (t, out)) in lock(&LIVE).drain() {
            if !out {
                // SAFETY: an input texture made by `clip_load_texture`.
                unsafe { glDeleteTextures(1, &t) };
            }
            // SAFETY: made by Box::into_raw in `clip_load_texture`, removed from the live set just now.
            drop(unsafe { Box::from_raw(h as *mut Props) });
        }
    }
}

unsafe extern "C" fn clip_load_texture(
    c: OfxImageClipHandle,
    t: OfxTime,
    format: *const c_char,
    _region: *const OfxRectD,
    out: *mut OfxPropertySetHandle,
) -> OfxStatus {
    let Some(c) = (unsafe { (c as *const Clip).as_ref() }) else { return kOfxStatErrBadHandle };
    if out.is_null() {
        return kOfxStatErrBadHandle;
    }
    let f = c.frame();
    let output = c.name == "Output";
    let (tex, depth) = if output {
        let Some(tex) = *lock(&OUTPUT) else { return kOfxStatFailed };
        (tex, f.depth)
    } else {
        let mut data = f.data(&c.name);
        if !f.live || data == 0 {
            return kOfxStatFailed;
        }
        if c.name == "Source" && (t - f.time).abs() > 1e-6 {
            if let Some(p) = lock(&NESTED).as_mut().and_then(|n| n.frame(t)) {
                data = p as usize;
            }
        }
        // The depth asked for (the clip's own when none).
        let want = (!format.is_null()).then(|| unsafe { CStr::from_ptr(format) }.to_string_lossy().into_owned()).and_then(|s| depth_of(&s));
        let depth = want.unwrap_or(f.depth);
        let n = f.w as usize * f.h as usize * f.depth.bpp();
        let tex = if depth == f.depth {
            texture(f.w, f.h, depth, data as *const u8)
        } else {
            // SAFETY: an input of the frame, inside the mapping.
            let px = convert(unsafe { std::slice::from_raw_parts(data as *const u8, n) }, f.depth, depth);
            texture(f.w, f.h, depth, px.as_ptr())
        };
        (tex, depth)
    };
    let p = Box::new(Props::default());
    p.s(kOfxPropType, kOfxTypeImage);
    p.i(kOfxImageEffectPropOpenGLTextureIndex, tex as c_int);
    p.i(kOfxImageEffectPropOpenGLTextureTarget, GL_TEXTURE_2D as c_int);
    p.st(kOfxImageEffectPropPixelDepth, depth.ofx());
    p.s(kOfxImageEffectPropComponents, kOfxImageComponentRGBA);
    p.s(kOfxImageEffectPropPreMultiplication, kOfxImagePreMultiplied);
    p.d(kOfxImageEffectPropRenderScale, &[f.scale, f.scale]);
    p.d(kOfxImagePropPixelAspectRatio, &[f.par]);
    p.set(kOfxImagePropBounds, V::I(vec![0, 0, f.w as c_int, f.h as c_int]));
    p.set(kOfxImagePropRegionOfDefinition, V::I(vec![0, 0, f.w as c_int, f.h as c_int]));
    p.i(kOfxImagePropRowBytes, (f.w as usize * depth.bpp()) as c_int);
    p.s(kOfxImagePropField, kOfxImageFieldNone);
    p.st(kOfxImagePropUniqueIdentifier, &format!("milan-gl-{tex}-{t}"));
    let raw = Box::into_raw(p);
    lock(&LIVE).insert(raw as usize, (tex, output));
    unsafe { *out = raw as OfxPropertySetHandle };
    kOfxStatOK
}

unsafe extern "C" fn clip_free_texture(h: OfxPropertySetHandle) -> OfxStatus {
    let Some((t, output)) = lock(&LIVE).remove(&(h as usize)) else { return kOfxStatErrBadHandle };
    if !output {
        // SAFETY: an input texture made by `clip_load_texture`, on the rendering thread.
        unsafe { glDeleteTextures(1, &t) };
    }
    // SAFETY: made by Box::into_raw in `clip_load_texture` and removed from the live set just now.
    drop(unsafe { Box::from_raw(h as *mut Props) });
    kOfxStatOK
}

unsafe extern "C" fn flush_resources() -> OfxStatus {
    // Nothing is cached between renders.
    kOfxStatReplyDefault
}

pub static SUITE: OfxImageEffectOpenGLRenderSuiteV1 =
    OfxImageEffectOpenGLRenderSuiteV1 { clipLoadTexture: clip_load_texture, clipFreeTexture: clip_free_texture, flushResources: flush_resources };

/// The plug-in (its descriptor `props`) renders only with OpenGL.
pub fn needed(props: &Props) -> bool {
    props.s0(kOfxImageEffectPropOpenGLRenderSupported) == "needed"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Depth conversions keep values (within each depth's step) and clamp the integer ones.
    #[test]
    fn depths_convert() {
        let f: Vec<u8> = [0.25f32, 0.5, 1.5, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(convert(&f, Depth::Float, Depth::Byte), [64, 128, 255, 255]);
        let s = convert(&f, Depth::Float, Depth::Short);
        assert_eq!(u16::from_le_bytes([s[2], s[3]]), 32768);
        let h = convert(&f, Depth::Float, Depth::Half);
        assert_eq!(convert(&h, Depth::Half, Depth::Float), f, "quarters, halves and 1.5 are exact in half floats");
        assert_eq!(depth_of("OfxBitDepthHalf"), Some(Depth::Half));
    }
}
