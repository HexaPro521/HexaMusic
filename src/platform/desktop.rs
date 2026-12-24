//! Windows, macOS and Linux: ordinary file dialogs.

use super::*;
use std::path::PathBuf;

/// Projects are files the user places, not entries in a list the program keeps.
pub const LIBRARY: bool = false;
pub const EXIT: bool = true;
pub const TOUCH: bool = false;
pub const DEFAULT_DEVICE: &str = "System default";

pub fn pick(want: Want, label: &str, exts: &[&str], many: bool) {
    let d = rfd::FileDialog::new().add_filter(label, exts);
    let files = if many { d.pick_files() } else { d.pick_file().map(|f| vec![f]) };
    if let Some(f) = files {
        emit(Event::Files(want, f.iter().map(|p| p.as_path().into()).collect()));
    }
}
pub fn ask_save(name: &str, label: &str, ext: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().add_filter(label, &[ext]).set_file_name(name).save_file()
}
pub fn ask_folder(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}
/// Hand a finished file to the user.
pub fn deliver(name: &str, data: Vec<u8>) {
    let ext = name.rsplit('.').next().unwrap_or_default();
    if let Some(path) = ask_save(name, &ext.to_uppercase(), ext) {
        emit(match std::fs::write(path, data) {
            Ok(()) => Event::Toast(format!("Saved {name}")),
            Err(e) => Event::Error(format!("Cannot write file: {e}")),
        });
    }
}
/// The path a project uses to refer to this SoundFont from now on.
pub fn keep_font(f: &FileIn) -> Result<String, String> {
    f.path.as_ref().map(|p| p.to_string_lossy().into_owned()).ok_or_else(|| "The file has no path".into())
}
/// Whether recording is allowed; `None` while the user is being asked.
pub fn microphone() -> Option<bool> {
    Some(true)
}
pub fn keep_awake(_: bool) {}
pub fn set_unsaved(_: bool) {}
pub fn drop_files(_: Want, _: &[egui::DroppedFileHandle]) {}
