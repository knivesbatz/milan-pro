//! R59: the Dashboard window (VEGAS 23's View › Window › Dashboard, system statistics): the processor's load and Milan
//! Pro's share, memory in use and Milan Pro's working set, the display adapter (the one the window is drawn on, from
//! wgpu's adapter info) and what composes the video, each graphics adapter's memory, free space on the project's and
//! the temp folder's drives, the playback's frame rate and dropped frames, and the caches. The system readings come
//! from `engine::sysinfo::Sampler`'s thread about once a second (only while this window is open); the playback and
//! cache figures are the app's own counters. Drawing it costs a copy of the last reading.
use eframe::egui::*;
use crate::engine::sysinfo::{Snapshot, bytes_text};
use super::widgets;

/// The playback's figures while the timeline plays (`Preview::playback`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayFigures {
    pub fps: Option<f64>,
    pub shown: u64,
    pub dropped: u64,
    pub decoders: u32,
    pub cache_hits: u32,
}

/// Everything the window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DashInfo {
    pub snap: Snapshot,
    /// The system readings are taken in this run (not in tests or the screenshot harness).
    pub live: bool,
    /// The adapter the window is drawn on ("NVIDIA GeForce RTX 3060 (Vulkan)").
    pub display: String,
    /// What composes the video (`engine::gpu::status`).
    pub compositor: String,
    pub target_fps: f64,
    pub playback: Option<PlayFigures>,
    /// Dynamic RAM Preview: (frames, bytes) held and its cap in bytes.
    pub ram_preview: (i64, usize, usize),
    /// The disk frame cache's cap in bytes (0: off).
    pub disk_cache_cap: u64,
}

fn pct_bar(ui: &mut Ui, frac: f32, text: String) {
    widgets::progress(ui, frac.clamp(0.0, 1.0), Some(text), Some(220.0));
}

fn heading(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).strong());
    ui.end_row();
}

pub fn dashboard(ui: &mut Ui, d: &DashInfo) {
    let s = &d.snap;
    let off = || if d.live { "Reading...".to_string() } else { "Not read in this run".to_string() };
    ScrollArea::vertical().id_salt("dashboard").auto_shrink([false, false]).show(ui, |ui| {
        Frame::NONE.inner_margin(6).show(ui, |ui| {
            if !d.live {
                ui.label("System readings are off in this run (tests and the screenshot harness read nothing of the machine).");
                ui.add_space(4.0);
            }
            Grid::new("dashboard_grid").num_columns(2).spacing([12.0, 5.0]).show(ui, |ui| {
                heading(ui, "Processor");
                ui.label("System:");
                match s.cpu {
                    Some(c) => pct_bar(ui, c / 100.0, format!("{c:.0} % of {} logical processors", s.cores)),
                    None => {
                        ui.label(off());
                    }
                }
                ui.end_row();
                ui.label("Milan Pro:");
                match s.cpu_app {
                    Some(c) => pct_bar(ui, c / 100.0, format!("{c:.0} %")),
                    None => {
                        ui.label(off());
                    }
                }
                ui.end_row();

                heading(ui, "Memory");
                ui.label("In use:");
                match s.ram {
                    Some((used, total)) => pct_bar(ui, used as f32 / total.max(1) as f32, format!("{} of {}", bytes_text(used), bytes_text(total))),
                    None => {
                        ui.label(off());
                    }
                }
                ui.end_row();
                ui.label("Milan Pro:");
                ui.label(s.ram_app.map_or_else(off, bytes_text));
                ui.end_row();

                heading(ui, "Graphics");
                ui.label("Display:");
                ui.label(d.display.as_str());
                ui.end_row();
                ui.label("Video:");
                ui.label(if d.compositor.is_empty() { "Compositing on the CPU." } else { d.compositor.as_str() });
                ui.end_row();
                if s.gpus.is_empty() {
                    ui.label("Adapters:");
                    ui.label(off());
                    ui.end_row();
                }
                for g in &s.gpus {
                    ui.label(format!("{}:", g.name));
                    match (g.used, g.budget) {
                        (Some(u), Some(b)) if b > 0 => pct_bar(
                            ui,
                            u as f32 / b as f32,
                            format!("Milan Pro uses {} of {} ({} dedicated)", bytes_text(u), bytes_text(b), bytes_text(g.dedicated)),
                        ),
                        _ => {
                            ui.label(format!("{} dedicated", bytes_text(g.dedicated)));
                        }
                    }
                    ui.end_row();
                }

                heading(ui, "Storage");
                if s.disks.is_empty() {
                    ui.label("Free space:");
                    ui.label(off());
                    ui.end_row();
                }
                for k in &s.disks {
                    ui.label(format!("{}:", k.what)).on_hover_text(k.path.display().to_string());
                    let used = k.total.saturating_sub(k.free);
                    pct_bar(ui, used as f32 / k.total.max(1) as f32, format!("{} free of {}", bytes_text(k.free), bytes_text(k.total)));
                    ui.end_row();
                }

                heading(ui, "Playback");
                ui.label("Frame rate:");
                match &d.playback {
                    Some(p) => {
                        let rate = p.fps.map_or("-".to_string(), |f| format!("{f:.2}"));
                        ui.label(format!("{rate} (target {:.3})", d.target_fps));
                        ui.end_row();
                        ui.label("Dropped:");
                        let pct = 100.0 * p.dropped as f64 / (p.shown + p.dropped).max(1) as f64;
                        ui.label(format!("{} frames ({pct:.1} %) of {}", p.dropped, p.shown + p.dropped));
                        ui.end_row();
                        ui.label("Decoders:");
                        ui.label(format!("{} live, cache hits {} %", p.decoders, p.cache_hits));
                    }
                    None => {
                        ui.label(format!("stopped (target {:.3})", d.target_fps));
                    }
                }
                ui.end_row();

                heading(ui, "Caches");
                ui.label("RAM preview:");
                let (frames, bytes, cap) = d.ram_preview;
                pct_bar(ui, bytes as f32 / cap.max(1) as f32, format!("{frames} frames, {} of {}", bytes_text(bytes as u64), bytes_text(cap as u64)));
                ui.end_row();
                ui.label("Disk cache:");
                match (s.disk_cache, d.disk_cache_cap) {
                    (_, 0) => {
                        ui.label("off (Preferences › Video)");
                    }
                    (Some(b), cap) => pct_bar(ui, b as f32 / cap as f32, format!("{} of {}", bytes_text(b), bytes_text(cap))),
                    (None, cap) => {
                        ui.label(format!("{} at most", bytes_text(cap)));
                    }
                }
                ui.end_row();
            });
        });
    });
}
