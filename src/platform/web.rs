//! Browser: a thin conversation with `hexa.js`.

use super::*;
use crate::io::{self, Settings};
use crate::job::{self, Out, Task};
use js_sys::{Float32Array, Float64Array, Uint8Array};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use wasm_bindgen::prelude::*;

pub const LIBRARY: bool = true;
pub const EXIT: bool = false;
pub const TOUCH: bool = false;
pub const DEFAULT_DEVICE: &str = "Browser default";

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = hexa, js_name = pick)]
    fn js_pick(want: u32, accept: &str, many: bool);
    #[wasm_bindgen(js_namespace = hexa, js_name = deliver)]
    fn js_deliver(name: &str, data: Uint8Array);
    #[wasm_bindgen(js_namespace = hexa, js_name = store)]
    fn js_store(key: &str, data: Uint8Array);
    #[wasm_bindgen(js_namespace = hexa, js_name = fetch)]
    fn js_fetch(want: u32, key: &str);
    #[wasm_bindgen(js_namespace = hexa, js_name = remove)]
    fn js_remove(key: &str);
    #[wasm_bindgen(js_namespace = hexa, js_name = keys)]
    fn js_keys() -> Vec<String>;
    #[wasm_bindgen(js_namespace = hexa, js_name = getText)]
    fn js_get(key: &str) -> Option<String>;
    #[wasm_bindgen(js_namespace = hexa, js_name = setText)]
    fn js_set(key: &str, v: &str);
    #[wasm_bindgen(js_namespace = hexa, js_name = title)]
    pub fn set_title(t: &str);
    #[wasm_bindgen(js_namespace = hexa, js_name = unsaved)]
    fn js_unsaved(on: bool);
    #[wasm_bindgen(js_namespace = hexa, js_name = runTask)]
    fn js_run(id: u32, task: Uint8Array);
    #[wasm_bindgen(js_namespace = hexa, js_name = cancelTask)]
    fn js_cancel(id: u32);

    #[wasm_bindgen(js_namespace = hexa, js_name = audioOpen)]
    pub fn audio_open(output: &str, buffer: u32) -> f64;
    #[wasm_bindgen(js_namespace = hexa, js_name = audioClose)]
    pub fn audio_close();
    /// Empty while all is well.
    #[wasm_bindgen(js_namespace = hexa, js_name = audioError)]
    pub fn audio_error() -> String;
    #[wasm_bindgen(js_namespace = hexa, js_name = project)]
    pub fn audio_project(json: Uint8Array);
    #[wasm_bindgen(js_namespace = hexa, js_name = source)]
    pub fn audio_source(id: f64, sr: u32, channels: u32, data: Float32Array);
    #[wasm_bindgen(js_namespace = hexa, js_name = font)]
    pub fn audio_font(name: &str, data: Uint8Array);
    #[wasm_bindgen(js_namespace = hexa, js_name = command)]
    pub fn audio_command(kind: u32, a: f64, b: f64, c: f64);
    /// Latest report from the engine, once.
    #[wasm_bindgen(js_namespace = hexa, js_name = state)]
    pub fn audio_state() -> Option<Float64Array>;
    #[wasm_bindgen(js_namespace = hexa, js_name = latency)]
    pub fn audio_latency() -> f64;
    #[wasm_bindgen(js_namespace = hexa, js_name = devices)]
    pub fn devices(input: bool) -> Vec<String>;
    #[wasm_bindgen(js_namespace = hexa, js_name = scanDevices)]
    pub fn scan_devices();

    #[wasm_bindgen(js_namespace = hexa, js_name = micStart)]
    pub fn mic_start(device: &str);
    #[wasm_bindgen(js_namespace = hexa, js_name = micStop)]
    pub fn mic_stop();
    /// 0 waiting, 1 open, 2 failed.
    #[wasm_bindgen(js_namespace = hexa, js_name = micState)]
    pub fn mic_state() -> u32;
    #[wasm_bindgen(js_namespace = hexa, js_name = micError)]
    pub fn mic_error() -> String;
    #[wasm_bindgen(js_namespace = hexa, js_name = micLatency)]
    pub fn mic_latency() -> f64;
    /// Beat of the first sample, channels, then interleaved audio since the last call.
    #[wasm_bindgen(js_namespace = hexa, js_name = micTake)]
    pub fn mic_take() -> Option<Float32Array>;
    #[wasm_bindgen(js_namespace = hexa, js_name = micBeat)]
    pub fn mic_beat() -> f64;
    #[wasm_bindgen(js_namespace = hexa, js_name = micChannels)]
    pub fn mic_channels() -> u32;
    #[wasm_bindgen(js_namespace = hexa, js_name = micPeak)]
    pub fn mic_peak() -> f32;

    #[wasm_bindgen(js_namespace = hexa, js_name = midiOpen)]
    pub fn midi_open(ask: bool);
    #[wasm_bindgen(js_namespace = hexa, js_name = midiNames)]
    pub fn midi_names() -> Vec<String>;
    /// Port, status, pitch, velocity, repeated.
    #[wasm_bindgen(js_namespace = hexa, js_name = midiTake)]
    pub fn midi_take() -> Vec<u8>;
}

#[derive(Clone)]
enum Ask {
    Files(Want),
    Font(String),
}
type Reply = (mpsc::Sender<Result<Out, String>>, Arc<AtomicU32>, Arc<AtomicBool>);
thread_local! {
    static ASKS: RefCell<Vec<Ask>> = const { RefCell::new(vec![]) };
    static JOBS: RefCell<HashMap<u32, Reply>> = RefCell::default();
}
fn ask(a: Ask) -> u32 {
    ASKS.with_borrow_mut(|v| {
        v.push(a);
        v.len() as u32 - 1
    })
}

// ------------------------------------------------------ called by hexa.js

#[wasm_bindgen]
pub fn hexa_files(id: u32, names: Vec<String>, data: Vec<Uint8Array>) {
    let Some(a) = ASKS.with_borrow(|v| v.get(id as usize).cloned()) else { return };
    let mut files = names.into_iter().zip(data).map(|(n, d)| FileIn::mem(n, d.to_vec()));
    match a {
        Ask::Files(w) => emit(Event::Files(w, files.collect())),
        Ask::Font(name) => {
            let d = files.next().and_then(|f| f.data).map_or(vec![], |d| d.to_vec());
            emit(Event::Font(name, d));
        }
    }
}
/// 1 toast, 2 error, 3 a project could not be stored.
#[wasm_bindgen]
pub fn hexa_message(kind: u32, text: String) {
    emit(match kind {
        1 => Event::Toast(text),
        2 => Event::Error(text),
        _ => Event::NotSaved(text),
    });
}
#[wasm_bindgen]
pub fn hexa_wake() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}
#[wasm_bindgen]
pub fn hexa_hidden() {
    store_latest();
}
#[wasm_bindgen]
pub fn hexa_progress(id: u32, x: f32) {
    JOBS.with_borrow_mut(|j| {
        let Some((tx, progress, cancel)) = j.get(&id) else { return };
        if cancel.load(Relaxed) {
            js_cancel(id);
            let _ = tx.send(Ok(Out::Message("Export cancelled".into())));
            j.remove(&id);
        } else {
            progress.store(x.to_bits(), Relaxed);
        }
    });
    hexa_wake();
}
/// `error` is set when the worker itself broke down.
#[wasm_bindgen]
pub fn hexa_done(id: u32, data: Uint8Array, error: Option<String>) {
    if let Some((tx, ..)) = JOBS.with_borrow_mut(|j| j.remove(&id)) {
        let _ = tx.send(match error {
            Some(_) => Err("The file could not be processed".into()),
            None => job::out_from_bytes(&data.to_vec()),
        });
    }
    hexa_wake();
}

// ------------------------------------------------------ used by the program

pub fn pick(want: Want, _: &str, exts: &[&str], many: bool) {
    let accept: Vec<String> = exts.iter().map(|e| format!(".{e}")).collect();
    js_pick(ask(Ask::Files(want)), &accept.join(","), many);
}
pub fn ask_save(_: &str, _: &str, _: &str) -> Option<PathBuf> {
    None
}
pub fn ask_folder(_: &str) -> Option<PathBuf> {
    None
}
pub fn deliver(name: &str, data: Vec<u8>) {
    js_deliver(name, Uint8Array::from(&data[..]));
}
pub fn load_settings() -> Settings {
    js_get("settings").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
pub fn save_settings(s: &Settings) {
    if let Ok(j) = serde_json::to_string(s) {
        js_set("settings", &j);
    }
}
pub fn store(name: &str, p: &Project) {
    match io::project_bytes(p) {
        Ok(b) => js_store(name, Uint8Array::from(&b[..])),
        Err(e) => emit(Event::NotSaved(e)),
    }
}
pub fn remove(name: &str) {
    js_remove(name);
}
pub fn fetch_session() {
    js_fetch(ask(Ask::Files(Want::Session)), SESSION);
}
/// Names in browser storage look like paths, so the rest of the program need not care.
pub fn library_path(name: &str) -> PathBuf {
    format!("projects/{name}.{}", io::PROJECT_EXT).into()
}
pub fn library() -> Vec<String> {
    let mut v: Vec<String> = js_keys().iter().filter_map(|k| Some(k.strip_prefix("projects/")?.strip_suffix(".hexa")?.to_string())).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}
pub fn library_delete(name: &str) {
    js_remove(&library_path(name).to_string_lossy());
}
pub fn fetch(want: Want, key: &str) {
    js_fetch(ask(Ask::Files(want)), key);
}
pub fn fetch_font(name: &str) {
    // Projects from other systems hold a full path there.
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    js_fetch(ask(Ask::Font(name.into())), &format!("fonts/{base}"));
}
pub fn keep_font(f: &FileIn) -> Result<String, String> {
    js_store(&format!("fonts/{}", f.name), Uint8Array::from(&f.bytes()?[..]));
    Ok(f.name.clone())
}
pub fn microphone() -> Option<bool> {
    Some(true) // the browser asks when the input is opened
}
pub fn keep_awake(_: bool) {}
pub fn set_unsaved(on: bool) {
    js_unsaved(on);
}
pub fn drop_files(want: Want, files: &[egui::DroppedFileHandle]) {
    for f in files.iter().cloned() {
        wasm_bindgen_futures::spawn_local(async move {
            let name = f.path().file_name().unwrap_or_default().to_string_lossy().into_owned();
            match f.bytes_async().await {
                Ok(b) => emit(Event::Files(want, vec![FileIn::mem(name, b.to_vec())])),
                Err(e) => emit(Event::Error(format!("{name}: {e}"))),
            }
        });
    }
}
pub fn run(task: Task, progress: Arc<AtomicU32>, cancel: Arc<AtomicBool>) -> mpsc::Receiver<Result<Out, String>> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let (tx, rx) = mpsc::channel();
    match task.to_bytes() {
        Ok(b) => {
            let id = NEXT.fetch_add(1, Relaxed);
            JOBS.with_borrow_mut(|j| j.insert(id, (tx, progress, cancel)));
            js_run(id, Uint8Array::from(&b[..]));
        }
        Err(e) => {
            let _ = tx.send(Err(e));
        }
    }
    rx
}
