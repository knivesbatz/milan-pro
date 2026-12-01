//! Side-chain and ramps: "Milan Test CLAP Ducker". A stereo main input and output, and a stereo side-chain input port
//! ("Side-chain", not `CLAP_AUDIO_PORT_IS_MAIN`); no latency. Each sample is `main x (1 - min(1, |aux|)) x level`, per
//! channel, where `aux` is the side-chain's sample on that channel (none when the host passes only the main port) and
//! `level` the Level parameter (plain 0..2) as its value events set it at their frames, so a host's in-block events
//! show sample by sample.
use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::*;
use clap_sys::ext::params::*;
use clap_sys::ext::state::*;
use clap_sys::host::clap_host;
use clap_sys::id::clap_id;
use clap_sys::plugin::*;
use clap_sys::process::*;
use clap_sys::stream::*;
use clap_sys::version::CLAP_VERSION;
use crate::{Features, put};

pub const ID: &CStr = c"com.meridiannle.test.clapducker";

static FEATURES: Features = Features([c"audio-effect".as_ptr(), c"compressor".as_ptr(), std::ptr::null()]);

pub static DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: ID.as_ptr(),
    name: c"Milan Test CLAP Ducker".as_ptr(),
    vendor: c"Milan Test".as_ptr(),
    url: c"https://github.com/MeridianNLE".as_ptr(),
    manual_url: c"https://github.com/MeridianNLE".as_ptr(),
    support_url: c"https://github.com/MeridianNLE".as_ptr(),
    version: c"1.0.0".as_ptr(),
    description: c"Ducks its input by a side-chain, with a Level followed sample by sample, for Milan Pro's host tests".as_ptr(),
    features: FEATURES.0.as_ptr(),
};

#[repr(C)]
struct Plugin {
    raw: clap_plugin,
    level: Mutex<f64>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

unsafe fn me<'a>(p: *const clap_plugin) -> &'a Plugin {
    unsafe { &*((*p).plugin_data as *const Plugin) }
}

unsafe extern "C" fn init(_p: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn destroy(p: *const clap_plugin) {
    unsafe { drop(Box::from_raw((*p).plugin_data as *mut Plugin)) };
}

unsafe extern "C" fn activate(_p: *const clap_plugin, _rate: f64, _min: u32, _max: u32) -> bool {
    true
}

unsafe extern "C" fn deactivate(_p: *const clap_plugin) {}

unsafe extern "C" fn start_processing(_p: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn stop_processing(_p: *const clap_plugin) {}

unsafe extern "C" fn reset(_p: *const clap_plugin) {}

/// The Level value events of `ev` as (frame, value), in their order.
unsafe fn level_events(ev: *const clap_input_events) -> Vec<(u32, f64)> {
    let mut out = Vec::new();
    unsafe {
        let Some(e) = ev.as_ref() else { return out };
        for i in 0..e.size.map_or(0, |f| f(ev)) {
            let h = e.get.map_or(std::ptr::null(), |g| g(ev, i));
            if !h.is_null() && (*h).space_id == CLAP_CORE_EVENT_SPACE_ID && (*h).type_ == CLAP_EVENT_PARAM_VALUE {
                let v = &*(h as *const clap_event_param_value);
                if v.param_id == 0 {
                    out.push(((*h).time, v.value.clamp(0.0, 2.0)));
                }
            }
        }
    }
    out
}

unsafe extern "C" fn process(p: *const clap_plugin, pr: *const clap_process) -> clap_process_status {
    unsafe {
        let pr = &*pr;
        let mut level = lock(&me(p).level);
        let events = level_events(pr.in_events);
        let n = pr.frames_count as usize;
        if pr.audio_inputs_count < 1 || pr.audio_outputs_count < 1 {
            if let Some(e) = events.last() {
                *level = e.1;
            }
            return CLAP_PROCESS_CONTINUE;
        }
        let (inp, out) = (&*pr.audio_inputs, &*pr.audio_outputs);
        if inp.channel_count != 2 || out.channel_count != 2 || inp.data32.is_null() || out.data32.is_null() {
            return CLAP_PROCESS_ERROR;
        }
        let ic = std::slice::from_raw_parts(inp.data32, 2);
        let oc = std::slice::from_raw_parts(out.data32, 2);
        // The side-chain: the second input port, when the host passes it.
        let aux: Option<&[*mut f32]> = (pr.audio_inputs_count >= 2)
            .then(|| &*pr.audio_inputs.add(1))
            .filter(|a| a.channel_count > 0 && !a.data32.is_null())
            .map(|a| std::slice::from_raw_parts(a.data32, a.channel_count as usize));
        let mut next = 0;
        for k in 0..n {
            while next < events.len() && events[next].0 as usize <= k {
                *level = events[next].1;
                next += 1;
            }
            for c in 0..2 {
                let key = aux.map_or(0.0, |a| *a[c.min(a.len() - 1)].add(k)).abs().min(1.0);
                *oc[c].add(k) = *ic[c].add(k) * (1.0 - key) * *level as f32;
            }
        }
        if let Some(e) = events.get(next..).and_then(|r| r.last()) {
            *level = e.1;
        }
    }
    CLAP_PROCESS_CONTINUE
}

unsafe extern "C" fn get_extension(_p: *const clap_plugin, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_PARAMS {
        &PARAMS as *const _ as *const c_void
    } else if id == CLAP_EXT_AUDIO_PORTS {
        &PORTS as *const _ as *const c_void
    } else if id == CLAP_EXT_STATE {
        &STATE as *const _ as *const c_void
    } else {
        std::ptr::null()
    }
}

unsafe extern "C" fn on_main_thread(_p: *const clap_plugin) {}

// ---- params: Level (plain 0..2)

unsafe extern "C" fn params_count(_p: *const clap_plugin) -> u32 {
    1
}

unsafe extern "C" fn params_info(_p: *const clap_plugin, index: u32, info: *mut clap_param_info) -> bool {
    if index != 0 {
        return false;
    }
    let info = unsafe { &mut *info };
    info.cookie = std::ptr::null_mut();
    put("", &mut info.module);
    info.id = 0;
    info.flags = CLAP_PARAM_IS_AUTOMATABLE;
    put("Level", &mut info.name);
    (info.min_value, info.max_value, info.default_value) = (0.0, 2.0, 1.0);
    true
}

unsafe extern "C" fn params_value(p: *const clap_plugin, id: clap_id, out: *mut f64) -> bool {
    if id != 0 {
        return false;
    }
    unsafe { *out = *lock(&me(p).level) };
    true
}

unsafe extern "C" fn params_text(_p: *const clap_plugin, _id: clap_id, v: f64, buf: *mut c_char, cap: u32) -> bool {
    put(&format!("{v:.2} x"), unsafe { std::slice::from_raw_parts_mut(buf, cap as usize) });
    true
}

unsafe extern "C" fn params_parse(_p: *const clap_plugin, _id: clap_id, _text: *const c_char, _out: *mut f64) -> bool {
    false
}

unsafe extern "C" fn params_flush(p: *const clap_plugin, inp: *const clap_input_events, _out: *const clap_output_events) {
    if let Some(e) = unsafe { level_events(inp) }.last() {
        *lock(&unsafe { me(p) }.level) = e.1;
    }
}

static PARAMS: clap_plugin_params = clap_plugin_params {
    count: Some(params_count),
    get_info: Some(params_info),
    get_value: Some(params_value),
    value_to_text: Some(params_text),
    text_to_value: Some(params_parse),
    flush: Some(params_flush),
};

// ---- audio ports: main in and out, and the side-chain in

unsafe extern "C" fn ports_count(_p: *const clap_plugin, input: bool) -> u32 {
    if input { 2 } else { 1 }
}

unsafe extern "C" fn ports_get(_p: *const clap_plugin, index: u32, input: bool, info: *mut clap_audio_port_info) -> bool {
    if index > input as u32 {
        return false;
    }
    let info = unsafe { &mut *info };
    info.id = index;
    let (name, flags) = match (input, index) {
        (true, 1) => ("Side-chain", 0),
        (true, _) => ("Input", CLAP_AUDIO_PORT_IS_MAIN),
        _ => ("Output", CLAP_AUDIO_PORT_IS_MAIN),
    };
    put(name, &mut info.name);
    info.flags = flags;
    info.channel_count = 2;
    info.port_type = CLAP_PORT_STEREO.as_ptr();
    info.in_place_pair = clap_sys::id::CLAP_INVALID_ID;
    true
}

static PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports { count: Some(ports_count), get: Some(ports_get) };

// ---- state

unsafe extern "C" fn state_save(p: *const clap_plugin, stream: *const clap_ostream) -> bool {
    let bytes = lock(&unsafe { me(p) }.level).to_le_bytes();
    unsafe { (*stream).write.expect("write")(stream, bytes.as_ptr() as *const c_void, 8) == 8 }
}

unsafe extern "C" fn state_load(p: *const clap_plugin, stream: *const clap_istream) -> bool {
    let mut bytes = [0u8; 8];
    if unsafe { (*stream).read.expect("read")(stream, bytes.as_mut_ptr() as *mut c_void, 8) } != 8 {
        return false;
    }
    *lock(&unsafe { me(p) }.level) = f64::from_le_bytes(bytes);
    true
}

static STATE: clap_plugin_state = clap_plugin_state { save: Some(state_save), load: Some(state_load) };

/// A new instance when `id` is this plug-in's.
pub fn create(_host: *const clap_host, id: &CStr) -> Option<*const clap_plugin> {
    if id != ID {
        return None;
    }
    let mut p = Box::new(Plugin {
        raw: clap_plugin {
            desc: &DESCRIPTOR,
            plugin_data: std::ptr::null_mut(),
            init: Some(init),
            destroy: Some(destroy),
            activate: Some(activate),
            deactivate: Some(deactivate),
            start_processing: Some(start_processing),
            stop_processing: Some(stop_processing),
            reset: Some(reset),
            process: Some(process),
            get_extension: Some(get_extension),
            on_main_thread: Some(on_main_thread),
        },
        level: Mutex::new(1.0),
    });
    p.raw.plugin_data = &*p as *const Plugin as *mut c_void;
    let raw: *const clap_plugin = &p.raw;
    std::mem::forget(p);
    Some(raw)
}
