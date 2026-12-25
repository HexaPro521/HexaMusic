#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    hexamusic::audio::prepare();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("HexaMusic")
            .with_app_id("hexamusic")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_icon(hexamusic::ui::icon())
            .with_drag_and_drop(true),
        wgpu_options: hexamusic::gpu::options(true),
        // The standard menu's Quit would skip the question about unsaved work.
        #[cfg(target_os = "macos")]
        event_loop_builder: Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_default_menu(false);
        })),
        ..Default::default()
    };
    eframe::run_native("HexaMusic", opts, Box::new(|cc| Ok(Box::new(hexamusic::app::App::start(cc)))))
}
