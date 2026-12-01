//! A test plug-in for Milan Pro's CLAP host, written against the raw CLAP C API: "Milan Test CLAP Gain", an audio
//! effect with a Gain parameter (plain 0..2) and a Mute switch, a 32-sample delay line whose latency is reported,
//! state (the two values), and (10.24) a GUI: an embedded Win32 child window filled with a colour, 300 x 200 at scale
//! 1, resizable; a click in it sets Gain to 0.25 (a gesture), reported through `params.flush` or `process`.
//! Buses: three multichannel plug-ins with a gain per speaker (`surround.rs`). Side-chain and ramps: "Milan Test CLAP
//! Ducker", with a side-chain input port and a Level parameter followed sample by sample (`sidechain.rs`).
#![allow(non_upper_case_globals, clippy::missing_safety_doc)]
mod sidechain;
mod surround;
use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::*;
use clap_sys::ext::gui::*;
use clap_sys::ext::latency::*;
use clap_sys::ext::params::*;
use clap_sys::ext::state::*;
use clap_sys::factory::plugin_factory::*;
use clap_sys::host::clap_host;
use clap_sys::id::clap_id;
use clap_sys::plugin::*;
use clap_sys::process::*;
use clap_sys::stream::*;
use clap_sys::version::CLAP_VERSION;

const DELAY: usize = 32;

const ID: &CStr = c"com.meridiannle.test.clapgain";
const NAME: &CStr = c"Milan Test CLAP Gain";
const VENDOR: &CStr = c"Milan Test";
const URL: &CStr = c"https://github.com/MeridianNLE";
const VERSION: &CStr = c"1.0.0";
const DESC: &CStr = c"A gain with a 32-sample delay, for Milan Pro's host tests";
/// The NUL-terminated feature list (a `static` of raw pointers needs a Sync wrapper).
struct Features([*const c_char; 3]);
unsafe impl Sync for Features {}
static FEATURES: Features = Features([c"audio-effect".as_ptr(), c"utility".as_ptr(), std::ptr::null()]);

static DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: ID.as_ptr(),
    name: NAME.as_ptr(),
    vendor: VENDOR.as_ptr(),
    url: URL.as_ptr(),
    manual_url: URL.as_ptr(),
    support_url: URL.as_ptr(),
    version: VERSION.as_ptr(),
    description: DESC.as_ptr(),
    features: FEATURES.0.as_ptr(),
};

struct State {
    gain: f64,
    mute: f64,
    lines: [Vec<f32>; 2],
    pos: usize,
    /// The GUI's changes not reported yet: (parameter, value).
    edits: Vec<(u32, f64)>,
    /// The GUI: its window, scale and size (physical pixels).
    hwnd: usize,
    scale: f64,
    size: (u32, u32),
}

/// The `clap_plugin` the host holds, with our data behind `plugin_data`.
#[repr(C)]
struct Plugin {
    raw: clap_plugin,
    state: Mutex<State>,
    host: *const clap_host,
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
    for l in &mut s.lines {
        l.fill(0.0);
    }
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
    for l in &mut s.lines {
        l.fill(0.0);
    }
    s.pos = 0;
}

unsafe extern "C" fn process(p: *const clap_plugin, pr: *const clap_process) -> clap_process_status {
    unsafe {
        let pr = &*pr;
        let mut s = lock(&me(p).state);
        emit(&mut s, pr.out_events);
        if let Some(ev) = pr.in_events.as_ref() {
            let n = ev.size.map_or(0, |f| f(pr.in_events));
            for i in 0..n {
                let h = ev.get.map_or(std::ptr::null(), |g| g(pr.in_events, i));
                if !h.is_null() && (*h).space_id == CLAP_CORE_EVENT_SPACE_ID && (*h).type_ == CLAP_EVENT_PARAM_VALUE {
                    let e = &*(h as *const clap_event_param_value);
                    match e.param_id {
                        0 => s.gain = e.value.clamp(0.0, 2.0),
                        1 => s.mute = e.value.clamp(0.0, 1.0),
                        _ => {}
                    }
                }
            }
        }
        if pr.audio_inputs_count < 1 || pr.audio_outputs_count < 1 {
            return CLAP_PROCESS_CONTINUE;
        }
        let (inp, out) = (&*pr.audio_inputs, &*pr.audio_outputs);
        if inp.channel_count < 2 || out.channel_count < 2 || inp.data32.is_null() || out.data32.is_null() {
            return CLAP_PROCESS_CONTINUE;
        }
        let n = pr.frames_count as usize;
        let g = if s.mute >= 0.5 { 0.0 } else { s.gain as f32 };
        let ic = std::slice::from_raw_parts(inp.data32, 2);
        let oc = std::slice::from_raw_parts(out.data32, 2);
        for k in 0..n {
            for c in 0..2 {
                let x = *ic[c].add(k);
                let pos = s.pos;
                let d = s.lines[c][pos];
                s.lines[c][pos] = x;
                *oc[c].add(k) = d * g;
            }
            s.pos = (s.pos + 1) % DELAY;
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
    } else if id == CLAP_EXT_LATENCY {
        &LATENCY as *const _ as *const c_void
    } else if id == CLAP_EXT_STATE {
        &STATE as *const _ as *const c_void
    } else if id == CLAP_EXT_GUI {
        &GUI as *const _ as *const c_void
    } else {
        std::ptr::null()
    }
}

unsafe extern "C" fn on_main_thread(_p: *const clap_plugin) {}

// ---- params

unsafe extern "C" fn params_count(_p: *const clap_plugin) -> u32 {
    2
}

fn put(s: &str, dst: &mut [c_char]) {
    for (d, c) in dst.iter_mut().zip(s.bytes().chain([0])) {
        *d = c as c_char;
    }
    if let Some(l) = dst.last_mut() {
        *l = 0;
    }
}

unsafe extern "C" fn params_info(_p: *const clap_plugin, index: u32, info: *mut clap_param_info) -> bool {
    let info = unsafe { &mut *info };
    info.cookie = std::ptr::null_mut();
    put("", &mut info.module);
    match index {
        0 => {
            info.id = 0;
            info.flags = CLAP_PARAM_IS_AUTOMATABLE;
            put("Gain", &mut info.name);
            (info.min_value, info.max_value, info.default_value) = (0.0, 2.0, 1.0);
        }
        1 => {
            info.id = 1;
            info.flags = CLAP_PARAM_IS_AUTOMATABLE | CLAP_PARAM_IS_STEPPED;
            put("Mute", &mut info.name);
            (info.min_value, info.max_value, info.default_value) = (0.0, 1.0, 0.0);
        }
        _ => return false,
    }
    true
}

unsafe extern "C" fn params_value(p: *const clap_plugin, id: clap_id, out: *mut f64) -> bool {
    let s = lock(&unsafe { me(p) }.state);
    unsafe {
        match id {
            0 => *out = s.gain,
            1 => *out = s.mute,
            _ => return false,
        }
    }
    true
}

unsafe extern "C" fn params_text(_p: *const clap_plugin, id: clap_id, v: f64, buf: *mut c_char, cap: u32) -> bool {
    let s = match id {
        0 => format!("{v:.2} x"),
        1 => (if v >= 0.5 { "Muted" } else { "On" }).to_string(),
        _ => return false,
    };
    let dst = unsafe { std::slice::from_raw_parts_mut(buf, cap as usize) };
    put(&s, dst);
    true
}

unsafe extern "C" fn params_parse(_p: *const clap_plugin, _id: clap_id, _text: *const c_char, _out: *mut f64) -> bool {
    false
}

unsafe extern "C" fn params_flush(p: *const clap_plugin, inp: *const clap_input_events, out: *const clap_output_events) {
    let mut s = lock(&unsafe { me(p) }.state);
    unsafe {
        if let Some(ev) = inp.as_ref() {
            for i in 0..ev.size.map_or(0, |f| f(inp)) {
                let h = ev.get.map_or(std::ptr::null(), |g| g(inp, i));
                if !h.is_null() && (*h).space_id == CLAP_CORE_EVENT_SPACE_ID && (*h).type_ == CLAP_EVENT_PARAM_VALUE {
                    let e = &*(h as *const clap_event_param_value);
                    match e.param_id {
                        0 => s.gain = e.value.clamp(0.0, 2.0),
                        1 => s.mute = e.value.clamp(0.0, 1.0),
                        _ => {}
                    }
                }
            }
        }
    }
    emit(&mut s, out);
}

/// The GUI's changes as output events: a gesture round each value.
fn emit(s: &mut State, out: *const clap_output_events) {
    let Some(o) = (unsafe { out.as_ref() }) else { return };
    let Some(push) = o.try_push else { return };
    let header = |type_: u16, size: usize| clap_event_header { size: size as u32, time: 0, space_id: CLAP_CORE_EVENT_SPACE_ID, type_, flags: 0 };
    for (id, v) in s.edits.drain(..) {
        let g = |t| clap_event_param_gesture { header: header(t, std::mem::size_of::<clap_event_param_gesture>()), param_id: id };
        let value = clap_event_param_value {
            header: header(CLAP_EVENT_PARAM_VALUE, std::mem::size_of::<clap_event_param_value>()),
            param_id: id,
            cookie: std::ptr::null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value: v,
        };
        unsafe {
            push(out, &g(CLAP_EVENT_PARAM_GESTURE_BEGIN).header);
            push(out, &value.header);
            push(out, &g(CLAP_EVENT_PARAM_GESTURE_END).header);
        }
    }
}

static PARAMS: clap_plugin_params = clap_plugin_params { count: Some(params_count), get_info: Some(params_info), get_value: Some(params_value), value_to_text: Some(params_text), text_to_value: Some(params_parse), flush: Some(params_flush) };

// ---- audio ports

unsafe extern "C" fn ports_count(_p: *const clap_plugin, _input: bool) -> u32 {
    1
}

unsafe extern "C" fn ports_get(_p: *const clap_plugin, index: u32, input: bool, info: *mut clap_audio_port_info) -> bool {
    if index != 0 {
        return false;
    }
    let info = unsafe { &mut *info };
    info.id = 0;
    put(if input { "Input" } else { "Output" }, &mut info.name);
    info.flags = CLAP_AUDIO_PORT_IS_MAIN;
    info.channel_count = 2;
    info.port_type = CLAP_PORT_STEREO.as_ptr();
    info.in_place_pair = clap_sys::id::CLAP_INVALID_ID;
    true
}

static PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports { count: Some(ports_count), get: Some(ports_get) };

// ---- latency and state

unsafe extern "C" fn latency_get(_p: *const clap_plugin) -> u32 {
    DELAY as u32
}

static LATENCY: clap_plugin_latency = clap_plugin_latency { get: Some(latency_get) };

unsafe extern "C" fn state_save(p: *const clap_plugin, stream: *const clap_ostream) -> bool {
    let s = lock(&unsafe { me(p) }.state);
    let mut bytes = Vec::new();
    bytes.extend(s.gain.to_le_bytes());
    bytes.extend(s.mute.to_le_bytes());
    unsafe {
        let w = (*stream).write.expect("write");
        w(stream, bytes.as_ptr() as *const c_void, bytes.len() as u64) == bytes.len() as i64
    }
}

unsafe extern "C" fn state_load(p: *const clap_plugin, stream: *const clap_istream) -> bool {
    let mut bytes = [0u8; 16];
    let n = unsafe { (*stream).read.expect("read")(stream, bytes.as_mut_ptr() as *mut c_void, 16) };
    if n != 16 {
        return false;
    }
    let mut s = lock(&unsafe { me(p) }.state);
    s.gain = f64::from_le_bytes(bytes[0..8].try_into().unwrap());
    s.mute = f64::from_le_bytes(bytes[8..16].try_into().unwrap());
    true
}

static STATE: clap_plugin_state = clap_plugin_state { save: Some(state_save), load: Some(state_load) };

// ---- the GUI (10.24): a child window of the host's, filled with a colour; a click sets the gain

/// The GUI's size at scale 1.
const GUI_W: u32 = 300;
const GUI_H: u32 = 200;
/// What a click sets the gain to.
pub const CLICK_GAIN: f64 = 0.25;

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const CLASS: &[u16] = &[
        b'M' as u16,
        b'i' as u16,
        b'l' as u16,
        b'a' as u16,
        b'n' as u16,
        b'C' as u16,
        b'l' as u16,
        b'a' as u16,
        b'p' as u16,
        b'V' as u16,
        b'i' as u16,
        b'e' as u16,
        b'w' as u16,
        0,
    ];

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_PAINT => {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let hdc = BeginPaint(hwnd, &mut ps);
                    let brush = CreateSolidBrush(0x00A0_8020); // a teal (0x00BBGGRR)
                    FillRect(hdc, &ps.rcPaint, brush);
                    DeleteObject(brush as _);
                    EndPaint(hwnd, &ps);
                    0
                }
                WM_LBUTTONDOWN => {
                    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const super::Plugin;
                    if let Some(p) = p.as_ref() {
                        super::clicked(p);
                    }
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
    }

    pub unsafe fn create(parent: HWND, w: i32, h: i32, plugin: *const super::Plugin) -> HWND {
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(proc_),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: CLASS.as_ptr(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(0, CLASS.as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, w, h, parent, std::ptr::null_mut(), hinst, std::ptr::null());
            if !hwnd.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, plugin as isize);
            }
            hwnd
        }
    }

    pub unsafe fn resize(hwnd: HWND, w: i32, h: i32) {
        unsafe { MoveWindow(hwnd, 0, 0, w, h, 1) };
    }

    pub unsafe fn show(hwnd: HWND, on: bool) {
        unsafe { ShowWindow(hwnd, if on { SW_SHOWNA } else { SW_HIDE }) };
    }

    pub unsafe fn destroy(hwnd: HWND) {
        unsafe { DestroyWindow(hwnd) };
    }
}

/// A click: the gain goes to `CLICK_GAIN` and the host is asked to flush, so it hears of it while not processing.
fn clicked(p: &Plugin) {
    {
        let mut s = lock(&p.state);
        s.gain = CLICK_GAIN;
        s.edits.push((0, CLICK_GAIN));
    }
    unsafe {
        let host = &*p.host;
        let params = host.get_extension.map_or(std::ptr::null(), |g| g(p.host, CLAP_EXT_PARAMS.as_ptr())) as *const clap_host_params;
        if let Some(f) = params.as_ref().and_then(|e| e.request_flush) {
            f(p.host);
        }
    }
}

fn scaled(s: &State) -> (u32, u32) {
    ((GUI_W as f64 * s.scale).round() as u32, (GUI_H as f64 * s.scale).round() as u32)
}

unsafe extern "C" fn gui_supported(_p: *const clap_plugin, api: *const c_char, floating: bool) -> bool {
    !floating && !api.is_null() && unsafe { CStr::from_ptr(api) } == CLAP_WINDOW_API_WIN32
}

unsafe extern "C" fn gui_preferred(_p: *const clap_plugin, api: *mut *const c_char, floating: *mut bool) -> bool {
    unsafe {
        *api = CLAP_WINDOW_API_WIN32.as_ptr();
        *floating = false;
    }
    true
}

unsafe extern "C" fn gui_create(p: *const clap_plugin, api: *const c_char, floating: bool) -> bool {
    let ok = unsafe { gui_supported(p, api, floating) };
    if ok {
        let mut s = lock(&unsafe { me(p) }.state);
        s.size = scaled(&s);
    }
    ok
}

unsafe extern "C" fn gui_destroy(p: *const clap_plugin) {
    let h = std::mem::take(&mut lock(&unsafe { me(p) }.state).hwnd);
    #[cfg(windows)]
    if h != 0 {
        unsafe { win::destroy(h as _) };
    }
    let _ = h;
}

unsafe extern "C" fn gui_set_scale(p: *const clap_plugin, scale: f64) -> bool {
    let mut s = lock(&unsafe { me(p) }.state);
    s.scale = scale.clamp(0.5, 4.0);
    s.size = scaled(&s);
    true
}

unsafe extern "C" fn gui_get_size(p: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
    let s = lock(&unsafe { me(p) }.state);
    let (sw, sh) = if s.size.0 > 0 { s.size } else { scaled(&s) };
    unsafe { (*w, *h) = (sw, sh) };
    true
}

unsafe extern "C" fn gui_can_resize(_p: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn gui_hints(_p: *const clap_plugin, hints: *mut clap_gui_resize_hints) -> bool {
    unsafe {
        *hints = clap_gui_resize_hints {
            can_resize_horizontally: true,
            can_resize_vertically: true,
            preserve_aspect_ratio: false,
            aspect_ratio_width: 0,
            aspect_ratio_height: 0,
        };
    }
    true
}

/// At least 100 x 60.
unsafe extern "C" fn gui_adjust(_p: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
    unsafe { (*w, *h) = ((*w).max(100), (*h).max(60)) };
    true
}

unsafe extern "C" fn gui_set_size(p: *const clap_plugin, w: u32, h: u32) -> bool {
    let mut s = lock(&unsafe { me(p) }.state);
    s.size = (w, h);
    #[cfg(windows)]
    if s.hwnd != 0 {
        unsafe { win::resize(s.hwnd as _, w as i32, h as i32) };
    }
    true
}

unsafe extern "C" fn gui_set_parent(p: *const clap_plugin, window: *const clap_window) -> bool {
    #[cfg(windows)]
    unsafe {
        let me = me(p);
        let (w, h) = {
            let s = lock(&me.state);
            if s.size.0 > 0 { s.size } else { scaled(&s) }
        };
        let hwnd = win::create((*window).specific.win32 as _, w as i32, h as i32, me);
        lock(&me.state).hwnd = hwnd as usize;
        !hwnd.is_null()
    }
    #[cfg(not(windows))]
    {
        let _ = (p, window);
        false
    }
}

unsafe extern "C" fn gui_set_transient(_p: *const clap_plugin, _window: *const clap_window) -> bool {
    false
}

unsafe extern "C" fn gui_title(_p: *const clap_plugin, _title: *const c_char) {}

unsafe extern "C" fn gui_show(p: *const clap_plugin) -> bool {
    let h = lock(&unsafe { me(p) }.state).hwnd;
    #[cfg(windows)]
    if h != 0 {
        unsafe { win::show(h as _, true) };
    }
    h != 0
}

unsafe extern "C" fn gui_hide(p: *const clap_plugin) -> bool {
    let h = lock(&unsafe { me(p) }.state).hwnd;
    #[cfg(windows)]
    if h != 0 {
        unsafe { win::show(h as _, false) };
    }
    h != 0
}

static GUI: clap_plugin_gui = clap_plugin_gui {
    is_api_supported: Some(gui_supported),
    get_preferred_api: Some(gui_preferred),
    create: Some(gui_create),
    destroy: Some(gui_destroy),
    set_scale: Some(gui_set_scale),
    get_size: Some(gui_get_size),
    can_resize: Some(gui_can_resize),
    get_resize_hints: Some(gui_hints),
    adjust_size: Some(gui_adjust),
    set_size: Some(gui_set_size),
    set_parent: Some(gui_set_parent),
    set_transient: Some(gui_set_transient),
    suggest_title: Some(gui_title),
    show: Some(gui_show),
    hide: Some(gui_hide),
};

// ---- factory and entry

unsafe extern "C" fn plugin_count(_f: *const clap_plugin_factory) -> u32 {
    2 + surround::DESCRIPTORS.len() as u32
}

unsafe extern "C" fn plugin_descriptor(_f: *const clap_plugin_factory, index: u32) -> *const clap_plugin_descriptor {
    match index {
        0 => &DESCRIPTOR,
        i if i as usize == 1 + surround::DESCRIPTORS.len() => &sidechain::DESCRIPTOR,
        i => surround::DESCRIPTORS.get(i as usize - 1).map_or(std::ptr::null(), |d| d as *const _),
    }
}

unsafe extern "C" fn create_plugin(_f: *const clap_plugin_factory, host: *const clap_host, id: *const c_char) -> *const clap_plugin {
    if id.is_null() {
        return std::ptr::null();
    }
    if let Some(p) = surround::create(host, unsafe { CStr::from_ptr(id) }) {
        return p;
    }
    if let Some(p) = sidechain::create(host, unsafe { CStr::from_ptr(id) }) {
        return p;
    }
    if unsafe { CStr::from_ptr(id) } != ID {
        return std::ptr::null();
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
        state: Mutex::new(State {
            gain: 1.0,
            mute: 0.0,
            lines: [vec![0.0; DELAY], vec![0.0; DELAY]],
            pos: 0,
            edits: Vec::new(),
            hwnd: 0,
            scale: 1.0,
            size: (0, 0),
        }),
        host,
    });
    p.raw.plugin_data = &*p as *const Plugin as *mut c_void;
    let raw: *const clap_plugin = &p.raw;
    std::mem::forget(p);
    raw
}

static FACTORY: clap_plugin_factory = clap_plugin_factory { get_plugin_count: Some(plugin_count), get_plugin_descriptor: Some(plugin_descriptor), create_plugin: Some(create_plugin) };

unsafe extern "C" fn entry_init(_path: *const c_char) -> bool {
    true
}

unsafe extern "C" fn entry_deinit() {}

unsafe extern "C" fn entry_factory(id: *const c_char) -> *const c_void {
    if !id.is_null() && unsafe { CStr::from_ptr(id) } == CLAP_PLUGIN_FACTORY_ID { &FACTORY as *const _ as *const c_void } else { std::ptr::null() }
}

#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static clap_entry: clap_plugin_entry = clap_plugin_entry { clap_version: CLAP_VERSION, init: Some(entry_init), deinit: Some(entry_deinit), get_factory: Some(entry_factory) };
