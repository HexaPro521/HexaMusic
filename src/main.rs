#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("HexaMusic")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_icon(hexamusic::ui::icon())
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("HexaMusic", opts, Box::new(|cc| Ok(Box::new(hexamusic::app::App::start(&cc.egui_ctx)))))
}
