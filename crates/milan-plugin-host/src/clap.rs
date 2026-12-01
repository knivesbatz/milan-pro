//! R35: one loaded CLAP module (a `.clap` DLL) through `clap-sys`: its factory's audio effects, instances with the
//! params, state, latency, tail and audio-ports extensions, 32-bit float stereo processing at the project rate.
//! Parameter values are plain (the plug-in's own units). The host object a plug-in sees is below: it logs, answers
//! thread checks, and notes latency changes and rescans. 10.24: a plug-in's GUI (`clap.gui`, the Win32 API, embedded)
//! in a top-level window the host owns (`editor.rs`, as VST3 editors), resizable and scaled to the window's DPI; the
//! changes made in it come back as parameter edits and gestures, from `process` while playing and from `params.flush`
//! when Milan polls the window.
//! Buses: the main ports are set to the node's layout (mono, stereo, 5.1, 7.1) through `clap.configurable-audio-ports`
//! or, without it, a matching `clap.audio-ports-config`; a surround port's channels are mapped to Milan's order by
//! the `clap.surround` channel map (FFmpeg's order assumed without it, `layout::clap_order`). A plug-in that takes no
//! fitting layout runs in the fallback `layout::fit` picks. Side-chain: the first input port that is not main (no
//! `CLAP_AUDIO_PORT_IS_MAIN`, `aux_port`) gets the side-chain from shared memory while Milan feeds it (every input
//! port is passed then, the others silent); without it only the main port is passed, as before.
//! Ramps: a parameter that moves within a block reaches the plug-in as `CLAP_EVENT_PARAM_VALUE` events at their frames
//! (`AProcess::ramps`), after the values set at frame 0.
#![allow(clippy::missing_safety_doc)]
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::path::Path;
use std::sync::Mutex;
use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::*;
use clap_sys::ext::audio_ports_config::*;
use clap_sys::ext::configurable_audio_ports::*;
use clap_sys::ext::gui::*;
use clap_sys::ext::latency::*;
use clap_sys::ext::log::*;
use clap_sys::ext::params::*;
use clap_sys::ext::state::*;
use clap_sys::ext::surround::*;
use clap_sys::ext::tail::*;
use clap_sys::ext::thread_check::*;
use clap_sys::factory::plugin_factory::*;
use clap_sys::host::clap_host;
use clap_sys::plugin::*;
use clap_sys::process::*;
use clap_sys::stream::*;
use clap_sys::version::CLAP_VERSION;
use crate::editor::{Editor, View};
use crate::layout::{self, Fit, Scatter, Through};
use crate::proto::{AInstance, AOut, AParam, AProcess, AState, AudioDesc, EditorOp, b64, unb64};
use crate::suites::lock;

fn cstr(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

fn chars(s: &[c_char]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..n].iter().map(|&c| c as u8).collect::<Vec<_>>()).into_owned()
}

/// Per instance: what the plug-in asked of the host.
#[derive(Default)]
struct HostState {
    restart: bool,
    latency_changed: bool,
    rescan: bool,
    callback: bool,
    log: Vec<String>,
    /// 10.24: a size the GUI asked for (`gui.request_resize`), and that it closed itself (`gui.closed`).
    wanted: Option<(u32, u32)>,
    gui_closed: bool,
}

/// The `clap_host` a plug-in gets (boxed: its address must not move), with the host's state behind `host_data`.
struct Host {
    raw: clap_host,
    state: Mutex<HostState>,
}

const NAME: &CStr = c"Milan Pro";
const VENDOR: &CStr = c"MeridianNLE";
const URL: &CStr = c"https://github.com/MeridianNLE";
const VERSION: &CStr = c"0.6";

unsafe fn host_of<'a>(h: *const clap_host) -> Option<&'a Host> {
    if h.is_null() { None } else { unsafe { ((*h).host_data as *const Host).as_ref() } }
}

unsafe extern "C" fn host_get_extension(h: *const clap_host, id: *const c_char) -> *const c_void {
    let _ = h;
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_PARAMS {
        &HOST_PARAMS as *const _ as *const c_void
    } else if id == CLAP_EXT_LATENCY {
        &HOST_LATENCY as *const _ as *const c_void
    } else if id == CLAP_EXT_STATE {
        &HOST_STATE as *const _ as *const c_void
    } else if id == CLAP_EXT_LOG {
        &HOST_LOG as *const _ as *const c_void
    } else if id == CLAP_EXT_THREAD_CHECK {
        &HOST_THREAD as *const _ as *const c_void
    } else if id == CLAP_EXT_TAIL {
        &HOST_TAIL as *const _ as *const c_void
    } else if id == CLAP_EXT_AUDIO_PORTS {
        &HOST_PORTS as *const _ as *const c_void
    } else if id == CLAP_EXT_GUI {
        &HOST_GUI as *const _ as *const c_void
    } else if id == CLAP_EXT_SURROUND || id == CLAP_EXT_SURROUND_COMPAT {
        &HOST_SURROUND as *const _ as *const c_void
    } else if id == CLAP_EXT_AUDIO_PORTS_CONFIG {
        &HOST_PORTS_CONFIG as *const _ as *const c_void
    } else {
        std::ptr::null()
    }
}

unsafe extern "C" fn host_request_restart(h: *const clap_host) {
    if let Some(host) = unsafe { host_of(h) } {
        lock(&host.state).restart = true;
    }
}

unsafe extern "C" fn host_request_process(_h: *const clap_host) {}

unsafe extern "C" fn host_request_callback(h: *const clap_host) {
    if let Some(host) = unsafe { host_of(h) } {
        lock(&host.state).callback = true;
    }
}

unsafe extern "C" fn params_rescan(h: *const clap_host, _flags: clap_param_rescan_flags) {
    if let Some(host) = unsafe { host_of(h) } {
        lock(&host.state).rescan = true;
    }
}

unsafe extern "C" fn params_clear(_h: *const clap_host, _id: clap_sys::id::clap_id, _flags: clap_param_clear_flags) {}

unsafe extern "C" fn params_request_flush(_h: *const clap_host) {}

unsafe extern "C" fn latency_changed(h: *const clap_host) {
    if let Some(host) = unsafe { host_of(h) } {
        lock(&host.state).latency_changed = true;
    }
}

unsafe extern "C" fn state_mark_dirty(_h: *const clap_host) {}

unsafe extern "C" fn log_log(h: *const clap_host, severity: clap_log_severity, msg: *const c_char) {
    if let Some(host) = unsafe { host_of(h) } {
        let level = match severity {
            CLAP_LOG_DEBUG => "debug",
            CLAP_LOG_INFO => "info",
            CLAP_LOG_WARNING => "warning",
            CLAP_LOG_ERROR => "error",
            CLAP_LOG_FATAL => "fatal",
            _ => "host misbehaviour",
        };
        let mut s = lock(&host.state);
        if s.log.len() < 64 {
            s.log.push(format!("{level}: {}", cstr(msg)));
        }
    }
}

unsafe extern "C" fn thread_is_main(_h: *const clap_host) -> bool {
    true
}

unsafe extern "C" fn thread_is_audio(_h: *const clap_host) -> bool {
    true
}

unsafe extern "C" fn tail_changed(_h: *const clap_host) {}

unsafe extern "C" fn ports_flag_supported(_h: *const clap_host, _flag: u32) -> bool {
    false
}

unsafe extern "C" fn ports_rescan(_h: *const clap_host, _flags: u32) {}

static HOST_PARAMS: clap_host_params =
    clap_host_params { rescan: Some(params_rescan), clear: Some(params_clear), request_flush: Some(params_request_flush) };
static HOST_LATENCY: clap_host_latency = clap_host_latency { changed: Some(latency_changed) };
static HOST_STATE: clap_host_state = clap_host_state { mark_dirty: Some(state_mark_dirty) };
static HOST_LOG: clap_host_log = clap_host_log { log: Some(log_log) };
static HOST_THREAD: clap_host_thread_check = clap_host_thread_check { is_main_thread: Some(thread_is_main), is_audio_thread: Some(thread_is_audio) };
static HOST_TAIL: clap_host_tail = clap_host_tail { changed: Some(tail_changed) };
static HOST_PORTS: clap_host_audio_ports = clap_host_audio_ports { is_rescan_flag_supported: Some(ports_flag_supported), rescan: Some(ports_rescan) };

/// Buses: the ports are read again whenever Milan sets them, so a change the plug-in announces needs nothing more.
unsafe extern "C" fn surround_changed(_h: *const clap_host) {}

unsafe extern "C" fn ports_config_rescan(_h: *const clap_host) {}

static HOST_SURROUND: clap_host_surround = clap_host_surround { changed: Some(surround_changed) };
static HOST_PORTS_CONFIG: clap_host_audio_ports_config = clap_host_audio_ports_config { rescan: Some(ports_config_rescan) };

unsafe extern "C" fn gui_hints_changed(_h: *const clap_host) {}

unsafe extern "C" fn gui_request_resize(h: *const clap_host, w: u32, hgt: u32) -> bool {
    match unsafe { host_of(h) } {
        Some(host) => {
            lock(&host.state).wanted = Some((w.max(1), hgt.max(1)));
            true
        }
        None => false,
    }
}

/// The window is the FX window's to show or hide (Show plug-in UI).
unsafe extern "C" fn gui_request_show(_h: *const clap_host) -> bool {
    false
}

unsafe extern "C" fn gui_request_hide(_h: *const clap_host) -> bool {
    false
}

unsafe extern "C" fn gui_closed(h: *const clap_host, _was_destroyed: bool) {
    if let Some(host) = unsafe { host_of(h) } {
        lock(&host.state).gui_closed = true;
    }
}

static HOST_GUI: clap_host_gui = clap_host_gui {
    resize_hints_changed: Some(gui_hints_changed),
    request_resize: Some(gui_request_resize),
    request_show: Some(gui_request_show),
    request_hide: Some(gui_request_hide),
    closed: Some(gui_closed),
};

impl Host {
    fn new() -> Box<Host> {
        let mut h = Box::new(Host {
            raw: clap_host {
                clap_version: CLAP_VERSION,
                host_data: std::ptr::null_mut(),
                name: NAME.as_ptr(),
                vendor: VENDOR.as_ptr(),
                url: URL.as_ptr(),
                version: VERSION.as_ptr(),
                get_extension: Some(host_get_extension),
                request_restart: Some(host_request_restart),
                request_process: Some(host_request_process),
                request_callback: Some(host_request_callback),
            },
            state: Mutex::new(HostState::default()),
        });
        h.raw.host_data = &*h as *const Host as *mut c_void;
        h
    }
}

// ---------------------------------------------------------------- streams and event lists

unsafe extern "C" fn ostream_write(s: *const clap_ostream, buf: *const c_void, size: u64) -> i64 {
    unsafe {
        let v = &mut *((*s).ctx as *mut Vec<u8>);
        v.extend_from_slice(std::slice::from_raw_parts(buf as *const u8, size as usize));
    }
    size as i64
}

unsafe extern "C" fn istream_read(s: *const clap_istream, buf: *mut c_void, size: u64) -> i64 {
    unsafe {
        let (v, pos) = &mut *((*s).ctx as *mut (Vec<u8>, usize));
        let n = (size as usize).min(v.len().saturating_sub(*pos));
        std::ptr::copy_nonoverlapping(v.as_ptr().add(*pos), buf as *mut u8, n);
        *pos += n;
        n as i64
    }
}

unsafe extern "C" fn in_size(l: *const clap_input_events) -> u32 {
    unsafe { (*((*l).ctx as *const Vec<clap_event_param_value>)).len() as u32 }
}

unsafe extern "C" fn in_get(l: *const clap_input_events, i: u32) -> *const clap_event_header {
    unsafe {
        let v = &*((*l).ctx as *const Vec<clap_event_param_value>);
        v.get(i as usize).map_or(std::ptr::null(), |e| &e.header)
    }
}

unsafe extern "C" fn out_push(l: *const clap_output_events, e: *const clap_event_header) -> bool {
    unsafe {
        let out = &mut *((*l).ctx as *mut Vec<(u16, u32, f64)>);
        if (*e).space_id == CLAP_CORE_EVENT_SPACE_ID {
            match (*e).type_ {
                CLAP_EVENT_PARAM_VALUE => {
                    let p = &*(e as *const clap_event_param_value);
                    out.push((CLAP_EVENT_PARAM_VALUE, p.param_id, p.value));
                }
                CLAP_EVENT_PARAM_GESTURE_BEGIN | CLAP_EVENT_PARAM_GESTURE_END => {
                    let g = &*(e as *const clap_event_param_gesture);
                    out.push(((*e).type_, g.param_id, 0.0));
                }
                _ => {}
            }
        }
    }
    true
}

fn param_event(id: u32, value: f64) -> clap_event_param_value {
    param_event_at(id, 0, value)
}

/// Ramps: a value event at frame `time` of the block.
fn param_event_at(id: u32, time: u32, value: f64) -> clap_event_param_value {
    clap_event_param_value {
        header: clap_event_header {
            size: std::mem::size_of::<clap_event_param_value>() as u32,
            time,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: CLAP_EVENT_PARAM_VALUE,
            flags: 0,
        },
        param_id: id,
        cookie: std::ptr::null_mut(),
        note_id: -1,
        port_index: -1,
        channel: -1,
        key: -1,
        value,
    }
}

// ---------------------------------------------------------------- the GUI (10.24)

/// A plug-in's GUI as the editor window drives it, from the window's thread: created, scaled, sized and parented
/// there, and destroyed before the window goes.
// shortcut: CLAP calls `gui` (like `params.flush` and `state`) main-thread functions; the GUI's run on the editor's
// thread and the rest on the request thread, one at a time each, as the VST3 editor's do. Move the requests onto the
// editor thread if a plug-in asserts on it.
struct ClapView {
    plugin: *const clap_plugin,
    gui: *const clap_plugin_gui,
    host: *const Host,
    scale: f64,
    created: bool,
    /// The size last given to the plug-in.
    size: (u32, u32),
}

// SAFETY: the pointers live as long as the instance, which closes its editor (joining the window's thread) before the
// plug-in is destroyed; the window's thread is the only one to use them.
unsafe impl Send for ClapView {}

impl ClapView {
    fn gui(&self) -> &clap_plugin_gui {
        unsafe { &*self.gui }
    }

    fn get_size(&self) -> Option<(u32, u32)> {
        let (mut w, mut h) = (0u32, 0u32);
        let ok = unsafe { self.gui().get_size.is_some_and(|g| g(self.plugin, &mut w, &mut h)) };
        (ok && w > 0 && h > 0).then_some((w, h))
    }

    fn ask(&self, size: (u32, u32)) {
        if let Some(host) = unsafe { self.host.as_ref() } {
            lock(&host.state).wanted = Some(size);
        }
    }
}

impl View for ClapView {
    fn attached(&mut self, hwnd: windows_sys::Win32::Foundation::HWND) -> Result<(u32, u32), String> {
        let (p, api) = (self.plugin, CLAP_WINDOW_API_WIN32.as_ptr());
        unsafe {
            let gui = &*self.gui;
            if !gui.is_api_supported.is_some_and(|f| f(p, api, false)) {
                return Err("the plug-in's GUI cannot be embedded in a Windows window".into());
            }
            if !gui.create.is_some_and(|f| f(p, api, false)) {
                return Err("the plug-in could not make its GUI".into());
            }
            self.created = true;
            // The scale before the size, so the size is the scaled one (the Win32 API counts physical pixels).
            if let Some(f) = gui.set_scale {
                f(p, self.scale);
            }
            let size = self.get_size().unwrap_or((400, 300));
            let win = clap_window { api, specific: clap_window_handle { win32: hwnd } };
            if !gui.set_parent.is_some_and(|f| f(p, &win)) {
                self.removed();
                return Err("the plug-in's GUI refused the window".into());
            }
            if let Some(f) = gui.show {
                f(p);
            }
            self.size = size;
            Ok(size)
        }
    }

    fn resized(&mut self, w: u32, h: u32) {
        if !self.created || (w, h) == self.size || w == 0 || h == 0 {
            return;
        }
        let p = self.plugin;
        let gui = self.gui();
        if unsafe { gui.can_resize.is_some_and(|f| f(p)) } {
            let (mut aw, mut ah) = (w, h);
            unsafe {
                if let Some(f) = gui.adjust_size {
                    f(p, &mut aw, &mut ah);
                }
                if gui.set_size.is_some_and(|f| f(p, aw, ah)) {
                    self.size = (aw, ah);
                }
            }
            if (aw, ah) != (w, h) {
                self.ask((aw, ah));
            }
        } else {
            // A fixed-size GUI: the window goes back to it.
            self.ask(self.size);
        }
    }

    fn removed(&mut self) {
        if self.created {
            unsafe {
                if let Some(f) = self.gui().hide {
                    f(self.plugin);
                }
                if let Some(f) = self.gui().destroy {
                    f(self.plugin);
                }
            }
            self.created = false;
        }
    }

    fn wanted(&mut self) -> Option<(u32, u32)> {
        let host = unsafe { self.host.as_ref() }?;
        let w = lock(&host.state).wanted.take()?;
        self.size = w;
        Some(w)
    }

    fn scale(&mut self, scale: f64) {
        self.scale = scale;
        if self.created {
            unsafe {
                if let Some(f) = self.gui().set_scale {
                    f(self.plugin, scale);
                }
            }
            if let Some(s) = self.get_size() {
                self.ask(s);
            }
        }
    }

    fn closed(&mut self) -> bool {
        unsafe { self.host.as_ref() }.is_some_and(|h| std::mem::take(&mut lock(&h.state).gui_closed))
    }
}

// ---------------------------------------------------------------- the module

struct Instance {
    plugin: *const clap_plugin,
    host: Box<Host>,
    params: Vec<AParam>,
    ext_params: *const clap_plugin_params,
    ext_state: *const clap_plugin_state,
    ext_latency: *const clap_plugin_latency,
    ext_tail: *const clap_plugin_tail,
    sent: HashMap<u32, f64>,
    pending: Vec<(u32, f64)>,
    latency: u32,
    tail: u32,
    active: bool,
    rate: f64,
    block: u32,
    /// Its main ports' channels, in then out.
    bufs: Vec<Vec<f32>>,
    steady: i64,
    /// 10.24: the plug-in's GUI extension, and its window while open.
    ext_gui: *const clap_plugin_gui,
    editor: Option<Editor>,
    /// Output events from `params.flush` and `process` not reported yet: (type, parameter, value).
    held: Vec<(u16, u32, f64)>,
    /// Buses: the node's channels, how it runs there, the node channel of each channel of its main input and output
    /// ports, and (`Fit::PerChannel`) the instances for the node's channels 1.., following this one's parameters and
    /// loaded states.
    node: u32,
    fit: Fit,
    order: (Vec<usize>, Vec<usize>),
    twins: Vec<Instance>,
    /// The channels it does not process, delayed by its latency.
    through: Through,
    /// Side-chain: its first input port that is not main (index, channels), the channels of every input port after the
    /// main one, and their buffers.
    aux: Option<(u32, u32)>,
    extra: Vec<u32>,
    aux_bufs: Vec<Vec<f32>>,
}

pub struct Module {
    _lib: libloading::Library,
    entry: *const clap_plugin_entry,
    factory: *const clap_plugin_factory,
    instances: HashMap<String, Instance>,
}

impl Module {
    pub fn load(path: &Path) -> Result<Module, String> {
        // SAFETY: loading a plug-in binary runs its code; that is this process's purpose.
        unsafe {
            let lib = libloading::Library::new(path).map_err(|e| format!("cannot load {}: {e}", path.display()))?;
            let entry: libloading::Symbol<*const clap_plugin_entry> = lib.get(b"clap_entry\0").map_err(|e| format!("no clap_entry export: {e}"))?;
            let entry = *entry;
            if entry.is_null() {
                return Err("clap_entry is NULL".into());
            }
            if !clap_sys::version::clap_version_is_compatible((*entry).clap_version) {
                return Err(format!(
                    "CLAP version {}.{}.{} is not supported",
                    (*entry).clap_version.major,
                    (*entry).clap_version.minor,
                    (*entry).clap_version.revision
                ));
            }
            let cpath = std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "bad path")?;
            if let Some(init) = (*entry).init {
                if !init(cpath.as_ptr()) {
                    return Err("clap_entry.init returned false".into());
                }
            }
            let get = (*entry).get_factory.ok_or("clap_entry has no get_factory")?;
            let factory = get(CLAP_PLUGIN_FACTORY_ID.as_ptr()) as *const clap_plugin_factory;
            if factory.is_null() {
                return Err("the module has no plug-in factory".into());
            }
            Ok(Module { _lib: lib, entry, factory, instances: HashMap::new() })
        }
    }

    fn descriptors(&self) -> Vec<*const clap_plugin_descriptor> {
        unsafe {
            let f = &*self.factory;
            let n = f.get_plugin_count.map_or(0, |g| g(self.factory));
            (0..n).filter_map(|i| f.get_plugin_descriptor.map(|g| g(self.factory, i))).filter(|d| !d.is_null()).collect()
        }
    }

    pub fn scan(&mut self) -> Vec<AudioDesc> {
        let mut out = Vec::new();
        for d in self.descriptors() {
            let d = unsafe { &*d };
            let mut features = Vec::new();
            unsafe {
                let mut p = d.features;
                while !p.is_null() && !(*p).is_null() {
                    features.push(cstr(*p));
                    p = p.add(1);
                }
            }
            let mut desc = AudioDesc {
                format: "clap".into(),
                id: cstr(d.id),
                name: cstr(d.name),
                vendor: cstr(d.vendor),
                version: cstr(d.version),
                category: features.join("|"),
                sdk: format!("CLAP {}.{}.{}", d.clap_version.major, d.clap_version.minor, d.clap_version.revision),
                ..Default::default()
            };
            if features.iter().any(|f| f == "instrument" || f == "note-effect" || f == "note-detector") {
                desc.error = format!("it is a {} plug-in: Milan Pro runs audio effects", features.first().map_or("", String::as_str));
                out.push(desc);
                continue;
            }
            let probe = AInstance { id: desc.id.clone(), instance: format!("scan-{}", desc.id), rate: 48_000.0, block: 1024, ..Default::default() };
            match self.make(&probe) {
                Ok(mut inst) => {
                    desc.params = inst.params.clone();
                    desc.latency = inst.latency;
                    desc.tail = inst.tail;
                    desc.sidechain = inst.aux.map_or(0, |a| a.1);
                    // Buses: the layouts its main ports take (set while inactive, as the API wants).
                    let _ = inst.activate(false);
                    desc.layouts = layout::WIDTHS.into_iter().filter(|&w| inst.arrange(w).is_some()).collect();
                    // 10.24: a GUI Milan can show: one that embeds in a Win32 window.
                    desc.has_editor = unsafe { inst.extension::<clap_plugin_gui>(CLAP_EXT_GUI) }
                        .is_some_and(|g| unsafe { g.is_api_supported.is_some_and(|f| f(inst.plugin, CLAP_WINDOW_API_WIN32.as_ptr(), false)) });
                    inst.destroy();
                }
                Err(e) => desc.error = e,
            }
            out.push(desc);
        }
        out
    }

    /// An instance for a node of `inst.channels` (stereo when 0), with its twins when it runs once per channel.
    fn make(&self, inst: &AInstance) -> Result<Instance, String> {
        let mut me = self.make_one(inst)?;
        if me.fit == Fit::PerChannel {
            for c in 1..me.node as usize {
                match self.make_one(inst) {
                    Ok(mut t) => {
                        t.order = (vec![c], vec![c]);
                        me.twins.push(t);
                    }
                    Err(e) => {
                        me.destroy();
                        return Err(format!("its instance for channel {}: {e}", c + 1));
                    }
                }
            }
        }
        Ok(me)
    }

    fn make_one(&self, inst: &AInstance) -> Result<Instance, String> {
        let d = self
            .descriptors()
            .into_iter()
            .find(|d| cstr(unsafe { (**d).id }) == inst.id)
            .ok_or_else(|| format!("the module has no plug-in {}", inst.id))?;
        let host = Host::new();
        unsafe {
            let create = (*self.factory).create_plugin.ok_or("the factory cannot create plug-ins")?;
            let plugin = create(self.factory, &host.raw, (*d).id);
            if plugin.is_null() {
                return Err("create_plugin returned NULL".into());
            }
            let mut me = Instance {
                plugin,
                host,
                params: Vec::new(),
                ext_params: std::ptr::null(),
                ext_state: std::ptr::null(),
                ext_latency: std::ptr::null(),
                ext_tail: std::ptr::null(),
                sent: HashMap::new(),
                pending: Vec::new(),
                latency: 0,
                tail: 0,
                active: false,
                rate: inst.rate,
                block: inst.block.max(1),
                bufs: Vec::new(),
                steady: 0,
                ext_gui: std::ptr::null(),
                editor: None,
                held: Vec::new(),
                node: if inst.channels == 0 { 2 } else { inst.channels },
                fit: Fit::Exact,
                order: (Vec::new(), Vec::new()),
                twins: Vec::new(),
                through: Through::default(),
                aux: None,
                extra: Vec::new(),
                aux_bufs: Vec::new(),
            };
            if !(*plugin).init.ok_or("no init")?(plugin) {
                if let Some(d) = (*plugin).destroy {
                    d(plugin)
                }
                return Err("the plug-in's init returned false".into());
            }
            me.ext_params = me.extension::<clap_plugin_params>(CLAP_EXT_PARAMS).map_or(std::ptr::null(), |p| p as *const _);
            me.ext_state = me.extension::<clap_plugin_state>(CLAP_EXT_STATE).map_or(std::ptr::null(), |p| p as *const _);
            me.ext_latency = me.extension::<clap_plugin_latency>(CLAP_EXT_LATENCY).map_or(std::ptr::null(), |p| p as *const _);
            me.ext_tail = me.extension::<clap_plugin_tail>(CLAP_EXT_TAIL).map_or(std::ptr::null(), |p| p as *const _);
            me.ext_gui = me.extension::<clap_plugin_gui>(CLAP_EXT_GUI).map_or(std::ptr::null(), |p| p as *const _);
            // Main ports in and out, in the node's layout or its fallback.
            let Some(ports) = me.extension::<clap_plugin_audio_ports>(CLAP_EXT_AUDIO_PORTS) else {
                me.destroy();
                return Err("it has no audio ports".into());
            };
            let count = |input: bool| ports.count.map_or(0, |c| c(plugin, input));
            if count(true) < 1 || count(false) < 1 {
                me.destroy();
                return Err(format!(
                    "it has {} audio input and {} output ports: Milan Pro runs effects (an input and an output)",
                    count(true),
                    count(false)
                ));
            }
            if inst.channels == 0 {
                // A node of no stated width (made for its GUI or state, or at scan): stereo, or the first it takes.
                let first = [2, 6, 8, 1].into_iter().find(|&w| layout::fit(|x| me.arrange(x).is_some(), w).is_some());
                me.node = first.unwrap_or(2);
            }
            let node = me.node;
            let Some(fit) = layout::fit(|w| me.arrange(w).is_some(), node) else {
                let (i, o) = (me.port(true).map_or(0, |p| p.channel_count), me.port(false).map_or(0, |p| p.channel_count));
                me.destroy();
                return Err(format!("its main ports ({i} in, {o} out) take none of mono, stereo, 5.1 and 7.1 that fits {}", layout::name(node)));
            };
            let (bus, _) = fit.shape(node);
            let Some(order) = me.arrange(bus) else {
                me.destroy();
                return Err("it took a port configuration and then refused it".into());
            };
            me.fit = fit;
            me.order = match fit {
                Fit::Exact => order,
                Fit::Front => (vec![0, 1], vec![0, 1]),
                Fit::PerChannel => (vec![0], vec![0]),
                Fit::StereoOnMono => (vec![0, 0], vec![0, 0]),
            };
            me.bufs = vec![Vec::new(); 2 * bus as usize];
            me.aux_port();
            me.params = me.read_params();
            if let Some(st) = &inst.state {
                me.load_state(st);
            }
            // What the plug-in holds now counts as sent: Milan's values reach it only where they differ.
            me.values();
            for &(id, v) in &inst.params {
                me.set_param(id, v);
            }
            me.activate(true)?;
            Ok(me)
        }
    }

    fn get(&mut self, inst: &AInstance) -> Result<&mut Instance, String> {
        if let Some(me) = self.instances.get_mut(&inst.instance).filter(|m| inst.channels != 0 && m.node != inst.channels) {
            // Buses: the node's layout changed (the track's): made again for it, with the state it has now.
            let state = me.state();
            let mut old = self.instances.remove(&inst.instance).expect("present");
            old.destroy();
            let made = self.make(&AInstance { state: Some(state), ..inst.clone() })?;
            self.instances.insert(inst.instance.clone(), made);
        } else if !self.instances.contains_key(&inst.instance) {
            let made = self.make(inst)?;
            self.instances.insert(inst.instance.clone(), made);
        } else if inst.reset {
            // (A state sent along is only for making the instance; `ASetState` replaces a living one's.)
            self.instances.get_mut(&inst.instance).expect("present").reset();
        }
        let me = self.instances.get_mut(&inst.instance).expect("present");
        for &(id, v) in &inst.params {
            me.set_param(id, v);
        }
        Ok(me)
    }

    pub fn open(&mut self, inst: &AInstance) -> Result<AOut, String> {
        let fresh = !self.instances.contains_key(&inst.instance);
        let me = self.get(inst)?;
        let mut out = me.out()?;
        if fresh {
            out.values = Some(me.values());
        }
        Ok(out)
    }

    pub fn process(&mut self, p: &AProcess, shm: &mut [u8]) -> Result<AOut, String> {
        let me = self.get(&p.inst)?;
        me.process(p, shm)
    }

    pub fn get_state(&mut self, inst: &AInstance) -> Result<AState, String> {
        let me = self.get(inst)?;
        Ok(me.state())
    }

    pub fn set_state(&mut self, inst: &AInstance, st: &AState) -> Result<AOut, String> {
        let me = self.get(inst)?;
        me.load_state(st);
        let mut out = me.out()?;
        out.values = Some(me.values());
        Ok(out)
    }

    /// 10.24: the plug-in's GUI in a window of the host: open it, close it, or poll it (the edits made in it since the
    /// last request come with the reply, as params.flush gives them).
    pub fn editor(&mut self, inst: &AInstance, op: &EditorOp) -> Result<AOut, String> {
        let me = self.get(inst)?;
        match op {
            EditorOp::Open { x, y, offscreen, title } => {
                if !me.editor.as_ref().is_some_and(|e| e.state().open) {
                    if let Some(e) = me.editor.take() {
                        e.close();
                    }
                    if me.ext_gui.is_null() {
                        return Err("the plug-in has no GUI".into());
                    }
                    lock(&me.host.state).gui_closed = false;
                    let view = ClapView { plugin: me.plugin, gui: me.ext_gui, host: &*me.host, scale: 1.0, created: false, size: (0, 0) };
                    me.editor = Some(Editor::open(Box::new(view), title, *x, *y, *offscreen)?);
                }
            }
            EditorOp::Close => {
                if let Some(e) = me.editor.take() {
                    e.close();
                }
            }
            EditorOp::Poll => {}
        }
        me.flush();
        let mut out = me.out()?;
        me.events(&mut out);
        if let Some(e) = &me.editor {
            if let Some(err) = e.error() {
                out.messages.push(err);
            }
        }
        if !out.editor.as_ref().is_some_and(|e| e.open) {
            // Closed (by the user, the plug-in or Milan): the window's thread is joined before anything else runs.
            if let Some(e) = me.editor.take() {
                e.close();
            }
        }
        Ok(out)
    }

    pub fn close(&mut self, instance: &str) {
        if let Some(mut i) = self.instances.remove(instance) {
            i.destroy();
        }
    }

    pub fn shutdown(&mut self) {
        for (_, mut i) in self.instances.drain() {
            i.destroy();
        }
        unsafe {
            if let Some(deinit) = (*self.entry).deinit {
                deinit();
            }
        }
    }
}

impl Instance {
    unsafe fn extension<T>(&self, id: &CStr) -> Option<&'static T> {
        unsafe {
            let p = (*self.plugin).get_extension?(self.plugin, id.as_ptr()) as *const T;
            p.as_ref()
        }
    }

    fn activate(&mut self, on: bool) -> Result<(), String> {
        for t in &mut self.twins {
            t.activate(on)?;
        }
        unsafe {
            let p = &*self.plugin;
            if on && !self.active {
                self.through = Through::default();
                if !p.activate.is_some_and(|a| a(self.plugin, self.rate, 1, self.block)) {
                    return Err(format!("activate({} Hz, {} frames) failed", self.rate, self.block));
                }
                self.latency = self.ext_latency.as_ref().and_then(|l| l.get).map_or(0, |g| g(self.plugin));
                self.tail = self.ext_tail.as_ref().and_then(|t| t.get).map_or(0, |g| g(self.plugin));
                if !p.start_processing.is_none_or(|s| s(self.plugin)) {
                    return Err("start_processing failed".into());
                }
                self.active = true;
            } else if !on && self.active {
                if let Some(s) = p.stop_processing {
                    s(self.plugin);
                }
                if let Some(d) = p.deactivate {
                    d(self.plugin);
                }
                self.active = false;
            }
        }
        Ok(())
    }

    fn reset(&mut self) {
        self.through = Through::default();
        for t in &mut self.twins {
            t.reset();
        }
        unsafe {
            if let Some(r) = (*self.plugin).reset {
                r(self.plugin);
            }
        }
    }

    fn destroy(&mut self) {
        for mut t in std::mem::take(&mut self.twins) {
            t.destroy();
        }
        // The GUI goes first, on its own thread, while the plug-in is still whole.
        if let Some(e) = self.editor.take() {
            e.close();
        }
        let _ = self.activate(false);
        unsafe {
            if let Some(d) = (*self.plugin).destroy {
                d(self.plugin);
            }
        }
        self.plugin = std::ptr::null();
    }

    fn read_params(&self) -> Vec<AParam> {
        let mut out = Vec::new();
        let Some(ext) = (unsafe { self.ext_params.as_ref() }) else { return out };
        unsafe {
            let n = ext.count.map_or(0, |c| c(self.plugin));
            for i in 0..n {
                let mut info: clap_param_info = std::mem::zeroed();
                if !ext.get_info.is_some_and(|g| g(self.plugin, i, &mut info)) {
                    continue;
                }
                let f = |bit: u32| info.flags & bit != 0;
                let stepped = f(CLAP_PARAM_IS_STEPPED) || f(CLAP_PARAM_IS_ENUM);
                let span = (info.max_value - info.min_value).max(0.0);
                let mut p = AParam {
                    id: info.id,
                    name: chars(&info.name),
                    units: String::new(),
                    steps: if stepped && span <= 4096.0 { span.round() as i32 } else { 0 },
                    min: info.min_value,
                    max: info.max_value,
                    default: info.default_value.clamp(info.min_value, info.max_value),
                    automatable: f(CLAP_PARAM_IS_AUTOMATABLE),
                    hidden: f(CLAP_PARAM_IS_HIDDEN),
                    bypass: f(CLAP_PARAM_IS_BYPASS),
                    readonly: f(CLAP_PARAM_IS_READONLY),
                    options: Vec::new(),
                    program: false,
                };
                let module = chars(&info.module);
                if !module.is_empty() {
                    p.units = module;
                }
                if (1..=64).contains(&p.steps) && (f(CLAP_PARAM_IS_ENUM) || p.steps <= 16) {
                    for k in 0..=p.steps {
                        let mut buf = [0 as c_char; 128];
                        let v = info.min_value + k as f64;
                        let text = if ext.value_to_text.is_some_and(|t| t(self.plugin, info.id, v, buf.as_mut_ptr(), buf.len() as u32)) {
                            chars(&buf)
                        } else {
                            String::new()
                        };
                        p.options.push(if text.is_empty() { format!("{}", v) } else { text });
                    }
                }
                out.push(p);
            }
        }
        out
    }

    fn set_param(&mut self, id: u32, v: f64) {
        if self.sent.get(&id).is_some_and(|x| *x == v) {
            return;
        }
        self.sent.insert(id, v);
        self.pending.push((id, v));
        for t in &mut self.twins {
            t.set_param(id, v);
        }
    }

    fn values(&mut self) -> Vec<(u32, f64)> {
        let Some(ext) = (unsafe { self.ext_params.as_ref() }) else { return Vec::new() };
        let mut v = Vec::new();
        for p in &self.params {
            let mut x = 0.0;
            if unsafe { ext.get_value.is_some_and(|g| g(self.plugin, p.id, &mut x)) } {
                v.push((p.id, x));
                self.sent.insert(p.id, x);
            }
        }
        v
    }

    /// Values set since the last block reach the plug-in (`params.flush`), so its state holds them; 10.24: what the
    /// plug-in reports back (its GUI's edits and gestures) is returned. Flushed only with something to send or a GUI
    /// open, as a plug-in without either has nothing to say. They wait in `held` for the next reply.
    fn flush(&mut self) {
        if self.pending.is_empty() && self.editor.is_none() {
            return;
        }
        let Some(ext) = (unsafe { self.ext_params.as_ref() }) else { return };
        let events: Vec<clap_event_param_value> = self.pending.drain(..).map(|(id, v)| param_event(id, v)).collect();
        let in_events =
            clap_input_events { ctx: &events as *const Vec<clap_event_param_value> as *mut c_void, size: Some(in_size), get: Some(in_get) };
        let mut got: Vec<(u16, u32, f64)> = Vec::new();
        let out_events = clap_output_events { ctx: &mut got as *mut Vec<(u16, u32, f64)> as *mut c_void, try_push: Some(out_push) };
        unsafe {
            if let Some(f) = ext.flush {
                f(self.plugin, &in_events, &out_events);
            }
        }
        self.held.extend(got);
    }

    /// The plug-in's output events into `out`: values it changed itself (an edit unless Milan sent that value), and
    /// gestures.
    fn events(&mut self, out: &mut AOut) {
        for (kind, id, v) in std::mem::take(&mut self.held) {
            match kind {
                CLAP_EVENT_PARAM_VALUE => {
                    if self.sent.get(&id) != Some(&v) {
                        self.sent.insert(id, v);
                        out.edits.push((id, v));
                        // The twins follow (as Milan's own values).
                        for t in &mut self.twins {
                            t.set_param(id, v);
                        }
                    }
                }
                CLAP_EVENT_PARAM_GESTURE_BEGIN => out.gestures.push((id, true)),
                CLAP_EVENT_PARAM_GESTURE_END => out.gestures.push((id, false)),
                _ => {}
            }
        }
    }

    fn state(&mut self) -> AState {
        self.flush();
        let mut bytes: Vec<u8> = Vec::new();
        if let Some(ext) = unsafe { self.ext_state.as_ref() } {
            let s = clap_ostream { ctx: &mut bytes as *mut Vec<u8> as *mut c_void, write: Some(ostream_write) };
            unsafe {
                if let Some(save) = ext.save {
                    save(self.plugin, &s);
                }
            }
        }
        AState { component: b64(&bytes), controller: String::new() }
    }

    fn load_state(&mut self, st: &AState) {
        let bytes = unb64(&st.component);
        if bytes.is_empty() {
            return;
        }
        if let Some(ext) = unsafe { self.ext_state.as_ref() } {
            let mut src = (bytes, 0usize);
            let s = clap_istream { ctx: &mut src as *mut (Vec<u8>, usize) as *mut c_void, read: Some(istream_read) };
            unsafe {
                if let Some(load) = ext.load {
                    load(self.plugin, &s);
                }
            }
        }
        self.sent.clear();
        self.pending.clear();
        for t in &mut self.twins {
            t.load_state(st);
        }
    }

    fn out(&mut self) -> Result<AOut, String> {
        let (restart, latency_changed, rescan, callback, log) = {
            let mut s = lock(&self.host.state);
            (
                std::mem::take(&mut s.restart),
                std::mem::take(&mut s.latency_changed),
                std::mem::take(&mut s.rescan),
                std::mem::take(&mut s.callback),
                std::mem::take(&mut s.log),
            )
        };
        if callback {
            unsafe {
                if let Some(cb) = (*self.plugin).on_main_thread {
                    cb(self.plugin);
                }
            }
        }
        if restart || latency_changed {
            self.activate(false)?;
            self.activate(true)?;
        }
        for t in &mut self.twins {
            t.out()?;
        }
        let (bus, copies) = self.fit.shape(self.node);
        let mut out = AOut { latency: self.latency, tail: self.tail, messages: log, run: (self.node, bus, copies), ..Default::default() };
        out.editor = self.editor.as_ref().map(|e| e.state());
        if rescan {
            out.values = Some(self.values());
        }
        Ok(out)
    }

    /// Buses: one block of `n` frames of the node (`node` interleaved channels in shared memory, the output after the
    /// input); every instance adds its channels in, the rest pass through.
    fn process(&mut self, p: &AProcess, shm: &mut [u8]) -> Result<AOut, String> {
        let n = p.frames as usize;
        let w = self.node as usize;
        let side_len = if p.inst.side { n * 8 } else { 0 };
        if shm.len() < n * w * 8 + side_len {
            return Err("the audio memory is too small for the block".into());
        }
        if n as u32 > self.block {
            return Err(format!("a block of {n} frames exceeds the {} the plug-in was set up for", self.block));
        }
        let (io, rest) = shm.split_at_mut(n * w * 8);
        let (input, output) = io.split_at_mut(n * w * 4);
        let input: &[f32] = bytemuck::cast_slice(input);
        let side: Option<&[f32]> = p.inst.side.then(|| bytemuck::cast_slice(&rest[..side_len]));
        let mut sc = Scatter::new(n, w);
        self.block(p, input, side, &mut sc)?;
        for t in &mut self.twins {
            t.block(p, input, side, &mut sc)?;
            // A twin's own output events (its values follow this instance's) are not reported.
            t.held.clear();
        }
        sc.finish(input, bytemuck::cast_slice_mut(output), &mut self.through, self.latency as usize);
        let mut out = self.out()?;
        self.events(&mut out);
        Ok(out)
    }

    /// Its main ports' channels of node frames `input` (side-chain: and `side`, interleaved stereo, on its aux port)
    /// through the plug-in, added into `sc`.
    fn block(&mut self, p: &AProcess, input: &[f32], side: Option<&[f32]>, sc: &mut Scatter) -> Result<(), String> {
        let n = p.frames as usize;
        let nb = self.bufs.len() / 2;
        layout::gather(input, self.node as usize, &self.order.0, &mut self.bufs[..nb]);
        for b in &mut self.bufs[nb..] {
            b.clear();
            b.resize(n, 0.0);
        }
        // Side-chain: every input port after the main one (silent), the aux one fed.
        let aux = self.aux.filter(|_| side.is_some());
        let extra: &[u32] = if aux.is_some() { &self.extra } else { &[] };
        let total: usize = extra.iter().map(|&c| c as usize).sum();
        self.aux_bufs.resize_with(total, Vec::new);
        for b in &mut self.aux_bufs {
            b.clear();
            b.resize(n, 0.0);
        }
        if let (Some((port, ch)), Some(side)) = (aux, side) {
            let first: usize = extra[..port as usize - 1].iter().map(|&c| c as usize).sum();
            for (k, f) in side.chunks_exact(2).take(n).enumerate() {
                if ch == 1 {
                    self.aux_bufs[first][k] = (f[0] + f[1]) * 0.5;
                } else {
                    self.aux_bufs[first][k] = f[0];
                    self.aux_bufs[first + 1][k] = f[1];
                }
            }
        }
        // A ramped parameter starts with its first event.
        let mut events: Vec<clap_event_param_value> =
            self.pending.drain(..).filter(|(id, _)| !p.ramps.iter().any(|r| r.0 == *id)).map(|(id, v)| param_event(id, v)).collect();
        // Ramps: the events within the block, after the values set at its start (in frame order, as CLAP wants).
        let last = n.saturating_sub(1) as u32;
        events.extend(p.ramps.iter().map(|&(id, frame, v)| param_event_at(id, frame.min(last), v)));
        for &(id, _, v) in &p.ramps {
            self.sent.insert(id, v);
        }
        let in_events =
            clap_input_events { ctx: &events as *const Vec<clap_event_param_value> as *mut c_void, size: Some(in_size), get: Some(in_get) };
        let mut got: Vec<(u16, u32, f64)> = Vec::new();
        let out_events = clap_output_events { ctx: &mut got as *mut Vec<(u16, u32, f64)> as *mut c_void, try_push: Some(out_push) };
        let mut ptrs: Vec<*mut f32> = self.bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
        let (in_ch, out_ch) = ptrs.split_at_mut(nb);
        let mut aux_ptrs: Vec<*mut f32> = self.aux_bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
        let mut inputs = vec![clap_audio_buffer {
            data32: in_ch.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: nb as u32,
            latency: 0,
            constant_mask: 0,
        }];
        let mut at = 0;
        for &c in extra {
            let data32 = if c == 0 { std::ptr::null_mut() } else { aux_ptrs[at..].as_mut_ptr() };
            inputs.push(clap_audio_buffer { data32, data64: std::ptr::null_mut(), channel_count: c, latency: 0, constant_mask: 0 });
            at += c as usize;
        }
        let mut outputs =
            clap_audio_buffer { data32: out_ch.as_mut_ptr(), data64: std::ptr::null_mut(), channel_count: nb as u32, latency: 0, constant_mask: 0 };
        let mut transport: clap_event_transport = unsafe { std::mem::zeroed() };
        transport.header = clap_event_header {
            size: std::mem::size_of::<clap_event_transport>() as u32,
            time: 0,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: CLAP_EVENT_TRANSPORT,
            flags: 0,
        };
        transport.flags = CLAP_TRANSPORT_HAS_SECONDS_TIMELINE | CLAP_TRANSPORT_HAS_TEMPO | if p.playing { CLAP_TRANSPORT_IS_PLAYING } else { 0 };
        transport.song_pos_seconds = (p.time * (1u64 << 31) as f64) as i64;
        transport.tempo = 120.0;
        let proc_ = clap_process {
            steady_time: self.steady,
            frames_count: n as u32,
            transport: &transport,
            audio_inputs: inputs.as_ptr(),
            audio_outputs: &mut outputs,
            audio_inputs_count: inputs.len() as u32,
            audio_outputs_count: 1,
            in_events: &in_events,
            out_events: &out_events,
        };
        let status = unsafe { (*self.plugin).process.ok_or("no process")?(self.plugin, &proc_) };
        if status == CLAP_PROCESS_ERROR {
            return Err("process returned CLAP_PROCESS_ERROR".into());
        }
        self.steady += n as i64;
        sc.add(&self.order.1, &self.bufs[nb..]);
        self.held.extend(got);
        Ok(())
    }

    /// Side-chain: find its first input port that is not main, and every input port's channels after the main one.
    fn aux_port(&mut self) {
        let Some(ports) = (unsafe { self.extension::<clap_plugin_audio_ports>(CLAP_EXT_AUDIO_PORTS) }) else { return };
        let count = ports.count.map_or(0, |c| unsafe { c(self.plugin, true) });
        (self.aux, self.extra) = (None, Vec::new());
        for i in 1..count {
            let mut info: clap_audio_port_info = unsafe { std::mem::zeroed() };
            if !unsafe { ports.get.is_some_and(|g| g(self.plugin, i, true, &mut info)) } {
                break;
            }
            self.extra.push(info.channel_count);
            if self.aux.is_none() && info.flags & CLAP_AUDIO_PORT_IS_MAIN == 0 && info.channel_count > 0 {
                self.aux = Some((i, info.channel_count));
            }
        }
    }

    /// Buses: the main input or output port's info.
    fn port(&self, input: bool) -> Option<clap_audio_port_info> {
        let ports = unsafe { self.extension::<clap_plugin_audio_ports>(CLAP_EXT_AUDIO_PORTS) }?;
        let mut info: clap_audio_port_info = unsafe { std::mem::zeroed() };
        unsafe { ports.get.is_some_and(|g| g(self.plugin, 0, input, &mut info)) }.then_some(info)
    }

    /// Buses: the node channel of each channel of the main input or output port on a node of `node` channels; None
    /// when it is not `node` channels wide or its channels have no place there.
    fn order_of(&self, input: bool, node: u32) -> Option<Vec<usize>> {
        let info = self.port(input)?;
        if info.channel_count != node {
            return None;
        }
        match node {
            1 => Some(vec![0]),
            2 => Some(vec![0, 1]),
            _ => {
                let mut map = [0u8; 8];
                let got = unsafe { self.extension::<clap_plugin_surround>(CLAP_EXT_SURROUND) }
                    .or_else(|| unsafe { self.extension::<clap_plugin_surround>(CLAP_EXT_SURROUND_COMPAT) })
                    .and_then(|s| s.get_channel_map)
                    .map_or(0, |g| unsafe { g(self.plugin, input, 0, map.as_mut_ptr(), map.len() as u32) });
                // Without the surround extension the port is taken to be in FFmpeg's (WAVEFORMATEXTENSIBLE's) order.
                let map: &[u8] = if got as usize == node as usize { &map[..node as usize] } else { layout::clap_map(node)? };
                layout::clap_order(map, node)
            }
        }
    }

    /// Buses: set the main ports to a node of `node` channels (inactive, as the API wants): as they are when they
    /// already fit, else through `configurable-audio-ports`, else a matching `audio-ports-config`. The node channel of
    /// each channel in and out when it took it.
    fn arrange(&self, node: u32) -> Option<(Vec<usize>, Vec<usize>)> {
        let fits = || Some((self.order_of(true, node)?, self.order_of(false, node)?));
        if let Some(o) = fits() {
            return Some(o);
        }
        let kind = match node {
            1 => CLAP_PORT_MONO,
            2 => CLAP_PORT_STEREO,
            _ => CLAP_PORT_SURROUND,
        };
        let map = layout::clap_map(node);
        let conf = unsafe { self.extension::<clap_plugin_configurable_audio_ports>(CLAP_EXT_CONFIGURABLE_AUDIO_PORTS) }
            .or_else(|| unsafe { self.extension::<clap_plugin_configurable_audio_ports>(CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT) });
        if let Some(c) = conf {
            let req = |is_input| clap_audio_port_configuration_request {
                is_input,
                port_index: 0,
                channel_count: node,
                port_type: kind.as_ptr(),
                port_details: map.map_or(std::ptr::null(), |m| m.as_ptr() as *const c_void),
            };
            let reqs = [req(true), req(false)];
            unsafe {
                if c.can_apply_configuration.is_some_and(|f| f(self.plugin, reqs.as_ptr(), 2))
                    && c.apply_configuration.is_some_and(|f| f(self.plugin, reqs.as_ptr(), 2))
                {
                    if let Some(o) = fits() {
                        return Some(o);
                    }
                }
            }
        }
        let cfg = unsafe { self.extension::<clap_plugin_audio_ports_config>(CLAP_EXT_AUDIO_PORTS_CONFIG) }?;
        let n = cfg.count.map_or(0, |c| unsafe { c(self.plugin) });
        for i in 0..n {
            let mut c: clap_audio_ports_config = unsafe { std::mem::zeroed() };
            if !cfg.get.is_some_and(|g| unsafe { g(self.plugin, i, &mut c) }) {
                continue;
            }
            let typed = |t: *const c_char| t.is_null() || unsafe { CStr::from_ptr(t) } == kind;
            if c.has_main_input
                && c.has_main_output
                && c.main_input_channel_count == node
                && c.main_output_channel_count == node
                && typed(c.main_input_port_type)
                && typed(c.main_output_port_type)
                && cfg.select.is_some_and(|s| unsafe { s(self.plugin, c.id) })
            {
                if let Some(o) = fits() {
                    return Some(o);
                }
            }
        }
        None
    }
}
