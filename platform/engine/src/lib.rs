//! The sound engine on its own, for the browser's audio thread (`worklet.js`) and
//! its background workers (`worker.js`). No imports besides `progress`, and a plain
//! C interface, because audio worklets lack what generated bindings rely on.
#![cfg(target_arch = "wasm32")]

use hexamusic::engine::{Cmd, Engine, Fonts, Meter, Preparer, Shared};
use hexamusic::io;
use hexamusic::job::{Task, out_to_bytes};
use hexamusic::model::{AudioData, Id, Project, Source};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

const MAX: usize = 4096;

struct Live {
    engine: Engine,
    prep: Preparer,
    project: Project,
    sources: BTreeMap<Id, Source>,
    out: Box<[[f32; MAX]; 2]>,
    /// Beat, playing, rolling, recording, then id and two levels per track.
    state: Vec<f64>,
}
thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    static FONTS: RefCell<Fonts> = RefCell::default();
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(vec![]) };
}

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Returns 0 to cancel.
    fn progress(x: f32) -> i32;
}

/// Memory for the caller to fill; the function it is passed to takes it over.
#[unsafe(no_mangle)]
pub extern "C" fn alloc(n: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; n].into_boxed_slice()).cast()
}
fn take(p: *mut u8, n: usize) -> Vec<u8> {
    unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n)) }.into_vec()
}

#[unsafe(no_mangle)]
pub extern "C" fn start(sr: f32) {
    let project = Project::new();
    let mut prep = Preparer::new(sr);
    let first = prep.update(&project, &Fonts::new());
    let engine = Engine::new(sr, first, Arc::new(Shared::default()));
    LIVE.set(Some(Live { engine, prep, project, sources: BTreeMap::new(), out: Box::new([[0.0; MAX]; 2]), state: vec![] }));
}
fn live(f: impl FnOnce(&mut Live)) {
    LIVE.with_borrow_mut(|l| {
        if let Some(l) = l {
            f(l)
        }
    });
}
impl Live {
    fn update(&mut self) {
        let u = FONTS.with_borrow(|f| self.prep.update(&self.project, f));
        self.engine.command(Cmd::Update(u));
    }
}

/// Audio used by clips: all of one channel, then the other, as bytes of f32.
#[unsafe(no_mangle)]
pub extern "C" fn source(id: f64, sr: u32, channels: usize, p: *mut u8, n: usize) {
    let all = hexamusic::job::bytes_to_floats(&take(p, n));
    let ch = all.chunks_exact((all.len() / channels.max(1)).max(1)).map(<[f32]>::to_vec).collect();
    live(|l| {
        l.sources.insert(id as Id, Source(Arc::new(AudioData::new("", sr, ch))));
    });
}
/// The project as JSON, without its audio.
#[unsafe(no_mangle)]
pub extern "C" fn project(p: *mut u8, n: usize) {
    let json = take(p, n);
    live(|l| {
        let Ok(mut p) = serde_json::from_slice::<Project>(&json) else { return };
        let used = p.used_sources();
        l.sources.retain(|id, _| used.contains(id));
        p.sources = l.sources.clone();
        l.project = p;
        l.update();
    });
}
#[unsafe(no_mangle)]
pub extern "C" fn font(name: *mut u8, name_len: usize, p: *mut u8, n: usize) {
    let (name, data) = (String::from_utf8_lossy(&take(name, name_len)).into_owned(), take(p, n));
    if let Ok(f) = io::parse_font(&data[..]) {
        FONTS.with_borrow_mut(|m| m.insert(name, f));
        live(Live::update);
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn command(kind: u32, a: f64, b: f64, c: f64) {
    live(|l| {
        let track = a as Id;
        let cmd = match kind {
            1 => Cmd::Play { count_in: a },
            2 => Cmd::Stop,
            3 => Cmd::Seek(a),
            4 => Cmd::NoteOn { track, pitch: b as u8, vel: c as f32 },
            5 => Cmd::NoteOff { track, pitch: b as u8 },
            6 => Cmd::Panic,
            _ => {
                l.engine.shared.metronome.store(a != 0.0, Relaxed);
                l.engine.shared.recording.store(b != 0.0, Relaxed);
                return;
            }
        };
        l.engine.command(cmd);
    });
}
/// Render the next frames. Left is at the returned address, right `MAX` floats after it.
#[unsafe(no_mangle)]
pub extern "C" fn process(frames: usize) -> *const f32 {
    let mut at = std::ptr::null();
    live(|l| {
        let n = frames.min(MAX);
        let [a, b] = &mut *l.out;
        l.engine.process(&mut a[..n], &mut b[..n]);
        a[..n].iter_mut().chain(&mut b[..n]).for_each(|s| *s = s.clamp(-1.0, 1.0));
        at = l.out[0].as_ptr();
    });
    at
}
/// Playhead in beats, before or after a call to `process`.
#[unsafe(no_mangle)]
pub extern "C" fn beat() -> f64 {
    let mut b = 0.0;
    live(|l| b = l.engine.shared.beat());
    b
}
/// 1 while playing past any count-in, plus 2 when recording is on.
#[unsafe(no_mangle)]
pub extern "C" fn rolling() -> u32 {
    let mut r = 0;
    live(|l| r = l.engine.shared.rolling.load(Relaxed) as u32 + 2 * l.engine.shared.recording.load(Relaxed) as u32);
    r
}
#[unsafe(no_mangle)]
pub extern "C" fn state() -> *const f64 {
    let mut at = std::ptr::null();
    live(|l| {
        let s = &l.engine.shared;
        l.state.clear();
        l.state.extend([s.beat(), s.playing.load(Relaxed) as u8 as f64, s.rolling.load(Relaxed) as u8 as f64]);
        let meters: &HashMap<Id, Arc<Meter>> = &l.prep.meters;
        for (id, m) in meters {
            let [a, b] = m.take();
            l.state.extend([*id as f64, a as f64, b as f64]);
        }
        at = l.state.as_ptr();
    });
    at
}
#[unsafe(no_mangle)]
pub extern "C" fn state_len() -> usize {
    let mut n = 0;
    live(|l| n = l.state.len());
    n
}

/// Run a task from `hexamusic::job`. The answer is at `result`, this many bytes long.
#[unsafe(no_mangle)]
pub extern "C" fn run(p: *mut u8, n: usize) -> usize {
    let task = take(p, n);
    let mut last = -1.0;
    let mut report = |x: f32| {
        if x - last < 0.005 {
            return true;
        }
        last = x;
        unsafe { progress(x) != 0 }
    };
    let out = FONTS.with_borrow(|f| Task::from_bytes(&task, f)).and_then(|t| t.run(&mut report));
    RESULT.set(out_to_bytes(out));
    RESULT.with_borrow(Vec::len)
}
#[unsafe(no_mangle)]
pub extern "C" fn result() -> *const u8 {
    RESULT.with_borrow(|r| r.as_ptr())
}
