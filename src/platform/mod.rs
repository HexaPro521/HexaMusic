//! What differs between desktop systems, Android and the browser.
//!
//! Every platform offers the same functions. Answers that may take a while
//! (a file being chosen, a permission being granted) arrive later as an [`Event`].

use crate::io::FileIn;
use crate::model::{Id, Project};
use std::sync::{Mutex, MutexGuard, OnceLock};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "android")]
pub use android::*;
#[cfg(target_arch = "wasm32")]
pub mod web;
#[cfg(target_arch = "wasm32")]
pub use web::*;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod desktop;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub use desktop::*;
#[cfg(not(target_arch = "wasm32"))]
mod disk;
#[cfg(not(target_arch = "wasm32"))]
pub use disk::*;

/// Why a file was asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Want {
    Open,
    /// At this beat, on this track if it fits.
    Import(f64, Option<Id>),
    Sample(Id),
    Font(Id),
    /// The work that was open when the program last ended.
    Session,
}

pub enum Event {
    Files(Want, Vec<FileIn>),
    /// A SoundFont that was stored earlier: the name the project uses, and its bytes.
    Font(String, Vec<u8>),
    Toast(String),
    Error(String),
    /// Saving did not work after all.
    NotSaved(String),
    /// The program was put in the background.
    Hidden,
}

static INBOX: Mutex<Vec<Event>> = Mutex::new(vec![]);
pub static CTX: OnceLock<egui::Context> = OnceLock::new();
/// Unsaved work, kept where it can be stored at the moment the program is put aside.
pub static LATEST: Mutex<Option<Project>> = Mutex::new(None);

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn emit(e: Event) {
    lock(&INBOX).push(e);
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}
pub fn events() -> Vec<Event> {
    std::mem::take(&mut lock(&INBOX))
}

pub const SESSION: &str = "session.hexa";
/// Store the latest unsaved work now.
pub fn store_latest() {
    if let Some(p) = lock(&LATEST).take() {
        store(SESSION, &p);
    }
}
