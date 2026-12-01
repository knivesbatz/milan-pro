//! Buses: the multichannel test effects (single components). Each channel is scaled by a gain of its own speaker
//! (L 0.1, R 0.2, C 0.3, Lfe 0.4, Ls 0.5, Rs 0.6, Sl 0.7, Sr 0.8, M 0.9) times the Gain parameter (2 x its normalized
//! value), after a delay that is its latency, so a host's channel order can be checked:
//! - "Milan Test Surround": main buses in kMono, kStereo, k51 or k71Music (in and out alike), 32 samples of latency;
//! - "Milan Test Mono": kMono only, no latency.
use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComRef, uid};
use crate::{changes, lock, put16};

pub struct Multi {
    takes: &'static [SpeakerArrangement],
    delay: usize,
    st: Mutex<St>,
}

struct St {
    arr: SpeakerArrangement,
    /// Normalized: gain = 2 x value.
    gain: f64,
    lines: Vec<Vec<f32>>,
    pos: usize,
}

impl Multi {
    pub const SURROUND: TUID = uid(0x4D694C61, 0x6E546573, 0x74537572, 0x72000001);
    pub const MONO: TUID = uid(0x4D694C61, 0x6E546573, 0x744D6F6E, 0x6F000001);
    const SURROUND_TAKES: &'static [SpeakerArrangement] = &[SpeakerArr::kMono, SpeakerArr::kStereo, SpeakerArr::k51, SpeakerArr::k71Music];
    const MONO_TAKES: &'static [SpeakerArrangement] = &[SpeakerArr::kMono];

    pub fn surround() -> Multi {
        Multi::new(Self::SURROUND_TAKES, 32)
    }

    pub fn mono() -> Multi {
        Multi::new(Self::MONO_TAKES, 0)
    }

    fn new(takes: &'static [SpeakerArrangement], delay: usize) -> Multi {
        Multi { takes, delay, st: Mutex::new(St { arr: takes[takes.len().min(2) - 1], gain: 0.5, lines: Vec::new(), pos: 0 }) }
    }
}

/// The gain of speaker bit `bit`.
fn speaker_gain(bit: u32) -> f32 {
    let table = [
        (kSpeakerL, 0.1),
        (kSpeakerR, 0.2),
        (kSpeakerC, 0.3),
        (kSpeakerLfe, 0.4),
        (kSpeakerLs, 0.5),
        (kSpeakerRs, 0.6),
        (kSpeakerSl, 0.7),
        (kSpeakerSr, 0.8),
        (kSpeakerM, 0.9),
    ];
    table.iter().find(|s| s.0 == 1u64 << bit).map_or(0.0, |s| s.1)
}

impl Class for Multi {
    type Interfaces = (IComponent, IAudioProcessor, IEditController);
}

impl IPluginBaseTrait for Multi {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IComponentTrait for Multi {
    unsafe fn getControllerClassId(&self, _class_id: *mut TUID) -> tresult {
        kResultFalse
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kResultOk
    }

    unsafe fn getBusCount(&self, media: MediaType, _dir: BusDirection) -> i32 {
        if media == MediaTypes_::kAudio as MediaType { 1 } else { 0 }
    }

    unsafe fn getBusInfo(&self, media: MediaType, dir: BusDirection, index: i32, bus: *mut BusInfo) -> tresult {
        if media != MediaTypes_::kAudio as MediaType || index != 0 {
            return kInvalidArgument;
        }
        let b = unsafe { &mut *bus };
        b.mediaType = media;
        b.direction = dir;
        b.channelCount = lock(&self.st).arr.count_ones() as i32;
        put16(if dir == BusDirections_::kInput as BusDirection { "Input" } else { "Output" }, &mut b.name);
        b.busType = BusTypes_::kMain as BusType;
        b.flags = BusInfo_::BusFlags_::kDefaultActive as u32;
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _in: *mut RoutingInfo, _out: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(&self, _media: MediaType, _dir: BusDirection, _index: i32, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        if state != 0 {
            let mut st = lock(&self.st);
            st.lines = vec![vec![0.0; self.delay.max(1)]; st.arr.count_ones() as usize];
            st.pos = 0;
        }
        kResultOk
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let (mut b, mut n) = ([0u8; 8], 0);
        unsafe { s.read(b.as_mut_ptr() as *mut c_void, 8, &mut n) };
        if n != 8 {
            return kResultFalse;
        }
        lock(&self.st).gain = f64::from_le_bytes(b);
        kResultOk
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let b = lock(&self.st).gain.to_le_bytes();
        let mut n = 0;
        unsafe { s.write(b.as_ptr() as *mut c_void, 8, &mut n) }
    }
}

impl IAudioProcessorTrait for Multi {
    unsafe fn setBusArrangements(&self, inputs: *mut SpeakerArrangement, num_ins: i32, outputs: *mut SpeakerArrangement, num_outs: i32) -> tresult {
        unsafe {
            if num_ins != 1 || num_outs != 1 || *inputs != *outputs || !self.takes.contains(&*inputs) {
                return kResultFalse;
            }
            lock(&self.st).arr = *inputs;
        }
        kResultTrue
    }

    unsafe fn getBusArrangement(&self, _dir: BusDirection, index: i32, arr: *mut SpeakerArrangement) -> tresult {
        if index != 0 {
            return kInvalidArgument;
        }
        unsafe { *arr = lock(&self.st).arr };
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, size: i32) -> tresult {
        if size == SymbolicSampleSizes_::kSample32 as i32 { kResultOk } else { kResultFalse }
    }

    unsafe fn getLatencySamples(&self) -> u32 {
        self.delay as u32
    }

    unsafe fn setupProcessing(&self, _setup: *mut ProcessSetup) -> tresult {
        kResultOk
    }

    unsafe fn setProcessing(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let data = unsafe { &*data };
        let mut st = lock(&self.st);
        unsafe {
            changes(data, |id, v| {
                if id == 0 {
                    st.gain = v;
                }
            })
        };
        if data.numInputs < 1 || data.numOutputs < 1 || data.numSamples == 0 {
            return kResultOk;
        }
        let (i, o) = unsafe { (&*data.inputs, &*data.outputs) };
        let ch = st.arr.count_ones() as usize;
        if i.numChannels as usize != ch || o.numChannels as usize != ch || st.lines.len() != ch {
            return kResultFalse;
        }
        let bits: Vec<u32> = (0..64).filter(|b| st.arr & (1u64 << b) != 0).collect();
        let gains: Vec<f32> = bits.iter().map(|&b| speaker_gain(b) * (st.gain * 2.0) as f32).collect();
        let n = data.numSamples as usize;
        let (ic, oc) = unsafe { (std::slice::from_raw_parts(i.__field0.channelBuffers32, ch), std::slice::from_raw_parts(o.__field0.channelBuffers32, ch)) };
        for k in 0..n {
            let pos = st.pos;
            for c in 0..ch {
                let x = unsafe { *ic[c].add(k) };
                let y = if self.delay == 0 { x } else { std::mem::replace(&mut st.lines[c][pos], x) };
                unsafe { *oc[c].add(k) = y * gains[c] };
            }
            st.pos = (pos + 1) % self.delay.max(1);
        }
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> u32 {
        self.delay as u32
    }
}

impl IEditControllerTrait for Multi {
    unsafe fn setComponentState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn setState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getParameterCount(&self) -> i32 {
        1
    }

    unsafe fn getParameterInfo(&self, index: i32, info: *mut ParameterInfo) -> tresult {
        if index != 0 {
            return kInvalidArgument;
        }
        let info = unsafe { &mut *info };
        info.id = 0;
        put16("Gain", &mut info.title);
        put16("Gain", &mut info.shortTitle);
        info.stepCount = 0;
        info.defaultNormalizedValue = 0.5;
        info.unitId = kRootUnitId;
        info.flags = ParameterInfo_::ParameterFlags_::kCanAutomate;
        kResultOk
    }

    unsafe fn getParamStringByValue(&self, _id: ParamID, value: ParamValue, string: *mut String128) -> tresult {
        unsafe { put16(&format!("{:.2} x", value * 2.0), &mut *string) };
        kResultOk
    }

    unsafe fn getParamValueByString(&self, _id: ParamID, _string: *mut TChar, _value: *mut ParamValue) -> tresult {
        kResultFalse
    }

    unsafe fn normalizedParamToPlain(&self, _id: ParamID, v: ParamValue) -> ParamValue {
        v * 2.0
    }

    unsafe fn plainParamToNormalized(&self, _id: ParamID, v: ParamValue) -> ParamValue {
        v / 2.0
    }

    unsafe fn getParamNormalized(&self, _id: ParamID) -> ParamValue {
        lock(&self.st).gain
    }

    unsafe fn setParamNormalized(&self, _id: ParamID, _v: ParamValue) -> tresult {
        // The processor takes its values from the parameter changes of each block.
        kResultOk
    }

    unsafe fn setComponentHandler(&self, _handler: *mut IComponentHandler) -> tresult {
        kResultOk
    }

    unsafe fn createView(&self, _name: *const c_char) -> *mut IPlugView {
        std::ptr::null_mut()
    }
}
