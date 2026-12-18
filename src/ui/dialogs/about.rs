//! Help › About Milan Pro: the brand banner (assets/brand/about-banner-480x120.png) over the version and credits in
//! Tahoma, on the dialog frame (UI_SPEC.md §8.3).
use eframe::egui::*;
use super::super::theme;
use super::super::widgets::{self, Brand};

/// Shows the dialog; true once OK or × closed it.
pub fn about(ctx: &Context) -> bool {
    let t = theme::get();
    let version = env!("CARGO_PKG_VERSION");
    let (ok, close) = super::modal(ctx, "about", "About Milan Pro", vec2(500.0, 350.0), |ui| {
        let d = t.dialog();
        ui.spacing_mut().item_spacing.y = 4.0;
        let size = widgets::brand_size(vec2(480.0, 120.0));
        let (r, _) = ui.allocate_exact_size(vec2(480.0, size.y), Sense::hover());
        widgets::brand_image(ui.painter(), r, Brand::AboutBanner, vec2(480.0, 120.0));
        ui.add_space(6.0);
        ui.label(RichText::new(format!("Milan Pro version {version}")).font(t.bold(11.0)).color(d.text));
        ui.label("Nonlinear editing system. Open source under the MIT licence.");
        ui.add_space(4.0);
        super::group(ui, "Credits");
        for line in [
            "Built in Rust on eframe / egui; media through FFmpeg; OpenFX plug-in host.",
            "Interface after 1993 Macintosh and Windows 3.1 editing software, laid out as VEGAS Pro 23.",
            "Brand art made by tools/brand (a Blender still life ray traced the 1993 way, and Pillow).",
            "Film Emulation ported from the Fotufilm engine (fotufilm.com, Apache-2.0); its film profiles CC BY-SA 4.0.",
        ] {
            ui.label(RichText::new(line).color(d.text));
        }
        // A0: the trademark notice that goes with the AE-format effect host.
        ui.add(Label::new(RichText::new(crate::engine::aex::NOTICE).color(d.text)).wrap());
        ui.add_space(8.0);
        super::button_row(ui, &[("OK", true)]).is_some()
    });
    ok || close
}
