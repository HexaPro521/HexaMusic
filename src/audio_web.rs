//! Sound and MIDI in the browser. The engine runs in an audio worklet with its
//! own copy of the project; this side sends edits and commands and reads back levels.

use crate::engine::{Cmd, Fonts, Meter, Shared};
use crate::io::Settings;
use crate::model::{Id, MASTER, Project};
use crate::platform as js;
use js_sys::{Float32Array, Uint8Array};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use web_time::{Duration, Instant};

pub struct Recording {
    pub sr: u32,
    pub ch: Vec<Vec<f32>>,
    pub start: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct LiveNote {
    pub pitch: u8,
    pub vel: f32,
    pub beat: f64,
}

pub struct Audio {
    pub shared: Arc<Shared>,
    pub sr: u32,
    pub name: String,
    meters: HashMap<Id, Arc<Meter>>,
    sources: BTreeSet<Id>,
    /// Commands sent; reports from before the last one are out of date.
    seq: u32,
    waiting: Option<Vec<u8>>,
    sent_at: Instant,
    flags: (bool, bool),
    take: Option<Vec<f32>>,
}

pub fn output_names() -> Vec<String> {
    js::devices(false)
}
pub fn input_names() -> Vec<String> {
    js::devices(true)
}

impl Audio {
    pub fn open(set: &Settings, p: &Project, fonts: &Fonts) -> Result<Self, String> {
        let sr = js::audio_open(set.output.as_deref().unwrap_or(""), set.buffer);
        if sr <= 0.0 {
            return Err(js::audio_error());
        }
        let name = set.output.clone().unwrap_or_else(|| "Browser audio".into());
        let mut a = Self {
            shared: Arc::default(),
            sr: sr as u32,
            name,
            meters: HashMap::new(),
            sources: BTreeSet::new(),
            seq: 0,
            waiting: None,
            sent_at: Instant::now(),
            flags: (false, false),
            take: None,
        };
        a.sync(p, fonts);
        a.flush();
        Ok(a)
    }
    pub fn send(&mut self, c: Cmd) {
        // Edits made before a command must reach the engine before it.
        self.flush();
        let (kind, a, b, c) = match c {
            Cmd::Play { count_in } => (1, count_in, 0.0, 0.0),
            Cmd::Stop => (2, 0.0, 0.0, 0.0),
            Cmd::Seek(b) => (3, b, 0.0, 0.0),
            Cmd::NoteOn { track, pitch, vel } => (4, track as f64, pitch as f64, vel as f64),
            Cmd::NoteOff { track, pitch } => (5, track as f64, pitch as f64, 0.0),
            Cmd::Panic => (6, 0.0, 0.0, 0.0),
            Cmd::Update(_) => return,
        };
        self.command(kind, a, b, c);
    }
    fn command(&mut self, kind: u32, a: f64, b: f64, c: f64) {
        self.seq += 1;
        js::audio_command(kind, a, b, c);
    }
    fn flush(&mut self) {
        if let Some(j) = self.waiting.take() {
            js::audio_project(Uint8Array::from(&j[..]));
            self.sent_at = Instant::now();
        }
        let now = (self.shared.metronome.load(Relaxed), self.shared.recording.load(Relaxed));
        if now != self.flags {
            self.flags = now;
            self.command(7, now.0 as u8 as f64, now.1 as u8 as f64, 0.0);
        }
    }
    pub fn pump(&mut self) {
        // A drag edits every frame; the audio thread need not follow each step.
        if self.waiting.is_none() || self.sent_at.elapsed() > Duration::from_millis(40) {
            self.flush();
        }
        self.shared.out_latency.store((js::audio_latency() as f32).to_bits(), Relaxed);
        let Some(s) = js::audio_state() else { return };
        // Commands seen, beat, playing, rolling, load, then id and two levels per track.
        let s = s.to_vec();
        if s.len() < 5 {
            return;
        }
        if s[0] as u32 == self.seq {
            self.shared.set_beat(s[1]);
            self.shared.playing.store(s[2] != 0.0, Relaxed);
            self.shared.rolling.store(s[3] != 0.0, Relaxed);
        }
        self.shared.load.store((s[4] as f32).to_bits(), Relaxed);
        for m in s[5..].as_chunks::<3>().0 {
            if let Some(x) = self.meters.get(&(m[0] as Id)) {
                x.add(0, m[1] as f32);
                x.add(1, m[2] as f32);
            }
        }
        self.collect();
    }
    pub fn sync(&mut self, p: &Project, _: &Fonts) {
        self.meters = p.tracks.iter().map(|t| t.id).chain([MASTER]).map(|id| (id, self.meters.get(&id).cloned().unwrap_or_default())).collect();
        for id in p.used_sources() {
            if self.sources.insert(id)
                && let Some(s) = p.sources.get(&id)
            {
                let all = Float32Array::new_with_length((s.0.frames() * s.0.ch.len()) as u32);
                for (i, c) in s.0.ch.iter().enumerate() {
                    all.subarray((i * c.len()) as u32, ((i + 1) * c.len()) as u32).copy_from(c);
                }
                js::audio_source(id as f64, s.0.sr, s.0.ch.len() as u32, all);
            }
        }
        // The engine drops audio that no clip uses, so it is sent again if an undo brings it back.
        let used = p.used_sources();
        self.sources.retain(|s| used.contains(s));
        self.waiting = serde_json::to_vec(p).ok();
    }
    pub fn meter(&self, id: Id) -> Option<&Arc<Meter>> {
        self.meters.get(&id)
    }
    pub fn failed(&self) -> bool {
        !js::audio_error().is_empty()
    }

    pub fn start_recording(&mut self, set: &Settings) -> Result<(), String> {
        js::mic_start(set.input.as_deref().unwrap_or(""));
        self.take = Some(vec![]);
        Ok(())
    }
    /// `None` while the browser is asking the user.
    pub fn capture_ready(&mut self) -> Option<Result<(), String>> {
        match js::mic_state() {
            0 => None,
            1 => Some(Ok(())),
            _ => {
                self.take = None;
                Some(Err(js::mic_error()))
            }
        }
    }
    pub fn cancel_recording(&mut self) {
        self.take = None;
        js::mic_stop();
    }
    pub fn is_capturing(&self) -> bool {
        self.take.is_some()
    }
    fn collect(&mut self) {
        if let Some(t) = &mut self.take
            && let Some(new) = js::mic_take()
        {
            let at = t.len();
            t.resize(at + new.length() as usize, 0.0);
            new.copy_to(&mut t[at..]);
        }
    }
    pub fn capture_status(&self) -> (f64, f32) {
        let n = self.take.as_ref().map_or(0, Vec::len) / js::mic_channels().max(1) as usize;
        (n as f64 / self.sr as f64, js::mic_peak())
    }
    pub fn stop_recording(&mut self, bpm: f64, extra_ms: f32) -> Option<Recording> {
        self.collect();
        let data = self.take.take()?;
        let (n, beat) = (js::mic_channels().max(1) as usize, js::mic_beat());
        js::mic_stop();
        if data.is_empty() {
            return None;
        }
        let mut ch: Vec<Vec<f32>> = (0..n).map(|c| data.iter().skip(c).step_by(n).copied().collect()).collect();
        if n == 2 && (ch[0] == ch[1] || ch[1].iter().all(|s| *s == 0.0)) {
            ch.pop();
        }
        let latency = js::audio_latency() + js::mic_latency() + extra_ms as f64 / 1000.0;
        Some(Recording { sr: self.sr, ch, start: beat - latency * bpm / 60.0 })
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        js::audio_close();
    }
}

pub struct MidiIn {
    pub names: Vec<String>,
    off: Vec<String>,
    shared: Option<Arc<Shared>>,
}
impl MidiIn {
    pub fn open(set: &Settings, shared: Option<Arc<Shared>>, _: impl Fn()) -> Self {
        // Without permission nothing happens until the user presses the button for it.
        js::midi_open(false);
        Self { names: js::midi_names(), off: set.midi_off.clone(), shared }
    }
    pub fn poll(&mut self) -> Vec<LiveNote> {
        self.names = js::midi_names();
        let beat = self.shared.as_ref().map_or(0.0, |s| s.beat());
        let raw = js::midi_take();
        let on = |p: u8| self.names.get(p as usize).is_none_or(|n| !self.off.contains(n));
        raw.as_chunks::<4>().0.iter().filter(|m| on(m[0])).filter_map(|m| note(m[1], m[2], m[3], beat)).collect()
    }
}
fn note(status: u8, pitch: u8, vel: u8, beat: f64) -> Option<LiveNote> {
    let vel = if status & 0xF0 == 0x90 { vel as f32 / 127.0 } else { 0.0 };
    matches!(status & 0xF0, 0x80 | 0x90).then_some(LiveNote { pitch: pitch & 127, vel, beat })
}
