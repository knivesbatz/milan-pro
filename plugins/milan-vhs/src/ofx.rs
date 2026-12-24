// SPDX-License-Identifier: MIT
//
// Copied unchanged (below this header) from Milan Pro's `crates/milan-plugin-host/src/ofx.rs`, MIT, by the Milan Pro
// contributors, as `tools/ofx-test-plugin` uses it; MIT code may be part of this GPL-3.0-only plug-in. Milan Pro's
// `ofx_declarations_match_milan` test keeps the two copies the same.

//! Hand-written `#[repr(C)]` bindings for the parts of the OpenFX 1.4 C API that Milan Pro hosts (ofxCore.h,
//! ofxProperty.h, ofxImageEffect.h, ofxParam.h, ofxMemory.h, ofxMultiThread.h, ofxMessage.h, ofxProgress.h,
//! ofxTimeLine.h, ofxInteract.h, ofxKeySyms.h) and OpenFX 1.5's draw suite (ofxDrawSuite.h). The names and string values
//! come from the OpenFX headers, Copyright (c) 2003-2015 (ofxDrawSuite.h: 2003-2023) The Open Effects Association Ltd,
//! BSD-3-Clause.
#![allow(dead_code, non_upper_case_globals, non_snake_case, clippy::upper_case_acronyms)]
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};

pub type OfxStatus = c_int;
pub type OfxTime = f64;
pub type OfxPropertySetHandle = *mut c_void;
pub type OfxImageEffectHandle = *mut c_void;
pub type OfxImageClipHandle = *mut c_void;
pub type OfxParamSetHandle = *mut c_void;
pub type OfxParamHandle = *mut c_void;
pub type OfxImageMemoryHandle = *mut c_void;
pub type OfxMutexHandle = *mut c_void;

pub const kOfxStatOK: OfxStatus = 0;
pub const kOfxStatFailed: OfxStatus = 1;
pub const kOfxStatErrFatal: OfxStatus = 2;
pub const kOfxStatErrUnknown: OfxStatus = 3;
pub const kOfxStatErrMissingHostFeature: OfxStatus = 4;
pub const kOfxStatErrUnsupported: OfxStatus = 5;
pub const kOfxStatErrExists: OfxStatus = 6;
pub const kOfxStatErrFormat: OfxStatus = 7;
pub const kOfxStatErrMemory: OfxStatus = 8;
pub const kOfxStatErrBadHandle: OfxStatus = 9;
pub const kOfxStatErrBadIndex: OfxStatus = 10;
pub const kOfxStatErrValue: OfxStatus = 11;
pub const kOfxStatReplyYes: OfxStatus = 12;
pub const kOfxStatReplyNo: OfxStatus = 13;
pub const kOfxStatReplyDefault: OfxStatus = 14;
// ofxGPURender.h
pub const kOfxStatGLOutOfMemory: OfxStatus = 1001;
pub const kOfxStatGLRenderFailed: OfxStatus = 1002;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfxRectD {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfxRangeD {
    pub min: f64,
    pub max: f64,
}

pub type FetchSuite = unsafe extern "C" fn(host: OfxPropertySetHandle, name: *const c_char, version: c_int) -> *const c_void;

#[repr(C)]
pub struct OfxHost {
    pub host: OfxPropertySetHandle,
    pub fetchSuite: FetchSuite,
}

pub type OfxPluginEntryPoint =
    unsafe extern "C" fn(action: *const c_char, handle: *const c_void, inArgs: OfxPropertySetHandle, outArgs: OfxPropertySetHandle) -> OfxStatus;

#[repr(C)]
pub struct OfxPlugin {
    pub pluginApi: *const c_char,
    pub apiVersion: c_int,
    pub pluginIdentifier: *const c_char,
    pub pluginVersionMajor: c_uint,
    pub pluginVersionMinor: c_uint,
    pub setHost: Option<unsafe extern "C" fn(host: *mut OfxHost)>,
    pub mainEntry: Option<OfxPluginEntryPoint>,
}

#[repr(C)]
pub struct OfxPropertySuiteV1 {
    pub propSetPointer: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut c_void) -> OfxStatus,
    pub propSetString: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *const c_char) -> OfxStatus,
    pub propSetDouble: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, f64) -> OfxStatus,
    pub propSetInt: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, c_int) -> OfxStatus,
    pub propSetPointerN: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *const *mut c_void) -> OfxStatus,
    pub propSetStringN: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *const *const c_char) -> OfxStatus,
    pub propSetDoubleN: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *const f64) -> OfxStatus,
    pub propSetIntN: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *const c_int) -> OfxStatus,
    pub propGetPointer: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut *mut c_void) -> OfxStatus,
    pub propGetString: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut *mut c_char) -> OfxStatus,
    pub propGetDouble: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut f64) -> OfxStatus,
    pub propGetInt: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut c_int) -> OfxStatus,
    pub propGetPointerN: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut *mut c_void) -> OfxStatus,
    pub propGetStringN: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut *mut c_char) -> OfxStatus,
    pub propGetDoubleN: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut f64) -> OfxStatus,
    pub propGetIntN: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut c_int) -> OfxStatus,
    pub propReset: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char) -> OfxStatus,
    pub propGetDimension: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, *mut c_int) -> OfxStatus,
}

#[repr(C)]
pub struct OfxImageEffectSuiteV1 {
    pub getPropertySet: unsafe extern "C" fn(OfxImageEffectHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub getParamSet: unsafe extern "C" fn(OfxImageEffectHandle, *mut OfxParamSetHandle) -> OfxStatus,
    pub clipDefine: unsafe extern "C" fn(OfxImageEffectHandle, *const c_char, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipGetHandle: unsafe extern "C" fn(OfxImageEffectHandle, *const c_char, *mut OfxImageClipHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipGetPropertySet: unsafe extern "C" fn(OfxImageClipHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipGetImage: unsafe extern "C" fn(OfxImageClipHandle, OfxTime, *const OfxRectD, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipReleaseImage: unsafe extern "C" fn(OfxPropertySetHandle) -> OfxStatus,
    pub clipGetRegionOfDefinition: unsafe extern "C" fn(OfxImageClipHandle, OfxTime, *mut OfxRectD) -> OfxStatus,
    pub abort: unsafe extern "C" fn(OfxImageEffectHandle) -> c_int,
    pub imageMemoryAlloc: unsafe extern "C" fn(OfxImageEffectHandle, usize, *mut OfxImageMemoryHandle) -> OfxStatus,
    pub imageMemoryFree: unsafe extern "C" fn(OfxImageMemoryHandle) -> OfxStatus,
    pub imageMemoryLock: unsafe extern "C" fn(OfxImageMemoryHandle, *mut *mut c_void) -> OfxStatus,
    pub imageMemoryUnlock: unsafe extern "C" fn(OfxImageMemoryHandle) -> OfxStatus,
}

/// The value functions are C variadic (`...`): callers pass their pointers or values after the fixed arguments.
#[repr(C)]
pub struct OfxParameterSuiteV1 {
    pub paramDefine: unsafe extern "C" fn(OfxParamSetHandle, *const c_char, *const c_char, *mut OfxPropertySetHandle) -> OfxStatus,
    pub paramGetHandle: unsafe extern "C" fn(OfxParamSetHandle, *const c_char, *mut OfxParamHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub paramSetGetPropertySet: unsafe extern "C" fn(OfxParamSetHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub paramGetPropertySet: unsafe extern "C" fn(OfxParamHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub paramGetValue: unsafe extern "C" fn(OfxParamHandle, ...) -> OfxStatus,
    pub paramGetValueAtTime: unsafe extern "C" fn(OfxParamHandle, OfxTime, ...) -> OfxStatus,
    pub paramGetDerivative: unsafe extern "C" fn(OfxParamHandle, OfxTime, ...) -> OfxStatus,
    pub paramGetIntegral: unsafe extern "C" fn(OfxParamHandle, OfxTime, OfxTime, ...) -> OfxStatus,
    pub paramSetValue: unsafe extern "C" fn(OfxParamHandle, ...) -> OfxStatus,
    pub paramSetValueAtTime: unsafe extern "C" fn(OfxParamHandle, OfxTime, ...) -> OfxStatus,
    pub paramGetNumKeys: unsafe extern "C" fn(OfxParamHandle, *mut c_uint) -> OfxStatus,
    pub paramGetKeyTime: unsafe extern "C" fn(OfxParamHandle, c_uint, *mut OfxTime) -> OfxStatus,
    pub paramGetKeyIndex: unsafe extern "C" fn(OfxParamHandle, OfxTime, c_int, *mut c_int) -> OfxStatus,
    pub paramDeleteKey: unsafe extern "C" fn(OfxParamHandle, OfxTime) -> OfxStatus,
    pub paramDeleteAllKeys: unsafe extern "C" fn(OfxParamHandle) -> OfxStatus,
    pub paramCopy: unsafe extern "C" fn(OfxParamHandle, OfxParamHandle, OfxTime, *const OfxRangeD) -> OfxStatus,
    pub paramEditBegin: unsafe extern "C" fn(OfxParamSetHandle, *const c_char) -> OfxStatus,
    pub paramEditEnd: unsafe extern "C" fn(OfxParamSetHandle) -> OfxStatus,
}

#[repr(C)]
pub struct OfxMemorySuiteV1 {
    pub memoryAlloc: unsafe extern "C" fn(*mut c_void, usize, *mut *mut c_void) -> OfxStatus,
    pub memoryFree: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
}

pub type OfxThreadFunctionV1 = unsafe extern "C" fn(c_uint, c_uint, *mut c_void);

#[repr(C)]
pub struct OfxMultiThreadSuiteV1 {
    pub multiThread: unsafe extern "C" fn(Option<OfxThreadFunctionV1>, c_uint, *mut c_void) -> OfxStatus,
    pub multiThreadNumCPUs: unsafe extern "C" fn(*mut c_uint) -> OfxStatus,
    pub multiThreadIndex: unsafe extern "C" fn(*mut c_uint) -> OfxStatus,
    pub multiThreadIsSpawnedThread: unsafe extern "C" fn() -> c_int,
    pub mutexCreate: unsafe extern "C" fn(*mut OfxMutexHandle, c_int) -> OfxStatus,
    pub mutexDestroy: unsafe extern "C" fn(OfxMutexHandle) -> OfxStatus,
    pub mutexLock: unsafe extern "C" fn(OfxMutexHandle) -> OfxStatus,
    pub mutexUnLock: unsafe extern "C" fn(OfxMutexHandle) -> OfxStatus,
    pub mutexTryLock: unsafe extern "C" fn(OfxMutexHandle) -> OfxStatus,
}

#[repr(C)]
pub struct OfxMessageSuiteV1 {
    pub message: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char, ...) -> OfxStatus,
}

#[repr(C)]
pub struct OfxMessageSuiteV2 {
    pub message: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char, ...) -> OfxStatus,
    pub setPersistentMessage: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char, ...) -> OfxStatus,
    pub clearPersistentMessage: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
}

/// The interact (overlay) suite (ofxInteract.h).
#[repr(C)]
pub struct OfxInteractSuiteV1 {
    pub interactSwapBuffers: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
    pub interactRedraw: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
    pub interactGetPropertySet: unsafe extern "C" fn(*mut c_void, *mut OfxPropertySetHandle) -> OfxStatus,
}

// ---- OpenFX 1.5 draw suite (ofxDrawSuite.h, same copyright and licence): what an overlay draws with instead of OpenGL.

pub type OfxInteractHandle = *mut c_void;
pub type OfxDrawContextHandle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfxPointD {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfxRGBAColourF {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// `OfxStandardColour`.
pub const kOfxStandardColourOverlayBackground: c_int = 0;
pub const kOfxStandardColourOverlayActive: c_int = 1;
pub const kOfxStandardColourOverlaySelected: c_int = 2;
pub const kOfxStandardColourOverlayDeselected: c_int = 3;
pub const kOfxStandardColourOverlayMarqueeFG: c_int = 4;
pub const kOfxStandardColourOverlayMarqueeBG: c_int = 5;
pub const kOfxStandardColourOverlayText: c_int = 6;
/// `OfxDrawLineStipplePattern`.
pub const kOfxDrawLineStipplePatternSolid: c_int = 0;
pub const kOfxDrawLineStipplePatternDot: c_int = 1;
pub const kOfxDrawLineStipplePatternDash: c_int = 2;
pub const kOfxDrawLineStipplePatternAltDash: c_int = 3;
pub const kOfxDrawLineStipplePatternDotDash: c_int = 4;
/// `OfxDrawPrimitive`.
pub const kOfxDrawPrimitiveLines: c_int = 0;
pub const kOfxDrawPrimitiveLineStrip: c_int = 1;
pub const kOfxDrawPrimitiveLineLoop: c_int = 2;
pub const kOfxDrawPrimitiveRectangle: c_int = 3;
pub const kOfxDrawPrimitivePolygon: c_int = 4;
pub const kOfxDrawPrimitiveEllipse: c_int = 5;
/// `OfxDrawTextAlignment` (flags).
pub const kOfxDrawTextAlignmentLeft: c_int = 0x0001;
pub const kOfxDrawTextAlignmentRight: c_int = 0x0002;
pub const kOfxDrawTextAlignmentTop: c_int = 0x0004;
pub const kOfxDrawTextAlignmentBottom: c_int = 0x0008;
pub const kOfxDrawTextAlignmentBaseline: c_int = 0x0010;
pub const kOfxDrawTextAlignmentCenterH: c_int = kOfxDrawTextAlignmentLeft | kOfxDrawTextAlignmentRight;
pub const kOfxDrawTextAlignmentCenterV: c_int = kOfxDrawTextAlignmentTop | kOfxDrawTextAlignmentBaseline;

#[repr(C)]
pub struct OfxDrawSuiteV1 {
    pub getColour: unsafe extern "C" fn(OfxDrawContextHandle, c_int, *mut OfxRGBAColourF) -> OfxStatus,
    pub setColour: unsafe extern "C" fn(OfxDrawContextHandle, *const OfxRGBAColourF) -> OfxStatus,
    pub setLineWidth: unsafe extern "C" fn(OfxDrawContextHandle, f32) -> OfxStatus,
    pub setLineStipple: unsafe extern "C" fn(OfxDrawContextHandle, c_int) -> OfxStatus,
    pub draw: unsafe extern "C" fn(OfxDrawContextHandle, c_int, *const OfxPointD, c_int) -> OfxStatus,
    pub drawText: unsafe extern "C" fn(OfxDrawContextHandle, *const c_char, *const OfxPointD, c_int) -> OfxStatus,
}

/// The parametric (curve) parameter suite (ofxParametricParam.h). Its C `bool` arguments are one byte: `u8` here, so
/// a caller's upper register bits never make an invalid Rust `bool`.
#[repr(C)]
pub struct OfxParametricParameterSuiteV1 {
    pub parametricParamGetValue: unsafe extern "C" fn(OfxParamHandle, c_int, OfxTime, f64, *mut f64) -> OfxStatus,
    pub parametricParamGetNControlPoints: unsafe extern "C" fn(OfxParamHandle, c_int, f64, *mut c_int) -> OfxStatus,
    pub parametricParamGetNthControlPoint: unsafe extern "C" fn(OfxParamHandle, c_int, f64, c_int, *mut f64, *mut f64) -> OfxStatus,
    pub parametricParamSetNthControlPoint: unsafe extern "C" fn(OfxParamHandle, c_int, f64, c_int, f64, f64, u8) -> OfxStatus,
    pub parametricParamAddControlPoint: unsafe extern "C" fn(OfxParamHandle, c_int, f64, f64, f64, u8) -> OfxStatus,
    pub parametricParamDeleteControlPoint: unsafe extern "C" fn(OfxParamHandle, c_int, c_int) -> OfxStatus,
    pub parametricParamDeleteAllControlPoints: unsafe extern "C" fn(OfxParamHandle, c_int) -> OfxStatus,
}

#[repr(C)]
pub struct OfxProgressSuiteV1 {
    pub progressStart: unsafe extern "C" fn(*mut c_void, *const c_char) -> OfxStatus,
    pub progressUpdate: unsafe extern "C" fn(*mut c_void, f64) -> OfxStatus,
    pub progressEnd: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
}

#[repr(C)]
pub struct OfxProgressSuiteV2 {
    pub progressStart: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> OfxStatus,
    pub progressUpdate: unsafe extern "C" fn(*mut c_void, f64) -> OfxStatus,
    pub progressEnd: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
}

/// ofxGPURender.h: textures for a plug-in rendering with OpenGL.
#[repr(C)]
pub struct OfxImageEffectOpenGLRenderSuiteV1 {
    pub clipLoadTexture: unsafe extern "C" fn(OfxImageClipHandle, OfxTime, *const c_char, *const OfxRectD, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipFreeTexture: unsafe extern "C" fn(OfxPropertySetHandle) -> OfxStatus,
    pub flushResources: unsafe extern "C" fn() -> OfxStatus,
}

#[repr(C)]
pub struct OfxTimeLineSuiteV1 {
    pub getTime: unsafe extern "C" fn(*mut c_void, *mut f64) -> OfxStatus,
    pub gotoTime: unsafe extern "C" fn(*mut c_void, f64) -> OfxStatus,
    pub getTimeBounds: unsafe extern "C" fn(*mut c_void, *mut f64, *mut f64) -> OfxStatus,
}

macro_rules! names {
    ($($n:ident = $v:literal;)*) => { $(pub const $n: &CStr = $v;)* };
}

names! {
    // Suites
    kOfxPropertySuite = c"OfxPropertySuite";
    kOfxImageEffectSuite = c"OfxImageEffectSuite";
    kOfxParameterSuite = c"OfxParameterSuite";
    kOfxMemorySuite = c"OfxMemorySuite";
    kOfxMultiThreadSuite = c"OfxMultiThreadSuite";
    kOfxMessageSuite = c"OfxMessageSuite";
    kOfxProgressSuite = c"OfxProgressSuite";
    kOfxTimeLineSuite = c"OfxTimeLineSuite";
    kOfxImageEffectPluginApi = c"OfxImageEffectPluginAPI";
    // Actions
    kOfxActionLoad = c"OfxActionLoad";
    kOfxActionDescribe = c"OfxActionDescribe";
    kOfxActionUnload = c"OfxActionUnload";
    kOfxActionPurgeCaches = c"OfxActionPurgeCaches";
    kOfxActionSyncPrivateData = c"OfxActionSyncPrivateData";
    kOfxActionCreateInstance = c"OfxActionCreateInstance";
    kOfxActionDestroyInstance = c"OfxActionDestroyInstance";
    kOfxActionInstanceChanged = c"OfxActionInstanceChanged";
    kOfxActionBeginInstanceChanged = c"OfxActionBeginInstanceChanged";
    kOfxActionEndInstanceChanged = c"OfxActionEndInstanceChanged";
    kOfxImageEffectActionDescribeInContext = c"OfxImageEffectActionDescribeInContext";
    kOfxImageEffectActionGetRegionOfDefinition = c"OfxImageEffectActionGetRegionOfDefinition";
    kOfxImageEffectActionGetRegionsOfInterest = c"OfxImageEffectActionGetRegionsOfInterest";
    kOfxImageEffectActionGetClipPreferences = c"OfxImageEffectActionGetClipPreferences";
    kOfxImageEffectActionIsIdentity = c"OfxImageEffectActionIsIdentity";
    kOfxImageEffectActionRender = c"OfxImageEffectActionRender";
    kOfxImageEffectActionBeginSequenceRender = c"OfxImageEffectActionBeginSequenceRender";
    kOfxImageEffectActionEndSequenceRender = c"OfxImageEffectActionEndSequenceRender";
    // Generic properties
    kOfxPropAPIVersion = c"OfxPropAPIVersion";
    kOfxPropType = c"OfxPropType";
    kOfxPropName = c"OfxPropName";
    kOfxPropLabel = c"OfxPropLabel";
    kOfxPropShortLabel = c"OfxPropShortLabel";
    kOfxPropLongLabel = c"OfxPropLongLabel";
    kOfxPropVersion = c"OfxPropVersion";
    kOfxPropVersionLabel = c"OfxPropVersionLabel";
    kOfxPropPluginDescription = c"OfxPropPluginDescription";
    kOfxPropTime = c"OfxPropTime";
    kOfxPropIsInteractive = c"OfxPropIsInteractive";
    kOfxPropInstanceData = c"OfxPropInstanceData";
    kOfxPropChangeReason = c"OfxPropChangeReason";
    kOfxPluginPropFilePath = c"OfxPluginPropFilePath";
    kOfxChangeUserEdited = c"OfxChangeUserEdited";
    kOfxChangePluginEdited = c"OfxChangePluginEdited";
    kOfxChangeTime = c"OfxChangeTime";
    kOfxTypeImageEffectHost = c"OfxTypeImageEffectHost";
    kOfxTypeImageEffect = c"OfxTypeImageEffect";
    kOfxTypeImageEffectInstance = c"OfxTypeImageEffectInstance";
    kOfxTypeParameter = c"OfxTypeParameter";
    kOfxTypeParameterInstance = c"OfxTypeParameterInstance";
    kOfxTypeClip = c"OfxTypeClip";
    kOfxTypeImage = c"OfxTypeImage";
    // Image effect
    kOfxImageEffectPropSupportedContexts = c"OfxImageEffectPropSupportedContexts";
    kOfxImageEffectPropContext = c"OfxImageEffectPropContext";
    kOfxImageEffectContextFilter = c"OfxImageEffectContextFilter";
    kOfxImageEffectContextGeneral = c"OfxImageEffectContextGeneral";
    kOfxImageEffectContextTransition = c"OfxImageEffectContextTransition";
    kOfxImageEffectContextGenerator = c"OfxImageEffectContextGenerator";
    kOfxImageEffectPluginPropGrouping = c"OfxImageEffectPluginPropGrouping";
    kOfxImageEffectPropSupportedPixelDepths = c"OfxImageEffectPropSupportedPixelDepths";
    kOfxImageEffectPropSupportedComponents = c"OfxImageEffectPropSupportedComponents";
    kOfxImageEffectPropPixelDepth = c"OfxImageEffectPropPixelDepth";
    kOfxImageEffectPropComponents = c"OfxImageEffectPropComponents";
    kOfxImageClipPropUnmappedPixelDepth = c"OfxImageClipPropUnmappedPixelDepth";
    kOfxImageClipPropUnmappedComponents = c"OfxImageClipPropUnmappedComponents";
    kOfxImageEffectPropPreMultiplication = c"OfxImageEffectPropPreMultiplication";
    kOfxImageOpaque = c"OfxImageOpaque";
    kOfxImagePreMultiplied = c"OfxImageAlphaPremultiplied";
    kOfxBitDepthByte = c"OfxBitDepthByte";
    kOfxBitDepthShort = c"OfxBitDepthShort";
    kOfxBitDepthHalf = c"OfxBitDepthHalf";
    kOfxBitDepthFloat = c"OfxBitDepthFloat";
    kOfxImageComponentRGBA = c"OfxImageComponentRGBA";
    kOfxImageEffectPropSupportsMultipleClipDepths = c"OfxImageEffectPropSupportsMultipleClipDepths";
    kOfxImageEffectPropSupportsMultipleClipPARs = c"OfxImageEffectPropSupportsMultipleClipPARs";
    kOfxImageEffectPropSupportsMultiResolution = c"OfxImageEffectPropSupportsMultiResolution";
    kOfxImageEffectPropSupportsTiles = c"OfxImageEffectPropSupportsTiles";
    kOfxImageEffectPropTemporalClipAccess = c"OfxImageEffectPropTemporalClipAccess";
    kOfxImageEffectPropSupportsOverlays = c"OfxImageEffectPropSupportsOverlays";
    kOfxImageEffectHostPropIsBackground = c"OfxImageEffectHostPropIsBackground";
    kOfxImageEffectPropSetableFrameRate = c"OfxImageEffectPropSetableFrameRate";
    kOfxImageEffectPropSetableFielding = c"OfxImageEffectPropSetableFielding";
    kOfxImageEffectInstancePropSequentialRender = c"OfxImageEffectInstancePropSequentialRender";
    kOfxImageEffectPropSequentialRenderStatus = c"OfxImageEffectPropSequentialRenderStatus";
    kOfxImageEffectPropInteractiveRenderStatus = c"OfxImageEffectPropInteractiveRenderStatus";
    kOfxImageEffectPropRenderQualityDraft = c"OfxImageEffectPropRenderQualityDraft";
    kOfxImageEffectHostPropNativeOrigin = c"OfxImageEffectHostPropNativeOrigin";
    kOfxHostNativeOriginBottomLeft = c"kOfxImageEffectHostPropNativeOriginBottomLeft";
    kOfxImageEffectPropProjectSize = c"OfxImageEffectPropProjectSize";
    kOfxImageEffectPropProjectOffset = c"OfxImageEffectPropProjectOffset";
    kOfxImageEffectPropProjectExtent = c"OfxImageEffectPropProjectExtent";
    kOfxImageEffectPropProjectPixelAspectRatio = c"OfxImageEffectPropPixelAspectRatio";
    kOfxImageEffectInstancePropEffectDuration = c"OfxImageEffectInstancePropEffectDuration";
    kOfxImageEffectPropFrameRate = c"OfxImageEffectPropFrameRate";
    kOfxImageEffectPropFrameRange = c"OfxImageEffectPropFrameRange";
    kOfxImageEffectPropFrameStep = c"OfxImageEffectPropFrameStep";
    kOfxImageEffectPropUnmappedFrameRange = c"OfxImageEffectPropUnmappedFrameRange";
    kOfxImageEffectPropUnmappedFrameRate = c"OfxImageEffectPropUnmappedFrameRate";
    kOfxImageClipPropOptional = c"OfxImageClipPropOptional";
    kOfxImageClipPropIsMask = c"OfxImageClipPropIsMask";
    // OFX 1.5 colour management (ofxColour.h).
    kOfxImageEffectPropColourManagementStyle = c"OfxImageEffectPropColourManagementStyle";
    kOfxImageEffectPropColourManagementAvailableConfigs = c"OfxImageEffectPropColourManagementAvailableConfigs";
    kOfxImageEffectPropColourManagementConfig = c"OfxImageEffectPropColourManagementConfig";
    kOfxImageClipPropColourspace = c"OfxImageClipPropColourspace";
    kOfxImageClipPropPreferredColourspaces = c"OfxImageClipPropPreferredColourspaces";
    kOfxImageEffectActionGetOutputColourspace = c"OfxImageEffectActionGetOutputColourspace";
    // ofxGPURender.h: OpenGL render. (The detached action's string really has the "k" prefix.)
    kOfxOpenGLRenderSuite = c"OfxImageEffectOpenGLRenderSuite";
    kOfxImageEffectPropOpenGLRenderSupported = c"OfxImageEffectPropOpenGLRenderSupported";
    kOfxImageEffectPropCPURenderSupported = c"OfxImageEffectPropCPURenderSupported";
    kOfxOpenGLPropPixelDepth = c"OfxOpenGLPropPixelDepth";
    kOfxImageEffectPropOpenGLEnabled = c"OfxImageEffectPropOpenGLEnabled";
    kOfxImageEffectPropOpenGLTextureIndex = c"OfxImageEffectPropOpenGLTextureIndex";
    kOfxImageEffectPropOpenGLTextureTarget = c"OfxImageEffectPropOpenGLTextureTarget";
    kOfxActionOpenGLContextAttached = c"OfxActionOpenGLContextAttached";
    kOfxActionOpenGLContextDetached = c"kOfxActionOpenGLContextDetached";
    kOfxImageClipPropFieldOrder = c"OfxImageClipPropFieldOrder";
    kOfxImageClipPropConnected = c"OfxImageClipPropConnected";
    kOfxImageClipPropContinuousSamples = c"OfxImageClipPropContinuousSamples";
    kOfxImagePropPixelAspectRatio = c"OfxImagePropPixelAspectRatio";
    kOfxImagePropData = c"OfxImagePropData";
    kOfxImagePropBounds = c"OfxImagePropBounds";
    kOfxImagePropRegionOfDefinition = c"OfxImagePropRegionOfDefinition";
    kOfxImagePropRowBytes = c"OfxImagePropRowBytes";
    kOfxImagePropField = c"OfxImagePropField";
    kOfxImagePropUniqueIdentifier = c"OfxImagePropUniqueIdentifier";
    kOfxImageEffectPropRenderScale = c"OfxImageEffectPropRenderScale";
    kOfxImageFieldNone = c"OfxFieldNone";
    kOfxImageEffectPropFieldToRender = c"OfxImageEffectPropFieldToRender";
    kOfxImageEffectPropRenderWindow = c"OfxImageEffectPropRenderWindow";
    kOfxImageEffectPropRegionOfDefinition = c"OfxImageEffectPropRegionOfDefinition";
    kOfxImageEffectFrameVarying = c"OfxImageEffectFrameVarying";
    kOfxImageEffectOutputClipName = c"Output";
    kOfxImageEffectSimpleSourceClipName = c"Source";
    kOfxImageEffectTransitionSourceFromClipName = c"SourceFrom";
    kOfxImageEffectTransitionSourceToClipName = c"SourceTo";
    kOfxImageEffectTransitionParamName = c"Transition";
    // Parameters
    kOfxParamTypeInteger = c"OfxParamTypeInteger";
    kOfxParamTypeDouble = c"OfxParamTypeDouble";
    kOfxParamTypeBoolean = c"OfxParamTypeBoolean";
    kOfxParamTypeChoice = c"OfxParamTypeChoice";
    kOfxParamTypeRGBA = c"OfxParamTypeRGBA";
    kOfxParamTypeRGB = c"OfxParamTypeRGB";
    kOfxParamTypeDouble2D = c"OfxParamTypeDouble2D";
    kOfxParamTypeInteger2D = c"OfxParamTypeInteger2D";
    kOfxParamTypeDouble3D = c"OfxParamTypeDouble3D";
    kOfxParamTypeInteger3D = c"OfxParamTypeInteger3D";
    kOfxParamTypeString = c"OfxParamTypeString";
    kOfxParamTypeCustom = c"OfxParamTypeCustom";
    kOfxParamTypeGroup = c"OfxParamTypeGroup";
    kOfxParamTypePage = c"OfxParamTypePage";
    kOfxParamTypePushButton = c"OfxParamTypePushButton";
    kOfxParamPropType = c"OfxParamPropType";
    kOfxParamPropDefault = c"OfxParamPropDefault";
    kOfxParamPropMin = c"OfxParamPropMin";
    kOfxParamPropMax = c"OfxParamPropMax";
    kOfxParamPropDisplayMin = c"OfxParamPropDisplayMin";
    kOfxParamPropDisplayMax = c"OfxParamPropDisplayMax";
    kOfxParamPropChoiceOption = c"OfxParamPropChoiceOption";
    kOfxParamPropParent = c"OfxParamPropParent";
    kOfxParamPropSecret = c"OfxParamPropSecret";
    kOfxParamPropEnabled = c"OfxParamPropEnabled";
    kOfxParamPropHint = c"OfxParamPropHint";
    kOfxParamPropScriptName = c"OfxParamPropScriptName";
    kOfxParamPropStringMode = c"OfxParamPropStringMode";
    kOfxParamStringIsSingleLine = c"OfxParamStringIsSingleLine";
    kOfxParamStringIsMultiLine = c"OfxParamStringIsMultiLine";
    kOfxParamPropAnimates = c"OfxParamPropAnimates";
    kOfxParamPropIsAnimating = c"OfxParamPropIsAnimating";
    kOfxParamPropPersistant = c"OfxParamPropPersistant";
    kOfxParamPropEvaluateOnChange = c"OfxParamPropEvaluateOnChange";
    kOfxParamPropDoubleType = c"OfxParamPropDoubleType";
    kOfxParamDoubleTypePlain = c"OfxParamDoubleTypePlain";
    kOfxParamPropGroupOpen = c"OfxParamPropGroupOpen";
    kOfxParamPropPageChild = c"OfxParamPropPageChild";
    kOfxParamHostPropSupportsCustomAnimation = c"OfxParamHostPropSupportsCustomAnimation";
    kOfxParamHostPropSupportsStringAnimation = c"OfxParamHostPropSupportsStringAnimation";
    kOfxParamHostPropSupportsBooleanAnimation = c"OfxParamHostPropSupportsBooleanAnimation";
    kOfxParamHostPropSupportsChoiceAnimation = c"OfxParamHostPropSupportsChoiceAnimation";
    kOfxParamHostPropSupportsCustomInteract = c"OfxParamHostPropSupportsCustomInteract";
    kOfxParamHostPropSupportsParametricAnimation = c"OfxParamHostPropSupportsParametricAnimation";
    kOfxParamHostPropMaxParameters = c"OfxParamHostPropMaxParameters";
    kOfxParamHostPropMaxPages = c"OfxParamHostPropMaxPages";
    kOfxParamHostPropPageRowColumnCount = c"OfxParamHostPropPageRowColumnCount";
    // Messages
    kOfxMessageError = c"OfxMessageError";
    kOfxMessageWarning = c"OfxMessageWarning";
    kOfxMessageMessage = c"OfxMessageMessage";
    kOfxMessageFatal = c"OfxMessageFatal";
    kOfxMessageQuestion = c"OfxMessageQuestion";
    // Temporal access
    kOfxImageEffectActionGetFramesNeeded = c"OfxImageEffectActionGetFramesNeeded";
    kOfxImageEffectActionGetTimeDomain = c"OfxImageEffectActionGetTimeDomain";
    kOfxImageClipPropFrameRange_ = c"OfxImageClipPropFrameRange_";
    // Interacts (ofxInteract.h, ofxKeySyms.h) and the draw suite (ofxDrawSuite.h)
    kOfxInteractSuite = c"OfxInteractSuite";
    kOfxDrawSuite = c"OfxDrawSuite";
    kOfxImageEffectPluginPropOverlayInteractV1 = c"OfxImageEffectPluginPropOverlayInteractV1";
    kOfxImageEffectPluginPropOverlayInteractV2 = c"OfxImageEffectPluginPropOverlayInteractV2";
    kOfxParamPropInteractV1 = c"OfxParamPropInteractV1";
    kOfxParamPropInteractSize = c"OfxParamPropInteractSize";
    kOfxParamPropInteractSizeAspect = c"OfxParamPropInteractSizeAspect";
    kOfxParamPropInteractMinimumSize = c"OfxParamPropInteractMinimumSize";
    kOfxParamPropInteractPreferedSize = c"OfxParamPropInteractPreferedSize";
    kOfxTypeInteract = c"OfxTypeInteract";
    kOfxTypeInteractInstance = c"OfxTypeInteractInstance";
    kOfxPropEffectInstance = c"OfxPropEffectInstance";
    kOfxInteractActionDraw = c"OfxInteractActionDraw";
    kOfxInteractActionPenMotion = c"OfxInteractActionPenMotion";
    kOfxInteractActionPenDown = c"OfxInteractActionPenDown";
    kOfxInteractActionPenUp = c"OfxInteractActionPenUp";
    kOfxInteractActionKeyDown = c"OfxInteractActionKeyDown";
    kOfxInteractActionKeyUp = c"OfxInteractActionKeyUp";
    kOfxInteractActionKeyRepeat = c"OfxInteractActionKeyRepeat";
    kOfxInteractActionGainFocus = c"OfxInteractActionGainFocus";
    kOfxInteractActionLoseFocus = c"OfxInteractActionLoseFocus";
    kOfxInteractPropPixelScale = c"OfxInteractPropPixelScale";
    kOfxInteractPropBackgroundColour = c"OfxInteractPropBackgroundColour";
    kOfxInteractPropSuggestedColour = c"OfxInteractPropSuggestedColour";
    kOfxInteractPropPenPosition = c"OfxInteractPropPenPosition";
    kOfxInteractPropPenViewportPosition = c"OfxInteractPropPenViewportPosition";
    kOfxInteractPropPenPressure = c"OfxInteractPropPenPressure";
    kOfxInteractPropBitDepth = c"OfxInteractPropBitDepth";
    kOfxInteractPropHasAlpha = c"OfxInteractPropHasAlpha";
    kOfxInteractPropViewportSize = c"OfxInteractPropViewport";
    kOfxInteractPropSlaveToParam = c"OfxInteractPropSlaveToParam";
    kOfxInteractPropDrawContext = c"OfxInteractPropDrawContext";
    kOfxPropKeySym = c"kOfxPropKeySym";
    kOfxPropKeyString = c"kOfxPropKeyString";
    // Parametric parameters (ofxParametricParam.h)
    kOfxParametricParameterSuite = c"OfxParametricParameterSuite";
    kOfxParamTypeParametric = c"OfxParamTypeParametric";
    kOfxParamPropParametricDimension = c"OfxParamPropParametricDimension";
    kOfxParamPropParametricUIColour = c"OfxParamPropParametricUIColour";
    kOfxParamPropParametricInteractBackground = c"OfxParamPropParametricInteractBackground";
    kOfxParamPropParametricRange = c"OfxParamPropParametricRange";
    kOfxParamPropDimensionLabel = c"OfxParamPropDimensionLabel";
}
