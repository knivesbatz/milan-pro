//! Startup splash: a borderless, centred, never-active window showing the brand splash
//! (assets/brand/splash-520x320.png) with the version, a status line and the Windows 3.1 Setup gauge filling for
//! `SECS`, then gone. Preferences › General
//! "Show splash screen at startup" (on by default); never in an off-screen run (the screenshot harness,
//! `MILAN_UPDATE_AUTO`), which must open no window the user can see.
use eframe::egui::*;
use super::theme;
use super::widgets::{self, Brand};

/// How long the splash stays, in seconds.
pub const SECS: f64 = 1.2;
const SIZE: Vec2 = vec2(520.0, 320.0);

pub struct Splash {
    start: Option<f64>,
}

impl Splash {
    pub fn new() -> Self {
        Self { start: None }
    }

    /// Whether this run shows the splash: the preference, and never off-screen (`crate::offscreen_run`).
    pub fn wanted(pref: bool, offscreen: bool) -> bool {
        pref && !offscreen
    }

    /// Call every frame; false once the splash has closed (drop it then).
    pub fn show(&mut self, ctx: &Context) -> bool {
        let now = ctx.input(|i| i.time);
        let start = *self.start.get_or_insert(now);
        let f = ((now - start) / SECS) as f32;
        if f >= 1.0 {
            return false;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        // Centred on the main window's monitor; `with_active(false)`: it never takes the focus.
        let mon = ctx.input(|i| i.viewport().monitor_size).filter(|m| m.x > 0.0 && m.y > 0.0).unwrap_or(vec2(1920.0, 1080.0));
        // R48: the bitmap at a whole number of pixels per pixel (`widgets::brand_size`), so never blurred.
        let size = widgets::brand_size(SIZE);
        let pos = ((mon - size) * 0.5).round().to_pos2();
        let b = ViewportBuilder::default()
            .with_title("Milan Pro")
            .with_decorations(false)
            .with_active(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_resizable(false)
            .with_inner_size(size)
            .with_position(pos)
            .with_icon(crate::icon());
        ctx.show_viewport_immediate(ViewportId::from_hash_of("milan_splash"), b, |vctx, class| {
            if class == ViewportClass::Embedded {
                return; // no native windows (tests): nothing to show
            }
            CentralPanel::default().frame(Frame::NONE).show(vctx, |ui| {
                let r = Rect::from_min_size(widgets::px(ui.max_rect()).min, size);
                let p = ui.painter();
                widgets::brand_image(p, r, Brand::Splash, SIZE);
                // Bitmap pixels to points.
                let u = size.x / SIZE.x;
                let at = |x: f32, y: f32| r.min + vec2(x, y) * u;
                // Under the licence block of the art (tools/brand/compose.py `win_splash`): the version, a status
                // line and the Windows 3.1 Setup gauge.
                let font = theme::get().font(11.0 * u);
                let black = Color32::BLACK;
                p.text(at(224.0, 172.0), Align2::LEFT_TOP, format!("Version {}", env!("CARGO_PKG_VERSION")), font.clone(), black);
                p.text(at(224.0, 190.0), Align2::LEFT_TOP, "Starting Milan Pro\u{2026}", font.clone(), black);
                setup_gauge(p, widgets::px(Rect::from_min_max(at(224.0, 206.0), at(502.0, 225.0))), f, font);
            });
        });
        true
    }
}

/// The Windows 3.1 Setup gauge: a sunken box (grey top-left, white bottom-right), white inside, filled navy from
/// the left, the percentage centred in navy on the white part and white on the navy part.
fn setup_gauge(p: &Painter, r: Rect, frac: f32, font: FontId) {
    let navy = Color32::from_rgb(0, 0, 128);
    let grey = Color32::from_rgb(128, 128, 128);
    let one = 1.0 / theme::ppp();
    p.rect_filled(r, 0.0, Color32::WHITE);
    p.rect_filled(Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + one)), 0.0, grey);
    p.rect_filled(Rect::from_min_max(r.min, pos2(r.min.x + one, r.max.y)), 0.0, grey);
    let inner = r.shrink(one);
    let fill = widgets::px(Rect::from_min_max(inner.min, pos2(inner.min.x + inner.width() * frac.clamp(0.0, 1.0), inner.max.y)));
    p.rect_filled(fill, 0.0, navy);
    let label = format!("{}%", (frac.clamp(0.0, 1.0) * 100.0).round() as i32);
    p.with_clip_rect(inner).text(inner.center(), Align2::CENTER_CENTER, &label, font.clone(), navy);
    p.with_clip_rect(fill).text(inner.center(), Align2::CENTER_CENTER, &label, font, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The harness and automatic updates never see a splash; the preference turns it off.
    #[test]
    fn splash_skipped_off_screen() {
        assert!(Splash::wanted(true, false));
        assert!(!Splash::wanted(true, true));
        assert!(!Splash::wanted(false, false));
        assert!(crate::settings::Prefs::default().show_splash);
        // Without native windows the splash runs its course and closes on its own.
        let ctx = Context::default();
        let mut s = Splash::new();
        let _ = ctx.run(RawInput::default(), |ctx| assert!(s.show(ctx)));
        let late = RawInput { time: Some(SECS + 0.1), ..Default::default() };
        let _ = ctx.run(late, |ctx| assert!(!s.show(ctx)));
    }
}
