//! R49: preferences taking effect (Preferences OK / Apply, Import Preferences), Options › Export / Import Preferences
//! (VEGAS 23's `.vegprefs`; Milan Pro's are `.milanprefs`, JSON), and the track header's Edit Visible Button Set.
use eframe::egui;
use crate::settings::Prefs;
use crate::ui::theme;
use super::MeridianApp;

/// The file type Export / Import Preferences offer.
const EXT: &str = "milanprefs";

impl MeridianApp {
    /// `new` becomes the preferences: everything that follows them is told, and they are saved.
    pub(super) fn apply_prefs(&mut self, ctx: &egui::Context, new: Prefs) {
        apply_theme(ctx, &self.prefs, &new);
        if new.record_input != self.prefs.record_input && self.rec_start.is_none() {
            (self.input, self.input_failed) = (None, false); // the meter reopens on the new input
        }
        // R31/R34a: the plug-ins turned off or on and the OFX, VST and AE-format folders (an import brings its own) take
        // effect at once, as the Plug-In Manager's switches do: the registry follows, and the folders are searched.
        let plugins = new.ofx != self.prefs.ofx;
        // An import may bring other layouts: every slot either side is written.
        if new.layouts != self.prefs.layouts {
            self.layouts_changed.extend(new.layouts.keys().chain(self.prefs.layouts.keys()).cloned());
        }
        let old = std::mem::replace(&mut self.prefs, new);
        // The recently used list is as long as its count says, now (File › Recent, the Welcome screen).
        let keep = self.prefs.recent_max.clamp(1, 9);
        self.prefs.recent.truncate(keep);
        self.save_prefs();
        let p = &self.prefs;
        // R44: the logger follows the preferences at once. Each process-wide setting is told only of a change.
        if p.log_level != old.log_level {
            crate::logger::set_level(crate::logger::level_from_name(&p.log_level));
        }
        if p.crash_privacy != old.crash_privacy {
            crate::logger::set_privacy(p.crash_privacy);
        }
        if plugins {
            crate::engine::ofx::set_registry(&self.plugin_mgr.cache, &p.ofx);
            crate::engine::ofx::clear_failures();
            self.plugin_mgr.rescan(Some(ctx), &p.ofx, false);
        }
        if p.gpu != old.gpu {
            crate::engine::gpu::choose(&p.gpu);
        }
        if (&p.hw_decode, &p.hw_encode) != (&old.hw_decode, &old.hw_encode) {
            crate::engine::hw::set_prefs(&p.hw_decode, &p.hw_encode);
        }
        if (p.ram_preview_mb, p.disk_cache_mb) != (old.ram_preview_mb, old.disk_cache_mb) {
            crate::engine::caches::configure(p.ram_preview_mb, p.disk_cache_mb);
        }
        // R49: what an import can change besides the Preferences dialog's pages.
        if p.keys != old.keys {
            crate::ui::keymap::set_overrides(&p.keys);
        }
        if p.default_track_fx != old.default_track_fx {
            crate::project::set_default_track_fx(p.default_track_fx.clone());
        }
        if p.default_audio_track != old.default_audio_track {
            crate::project::set_default_audio_track(p.default_audio_track.clone());
        }
        if p.default_video_track != old.default_video_track {
            crate::project::set_default_video_track(p.default_video_track.clone());
        }
        if p.normalize_peak_db != old.normalize_peak_db {
            crate::edit::set_normalize_peak(p.normalize_peak_db);
        }
    }

    /// Options › Export Preferences...: every preference into a file the user picks (asked before replacing one).
    pub(super) fn export_prefs(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export Preferences")
            .add_filter("Milan Pro Preferences", &[EXT])
            .set_file_name(format!("Milan Pro.{EXT}"))
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_none() { path.with_extension(EXT) } else { path };
        if path.exists()
            && rfd::MessageDialog::new()
                .set_title("Export Preferences")
                .set_description(format!("{} already exists. Replace it?", path.display()))
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                != rfd::MessageDialogResult::Yes
        {
            return;
        }
        self.message = Some(match self.prefs.export(&path) {
            Ok(()) => format!("Preferences exported to {}.", path.display()),
            Err(e) => format!("Could not export the preferences: {e}"),
        });
    }

    /// Options › Import Preferences...: the preferences of a file the user picks replace these (asked first).
    pub(super) fn import_prefs(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new().set_title("Import Preferences").add_filter("Milan Pro Preferences", &[EXT]).pick_file() else {
            return;
        };
        let new = match Prefs::import(&path) {
            Ok(p) => p,
            Err(e) => return self.message = Some(format!("Could not import {}: {e}", path.display())),
        };
        if rfd::MessageDialog::new()
            .set_title("Import Preferences")
            .set_description(format!(
                "Replace all of your preferences (window layouts, keyboard, toolbars and templates included) with those in {}?",
                path.display()
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            != rfd::MessageDialogResult::Yes
        {
            return;
        }
        self.apply_prefs(ctx, new);
        // The window layout the file kept comes back as it was left.
        if let Some(l) = self.prefs.layouts.get(&crate::settings::layout_key("last")).cloned() {
            self.dock.apply(&l, &theme::get());
        }
        self.message = Some(format!("Preferences imported from {}.", path.display()));
    }
}

/// The look follows `new` at once (no restart): the track colours and (R49) the Display page's envelope and snap
/// colours and icon colour strength.
fn apply_theme(ctx: &egui::Context, old: &Prefs, new: &Prefs) {
    if new.track_colors != old.track_colors {
        theme::set_palette(ctx, new.palette());
    }
    if new.user_colors() != old.user_colors() {
        theme::set_user_colors(ctx, new.user_colors());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Preferences › Display's envelope colours (and snap colours, icon strength) show on OK / Apply and after Import
    /// Preferences, as the page says, not only after a restart.
    #[test]
    fn display_colours_take_effect_when_applied() {
        let ctx = egui::Context::default();
        let old = Prefs::default();
        let mut new = old.clone();
        new.envelope_colors.insert("Volume".into(), [1, 2, 3]);
        new.icon_strength = 40;
        apply_theme(&ctx, &old, &new);
        let t = theme::get();
        assert_eq!(t.envelope_volume, egui::Color32::from_rgb(1, 2, 3));
        assert!((t.icon_strength - 0.4).abs() < 1e-6);
        apply_theme(&ctx, &new, &old);
        assert_ne!(theme::get().envelope_volume, egui::Color32::from_rgb(1, 2, 3), "and back");
    }

    /// Preferences › General › "Recently used project list": a lower count shortens the list at once (File › Recent,
    /// the Welcome screen), not only once another project is opened.
    #[test]
    fn a_lower_recent_count_shortens_the_list() {
        let (mut app, ctx) = MeridianApp::headless();
        app.prefs.recent = ["a", "b", "c", "d"].map(|s| format!(r"C:\p\{s}.mnle")).to_vec();
        let mut new = app.prefs.clone();
        new.recent_max = 2;
        app.apply_prefs(&ctx, new);
        assert_eq!(app.prefs.recent, [r"C:\p\a.mnle", r"C:\p\b.mnle"]);
    }

    /// Import Preferences: the plug-ins the file turns off (and its OFX folders) take effect at once, as the Plug-In
    /// Manager's own switches do: the registry follows them and the folders are searched again.
    #[test]
    fn imported_plug_in_choices_take_effect_at_once() {
        use crate::engine::ofx::{proto::AudioDesc, scan};
        let (mut app, ctx) = MeridianApp::headless();
        let d = AudioDesc { format: "vst3".into(), id: "B2C3D4E5F60718293A4B5C6D7E8F9012".into(), name: "Imported Off".into(), ..Default::default() };
        let id = crate::engine::aplug::id_of(&d);
        app.plugin_mgr.cache = crate::engine::ofx::ScanCache {
            version: 2,
            binaries: vec![scan::Binary { path: r"C:\x\Off.vst3".into(), audio: vec![d], ..Default::default() }],
        };
        crate::engine::ofx::set_registry(&app.plugin_mgr.cache, &app.prefs.ofx);
        let was = crate::engine::plugins::find(&id).is_some();
        let mut new = app.prefs.clone();
        new.ofx.disabled.insert(id.clone());
        new.ofx.folders.push(r"C:\Imported OFX".into());
        app.apply_prefs(&ctx, new);
        let (gone, scanning) = (crate::engine::plugins::find(&id).is_none(), app.plugin_mgr.scanning());
        crate::engine::ofx::set_registry(&Default::default(), &Default::default());
        assert!(was && gone, "the imported preferences left {id} on until a rescan");
        assert!(scanning, "the imported OFX folders are not searched");
    }
}
