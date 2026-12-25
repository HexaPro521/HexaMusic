//! HexaMusic: a multitrack music editor.
//!
//! Without the `app` feature only the sound engine and file formats are built;
//! that is what runs inside the browser's audio thread and workers.

pub mod demo;
pub mod dsp;
pub mod edit;
pub mod engine;
pub mod fx;
pub mod io;
pub mod job;
#[cfg(target_arch = "wasm32")]
mod libc_web;
pub mod model;
pub mod params;

#[cfg(feature = "app")]
pub mod app;
#[cfg(all(feature = "app", not(target_arch = "wasm32")))]
pub mod audio;
#[cfg(all(feature = "app", target_arch = "wasm32"))]
#[path = "audio_web.rs"]
pub mod audio;
#[cfg(feature = "app")]
pub mod gpu;
#[cfg(feature = "app")]
pub mod platform;
#[cfg(feature = "app")]
pub mod ui;
