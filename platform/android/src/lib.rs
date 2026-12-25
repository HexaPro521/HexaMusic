//! Starts HexaMusic on Android. `MainActivity.java` is the other half.
#![cfg(target_os = "android")]

use android_activity::AndroidApp;

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Some(dir) = app.internal_data_path() {
        let _ = hexamusic::io::DATA_DIR.set(dir);
    }
    hexamusic::platform::ACTIVITY.store(app.activity_as_ptr(), std::sync::atomic::Ordering::Relaxed);
    let opts = eframe::NativeOptions { android_app: Some(app), wgpu_options: hexamusic::gpu::options(hexamusic::platform::try_vulkan()), ..Default::default() };
    let r = eframe::run_native("HexaMusic", opts, Box::new(|cc| Ok(Box::new(hexamusic::app::App::start(cc)))));
    if let Err(e) = r {
        eprintln!("HexaMusic: {e}");
    }
    // The window system cannot be started twice in one process.
    std::process::exit(0);
}
