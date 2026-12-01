//! Milan Pro's data model (R50: the `milan-core` crate, no UI and no engine): the project and its `.mnle` file
//! (`project`), every timeline edit (`edit`), undo (`history`), the media library (`library`), keyframe and velocity
//! maths (`keyframes`, `velocity`), the plug-in registry (`plugins`), autosave (`autosave`) and (R60) the scripts of
//! Tools › Scripting (`script`).
pub mod autosave;
pub mod edit;
pub mod history;
pub mod keyframes;
pub mod library;
pub mod plugins;
pub mod project;
pub mod script;
pub mod velocity;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// The per-user local data folder: `MILAN_APPDATA` when set, else %LOCALAPPDATA%\MilanPro.
pub fn local_root() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("MILAN_APPDATA").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("MilanPro"))
}

/// What a background thread calls when it has something new for the UI: the app wraps egui's
/// `Context::request_repaint` in it (`Repaint::new`); `Repaint::default()` wakes nothing (tests, the harness' engines).
#[derive(Clone, Default)]
pub struct Repaint(Option<Arc<dyn Fn(Option<Duration>) + Send + Sync>>);

impl Repaint {
    /// `wake(None)`: repaint now; `wake(Some(d))`: repaint within `d`.
    pub fn new(wake: impl Fn(Option<Duration>) + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(wake)))
    }

    pub fn request_repaint(&self) {
        if let Some(w) = &self.0 {
            w(None);
        }
    }

    pub fn request_repaint_after(&self, d: Duration) {
        if let Some(w) = &self.0 {
            w(Some(d));
        }
    }
}

impl std::fmt::Debug for Repaint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Repaint" } else { "Repaint(none)" })
    }
}
