//! R50: the engine's pictures (`Rgba8Image`, `Rgba8`) as egui's (`ColorImage`, `Color32`). The two share their layout
//! (four premultiplied gamma-space bytes per pixel), so an owned picture changes type without a copy.
use eframe::egui::{Color32, ColorImage};
use crate::engine::{Rgba8, Rgba8Image};

/// `img` as egui's picture; its pixel buffer moves over as it is.
pub fn into_egui(img: Rgba8Image) -> ColorImage {
    ColorImage { size: img.size, pixels: bytemuck::cast_vec(img.pixels) }
}

/// A copy of `img` as egui's picture (a frame that stays shared, such as a cached preview frame).
pub fn to_egui(img: &Rgba8Image) -> ColorImage {
    ColorImage { size: img.size, pixels: bytemuck::cast_slice(&img.pixels).to_vec() }
}

pub fn color(c: Rgba8) -> Color32 {
    Color32::from_rgba_premultiplied(c.0[0], c.0[1], c.0[2], c.0[3])
}
