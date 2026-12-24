//! Building blocks and instruments. Nothing here allocates while rendering.

use crate::model::{AudioData, db_to_gain};
use std::f32::consts::{PI, TAU};

pub struct Rng(u32);
impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed | 1)
    }
    /// White noise, -1..1
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as i32 as f32 / i32::MAX as f32
    }
}

/// Topology-preserving state variable filter; safe to modulate every sample.
#[derive(Clone, Copy, Default)]
pub struct Svf {
    a: f32,
    b: f32,
}
#[derive(Clone, Copy, Default)]
pub struct SvfCoef {
    a1: f32,
    a2: f32,
    a3: f32,
    k: f32,
}
impl SvfCoef {
    /// `res` 0..1
    pub fn new(freq: f32, res: f32, sr: f32) -> Self {
        let g = (PI * freq.clamp(10.0, sr * 0.45) / sr).tan();
        let k = 2.0 - 1.94 * res.clamp(0.0, 1.0);
        let a1 = 1.0 / (1.0 + g * (g + k));
        Self { a1, a2: g * a1, a3: g * g * a1, k }
    }
}
impl Svf {
    /// `mode`: 0 low-pass, 1 band-pass, 2 high-pass
    #[inline]
    pub fn run(&mut self, x: f32, c: &SvfCoef, mode: u8) -> f32 {
        let v3 = x - self.b;
        let v1 = c.a1 * self.a + c.a2 * v3;
        let v2 = self.b + c.a2 * self.a + c.a3 * v3;
        self.a = 2.0 * v1 - self.a;
        self.b = 2.0 * v2 - self.b;
        match mode {
            0 => v2,
            1 => c.k * v1,
            _ => x - c.k * v1 - v2,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Stage {
    #[default]
    Off,
    Attack,
    Decay,
    Release,
}
#[derive(Clone, Copy, Default)]
pub struct Env {
    stage: Stage,
    v: f32,
}
#[derive(Clone, Copy)]
pub struct Adsr {
    a: f32,
    d: f32,
    s: f32,
    r: f32,
}
impl Adsr {
    /// Times in seconds.
    pub fn new(p: &[f32], sr: f32) -> Self {
        // Exponential segments fall by 60 dB in the stated time.
        let k = |t: f32| (-6.9 / (t.max(0.001) * sr)).exp();
        Self { a: 1.0 / (p[0].max(0.0005) * sr), d: k(p[1]), s: p[2], r: k(p[3]) }
    }
}
impl Env {
    pub fn on(&mut self) {
        self.stage = Stage::Attack;
    }
    pub fn off(&mut self) {
        if self.stage != Stage::Off {
            self.stage = Stage::Release;
        }
    }
    pub fn active(&self) -> bool {
        self.stage != Stage::Off
    }
    #[inline]
    pub fn next(&mut self, p: &Adsr) -> f32 {
        match self.stage {
            Stage::Off => self.v = 0.0,
            Stage::Attack => {
                self.v += p.a;
                if self.v >= 1.0 {
                    self.v = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.v = p.s + (self.v - p.s) * p.d;
                if p.s < 1e-4 && self.v < 1e-4 {
                    self.stage = Stage::Off;
                }
            }
            Stage::Release => {
                self.v *= p.r;
                if self.v < 1e-4 {
                    self.stage = Stage::Off;
                }
            }
        }
        self.v
    }
}

pub fn pitch_hz(p: f32) -> f32 {
    440.0 * ((p - 69.0) / 12.0).exp2()
}

/// Smooths the step of a saw or square so it does not alias badly.
#[inline]
fn blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let t = t / dt;
        2.0 * t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}
#[inline]
fn osc(wave: u8, ph: f32, dt: f32) -> f32 {
    let pulse = |w: f32| {
        let t2 = (ph + 1.0 - w).fract();
        (if ph < w { 1.0 } else { -1.0 }) + blep(ph, dt) - blep(t2, dt)
    };
    match wave {
        0 => (ph * TAU).sin(),
        1 => 1.0 - 4.0 * (ph - 0.5).abs(),
        2 => 2.0 * ph - 1.0 - blep(ph, dt),
        3 => pulse(0.5),
        _ => pulse(0.25),
    }
}

// --------------------------------------------------------------------- synth

const UNI: usize = 7;
#[derive(Clone, Copy, Default)]
struct Voice {
    pitch: u8,
    vel: f32,
    held: bool,
    age: u64,
    /// Current pitch, for glide.
    cur: f32,
    p1: [f32; UNI],
    p2: [f32; UNI],
    amp: Env,
    fenv: Env,
    f: [Svf; 2],
}

pub struct Synth {
    voices: [Voice; 16],
    clock: u64,
    last: f32,
    lfo: f32,
    rng: Rng,
}

impl Default for Synth {
    fn default() -> Self {
        Self { voices: Default::default(), clock: 0, last: 60.0, lfo: 0.0, rng: Rng::new(0x9E37) }
    }
}

impl Synth {
    fn note_on(&mut self, pitch: u8, vel: f32) {
        self.clock += 1;
        // A free voice, else the oldest released one, else the oldest.
        let i = (0..self.voices.len())
            .min_by_key(|&i| {
                let v = &self.voices[i];
                (v.amp.active(), v.held, v.age)
            })
            .unwrap_or(0);
        let mut ph = [0.0; UNI];
        ph.iter_mut().for_each(|p| *p = self.rng.next().abs().min(0.999));
        ph[0] = 0.0;
        let v = &mut self.voices[i];
        let amp = Env { v: v.amp.v, ..Default::default() };
        *v = Voice { pitch, vel, held: true, age: self.clock, cur: self.last, p1: ph, p2: ph, amp, f: v.f, ..Default::default() };
        v.amp.on();
        v.fenv.on();
        self.last = pitch as f32;
    }
    fn note_off(&mut self, pitch: u8) {
        for v in self.voices.iter_mut().filter(|v| v.held && v.pitch == pitch) {
            v.held = false;
            v.amp.off();
            v.fenv.off();
        }
    }
    fn render(&mut self, p: &[f32], sr: f32, l: &mut [f32], r: &mut [f32]) {
        let (w1, w2) = (p[0] as u8, p[1] as u8);
        let n = p[6] as usize + 1;
        let amp = Adsr::new(&p[17..21], sr);
        let fen = Adsr::new(&p[13..17], sr);
        let level = db_to_gain(p[25]) * 0.5 / (n as f32).sqrt();
        let glide = if p[24] > 0.001 { 1.0 - (-3.0 * 16.0 / (p[24] * sr)).exp() } else { 1.0 };
        // Per-unison detune ratio and stereo position.
        let mut det = [1.0f32; UNI];
        let mut pan = [(0.0f32, 0.0f32); UNI];
        for i in 0..n {
            let x = if n > 1 { 2.0 * i as f32 / (n - 1) as f32 - 1.0 } else { 0.0 };
            det[i] = (x * p[7] / 1200.0).exp2();
            let a = (x * 0.7 + 1.0) * PI / 4.0;
            pan[i] = (a.cos(), a.sin());
        }
        let mode = p[8] as u8;
        for (cl, cr) in l.chunks_mut(16).zip(r.chunks_mut(16)) {
            self.lfo = (self.lfo + p[21] * cl.len() as f32 / sr).fract();
            let lfo = (self.lfo * TAU).sin();
            for v in self.voices.iter_mut().filter(|v| v.amp.active()) {
                v.cur += (v.pitch as f32 - v.cur) * glide;
                let pitch = v.cur + lfo * p[22] / 100.0;
                let d1 = pitch_hz(pitch) / sr;
                let d2 = pitch_hz(pitch + p[2] + p[3] / 100.0) / sr;
                let oct = v.fenv.v * p[11] + (v.cur - 60.0) / 12.0 * p[12] + lfo * p[23] + (v.vel - 0.8);
                let c = SvfCoef::new(p[9] * oct.exp2(), p[10], sr);
                let g = level * (0.25 + 0.75 * v.vel) * v.vel.sqrt();
                for (l, r) in cl.iter_mut().zip(cr.iter_mut()) {
                    let (mut a, mut b) = (0.0, 0.0);
                    for i in 0..n {
                        let (i1, i2) = ((d1 * det[i]).min(0.45), (d2 * det[i]).min(0.45));
                        let s = osc(w1, v.p1[i], i1) * (1.0 - p[4]) + osc(w2, v.p2[i], i2) * p[4];
                        v.p1[i] = (v.p1[i] + i1).fract();
                        v.p2[i] = (v.p2[i] + i2).fract();
                        a += s * pan[i].0;
                        b += s * pan[i].1;
                    }
                    if p[5] > 0.0 {
                        a += self.rng.next() * p[5];
                        b += self.rng.next() * p[5];
                    }
                    let e = v.amp.next(&amp) * g;
                    v.fenv.next(&fen);
                    *l += v.f[0].run(a, &c, mode) * e;
                    *r += v.f[1].run(b, &c, mode) * e;
                }
            }
        }
    }
}

// --------------------------------------------------------------------- drums

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Kick,
    Rim,
    Snare,
    Clap,
    ClosedHat,
    OpenHat,
    Tom(i8),
    Crash,
    Ride,
    Cowbell,
    Shaker,
}

/// General MIDI percussion map.
pub fn drum_for(pitch: u8) -> Option<(Hit, &'static str)> {
    Some(match pitch {
        35 => (Hit::Kick, "Kick 2"),
        36 => (Hit::Kick, "Kick"),
        37 => (Hit::Rim, "Rimshot"),
        38 => (Hit::Snare, "Snare"),
        39 => (Hit::Clap, "Clap"),
        40 => (Hit::Snare, "Snare 2"),
        41 => (Hit::Tom(-9), "Tom 1"),
        42 => (Hit::ClosedHat, "Closed hat"),
        43 => (Hit::Tom(-6), "Tom 2"),
        44 => (Hit::ClosedHat, "Pedal hat"),
        45 => (Hit::Tom(-3), "Tom 3"),
        46 => (Hit::OpenHat, "Open hat"),
        47 => (Hit::Tom(0), "Tom 4"),
        48 => (Hit::Tom(3), "Tom 5"),
        49 => (Hit::Crash, "Crash"),
        50 => (Hit::Tom(6), "Tom 6"),
        51 | 53 | 59 => (Hit::Ride, "Ride"),
        52 | 55 | 57 => (Hit::Crash, "Crash 2"),
        54 | 69 | 70 | 82 => (Hit::Shaker, "Shaker"),
        56 => (Hit::Cowbell, "Cowbell"),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct DrumVoice {
    hit: Hit,
    on: bool,
    t: f32,
    vel: f32,
    ph: [f32; 6],
    f: [Svf; 2],
    choke: f32,
    pan: f32,
}

pub struct Drums {
    voices: [DrumVoice; 16],
    rng: Rng,
}
impl Default for Drums {
    fn default() -> Self {
        let v = DrumVoice { hit: Hit::Kick, on: false, t: 0.0, vel: 0.0, ph: [0.0; 6], f: Default::default(), choke: 1.0, pan: 0.0 };
        Self { voices: [v; 16], rng: Rng::new(0xBEEF) }
    }
}

impl Drums {
    fn note_on(&mut self, pitch: u8, vel: f32) {
        let Some((hit, _)) = drum_for(pitch) else { return };
        if matches!(hit, Hit::ClosedHat | Hit::OpenHat) {
            for v in self.voices.iter_mut().filter(|v| v.hit == Hit::OpenHat) {
                v.choke = 0.995;
            }
        }
        let i = (0..16).max_by(|&a, &b| {
            let k = |i: usize| (!self.voices[i].on, self.voices[i].t);
            k(a).partial_cmp(&k(b)).unwrap_or(std::cmp::Ordering::Equal)
        });
        let pan = match hit {
            Hit::ClosedHat | Hit::OpenHat => 0.2,
            Hit::Tom(s) => s as f32 * -0.05,
            Hit::Crash => -0.3,
            Hit::Ride | Hit::Shaker => 0.35,
            Hit::Cowbell => -0.2,
            _ => 0.0,
        };
        self.voices[i.unwrap_or(0)] = DrumVoice { hit, on: true, t: 0.0, vel, ph: [0.0; 6], f: Default::default(), choke: 1.0, pan };
    }
    fn render(&mut self, p: &[f32], sr: f32, l: &mut [f32], r: &mut [f32]) {
        let dt = 1.0 / sr;
        let level = db_to_gain(p[11]);
        let drive = 1.0 + p[10] * 5.0;
        let comp = level / drive.powf(0.6);
        let rng = &mut self.rng;
        for v in self.voices.iter_mut().filter(|v| v.on) {
            let dec = |t: f32, len: f32| (-t * 5.0 / len).exp();
            // Filter for the noise part, and how long the voice lives.
            let (c, mode, life) = match v.hit {
                Hit::Kick => (SvfCoef::new(3500.0, 0.0, sr), 2, p[1] * 2.5),
                Hit::Snare => (SvfCoef::new(1600.0, 0.1, sr), 2, p[4] * 2.5),
                Hit::Clap => (SvfCoef::new(1250.0, 0.6, sr), 1, 0.6),
                Hit::ClosedHat => (SvfCoef::new(p[6], 0.2, sr), 2, p[7] * 2.5),
                Hit::OpenHat => (SvfCoef::new(p[6], 0.2, sr), 2, p[7] * 15.0),
                Hit::Crash => (SvfCoef::new(p[6] * 0.55, 0.1, sr), 2, p[9] * 2.0),
                Hit::Ride => (SvfCoef::new(p[6] * 0.8, 0.3, sr), 2, p[9] * 1.6),
                Hit::Cowbell => (SvfCoef::new(850.0, 0.4, sr), 1, 0.7),
                Hit::Shaker => (SvfCoef::new(6500.0, 0.3, sr), 1, 0.25),
                Hit::Rim => (SvfCoef::new(1700.0, 0.6, sr), 1, 0.15),
                Hit::Tom(_) => (SvfCoef::new(900.0, 0.0, sr), 0, 0.9),
            };
            let (gl, gr) = ((1.0 - v.pan).min(1.0), (1.0 + v.pan).min(1.0));
            let g = v.vel * v.vel.sqrt();
            let sine = |ph: &mut f32, hz: f32| {
                *ph = (*ph + hz * dt).fract();
                (*ph * TAU).sin()
            };
            for (l, r) in l.iter_mut().zip(r.iter_mut()) {
                let t = v.t;
                let metal = |ph: &mut [f32; 6], base: f32| {
                    const R: [f32; 6] = [1.0, 1.342, 1.2312, 1.6532, 1.9523, 2.1523];
                    let mut s = 0.0;
                    for (p, k) in ph.iter_mut().zip(R) {
                        *p = (*p + base * k * dt).fract();
                        s += if *p < 0.5 { 0.166 } else { -0.166 };
                    }
                    s
                };
                let s = match v.hit {
                    Hit::Kick => {
                        let hz = p[0] * (1.0 + 5.0 * (-t * 45.0).exp() + 1.2 * (-t * 14.0).exp());
                        let click = v.f[0].run(rng.next(), &c, mode) * (-t * 350.0).exp() * p[2];
                        sine(&mut v.ph[0], hz) * dec(t, p[1] * 1.6) + click
                    }
                    Hit::Snare => {
                        let hz = p[3] * (1.0 + 0.7 * (-t * 60.0).exp());
                        let tone = sine(&mut v.ph[0], hz) * 0.6 + sine(&mut v.ph[1], hz * 1.78) * 0.3;
                        let noise = v.f[0].run(rng.next(), &c, mode) * dec(t, p[4] * 1.5);
                        tone * dec(t, p[4]) * (1.0 - p[5] * 0.6) + noise * p[5] * 0.9
                    }
                    Hit::Clap => {
                        let e = if t < 0.03 { (-(t % 0.01) * 250.0).exp() } else { dec(t - 0.03, 0.25) };
                        v.f[0].run(rng.next(), &c, mode) * e * 1.6
                    }
                    Hit::ClosedHat => v.f[0].run(metal(&mut v.ph, 420.0) + rng.next() * 0.3, &c, mode) * dec(t, p[7] * 1.4) * 0.8,
                    Hit::OpenHat => v.f[0].run(metal(&mut v.ph, 420.0) + rng.next() * 0.3, &c, mode) * dec(t, p[7] * 9.0) * 0.75,
                    Hit::Crash => v.f[0].run(metal(&mut v.ph, 310.0) * 0.6 + rng.next() * 0.5, &c, mode) * dec(t, p[9] * 1.5) * 0.6,
                    Hit::Ride => {
                        let bell = v.f[1].run(metal(&mut v.ph, 520.0), &c, 1) * (-t * 9.0).exp();
                        v.f[0].run(rng.next() * 0.35, &c, mode) * dec(t, p[9]) * 0.4 + bell * 0.6
                    }
                    Hit::Cowbell => {
                        let sq = |ph: &mut f32, hz: f32| {
                            *ph = (*ph + hz * dt).fract();
                            if *ph < 0.5 { 0.5 } else { -0.5 }
                        };
                        let x = sq(&mut v.ph[0], 545.0) + sq(&mut v.ph[1], 815.0);
                        v.f[0].run(x, &c, mode) * (0.6 * (-t * 60.0).exp() + 0.4 * dec(t, 0.5))
                    }
                    Hit::Shaker => v.f[0].run(rng.next(), &c, mode) * (t * 90.0).min(1.0) * dec(t, 0.14) * 0.7,
                    Hit::Rim => (sine(&mut v.ph[0], 1720.0) + v.f[0].run(rng.next(), &c, mode)) * dec(t, 0.05) * 0.7,
                    Hit::Tom(semi) => {
                        let hz = 130.0 * ((semi as f32 + p[8]) / 12.0).exp2() * (1.0 + 0.8 * (-t * 30.0).exp());
                        sine(&mut v.ph[0], hz) * dec(t, 0.55) + v.f[0].run(rng.next(), &c, mode) * (-t * 60.0).exp() * 0.3
                    }
                };
                let s = (s * drive * g).tanh() * comp;
                *l += s * gl;
                *r += s * gr;
                if v.choke < 1.0 {
                    v.vel *= v.choke;
                }
                v.t += dt;
            }
            v.on = v.t < life && v.vel > 1e-4;
        }
    }
}

// ------------------------------------------------------------------- sampler

#[derive(Clone, Copy, Default)]
struct SampleVoice {
    pitch: u8,
    vel: f32,
    held: bool,
    age: u64,
    pos: f64,
    fresh: bool,
    env: Env,
    f: [Svf; 2],
}
#[derive(Default)]
pub struct Sampler {
    voices: [SampleVoice; 16],
    clock: u64,
}

/// Four-point interpolated read.
#[inline]
pub fn read(ch: &[f32], pos: f64) -> f32 {
    let i = pos.floor();
    let t = (pos - i) as f32;
    let i = i as isize;
    let g = |k: isize| usize::try_from(i + k).ok().and_then(|k| ch.get(k)).copied().unwrap_or(0.0);
    let (a, b, c, d) = (g(-1), g(0), g(1), g(2));
    let c1 = 0.5 * (c - a);
    let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let c3 = 0.5 * (d - a) + 1.5 * (b - c);
    ((c3 * t + c2) * t + c1) * t + b
}

impl Sampler {
    fn note_on(&mut self, pitch: u8, vel: f32) {
        self.clock += 1;
        let i = (0..16)
            .min_by_key(|&i| {
                let v = &self.voices[i];
                (v.env.active(), v.held, v.age)
            })
            .unwrap_or(0);
        self.voices[i] = SampleVoice { pitch, vel, held: true, age: self.clock, fresh: true, ..Default::default() };
        self.voices[i].env.on();
    }
    fn note_off(&mut self, pitch: u8, one_shot: bool) {
        for v in self.voices.iter_mut().filter(|v| v.held && v.pitch == pitch) {
            v.held = false;
            if !one_shot {
                v.env.off();
            }
        }
    }
    fn render(&mut self, p: &[f32], src: &AudioData, sr: f32, l: &mut [f32], r: &mut [f32]) {
        let env = Adsr::new(&p[4..8], sr);
        let level = db_to_gain(p[9]);
        let c = SvfCoef::new(p[8], 0.1, sr);
        let end = src.frames() as f64;
        let start = p[2] as f64 * end;
        let (a, b) = (&src.ch[0], &src.ch[src.ch.len() - 1]);
        for v in self.voices.iter_mut().filter(|v| v.env.active()) {
            if v.fresh {
                v.pos = start;
                v.fresh = false;
            }
            let semis = v.pitch as f64 - p[0].round() as f64 + p[1] as f64 / 100.0;
            let step = (semis / 12.0).exp2() * src.sr as f64 / sr as f64;
            let g = level * v.vel;
            for (l, r) in l.iter_mut().zip(r.iter_mut()) {
                if v.pos >= end {
                    if p[3] == 2.0 && end - start > 1.0 {
                        v.pos = start + (v.pos - end) % (end - start);
                    } else {
                        v.env = Env::default();
                        break;
                    }
                }
                let e = v.env.next(&env) * g;
                *l += v.f[0].run(read(a, v.pos), &c, 0) * e;
                *r += v.f[1].run(read(b, v.pos), &c, 0) * e;
                v.pos += step;
            }
        }
    }
}

// ----------------------------------------------------------------- SoundFont

pub struct SoundFontPlayer {
    synth: rustysynth::Synthesizer,
    program: (i32, i32),
}

impl SoundFontPlayer {
    pub fn new(font: &std::sync::Arc<rustysynth::SoundFont>, sr: f32) -> Option<Self> {
        let set = rustysynth::SynthesizerSettings::new(sr as i32);
        Some(Self { synth: rustysynth::Synthesizer::new(font, &set).ok()?, program: (-1, -1) })
    }
    /// Bank 128 is percussion, which the player keeps on channel 10.
    fn chan(&self) -> i32 {
        if self.program.0 == 128 { 9 } else { 0 }
    }
    fn select(&mut self, bank: i32, preset: i32) {
        if self.program != (bank, preset) {
            self.synth.note_off_all(false);
            self.program = (bank, preset);
            let ch = self.chan();
            self.synth.process_midi_message(ch, 0xB0, 0, if bank == 128 { 0 } else { bank });
            self.synth.process_midi_message(ch, 0xC0, preset, 0);
        }
    }
}

// ------------------------------------------------------------ common wrapper

#[allow(clippy::large_enum_variant)]
pub enum Voices {
    None,
    Synth(Synth),
    Drums(Drums),
    Sampler(Sampler),
    Sf2(SoundFontPlayer),
}

pub struct InstCtx<'a> {
    pub params: &'a [f32],
    pub sr: f32,
    pub source: Option<&'a AudioData>,
    pub program: (i32, i32),
}

impl Voices {
    pub fn note_on(&mut self, pitch: u8, vel: f32, c: &InstCtx) {
        match self {
            Voices::None => {}
            Voices::Synth(s) => s.note_on(pitch, vel),
            Voices::Drums(d) => d.note_on(pitch, vel),
            Voices::Sampler(s) => s.note_on(pitch, vel),
            Voices::Sf2(s) => {
                s.select(c.program.0, c.program.1);
                let ch = s.chan();
                s.synth.note_on(ch, pitch as i32, (vel * 127.0).round().max(1.0) as i32);
            }
        }
    }
    pub fn note_off(&mut self, pitch: u8, c: &InstCtx) {
        match self {
            Voices::None | Voices::Drums(_) => {}
            Voices::Synth(s) => s.note_off(pitch),
            Voices::Sampler(s) => s.note_off(pitch, c.params[3] == 1.0),
            Voices::Sf2(s) => {
                let ch = s.chan();
                s.synth.note_off(ch, pitch as i32)
            }
        }
    }
    /// Whether a held note should sound when playback starts in its middle.
    pub fn chases(&self) -> bool {
        matches!(self, Voices::Synth(_) | Voices::Sf2(_))
    }
    /// Adds into `l` and `r`.
    pub fn render(&mut self, c: &InstCtx, l: &mut [f32], r: &mut [f32]) {
        if l.is_empty() {
            return;
        }
        match self {
            Voices::None => {}
            Voices::Synth(s) => s.render(c.params, c.sr, l, r),
            Voices::Drums(d) => d.render(c.params, c.sr, l, r),
            Voices::Sampler(s) => {
                if let Some(src) = c.source {
                    s.render(c.params, src, c.sr, l, r);
                }
            }
            Voices::Sf2(s) => {
                // The player overwrites its buffers; blocks are always empty at this point.
                s.synth.render(l, r);
                let g = db_to_gain(c.params[0]);
                l.iter_mut().chain(r.iter_mut()).for_each(|x| *x *= g);
            }
        }
    }
}
