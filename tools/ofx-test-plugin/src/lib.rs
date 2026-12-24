//! Test plug-ins for Milan Pro's OFX host, written against the raw C API as a C plug-in would be:
//! 0 "Test Invert" (8-bit and float, rows split with the multithread suite), 1 "Test Gain" (a double parameter read at
//! the render time), 2 "Test Crash" (an access violation in render), 3 "Test Hang" (render never returns),
//! 4 "Test Dissolve" (Transition context), 5 "Test Solid" (Generator context, 16-bit only), 6 "Test Params" (a gain
//! that edits its own parameters: a starting seed, a linked value, a hidden parameter, push buttons, choice options
//! changed at run time, a value set while rendering, and an error message with printf arguments), 7 "Test Previous"
//! (temporal: its Source one frame earlier), 8 "Test Average" (temporal: the mean of its Source at t-2..t+2, which it
//! asks for in its frames needed action), 9 "Test Gain Ahead" (its gain read five frames later with
//! paramGetValueAtTime), 10 "Test Crosshair" (an overlay drawn with the OFX 1.5 draw suite: a crosshair at its Center
//! parameter, dragged with the pen), 11 "Test Curves" (a parametric parameter of three curves, R, G and B, applied to
//! the picture and drawn over a background of its own, and a Level parameter with its own interact: a bar dragged with
//! the pen, nudged with the arrow keys, which crashes on purpose on the X key), 12 "Test Colour" (OFX 1.5 colour
//! management), 13 "Test OpenGL" (renders only with OpenGL: an invert through the OpenGL render suite's textures).
#![allow(non_upper_case_globals, clippy::missing_safety_doc)]
#[path = "../../../crates/milan-plugin-host/src/ofx.rs"]
mod ofx;

use ofx::*;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::atomic::{AtomicPtr, Ordering};

static HOST: AtomicPtr<OfxHost> = AtomicPtr::new(std::ptr::null_mut());
static PROPS: AtomicPtr<OfxPropertySuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static EFFECT: AtomicPtr<OfxImageEffectSuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static PARAMS: AtomicPtr<OfxParameterSuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static THREADS: AtomicPtr<OfxMultiThreadSuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static DRAW: AtomicPtr<OfxDrawSuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static INTERACT: AtomicPtr<OfxInteractSuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static PARAMETRIC: AtomicPtr<OfxParametricParameterSuiteV1> = AtomicPtr::new(std::ptr::null_mut());
static GL: AtomicPtr<OfxImageEffectOpenGLRenderSuiteV1> = AtomicPtr::new(std::ptr::null_mut());
/// "Test OpenGL": its context attached and not yet detached (instances).
static GL_ATTACHED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

unsafe fn props() -> &'static OfxPropertySuiteV1 {
    unsafe { &*PROPS.load(Ordering::Acquire) }
}
unsafe fn effect() -> &'static OfxImageEffectSuiteV1 {
    unsafe { &*EFFECT.load(Ordering::Acquire) }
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
    PARAMS.store(fetch(kOfxParameterSuite) as _, Ordering::Release);
    THREADS.store(fetch(kOfxMultiThreadSuite) as _, Ordering::Release);
    DRAW.store(fetch(kOfxDrawSuite) as _, Ordering::Release);
    INTERACT.store(fetch(kOfxInteractSuite) as _, Ordering::Release);
    PARAMETRIC.store(fetch(kOfxParametricParameterSuite) as _, Ordering::Release);
    GL.store(fetch(kOfxOpenGLRenderSuite) as _, Ordering::Release);
    if PROPS.load(Ordering::Acquire).is_null() || EFFECT.load(Ordering::Acquire).is_null() || PARAMS.load(Ordering::Acquire).is_null() {
        return kOfxStatErrMissingHostFeature;
    }
    kOfxStatOK
}

const LABELS: [&CStr; 14] = [
    c"Test Invert",
    c"Test Gain",
    c"Test Crash",
    c"Test Hang",
    c"Test Dissolve",
    c"Test Solid",
    c"Test Params",
    c"Test Previous",
    c"Test Average",
    c"Test Gain Ahead",
    c"Test Crosshair",
    c"Test Curves",
    c"Test Colour",
    c"Test OpenGL",
];
const DISSOLVE: usize = 4;
const SOLID: usize = 5;
const PARAMS_FX: usize = 6;
const PREVIOUS: usize = 7;
const AVERAGE: usize = 8;
const GAIN_AHEAD: usize = 9;
const CROSSHAIR: usize = 10;
const CURVES: usize = 11;
/// OFX 1.5 colour management (Core): it asks for ACEScct and passes its Source through only when it gets ACEScct
/// (black otherwise), its output in the same colourspace (it answers the output colourspace action by default).
const COLOUR: usize = 12;
/// ofxGPURender.h: it renders only with OpenGL ("needed"): the render fails unless OpenGL is enabled and its context
/// attached; it reads its Source texture, inverts it and writes the output texture.
const OPENGL: usize = 13;

unsafe fn params() -> &'static OfxParameterSuiteV1 {
    unsafe { &*PARAMS.load(Ordering::Acquire) }
}

/// Parameter `name` of `fx` and its properties.
unsafe fn param(fx: OfxImageEffectHandle, name: &CStr) -> (OfxParamHandle, OfxPropertySetHandle) {
    unsafe {
        let (mut set, mut h, mut p) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        (effect().getParamSet)(fx, &mut set);
        (params().paramGetHandle)(set, name.as_ptr(), &mut h, &mut p);
        (h, p)
    }
}

unsafe fn get_d(fx: OfxImageEffectHandle, name: &CStr) -> f64 {
    let mut v = 0.0f64;
    unsafe { (params().paramGetValue)(param(fx, name).0, &mut v as *mut f64) };
    v
}

unsafe fn get_i(fx: OfxImageEffectHandle, name: &CStr) -> c_int {
    let mut v: c_int = 0;
    unsafe { (params().paramGetValue)(param(fx, name).0, &mut v as *mut c_int) };
    v
}

/// Define parameter `name` of `kind` under group "grp"; its properties.
unsafe fn define(fx: OfxImageEffectHandle, kind: &CStr, name: &CStr, label: &CStr, parent: bool) -> OfxPropertySetHandle {
    unsafe {
        let (mut set, mut p) = (std::ptr::null_mut(), std::ptr::null_mut());
        (effect().getParamSet)(fx, &mut set);
        (params().paramDefine)(set, kind.as_ptr(), name.as_ptr(), &mut p);
        (props().propSetString)(p, kOfxPropLabel.as_ptr(), 0, label.as_ptr());
        if parent {
            (props().propSetString)(p, kOfxParamPropParent.as_ptr(), 0, c"grp".as_ptr());
        }
        p
    }
}

/// "Test Params": Extra shows only in Advanced mode.
unsafe fn sync_params(fx: OfxImageEffectHandle) {
    unsafe {
        let hidden = (get_i(fx, c"mode") != 1) as c_int;
        (props().propSetInt)(param(fx, c"extra").1, kOfxParamPropSecret.as_ptr(), 0, hidden);
    }
}

unsafe fn create_instance(which: usize, fx: OfxImageEffectHandle) -> OfxStatus {
    if which == PARAMS_FX {
        unsafe {
            // A new instance gets a seed, as a plug-in with a random grain seed does.
            if get_i(fx, c"seed") == 0 {
                (params().paramSetValue)(param(fx, c"seed").0, 123_456_789 as c_int);
            }
            sync_params(fx);
        }
    }
    kOfxStatOK
}

unsafe fn instance_changed(which: usize, fx: OfxImageEffectHandle, args: OfxPropertySetHandle) -> OfxStatus {
    if which == CURVES {
        return unsafe { curves_changed(fx, args) };
    }
    if which != PARAMS_FX {
        return kOfxStatReplyDefault;
    }
    unsafe {
        let (mut name, mut reason) = (std::ptr::null_mut(), std::ptr::null_mut());
        (props().propGetString)(args, kOfxPropName.as_ptr(), 0, &mut name);
        (props().propGetString)(args, kOfxPropChangeReason.as_ptr(), 0, &mut reason);
        if name.is_null() || reason.is_null() || CStr::from_ptr(reason) == kOfxChangePluginEdited {
            return kOfxStatReplyDefault;
        }
        let messages = (*HOST.load(Ordering::Acquire)).fetchSuite;
        let messages = messages((*HOST.load(Ordering::Acquire)).host, kOfxMessageSuite.as_ptr(), 1) as *const OfxMessageSuiteV1;
        match CStr::from_ptr(name).to_bytes() {
            b"mode" => sync_params(fx),
            b"amount" => {
                (params().paramSetValue)(param(fx, c"linked").0, get_d(fx, c"amount") * 2.0);
            }
            b"bump" => {
                let v = get_d(fx, c"amount") + 1.0;
                (params().paramSetValue)(param(fx, c"amount").0, v);
                ((*messages).message)(fx, kOfxMessageMessage.as_ptr(), c"bump".as_ptr(), c"%s to %d".as_ptr(), c"bumped".as_ptr(), v as c_int);
            }
            b"refresh" => {
                let (h, p) = param(fx, c"list");
                (props().propReset)(p, kOfxParamPropChoiceOption.as_ptr());
                let options = [c"One".as_ptr(), c"Two".as_ptr(), c"Three".as_ptr()];
                (props().propSetStringN)(p, kOfxParamPropChoiceOption.as_ptr(), 3, options.as_ptr());
                (props().propSetString)(p, kOfxPropLabel.as_ptr(), 0, c"List (3)".as_ptr());
                (props().propSetInt)(param(fx, c"note").1, kOfxParamPropEnabled.as_ptr(), 0, 0);
                (params().paramSetValue)(h, 2 as c_int);
            }
            b"broken" => {
                ((*messages).message)(fx, kOfxMessageError.as_ptr(), c"broken".as_ptr(), c"%s".as_ptr(), c"Could not do that.".as_ptr());
                return kOfxStatFailed;
            }
            _ => return kOfxStatReplyDefault,
        }
    }
    kOfxStatOK
}

unsafe fn describe(which: usize, fx: OfxImageEffectHandle) -> OfxStatus {
    unsafe {
        let mut p = std::ptr::null_mut();
        (effect().getPropertySet)(fx, &mut p);
        (props().propSetString)(p, kOfxPropLabel.as_ptr(), 0, LABELS[which].as_ptr());
        (props().propSetString)(p, kOfxImageEffectPluginPropGrouping.as_ptr(), 0, c"Milan Test".as_ptr());
        (props().propSetString)(p, kOfxPropPluginDescription.as_ptr(), 0, c"A test plug-in".as_ptr());
        let context = match which {
            DISSOLVE => kOfxImageEffectContextTransition,
            SOLID => kOfxImageEffectContextGenerator,
            _ => kOfxImageEffectContextFilter,
        };
        (props().propSetString)(p, kOfxImageEffectPropSupportedContexts.as_ptr(), 0, context.as_ptr());
        if which == SOLID {
            (props().propSetString)(p, kOfxImageEffectPropSupportedPixelDepths.as_ptr(), 0, kOfxBitDepthShort.as_ptr());
        } else {
            (props().propSetString)(p, kOfxImageEffectPropSupportedPixelDepths.as_ptr(), 0, kOfxBitDepthByte.as_ptr());
            (props().propSetString)(p, kOfxImageEffectPropSupportedPixelDepths.as_ptr(), 1, kOfxBitDepthFloat.as_ptr());
        }
        if which == PREVIOUS || which == AVERAGE {
            (props().propSetInt)(p, kOfxImageEffectPropTemporalClipAccess.as_ptr(), 0, 1);
        }
        if which == CROSSHAIR {
            (props().propSetPointer)(p, kOfxImageEffectPluginPropOverlayInteractV2.as_ptr(), 0, overlay_main as *mut c_void);
        }
        if which == COLOUR {
            (props().propSetString)(p, kOfxImageEffectPropColourManagementStyle.as_ptr(), 0, c"OfxImageEffectColourManagementCore".as_ptr());
            (props().propSetString)(p, kOfxImageEffectPropColourManagementAvailableConfigs.as_ptr(), 0, c"ofx-native-v1.5_aces-v1.3_ocio-v2.3".as_ptr());
        }
        if which == OPENGL {
            (props().propSetString)(p, kOfxImageEffectPropOpenGLRenderSupported.as_ptr(), 0, c"needed".as_ptr());
        }
    }
    kOfxStatOK
}

// ---- "Test OpenGL"

#[link(name = "opengl32")]
unsafe extern "system" {
    fn glBindTexture(target: c_uint, t: c_uint);
    fn glGetTexImage(target: c_uint, level: c_int, format: c_uint, ty: c_uint, data: *mut c_void);
    fn glTexSubImage2D(target: c_uint, level: c_int, x: c_int, y: c_int, w: c_int, h: c_int, format: c_uint, ty: c_uint, data: *const c_void);
    fn glPixelStorei(name: c_uint, v: c_int);
}

/// Texture `name`'s (index, target, bytes per pixel, float, width, height) from its property set.
unsafe fn texture_of(h: OfxPropertySetHandle) -> (c_uint, c_uint, usize, bool, usize, usize) {
    unsafe {
        let (mut index, mut target, mut depth) = (0, 0, std::ptr::null_mut::<c_char>());
        (props().propGetInt)(h, kOfxImageEffectPropOpenGLTextureIndex.as_ptr(), 0, &mut index);
        (props().propGetInt)(h, kOfxImageEffectPropOpenGLTextureTarget.as_ptr(), 0, &mut target);
        (props().propGetString)(h, kOfxImageEffectPropPixelDepth.as_ptr(), 0, &mut depth);
        let mut b = [0 as c_int; 4];
        for (i, v) in b.iter_mut().enumerate() {
            (props().propGetInt)(h, kOfxImagePropBounds.as_ptr(), i as c_int, v);
        }
        let float = !depth.is_null() && CStr::from_ptr(depth) == kOfxBitDepthFloat;
        (index as c_uint, target as c_uint, if float { 16 } else { 4 }, float, (b[2] - b[0]) as usize, (b[3] - b[1]) as usize)
    }
}

unsafe fn gl_invert(fx: OfxImageEffectHandle, t: f64, args: OfxPropertySetHandle) -> OfxStatus {
    const RGBA: c_uint = 0x1908;
    unsafe {
        let mut enabled = 0;
        (props().propGetInt)(args, kOfxImageEffectPropOpenGLEnabled.as_ptr(), 0, &mut enabled);
        let gl = GL.load(Ordering::Acquire);
        if enabled != 1 || gl.is_null() || GL_ATTACHED.load(Ordering::Acquire) < 1 {
            return kOfxStatFailed;
        }
        let gl = &*gl;
        let clip = |name: &CStr| {
            let mut c = std::ptr::null_mut();
            (effect().clipGetHandle)(fx, name.as_ptr(), &mut c, std::ptr::null_mut());
            c
        };
        let (mut src, mut dst) = (std::ptr::null_mut(), std::ptr::null_mut());
        if (gl.clipLoadTexture)(clip(kOfxImageEffectSimpleSourceClipName), t, std::ptr::null(), std::ptr::null(), &mut src) != kOfxStatOK {
            return kOfxStatFailed;
        }
        if (gl.clipLoadTexture)(clip(kOfxImageEffectOutputClipName), t, std::ptr::null(), std::ptr::null(), &mut dst) != kOfxStatOK {
            (gl.clipFreeTexture)(src);
            return kOfxStatFailed;
        }
        let (s, d) = (texture_of(src), texture_of(dst));
        let ok = (s.2, s.4, s.5) == (d.2, d.4, d.5);
        if ok {
            let ty = if s.3 { 0x1406 } else { 0x1401 }; // GL_FLOAT, GL_UNSIGNED_BYTE
            let mut px = vec![0u8; s.4 * s.5 * s.2];
            glPixelStorei(0x0D05, 1); // GL_PACK_ALIGNMENT
            glPixelStorei(0x0CF5, 1); // GL_UNPACK_ALIGNMENT
            glBindTexture(s.1, s.0);
            glGetTexImage(s.1, 0, RGBA, ty, px.as_mut_ptr() as *mut c_void);
            // Premultiplied: the colour becomes alpha minus itself.
            if s.3 {
                for p in px.chunks_exact_mut(16) {
                    let v: Vec<f32> = p.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                    for c in 0..3 {
                        p[c * 4..c * 4 + 4].copy_from_slice(&(v[3] - v[c]).to_le_bytes());
                    }
                }
            } else {
                for p in px.chunks_exact_mut(4) {
                    for c in 0..3 {
                        p[c] = p[3].saturating_sub(p[c]);
                    }
                }
            }
            glBindTexture(d.1, d.0);
            glTexSubImage2D(d.1, 0, 0, 0, d.4 as c_int, d.5 as c_int, RGBA, ty, px.as_ptr() as *const c_void);
            glBindTexture(d.1, 0);
        }
        (gl.clipFreeTexture)(src);
        (gl.clipFreeTexture)(dst);
        if ok { kOfxStatOK } else { kOfxStatErrFormat }
    }
}

// ---- "Test Crosshair": its overlay (OFX 1.5 draw suite)

/// A pen drag on the crosshair is under way.
static DRAGGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The canonical frame size (the project size Milan gives the instance).
unsafe fn frame_size(fx: OfxImageEffectHandle) -> (f64, f64) {
    unsafe {
        let mut p = std::ptr::null_mut();
        (effect().getPropertySet)(fx, &mut p);
        let mut s = [0.0f64; 2];
        (props().propGetDoubleN)(p, kOfxImageEffectPropProjectSize.as_ptr(), 2, s.as_mut_ptr());
        (s[0].max(1.0), s[1].max(1.0))
    }
}

/// The Center parameter (0..1 of the frame, origin bottom left).
unsafe fn centre(fx: OfxImageEffectHandle) -> (f64, f64) {
    let (mut x, mut y) = (0.5f64, 0.5f64);
    unsafe { (params().paramGetValue)(param(fx, c"center").0, &mut x as *mut f64, &mut y as *mut f64) };
    (x, y)
}

unsafe extern "C" fn overlay_main(action: *const c_char, _h: *const c_void, args: OfxPropertySetHandle, _o: OfxPropertySetHandle) -> OfxStatus {
    unsafe {
        let a = CStr::from_ptr(action);
        if a == kOfxActionDescribe || a == kOfxActionCreateInstance || a == kOfxActionDestroyInstance {
            return kOfxStatOK;
        }
        let mut fx = std::ptr::null_mut();
        (props().propGetPointer)(args, kOfxPropEffectInstance.as_ptr(), 0, &mut fx);
        let fx = fx as OfxImageEffectHandle;
        let mut px = [1.0f64; 2];
        (props().propGetDoubleN)(args, kOfxInteractPropPixelScale.as_ptr(), 2, px.as_mut_ptr());
        let (w, h) = frame_size(fx);
        let (cx, cy) = centre(fx);
        let (x, y) = (cx * w, cy * h);
        if a == kOfxInteractActionDraw {
            let draw = DRAW.load(Ordering::Acquire);
            if draw.is_null() {
                return kOfxStatReplyDefault;
            }
            let d = &*draw;
            let mut ctx = std::ptr::null_mut();
            (props().propGetPointer)(args, kOfxInteractPropDrawContext.as_ptr(), 0, &mut ctx);
            let colour = if DRAGGING.load(Ordering::Relaxed) { kOfxStandardColourOverlayActive } else { kOfxStandardColourOverlayDeselected };
            let mut c = OfxRGBAColourF::default();
            (d.getColour)(ctx, colour, &mut c);
            (d.setColour)(ctx, &c);
            (d.setLineWidth)(ctx, 2.0);
            let r = (20.0 * px[0], 20.0 * px[1]);
            let lines = [OfxPointD { x: x - r.0, y }, OfxPointD { x: x + r.0, y }, OfxPointD { x, y: y - r.1 }, OfxPointD { x, y: y + r.1 }];
            (d.draw)(ctx, kOfxDrawPrimitiveLines, lines.as_ptr(), 4);
            let ring = [OfxPointD { x: x - r.0 / 2.0, y: y - r.1 / 2.0 }, OfxPointD { x: x + r.0 / 2.0, y: y + r.1 / 2.0 }];
            (d.draw)(ctx, kOfxDrawPrimitiveEllipse, ring.as_ptr(), 2);
            let at = OfxPointD { x: x + r.0 * 1.2, y: y + r.1 * 1.2 };
            (d.drawText)(ctx, c"Center".as_ptr(), &at, kOfxDrawTextAlignmentLeft | kOfxDrawTextAlignmentBottom);
            return kOfxStatOK;
        }
        let mut pen = [0.0f64; 2];
        (props().propGetDoubleN)(args, kOfxInteractPropPenPosition.as_ptr(), 2, pen.as_mut_ptr());
        let near = ((pen[0] - x) / px[0]).hypot((pen[1] - y) / px[1]) <= 12.0;
        let set = |fx| (params().paramSetValue)(param(fx, c"center").0, (pen[0] / w).clamp(0.0, 1.0), (pen[1] / h).clamp(0.0, 1.0));
        if a == kOfxInteractActionPenDown && near {
            DRAGGING.store(true, Ordering::Relaxed);
            return kOfxStatOK;
        }
        if (a == kOfxInteractActionPenMotion || a == kOfxInteractActionPenUp) && DRAGGING.load(Ordering::Relaxed) {
            set(fx);
            if a == kOfxInteractActionPenUp {
                DRAGGING.store(false, Ordering::Relaxed);
            }
            return kOfxStatOK;
        }
        kOfxStatReplyDefault
    }
}

// ---- "Test Curves": a parametric parameter and a parameter interact

unsafe fn parametric() -> &'static OfxParametricParameterSuiteV1 {
    unsafe { &*PARAMETRIC.load(Ordering::Acquire) }
}

/// The curves' defaults: R straight, G lifted in the middle, B inverted.
const DEFAULT_CURVES: [&[(f64, f64)]; 3] = [&[(0.0, 0.0), (1.0, 1.0)], &[(0.0, 0.0), (0.5, 0.7), (1.0, 1.0)], &[(0.0, 1.0), (1.0, 0.0)]];

unsafe fn curves_params(fx: OfxImageEffectHandle) {
    unsafe {
        let p = define(fx, kOfxParamTypeParametric, c"curve", c"Curves", false);
        (props().propSetInt)(p, kOfxParamPropParametricDimension.as_ptr(), 0, 3);
        for (i, l) in [c"Red", c"Green", c"Blue"].into_iter().enumerate() {
            (props().propSetString)(p, kOfxParamPropDimensionLabel.as_ptr(), i as c_int, l.as_ptr());
        }
        let colours = [1.0, 0.3, 0.3, 0.3, 0.9, 0.3, 0.35, 0.55, 1.0];
        (props().propSetDoubleN)(p, kOfxParamPropParametricUIColour.as_ptr(), 9, colours.as_ptr());
        (props().propSetDoubleN)(p, kOfxParamPropParametricRange.as_ptr(), 2, [0.0, 1.0].as_ptr());
        (props().propSetPointer)(p, kOfxParamPropParametricInteractBackground.as_ptr(), 0, curve_background as *mut c_void);
        (props().propSetString)(p, kOfxParamPropHint.as_ptr(), 0, c"Output per input, for each colour".as_ptr());
        // The defaults go in through the parametric suite on the descriptor, as OFX plug-ins set them.
        let (h, _) = param(fx, c"curve");
        for (k, pts) in DEFAULT_CURVES.iter().enumerate() {
            for &(x, y) in pts.iter() {
                (parametric().parametricParamAddControlPoint)(h, k as c_int, 0.0, x, y, 0);
            }
        }
        let p = define(fx, kOfxParamTypeDouble, c"level", c"Level", false);
        (props().propSetDouble)(p, kOfxParamPropDefault.as_ptr(), 0, 1.0);
        (props().propSetDouble)(p, kOfxParamPropMin.as_ptr(), 0, 0.0);
        (props().propSetDouble)(p, kOfxParamPropMax.as_ptr(), 0, 1.0);
        (props().propSetPointer)(p, kOfxParamPropInteractV1.as_ptr(), 0, level_interact as *mut c_void);
        (props().propSetIntN)(p, kOfxParamPropInteractPreferedSize.as_ptr(), 2, [240, 40].as_ptr());
        (props().propSetIntN)(p, kOfxParamPropInteractMinimumSize.as_ptr(), 2, [80, 20].as_ptr());
        (props().propSetDouble)(p, kOfxParamPropInteractSizeAspect.as_ptr(), 0, 6.0);
        define(fx, kOfxParamTypePushButton, c"reset", c"Reset Curves", false);
        define(fx, kOfxParamTypePushButton, c"lift", c"Lift Red", false);
    }
}

/// Reset Curves: every curve back to its default (each way of removing points used once); Lift Red: red's first
/// point to 0.25.
unsafe fn curves_changed(fx: OfxImageEffectHandle, args: OfxPropertySetHandle) -> OfxStatus {
    unsafe {
        let mut name = std::ptr::null_mut();
        (props().propGetString)(args, kOfxPropName.as_ptr(), 0, &mut name);
        if name.is_null() {
            return kOfxStatReplyDefault;
        }
        let (h, _) = param(fx, c"curve");
        let s = parametric();
        match CStr::from_ptr(name).to_bytes() {
            b"reset" => {
                (s.parametricParamDeleteAllControlPoints)(h, 0);
                for k in 1..3 {
                    let mut n = 0;
                    (s.parametricParamGetNControlPoints)(h, k, 0.0, &mut n);
                    for i in (0..n).rev() {
                        (s.parametricParamDeleteControlPoint)(h, k, i);
                    }
                }
                for (k, pts) in DEFAULT_CURVES.iter().enumerate() {
                    for &(x, y) in pts.iter() {
                        (s.parametricParamAddControlPoint)(h, k as c_int, 0.0, x, y, 0);
                    }
                }
            }
            b"lift" => {
                let (mut x, mut y) = (0.0, 0.0);
                (s.parametricParamGetNthControlPoint)(h, 0, 0.0, 0, &mut x, &mut y);
                (s.parametricParamSetNthControlPoint)(h, 0, 0.0, 0, x, 0.25, 0);
            }
            _ => return kOfxStatReplyDefault,
        }
    }
    kOfxStatOK
}

/// Each colour through its curve at `t` (looked up in a table of 1025 samples), times Level.
unsafe fn curves_render(fx: OfxImageEffectHandle, t: f64) -> OfxStatus {
    unsafe {
        let (h, _) = param(fx, c"curve");
        let mut level = 1.0f64;
        (params().paramGetValueAtTime)(param(fx, c"level").0, t, &mut level as *mut f64);
        let lut: Vec<Vec<f64>> = (0..3)
            .map(|k| {
                (0..=1024)
                    .map(|i| {
                        let mut v = 0.0;
                        (parametric().parametricParamGetValue)(h, k, t, i as f64 / 1024.0, &mut v);
                        v
                    })
                    .collect()
            })
            .collect();
        let look = |k: usize, x: f64| {
            let f = x.clamp(0.0, 1.0) * 1024.0;
            let i = (f as usize).min(1023);
            let w = f - i as f64;
            lut[k][i] * (1.0 - w) + lut[k][i + 1] * w
        };
        let (Some(src), Some(dst)) = (image(fx, kOfxImageEffectSimpleSourceClipName, t), image(fx, kOfxImageEffectOutputClipName, t)) else {
            return kOfxStatFailed;
        };
        let ok = src.w == dst.w && src.h == dst.h && src.float == dst.float;
        if ok {
            for y in 0..src.h {
                for x in 0..src.w {
                    let at = |i: &Img| (i.data as isize + y as isize * i.row) as usize;
                    if src.float {
                        let (sp, dp) = ((at(&src) as *const f32).add(x * 4), (at(&dst) as *mut f32).add(x * 4));
                        let a = *sp.add(3) as f64;
                        for c in 0..3 {
                            let v = if a > 0.0 { look(c, *sp.add(c) as f64 / a).clamp(0.0, 1.0) * a * level } else { 0.0 };
                            *dp.add(c) = v as f32;
                        }
                        *dp.add(3) = a as f32;
                    } else {
                        let (sp, dp) = ((at(&src) as *const u8).add(x * 4), (at(&dst) as *mut u8).add(x * 4));
                        let a = *sp.add(3) as f64;
                        for c in 0..3 {
                            let v = if a > 0.0 { look(c, *sp.add(c) as f64 / a).clamp(0.0, 1.0) * a * level } else { 0.0 };
                            *dp.add(c) = v.round().min(a) as u8;
                        }
                        *dp.add(3) = a as u8;
                    }
                }
            }
        }
        (effect().clipReleaseImage)(src.handle);
        (effect().clipReleaseImage)(dst.handle);
        if ok { kOfxStatOK } else { kOfxStatErrFormat }
    }
}

/// An interact's own properties (its viewport size).
unsafe fn interact_props(h: *const c_void) -> OfxPropertySetHandle {
    unsafe {
        let mut p = std::ptr::null_mut();
        let s = INTERACT.load(Ordering::Acquire);
        if !s.is_null() {
            ((*s).interactGetPropertySet)(h as *mut c_void, &mut p);
        }
        p
    }
}

/// The effect an interact belongs to, and its draw context (null outside a draw).
unsafe fn interact_args(args: OfxPropertySetHandle) -> (OfxImageEffectHandle, OfxDrawContextHandle) {
    unsafe {
        let (mut fx, mut ctx) = (std::ptr::null_mut(), std::ptr::null_mut());
        (props().propGetPointer)(args, kOfxPropEffectInstance.as_ptr(), 0, &mut fx);
        (props().propGetPointer)(args, kOfxInteractPropDrawContext.as_ptr(), 0, &mut ctx);
        (fx as OfxImageEffectHandle, ctx)
    }
}

/// Level's interact: a drag on it is under way; it has the keyboard.
static LEVEL_DRAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LEVEL_FOCUS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Level's own control: a bar filled to its value across the interact, its value as text; the pen sets it from its x,
/// the arrow keys nudge it by a tenth, the X key crashes (the host's crash containment test).
unsafe extern "C" fn level_interact(action: *const c_char, h: *const c_void, args: OfxPropertySetHandle, _o: OfxPropertySetHandle) -> OfxStatus {
    unsafe {
        let a = CStr::from_ptr(action);
        if a == kOfxActionDescribe || a == kOfxActionCreateInstance || a == kOfxActionDestroyInstance {
            return kOfxStatOK;
        }
        let (fx, ctx) = interact_args(args);
        let mut size = [0 as c_int; 2];
        (props().propGetIntN)(interact_props(h), kOfxInteractPropViewportSize.as_ptr(), 2, size.as_mut_ptr());
        let (w, hh) = (size[0].max(1) as f64, size[1].max(1) as f64);
        let level_h = param(fx, c"level").0;
        let level = get_d(fx, c"level");
        let set = |v: f64| (params().paramSetValue)(level_h, v.clamp(0.0, 1.0));
        if a == kOfxInteractActionDraw {
            let draw = DRAW.load(Ordering::Acquire);
            if draw.is_null() || ctx.is_null() {
                return kOfxStatReplyDefault;
            }
            let d = &*draw;
            let colour = |c: &OfxRGBAColourF| (d.setColour)(ctx, c);
            colour(&OfxRGBAColourF { r: 0.15, g: 0.15, b: 0.18, a: 1.0 });
            (d.draw)(ctx, kOfxDrawPrimitiveRectangle, [OfxPointD { x: 0.0, y: 0.0 }, OfxPointD { x: w, y: hh }].as_ptr(), 2);
            colour(&OfxRGBAColourF { r: 0.95, g: 0.6, b: 0.15, a: 1.0 });
            let fill = 2.0 + (w - 4.0) * level;
            (d.draw)(ctx, kOfxDrawPrimitiveRectangle, [OfxPointD { x: 2.0, y: 2.0 }, OfxPointD { x: fill, y: hh - 2.0 }].as_ptr(), 2);
            let mut c = OfxRGBAColourF::default();
            (d.getColour)(ctx, kOfxStandardColourOverlayText, &mut c);
            colour(&c);
            let text = std::ffi::CString::new(format!("Level {:.0}%", level * 100.0)).unwrap_or_default();
            (d.drawText)(ctx, text.as_ptr(), &OfxPointD { x: w / 2.0, y: hh / 2.0 }, kOfxDrawTextAlignmentCenterH | kOfxDrawTextAlignmentCenterV);
            if LEVEL_FOCUS.load(Ordering::Relaxed) {
                (d.setLineStipple)(ctx, kOfxDrawLineStipplePatternDot);
                let edge = [
                    OfxPointD { x: 1.0, y: 1.0 },
                    OfxPointD { x: w - 1.0, y: 1.0 },
                    OfxPointD { x: w - 1.0, y: hh - 1.0 },
                    OfxPointD { x: 1.0, y: hh - 1.0 },
                ];
                (d.draw)(ctx, kOfxDrawPrimitiveLineLoop, edge.as_ptr(), 4);
            }
            return kOfxStatOK;
        }
        if a == kOfxInteractActionGainFocus || a == kOfxInteractActionLoseFocus {
            LEVEL_FOCUS.store(a == kOfxInteractActionGainFocus, Ordering::Relaxed);
            return kOfxStatOK;
        }
        if a == kOfxInteractActionKeyDown || a == kOfxInteractActionKeyRepeat {
            let mut sym = 0;
            (props().propGetInt)(args, kOfxPropKeySym.as_ptr(), 0, &mut sym);
            return match sym {
                0x58 | 0x78 => {
                    std::ptr::null_mut::<u32>().write_volatile(1);
                    kOfxStatOK
                }
                0xff51 => {
                    set(level - 0.1);
                    kOfxStatOK
                }
                0xff53 => {
                    set(level + 0.1);
                    kOfxStatOK
                }
                _ => kOfxStatReplyDefault,
            };
        }
        let mut pen = [0.0f64; 2];
        (props().propGetDoubleN)(args, kOfxInteractPropPenPosition.as_ptr(), 2, pen.as_mut_ptr());
        let to = (pen[0] - 2.0) / (w - 4.0).max(1.0);
        if a == kOfxInteractActionPenDown {
            LEVEL_DRAG.store(true, Ordering::Relaxed);
            set(to);
            return kOfxStatOK;
        }
        if (a == kOfxInteractActionPenMotion || a == kOfxInteractActionPenUp) && LEVEL_DRAG.load(Ordering::Relaxed) {
            set(to);
            if a == kOfxInteractActionPenUp {
                LEVEL_DRAG.store(false, Ordering::Relaxed);
            }
            return kOfxStatOK;
        }
        kOfxStatReplyDefault
    }
}

/// The curves' background, in curve units: the half below the diagonal shaded, a dashed diagonal (no change) and a small
/// square on each of red's points.
unsafe extern "C" fn curve_background(action: *const c_char, _h: *const c_void, args: OfxPropertySetHandle, _o: OfxPropertySetHandle) -> OfxStatus {
    unsafe {
        let a = CStr::from_ptr(action);
        if a == kOfxActionDescribe || a == kOfxActionCreateInstance || a == kOfxActionDestroyInstance {
            return kOfxStatOK;
        }
        if a != kOfxInteractActionDraw {
            return kOfxStatReplyDefault;
        }
        let (fx, ctx) = interact_args(args);
        let draw = DRAW.load(Ordering::Acquire);
        if draw.is_null() || ctx.is_null() {
            return kOfxStatReplyDefault;
        }
        let d = &*draw;
        let (mut t, mut px) = (0.0, [0.01f64; 2]);
        (props().propGetDouble)(args, kOfxPropTime.as_ptr(), 0, &mut t);
        (props().propGetDoubleN)(args, kOfxInteractPropPixelScale.as_ptr(), 2, px.as_mut_ptr());
        (d.setColour)(ctx, &OfxRGBAColourF { r: 0.55, g: 0.6, b: 0.7, a: 0.18 });
        let below = [OfxPointD { x: 0.0, y: 0.0 }, OfxPointD { x: 1.0, y: 0.0 }, OfxPointD { x: 1.0, y: 1.0 }];
        (d.draw)(ctx, kOfxDrawPrimitivePolygon, below.as_ptr(), 3);
        (d.setColour)(ctx, &OfxRGBAColourF { r: 0.6, g: 0.6, b: 0.6, a: 0.8 });
        (d.setLineStipple)(ctx, kOfxDrawLineStipplePatternDash);
        (d.draw)(ctx, kOfxDrawPrimitiveLines, [OfxPointD { x: 0.0, y: 0.0 }, OfxPointD { x: 1.0, y: 1.0 }].as_ptr(), 2);
        (d.setLineStipple)(ctx, kOfxDrawLineStipplePatternSolid);
        (d.setColour)(ctx, &OfxRGBAColourF { r: 1.0, g: 0.3, b: 0.3, a: 0.6 });
        let (h, _) = param(fx, c"curve");
        let mut n = 0;
        (parametric().parametricParamGetNControlPoints)(h, 0, t, &mut n);
        for i in 0..n {
            let (mut x, mut y) = (0.0, 0.0);
            (parametric().parametricParamGetNthControlPoint)(h, 0, t, i, &mut x, &mut y);
            let r = [OfxPointD { x: x - 5.0 * px[0], y: y - 5.0 * px[1] }, OfxPointD { x: x + 5.0 * px[0], y: y + 5.0 * px[1] }];
            (d.draw)(ctx, kOfxDrawPrimitiveRectangle, r.as_ptr(), 2);
        }
        kOfxStatOK
    }
}

unsafe fn describe_in_context(which: usize, fx: OfxImageEffectHandle) -> OfxStatus {
    unsafe {
        let clips: &[&CStr] = match which {
            DISSOLVE => &[kOfxImageEffectTransitionSourceFromClipName, kOfxImageEffectTransitionSourceToClipName, kOfxImageEffectOutputClipName],
            SOLID => &[kOfxImageEffectOutputClipName],
            _ => &[kOfxImageEffectSimpleSourceClipName, kOfxImageEffectOutputClipName],
        };
        for clip in clips {
            let mut p = std::ptr::null_mut();
            (effect().clipDefine)(fx, clip.as_ptr(), &mut p);
            (props().propSetString)(p, kOfxImageEffectPropSupportedComponents.as_ptr(), 0, kOfxImageComponentRGBA.as_ptr());
            if which == PREVIOUS || which == AVERAGE {
                (props().propSetInt)(p, kOfxImageEffectPropTemporalClipAccess.as_ptr(), 0, 1);
            }
        }
        if which == GAIN_AHEAD {
            let p = define(fx, kOfxParamTypeDouble, c"gain", c"Gain", false);
            (props().propSetDouble)(p, kOfxParamPropDefault.as_ptr(), 0, 1.0);
            (props().propSetDouble)(p, kOfxParamPropDisplayMax.as_ptr(), 0, 4.0);
        }
        if which == CURVES {
            curves_params(fx);
        }
        if which == CROSSHAIR {
            let p = define(fx, kOfxParamTypeDouble2D, c"center", c"Center", false);
            (props().propSetDouble)(p, kOfxParamPropDefault.as_ptr(), 0, 0.5);
            (props().propSetDouble)(p, kOfxParamPropDefault.as_ptr(), 1, 0.5);
            (props().propSetDouble)(p, kOfxParamPropDisplayMin.as_ptr(), 0, 0.0);
            (props().propSetDouble)(p, kOfxParamPropDisplayMax.as_ptr(), 0, 1.0);
        }
        if which == 1 {
            let (mut set, mut p) = (std::ptr::null_mut(), std::ptr::null_mut());
            (effect().getParamSet)(fx, &mut set);
            ((*PARAMS.load(Ordering::Acquire)).paramDefine)(set, kOfxParamTypeDouble.as_ptr(), c"gain".as_ptr(), &mut p);
            (props().propSetString)(p, kOfxPropLabel.as_ptr(), 0, c"Gain".as_ptr());
            (props().propSetDouble)(p, kOfxParamPropDefault.as_ptr(), 0, 1.0);
            (props().propSetDouble)(p, kOfxParamPropDisplayMin.as_ptr(), 0, 0.0);
            (props().propSetDouble)(p, kOfxParamPropDisplayMax.as_ptr(), 0, 4.0);
        }
        if which == DISSOLVE {
            let p = define(fx, kOfxParamTypeDouble, kOfxImageEffectTransitionParamName, c"Transition", false);
            (props().propSetDouble)(p, kOfxParamPropDisplayMax.as_ptr(), 0, 1.0);
            let p = define(fx, kOfxParamTypeBoolean, c"swap", c"Swap", false);
            (props().propSetInt)(p, kOfxParamPropDefault.as_ptr(), 0, 0);
        }
        if which == SOLID {
            let p = define(fx, kOfxParamTypeRGBA, c"color", c"Colour", false);
            for (i, v) in [1.0, 0.5, 0.25, 1.0].into_iter().enumerate() {
                (props().propSetDouble)(p, kOfxParamPropDefault.as_ptr(), i as c_int, v);
            }
        }
        if which == PARAMS_FX {
            let p = define(fx, kOfxParamTypeGroup, c"grp", c"Controls", false);
            (props().propSetInt)(p, kOfxParamPropGroupOpen.as_ptr(), 0, 1);
            let p = define(fx, kOfxParamTypeChoice, c"mode", c"Mode", true);
            for (i, o) in [c"Simple", c"Advanced", c"Fail"].into_iter().enumerate() {
                (props().propSetString)(p, kOfxParamPropChoiceOption.as_ptr(), i as c_int, o.as_ptr());
            }
            let p = define(fx, kOfxParamTypeDouble, c"amount", c"Amount", true);
            (props().propSetDouble)(p, kOfxParamPropDefault.as_ptr(), 0, 1.0);
            (props().propSetDouble)(p, kOfxParamPropDisplayMin.as_ptr(), 0, 0.0);
            (props().propSetDouble)(p, kOfxParamPropDisplayMax.as_ptr(), 0, 4.0);
            let p = define(fx, kOfxParamTypeDouble, c"extra", c"Extra", true);
            (props().propSetInt)(p, kOfxParamPropSecret.as_ptr(), 0, 1);
            let p = define(fx, kOfxParamTypeDouble, c"linked", c"Linked", true);
            (props().propSetDouble)(p, kOfxParamPropDefault.as_ptr(), 0, 2.0);
            define(fx, kOfxParamTypeInteger, c"seed", c"Seed", false);
            let p = define(fx, kOfxParamTypeChoice, c"list", c"List", false);
            (props().propSetString)(p, kOfxParamPropChoiceOption.as_ptr(), 0, c"One".as_ptr());
            let p = define(fx, kOfxParamTypeString, c"note", c"Note", false);
            (props().propSetString)(p, kOfxParamPropDefault.as_ptr(), 0, c"hi".as_ptr());
            let p = define(fx, kOfxParamTypeDouble, c"sawScale", c"Render scale seen", false);
            (props().propSetInt)(p, kOfxParamPropSecret.as_ptr(), 0, 1);
            define(fx, kOfxParamTypePushButton, c"bump", c"Bump Amount", false);
            define(fx, kOfxParamTypePushButton, c"refresh", c"Refresh List", false);
            define(fx, kOfxParamTypePushButton, c"broken", c"Broken", false);
        }
    }
    kOfxStatOK
}

/// One image's pixels.
struct Img {
    data: usize,
    row: isize,
    w: usize,
    h: usize,
    float: bool,
    handle: OfxPropertySetHandle,
}

unsafe fn image(fx: OfxImageEffectHandle, name: &CStr, t: f64) -> Option<Img> {
    unsafe {
        let (mut clip, mut img) = (std::ptr::null_mut(), std::ptr::null_mut());
        if (effect().clipGetHandle)(fx, name.as_ptr(), &mut clip, std::ptr::null_mut()) != kOfxStatOK
            || (effect().clipGetImage)(clip, t, std::ptr::null(), &mut img) != kOfxStatOK
        {
            return None;
        }
        let (mut data, mut row, mut b, mut depth) = (std::ptr::null_mut(), 0, [0 as c_int; 4], std::ptr::null_mut::<c_char>());
        (props().propGetPointer)(img, kOfxImagePropData.as_ptr(), 0, &mut data);
        (props().propGetInt)(img, kOfxImagePropRowBytes.as_ptr(), 0, &mut row);
        (props().propGetIntN)(img, kOfxImagePropBounds.as_ptr(), 4, b.as_mut_ptr());
        (props().propGetString)(img, kOfxImageEffectPropPixelDepth.as_ptr(), 0, &mut depth);
        let float = CStr::from_ptr(depth) == kOfxBitDepthFloat;
        Some(Img { data: data as usize, row: row as isize, w: (b[2] - b[0]) as usize, h: (b[3] - b[1]) as usize, float, handle: img })
    }
}

struct Job {
    src: *const Img,
    dst: *const Img,
    gain: Option<f64>,
}

/// Rows `i` of `n` of the job: invert (gain None) or gain, premultiplied (the colour never exceeds alpha in 8 bits).
unsafe extern "C" fn rows(i: c_uint, n: c_uint, arg: *mut c_void) {
    unsafe {
        let j = &*(arg as *const Job);
        let (s, d) = (&*j.src, &*j.dst);
        let (h, n, i) = (s.h, n as usize, i as usize);
        for y in (h * i / n)..(h * (i + 1) / n) {
            for x in 0..s.w {
                if s.float {
                    let sp = (s.data as isize + y as isize * s.row) as *const f32;
                    let dp = (d.data as isize + y as isize * d.row) as *mut f32;
                    let a = *sp.add(x * 4 + 3);
                    for c in 0..3 {
                        let v = *sp.add(x * 4 + c);
                        *dp.add(x * 4 + c) = match j.gain {
                            None => a - v,
                            Some(g) => v * g as f32,
                        };
                    }
                    *dp.add(x * 4 + 3) = a;
                } else {
                    let sp = (s.data as isize + y as isize * s.row) as *const u8;
                    let dp = (d.data as isize + y as isize * d.row) as *mut u8;
                    let a = *sp.add(x * 4 + 3);
                    for c in 0..3 {
                        let v = *sp.add(x * 4 + c);
                        *dp.add(x * 4 + c) = match j.gain {
                            None => a.saturating_sub(v),
                            Some(g) => ((v as f64 * g).round().min(a as f64)) as u8,
                        };
                    }
                    *dp.add(x * 4 + 3) = a;
                }
            }
        }
    }
}

unsafe fn render(which: usize, fx: OfxImageEffectHandle, args: OfxPropertySetHandle) -> OfxStatus {
    match which {
        2 => unsafe { std::ptr::null_mut::<u32>().write_volatile(1) },
        3 => loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
        },
        _ => {}
    }
    unsafe {
        let mut t = 0.0;
        (props().propGetDouble)(args, kOfxPropTime.as_ptr(), 0, &mut t);
        if which == DISSOLVE {
            return dissolve(fx, t);
        }
        if which == SOLID {
            return solid(fx, t);
        }
        if which == CURVES {
            return curves_render(fx, t);
        }
        if which == PREVIOUS || which == CROSSHAIR {
            return mean(fx, t, if which == PREVIOUS { &[-1.0] } else { &[0.0] });
        }
        if which == AVERAGE {
            return mean(fx, t, &[-2.0, -1.0, 0.0, 1.0, 2.0]);
        }
        if which == OPENGL {
            return gl_invert(fx, t, args);
        }
        if which == COLOUR {
            let (mut clip, mut cp, mut cs) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut::<c_char>());
            (effect().clipGetHandle)(fx, kOfxImageEffectSimpleSourceClipName.as_ptr(), &mut clip, &mut cp);
            (props().propGetString)(cp, kOfxImageClipPropColourspace.as_ptr(), 0, &mut cs);
            // The host cleared Output: left black unless the Source is in ACEScct.
            return if !cs.is_null() && CStr::from_ptr(cs) == c"ACEScct" { mean(fx, t, &[0.0]) } else { kOfxStatOK };
        }
        if which == PARAMS_FX {
            let mut scale = 0.0;
            (props().propGetDouble)(args, kOfxImageEffectPropRenderScale.as_ptr(), 0, &mut scale);
            (params().paramSetValue)(param(fx, c"sawScale").0, scale);
            if get_i(fx, c"mode") == 2 {
                let fetch = (*HOST.load(Ordering::Acquire)).fetchSuite;
                let messages = fetch((*HOST.load(Ordering::Acquire)).host, kOfxMessageSuite.as_ptr(), 1) as *const OfxMessageSuiteV1;
                ((*messages).message)(
                    fx,
                    kOfxMessageError.as_ptr(),
                    c"renderer".as_ptr(),
                    c"%s (%d)".as_ptr(),
                    c"No Vulkan physical device is available.".as_ptr(),
                    7 as c_int,
                );
                return kOfxStatFailed;
            }
        }
        let mut gain = if which == PARAMS_FX { Some(get_d(fx, c"amount")) } else { None };
        if which == GAIN_AHEAD {
            let mut v = 1.0f64;
            (params().paramGetValueAtTime)(param(fx, c"gain").0, t + 5.0, &mut v as *mut f64);
            gain = Some(v);
        }
        let gain = gain.or_else(|| {
            (which == 1).then(|| {
                let (mut set, mut p, mut v) = (std::ptr::null_mut(), std::ptr::null_mut(), 1.0f64);
                (effect().getParamSet)(fx, &mut set);
                let ps = &*PARAMS.load(Ordering::Acquire);
                (ps.paramGetHandle)(set, c"gain".as_ptr(), &mut p, std::ptr::null_mut());
                (ps.paramGetValueAtTime)(p, t, &mut v as *mut f64);
                v
            })
        });
        let (Some(src), Some(dst)) = (image(fx, kOfxImageEffectSimpleSourceClipName, t), image(fx, kOfxImageEffectOutputClipName, t)) else {
            return kOfxStatFailed;
        };
        let ok = src.w == dst.w && src.h == dst.h && src.float == dst.float;
        if ok {
            let job = Job { src: &src, dst: &dst, gain };
            let mt = THREADS.load(Ordering::Acquire);
            if mt.is_null() {
                rows(0, 1, &job as *const Job as *mut c_void);
            } else {
                ((*mt).multiThread)(Some(rows), 4, &job as *const Job as *mut c_void);
            }
        }
        (effect().clipReleaseImage)(src.handle);
        (effect().clipReleaseImage)(dst.handle);
        if ok { kOfxStatOK } else { kOfxStatErrFormat }
    }
}

/// The mean of Source at `t` + each of `offsets` (8-bit: rounded half up), into Output at `t`.
unsafe fn mean(fx: OfxImageEffectHandle, t: f64, offsets: &[f64]) -> OfxStatus {
    unsafe {
        let ins: Vec<Img> = offsets.iter().filter_map(|o| image(fx, kOfxImageEffectSimpleSourceClipName, t + o)).collect();
        let Some(d) = image(fx, kOfxImageEffectOutputClipName, t) else { return kOfxStatFailed };
        let ok = ins.len() == offsets.len() && ins.iter().all(|i| i.w == d.w && i.h == d.h && i.float == d.float);
        if ok {
            let n = ins.len();
            for y in 0..d.h {
                let row = |i: &Img| (i.data as isize + y as isize * i.row) as usize;
                for k in 0..d.w * 4 {
                    if d.float {
                        let s: f32 = ins.iter().map(|i| *(row(i) as *const f32).add(k)).sum();
                        *(row(&d) as *mut f32).add(k) = s / n as f32;
                    } else {
                        let s: u32 = ins.iter().map(|i| *(row(i) as *const u8).add(k) as u32).sum();
                        *(row(&d) as *mut u8).add(k) = ((s + n as u32 / 2) / n as u32) as u8;
                    }
                }
            }
        }
        for i in ins.into_iter().chain([d]) {
            (effect().clipReleaseImage)(i.handle);
        }
        if ok { kOfxStatOK } else { kOfxStatFailed }
    }
}

/// "Test Average": it needs its Source at t-2..t+2.
unsafe fn frames_needed(fx: OfxImageEffectHandle, args: OfxPropertySetHandle, out: OfxPropertySetHandle) -> OfxStatus {
    let _ = fx;
    unsafe {
        let mut t = 0.0;
        (props().propGetDouble)(args, kOfxPropTime.as_ptr(), 0, &mut t);
        let range = [t - 2.0, t + 2.0];
        (props().propSetDoubleN)(out, c"OfxImageClipPropFrameRange_Source".as_ptr(), 2, range.as_ptr());
    }
    kOfxStatOK
}

/// SourceFrom to SourceTo by the Transition parameter (Swap: the other way), 8-bit or float.
unsafe fn dissolve(fx: OfxImageEffectHandle, t: f64) -> OfxStatus {
    unsafe {
        let mut p = 0.0f64;
        (params().paramGetValueAtTime)(param(fx, kOfxImageEffectTransitionParamName).0, t, &mut p as *mut f64);
        if get_i(fx, c"swap") != 0 {
            p = 1.0 - p;
        }
        let imgs = [kOfxImageEffectTransitionSourceFromClipName, kOfxImageEffectTransitionSourceToClipName, kOfxImageEffectOutputClipName]
            .map(|n| image(fx, n, t));
        let ok = if let [Some(a), Some(b), Some(d)] = &imgs {
            let n = d.w * 4;
            for y in 0..d.h {
                let row = |i: &Img| (i.data as isize + y as isize * i.row) as usize;
                if d.float {
                    let (a, b, o) = (row(a) as *const f32, row(b) as *const f32, row(d) as *mut f32);
                    for k in 0..n {
                        *o.add(k) = *a.add(k) * (1.0 - p as f32) + *b.add(k) * p as f32;
                    }
                } else {
                    let (a, b, o) = (row(a) as *const u8, row(b) as *const u8, row(d) as *mut u8);
                    for k in 0..n {
                        *o.add(k) = (*a.add(k) as f64 * (1.0 - p) + *b.add(k) as f64 * p).round() as u8;
                    }
                }
            }
            true
        } else {
            false
        };
        for i in imgs.into_iter().flatten() {
            (effect().clipReleaseImage)(i.handle);
        }
        if ok { kOfxStatOK } else { kOfxStatFailed }
    }
}

/// The colour parameter over the whole output, premultiplied, 16 bits a channel.
unsafe fn solid(fx: OfxImageEffectHandle, t: f64) -> OfxStatus {
    unsafe {
        let mut c = [0.0f64; 4];
        (params().paramGetValueAtTime)(
            param(fx, c"color").0,
            t,
            &mut c[0] as *mut f64,
            &mut c[1] as *mut f64,
            &mut c[2] as *mut f64,
            &mut c[3] as *mut f64,
        );
        let Some(d) = image(fx, kOfxImageEffectOutputClipName, t) else { return kOfxStatFailed };
        let px = [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]].map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16);
        for y in 0..d.h {
            let o = (d.data as isize + y as isize * d.row) as *mut u16;
            for x in 0..d.w {
                for (k, v) in px.iter().enumerate() {
                    *o.add(x * 4 + k) = *v;
                }
            }
        }
        (effect().clipReleaseImage)(d.handle);
        kOfxStatOK
    }
}

unsafe fn main_entry(which: usize, action: *const c_char, handle: *const c_void, args: OfxPropertySetHandle, out: OfxPropertySetHandle) -> OfxStatus {
    let a = unsafe { CStr::from_ptr(action) };
    let fx = handle as OfxImageEffectHandle;
    unsafe {
        if a == kOfxActionLoad {
            load()
        } else if a == kOfxActionDescribe {
            describe(which, fx)
        } else if a == kOfxImageEffectActionDescribeInContext {
            describe_in_context(which, fx)
        } else if a == kOfxActionCreateInstance {
            create_instance(which, fx)
        } else if a == kOfxActionInstanceChanged {
            instance_changed(which, fx, args)
        } else if a == kOfxImageEffectActionRender {
            render(which, fx, args)
        } else if a == kOfxImageEffectActionGetFramesNeeded && which == AVERAGE {
            frames_needed(fx, args, out)
        } else if a == kOfxImageEffectActionGetClipPreferences && which == COLOUR {
            (props().propSetString)(out, c"OfxImageClipPropPreferredColourspaces_Source".as_ptr(), 0, c"ACEScct".as_ptr());
            kOfxStatOK
        } else if a == kOfxActionOpenGLContextAttached && which == OPENGL {
            GL_ATTACHED.fetch_add(1, Ordering::AcqRel);
            kOfxStatOK
        } else if a == kOfxActionOpenGLContextDetached && which == OPENGL {
            GL_ATTACHED.fetch_sub(1, Ordering::AcqRel);
            kOfxStatOK
        } else {
            kOfxStatReplyDefault
        }
    }
}

macro_rules! entries {
    ($($f:ident = $i:literal),*) => {
        $(unsafe extern "C" fn $f(a: *const c_char, h: *const c_void, i: OfxPropertySetHandle, o: OfxPropertySetHandle) -> OfxStatus {
            unsafe { main_entry($i, a, h, i, o) }
        })*
    };
}
entries!(
    entry0 = 0,
    entry1 = 1,
    entry2 = 2,
    entry3 = 3,
    entry4 = 4,
    entry5 = 5,
    entry6 = 6,
    entry7 = 7,
    entry8 = 8,
    entry9 = 9,
    entry10 = 10,
    entry11 = 11,
    entry12 = 12,
    entry13 = 13
);

struct Plugins([OfxPlugin; 14]);
// SAFETY: read-only after construction; the pointers are to static strings.
unsafe impl Sync for Plugins {}

const fn plugin(id: &'static CStr, entry: OfxPluginEntryPoint) -> OfxPlugin {
    OfxPlugin {
        pluginApi: kOfxImageEffectPluginApi.as_ptr(),
        apiVersion: 1,
        pluginIdentifier: id.as_ptr(),
        pluginVersionMajor: 1,
        pluginVersionMinor: 0,
        setHost: Some(set_host),
        mainEntry: Some(entry),
    }
}

static PLUGINS: Plugins = Plugins([
    plugin(c"com.meridiannle.test.invert", entry0),
    plugin(c"com.meridiannle.test.gain", entry1),
    plugin(c"com.meridiannle.test.crash", entry2),
    plugin(c"com.meridiannle.test.hang", entry3),
    plugin(c"com.meridiannle.test.dissolve", entry4),
    plugin(c"com.meridiannle.test.solid", entry5),
    plugin(c"com.meridiannle.test.params", entry6),
    plugin(c"com.meridiannle.test.previous", entry7),
    plugin(c"com.meridiannle.test.average", entry8),
    plugin(c"com.meridiannle.test.gain_ahead", entry9),
    plugin(c"com.meridiannle.test.crosshair", entry10),
    plugin(c"com.meridiannle.test.curves", entry11),
    plugin(c"com.meridiannle.test.colour", entry12),
    plugin(c"com.meridiannle.test.opengl", entry13),
]);

#[unsafe(no_mangle)]
pub extern "C" fn OfxGetNumberOfPlugins() -> c_int {
    PLUGINS.0.len() as c_int
}

#[unsafe(no_mangle)]
pub extern "C" fn OfxGetPlugin(n: c_int) -> *const OfxPlugin {
    PLUGINS.0.get(n as usize).map_or(std::ptr::null(), |p| p as *const OfxPlugin)
}
