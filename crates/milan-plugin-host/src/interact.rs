//! 10.24: OFX overlay interacts (`kOfxImageEffectPluginPropOverlayInteractV1` / `V2`). The plug-in's interact runs here
//! like any action; what it draws is recorded through OpenFX 1.5's draw suite (`OfxDrawSuiteV1`: colours, line widths,
//! stipples, lines, polygons, rectangles, ellipses, text) and sent to Milan, which paints it over the Video Preview.
//! Pen and key events from the preview come back as the interact's pen and key actions; what the plug-in sets while
//! handling them is reported as its edits. This process has no window and no OpenGL context: an overlay that draws
//! with OpenGL alone draws nothing (Milan says so in the FX window).
use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use crate::ofx::*;
use crate::proto::{DrawCmd, Drawing, OverlayOp, OverlayView, PenPhase};
use crate::suites::{Props, V, lock};

/// A plug-in of this host fetched the draw suite.
pub static DRAW_FETCHED: AtomicBool = AtomicBool::new(false);

/// What one draw action recorded.
#[derive(Default)]
pub struct DrawCtx {
    cmds: Mutex<Vec<DrawCmd>>,
    background: [f32; 3],
}

/// Draw contexts handed to a draw action and not finished yet (a call with anything else is refused).
static LIVE: LazyLock<Mutex<HashSet<usize>>> = LazyLock::new(Default::default);

fn with_ctx(h: OfxDrawContextHandle, f: impl FnOnce(&DrawCtx) -> OfxStatus) -> OfxStatus {
    if !lock(&LIVE).contains(&(h as usize)) {
        return kOfxStatErrBadHandle;
    }
    // SAFETY: a live context (`record` keeps it boxed until its action returned).
    f(unsafe { &*(h as *const DrawCtx) })
}

/// The OFX standard colours of Milan Pro's overlays.
fn standard(c: c_int, background: [f32; 3]) -> Option<[f32; 4]> {
    Some(match c {
        kOfxStandardColourOverlayBackground => [background[0], background[1], background[2], 1.0],
        kOfxStandardColourOverlayActive => [1.0, 0.8, 0.25, 1.0],
        kOfxStandardColourOverlaySelected => [1.0, 1.0, 0.45, 1.0],
        kOfxStandardColourOverlayDeselected => [0.85, 0.85, 0.85, 1.0],
        kOfxStandardColourOverlayMarqueeFG => [1.0, 1.0, 1.0, 1.0],
        kOfxStandardColourOverlayMarqueeBG => [0.0, 0.0, 0.0, 0.5],
        kOfxStandardColourOverlayText => [1.0, 1.0, 1.0, 1.0],
        _ => return None,
    })
}

unsafe extern "C" fn get_colour(h: OfxDrawContextHandle, c: c_int, out: *mut OfxRGBAColourF) -> OfxStatus {
    with_ctx(h, |ctx| match standard(c, ctx.background) {
        Some([r, g, b, a]) if !out.is_null() => {
            unsafe { *out = OfxRGBAColourF { r, g, b, a } };
            kOfxStatOK
        }
        Some(_) => kOfxStatErrBadHandle,
        None => kOfxStatErrValue,
    })
}

unsafe extern "C" fn set_colour(h: OfxDrawContextHandle, c: *const OfxRGBAColourF) -> OfxStatus {
    let Some(c) = (unsafe { c.as_ref() }) else { return kOfxStatErrBadHandle };
    with_ctx(h, |ctx| {
        lock(&ctx.cmds).push(DrawCmd::Colour([c.r, c.g, c.b, c.a].map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })));
        kOfxStatOK
    })
}

unsafe extern "C" fn set_line_width(h: OfxDrawContextHandle, w: f32) -> OfxStatus {
    with_ctx(h, |ctx| {
        lock(&ctx.cmds).push(DrawCmd::Width(if w.is_finite() { w.clamp(0.0, 64.0) } else { 1.0 }));
        kOfxStatOK
    })
}

unsafe extern "C" fn set_line_stipple(h: OfxDrawContextHandle, p: c_int) -> OfxStatus {
    if !(kOfxDrawLineStipplePatternSolid..=kOfxDrawLineStipplePatternDotDash).contains(&p) {
        return kOfxStatErrValue;
    }
    with_ctx(h, |ctx| {
        lock(&ctx.cmds).push(DrawCmd::Stipple(p as u8));
        kOfxStatOK
    })
}

/// At most this many points per call, and calls per draw: an overlay that floods is cut, never the host.
const MAX_POINTS: usize = 65_536;
const MAX_CMDS: usize = 20_000;

unsafe extern "C" fn draw(h: OfxDrawContextHandle, prim: c_int, pts: *const OfxPointD, n: c_int) -> OfxStatus {
    if !(kOfxDrawPrimitiveLines..=kOfxDrawPrimitiveEllipse).contains(&prim) || n < 0 || (n > 0 && pts.is_null()) {
        return kOfxStatErrValue;
    }
    let n = (n as usize).min(MAX_POINTS);
    // SAFETY: the plug-in's `n` points.
    let pts: Vec<[f64; 2]> = (0..n).map(|i| unsafe { *pts.add(i) }).filter(|p| p.x.is_finite() && p.y.is_finite()).map(|p| [p.x, p.y]).collect();
    with_ctx(h, |ctx| {
        let mut c = lock(&ctx.cmds);
        if c.len() < MAX_CMDS {
            c.push(DrawCmd::Shape { kind: prim as u8, pts });
        }
        kOfxStatOK
    })
}

unsafe extern "C" fn draw_text(h: OfxDrawContextHandle, text: *const c_char, at: *const OfxPointD, align: c_int) -> OfxStatus {
    let (Some(at), false) = (unsafe { at.as_ref() }, text.is_null()) else { return kOfxStatErrBadHandle };
    let text: String = unsafe { CStr::from_ptr(text) }.to_string_lossy().chars().take(1000).collect();
    with_ctx(h, |ctx| {
        let mut c = lock(&ctx.cmds);
        if c.len() < MAX_CMDS {
            c.push(DrawCmd::Text { text, at: [at.x, at.y], align });
        }
        kOfxStatOK
    })
}

pub static DRAW_SUITE: OfxDrawSuiteV1 = OfxDrawSuiteV1 {
    getColour: get_colour,
    setColour: set_colour,
    setLineWidth: set_line_width,
    setLineStipple: set_line_stipple,
    draw,
    drawText: draw_text,
};

/// Run `f` with a draw context whose handle it passes to a draw action; what was drawn.
pub fn record(background: [f32; 3], f: impl FnOnce(OfxDrawContextHandle)) -> Vec<DrawCmd> {
    let ctx = Box::new(DrawCtx { background, ..Default::default() });
    let h = &*ctx as *const DrawCtx as usize;
    lock(&LIVE).insert(h);
    f(h as OfxDrawContextHandle);
    lock(&LIVE).remove(&h);
    std::mem::take(&mut *lock(&ctx.cmds))
}

// ---- interacts

/// An interact (descriptor or instance): its handle is a pointer to this.
pub struct Interact {
    pub props: Box<Props>,
    entry: OfxPluginEntryPoint,
    /// The plug-in asked to be drawn again (interactRedraw).
    pub redraw: AtomicBool,
}

impl Interact {
    pub fn handle(&self) -> *const c_void {
        self as *const Interact as *const c_void
    }

    fn call(&self, action: &CStr, args: Option<&Props>) -> OfxStatus {
        // SAFETY: the plug-in's interact entry point with handles that live across the call.
        unsafe { (self.entry)(action.as_ptr(), self.handle(), args.map_or(std::ptr::null_mut(), Props::handle), std::ptr::null_mut()) }
    }

    /// Describe and create the overlay interact `entry` of effect instance `effect`.
    pub fn create(entry: OfxPluginEntryPoint, effect: *const c_void, view: &OverlayView) -> Result<Box<Interact>, String> {
        let desc = Box::new(Interact { props: Box::new(Props::default()), entry, redraw: AtomicBool::new(false) });
        desc.props.s(kOfxPropType, kOfxTypeInteract);
        desc.props.i(kOfxInteractPropHasAlpha, 0);
        desc.props.i(kOfxInteractPropBitDepth, 8);
        match desc.call(kOfxActionDescribe, None) {
            kOfxStatOK | kOfxStatReplyDefault => {}
            s => return Err(format!("its overlay's describe action failed ({})", crate::host::status(s))),
        }
        let props = desc.props.copy();
        props.s(kOfxPropType, kOfxTypeInteractInstance);
        props.p(kOfxPropEffectInstance, effect as usize);
        props.p(kOfxPropInstanceData, 0);
        props.set(kOfxInteractPropSlaveToParam, V::S(Vec::new()));
        props.d(kOfxInteractPropSuggestedColour, &[1.0, 1.0, 1.0]);
        let i = Box::new(Interact { props, entry, redraw: AtomicBool::new(false) });
        i.view(view);
        match i.call(kOfxActionCreateInstance, None) {
            kOfxStatOK | kOfxStatReplyDefault => Ok(i),
            s => Err(format!("its overlay's create instance action failed ({})", crate::host::status(s))),
        }
    }

    /// The preview's frame as the interact's viewport.
    fn view(&self, v: &OverlayView) {
        self.props.d(kOfxInteractPropPixelScale, &v.pixel_scale);
        self.props.d(kOfxInteractPropBackgroundColour, &v.background);
        self.props.set(kOfxInteractPropViewportSize, V::I(v.viewport.iter().map(|&x| x.round() as c_int).collect()));
    }

    pub fn destroy(&self) {
        self.call(kOfxActionDestroyInstance, None);
    }

    /// The arguments every interact action gets.
    fn args(&self, effect: *const c_void, v: &OverlayView, time: f64) -> Props {
        let a = Props::default();
        a.p(kOfxPropEffectInstance, effect as usize);
        a.d(kOfxInteractPropPixelScale, &v.pixel_scale);
        a.d(kOfxInteractPropBackgroundColour, &v.background);
        a.d(kOfxPropTime, &[time]);
        a.d(kOfxImageEffectPropRenderScale, &[1.0, 1.0]);
        a
    }

    /// `op` on the interact (a pen or key event, then a draw; or a draw).
    pub fn run(&self, effect: *const c_void, v: &OverlayView, time: f64, op: &OverlayOp) -> Drawing {
        self.view(v);
        let mut trapped = false;
        let a = self.args(effect, v, time);
        let st = match op {
            OverlayOp::Draw => kOfxStatReplyDefault,
            OverlayOp::Pen { phase, x, y, vx, vy, pressure } => {
                a.d(kOfxInteractPropPenPosition, &[*x, *y]);
                a.set(kOfxInteractPropPenViewportPosition, V::I(vec![vx.round() as c_int, vy.round() as c_int]));
                a.d(kOfxInteractPropPenPressure, &[*pressure]);
                let action = match phase {
                    PenPhase::Down => kOfxInteractActionPenDown,
                    PenPhase::Motion => kOfxInteractActionPenMotion,
                    PenPhase::Up => kOfxInteractActionPenUp,
                };
                self.call(action, Some(&a))
            }
            OverlayOp::Key { down, repeat, sym, text } => {
                a.i(kOfxPropKeySym, *sym);
                a.st(kOfxPropKeyString, text);
                let action = match (down, repeat) {
                    (true, false) => kOfxInteractActionKeyDown,
                    (true, true) => kOfxInteractActionKeyRepeat,
                    _ => kOfxInteractActionKeyUp,
                };
                self.call(action, Some(&a))
            }
            OverlayOp::Focus(on) => self.call(if *on { kOfxInteractActionGainFocus } else { kOfxInteractActionLoseFocus }, Some(&a)),
        };
        if !matches!(op, OverlayOp::Draw) {
            trapped = st == kOfxStatOK;
        }
        let bg = v.background.map(|x| x as f32);
        let cmds = record(bg, |ctx| {
            let a = self.args(effect, v, time);
            a.p(kOfxInteractPropDrawContext, ctx as usize);
            self.redraw.store(false, Ordering::Relaxed);
            self.call(kOfxInteractActionDraw, Some(&a));
        });
        Drawing { cmds, draw_suite: DRAW_FETCHED.load(Ordering::Relaxed), trapped }
    }
}

// The interact suite: an interact's properties, a redraw request (the next draw comes with the next request from
// Milan, which draws after every event anyway), swap buffers (nothing to swap).
unsafe extern "C" fn swap_buffers(h: *mut c_void) -> OfxStatus {
    if h.is_null() { kOfxStatErrBadHandle } else { kOfxStatOK }
}
unsafe extern "C" fn redraw(h: *mut c_void) -> OfxStatus {
    match unsafe { (h as *const Interact).as_ref() } {
        Some(i) => {
            i.redraw.store(true, Ordering::Relaxed);
            kOfxStatOK
        }
        None => kOfxStatErrBadHandle,
    }
}
unsafe extern "C" fn get_property_set(h: *mut c_void, out: *mut OfxPropertySetHandle) -> OfxStatus {
    let Some(i) = (unsafe { (h as *const Interact).as_ref() }) else { return kOfxStatErrBadHandle };
    if !out.is_null() {
        unsafe { *out = i.props.handle() };
    }
    kOfxStatOK
}

pub static INTERACT_SUITE: OfxInteractSuiteV1 =
    OfxInteractSuiteV1 { interactSwapBuffers: swap_buffers, interactRedraw: redraw, interactGetPropertySet: get_property_set };

#[cfg(test)]
mod tests {
    use super::*;

    /// The draw suite's calls, as a plug-in makes them, are recorded in order as Milan's draw commands; bad input is
    /// refused, and a context is usable only during its draw action.
    #[test]
    fn draw_calls_are_recorded() {
        let s = &DRAW_SUITE;
        let mut kept = std::ptr::null_mut();
        let cmds = record([0.1, 0.2, 0.3], |ctx| unsafe {
            kept = ctx;
            let mut c = OfxRGBAColourF::default();
            assert_eq!((s.getColour)(ctx, kOfxStandardColourOverlayBackground, &mut c), kOfxStatOK);
            assert_eq!((c.r, c.g, c.b, c.a), (0.1, 0.2, 0.3, 1.0));
            assert_eq!((s.getColour)(ctx, 99, &mut c), kOfxStatErrValue);
            assert_eq!((s.setColour)(ctx, &OfxRGBAColourF { r: 1.0, g: 0.5, b: 0.0, a: 2.0 }), kOfxStatOK);
            assert_eq!((s.setLineWidth)(ctx, 2.0), kOfxStatOK);
            assert_eq!((s.setLineStipple)(ctx, kOfxDrawLineStipplePatternDash), kOfxStatOK);
            assert_eq!((s.setLineStipple)(ctx, 9), kOfxStatErrValue);
            let pts =
                [OfxPointD { x: 10.0, y: 20.0 }, OfxPointD { x: 30.0, y: 20.0 }, OfxPointD { x: 20.0, y: 10.0 }, OfxPointD { x: 20.0, y: 30.0 }];
            assert_eq!((s.draw)(ctx, kOfxDrawPrimitiveLines, pts.as_ptr(), 4), kOfxStatOK);
            assert_eq!((s.draw)(ctx, kOfxDrawPrimitiveEllipse, pts.as_ptr(), 2), kOfxStatOK);
            assert_eq!((s.draw)(ctx, 17, pts.as_ptr(), 2), kOfxStatErrValue);
            assert_eq!((s.drawText)(ctx, c"Centre".as_ptr(), &pts[0], kOfxDrawTextAlignmentCenterH), kOfxStatOK);
        });
        assert_eq!(
            cmds,
            [
                DrawCmd::Colour([1.0, 0.5, 0.0, 1.0]),
                DrawCmd::Width(2.0),
                DrawCmd::Stipple(kOfxDrawLineStipplePatternDash as u8),
                DrawCmd::Shape { kind: 0, pts: vec![[10.0, 20.0], [30.0, 20.0], [20.0, 10.0], [20.0, 30.0]] },
                DrawCmd::Shape { kind: 5, pts: vec![[10.0, 20.0], [30.0, 20.0]] },
                DrawCmd::Text { text: "Centre".into(), at: [10.0, 20.0], align: kOfxDrawTextAlignmentCenterH },
            ]
        );
        // After its draw action the context is gone.
        assert_eq!(unsafe { (s.setLineWidth)(kept, 1.0) }, kOfxStatErrBadHandle);
    }
}
