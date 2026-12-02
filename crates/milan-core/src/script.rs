//! R60: Tools › Scripting. VEGAS's .NET scripts cannot run here (they need VEGAS's ScriptPortal API on .NET), so Milan
//! Pro runs scripts in Rhai (an embedded language for Rust, MIT OR Apache-2.0): a script reads the open project
//! (tracks, events, media, markers, regions, the selection, the cursor and the project's properties) and edits it
//! through the `edit` functions the menus use. The API is `api.rs`; docs/SCRIPTING.md is its reference.
//!
//! A run works on a copy of the project: the caller keeps the copy (one undo step) when the script ends without an
//! error and changed something, and drops it otherwise, so an error leaves the project as it was. What a script cannot
//! do here (exports, renders, subtitles: the interchange and render crates) it asks of the `Host` the app passes in.
//!
//! The sandbox: no file system or process access but the `Host`'s exports and subtitle import (to files of their own
//! type: `resolve`), no `import` of other scripts (`DummyModuleResolver`), and limits on operations, run time, call
//! depth and data sizes, so an endless loop or a runaway string stops with an error instead of freezing the app.
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use rhai::{Dynamic, Engine, EvalAltResult, Position, Scope};
use crate::project::Project;

mod api;

/// The scripts' file extension.
pub const EXT: &str = "rhai";

/// What the app does for a script that the project model cannot do by itself. Each call names its file; `resolve`
/// has already checked it (absolute, of the right type).
pub trait Host {
    /// Write `project` as `format` ("edl", "otio", "xmeml", "fcpxml") to `path`. The export's notes (what did not
    /// translate), or why it failed.
    fn export(&mut self, project: &Project, format: &str, path: &Path) -> Result<Vec<String>, String>;
    /// Write the Titles & Text events of video track `track` (from 0) as SRT or WebVTT (by `path`'s extension); None:
    /// the first track that has any. The number of subtitles written.
    fn export_subtitles(&mut self, project: &Project, track: Option<usize>, path: &Path) -> Result<usize, String>;
    /// Write the named regions as SRT or WebVTT subtitles (VEGAS's Export Regions as Subtitles). How many.
    fn export_region_subtitles(&mut self, project: &Project, path: &Path) -> Result<usize, String>;
    /// Insert Subtitles from File (SRT, WebVTT, ASS) on a new video track. The number of events added.
    fn insert_subtitles(&mut self, project: &mut Project, path: &Path) -> Result<usize, String>;
    /// Insert Subtitles from Regions on a new video track. The number of events added.
    fn insert_region_subtitles(&mut self, project: &mut Project) -> Result<usize, String>;
    /// The render templates' names (built in, then the user's).
    fn render_templates(&self) -> Vec<String>;
    /// Queue a render of `range` (seconds) of `project` with template `template` to `out` through the render queue
    /// (once the script has ended without an error). The output file.
    fn render(&mut self, project: &Project, template: &str, out: &Path, range: (f64, f64)) -> Result<PathBuf, String>;
    /// Batch Render: each of `templates` over the whole project ("project"), the time selection ("selection") or each
    /// region ("regions"), named from `base` (a folder and a file name prefix) as the Batch Render dialog names them.
    /// The output files.
    fn batch_render(&mut self, project: &Project, templates: &[String], base: &Path, mode: &str) -> Result<Vec<PathBuf>, String>;
}

/// A `Host` that can do none of it (tests, and a run that needs no host): every call says so.
#[derive(Default)]
pub struct NoHost;

const NO_HOST: &str = "not available here";

impl Host for NoHost {
    fn export(&mut self, _: &Project, _: &str, _: &Path) -> Result<Vec<String>, String> {
        Err(NO_HOST.into())
    }
    fn export_subtitles(&mut self, _: &Project, _: Option<usize>, _: &Path) -> Result<usize, String> {
        Err(NO_HOST.into())
    }
    fn export_region_subtitles(&mut self, _: &Project, _: &Path) -> Result<usize, String> {
        Err(NO_HOST.into())
    }
    fn insert_subtitles(&mut self, _: &mut Project, _: &Path) -> Result<usize, String> {
        Err(NO_HOST.into())
    }
    fn insert_region_subtitles(&mut self, _: &mut Project) -> Result<usize, String> {
        Err(NO_HOST.into())
    }
    fn render_templates(&self) -> Vec<String> {
        Vec::new()
    }
    fn render(&mut self, _: &Project, _: &str, _: &Path, _: (f64, f64)) -> Result<PathBuf, String> {
        Err(NO_HOST.into())
    }
    fn batch_render(&mut self, _: &Project, _: &[String], _: &Path, _: &str) -> Result<Vec<PathBuf>, String> {
        Err(NO_HOST.into())
    }
}

/// How far a script may go before it is stopped.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Rhai operations (each expression, statement and call counts one).
    pub max_operations: u64,
    /// Wall-clock time: the script runs on the UI thread, which this bounds.
    pub max_time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_operations: 200_000_000, max_time: Duration::from_secs(10) }
    }
}

/// Where and why a script stopped: `line` and `column` from 1, when the error has a place.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptError {
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.line, self.column) {
            (Some(l), Some(c)) => write!(f, "Line {l}, column {c}: {}", self.message),
            (Some(l), None) => write!(f, "Line {l}: {}", self.message),
            _ => f.write_str(&self.message),
        }
    }
}

/// What a run left behind.
#[derive(Debug)]
pub struct Outcome {
    /// The project as the script left it: Some only when the script ended without an error and changed it (one undo
    /// step for the caller). Its view state (cursor) is in it too.
    pub project: Option<Project>,
    /// The event selection, when the script changed it (ids).
    pub selection: Option<Vec<String>>,
    /// The cursor, when the script moved it, and the time selection, when the script changed it (None: none).
    pub cursor: Option<f64>,
    pub time_selection: Option<Option<(f64, f64)>>,
    /// What `print` and `message` said, in order (`message` lines start with no prefix, `print` ones too: both are
    /// shown to the user when the script ends).
    pub output: Vec<String>,
    /// `message` was called: the caller shows the output in a box rather than the status bar.
    pub show: bool,
    pub error: Option<ScriptError>,
}

/// What `print`, `debug` and `message` may say in one run (bytes, lines): past either the rest is left out, so a script
/// printing in a loop cannot fill the memory before its time is up.
pub const MAX_OUTPUT: (usize, usize) = (1 << 20, 10_000);

/// The state the script's functions share during a run.
pub(crate) struct State {
    pub project: Project,
    pub selection: Vec<String>,
    pub selection_changed: bool,
    pub output: Vec<String>,
    /// The bytes of `output`, and whether lines were left out (`say`).
    said: usize,
    clipped: bool,
    pub show: bool,
    pub host: Rc<RefCell<dyn Host>>,
}

pub(crate) type Shared = Rc<RefCell<State>>;

/// Check `source` for syntax errors without running it.
pub fn check(source: &str) -> Result<(), ScriptError> {
    let engine = engine(&Rc::new(RefCell::new(State::new(Project::new("check"), &[], Rc::new(RefCell::new(NoHost))))), Limits::default());
    engine.compile_with_scope(&scope(), source).map(|_| ()).map_err(|e| parse_error(&e))
}

/// The variables a script starts with: `project`.
fn scope() -> Scope<'static> {
    let mut scope = Scope::new();
    scope.push("project", api::ProjectH);
    scope
}

/// Run `source` (named `name`, for its messages) against a copy of `project` with the events `selection` selected.
pub fn run(source: &str, project: &Project, selection: &[String], host: Rc<RefCell<dyn Host>>, limits: Limits) -> Outcome {
    let mut copy = project.clone();
    copy.modified = false;
    let (cursor, region) = (copy.timeline.cursor_position, copy.timeline.loop_region);
    let state: Shared = Rc::new(RefCell::new(State::new(copy, selection, host)));
    let result = {
        let engine = engine(&state, limits);
        let mut scope = scope();
        match engine.compile_with_scope(&scope, source) {
            Err(e) => Err(parse_error(&e)),
            Ok(ast) => engine.run_ast_with_scope(&mut scope, &ast).map_err(|e| eval_error(*e, limits)),
        }
    };
    let st = Rc::try_unwrap(state).map(RefCell::into_inner).unwrap_or_else(|rc| rc.borrow_mut().take());
    let tl = &st.project.timeline;
    let moved = (tl.cursor_position != cursor).then_some(tl.cursor_position);
    let selected = (tl.loop_region != region).then_some(tl.loop_region);
    let mut out = Outcome { project: None, selection: None, cursor: None, time_selection: None, output: st.output, show: st.show, error: None };
    match result {
        Err(e) => out.error = Some(e),
        Ok(()) => {
            let live: Vec<String> = st.selection.iter().filter(|id| st.project.clip(id).is_some()).cloned().collect();
            out.selection = st.selection_changed.then_some(live);
            (out.cursor, out.time_selection) = (moved, selected);
            if st.project.modified {
                out.project = Some(st.project);
            }
        }
    }
    out
}

impl State {
    fn new(project: Project, selection: &[String], host: Rc<RefCell<dyn Host>>) -> Self {
        Self { project, selection: selection.to_vec(), selection_changed: false, output: Vec::new(), said: 0, clipped: false, show: false, host }
    }

    /// A line of output, unless `MAX_OUTPUT` is reached (then one line says the rest is left out).
    pub(crate) fn say(&mut self, line: String) {
        if self.clipped {
            return;
        }
        if self.said + line.len() > MAX_OUTPUT.0 || self.output.len() >= MAX_OUTPUT.1 {
            self.clipped = true;
            self.output.push("(the rest of the script's output is left out: too much)".into());
            return;
        }
        self.said += line.len();
        self.output.push(line);
    }

    /// The state, leaving an empty one (when a handle to it outlived the run).
    fn take(&mut self) -> Self {
        let host = self.host.clone();
        std::mem::replace(self, Self::new(Project::new(""), &[], host))
    }
}

/// The engine of one run: Rhai's standard library, Milan Pro's API on `state`, `print` and `debug` into the output,
/// no modules, and the limits.
fn engine(state: &Shared, limits: Limits) -> Engine {
    let mut e = Engine::new();
    e.set_module_resolver(rhai::module_resolvers::DummyModuleResolver::new());
    e.set_max_operations(limits.max_operations);
    e.set_max_call_levels(64);
    e.set_max_expr_depths(64, 32);
    e.set_max_string_size(1 << 20);
    e.set_max_array_size(1 << 20);
    e.set_max_map_size(1 << 16);
    e.set_strict_variables(true);
    let start = Instant::now();
    e.on_progress(move |_| (start.elapsed() > limits.max_time).then(|| Dynamic::from("time")));
    let s = state.clone();
    e.on_print(move |text| s.borrow_mut().say(text.to_string()));
    let s = state.clone();
    e.on_debug(move |text, _, pos| {
        let at = pos.line().map_or(String::new(), |l| format!(" (line {l})"));
        s.borrow_mut().say(format!("debug{at}: {text}"));
    });
    api::register(&mut e, state);
    e
}

fn parse_error(e: &rhai::ParseError) -> ScriptError {
    ScriptError { message: format!("Syntax error: {}", e.0), line: e.1.line(), column: e.1.position() }
}

/// The error a script stopped with, at the place it happened (inside the innermost function it called).
fn eval_error(err: EvalAltResult, limits: Limits) -> ScriptError {
    let (mut e, mut calls, mut outer) = (err, Vec::new(), Position::NONE);
    while let EvalAltResult::ErrorInFunctionCall(name, _, inner, pos) = e {
        if outer.is_none() {
            outer = pos;
        }
        calls.push(name);
        e = *inner;
    }
    let mut pos = e.take_position();
    if pos.is_none() {
        pos = outer;
    }
    let mut message = match &e {
        EvalAltResult::ErrorTooManyOperations(..) => {
            format!("The script was stopped after {} operations (does it loop forever?).", limits.max_operations)
        }
        EvalAltResult::ErrorTerminated(..) => {
            format!("The script was stopped after {} seconds (does it loop forever?).", limits.max_time.as_secs_f64())
        }
        EvalAltResult::ErrorRuntime(v, ..) if v.is_string() => v.clone().into_string().unwrap_or_default(),
        _ => e.to_string(),
    };
    if let Some(f) = calls.last() {
        message += &format!(" (in function {f})");
    }
    ScriptError { message, line: pos.line(), column: pos.position() }
}

/// A file a script names, for an export or an import: `path` as written, or relative to the project's folder; it must
/// have one of `exts` (lowercase, without the dot; any with none), so a script can write only files of the type it
/// exports.
pub fn resolve(project: &Project, path: &str, exts: &[&str]) -> Result<PathBuf, String> {
    let p = PathBuf::from(path.trim());
    if p.as_os_str().is_empty() {
        return Err("No file name given.".into());
    }
    let p = if p.is_absolute() {
        p
    } else {
        let Some(dir) = project.path.as_ref().and_then(|f| f.parent()) else {
            return Err(format!("\"{path}\" is relative and the project is not saved: give a full path, or save the project first."));
        };
        dir.join(p)
    };
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !exts.is_empty() && !exts.contains(&ext.as_str()) {
        return Err(format!("{} must be a .{} file.", p.display(), exts.join(" or .")));
    }
    if p.is_dir() {
        return Err(format!("{} is a folder.", p.display()));
    }
    Ok(p)
}

/// The script menu's command id for a script file: a hash of its lowercase file name (FNV-1a), so a key bound to a
/// script stays with it across rescans whatever else the folders hold.
pub fn menu_id(file: &Path) -> u32 {
    let name = file.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

/// One script of the Tools › Scripting menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuScript {
    pub id: u32,
    /// The file name without its extension, as the menu shows it.
    pub name: String,
    pub path: PathBuf,
}

/// The `.rhai` scripts of `dirs`, by name (case-insensitive); a name found in an earlier folder hides the same name in
/// a later one (the user's folder comes first, so a user's copy of a bundled script replaces it).
pub fn scan(dirs: &[PathBuf]) -> Vec<MenuScript> {
    let mut out: Vec<MenuScript> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_file()).collect();
        files.sort();
        for path in files.into_iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXT))) {
            let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !name.is_empty() && !out.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
                out.push(MenuScript { id: menu_id(&path), name, path });
            }
        }
    }
    out.sort_by_key(|s| s.name.to_lowercase());
    out
}

#[cfg(test)]
mod tests;
