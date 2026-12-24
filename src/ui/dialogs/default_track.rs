//! Set Default Track Properties (track header right-click): saves properties of the track as the ones new tracks of
//! its kind start with, or restores the built-in defaults. Audio (VEGAS's list): Volume, Pan Type, Input Monitor, Height,
//! Automation Mode and Track FX (gate, EQ and compressor built in); video (R18b): Height, Composite Mode and Track FX.
use eframe::egui::*;
use crate::ui::widgets;

pub struct DefaultTrackProps {
    /// The track the command was given on, and its kind.
    pub track: String,
    pub video: bool,
    pub track_fx: bool,
    pub height: bool,
    pub composite: bool,
    /// Audio only.
    pub volume: bool,
    pub pan_type: bool,
    pub monitor: bool,
    pub automation: bool,
    pub restore: bool,
}

impl DefaultTrackProps {
    pub fn new(track: String, video: bool) -> Self {
        let audio = !video;
        Self {
            track,
            video,
            track_fx: true,
            height: true,
            composite: video,
            volume: audio,
            pan_type: audio,
            monitor: audio,
            automation: audio,
            restore: false,
        }
    }

    /// Some(true) on OK, Some(false) on Cancel, × or Esc; None while open.
    pub fn show(&mut self, ctx: &Context) -> Option<bool> {
        let video = self.video;
        let (fx, height, composite, restore) = (&mut self.track_fx, &mut self.height, &mut self.composite, &mut self.restore);
        let (volume, pan_type, monitor, automation) = (&mut self.volume, &mut self.pan_type, &mut self.monitor, &mut self.automation);
        let size = vec2(380.0, if video { 236.0 } else { 330.0 });
        let (hit, close) = super::modal(ctx, "default_track", "Set Default Track Properties", size, |ui| {
            ui.label(format!("Save these properties of the selected track as the default for new {} tracks:", if video { "video" } else { "audio" }));
            ui.add_space(4.0);
            if video {
                widgets::checkbox_enabled(ui, !*restore, height, "Height");
                widgets::checkbox_enabled(ui, !*restore, composite, "Composite Mode");
            } else {
                widgets::checkbox_enabled(ui, !*restore, volume, "Volume");
                widgets::checkbox_enabled(ui, !*restore, pan_type, "Pan Type");
                widgets::checkbox_enabled(ui, !*restore, monitor, "Input Monitor");
                widgets::checkbox_enabled(ui, !*restore, height, "Height");
                widgets::checkbox_enabled(ui, !*restore, automation, "Automation Mode");
            }
            widgets::checkbox_enabled(ui, !*restore, fx, "Track FX");
            widgets::checkbox(ui, restore, "Restore original defaults");
            ui.add_space(8.0);
            let any = *restore || *fx || *height || (video && *composite) || (!video && (*volume || *pan_type || *monitor || *automation));
            super::button_row(ui, &[("OK", any), ("Cancel", true)])
        });
        match hit {
            Some(k) => Some(k == 0),
            None => close.then_some(false),
        }
    }
}
