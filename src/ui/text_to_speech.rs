//! R59: the Text to Speech window (VEGAS's View › Window › Text to Speech, also Tools › Text to Speech...): the text,
//! the voice (the SAPI 5 voices installed), Rate and Volume, and Generate, which speaks the text into a WAV in the
//! project's folder (Documents\Milan Pro\Text to Speech for an unsaved project) and places it at the cursor on the
//! selected audio track as one undo step (`app/services.rs`). Generating runs as a job: its progress and Cancel take
//! the button's place meanwhile. Nothing is ever played: the voice speaks into the file.
use eframe::egui::*;
use crate::engine::tts::Voice;
use super::widgets::{self, Slide};

pub struct TtsView {
    pub text: String,
    /// The voices (None until they are listed).
    pub voices: Option<Result<Vec<Voice>, String>>,
    /// The voice chosen (a token id); None: the first.
    pub voice: Option<String>,
    /// SAPI's rate, -10 to 10, and volume, 0 to 100.
    pub rate: f32,
    pub volume: f32,
    /// What the last Generate did.
    pub status: Option<String>,
}

impl Default for TtsView {
    fn default() -> Self {
        Self { text: String::new(), voices: None, voice: None, rate: 0.0, volume: 100.0, status: None }
    }
}

impl TtsView {
    /// The voice Generate uses: the one chosen if it is still installed, else the first.
    pub fn chosen(&self) -> Option<&Voice> {
        let list = self.voices.as_ref()?.as_ref().ok()?;
        list.iter().find(|v| Some(&v.id) == self.voice.as_ref()).or(list.first())
    }

    /// Why Generate is greyed; None when it can run.
    pub fn blocked(&self, devices: bool) -> Option<String> {
        if !devices {
            return Some("Text to Speech is off in this run (tests and the screenshot harness list no voice)".into());
        }
        match &self.voices {
            None => Some("Listing the voices...".into()),
            Some(Err(e)) => Some(e.clone()),
            Some(Ok(v)) if v.is_empty() => Some("No speech voice (SAPI 5) is installed on this computer".into()),
            Some(Ok(_)) if self.text.trim().is_empty() => Some("Type the text to speak first".into()),
            Some(Ok(_)) => None,
        }
    }
}

pub enum TtsAction {
    Generate,
    Cancel,
}

/// The window. `running`: the generate job's progress while it runs.
pub fn text_to_speech(ui: &mut Ui, v: &mut TtsView, running: Option<f32>, devices: bool) -> Option<TtsAction> {
    let mut act = None;
    Frame::NONE.inner_margin(6).show(ui, |ui| {
        let w = (ui.available_width() - 4.0).max(120.0);
        ui.label("Text:");
        widgets::edit(ui, TextEdit::multiline(&mut v.text).desired_width(w).desired_rows(4).hint_text("Type what the voice says"));
        ui.add_space(4.0);
        Grid::new("tts_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Voice:");
            let list: Vec<Voice> = v.voices.as_ref().and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default();
            if list.is_empty() {
                let why = match &v.voices {
                    _ if !devices => "Not listed in this run".to_string(),
                    None => "Listing the voices...".to_string(),
                    Some(Err(e)) => e.clone(),
                    Some(Ok(_)) => "No voice installed".to_string(),
                };
                ui.add_enabled_ui(false, |ui| widgets::combo(ui, "tts_voice", 260.0, why, |_| {}));
            } else {
                let shown = v.chosen().map(|c| c.name.clone()).unwrap_or_default();
                widgets::combo(ui, "tts_voice", 260.0, shown, |ui| {
                    for x in &list {
                        let on = v.chosen().is_some_and(|c| c.id == x.id);
                        if ui.selectable_label(on, &x.name).clicked() {
                            v.voice = Some(x.id.clone());
                        }
                    }
                });
            }
            ui.end_row();
            ui.label("Rate:");
            widgets::slider(ui, &mut v.rate, -10.0..=10.0, Slide { clamp: true, ..Default::default() })
                .on_hover_text("SAPI's speaking rate: -10 slowest, 0 the voice's own, 10 fastest");
            ui.end_row();
            ui.label("Volume:");
            widgets::slider(ui, &mut v.volume, 0.0..=100.0, Slide { text: "%", clamp: true, ..Default::default() });
            ui.end_row();
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| match running {
            Some(f) => {
                widgets::progress(ui, f, Some("Generating speech...".into()), Some(180.0));
                if widgets::push_button(ui, "Cancel").clicked() {
                    act = Some(TtsAction::Cancel);
                }
            }
            None => {
                let why = v.blocked(devices);
                let r = widgets::push_button_enabled(ui, why.is_none(), "Generate");
                let r = match &why {
                    Some(w) => r.on_disabled_hover_text(w.as_str()),
                    None => r.on_hover_text("Speak the text into a WAV file and place it at the cursor on the selected audio track"),
                };
                if r.clicked() {
                    act = Some(TtsAction::Generate);
                }
            }
        });
        if let Some(s) = &v.status {
            ui.add_space(4.0);
            ui.label(s.as_str());
        } else if let Some(w) = v.blocked(devices).filter(|_| v.voices.as_ref().is_none_or(|r| r.as_ref().is_ok_and(|l| l.is_empty())) || !devices) {
            ui.add_space(4.0);
            ui.label(format!("{w}."));
        }
    });
    act
}
