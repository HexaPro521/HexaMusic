//! Sound card and MIDI devices.

use crate::engine::{Cmd, Engine, Fonts, Meter, Preparer, Shared, Update};
use crate::io::Settings;
use crate::model::{Id, Project};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, I24, Sample, SampleFormat, SizedSample};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
#[cfg(not(target_os = "android"))]
use std::sync::mpsc;

const MIC_HELP: &str = if cfg!(windows) {
    " Check that Windows allows desktop apps to use the microphone."
} else if cfg!(target_os = "macos") {
    " Check that HexaMusic is allowed in System Settings > Privacy & Security > Microphone."
} else {
    ""
};

/// Audio arriving from the input device while recording.
struct Take {
    sr: u32,
    channels: usize,
    data: Mutex<Vec<f32>>,
    /// Playhead (beats) and latency (seconds) when the first sample arrived.
    start: AtomicU64,
    latency: AtomicU32,
    started: AtomicBool,
    peak: Meter2,
}
#[derive(Default)]
struct Meter2(AtomicU32);

pub struct Recording {
    pub sr: u32,
    pub ch: Vec<Vec<f32>>,
    /// Beat the first sample belongs to; may be negative.
    pub start: f64,
}

/// A note played on a MIDI keyboard.
#[derive(Clone, Copy, Debug)]
pub struct LiveNote {
    pub pitch: u8,
    /// Zero when released.
    pub vel: f32,
    pub beat: f64,
}

pub struct Audio {
    _out: cpal::Stream,
    input: Option<(cpal::Stream, Arc<Take>)>,
    tx: rtrb::Producer<Cmd>,
    trash: rtrb::Consumer<Box<Update>>,
    /// Commands that did not fit; retried next frame, in order.
    backlog: std::collections::VecDeque<Cmd>,
    prep: Preparer,
    pub shared: Arc<Shared>,
    failed: Arc<AtomicBool>,
    pub sr: u32,
    pub name: String,
}

/// Very small numbers are slow to compute with; treat them as zero.
fn flush_denormals() {
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    unsafe {
        let mut csr = 0u32;
        std::arch::asm!("stmxcsr [{}]", in(reg) &mut csr, options(nostack));
        csr |= 0x8040;
        std::arch::asm!("ldmxcsr [{}]", in(reg) &csr, options(nostack));
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        let mut fpcr: u64;
        std::arch::asm!("mrs {}, fpcr", out(reg) fpcr, options(nomem, nostack));
        fpcr |= 1 << 24;
        std::arch::asm!("msr fpcr, {}", in(reg) fpcr, options(nomem, nostack));
    }
    #[cfg(target_arch = "arm")]
    unsafe {
        let mut fpscr: u32;
        std::arch::asm!("vmrs {}, fpscr", out(reg) fpscr, options(nomem, nostack));
        fpscr |= 1 << 24;
        std::arch::asm!("vmsr fpscr, {}", in(reg) fpscr, options(nomem, nostack));
    }
}

/// Sound servers on Linux refuse a client whose cookie is not 256 bytes long, and the
/// client library sends none when the user has no cookie file. The contents do not
/// matter: programs of the same user are let in anyway.
/// Call this before other threads start, as it may set an environment variable.
pub fn prepare() {
    #[cfg(target_os = "linux")]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let home = |v: &str, rest: &str| std::env::var_os(v).map(|d| std::path::Path::new(&d).join(rest));
            let known = [home("PULSE_COOKIE", ""), home("HOME", ".config/pulse/cookie"), home("HOME", ".pulse-cookie")];
            if known.into_iter().flatten().any(|p| p.exists()) {
                return;
            }
            let own = crate::io::data_dir().join("pulse-cookie");
            let _ = std::fs::create_dir_all(crate::io::data_dir());
            if std::fs::write(&own, [0u8; 256]).is_ok() {
                unsafe { std::env::set_var("PULSE_COOKIE", own) };
            }
        });
    }
}
fn host() -> cpal::Host {
    prepare();
    cpal::default_host()
}

fn find(list: impl Iterator<Item = cpal::Device>, want: &str) -> Option<cpal::Device> {
    let mut list = list;
    list.find(|d| device_name(d) == want)
}
fn device_name(d: &cpal::Device) -> String {
    d.description().map_or_else(|_| "Unknown device".into(), |d| d.name().to_string())
}
pub fn output_names() -> Vec<String> {
    host().output_devices().map_or(vec![], |d| d.map(|d| device_name(&d)).collect())
}
pub fn input_names() -> Vec<String> {
    host().input_devices().map_or(vec![], |d| d.map(|d| device_name(&d)).collect())
}

macro_rules! by_format {
    ($fmt:expr, $f:ident($($a:expr),*)) => {
        match $fmt {
            SampleFormat::F32 => $f::<f32>($($a),*),
            SampleFormat::I16 => $f::<i16>($($a),*),
            SampleFormat::I24 => $f::<I24>($($a),*),
            SampleFormat::I32 => $f::<i32>($($a),*),
            SampleFormat::U8 => $f::<u8>($($a),*),
            f => Err(format!("The device uses an unsupported sample format ({f})")),
        }
    };
}

impl Audio {
    pub fn open(set: &Settings, project: &Project, fonts: &Fonts) -> Result<Self, String> {
        let host = host();
        let dev = set.output.as_ref().and_then(|n| find(host.output_devices().ok()?, n));
        let dev = dev.or_else(|| host.default_output_device()).ok_or("No audio output device was found")?;
        let cfg = dev.default_output_config().map_err(|e| format!("Audio output: {e}"))?;
        let sr = cfg.sample_rate();
        let mut stream_cfg: cpal::StreamConfig = cfg.into();
        // Left to themselves, Linux sound servers may choose half a second.
        let buffer = if cfg!(target_os = "linux") && set.buffer == 0 { 1024 } else { set.buffer };
        if buffer > 0 {
            stream_cfg.buffer_size = cpal::BufferSize::Fixed(buffer);
        }
        let mut prep = Preparer::new(sr as f32);
        let shared = Arc::new(Shared::default());
        let engine = Engine::new(sr as f32, prep.update(project, fonts), shared.clone());
        let (tx, rx) = rtrb::RingBuffer::new(1024);
        let (trash_tx, trash) = rtrb::RingBuffer::new(1024);
        let failed = Arc::new(AtomicBool::new(false));
        let out = by_format!(cfg.sample_format(), run_output(&dev, stream_cfg, engine, rx, trash_tx, failed.clone()))?;
        out.play().map_err(|e| format!("Audio output: {e}"))?;
        Ok(Self { _out: out, input: None, tx, trash, backlog: Default::default(), prep, shared, failed, sr, name: device_name(&dev) })
    }

    pub fn send(&mut self, c: Cmd) {
        self.backlog.push_back(c);
        self.pump();
    }
    /// Call every frame: delivers waiting commands and frees what the engine returned.
    pub fn pump(&mut self) {
        while let Some(c) = self.backlog.pop_front() {
            if let Err(rtrb::PushError::Full(c)) = self.tx.push(c) {
                self.backlog.push_front(c);
                break;
            }
        }
        while self.trash.pop().is_ok() {}
    }
    pub fn sync(&mut self, p: &Project, fonts: &Fonts) {
        let u = self.prep.update(p, fonts);
        self.send(Cmd::Update(u));
    }
    pub fn meter(&self, id: Id) -> Option<&Arc<Meter>> {
        self.prep.meters.get(&id)
    }
    /// The device went away or reported an error it cannot recover from.
    pub fn failed(&self) -> bool {
        self.failed.load(Relaxed)
    }

    /// Open the input device; samples are kept once the transport rolls.
    pub fn start_recording(&mut self, set: &Settings) -> Result<(), String> {
        let host = host();
        let dev = set.input.as_ref().and_then(|n| find(host.input_devices().ok()?, n));
        let dev = dev.or_else(|| host.default_input_device()).ok_or("No audio input device was found")?;
        let cfg = dev.default_input_config().map_err(|e| format!("Audio input: {e}.{MIC_HELP}"))?;
        let take = Arc::new(Take {
            sr: cfg.sample_rate(),
            channels: cfg.channels() as usize,
            data: Mutex::new(Vec::with_capacity(cfg.sample_rate() as usize * cfg.channels() as usize * 60)),
            start: AtomicU64::new(0),
            latency: AtomicU32::new(0),
            started: AtomicBool::new(false),
            peak: Meter2::default(),
        });
        let stream = by_format!(cfg.sample_format(), run_input(&dev, cfg.into(), take.clone(), self.shared.clone(), self.failed.clone()))?;
        stream.play().map_err(|e| format!("Audio input: {e}"))?;
        self.input = Some((stream, take));
        Ok(())
    }
    /// `None` while the user is being asked for permission. Always ready here.
    pub fn capture_ready(&mut self) -> Option<Result<(), String>> {
        Some(Ok(()))
    }
    pub fn cancel_recording(&mut self) {
        self.input = None;
    }
    pub fn is_capturing(&self) -> bool {
        self.input.is_some()
    }
    /// Seconds captured so far and the input level since the last call.
    pub fn capture_status(&self) -> (f64, f32) {
        self.input.as_ref().map_or((0.0, 0.0), |(_, t)| {
            let n = t.data.lock().map_or(0, |d| d.len());
            (n as f64 / (t.channels * t.sr as usize) as f64, f32::from_bits(t.peak.0.swap(0, Relaxed)))
        })
    }
    pub fn stop_recording(&mut self, bpm: f64, extra_ms: f32) -> Option<Recording> {
        let (stream, t) = self.input.take()?;
        drop(stream);
        let data = std::mem::take(&mut *t.data.lock().ok()?);
        if data.is_empty() {
            return None;
        }
        let n = t.channels.min(2);
        let mut ch: Vec<Vec<f32>> = (0..n).map(|c| data.iter().skip(c).step_by(t.channels).copied().collect()).collect();
        // Many microphones present as stereo with identical or empty sides.
        if n == 2 && (ch[0] == ch[1] || ch[1].iter().all(|s| *s == 0.0)) {
            ch.pop();
        }
        let latency = f32::from_bits(t.latency.load(Relaxed)) + extra_ms / 1000.0;
        let start = f64::from_bits(t.start.load(Relaxed)) - latency as f64 * bpm / 60.0;
        Some(Recording { sr: t.sr, ch, start })
    }
}

fn err_fn(failed: Arc<AtomicBool>) -> impl FnMut(cpal::Error) + Send + 'static {
    move |e| {
        // These three are notices: the stream carries on by itself.
        if !matches!(e.kind(), cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied) {
            failed.store(true, Relaxed);
        }
    }
}

fn run_output<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    mut engine: Engine,
    mut rx: rtrb::Consumer<Cmd>,
    mut trash: rtrb::Producer<Box<Update>>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    let ch = cfg.channels as usize;
    let sr = cfg.sample_rate as f32;
    let mut buf = [[0.0f32; 512]; 2];
    let mut ready = false;
    let run = move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
        if !ready {
            flush_denormals();
            ready = true;
        }
        #[cfg(target_os = "android")]
        if crate::platform::HIDDEN.load(Relaxed) {
            return data.fill(T::EQUILIBRIUM);
        }
        let t = std::time::Instant::now();
        let ts = info.timestamp();
        let lat = ts.playback.duration_since(ts.callback).as_secs_f32().min(0.5);
        engine.shared.out_latency.store(lat.to_bits(), Relaxed);
        // Leave commands queued rather than free memory here if the UI is behind.
        while trash.slots() > 0 {
            let Ok(c) = rx.pop() else { break };
            if let Some(old) = engine.command(c) {
                let _ = trash.push(old);
            }
        }
        for out in data.chunks_mut(512 * ch) {
            let n = out.len() / ch;
            let [l, r] = &mut buf;
            engine.process(&mut l[..n], &mut r[..n]);
            for (i, f) in out.chunks_mut(ch).enumerate() {
                let (l, r) = (l[i].clamp(-1.0, 1.0), r[i].clamp(-1.0, 1.0));
                for (c, s) in f.iter_mut().enumerate() {
                    *s = T::from_sample(match c {
                        _ if ch == 1 => (l + r) * 0.5,
                        0 => l,
                        1 => r,
                        _ => 0.0,
                    });
                }
            }
        }
        let load = t.elapsed().as_secs_f32() * sr / (data.len() / ch).max(1) as f32;
        let old = f32::from_bits(engine.shared.load.load(Relaxed));
        engine.shared.load.store((old + (load - old) * 0.1).to_bits(), Relaxed);
    };
    dev.build_output_stream(cfg, run, err_fn(failed), None).map_err(|e| format!("Audio output: {e}"))
}

fn run_input<T: SizedSample>(dev: &cpal::Device, cfg: cpal::StreamConfig, take: Arc<Take>, shared: Arc<Shared>, failed: Arc<AtomicBool>) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let run = move |data: &[T], info: &cpal::InputCallbackInfo| {
        let peak = data.iter().map(|s| f32::from_sample(*s).abs()).fold(0.0, f32::max);
        if peak > f32::from_bits(take.peak.0.load(Relaxed)) {
            take.peak.0.store(peak.to_bits(), Relaxed);
        }
        if !shared.rolling.load(Relaxed) || !shared.recording.load(Relaxed) {
            return;
        }
        if !take.started.swap(true, Relaxed) {
            let ts = info.timestamp();
            // The player hears the song late by the output latency, and we hear them late by this buffer's age.
            let age = ts.callback.duration_since(ts.capture).as_secs_f32().min(0.5);
            take.latency.store((age + shared.latency()).to_bits(), Relaxed);
            take.start.store(shared.beat().to_bits(), Relaxed);
        }
        // Contended only for the instant the UI reads the length.
        if let Ok(mut d) = take.data.lock() {
            d.extend(data.iter().map(|s| f32::from_sample(*s)));
        }
    };
    dev.build_input_stream(cfg, run, err_fn(failed), None).map_err(|e| format!("Audio input: {e}"))
}

// ---------------------------------------------------------------------- MIDI

/// All connected MIDI keyboards, merged.
#[cfg(not(target_os = "android"))]
pub struct MidiIn {
    _conns: Vec<midir::MidiInputConnection<()>>,
    pub names: Vec<String>,
    rx: mpsc::Receiver<LiveNote>,
}

#[cfg(not(target_os = "android"))]
impl MidiIn {
    pub fn open(set: &Settings, shared: Option<Arc<Shared>>, wake: impl Fn() + Send + Clone + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let (mut conns, mut names) = (vec![], vec![]);
        let count = midir::MidiInput::new("HexaMusic").map_or(0, |m| m.ports().len());
        for i in 0..count {
            let Ok(m) = midir::MidiInput::new("HexaMusic") else { break };
            let ports = m.ports();
            let Some(port) = ports.get(i) else { break };
            let name = m.port_name(port).unwrap_or_else(|_| format!("MIDI input {}", i + 1));
            names.push(name.clone());
            if set.midi_off.contains(&name) {
                continue;
            }
            let (tx, shared, wake) = (tx.clone(), shared.clone(), wake.clone());
            let on = move |_: u64, msg: &[u8], _: &mut ()| {
                if let [status, pitch, vel, ..] = *msg
                    && matches!(status & 0xF0, 0x80 | 0x90)
                {
                    let vel = if status & 0xF0 == 0x90 { vel as f32 / 127.0 } else { 0.0 };
                    let _ = tx.send(LiveNote { pitch: pitch & 127, vel, beat: shared.as_ref().map_or(0.0, |s| s.beat()) });
                    wake();
                }
            };
            if let Ok(c) = m.connect(port, "HexaMusic in", on, ()) {
                conns.push(c);
            }
        }
        Self { _conns: conns, names, rx }
    }
    pub fn poll(&mut self) -> Vec<LiveNote> {
        self.rx.try_iter().collect()
    }
}

/// On Android the Java side opens the keyboards and passes their notes on.
#[cfg(target_os = "android")]
pub struct MidiIn {
    pub names: Vec<String>,
    shared: Option<Arc<Shared>>,
}
#[cfg(target_os = "android")]
impl MidiIn {
    pub fn open(_: &Settings, shared: Option<Arc<Shared>>, _: impl Fn()) -> Self {
        crate::platform::open_midi();
        Self { names: vec![], shared }
    }
    pub fn poll(&mut self) -> Vec<LiveNote> {
        use crate::platform::{MIDI, MIDI_NAMES, lock};
        self.names = lock(&MIDI_NAMES).clone();
        let beat = self.shared.as_ref().map_or(0.0, |s| s.beat());
        let raw = std::mem::take(&mut *lock(&MIDI));
        raw.iter().map(|m| LiveNote { pitch: m[1] & 127, vel: if m[0] & 0xF0 == 0x90 { m[2] as f32 / 127.0 } else { 0.0 }, beat }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a sound card. Silent: the master is muted.
    /// Run with `cargo test --lib real_device -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_device_plays() {
        let mut p = crate::demo::song();
        p.master.mute = true;
        let wait = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
        for buffer in [0, 256] {
            let set = Settings { buffer, ..Default::default() };
            let mut a = Audio::open(&set, &p, &Fonts::new()).unwrap();
            a.send(Cmd::Play { count_in: 0.0 });
            wait(300);
            let (t, b) = (std::time::Instant::now(), a.shared.beat());
            for i in 0..60 {
                p.tracks[0].pan = (i % 10) as f32 * 0.01;
                a.sync(&p, &Fonts::new());
                wait(30);
            }
            let bpm = (a.shared.beat() - b) / t.elapsed().as_secs_f64() * 60.0;
            let load = f32::from_bits(a.shared.load.load(Relaxed));
            println!("{} at {} Hz, buffer {buffer}: {bpm:.1} bpm, load {:.0}%, latency {:.0} ms", a.name, a.sr, load * 100.0, a.shared.latency() * 1000.0);
            assert!((bpm - p.bpm).abs() < 5.0 && !a.failed());
            a.send(Cmd::Stop);
            wait(200);
            assert!(!a.shared.playing.load(Relaxed));
        }
        println!("outputs {:?}\ninputs {:?}", output_names(), input_names());
        println!("midi {:?}", MidiIn::open(&Settings::default(), None, || {}).names);
    }
}
