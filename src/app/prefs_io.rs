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
        // R34a: new VST folders are searched.
        let rescan = new.ofx.vst_folders != self.prefs.ofx.vst_folders;
        // An import may bring other layouts: every slot either side is written.
        if new.layouts != self.prefs.layouts {
            self.layouts_changed.extend(new.layouts.keys().chain(self.prefs.layouts.keys()).cloned());
        }
        self.prefs = new;
        self.save_prefs();
        // R44: the logger follows the preferences at once.
        crate::logger::set_level(crate::logger::level_from_name(&self.prefs.log_level));
        crate::logger::set_privacy(self.prefs.crash_privacy);
        if rescan {
            self.plugin_mgr.rescan(Some(ctx), &self.prefs.ofx, false);
        }
        crate::engine::gpu::choose(&self.prefs.gpu);
        crate::engine::hw::set_prefs(&self.prefs.hw_decode, &self.prefs.hw_encode);
        crate::engine::caches::configure(self.prefs.ram_preview_mb, self.prefs.disk_cache_mb);
        // R49: what an import can change besides the Preferences dialog's pages.
        crate::ui::keymap::set_overrides(&self.prefs.keys);
        crate::project::set_default_track_fx(self.prefs.default_track_fx.clone());
        crate::project::set_default_video_track(self.prefs.default_video_track.clone());
        crate::edit::set_normalize_peak(self.prefs.normalize_peak_db);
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

/// The theme follows `new` at once (no restart): the track colours, the token set and (R49) the Display page's
/// envelope and snap colours and icon colour strength.
fn apply_theme(ctx: &egui::Context, old: &Prefs, new: &Prefs) {
    if new.track_colors != old.track_colors {
        theme::set_palette(ctx, new.palette());
    }
    theme::set_kind(ctx, new.theme);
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
}
