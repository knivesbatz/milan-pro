//! R50: the previews and thumbnails of `engine::decode` as the UI paints them: a frame becomes an egui texture here
//! (uploaded, or registered as it is when the GPU composed it on the UI's own device: R21c, no copy).
use std::sync::Arc;
use eframe::egui::{self, TextureHandle, TextureId, TextureOptions};
use crate::engine::decode;
use crate::engine::picture::Picture;

pub use decode::{Isolate, Quality, Size};

/// The Video Preview and the Trimmer's previews.
pub type Preview = decode::Preview<Screen>;
/// Event and media thumbnails.
pub type Thumbs = decode::Thumbs<TextureHandle>;

/// Thumbnails loaded as textures of `ctx`.
pub fn thumbs(ctx: &egui::Context) -> Thumbs {
    let tex = ctx.clone();
    Thumbs::new(&crate::repaint(ctx), move |img| tex.load_texture("event_thumb", crate::pixels::into_egui(img), TextureOptions::LINEAR))
}

/// R21c: what a preview paints: a texture egui holds (a CPU frame, uploaded), or a frame the GPU composed, registered
/// with the painter as it is (`gpu::register`, no copy) and freed when the next frame replaces it.
pub enum PreviewTex {
    Managed(TextureHandle),
    /// The picture stays alive (its texture is not reused) while the painter shows it.
    Native {
        id: TextureId,
        _keep: Arc<Picture>,
    },
}

impl PreviewTex {
    pub fn id(&self) -> TextureId {
        match self {
            PreviewTex::Managed(t) => t.id(),
            PreviewTex::Native { id, .. } => *id,
        }
    }
}

impl Drop for PreviewTex {
    fn drop(&mut self) {
        // Not freed here: this frame may already have drawn it (see `gpu::retire`).
        if let PreviewTex::Native { id, _keep } = self {
            crate::gpu::retire(*id, Box::new(_keep.clone()));
        }
    }
}

/// The previews' textures live in this egui context.
#[derive(Clone)]
pub struct Screen(egui::Context);

impl Screen {
    pub fn new(ctx: &egui::Context) -> Screen {
        Screen(ctx.clone())
    }
}

impl decode::Screen for Screen {
    type Tex = PreviewTex;

    fn repaint(&self) -> milan_core::Repaint {
        crate::repaint(&self.0)
    }

    /// The frame of `pic` as the preview shows it (`isolate`), into texture `slot`.
    fn upload(&self, slot: &mut Option<PreviewTex>, name: &str, pic: &Arc<Picture>, isolate: Isolate) {
        if isolate == Isolate::None {
            if let Some(id) = pic.gpu().and_then(crate::gpu::register) {
                *slot = Some(PreviewTex::Native { id, _keep: pic.clone() });
                return;
            }
        }
        let img = pic.image();
        let img = if isolate == Isolate::None { crate::pixels::to_egui(&img) } else { crate::pixels::into_egui(isolate.apply(&img)) };
        let data = egui::ImageData::Color(Arc::new(img));
        match slot {
            Some(PreviewTex::Managed(t)) => t.set(data, TextureOptions::LINEAR),
            _ => *slot = Some(PreviewTex::Managed(self.0.load_texture(name, data, TextureOptions::LINEAR))),
        }
    }
}
