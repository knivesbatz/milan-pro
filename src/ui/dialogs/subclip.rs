//! Create Subclip (the event menu's and the Trimmer's): VEGAS's Create Subclip dialog names the subclip before it is
//! made, opening with "<media> Subclip n" selected (`edit::subclip_name`), so Enter keeps it and typing replaces it.
//! VEGAS's Reverse check is not offered: a Milan Pro subclip has no direction of its own (an event plays it reversed).
use eframe::egui::*;
use crate::ui::widgets;

/// What a subclip is made of.
#[derive(Clone, Debug, PartialEq)]
pub enum SubclipFrom {
    /// The source span event `id` plays (the event then uses the subclip; `edit::subclip_event`).
    Event(String),
    /// `len` seconds of media `media` from `start` in its own time (the Trimmer's in/out range).
    Range { media: String, start: f64, len: f64 },
}

pub struct SubclipName {
    pub from: SubclipFrom,
    pub name: String,
    focused: bool,
}

impl SubclipName {
    pub fn new(from: SubclipFrom, name: String) -> Self {
        Self { from, name, focused: false }
    }

    /// Some(Some(name)) on OK (or Enter), Some(None) on Cancel, × or Esc.
    pub fn show(&mut self, ctx: &Context) -> Option<Option<String>> {
        let (name, focused) = (&mut self.name, &mut self.focused);
        let (hit, close) = super::modal(ctx, "subclip_name", "Create Subclip", vec2(360.0, 104.0), |ui| {
            let ok = !name.trim().is_empty();
            let enter = super::row(ui, "Subclip name:", 90.0, true, |ui| {
                let r = widgets::edit(ui, TextEdit::singleline(name).desired_width(230.0));
                if !std::mem::replace(focused, true) {
                    r.request_focus();
                    if let Some(mut st) = TextEdit::load_state(ui.ctx(), r.id) {
                        let all = text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(name.chars().count()));
                        st.cursor.set_char_range(Some(all));
                        st.store(ui.ctx(), r.id);
                    }
                }
                r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            });
            ui.add_space(6.0);
            match super::button_row(ui, &[("OK", ok), ("Cancel", true)]) {
                None if enter && ok => Some(0),
                h => h,
            }
        });
        match hit {
            Some(0) => Some(Some(self.name.trim().to_string())),
            Some(_) => Some(None),
            None => close.then_some(None),
        }
    }
}

/// The Trimmer asks for a subclip of its in/out range; the app opens the dialog on it (`take_request`).
pub fn request(ctx: &Context, from: SubclipFrom) {
    ctx.data_mut(|d| d.insert_temp(Id::new("milan_subclip_request"), Some(from)));
}

/// The subclip the Trimmer asked for this frame, once.
pub fn take_request(ctx: &Context) -> Option<SubclipFrom> {
    let id = Id::new("milan_subclip_request");
    ctx.data_mut(|d| {
        let from = d.get_temp::<Option<SubclipFrom>>(id).flatten();
        d.remove::<Option<SubclipFrom>>(id);
        from
    })
}
