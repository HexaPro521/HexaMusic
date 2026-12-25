//! Android: a thin conversation with `MainActivity.java`.

use super::*;
use crate::io;
use jni::objects::{JClass, JObject, JString, JValue};
use jni::{EnvUnowned, JavaVM, jni_sig, jni_str};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering::Relaxed};

pub const LIBRARY: bool = true;
pub const EXIT: bool = false;
pub const TOUCH: bool = true;
pub const DEFAULT_DEVICE: &str = "Phone default";

/// While set, the engine is held silent.
pub static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Left, top, right, bottom in pixels covered by the system.
pub static INSETS: Mutex<[f32; 4]> = Mutex::new([0.0; 4]);
/// Raw notes from MIDI keyboards: status, pitch, velocity.
pub static MIDI: Mutex<Vec<[u8; 3]>> = Mutex::new(vec![]);
pub static MIDI_NAMES: Mutex<Vec<String>> = Mutex::new(vec![]);
static WANTS: Mutex<Vec<Want>> = Mutex::new(vec![]);
/// 0 not asked, 1 waiting, 2 granted, 3 refused.
static MIC: AtomicI32 = AtomicI32::new(0);

/// The running `MainActivity`, set by `android_main` before anything else.
pub static ACTIVITY: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

/// Run `MainActivity.call(op, a, b, n)`.
fn call(op: &str, a: &str, b: &str, n: i32) {
    let c = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(c.vm().cast()) };
    let r = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        // Borrowed from the running activity, so it must not be released here.
        let me = std::mem::ManuallyDrop::new(unsafe { JObject::from_raw(env, ACTIVITY.load(Relaxed).cast()) });
        let (op, a, b) = (env.new_string(op)?, env.new_string(a)?, env.new_string(b)?);
        let args = [JValue::Object(&op), JValue::Object(&a), JValue::Object(&b), JValue::Int(n)];
        env.call_method(&*me, jni_str!("call"), jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I)V"), &args)?;
        Ok(())
    });
    if let Err(e) = r {
        emit(Event::Error(format!("Android: {e}")));
    }
}

fn vulkan_mark() -> PathBuf {
    io::data_dir().join("vulkan-trial")
}
/// Vulkan drivers of some phones crash. A trial that never reached `graphics_work`
/// ended that way, and OpenGL is used until the next version of the program.
pub fn try_vulkan() -> bool {
    let version = env!("CARGO_PKG_VERSION");
    let off = format!("{version} off");
    match std::fs::read_to_string(vulkan_mark()) {
        Ok(v) if v == off => return false,
        Ok(v) if v == version => {
            CRASHED.store(true, Relaxed);
            let _ = std::fs::write(vulkan_mark(), off);
            return false;
        }
        _ => {}
    }
    let _ = std::fs::write(vulkan_mark(), version);
    TRIAL.store(true, Relaxed);
    true
}
pub fn graphics_work() {
    if TRIAL.swap(false, Relaxed) {
        let _ = std::fs::remove_file(vulkan_mark());
    }
}
static TRIAL: AtomicBool = AtomicBool::new(false);
/// The last start ended in the graphics driver, so the project was not to blame.
pub static CRASHED: AtomicBool = AtomicBool::new(false);

/// Go to the background, as with the home button.
pub fn leave() {
    call("leave", "", "", 0);
}

/// Everything Java has to tell us.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_hexamusic_app_MainActivity_event<'a>(mut env: EnvUnowned<'a>, _: JClass<'a>, kind: i32, n: i32, text: JString<'a>) {
    let text = env.with_env(|env| -> jni::errors::Result<String> { text.try_to_string(env) }).into_outcome();
    let jni::Outcome::Ok(text) = text else { return };
    match kind {
        0 => {
            let want = lock(&WANTS).get(n as usize).copied();
            if let Some(w) = want.filter(|_| !text.is_empty()) {
                emit(Event::Files(w, text.lines().map(|p| Path::new(p).into()).collect()));
            }
        }
        1 => emit(Event::Toast(text)),
        2 => emit(Event::Error(text)),
        3 => MIC.store(if n == 1 { 2 } else { 3 }, Relaxed),
        4 => {
            let v: Vec<f32> = text.split(',').filter_map(|x| x.parse().ok()).collect();
            if let Ok(v) = v.try_into() {
                *lock(&INSETS) = v;
            }
        }
        5 => {
            let [status, pitch, vel, _] = n.to_le_bytes();
            lock(&MIDI).push([status, pitch, vel]);
        }
        6 => *lock(&MIDI_NAMES) = text.lines().map(str::to_string).collect(),
        7 => {
            HIDDEN.store(n == 1, Relaxed);
            if n == 1 {
                store_latest();
                graphics_work();
                emit(Event::Hidden);
            }
        }
        _ => {}
    }
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

pub fn pick(want: Want, _: &str, _: &[&str], many: bool) {
    let mut w = lock(&WANTS);
    w.push(want);
    let n = w.len() as i32 - 1;
    drop(w);
    call("pick", if many { "many" } else { "" }, "", n);
}
pub fn ask_save(_: &str, _: &str, _: &str) -> Option<PathBuf> {
    None
}
pub fn ask_folder(_: &str) -> Option<PathBuf> {
    None
}
pub fn deliver(name: &str, data: Vec<u8>) {
    let dir = io::data_dir().join("export");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("file");
    match std::fs::write(&path, data) {
        Ok(()) => call("deliver", &path.to_string_lossy(), name, 0),
        Err(e) => emit(Event::Error(format!("Cannot write file: {e}"))),
    }
}
pub fn keep_font(f: &FileIn) -> Result<String, String> {
    let dir = io::data_dir().join("fonts");
    let to = dir.join(&f.name);
    let err = |e| format!("Cannot keep the SoundFont: {e}");
    std::fs::create_dir_all(&dir).map_err(err)?;
    std::fs::copy(f.path.as_ref().ok_or("The file has no path")?, &to).map_err(err)?;
    Ok(to.to_string_lossy().into_owned())
}
pub fn microphone() -> Option<bool> {
    match MIC.load(Relaxed) {
        2 => Some(true),
        1 => None,
        // A refusal is reported once; the next attempt asks again.
        3 => {
            MIC.store(0, Relaxed);
            Some(false)
        }
        _ => {
            MIC.store(1, Relaxed);
            call("mic", "", "", 0);
            None
        }
    }
}
pub fn keep_awake(on: bool) {
    call("awake", "", "", on as i32);
}
pub fn open_midi() {
    call("midi", "", "", 0);
}
pub fn set_unsaved(_: bool) {}
pub fn drop_files(_: Want, _: &[egui::DroppedFileHandle]) {}
