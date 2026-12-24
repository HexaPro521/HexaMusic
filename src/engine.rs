//! Plays a project. The same engine runs in the audio callback and for export.
//!
//! The UI thread prepares an [`Update`] (project snapshot plus any new instrument
//! or effect state); the audio thread swaps it in and hands the old one back to be
//! freed, so the audio thread never allocates, frees or waits.

use crate::dsp::{InstCtx, SoundFontPlayer, Voices, read};
use crate::fx::FxRt;
use crate::model::*;
use crate::params::{InstKind, MAX_PARAMS};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

pub const BLOCK: usize = 64;

/// Peak levels since the UI last looked.
#[derive(Default)]
pub struct Meter([AtomicU32; 2]);
impl Meter {
    pub(crate) fn add(&self, ch: usize, v: f32) {
        // A lost race costs one meter frame, nothing more.
        if v > f32::from_bits(self.0[ch].load(Relaxed)) {
            self.0[ch].store(v.to_bits(), Relaxed);
        }
    }
    pub fn take(&self) -> [f32; 2] {
        [0, 1].map(|c| f32::from_bits(self.0[c].swap(0, Relaxed)))
    }
}

/// State visible to both the UI and the audio thread.
#[derive(Default)]
pub struct Shared {
    beat: AtomicU64,
    pub playing: AtomicBool,
    /// Playing and past any count-in.
    pub rolling: AtomicBool,
    pub recording: AtomicBool,
    pub metronome: AtomicBool,
    pub load: AtomicU32,
    /// Seconds between rendering a sample and hearing it.
    pub out_latency: AtomicU32,
}
impl Shared {
    pub fn beat(&self) -> f64 {
        f64::from_bits(self.beat.load(Relaxed))
    }
    pub fn latency(&self) -> f32 {
        f32::from_bits(self.out_latency.load(Relaxed))
    }
    pub fn set_beat(&self, b: f64) {
        self.beat.store(b.to_bits(), Relaxed);
    }
}

pub enum Cmd {
    Update(Box<Update>),
    /// Start, after this many beats of count-in.
    Play { count_in: f64 },
    Stop,
    Seek(f64),
    NoteOn { track: Id, pitch: u8, vel: f32 },
    NoteOff { track: Id, pitch: u8 },
    Panic,
}

struct FxSlot {
    id: Id,
    rt: Option<FxRt>,
}

const MAX_HELD: usize = 128;

struct TrackRt {
    id: Id,
    /// `None` in an update means "keep what is running".
    voices: Option<Voices>,
    fx: Vec<FxSlot>,
    meter: Arc<Meter>,
    /// Sounding sequenced notes and the beat they end on.
    held: [(u8, f64); MAX_HELD],
    n_held: usize,
    gain: Option<[f32; 2]>,
    buf: [[f32; BLOCK]; 2],
}

pub struct Update {
    project: Project,
    tracks: Vec<TrackRt>,
}

/// Remembers what the engine already runs so updates only build what is new.
pub struct Preparer {
    sr: f32,
    inst: HashMap<Id, (InstKind, Option<String>)>,
    fx: HashSet<Id>,
    pub meters: HashMap<Id, Arc<Meter>>,
}

pub type Fonts = BTreeMap<String, Arc<rustysynth::SoundFont>>;

impl Preparer {
    pub fn new(sr: f32) -> Self {
        Self { sr, inst: HashMap::new(), fx: HashSet::new(), meters: HashMap::new() }
    }
    pub fn update(&mut self, p: &Project, fonts: &Fonts) -> Box<Update> {
        let mut project = p.clone();
        for n in project.tracks.iter_mut().flat_map(|t| &mut t.clips).filter_map(Clip::notes_mut) {
            for n in n.iter_mut() {
                if n.start.abs() < 1e-6 {
                    n.start = 0.0;
                }
            }
            n.sort_by(|a, b| a.start.total_cmp(&b.start));
        }
        let (mut inst, mut fx) = (HashMap::new(), HashSet::new());
        let mut meters = HashMap::new();
        let tracks = p
            .tracks
            .iter()
            .chain([&p.master])
            .map(|t| {
                // A font that is not loaded yet must be rebuilt once it is.
                let font = t.inst.sf2.clone().filter(|f| t.inst.kind == InstKind::SoundFont && fonts.contains_key(f));
                let key = (t.inst.kind, font);
                let voices = if t.kind != TrackKind::Instrument {
                    Some(Voices::None)
                } else if self.inst.get(&t.id) == Some(&key) {
                    None
                } else {
                    Some(match key.0 {
                        InstKind::Synth => Voices::Synth(Default::default()),
                        InstKind::Drums => Voices::Drums(Default::default()),
                        InstKind::Sampler => Voices::Sampler(Default::default()),
                        InstKind::SoundFont => {
                            let font = key.1.as_ref().and_then(|k| fonts.get(k));
                            font.and_then(|f| SoundFontPlayer::new(f, self.sr)).map_or(Voices::None, Voices::Sf2)
                        }
                    })
                };
                inst.insert(t.id, key);
                let slots = t.fx.iter().map(|f| {
                    fx.insert(f.id);
                    FxSlot { id: f.id, rt: (!self.fx.contains(&f.id)).then(|| FxRt::new(f.kind, self.sr)) }
                });
                let meter = self.meters.get(&t.id).cloned().unwrap_or_default();
                meters.insert(t.id, meter.clone());
                TrackRt {
                    id: t.id,
                    voices,
                    fx: slots.collect(),
                    meter,
                    held: [(0, 0.0); MAX_HELD],
                    n_held: 0,
                    gain: None,
                    buf: [[0.0; BLOCK]; 2],
                }
            })
            .collect();
        (self.inst, self.fx, self.meters) = (inst, fx, meters);
        Box::new(Update { project, tracks })
    }
}

#[derive(Clone, Copy)]
struct Event {
    at: u16,
    on: bool,
    pitch: u8,
    vel: f32,
}

pub struct Engine {
    sr: f32,
    cur: Box<Update>,
    pub shared: Arc<Shared>,
    /// Playhead in samples.
    pos: f64,
    playing: bool,
    stopping: bool,
    starting: bool,
    chase: bool,
    count_in: f64,
    events: Vec<Event>,
    click: (f32, f32),
}

impl Engine {
    pub fn new(sr: f32, first: Box<Update>, shared: Arc<Shared>) -> Self {
        Self {
            sr,
            cur: first,
            shared,
            pos: 0.0,
            playing: false,
            stopping: false,
            starting: false,
            chase: false,
            count_in: 0.0,
            events: Vec::with_capacity(512),
            click: (1.0, 0.0),
        }
    }
    /// Beats per sample.
    fn bps(&self) -> f64 {
        self.cur.project.bpm / 60.0 / self.sr as f64
    }

    /// Returns something the caller must free away from the audio thread.
    pub fn command(&mut self, c: Cmd) -> Option<Box<Update>> {
        match c {
            Cmd::Update(mut new) => {
                let beat = self.pos * self.bps();
                let same_tempo = self.cur.project.bpm == new.project.bpm;
                for t in &mut new.tracks {
                    let Some(old) = self.cur.tracks.iter_mut().find(|o| o.id == t.id) else { continue };
                    t.gain = old.gain;
                    if t.voices.is_none() {
                        std::mem::swap(&mut t.voices, &mut old.voices);
                        t.held = old.held;
                        t.n_held = old.n_held;
                    }
                    for f in t.fx.iter_mut().filter(|f| f.rt.is_none()) {
                        if let Some(o) = old.fx.iter_mut().find(|o| o.id == f.id) {
                            std::mem::swap(&mut f.rt, &mut o.rt);
                        }
                    }
                }
                std::mem::swap(&mut self.cur, &mut new);
                if !same_tempo {
                    self.pos = (beat / self.bps()).round();
                }
                return Some(new);
            }
            Cmd::Play { count_in } => {
                self.count_in = (count_in / self.bps()).round();
                self.playing = true;
                self.stopping = false;
                self.starting = true;
                self.chase = true;
                self.shared.playing.store(true, Relaxed);
            }
            Cmd::Stop => {
                if self.playing && self.count_in <= 0.0 {
                    self.stopping = true; // one more block, faded out
                } else {
                    self.halt();
                }
            }
            Cmd::Seek(b) => {
                self.release_all();
                self.pos = (b.max(0.0) / self.bps() + 1e-6).floor();
                self.chase = true;
                self.shared.set_beat(self.pos * self.bps());
            }
            Cmd::NoteOn { track, pitch, vel } => self.live(track, |v, c| v.note_on(pitch, vel, c)),
            Cmd::NoteOff { track, pitch } => self.live(track, |v, c| v.note_off(pitch, c)),
            Cmd::Panic => {
                self.release_all();
                let p = &self.cur.project;
                for (t, rt) in p.tracks.iter().zip(&mut self.cur.tracks) {
                    if let Some(v) = &mut rt.voices {
                        let c = inst_ctx(p, t, &t.inst.params, self.sr);
                        (0..128).for_each(|n| v.note_off(n, &c));
                    }
                }
            }
        }
        None
    }
    fn halt(&mut self) {
        self.playing = false;
        self.stopping = false;
        self.count_in = 0.0;
        self.shared.playing.store(false, Relaxed);
        self.shared.rolling.store(false, Relaxed);
        self.release_all();
    }
    fn live(&mut self, track: Id, f: impl FnOnce(&mut Voices, &InstCtx)) {
        let p = &self.cur.project;
        if let Some(i) = p.tracks.iter().position(|t| t.id == track)
            && let Some(v) = &mut self.cur.tracks[i].voices
        {
            f(v, &inst_ctx(p, &p.tracks[i], &p.tracks[i].inst.params, self.sr));
        }
    }
    fn release_all(&mut self) {
        let p = &self.cur.project;
        for (t, rt) in p.tracks.iter().zip(&mut self.cur.tracks) {
            if let Some(v) = &mut rt.voices {
                let c = inst_ctx(p, t, &t.inst.params, self.sr);
                for h in &rt.held[..rt.n_held] {
                    v.note_off(h.0, &c);
                }
            }
            rt.n_held = 0;
        }
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let mut done = 0;
        while done < l.len() {
            let mut n = (l.len() - done).min(BLOCK);
            let counting = self.playing && self.count_in > 0.0;
            let rolling = self.playing && !counting;
            let p = &self.cur.project;
            let mut wrap = None;
            if counting {
                n = n.min(self.count_in.ceil() as usize).max(1);
            } else if rolling && p.loop_on && !self.shared.recording.load(Relaxed) {
                let (a, b) = p.loop_range;
                let (a, b) = ((a / self.bps() + 1e-6).floor(), (b / self.bps()).round());
                if self.pos < b && self.pos + n as f64 >= b {
                    n = ((b - self.pos) as usize).clamp(1, n);
                    wrap = Some(a);
                }
            }
            self.shared.rolling.store(rolling, Relaxed);
            self.block(rolling, counting, &mut l[done..done + n], &mut r[done..done + n]);
            if counting {
                self.count_in -= n as f64;
            } else if rolling {
                self.pos += n as f64;
                if self.stopping {
                    self.halt();
                } else if let Some(a) = wrap {
                    self.release_all();
                    self.pos = a;
                    self.chase = true;
                }
            }
            done += n;
        }
        self.shared.set_beat(self.pos * self.bps());
    }

    fn block(&mut self, rolling: bool, counting: bool, out_l: &mut [f32], out_r: &mut [f32]) {
        let n = out_l.len();
        let bps = self.bps();
        let sr = self.sr;
        let Update { project: p, tracks } = &mut *self.cur;
        let p = &*p;
        let (b0, b1) = (self.pos * bps, (self.pos + n as f64) * bps);
        let (master, tracks) = tracks.split_last_mut().expect("master is always present");
        master.buf = [[0.0; BLOCK]; 2];
        tracks.iter_mut().for_each(|t| t.buf = [[0.0; BLOCK]; 2]);
        let solo = |id: Option<Id>| p.tracks.iter().any(|t| Some(t.id) == id && t.solo);
        let any_solo = p.tracks.iter().any(|t| t.solo);
        let chase = std::mem::take(&mut self.chase) && rolling;
        let fade_in = std::mem::take(&mut self.starting) && rolling;

        // Buses come second, once everything that feeds them is in.
        for pass in [false, true] {
            for i in 0..p.tracks.len() {
                let t = &p.tracks[i];
                if (t.kind == TrackKind::Bus) != pass {
                    continue;
                }
                let rt = &mut tracks[i];
                if t.kind == TrackKind::Instrument {
                    let mut params = [0.0; MAX_PARAMS];
                    let np = t.inst.params.len().min(MAX_PARAMS);
                    params[..np].copy_from_slice(&t.inst.params[..np]);
                    for lane in &t.auto {
                        if let (AutoTarget::Inst(k), Some(v)) = (lane.target, lane.value(b0))
                            && k < np
                        {
                            params[k] = t.inst.kind.specs()[k].from_norm(v);
                        }
                    }
                    if rolling {
                        collect(t, rt, &mut self.events, p.bpm, (b0, b1), bps, n, chase);
                    }
                    let c = inst_ctx(p, t, &params, sr);
                    let mut at = 0;
                    let [bl, br] = &mut rt.buf;
                    let voices = rt.voices.as_mut();
                    if let Some(v) = voices {
                        for e in self.events.drain(..) {
                            let to = e.at as usize;
                            v.render(&c, &mut bl[at..to], &mut br[at..to]);
                            at = to;
                            if e.on { v.note_on(e.pitch, e.vel, &c) } else { v.note_off(e.pitch, &c) }
                        }
                        v.render(&c, &mut bl[at..n], &mut br[at..n]);
                    }
                    self.events.clear();
                } else if t.kind == TrackKind::Audio && rolling {
                    for c in t.clips.iter().filter(|c| !c.muted) {
                        audio_clip(p, c, self.pos, bps, sr, n, &mut rt.buf);
                    }
                    if self.stopping || fade_in {
                        for i in 0..n {
                            let g = (i as f32 + 0.5) / n as f32;
                            let g = if self.stopping { 1.0 - g } else { g };
                            rt.buf[0][i] *= g;
                            rt.buf[1][i] *= g;
                        }
                    }
                }
                let on = !t.mute && (pass || !any_solo || t.solo || solo(t.output));
                strip(t, rt, p.bpm, b0, n, on);
                let buf = rt.buf;
                let dst = t.output.and_then(|o| p.tracks.iter().position(|b| b.id == o && b.kind == TrackKind::Bus));
                add(dst.filter(|_| !pass).map_or(&mut master.buf, |d| &mut tracks[d].buf), &buf, 1.0, n);
                for &(bus, db) in t.sends.iter().filter(|_| !pass) {
                    if let Some(d) = p.tracks.iter().position(|b| b.id == bus && b.kind == TrackKind::Bus) {
                        add(&mut tracks[d].buf, &buf, db_to_gain(db), n);
                    }
                }
            }
        }
        strip(&p.master, master, p.bpm, b0, n, !p.master.mute);
        out_l.copy_from_slice(&master.buf[0][..n]);
        out_r.copy_from_slice(&master.buf[1][..n]);

        if (counting || rolling) && (counting || self.shared.metronome.load(Relaxed)) {
            let (a, b) = if counting { (-self.count_in * bps, (n as f64 - self.count_in) * bps) } else { (b0, b1) };
            let unit = p.beat_len();
            let k = ((a - 1e-9) / unit).ceil();
            let tick = k * unit;
            let at = if tick < b - 1e-9 { ((tick - a) / bps).max(0.0) as usize } else { n };
            for i in 0..n {
                if i == at {
                    self.click = (0.0, if (k as i64).rem_euclid(p.sig.0 as i64) == 0 { 1760.0 } else { 1175.0 });
                }
                let (t, hz) = &mut self.click;
                if *t < 0.06 {
                    let s = (*t * *hz * std::f32::consts::TAU).sin() * (-*t * 90.0).exp() * 0.4;
                    out_l[i] += s;
                    out_r[i] += s;
                    *t += 1.0 / sr;
                }
            }
        }
    }
}

fn inst_ctx<'a>(p: &'a Project, t: &Track, params: &'a [f32], sr: f32) -> InstCtx<'a> {
    let source = t.inst.source.and_then(|s| p.sources.get(&s)).map(|s| &*s.0);
    InstCtx { params, sr, source, program: (t.inst.bank, t.inst.preset) }
}

fn add(to: &mut [[f32; BLOCK]; 2], from: &[[f32; BLOCK]; 2], g: f32, n: usize) {
    for (to, from) in to.iter_mut().zip(from) {
        to[..n].iter_mut().zip(&from[..n]).for_each(|(a, b)| *a += b * g);
    }
}

/// Gather this block's note events, in order.
#[allow(clippy::too_many_arguments)]
fn collect(t: &Track, rt: &mut TrackRt, ev: &mut Vec<Event>, bpm: f64, (b0, b1): (f64, f64), bps: f64, n: usize, chase: bool) {
    const E: f64 = 1e-9;
    let at = |b: f64| (((b - b0) / bps).max(0.0) as usize).min(n - 1) as u16;
    ev.clear();
    let mut push = |e: Event| {
        if ev.len() < ev.capacity() {
            ev.push(e);
        }
    };
    let mut i = 0;
    while i < rt.n_held {
        let (pitch, end) = rt.held[i];
        if end < b1 - E {
            push(Event { at: at(end), on: false, pitch, vel: 0.0 });
            rt.n_held -= 1;
            rt.held[i] = rt.held[rt.n_held];
        } else {
            i += 1;
        }
    }
    let chase = chase && rt.voices.as_ref().is_some_and(Voices::chases);
    for c in t.clips.iter().filter(|c| !c.muted) {
        let len = c.len_beats(bpm);
        if c.start >= b1 || c.start + len <= b0 {
            continue;
        }
        let notes = c.notes();
        let from = if chase { 0 } else { notes.partition_point(|n| c.start + n.start < b0 - E) };
        let gain = db_to_gain(c.gain_db);
        for note in notes[from..].iter().take_while(|n| c.start + n.start < b1 - E) {
            let start = c.start + note.start;
            let end = c.start + (note.start + note.len).min(len);
            let late = start < b0 - E;
            if note.start < 0.0 || note.start >= len - E || (late && end < b0 + 0.05) {
                continue;
            }
            let a = at(start);
            // Restart a pitch that is still sounding.
            if let Some(h) = rt.held[..rt.n_held].iter().position(|h| h.0 == note.pitch) {
                push(Event { at: a, on: false, pitch: note.pitch, vel: 0.0 });
                rt.n_held -= 1;
                rt.held[h] = rt.held[rt.n_held];
            }
            if rt.n_held == MAX_HELD {
                continue;
            }
            push(Event { at: a, on: true, pitch: note.pitch, vel: (note.vel * gain).min(1.0) });
            if end < b1 - E {
                push(Event { at: at(end).max(a), on: false, pitch: note.pitch, vel: 0.0 });
            } else {
                rt.held[rt.n_held] = (note.pitch, end);
                rt.n_held += 1;
            }
        }
    }
    // Insertion sort: stable, in place, and these lists are tiny.
    for i in 1..ev.len() {
        let mut j = i;
        while j > 0 && ev[j - 1].at > ev[j].at {
            ev.swap(j - 1, j);
            j -= 1;
        }
    }
}

fn audio_clip(p: &Project, c: &Clip, pos: f64, bps: f64, sr: f32, n: usize, out: &mut [[f32; BLOCK]; 2]) {
    let ClipKind::Audio { source, offset, len, speed, fade_in, fade_out } = c.kind else { return };
    let start = c.start / bps;
    let len_s = len * sr as f64;
    if pos + n as f64 <= start || pos >= start + len_s {
        return;
    }
    let Some(src) = p.sources.get(&source) else { return };
    let (a, b) = (&src.0.ch[0], &src.0.ch[src.0.ch.len() - 1]);
    let g = db_to_gain(c.gain_db);
    let step = speed * src.0.sr as f64 / sr as f64;
    let first = offset * src.0.sr as f64;
    let (fi, fo) = (fade_in * sr as f64, fade_out * sr as f64);
    for i in 0..n {
        let t = pos + i as f64 - start;
        if t < 0.0 || t >= len_s {
            continue;
        }
        let mut g = g;
        if t < fi {
            g *= (t / fi) as f32;
        }
        if len_s - t < fo {
            g *= ((len_s - t) / fo) as f32;
        }
        let at = first + t * step;
        out[0][i] += read(a, at) * g;
        out[1][i] += read(b, at) * g;
    }
}

/// Effects, fader, pan and meter.
fn strip(t: &Track, rt: &mut TrackRt, bpm: f64, beat: f64, n: usize, on: bool) {
    let auto = |target| t.lane(target).and_then(|l| l.value(beat));
    let [l, r] = &mut rt.buf;
    let (l, r) = (&mut l[..n], &mut r[..n]);
    for (f, slot) in t.fx.iter().zip(&mut rt.fx) {
        let Some(fx) = slot.rt.as_mut().filter(|_| f.on) else { continue };
        let specs = f.kind.specs();
        let mut params = [0.0; MAX_PARAMS];
        let np = f.params.len().min(MAX_PARAMS);
        params[..np].copy_from_slice(&f.params[..np]);
        for lane in &t.auto {
            if let (AutoTarget::Fx(id, k), Some(v)) = (lane.target, lane.value(beat))
                && id == f.id
                && k < np
            {
                params[k] = specs[k].from_norm(v);
            }
        }
        fx.process(&params[..np], bpm as f32, l, r);
    }
    let vol = auto(AutoTarget::Volume).map_or(t.vol_db, |v| VOLUME.from_norm(v));
    let pan = auto(AutoTarget::Pan).map_or(t.pan, |v| PAN.from_norm(v));
    let g = if on { db_to_gain(vol) } else { 0.0 };
    // Constant power, unity in the centre.
    let a = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
    let to = [g * a.cos() * std::f32::consts::SQRT_2, g * a.sin() * std::f32::consts::SQRT_2];
    let from = rt.gain.replace(to).unwrap_or(to);
    for (ch, x) in [l, r].into_iter().enumerate() {
        let step = (to[ch] - from[ch]) / n as f32;
        let mut peak = 0.0f32;
        let mut g = from[ch];
        for s in x.iter_mut() {
            g += step;
            *s = if s.is_finite() { *s * g } else { 0.0 };
            peak = peak.max(s.abs());
        }
        rt.meter.add(ch, peak);
    }
}

/// Render a range of beats without real-time constraints. `progress` gets 0..1 and
/// returns false to cancel.
pub fn render_offline(p: &Project, fonts: &Fonts, sr: u32, range: (f64, f64), tail: f64, mut progress: impl FnMut(f32) -> bool) -> Option<[Vec<f32>; 2]> {
    let mut p = p.clone();
    p.loop_on = false;
    let first = Preparer::new(sr as f32).update(&p, fonts);
    let mut e = Engine::new(sr as f32, first, Arc::default());
    e.command(Cmd::Seek(range.0));
    e.command(Cmd::Play { count_in: 0.0 });
    e.starting = false;
    let body = ((range.1 - range.0) / e.bps()).round().max(0.0) as usize;
    let max = body + (tail * sr as f64) as usize;
    let mut out = [vec![0.0; max], vec![0.0; max]];
    let mut at = 0;
    let mut quiet = 0;
    while at < max {
        let step = if at < body { 4096.min(body - at) } else { 4096.min(max - at) };
        if at == body {
            e.halt();
        }
        let [l, r] = &mut out;
        let (l, r) = (&mut l[at..at + step], &mut r[at..at + step]);
        e.process(l, r);
        let loud = l.iter().chain(r.iter()).any(|s| s.abs() > 1e-4);
        at += step;
        // Stop early once the tail has died away.
        quiet = if loud { 0 } else { quiet + step };
        if at >= body && tail > 0.0 && quiet as f64 > 0.5 * sr as f64 {
            break;
        }
        if !progress(at as f32 / max as f32) {
            return None;
        }
    }
    let keep = at.saturating_sub(quiet).max(body);
    out.iter_mut().for_each(|c| c.truncate(keep));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::FxKind;

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }
    /// One track with a DC "recording": 1 s of 0.5 at beat 2 (120 bpm).
    fn dc() -> Project {
        let mut p = Project::new();
        p.master.fx.clear();
        let s = p.add_source(AudioData::new("dc", 48000, vec![vec![0.5; 48000]]));
        let i = p.add_track(TrackKind::Audio, "a");
        let c = p.audio_clip(s, 2.0);
        p.tracks[i].clips.push(c);
        p
    }
    fn render(p: &Project, beats: f64) -> [Vec<f32>; 2] {
        render_offline(p, &Fonts::new(), 48000, (0.0, beats), 0.0, |_| true).unwrap()
    }

    #[test]
    fn audio_is_sample_accurate() {
        let [l, r] = render(&dc(), 6.0);
        assert_eq!(l.len(), 144000);
        assert_eq!(l.iter().position(|x| *x != 0.0), Some(48000));
        assert!((l[60000] - 0.5).abs() < 1e-4 && (r[60000] - 0.5).abs() < 1e-4);
        assert!(l[96001..].iter().all(|x| *x == 0.0));
    }
    #[test]
    fn mixer_routing() {
        let mut p = dc();
        let b = p.add_track(TrackKind::Bus, "bus");
        let bus = p.tracks[b].id;
        p.tracks[b].vol_db = -20.0;
        p.tracks[0].sends.push((bus, 0.0));
        assert!((render(&p, 4.0)[0][60000] - 0.55).abs() < 1e-3);
        p.tracks[0].sends.clear();
        p.tracks[0].output = Some(bus);
        assert!((render(&p, 4.0)[0][60000] - 0.05).abs() < 1e-3);
        p.add_track(TrackKind::Audio, "other");
        p.tracks[2].solo = true;
        assert_eq!(render(&p, 4.0)[0][60000], 0.0);
        p.tracks[2].solo = false;
        p.tracks[0].mute = true;
        assert_eq!(render(&p, 4.0)[0][60000], 0.0);
    }
    #[test]
    fn volume_automation() {
        let mut p = dc();
        p.tracks[0].lane_mut(AutoTarget::Volume).points = vec![(0.0, VOLUME.to_norm(0.0)), (3.0, VOLUME.to_norm(0.0)), (3.01, 0.0)];
        let l = &render(&p, 4.0)[0];
        assert!((l[60000] - 0.5).abs() < 1e-3 && l[80000] == 0.0);
    }

    fn seq(kind: InstKind, notes: &[(u8, f64, f64)]) -> Project {
        let mut p = Project::new();
        let i = p.add_track(TrackKind::Instrument, "i");
        p.tracks[i].inst = Instrument::new(kind);
        let mut c = p.midi_clip("c", 1.0, 8.0);
        for &(pitch, start, len) in notes {
            let id = p.new_id();
            c.notes_mut().unwrap().push(Note { id, pitch, vel: 0.9, start, len });
        }
        p.tracks[i].clips.push(c);
        p
    }
    #[test]
    fn synth_notes_start_and_stop() {
        let [l, _] = render(&seq(InstKind::Synth, &[(69, 0.0, 1.0)]), 6.0);
        let on = l.iter().position(|x| x.abs() > 1e-4).unwrap();
        assert!((24000..24100).contains(&on), "{on}");
        assert!(rms(&l[30000..45000]) > 0.01);
        assert!(rms(&l[72000..]) < 1e-4, "note must end");
    }
    #[test]
    fn synth_plays_in_tune() {
        let mut p = seq(InstKind::Synth, &[(69, 0.0, 4.0)]);
        p.tracks[0].inst = Instrument::synth("Organ");
        p.tracks[0].inst.params[4] = 0.0;
        p.tracks[0].inst.params[22] = 0.0;
        let l = &render(&p, 4.0)[0][30000..78000];
        let ups = l.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((ups as i32 - 440).abs() <= 1, "{ups} Hz");
    }
    #[test]
    fn every_drum_sounds() {
        for pitch in 35..=59u8 {
            if crate::dsp::drum_for(pitch).is_none() {
                continue;
            }
            let [l, r] = render(&seq(InstKind::Drums, &[(pitch, 0.0, 0.25)]), 3.0);
            let peak = l.iter().chain(&r).fold(0.0f32, |a, x| a.max(x.abs()));
            assert!(peak > 0.05 && peak < 1.0, "drum {pitch}: {peak}");
            assert!(l.iter().position(|x| *x != 0.0).unwrap() >= 24000);
        }
    }
    #[test]
    fn all_presets_make_sound() {
        for pr in crate::params::SYNTH_PRESETS {
            let mut p = seq(InstKind::Synth, &[(48, 0.0, 2.0), (55, 0.0, 2.0), (60, 0.0, 2.0)]);
            p.tracks[0].inst = Instrument::synth(pr.name);
            let [l, _] = render(&p, 4.0);
            assert!(rms(&l[24000..]) > 0.005, "{} is silent", pr.name);
        }
    }
    #[test]
    fn sampler_repitches() {
        let mut p = seq(InstKind::Sampler, &[(72, 0.0, 4.0)]);
        let tone = (0..96000).map(|i| (i as f32 * 220.0 * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect();
        let s = p.add_source(AudioData::new("t", 48000, vec![tone]));
        p.tracks[0].inst.source = Some(s);
        let l = &render(&p, 4.0)[0][28800..52800];
        let ups = l.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((ups as i32 - 220).abs() <= 1, "{ups}"); // 440 Hz for half a second
    }

    /// Drives the engine as the audio callback does, with updates arriving mid-playback.
    #[test]
    fn live_loop_updates_and_stop() {
        let mut p = seq(InstKind::Synth, &[(60, 0.0, 0.5), (64, 1.0, 7.0)]);
        p.loop_on = true;
        p.loop_range = (1.0, 3.0);
        let mut prep = Preparer::new(48000.0);
        let mut e = Engine::new(48000.0, prep.update(&p, &Fonts::new()), Arc::default());
        e.command(Cmd::Play { count_in: 0.0 });
        let (mut l, mut r) = (vec![0.0; 480], vec![0.0; 480]);
        for i in 0..400 {
            if i % 7 == 0 {
                p.tracks[0].vol_db -= 0.01;
                if i == 70 {
                    p.add_fx(p.tracks[0].id, FxKind::Reverb);
                }
                assert!(e.command(Cmd::Update(prep.update(&p, &Fonts::new()))).is_some());
            }
            e.process(&mut l, &mut r);
            assert!(e.shared.beat() < 3.0 + 1e-6);
            assert!(l.iter().all(|x| x.is_finite()));
        }
        assert!(e.shared.beat() >= 1.0);
        e.command(Cmd::Stop);
        for _ in 0..1500 {
            e.process(&mut l, &mut r);
        }
        assert!(!e.shared.playing.load(Relaxed));
        assert!(rms(&l) < 1e-3, "stuck note: {}", rms(&l));
    }
    #[test]
    fn count_in_delays_the_transport() {
        let mut e = Engine::new(48000.0, Preparer::new(48000.0).update(&dc(), &Fonts::new()), Arc::default());
        e.command(Cmd::Play { count_in: 4.0 });
        let (mut l, mut r) = (vec![0.0; 95000], vec![0.0; 95000]);
        e.process(&mut l, &mut r);
        assert!(rms(&l) > 0.001 && e.shared.beat() == 0.0 && !e.shared.rolling.load(Relaxed));
        e.process(&mut l, &mut r);
        assert!((e.shared.beat() - (190000.0 - 96000.0) / 24000.0).abs() < 1e-6);
    }
}
