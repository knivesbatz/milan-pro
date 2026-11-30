// SPDX-License-Identifier: GPL-2.0-only
//
// Milan VHS, an OFX plug-in for NTSC composite and VHS tape emulation. Provenance: joncampbell123/composite-video-
// simulator (https://github.com/joncampbell123/composite-video-simulator, GPL-2.0) -> zhuker/ntsc
// (https://github.com/zhuker/ntsc, its Python rewrite, labelled Apache-2.0) -> JargeZ/ntscqt
// (https://github.com/JargeZ/ntscqt, a Qt application around that, labelled Apache-2.0) -> this Rust port by the Milan
// Pro contributors. Licensed under the GNU General Public License version 2 only; see LICENSE beside Cargo.toml. This
// program comes with ABSOLUTELY NO WARRANTY.

//! Milan VHS: ntscqt's NTSC composite / VHS emulation as one OpenFX filter, `org.milanpro.vhs` version 1.0, labelled
//! "VHS" in the grouping "Milan". It takes 8-bit and 32-bit float RGBA, premultiplied; every parameter of ntscqt, the
//! date stamp and the Seed are OFX parameters (`params`), read at the render time. Noise comes from the Seed and the
//! frame number, which is the OFX render time (OFX time counts frames), so any frame renders alone and the same in a
//! preview, a seek, a RAM preview, a prerender or a render (`vhs`).
//!
//! Written against the raw OFX C API with Milan Pro's declarations (`ofx`, MIT), as Milan Pro's own test plug-in
//! (`tools/ofx-test-plugin`) is. Bundled with Milan Pro and run in its plug-in host process, but a separate program:
//! README.md says why.
#![allow(clippy::missing_safety_doc)]
mod fft;
pub mod ntsc;
mod ntsc_ring;
pub mod ofx;
pub mod par;
pub mod params;
pub mod vhs;

use ofx::*;
use params::{Kind, PARAMS, Values};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicPtr, Ordering};
use vhs::Layout;

/// The OFX identifier; hosts store instances by it and the major version (Milan Pro: `ofx:org.milanpro.vhs@1`).
pub const IDENTIFIER: &CStr = c"org.milanpro.vhs";

static HOST: AtomicPtr<OfxHost> = AtomicPtr::new(std::ptr::null_mut());
static PROPS: AtomicPtr<OfxPropertySuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static EFFECT: AtomicPtr<OfxImageEffectSuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static PARAMS_SUITE: AtomicPtr<OfxParameterSuiteV1> = AtomicPtr::new(std::ptr::null_mut());

unsafe fn props() -> &'static OfxPropertySuiteV1 {
    unsafe { &*PROPS.load(Ordering::Acquire) }
}
unsafe fn effect() -> &'static OfxImageEffectSuiteV1 {
    unsafe { &*EFFECT.load(Ordering::Acquire) }
}
unsafe fn suite() -> &'static OfxParameterSuiteV1 {
    unsafe { &*PARAMS_SUITE.load(Ordering::Acquire) }
}

unsafe extern "C" fn set_host(h: *mut OfxHost) {
    HOST.store(h, Ordering::Release);
}

unsafe fn load() -> OfxStatus {
    let h = HOST.load(Ordering::Acquire);
    if h.is_null() {
        return kOfxStatErrMissingHostFeature;
    }
    let h = unsafe { &*h };
    let fetch = |n: &CStr| unsafe { (h.fetchSuite)(h.host, n.as_ptr(), 1) } as *mut c_void;
    PROPS.store(fetch(kOfxPropertySuite) as _, Ordering::Release);
    EFFECT.store(fetch(kOfxImageEffectSuite) as _, Ordering::Release);
    PARAMS_SUITE.store(fetch(kOfxParameterSuite) as _, Ordering::Release);
    if [PROPS.load(Ordering::Acquire) as *const c_void, EFFECT.load(Ordering::Acquire) as _, PARAMS_SUITE.load(Ordering::Acquire) as _]
        .iter()
        .any(|p| p.is_null())
    {
        return kOfxStatErrMissingHostFeature;
    }
    kOfxStatOK
}

/// A Rust string as a C string (names and labels never hold a NUL).
fn cs(s: &str) -> std::ffi::CString {
    std::ffi::CString::new(s).unwrap_or_default()
}

unsafe fn describe(fx: OfxImageEffectHandle) -> OfxStatus {
    unsafe {
        let mut p = std::ptr::null_mut();
        (effect().getPropertySet)(fx, &mut p);
        let ps = props();
        (ps.propSetString)(p, kOfxPropLabel.as_ptr(), 0, c"VHS".as_ptr());
        (ps.propSetString)(p, kOfxImageEffectPluginPropGrouping.as_ptr(), 0, c"Milan".as_ptr());
        (ps.propSetString)(
            p,
            kOfxPropPluginDescription.as_ptr(),
            0,
            c"NTSC composite and VHS tape (a Rust port of ntscqt): colour bleed, ringing, noise, head switching, edge wave and a date stamp\nMilan VHS 1.0, GPL-2.0-only, bundled with Milan Pro; its source is in the bundle's Contents\\Source folder."
                .as_ptr(),
        );
        (ps.propSetString)(p, kOfxImageEffectPropSupportedContexts.as_ptr(), 0, kOfxImageEffectContextFilter.as_ptr());
        (ps.propSetString)(p, kOfxImageEffectPropSupportedPixelDepths.as_ptr(), 0, kOfxBitDepthByte.as_ptr());
        (ps.propSetString)(p, kOfxImageEffectPropSupportedPixelDepths.as_ptr(), 1, kOfxBitDepthFloat.as_ptr());
        // The whole picture at once (its lines are filtered end to end), at one size in and out.
        (ps.propSetInt)(p, kOfxImageEffectPropSupportsTiles.as_ptr(), 0, 0);
        (ps.propSetInt)(p, kOfxImageEffectPropSupportsMultiResolution.as_ptr(), 0, 0);
        (ps.propSetInt)(p, kOfxImageEffectPropTemporalClipAccess.as_ptr(), 0, 0);
    }
    kOfxStatOK
}

/// Define parameter `name` of `kind` labelled `label` under group `parent` ("" for none); its properties.
unsafe fn define(fx: OfxImageEffectHandle, kind: &CStr, name: &str, label: &str, parent: &str) -> OfxPropertySetHandle {
    unsafe {
        let (mut set, mut p) = (std::ptr::null_mut(), std::ptr::null_mut());
        (effect().getParamSet)(fx, &mut set);
        (suite().paramDefine)(set, kind.as_ptr(), cs(name).as_ptr(), &mut p);
        if !p.is_null() {
            (props().propSetString)(p, kOfxPropLabel.as_ptr(), 0, cs(label).as_ptr());
            if !parent.is_empty() {
                (props().propSetString)(p, kOfxParamPropParent.as_ptr(), 0, cs(parent).as_ptr());
            }
        }
        p
    }
}

unsafe fn describe_in_context(fx: OfxImageEffectHandle) -> OfxStatus {
    unsafe {
        let ps = props();
        for clip in [kOfxImageEffectSimpleSourceClipName, kOfxImageEffectOutputClipName] {
            let mut p = std::ptr::null_mut();
            (effect().clipDefine)(fx, clip.as_ptr(), &mut p);
            (ps.propSetString)(p, kOfxImageEffectPropSupportedComponents.as_ptr(), 0, kOfxImageComponentRGBA.as_ptr());
            (ps.propSetInt)(p, kOfxImageEffectPropSupportsTiles.as_ptr(), 0, 0);
        }
        for &(name, label) in params::GROUPS {
            let p = define(fx, kOfxParamTypeGroup, name, label, "");
            if !p.is_null() {
                (ps.propSetInt)(p, kOfxParamPropGroupOpen.as_ptr(), 0, 1);
            }
        }
        for prm in PARAMS {
            let kind = match prm.kind {
                Kind::Double { .. } => kOfxParamTypeDouble,
                Kind::Int { .. } => kOfxParamTypeInteger,
                Kind::Bool(_) => kOfxParamTypeBoolean,
                Kind::Choice(..) => kOfxParamTypeChoice,
                Kind::Text(_) => kOfxParamTypeString,
            };
            let p = define(fx, kind, prm.key, prm.label, prm.group);
            if p.is_null() {
                return kOfxStatErrUnknown;
            }
            match prm.kind {
                Kind::Double { min, max, default } => {
                    (ps.propSetDouble)(p, kOfxParamPropDefault.as_ptr(), 0, default as f64);
                    for (k, v) in [(kOfxParamPropMin, min), (kOfxParamPropMax, max), (kOfxParamPropDisplayMin, min), (kOfxParamPropDisplayMax, max)] {
                        (ps.propSetDouble)(p, k.as_ptr(), 0, v as f64);
                    }
                }
                Kind::Int { min, max, default } => {
                    (ps.propSetInt)(p, kOfxParamPropDefault.as_ptr(), 0, default);
                    for (k, v) in [(kOfxParamPropMin, min), (kOfxParamPropMax, max), (kOfxParamPropDisplayMin, min), (kOfxParamPropDisplayMax, max)] {
                        (ps.propSetInt)(p, k.as_ptr(), 0, v);
                    }
                }
                Kind::Bool(on) => {
                    (ps.propSetInt)(p, kOfxParamPropDefault.as_ptr(), 0, on as c_int);
                }
                Kind::Choice(options, default) => {
                    for (i, o) in options.iter().enumerate() {
                        (ps.propSetString)(p, kOfxParamPropChoiceOption.as_ptr(), i as c_int, cs(o).as_ptr());
                    }
                    (ps.propSetInt)(p, kOfxParamPropDefault.as_ptr(), 0, default as c_int);
                }
                Kind::Text(default) => {
                    (ps.propSetString)(p, kOfxParamPropDefault.as_ptr(), 0, cs(default).as_ptr());
                }
            }
        }
    }
    kOfxStatOK
}

/// Every parameter's value at time `t`.
unsafe fn values_at(fx: OfxImageEffectHandle, t: f64) -> Values {
    let mut v = Values::default();
    unsafe {
        let mut set = std::ptr::null_mut();
        (effect().getParamSet)(fx, &mut set);
        for (n, prm) in PARAMS.iter().enumerate() {
            let mut h = std::ptr::null_mut();
            if (suite().paramGetHandle)(set, cs(prm.key).as_ptr(), &mut h, std::ptr::null_mut()) != kOfxStatOK || h.is_null() {
                continue;
            }
            match prm.kind {
                Kind::Double { .. } => {
                    let mut x = 0.0f64;
                    if (suite().paramGetValueAtTime)(h, t, &mut x as *mut f64) == kOfxStatOK {
                        v.nums[n] = x;
                    }
                }
                Kind::Text(_) => {
                    let mut s: *const c_char = std::ptr::null();
                    if (suite().paramGetValueAtTime)(h, t, &mut s as *mut *const c_char) == kOfxStatOK && !s.is_null() {
                        v.text = CStr::from_ptr(s).to_string_lossy().into_owned();
                    }
                }
                _ => {
                    let mut x: c_int = 0;
                    if (suite().paramGetValueAtTime)(h, t, &mut x as *mut c_int) == kOfxStatOK {
                        v.nums[n] = x as f64;
                    }
                }
            }
        }
    }
    v
}

/// One image of a clip at a time: its pixels, where its rows are, and its handle (released on drop).
struct Image {
    data: *mut u8,
    layout: Layout,
    float: bool,
    handle: OfxPropertySetHandle,
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe { (effect().clipReleaseImage)(self.handle) };
    }
}

impl Image {
    /// Clip `name`'s RGBA image at `t`, 8-bit or float; None when there is none or it is of another kind.
    unsafe fn of(fx: OfxImageEffectHandle, name: &CStr, t: f64) -> Option<Image> {
        unsafe {
            let (mut clip, mut img) = (std::ptr::null_mut(), std::ptr::null_mut());
            if (effect().clipGetHandle)(fx, name.as_ptr(), &mut clip, std::ptr::null_mut()) != kOfxStatOK
                || (effect().clipGetImage)(clip, t, std::ptr::null(), &mut img) != kOfxStatOK
                || img.is_null()
            {
                return None;
            }
            let ps = props();
            let (mut data, mut row, mut b) = (std::ptr::null_mut(), 0 as c_int, [0 as c_int; 4]);
            let (mut depth, mut comps) = (std::ptr::null_mut::<c_char>(), std::ptr::null_mut::<c_char>());
            (ps.propGetPointer)(img, kOfxImagePropData.as_ptr(), 0, &mut data);
            (ps.propGetInt)(img, kOfxImagePropRowBytes.as_ptr(), 0, &mut row);
            (ps.propGetIntN)(img, kOfxImagePropBounds.as_ptr(), 4, b.as_mut_ptr());
            (ps.propGetString)(img, kOfxImageEffectPropPixelDepth.as_ptr(), 0, &mut depth);
            (ps.propGetString)(img, kOfxImageEffectPropComponents.as_ptr(), 0, &mut comps);
            let image = Image { data: data as *mut u8, layout: Layout::packed(0, 0), float: false, handle: img };
            let ok = |p: *mut c_char, want: &CStr| !p.is_null() && CStr::from_ptr(p) == want;
            let float = ok(depth, kOfxBitDepthFloat);
            if data.is_null() || !(float || ok(depth, kOfxBitDepthByte)) || !ok(comps, kOfxImageComponentRGBA) {
                return None;
            }
            let (w, h) = ((b[2] - b[0]).max(0) as usize, (b[3] - b[1]).max(0) as usize);
            let px = if float { 16 } else { 4 };
            let stride = row.unsigned_abs() as usize;
            if stride % px != 0 || stride / px < w || (image.data as usize) % if float { 4 } else { 1 } != 0 {
                return None;
            }
            // OFX's data is the bottom-left pixel; rows go up by rowBytes (a negative rowBytes: down in memory).
            let mut image = image;
            let lay = Layout { w, h, stride: stride / px, bottom_up: row > 0 };
            if row < 0 && h > 0 {
                image.data = image.data.offset(row as isize * (h as isize - 1));
            }
            image.layout = lay;
            image.float = float;
            Some(image)
        }
    }

    /// The bytes the layout covers.
    fn bytes(&self) -> usize {
        self.layout.len() * if self.float { 16 } else { 4 }
    }
}

/// The frame at `inArgs`'s time through the emulation.
unsafe fn render(fx: OfxImageEffectHandle, args: OfxPropertySetHandle) -> OfxStatus {
    unsafe {
        let mut t = 0.0;
        (props().propGetDouble)(args, kOfxPropTime.as_ptr(), 0, &mut t);
        let (Some(src), Some(dst)) = (Image::of(fx, kOfxImageEffectSimpleSourceClipName, t), Image::of(fx, kOfxImageEffectOutputClipName, t)) else {
            return kOfxStatFailed;
        };
        let (a, b) = (src.layout, dst.layout);
        if a.w != b.w || a.h != b.h || src.float != dst.float {
            return kOfxStatErrFormat;
        }
        if a.is_empty() || b.is_empty() {
            return kOfxStatOK;
        }
        let values = values_at(fx, t);
        let frame = vhs::frame_at(t);
        if src.float {
            run::<[f32; 4]>(&src, &dst, &values, frame)
        } else {
            run::<[u8; 4]>(&src, &dst, &values, frame)
        }
        kOfxStatOK
    }
}

/// `src` through the emulation into `dst` (the same size, both of pixel type `P`).
unsafe fn run<P: vhs::Pixel>(src: &Image, dst: &Image, values: &Values, frame: i64) {
    let (a, b) = (src.layout, dst.layout);
    // A source that shares memory with the output is read from a copy.
    let (s0, d0) = (src.data as usize, dst.data as usize);
    let overlap = s0 < d0 + dst.bytes() && d0 < s0 + src.bytes();
    unsafe {
        let copy = overlap.then(|| std::slice::from_raw_parts(src.data as *const P, a.len()).to_vec());
        let s = match &copy {
            Some(c) => &c[..],
            None => std::slice::from_raw_parts(src.data as *const P, a.len()),
        };
        let d = std::slice::from_raw_parts_mut(dst.data as *mut P, b.len());
        vhs::apply(s, a, d, b, values, frame, par::threads());
    }
}

unsafe fn main_entry(action: *const c_char, handle: *const c_void, in_args: OfxPropertySetHandle, out_args: OfxPropertySetHandle) -> OfxStatus {
    let a = unsafe { CStr::from_ptr(action) };
    let fx = handle as OfxImageEffectHandle;
    unsafe {
        if a == kOfxActionLoad {
            load()
        } else if a == kOfxActionDescribe {
            describe(fx)
        } else if a == kOfxImageEffectActionDescribeInContext {
            describe_in_context(fx)
        } else if a == kOfxImageEffectActionGetClipPreferences && !out_args.is_null() {
            // New noise every frame, even on a still.
            (props().propSetInt)(out_args, kOfxImageEffectFrameVarying.as_ptr(), 0, 1);
            kOfxStatOK
        } else if a == kOfxImageEffectActionRender {
            render(fx, in_args)
        } else {
            kOfxStatReplyDefault
        }
    }
}

unsafe extern "C" fn entry(a: *const c_char, h: *const c_void, i: OfxPropertySetHandle, o: OfxPropertySetHandle) -> OfxStatus {
    unsafe { main_entry(a, h, i, o) }
}

struct Plugin(OfxPlugin);
// SAFETY: read-only; the pointers are to static strings.
unsafe impl Sync for Plugin {}

static PLUGIN: Plugin = Plugin(OfxPlugin {
    pluginApi: kOfxImageEffectPluginApi.as_ptr(),
    apiVersion: 1,
    pluginIdentifier: IDENTIFIER.as_ptr(),
    pluginVersionMajor: 1,
    pluginVersionMinor: 0,
    setHost: Some(set_host),
    mainEntry: Some(entry),
});

#[unsafe(no_mangle)]
pub extern "C" fn OfxGetNumberOfPlugins() -> c_int {
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn OfxGetPlugin(n: c_int) -> *const OfxPlugin {
    if n == 0 { &PLUGIN.0 } else { std::ptr::null() }
}
