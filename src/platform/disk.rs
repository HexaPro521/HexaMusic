//! Storage and background work where there are files and threads.

use super::*;
use crate::io::{self, Settings};
use crate::job::{Out, Task};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, mpsc};

pub fn load_settings() -> Settings {
    std::fs::read(io::data_dir().join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
pub fn save_settings(s: &Settings) {
    let _ = std::fs::create_dir_all(io::data_dir());
    if let Ok(j) = serde_json::to_vec_pretty(s) {
        let _ = std::fs::write(io::data_dir().join("settings.json"), j);
    }
}

/// Store a project under a name in the program's own folder, in the background.
pub fn store(name: &str, p: &Project) {
    let (path, p) = (io::data_dir().join(name), p.clone());
    std::thread::spawn(move || io::save_project(&path, &p));
}
pub fn remove(name: &str) {
    let _ = std::fs::remove_file(io::data_dir().join(name));
}
pub fn fetch_session() {
    let p = io::data_dir().join(SESSION);
    emit(Event::Files(Want::Session, if p.exists() { vec![p.as_path().into()] } else { vec![] }));
}

fn library_dir() -> PathBuf {
    io::data_dir().join("projects")
}
pub fn library_path(name: &str) -> PathBuf {
    let _ = std::fs::create_dir_all(library_dir());
    library_dir().join(format!("{name}.{}", io::PROJECT_EXT))
}
/// Names of the projects kept by the program itself, for systems without a normal file dialog.
pub fn library() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(library_dir()).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| io::ext(p) == io::PROJECT_EXT).filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned())).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}
pub fn library_delete(name: &str) {
    let _ = std::fs::remove_file(library_path(name));
}

/// Run a task on a thread. The receiver closes when it is done.
pub fn run(task: Task, progress: Arc<AtomicU32>, cancel: Arc<AtomicBool>) -> mpsc::Receiver<Result<Out, String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut report = |x: f32| {
            progress.store(x.to_bits(), Relaxed);
            !cancel.load(Relaxed)
        };
        // A decoder that panics on a strange file must not go unnoticed.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task.run(&mut report)));
        let _ = tx.send(r.unwrap_or_else(|_| Err("The file could not be processed".into())));
    });
    rx
}
