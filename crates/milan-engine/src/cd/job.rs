//! R59: a burn and a rip as background jobs (`render::Job`: progress, Cancel, Done / Failed), so the dialogs never
//! wait on a drive. A burn renders the layout's span to a 44.1 kHz/16-bit stereo WAV through the render path, cuts the
//! track images (`cd::write_images`) and writes them (`drive::burn`), all in a temp folder of its own that it deletes.
//! A rip reads the chosen tracks into WAVs (`drive::rip`).
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use crate::project::Project;
use crate::render::{self, Job};
use super::{BurnPlan, DiscTrack, RATE, drive};

/// The render template a burn uses: "WAV audio only" at the disc's 44.1 kHz, 16-bit, stereo.
pub fn cd_template() -> render::Template {
    let mut t = render::BUILTIN.iter().find(|t| t.name == "WAV audio only").expect("the WAV template").clone();
    t.name = "Audio CD (44.1 kHz, 16-bit, stereo)".into();
    if let Some(a) = t.audio.as_mut() {
        (a.rate, a.bits, a.channels) = (Some(RATE), Some(16), 2);
    }
    t
}

/// A burn or rip running on its thread: the render job underneath and what it is doing now.
pub struct CdJob {
    pub job: Job,
    stage: Arc<Mutex<String>>,
    /// A rip's WAVs, as they are written.
    files: Arc<Mutex<Vec<PathBuf>>>,
}

impl CdJob {
    pub fn stage(&self) -> String {
        self.stage.lock().unwrap().clone()
    }

    pub fn files(&self) -> Vec<PathBuf> {
        self.files.lock().unwrap().clone()
    }
}

/// A temp folder of the burn's own: `%TEMP%\milan-cd-<pid>-<n>`.
fn temp_dir() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!("milan-cd-{}-{}", std::process::id(), N.fetch_add(1, Relaxed)))
}

/// Render `plan`'s span of `project` and burn it on recorder `id`.
pub fn start_burn(project: &Project, plan: BurnPlan, id: String, opts: drive::BurnOpts, ctx: crate::Repaint) -> CdJob {
    let (p, stage) = (project.clone(), Arc::new(Mutex::new("Rendering the audio".to_string())));
    let st = stage.clone();
    let job = Job::start(ctx, move |ctl| {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot make {}: {e}", dir.display()))?;
        let work = || -> Result<(), String> {
            let wav = dir.join("disc.wav");
            render::render(&p, &cd_template(), &wav, plan.range, render::Opts::default(), ctl)?;
            if ctl.cancelled() {
                return Err("Cancelled".into());
            }
            *st.lock().unwrap() = "Making the track images".into();
            ctl.progress(0.0);
            let images = super::write_images(&wav, &plan, &dir, &|| ctl.cancelled())?;
            let _ = std::fs::remove_file(&wav);
            let report = |f: f64, s: &str| {
                *st.lock().unwrap() = s.to_string();
                ctl.progress(f);
            };
            drive::burn(&id, &plan, &images, opts, &report, &|| ctl.cancelled())
        };
        let r = work();
        let _ = std::fs::remove_dir_all(&dir);
        r
    });
    CdJob { job, stage, files: Arc::default() }
}

/// Rip `tracks` of the disc in drive `letter` to `outs` (one WAV each).
pub fn start_rip(letter: String, tracks: Vec<DiscTrack>, outs: Vec<PathBuf>, ctx: crate::Repaint) -> CdJob {
    let (stage, files) = (Arc::new(Mutex::new(String::new())), Arc::new(Mutex::new(Vec::new())));
    let (st, fl) = (stage.clone(), files.clone());
    let job = Job::start(ctx, move |ctl| {
        let total: u64 = tracks.iter().map(|t| t.sectors as u64).sum::<u64>().max(1);
        let mut before = 0u64;
        for (t, out) in tracks.iter().zip(&outs) {
            *st.lock().unwrap() = format!("Extracting track {}", t.number);
            let report = |f: f64| ctl.progress((before as f64 + f * t.sectors as f64) / total as f64);
            drive::rip(&letter, t, out, &report, &|| ctl.cancelled())?;
            fl.lock().unwrap().push(out.clone());
            before += t.sectors as u64;
        }
        Ok(())
    });
    CdJob { job, stage, files }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_cd_template_is_44_1_khz_16_bit_stereo() {
        let t = super::cd_template();
        let a = t.audio.as_ref().unwrap();
        assert_eq!((a.codec.as_str(), a.rate, a.bits, a.channels, t.container.as_str()), ("pcm", Some(44_100), Some(16), 2, "wav"));
        assert!(t.video.is_none() && t.check().is_ok());
    }
}
