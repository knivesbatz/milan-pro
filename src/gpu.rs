//! R50: the GPU compositor (`engine::gpu`, which has no egui) and the UI's painter. With the `wgpu` feature eframe
//! paints through wgpu on the adapter Preferences › Video chose (`wgpu_options`), the compositor shares that device
//! (`attach`), and a frame it composed is registered with the painter as it is (`register`: R21c, no copy).
use std::sync::{Mutex, MutexGuard};
use eframe::egui::TextureId;
use crate::engine::gpu::Output;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The UI's painter: where `register` lands.
#[cfg(feature = "wgpu")]
static RENDERER: Mutex<Option<std::sync::Arc<eframe::egui::mutex::RwLock<eframe::egui_wgpu::Renderer>>>> = Mutex::new(None);

/// eframe's wgpu painter set up for Milan Pro: Vulkan (OpenGL only where there is none), on the adapter Preferences ›
/// Video chose (`choice`, as `engine::gpu::choose` reads it) when it exists, else the automatic one; the compositor's
/// limits.
#[cfg(feature = "wgpu")]
pub fn wgpu_options(choice: &str) -> eframe::egui_wgpu::WgpuConfiguration {
    use crate::engine::gpu::{automatic, device_descriptor, vulkan};
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew, wgpu};
    use std::sync::Arc;
    let choice = choice.to_string();
    let select = move |adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>| -> Result<wgpu::Adapter, String> {
        let fits = |a: &&wgpu::Adapter| surface.is_none_or(|s| !s.get_capabilities(a).formats.is_empty());
        let usable = adapters.iter().filter(fits);
        let named = usable.clone().filter(vulkan).find(|a| a.get_info().name == choice);
        named
            .or_else(|| automatic(usable.clone().filter(vulkan)))
            .or_else(|| automatic(usable.clone()))
            .or_else(|| usable.clone().next())
            .cloned()
            .ok_or_else(|| "No graphics adapter can show the window".to_string())
    };
    WgpuConfiguration {
        wgpu_setup: WgpuSetup::CreateNew(WgpuSetupCreateNew {
            instance_descriptor: wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN | wgpu::Backends::GL, ..Default::default() },
            native_adapter_selector: Some(Arc::new(select)),
            device_descriptor: Arc::new(|adapter| {
                if adapter.get_info().backend == wgpu::Backend::Vulkan {
                    device_descriptor(adapter)
                } else {
                    wgpu::DeviceDescriptor {
                        label: Some("milan"),
                        required_features: wgpu::Features::empty(),
                        required_limits: wgpu::Limits { max_texture_dimension_2d: 8192, ..wgpu::Limits::downlevel_webgl2_defaults() },
                        memory_hints: Default::default(),
                    }
                }
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The UI paints through wgpu: the compositor runs on its device when that is a Vulkan one (`engine::gpu::attach`),
/// and composed frames are registered with its painter. Before `engine::gpu::choose`.
#[cfg(feature = "wgpu")]
pub fn attach(rs: &eframe::egui_wgpu::RenderState) {
    crate::engine::gpu::attach(&rs.adapter, &rs.device, &rs.queue, &rs.available_adapters);
    *lock(&RENDERER) = Some(rs.renderer.clone());
    // R59: the Dashboard names the adapter the window is drawn on.
    let info = rs.adapter.get_info();
    crate::engine::sysinfo::set_display_adapter(format!("{} ({:?})", info.name, info.backend));
}

/// A frame the GPU composed, registered with the UI's painter as an egui texture; None when the UI does not paint
/// through the compositor's device (or paints through OpenGL, feature `glow`).
pub fn register(out: &Output) -> Option<TextureId> {
    #[cfg(feature = "wgpu")]
    {
        let (device, view) = out.native()?;
        let ui = lock(&RENDERER).clone()?;
        let mut r = ui.write();
        Some(r.register_native_texture(&device, &view, eframe::egui_wgpu::wgpu::FilterMode::Linear))
    }
    #[cfg(not(feature = "wgpu"))]
    {
        let _ = out;
        None
    }
}

/// `register`'s texture freed again, once the frame it showed is gone.
pub fn unregister(id: TextureId) {
    #[cfg(feature = "wgpu")]
    if let Some(ui) = lock(&RENDERER).clone() {
        ui.write().free_texture(&id);
    }
    #[cfg(not(feature = "wgpu"))]
    let _ = id;
}

/// Preview textures replaced during this UI frame, with the frames they show: kept until the next frame starts.
/// The Video Preview has already drawn the old texture into this frame's shapes by the time the new frame arrives
/// (`decode::Screen::upload` runs at the end of `update`), so freeing it at once made the painter skip it ("Missing
/// texture") and the preview flash blank on every new GPU frame during playback. Keeping the picture also keeps its
/// texture out of the pool, so the compositor cannot draw the next frame into it before it is shown.
static RETIRED: Mutex<Vec<(TextureId, Box<dyn std::any::Any + Send>)>> = Mutex::new(Vec::new());

/// A replaced preview texture and what keeps its frame alive, freed by the next `free_retired`.
pub fn retire(id: TextureId, keep: Box<dyn std::any::Any + Send>) {
    lock(&RETIRED).push((id, keep));
}

/// Frees the textures retired during the previous UI frame, which has been painted by now. Called first thing in
/// every `update`.
pub fn free_retired() {
    let done = std::mem::take(&mut *lock(&RETIRED));
    for (id, keep) in done {
        unregister(id);
        drop(keep);
    }
}

#[cfg(test)]
mod tests {
    /// The preview flicker fix: a replaced texture stays registered (and its frame alive) until the next UI frame.
    #[test]
    fn retired_preview_textures_live_until_the_next_frame() {
        let alive = std::sync::Arc::new(());
        super::retire(eframe::egui::TextureId::User(9_000_001), Box::new(alive.clone()));
        assert_eq!(std::sync::Arc::strong_count(&alive), 2, "kept through the frame it was replaced in");
        super::free_retired();
        assert_eq!(std::sync::Arc::strong_count(&alive), 1, "freed when the next frame starts");
    }
}
