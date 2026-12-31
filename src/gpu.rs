//! Which graphics system draws the program: Vulkan, DirectX 12 or Metal where there is one
//! and OpenGL otherwise. In a browser it is WebGL.

#[cfg(not(target_arch = "wasm32"))]
use eframe::wgpu::{self, Backend, Backends};
#[cfg(not(target_arch = "wasm32"))]
use eframe::{egui_wgpu, wgpu::Limits};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

/// `modern: false` leaves only OpenGL. WGPU_BACKEND=vulkan, dx12, metal or gl chooses by hand.
#[cfg(not(target_arch = "wasm32"))]
pub fn options(modern: bool) -> egui_wgpu::WgpuConfiguration {
    let mut o = egui_wgpu::WgpuConfiguration::default();
    if let egui_wgpu::WgpuSetup::CreateNew(s) = &mut o.wgpu_setup {
        if !modern {
            s.instance_descriptor.backends = Backends::GL;
        }
        // The usual demands are more than the interface needs and older phones offer.
        s.device_descriptor = Arc::new(|a| wgpu::DeviceDescriptor {
            label: Some("HexaMusic"),
            required_limits: Limits::downlevel_webgl2_defaults().using_resolution(a.limits()),
            ..Default::default()
        });
    }
    o
}

/// For people, such as "Vulkan, NVIDIA GeForce RTX 4070".
#[cfg(not(target_arch = "wasm32"))]
pub fn describe(cc: &eframe::CreationContext) -> String {
    let Some(r) = &cc.wgpu_render_state else { return "Unknown".into() };
    let i = r.adapter.get_info();
    let system = match i.backend {
        Backend::Vulkan => "Vulkan",
        Backend::Metal => "Metal",
        Backend::Dx12 => "DirectX 12",
        Backend::Gl => "OpenGL",
        _ => "None",
    };
    if i.name.is_empty() { system.into() } else { format!("{system}, {}", i.name) }
}
#[cfg(target_arch = "wasm32")]
pub fn describe(_: &eframe::CreationContext) -> String {
    "WebGL".into()
}
