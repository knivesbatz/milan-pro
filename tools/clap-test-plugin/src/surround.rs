//! Buses: the multichannel test plug-ins. Each channel is scaled by a gain of its own speaker (FL 0.1, FR 0.2, FC 0.3,
//! LFE 0.4, BL 0.5, BR 0.6, SL 0.7, SR 0.8; a mono port 0.9), times the Gain parameter, after a 16-sample delay
//! (its latency), so a host's channel order can be checked:
//! - "Milan Test CLAP Surround": mono, stereo, 5.1 and 7.1 through `clap.configurable-audio-ports`, keeping the
//!   channel map the host asks for, with `clap.surround`;
//! - "Milan Test CLAP Configs": the same four through `clap.audio-ports-config` (no configurable ports), its 7.1 in its
//!   own order (FL FR FC LFE SL SR BL BR) as `clap.surround` reports it;
//! - "Milan Test CLAP Mono": a mono port only.
use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::*;
use clap_sys::ext::audio_ports_config::*;
use clap_sys::ext::configurable_audio_ports::*;
use clap_sys::ext::latency::*;
use clap_sys::ext::params::*;
use clap_sys::ext::state::*;
use clap_sys::ext::surround::*;
use clap_sys::host::clap_host;
use clap_sys::id::clap_id;
use clap_sys::plugin::*;
use clap_sys::process::*;
use clap_sys::stream::*;
use clap_sys::version::CLAP_VERSION;
use crate::{Features, put};

pub const DELAY: usize = 16;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Configurable,
    Configs,
    Mono,
}

const KINDS: [(Kind, &CStr, &CStr); 3] = [
    (Kind::Configurable, c"com.meridiannle.test.clapsurround", c"Milan Test CLAP Surround"),
    (Kind::Configs, c"com.meridiannle.test.clapconfigs", c"Milan Test CLAP Configs"),
    (Kind::Mono, c"com.meridiannle.test.clapmono", c"Milan Test CLAP Mono"),
];

static FEATURES: Features = Features([c"audio-effect".as_ptr(), c"surround".as_ptr(), std::ptr::null()]);

const fn descriptor(i: usize) -> clap_plugin_descriptor {
    clap_plugin_descriptor {
        clap_version: CLAP_VERSION,
        id: KINDS[i].1.as_ptr(),
        name: KINDS[i].2.as_ptr(),
        vendor: c"Milan Test".as_ptr(),
        url: c"https://github.com/MeridianNLE".as_ptr(),
        manual_url: c"https://github.com/MeridianNLE".as_ptr(),
        support_url: c"https://github.com/MeridianNLE".as_ptr(),
        version: c"1.0.0".as_ptr(),
        description: c"A gain per speaker with a 16-sample delay, for Milan Pro's bus tests".as_ptr(),
        features: FEATURES.0.as_ptr(),
    }
}

pub static DESCRIPTORS: [clap_plugin_descriptor; 3] = [descriptor(0), descriptor(1), descriptor(2)];

/// The gain of speaker `id` (a CLAP surround id); a mono port's channel is 0.9.
fn speaker_gain(id: u8) -> f32 {
    match id as u32 {
        CLAP_SURROUND_FL => 0.1,
        CLAP_SURROUND_FR => 0.2,
        CLAP_SURROUND_FC => 0.3,
        CLAP_SURROUND_LFE => 0.4,
        CLAP_SURROUND_BL => 0.5,
        CLAP_SURROUND_BR => 0.6,
        CLAP_SURROUND_SL => 0.7,
        CLAP_SURROUND_SR => 0.8,
        _ => 0.0,
    }
}

const FL: u8 = CLAP_SURROUND_FL as u8;
const FR: u8 = CLAP_SURROUND_FR as u8;
const FC: u8 = CLAP_SURROUND_FC as u8;
const LFE: u8 = CLAP_SURROUND_LFE as u8;
const BL: u8 = CLAP_SURROUND_BL as u8;
const BR: u8 = CLAP_SURROUND_BR as u8;
const SL: u8 = CLAP_SURROUND_SL as u8;
const SR: u8 = CLAP_SURROUND_SR as u8;

/// The channel map a kind uses for `ch` channels by default (`Configs` lists its 7.1 sides first).
fn default_map(kind: Kind, ch: u32) -> Vec<u8> {
    match ch {
        2 => vec![FL, FR],
        6 => vec![FL, FR, FC, LFE, BL, BR],
        8 if kind == Kind::Configs => vec![FL, FR, FC, LFE, SL, SR, BL, BR],
        8 => vec![FL, FR, FC, LFE, BL, BR, SL, SR],
        _ => Vec::new(),
    }
}

struct State {
    kind: Kind,
    gain: f64,
    ch: u32,
    map: Vec<u8>,
    lines: Vec<Vec<f32>>,
    pos: usize,
}

#[repr(C)]
struct Plugin {
    raw: clap_plugin,
    state: Mutex<State>,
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

unsafe extern "C" fn activate(p: *const clap_plugin, _rate: f64, _min: u32, _max: u32) -> bool {
    let mut s = lock(&unsafe { me(p) }.state);
    s.lines = vec![vec![0.0; DELAY]; s.ch as usize];
    s.pos = 0;
    true
}

unsafe extern "C" fn deactivate(_p: *const clap_plugin) {}

unsafe extern "C" fn start_processing(_p: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn stop_processing(_p: *const clap_plugin) {}

unsafe extern "C" fn reset(p: *const clap_plugin) {
    let mut s = lock(&unsafe { me(p) }.state);
    s.lines.iter_mut().for_each(|l| l.fill(0.0));
    s.pos = 0;
}

unsafe fn read_gain(s: &mut State, ev: *const clap_input_events) {
    unsafe {
        let Some(e) = ev.as_ref() else { return };
        for i in 0..e.size.map_or(0, |f| f(ev)) {
            let h = e.get.map_or(std::ptr::null(), |g| g(ev, i));
            if !h.is_null() && (*h).space_id == CLAP_CORE_EVENT_SPACE_ID && (*h).type_ == CLAP_EVENT_PARAM_VALUE {
                let v = &*(h as *const clap_event_param_value);
                if v.param_id == 0 {
                    s.gain = v.value.clamp(0.0, 2.0);
                }
            }
        }
    }
}

unsafe extern "C" fn process(p: *const clap_plugin, pr: *const clap_process) -> clap_process_status {
    unsafe {
        let pr = &*pr;
        let mut s = lock(&me(p).state);
        read_gain(&mut s, pr.in_events);
        if pr.audio_inputs_count < 1 || pr.audio_outputs_count < 1 {
            return CLAP_PROCESS_CONTINUE;
        }
        let (inp, out) = (&*pr.audio_inputs, &*pr.audio_outputs);
        let ch = s.ch as usize;
        if inp.channel_count as usize != ch || out.channel_count as usize != ch || inp.data32.is_null() || out.data32.is_null() {
            return CLAP_PROCESS_ERROR;
        }
        let gains: Vec<f32> =
            (0..ch).map(|c| s.gain as f32 * if ch == 1 { 0.9 } else { speaker_gain(s.map.get(c).copied().unwrap_or(255)) }).collect();
        let ic = std::slice::from_raw_parts(inp.data32, ch);
        let oc = std::slice::from_raw_parts(out.data32, ch);
        for k in 0..pr.frames_count as usize {
            let pos = s.pos;
            for c in 0..ch {
                let x = *ic[c].add(k);
                let d = std::mem::replace(&mut s.lines[c][pos], x);
                *oc[c].add(k) = d * gains[c];
            }
            s.pos = (pos + 1) % DELAY;
        }
    }
    CLAP_PROCESS_CONTINUE
}

unsafe extern "C" fn get_extension(p: *const clap_plugin, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    let kind = lock(&unsafe { me(p) }.state).kind;
    if id == CLAP_EXT_PARAMS {
        &PARAMS as *const _ as *const c_void
    } else if id == CLAP_EXT_AUDIO_PORTS {
        &PORTS as *const _ as *const c_void
    } else if id == CLAP_EXT_LATENCY {
        &LATENCY as *const _ as *const c_void
    } else if id == CLAP_EXT_STATE {
        &STATE as *const _ as *const c_void
    } else if id == CLAP_EXT_SURROUND && kind != Kind::Mono {
        &SURROUND as *const _ as *const c_void
    } else if id == CLAP_EXT_CONFIGURABLE_AUDIO_PORTS && kind == Kind::Configurable {
        &CONFIGURABLE as *const _ as *const c_void
    } else if id == CLAP_EXT_AUDIO_PORTS_CONFIG && kind == Kind::Configs {
        &CONFIGS as *const _ as *const c_void
    } else {
        std::ptr::null()
    }
}

unsafe extern "C" fn on_main_thread(_p: *const clap_plugin) {}

// ---- params: Gain (plain 0..2)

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
    put("Gain", &mut info.name);
    (info.min_value, info.max_value, info.default_value) = (0.0, 2.0, 1.0);
    true
}

unsafe extern "C" fn params_value(p: *const clap_plugin, id: clap_id, out: *mut f64) -> bool {
    if id != 0 {
        return false;
    }
    unsafe { *out = lock(&me(p).state).gain };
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
    unsafe { read_gain(&mut lock(&me(p).state), inp) };
}

static PARAMS: clap_plugin_params = clap_plugin_params {
    count: Some(params_count),
    get_info: Some(params_info),
    get_value: Some(params_value),
    value_to_text: Some(params_text),
    text_to_value: Some(params_parse),
    flush: Some(params_flush),
};

// ---- audio ports, their configurations and the surround channel map

fn port_type(ch: u32) -> *const c_char {
    match ch {
        1 => CLAP_PORT_MONO.as_ptr(),
        2 => CLAP_PORT_STEREO.as_ptr(),
        _ => CLAP_PORT_SURROUND.as_ptr(),
    }
}

unsafe extern "C" fn ports_count(_p: *const clap_plugin, _input: bool) -> u32 {
    1
}

unsafe extern "C" fn ports_get(p: *const clap_plugin, index: u32, input: bool, info: *mut clap_audio_port_info) -> bool {
    if index != 0 {
        return false;
    }
    let ch = lock(&unsafe { me(p) }.state).ch;
    let info = unsafe { &mut *info };
    info.id = 0;
    put(if input { "Input" } else { "Output" }, &mut info.name);
    info.flags = CLAP_AUDIO_PORT_IS_MAIN;
    info.channel_count = ch;
    info.port_type = port_type(ch);
    info.in_place_pair = clap_sys::id::CLAP_INVALID_ID;
    true
}

static PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports { count: Some(ports_count), get: Some(ports_get) };

/// The channel count and map of a configuration request pair (input and output alike), when it is one it takes.
unsafe fn requested(reqs: *const clap_audio_port_configuration_request, n: u32) -> Option<(u32, Vec<u8>)> {
    let reqs = unsafe { std::slice::from_raw_parts(reqs, n as usize) };
    let first = reqs.first()?;
    let ch = first.channel_count;
    if ![1, 2, 6, 8].contains(&ch) || reqs.iter().any(|r| r.port_index != 0 || r.channel_count != ch) {
        return None;
    }
    let map = if ch > 2 && !first.port_details.is_null() {
        unsafe { std::slice::from_raw_parts(first.port_details as *const u8, ch as usize) }.to_vec()
    } else {
        default_map(Kind::Configurable, ch)
    };
    Some((ch, map))
}

unsafe extern "C" fn conf_can(_p: *const clap_plugin, reqs: *const clap_audio_port_configuration_request, n: u32) -> bool {
    unsafe { requested(reqs, n) }.is_some()
}

unsafe extern "C" fn conf_apply(p: *const clap_plugin, reqs: *const clap_audio_port_configuration_request, n: u32) -> bool {
    let Some((ch, map)) = (unsafe { requested(reqs, n) }) else { return false };
    let mut s = lock(&unsafe { me(p) }.state);
    (s.ch, s.map) = (ch, map);
    true
}

static CONFIGURABLE: clap_plugin_configurable_audio_ports =
    clap_plugin_configurable_audio_ports { can_apply_configuration: Some(conf_can), apply_configuration: Some(conf_apply) };

const CONFIG_CH: [u32; 4] = [1, 2, 6, 8];

unsafe extern "C" fn configs_count(_p: *const clap_plugin) -> u32 {
    CONFIG_CH.len() as u32
}

unsafe extern "C" fn configs_get(_p: *const clap_plugin, index: u32, config: *mut clap_audio_ports_config) -> bool {
    let Some(&ch) = CONFIG_CH.get(index as usize) else { return false };
    let c = unsafe { &mut *config };
    c.id = ch;
    put(&format!("{ch} channels"), &mut c.name);
    (c.input_port_count, c.output_port_count) = (1, 1);
    (c.has_main_input, c.main_input_channel_count, c.main_input_port_type) = (true, ch, port_type(ch));
    (c.has_main_output, c.main_output_channel_count, c.main_output_port_type) = (true, ch, port_type(ch));
    true
}

unsafe extern "C" fn configs_select(p: *const clap_plugin, id: clap_id) -> bool {
    if !CONFIG_CH.contains(&id) {
        return false;
    }
    let mut s = lock(&unsafe { me(p) }.state);
    (s.ch, s.map) = (id, default_map(Kind::Configs, id));
    true
}

static CONFIGS: clap_plugin_audio_ports_config =
    clap_plugin_audio_ports_config { count: Some(configs_count), get: Some(configs_get), select: Some(configs_select) };

unsafe extern "C" fn mask_supported(_p: *const clap_plugin, mask: u64) -> bool {
    let m = |ids: &[u8]| ids.iter().fold(0u64, |a, &c| a | 1 << c);
    [m(&[FL, FR, FC, LFE, BL, BR]), m(&[FL, FR, FC, LFE, SL, SR]), m(&[FL, FR, FC, LFE, BL, BR, SL, SR])].contains(&mask)
}

unsafe extern "C" fn channel_map(p: *const clap_plugin, _is_input: bool, port: u32, map: *mut u8, cap: u32) -> u32 {
    let s = lock(&unsafe { me(p) }.state);
    if port != 0 || (cap as usize) < s.map.len() {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(s.map.as_ptr(), map, s.map.len()) };
    s.map.len() as u32
}

static SURROUND: clap_plugin_surround = clap_plugin_surround { is_channel_mask_supported: Some(mask_supported), get_channel_map: Some(channel_map) };

// ---- latency and state

unsafe extern "C" fn latency_get(_p: *const clap_plugin) -> u32 {
    DELAY as u32
}

static LATENCY: clap_plugin_latency = clap_plugin_latency { get: Some(latency_get) };

unsafe extern "C" fn state_save(p: *const clap_plugin, stream: *const clap_ostream) -> bool {
    let bytes = lock(&unsafe { me(p) }.state).gain.to_le_bytes();
    unsafe { (*stream).write.expect("write")(stream, bytes.as_ptr() as *const c_void, 8) == 8 }
}

unsafe extern "C" fn state_load(p: *const clap_plugin, stream: *const clap_istream) -> bool {
    let mut bytes = [0u8; 8];
    if unsafe { (*stream).read.expect("read")(stream, bytes.as_mut_ptr() as *mut c_void, 8) } != 8 {
        return false;
    }
    lock(&unsafe { me(p) }.state).gain = f64::from_le_bytes(bytes);
    true
}

static STATE: clap_plugin_state = clap_plugin_state { save: Some(state_save), load: Some(state_load) };

/// A new instance of the plug-in `id`, if it is one of these.
pub fn create(_host: *const clap_host, id: &CStr) -> Option<*const clap_plugin> {
    let i = KINDS.iter().position(|k| k.1 == id)?;
    let kind = KINDS[i].0;
    let ch = if kind == Kind::Mono { 1 } else { 2 };
    let mut p = Box::new(Plugin {
        raw: clap_plugin {
            desc: &DESCRIPTORS[i],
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
        state: Mutex::new(State { kind, gain: 1.0, ch, map: default_map(kind, ch), lines: Vec::new(), pos: 0 }),
    });
    p.raw.plugin_data = &*p as *const Plugin as *mut c_void;
    let raw: *const clap_plugin = &p.raw;
    std::mem::forget(p);
    Some(raw)
}
