//! Side-chain and ramps: "Milan Test Ducker" (a single component). Stereo main buses and a stereo side-chain input bus
//! ("Side-chain", `kAux`, off until the host activates it); no latency. Each sample is
//! `main x (1 - min(1, |aux|)) x 2 x level`, per channel, where `aux` is the side-chain's sample on that channel (none
//! while the aux bus is inactive or not passed) and `level` the Level parameter at that sample: the points of its
//! `IParameterChanges` queue interpolated linearly, from where the last block left it (as the SDK describes them), so
//! a host's in-block ramps show sample by sample.
use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComRef, uid};
use crate::{lock, put16};

pub struct Ducker {
    st: Mutex<St>,
}

struct St {
    /// Normalized Level: the gain is 2 x level.
    level: f64,
    aux_on: bool,
    aux_arr: SpeakerArrangement,
}

impl Ducker {
    pub const CID: TUID = uid(0x4D694C61, 0x6E546573, 0x74447563, 0x6B000001);

    pub fn new() -> Ducker {
        Ducker { st: Mutex::new(St { level: 0.5, aux_on: false, aux_arr: SpeakerArr::kStereo }) }
    }
}

/// The Level parameter (id 0) at each of `n` samples from `from`: its queue's points joined by straight lines.
unsafe fn levels(data: &ProcessData, from: f64, n: usize) -> Vec<f64> {
    let mut pts: Vec<(i32, f64)> = Vec::new();
    unsafe {
        if let Some(pc) = ComRef::from_raw(data.inputParameterChanges) {
            for i in 0..pc.getParameterCount() {
                if let Some(q) = ComRef::from_raw(pc.getParameterData(i)) {
                    if q.getParameterId() != 0 {
                        continue;
                    }
                    for k in 0..q.getPointCount() {
                        let (mut off, mut v) = (0, 0.0);
                        if q.getPoint(k, &mut off, &mut v) == kResultOk {
                            pts.push((off, v));
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::with_capacity(n);
    let (mut at, mut v0, mut next) = (0i32, from, 0usize);
    for k in 0..n as i32 {
        while next < pts.len() && pts[next].0 < k {
            (at, v0) = pts[next];
            next += 1;
        }
        out.push(match pts.get(next) {
            Some(&(o, v)) if o == k => v,
            Some(&(o, v)) => v0 + (v - v0) * (k - at) as f64 / (o - at) as f64,
            None => v0,
        });
    }
    out
}

impl Class for Ducker {
    type Interfaces = (IComponent, IAudioProcessor, IEditController);
}

impl IPluginBaseTrait for Ducker {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IComponentTrait for Ducker {
    unsafe fn getControllerClassId(&self, _class_id: *mut TUID) -> tresult {
        kResultFalse
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kResultOk
    }

    unsafe fn getBusCount(&self, media: MediaType, dir: BusDirection) -> i32 {
        match (media == MediaTypes_::kAudio as MediaType, dir == BusDirections_::kInput as BusDirection) {
            (true, true) => 2,
            (true, false) => 1,
            _ => 0,
        }
    }

    unsafe fn getBusInfo(&self, media: MediaType, dir: BusDirection, index: i32, bus: *mut BusInfo) -> tresult {
        let input = dir == BusDirections_::kInput as BusDirection;
        if media != MediaTypes_::kAudio as MediaType || index < 0 || index > input as i32 {
            return kInvalidArgument;
        }
        let b = unsafe { &mut *bus };
        b.mediaType = media;
        b.direction = dir;
        if index == 1 {
            b.channelCount = lock(&self.st).aux_arr.count_ones() as i32;
            put16("Side-chain", &mut b.name);
            b.busType = BusTypes_::kAux as BusType;
            b.flags = 0;
        } else {
            b.channelCount = 2;
            put16(if input { "Input" } else { "Output" }, &mut b.name);
            b.busType = BusTypes_::kMain as BusType;
            b.flags = BusInfo_::BusFlags_::kDefaultActive as u32;
        }
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _in: *mut RoutingInfo, _out: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(&self, media: MediaType, dir: BusDirection, index: i32, state: TBool) -> tresult {
        if media == MediaTypes_::kAudio as MediaType && dir == BusDirections_::kInput as BusDirection && index == 1 {
            lock(&self.st).aux_on = state != 0;
        }
        kResultOk
    }

    unsafe fn setActive(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let (mut b, mut n) = ([0u8; 8], 0);
        unsafe { s.read(b.as_mut_ptr() as *mut c_void, 8, &mut n) };
        if n != 8 {
            return kResultFalse;
        }
        lock(&self.st).level = f64::from_le_bytes(b);
        kResultOk
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let b = lock(&self.st).level.to_le_bytes();
        let mut n = 0;
        unsafe { s.write(b.as_ptr() as *mut c_void, 8, &mut n) }
    }
}

impl IAudioProcessorTrait for Ducker {
    unsafe fn setBusArrangements(&self, inputs: *mut SpeakerArrangement, num_ins: i32, outputs: *mut SpeakerArrangement, num_outs: i32) -> tresult {
        unsafe {
            if !(1..=2).contains(&num_ins) || num_outs != 1 || *inputs != SpeakerArr::kStereo || *outputs != SpeakerArr::kStereo {
                return kResultFalse;
            }
            if num_ins == 2 {
                let aux = *inputs.add(1);
                if aux != SpeakerArr::kStereo && aux != SpeakerArr::kMono {
                    return kResultFalse;
                }
                lock(&self.st).aux_arr = aux;
            }
        }
        kResultTrue
    }

    unsafe fn getBusArrangement(&self, dir: BusDirection, index: i32, arr: *mut SpeakerArrangement) -> tresult {
        let a = match (dir == BusDirections_::kInput as BusDirection, index) {
            (_, 0) => SpeakerArr::kStereo,
            (true, 1) => lock(&self.st).aux_arr,
            _ => return kInvalidArgument,
        };
        unsafe { *arr = a };
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, size: i32) -> tresult {
        if size == SymbolicSampleSizes_::kSample32 as i32 { kResultOk } else { kResultFalse }
    }

    unsafe fn getLatencySamples(&self) -> u32 {
        0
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
        let n = data.numSamples.max(0) as usize;
        let lv = unsafe { levels(data, st.level, n) };
        if let Some(&last) = lv.last() {
            st.level = last;
        }
        if data.numInputs < 1 || data.numOutputs < 1 || n == 0 {
            return kResultOk;
        }
        let (i, o) = unsafe { (&*data.inputs, &*data.outputs) };
        if i.numChannels != 2 || o.numChannels != 2 {
            return kResultFalse;
        }
        let (ic, oc) =
            unsafe { (std::slice::from_raw_parts(i.__field0.channelBuffers32, 2), std::slice::from_raw_parts(o.__field0.channelBuffers32, 2)) };
        // The side-chain: only while its bus is active and passed.
        let aux: Option<&[*mut f32]> = (st.aux_on && data.numInputs >= 2)
            .then(|| unsafe { &*data.inputs.add(1) })
            .filter(|a| a.numChannels > 0)
            .map(|a| unsafe { std::slice::from_raw_parts(a.__field0.channelBuffers32, a.numChannels as usize) });
        for k in 0..n {
            for c in 0..2 {
                let key = aux.map_or(0.0, |a| unsafe { *a[c.min(a.len() - 1)].add(k) }).abs().min(1.0);
                unsafe { *oc[c].add(k) = *ic[c].add(k) * (1.0 - key) * (2.0 * lv[k]) as f32 };
            }
        }
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> u32 {
        0
    }
}

impl IEditControllerTrait for Ducker {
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
        put16("Level", &mut info.title);
        put16("Level", &mut info.shortTitle);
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
        lock(&self.st).level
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
