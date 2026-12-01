//! 14.14: Detect Scenes (VEGAS 23's Detect Scenes and Split, Add to Timeline and Create Subclips; Milan Pro's Detect
//! Scenes... in Project Media): the threshold FFmpeg's scene detector runs at, for the media named. The analysis runs
//! in the background afterwards (the status bar shows it and can cancel it).
use eframe::egui::*;
use crate::engine::analysis::Follow;
use crate::ui::widgets;

/// FFmpeg `scdet`'s own default.
pub const DEFAULT_THRESHOLD: f32 = 10.0;

pub struct DetectScenes {
    /// Percent: how different two frames must be to count as a scene change.
    pub threshold: f32,
    /// The media to analyse (ids) and their names, and what is done with the scene changes.
    pub media: Vec<String>,
    names: String,
    pub follow: Follow,
}

impl DetectScenes {
    pub fn new(media: Vec<String>, names: &[String], threshold: f32, follow: Follow) -> Self {
        let names = match names {
            [one] => one.clone(),
            [first, ..] => format!("{first} and {} more", names.len() - 1),
            [] => String::new(),
        };
        let threshold = if threshold.is_finite() && threshold > 0.0 { threshold.clamp(1.0, 100.0) } else { DEFAULT_THRESHOLD };
        Self { threshold, media, names, follow }
    }

    /// What OK will do, in the dialog's words.
    fn action(&self) -> &'static str {
        match self.follow {
            Follow::Markers => "The scene changes are added to the media as markers (Trimmer, View › Event Media Markers).",
            Follow::Split(_) => "The selected events are split at each scene change, as one undo step.",
            Follow::Subclips => "A subclip is made for each scene, as one undo step.",
            Follow::AddToTimeline(None) => "The media is added at the end of the timeline, split at each scene change.",
            Follow::AddToTimeline(Some(_)) => "The media is added at the cursor, split at each scene change.",
        }
    }

    /// Some(true) on OK, Some(false) on Cancel, × or Esc.
    pub fn show(&mut self, ctx: &Context) -> Option<bool> {
        let (hit, close) = super::modal(ctx, "detect_scenes", "Detect Scenes", vec2(420.0, 206.0), |ui| {
            super::row(ui, "Media:", 80.0, true, |ui| ui.label(&self.names));
            super::row(ui, "Threshold:", 80.0, true, |ui| {
                widgets::slider(ui, &mut self.threshold, 1.0..=100.0, widgets::Slide { text: "%", clamp: true, ..Default::default() })
                    .on_hover_text("How much two frames in a row must differ to count as a cut: lower finds more scene changes")
            });
            ui.label(RichText::new("Lower values find more scene changes; 10 % suits most hard cuts.").small());
            ui.add_space(4.0);
            ui.label(self.action());
            ui.add_space(8.0);
            super::button_row(ui, &[("OK", !self.media.is_empty()), ("Cancel", true)])
        });
        match hit {
            Some(k) => Some(k == 0),
            None => close.then_some(false),
        }
    }
}
