//! R59: the Device Explorer window (VEGAS's View › Window › Device Explorer: import from cameras and phones). The
//! devices plugged in (removable drives, portable devices) on the left; the chosen one's clips on the right, as the
//! camera's folders make them (`engine::device::recognise`: an AVCHD or GoPro recording split into parts is one clip),
//! with a thumbnail when the clip is a file on a drive. Import copies the checked clips into the project's folder
//! (Documents\Milan Pro\Imported for an unsaved project), in a folder named after the device, on a job with progress
//! and Cancel, and adds them to Project Media (`app/services.rs`). Without devices (tests, the screenshot harness)
//! nothing is listed or read, and the window says so.
use eframe::egui::*;
use crate::engine::device::{DeviceKind, Listing};
use crate::engine::sysinfo::bytes_text;
use crate::project::{MediaItem, MediaType};
use super::icons::Icon;
use super::{theme, widgets};

#[derive(Default)]
pub struct DeviceView {
    pub listings: Vec<Listing>,
    /// Portable devices could not be listed: why.
    pub error: Option<String>,
    pub scanning: bool,
    /// Listed at least once (the window lists the devices when it first shows).
    pub scanned: bool,
    /// The device shown (an index of `listings`) and its checked clips.
    pub device: usize,
    pub picked: Vec<usize>,
    /// What the last import did.
    pub status: Option<String>,
    pane_w: f32,
}

impl DeviceView {
    pub fn shown(&self) -> Option<&Listing> {
        self.listings.get(self.device)
    }

    /// New listings: the device shown stays shown if it is still there; the checks are cleared.
    pub fn set(&mut self, listings: Vec<Listing>, error: Option<String>) {
        let was = self.shown().map(|l| l.device.id.clone());
        self.device = was.and_then(|id| listings.iter().position(|l| l.device.id == id)).unwrap_or(0);
        (self.listings, self.error, self.scanning, self.scanned) = (listings, error, false, true);
        self.picked.clear();
    }
}

pub enum DeviceAction {
    Refresh,
    Import,
    Cancel,
}

const NO_DEVICES: &str = "Devices are off in this run (tests and the screenshot harness list no drive or portable device)";

/// The toolbar: Refresh, Import, Select All.
pub fn device_explorer_toolbar(ui: &mut Ui, v: &mut DeviceView, devices: bool, importing: bool) -> Option<DeviceAction> {
    let mut act = None;
    ui.horizontal(|ui| {
        let r = widgets::push_button_enabled(ui, devices && !v.scanning, "Refresh");
        let r = if devices { r.on_hover_text("List the devices plugged in again") } else { r.on_disabled_hover_text(NO_DEVICES) };
        if r.clicked() {
            act = Some(DeviceAction::Refresh);
        }
        let n = v.picked.len();
        let why = if importing {
            Some("An import is running")
        } else if n == 0 {
            Some("Check the clips to import first")
        } else {
            None
        };
        let r = widgets::push_button_enabled(ui, why.is_none(), if n > 0 { format!("Import ({n})") } else { "Import".into() });
        let r = match why {
            Some(w) => r.on_disabled_hover_text(w),
            None => r.on_hover_text("Copy the checked clips into the project's folder and add them to Project Media"),
        };
        if r.clicked() {
            act = Some(DeviceAction::Import);
        }
        let all = v.shown().map_or(0, |l| l.clips.len());
        if widgets::push_button_enabled(ui, all > 0, "Select All").clicked() {
            v.picked = (0..all).collect();
        }
    });
    act
}

/// The window. `import`: the running import's (fraction, what it is doing).
pub fn device_explorer(
    ui: &mut Ui,
    v: &mut DeviceView,
    thumbs: &mut crate::decode::Thumbs,
    devices: bool,
    import: Option<(f32, String)>,
) -> Option<DeviceAction> {
    let mut act = None;
    if devices && !v.scanned && !v.scanning {
        act = Some(DeviceAction::Refresh);
    }
    let t = theme::get();
    let mut area = ui.available_rect_before_wrap();
    // The import's progress and the last status along the bottom.
    let foot_h = if import.is_some() || v.status.is_some() { 28.0 } else { 0.0 };
    area.max.y -= foot_h;
    if v.pane_w <= 0.0 {
        v.pane_w = 200.0;
    }
    let (left, right) = widgets::pane_split(ui, area, &mut v.pane_w, "devx");
    widgets::scroll_pane(ui, left, "devx_devices", |ui| {
        if !devices {
            ui.label(format!(" {NO_DEVICES}."));
            return;
        }
        if v.scanning && v.listings.is_empty() {
            ui.label(" Looking for devices...");
        } else if v.listings.is_empty() {
            ui.label(" No camera, phone or removable drive was found.");
        }
        for (i, l) in v.listings.iter().enumerate() {
            let icon = match l.device.kind {
                DeviceKind::Drive => Icon::Folder,
                DeviceKind::Portable => Icon::DeviceMedia,
            };
            let label = format!("{} ({} clips)", l.device.name, l.clips.len());
            let (r, _) = widgets::tree_row(ui, 0, None, Some(icon), &label, i == v.device);
            if r.clicked() && v.device != i {
                v.device = i;
                v.picked.clear();
            }
        }
        if let Some(e) = &v.error {
            ui.label(format!(" Portable devices: {e}"));
        }
    });
    let row_h = 42.0;
    widgets::scroll_pane(ui, right, "devx_clips", |ui| {
        let Some(l) = v.listings.get(v.device) else {
            return;
        };
        if let Some(e) = &l.error {
            ui.label(format!(" {e}"));
        } else if l.clips.is_empty() {
            ui.label(" No video, audio or pictures on this device.");
        }
        if l.truncated {
            ui.label(" Only the first files of this device are listed.");
        }
        for (i, c) in l.clips.iter().enumerate() {
            let on = v.picked.contains(&i);
            let r = widgets::list_row(ui, row_h, on);
            let rect = r.rect;
            let p = ui.painter();
            // The check box, the thumbnail (a file on a drive), the name, the layout and size.
            let cb = Rect::from_center_size(pos2(rect.min.x + 12.0, rect.center().y), vec2(13.0, 13.0));
            widgets::check_box(p, cb, on, true, t.text, &t.metal);
            let th = Rect::from_min_size(pos2(rect.min.x + 26.0, rect.min.y + 3.0), vec2(64.0, 36.0));
            widgets::thumb_well(p, th);
            if let (Some(path), true) = (c.path(), matches!(c.media_type, MediaType::Video | MediaType::Image)) {
                let m = MediaItem {
                    id: path.display().to_string(),
                    path: path.to_path_buf(),
                    name: c.name.clone(),
                    media_type: c.media_type,
                    width: Some(1920),
                    height: Some(1080),
                    frame_rate: Some(30.0),
                    ..Default::default()
                };
                if let Some(tex) = thumbs.get(&m, 0.0) {
                    widgets::paint_thumb(ui.painter(), th, tex);
                }
            } else if c.media_type == MediaType::Audio {
                widgets::paint_audio_page(ui.painter(), th);
            }
            let ink = widgets::list_ink(ui, on);
            let x = th.max.x + 8.0;
            let p = ui.painter();
            p.text(pos2(x, rect.min.y + 12.0), Align2::LEFT_CENTER, &c.name, t.font(t.font.ui), ink);
            let detail = format!("{}   {}   {}", c.layout, bytes_text(c.size()), c.files.first().map_or("", |f| f.dir()));
            p.text(pos2(x, rect.min.y + 29.0), Align2::LEFT_CENTER, detail, t.font(t.font.ui), ink);
            if r.clicked() {
                if on {
                    v.picked.retain(|k| *k != i);
                } else {
                    v.picked.push(i);
                }
            }
        }
    });
    if foot_h > 0.0 {
        let foot = Rect::from_min_max(pos2(area.min.x, area.max.y), pos2(area.max.x, area.max.y + foot_h));
        let mut child = ui.new_child(UiBuilder::new().max_rect(foot.shrink2(vec2(6.0, 3.0))).layout(Layout::left_to_right(Align::Center)));
        match &import {
            Some((f, what)) => {
                widgets::progress(&mut child, *f, Some(what.clone()), Some(260.0));
                if widgets::push_button(&mut child, "Cancel").clicked() {
                    act = Some(DeviceAction::Cancel);
                }
            }
            None => {
                child.label(v.status.clone().unwrap_or_default());
            }
        }
    }
    ui.allocate_rect(area.union(Rect::from_min_size(area.left_bottom(), vec2(area.width(), foot_h))), Sense::hover());
    act
}
