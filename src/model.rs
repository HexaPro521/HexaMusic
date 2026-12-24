//! The document: everything that is saved, undone and played.

use crate::params::{self, FxKind, InstKind, Param};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub type Id = u64;
/// The master channel is addressed like a track with this id.
pub const MASTER: Id = 0;

/// Decoded audio, one or two channels. Immutable once created; edits make a new one.
pub struct AudioData {
    pub name: String,
    pub sr: u32,
    pub ch: Vec<Vec<f32>>,
    /// (min, max) of the mono mix per block, at two zoom levels.
    peaks: [Vec<(f32, f32)>; 2],
}

const PEAK_BLOCKS: [usize; 2] = [64, 2048];

impl AudioData {
    pub fn new(name: impl Into<String>, sr: u32, mut ch: Vec<Vec<f32>>) -> Self {
        ch.truncate(2);
        if ch.is_empty() {
            ch.push(vec![]);
        }
        let n = ch.iter().map(Vec::len).min().unwrap_or(0);
        for c in &mut ch {
            c.truncate(n);
            for s in c.iter_mut() {
                if !s.is_finite() {
                    *s = 0.0;
                }
            }
        }
        let k = 1.0 / ch.len() as f32;
        let mix = |i: usize| ch.iter().map(|c| c[i]).sum::<f32>() * k;
        let fine: Vec<(f32, f32)> = (0..n.div_ceil(PEAK_BLOCKS[0]))
            .map(|b| {
                let r = b * PEAK_BLOCKS[0]..((b + 1) * PEAK_BLOCKS[0]).min(n);
                r.map(mix).fold((f32::MAX, f32::MIN), |a, s| (a.0.min(s), a.1.max(s)))
            })
            .collect();
        let coarse = fine
            .chunks(PEAK_BLOCKS[1] / PEAK_BLOCKS[0])
            .map(|c| c.iter().fold((f32::MAX, f32::MIN), |a, s| (a.0.min(s.0), a.1.max(s.1))))
            .collect();
        Self { name: name.into(), sr: sr.max(1), ch, peaks: [fine, coarse] }
    }
    pub fn frames(&self) -> usize {
        self.ch[0].len()
    }
    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / self.sr as f64
    }
    /// Min and max of the mono mix over a range of seconds, for drawing.
    pub fn peak(&self, from: f64, to: f64) -> (f32, f32) {
        let n = self.frames();
        let a = ((from * self.sr as f64).max(0.0) as usize).min(n);
        let b = ((to * self.sr as f64).max(0.0).ceil() as usize).clamp(a, n);
        if a >= n {
            return (0.0, 0.0);
        }
        let len = (b - a).max(1);
        let level = PEAK_BLOCKS.iter().rposition(|&p| len >= p * 2);
        let fold = |a: (f32, f32), s: (f32, f32)| (a.0.min(s.0), a.1.max(s.1));
        match level {
            Some(l) => {
                let p = &self.peaks[l];
                let r = a / PEAK_BLOCKS[l]..b.div_ceil(PEAK_BLOCKS[l]).min(p.len());
                p[r].iter().copied().fold((f32::MAX, f32::MIN), fold)
            }
            None => {
                let k = 1.0 / self.ch.len() as f32;
                (a..(a + len).min(n))
                    .map(|i| self.ch.iter().map(|c| c[i]).sum::<f32>() * k)
                    .fold((f32::MAX, f32::MIN), |a, s| (a.0.min(s), a.1.max(s)))
            }
        }
    }
}

/// Shared audio, compared by identity so that comparing projects stays cheap.
#[derive(Clone)]
pub struct Source(pub Arc<AudioData>);
impl PartialEq for Source {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Note {
    pub id: Id,
    pub pitch: u8,
    /// 0..1
    pub vel: f32,
    /// Beats from the start of the clip. Negative after trimming the clip's left edge.
    pub start: f64,
    pub len: f64,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum ClipKind {
    Midi {
        len: f64,
        notes: Vec<Note>,
    },
    Audio {
        source: Id,
        /// Seconds into the source where the clip begins.
        offset: f64,
        /// Seconds on the timeline.
        len: f64,
        /// Playback rate; changes pitch like tape.
        speed: f64,
        fade_in: f64,
        fade_out: f64,
    },
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub id: Id,
    pub name: String,
    /// Beats.
    pub start: f64,
    pub gain_db: f32,
    pub muted: bool,
    pub kind: ClipKind,
}

impl Clip {
    pub fn len_beats(&self, bpm: f64) -> f64 {
        match &self.kind {
            ClipKind::Midi { len, .. } => *len,
            ClipKind::Audio { len, .. } => len * bpm / 60.0,
        }
    }
    pub fn end(&self, bpm: f64) -> f64 {
        self.start + self.len_beats(bpm)
    }
    pub fn is_midi(&self) -> bool {
        matches!(self.kind, ClipKind::Midi { .. })
    }
    pub fn notes(&self) -> &[Note] {
        match &self.kind {
            ClipKind::Midi { notes, .. } => notes,
            _ => &[],
        }
    }
    pub fn notes_mut(&mut self) -> Option<&mut Vec<Note>> {
        match &mut self.kind {
            ClipKind::Midi { notes, .. } => Some(notes),
            _ => None,
        }
    }
    /// Move the left edge to `beat`, keeping the content where it is on the timeline.
    pub fn trim_left(&mut self, beat: f64, bpm: f64) {
        let end = self.end(bpm);
        let mut d = beat.max(0.0).min(end - 0.03) - self.start;
        match &mut self.kind {
            ClipKind::Midi { len, notes } => {
                *len -= d;
                notes.iter_mut().for_each(|n| n.start -= d);
            }
            ClipKind::Audio { offset, len, speed, .. } => {
                d = d.max(-*offset / *speed * bpm / 60.0);
                let s = d * 60.0 / bpm;
                *offset = (*offset + s * *speed).max(0.0);
                *len -= s;
            }
        }
        self.start += d;
        self.fix_fades();
    }
    pub fn trim_right(&mut self, beat: f64, bpm: f64, source_secs: f64) {
        let want = (beat - self.start).max(0.03);
        match &mut self.kind {
            ClipKind::Midi { len, .. } => *len = want,
            ClipKind::Audio { offset, len, speed, .. } => {
                *len = (want * 60.0 / bpm).min(((source_secs - *offset) / *speed).max(0.01));
            }
        }
        self.fix_fades();
    }
    pub fn fix_fades(&mut self) {
        if let ClipKind::Audio { len, fade_in, fade_out, .. } = &mut self.kind {
            *fade_in = fade_in.clamp(0.0, *len);
            *fade_out = fade_out.clamp(0.0, *len - *fade_in);
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Fx {
    pub id: Id,
    pub kind: FxKind,
    pub on: bool,
    pub params: Vec<f32>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Instrument {
    pub kind: InstKind,
    pub params: Vec<f32>,
    /// Sampler sound.
    pub source: Option<Id>,
    /// SoundFont file on disk (referenced, not embedded).
    pub sf2: Option<String>,
    pub bank: i32,
    pub preset: i32,
}

impl Instrument {
    pub fn new(kind: InstKind) -> Self {
        Self { kind, params: params::defaults(kind.specs()), source: None, sf2: None, bank: 0, preset: 0 }
    }
    pub fn synth(preset: &str) -> Self {
        let mut s = Self::new(InstKind::Synth);
        if let Some(p) = params::SYNTH_PRESETS.iter().find(|p| p.name == preset) {
            p.set.iter().for_each(|&(i, v)| s.params[i] = v);
        }
        s
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum TrackKind {
    Audio,
    Instrument,
    Bus,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum AutoTarget {
    Volume,
    Pan,
    Inst(usize),
    Fx(Id, usize),
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct AutoLane {
    pub target: AutoTarget,
    /// (beat, value 0..1), sorted by beat.
    pub points: Vec<(f64, f32)>,
}

impl AutoLane {
    pub fn value(&self, beat: f64) -> Option<f32> {
        let p = &self.points;
        let i = p.partition_point(|p| p.0 <= beat);
        match (i.checked_sub(1).map(|i| p[i]), p.get(i)) {
            (Some(a), Some(b)) => {
                let t = ((beat - a.0) / (b.0 - a.0).max(1e-9)) as f32;
                Some(a.1 + (b.1 - a.1) * t)
            }
            (Some(a), None) => Some(a.1),
            (None, Some(b)) => Some(b.1),
            (None, None) => None,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub name: String,
    pub color: [u8; 3],
    pub kind: TrackKind,
    pub inst: Instrument,
    pub vol_db: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub armed: bool,
    /// Destination bus, or the master when `None`.
    pub output: Option<Id>,
    /// (bus, level in dB)
    pub sends: Vec<(Id, f32)>,
    pub fx: Vec<Fx>,
    pub clips: Vec<Clip>,
    pub auto: Vec<AutoLane>,
    /// The automation lane shown under the track.
    pub auto_view: Option<AutoTarget>,
}

pub static VOLUME: Param = Param { name: "Volume", min: -60.0, max: 6.0, def: 0.0, unit: params::Unit::Db, log: false, choices: &[] };
pub static PAN: Param = Param { name: "Pan", min: -1.0, max: 1.0, def: 0.0, unit: params::Unit::None, log: false, choices: &[] };

impl Track {
    pub fn param(&self, t: AutoTarget) -> Option<(&'static Param, f32)> {
        match t {
            AutoTarget::Volume => Some((&VOLUME, self.vol_db)),
            AutoTarget::Pan => Some((&PAN, self.pan)),
            AutoTarget::Inst(i) if self.kind == TrackKind::Instrument => Some((self.inst.kind.specs().get(i)?, *self.inst.params.get(i)?)),
            AutoTarget::Inst(_) => None,
            AutoTarget::Fx(id, i) => {
                let f = self.fx.iter().find(|f| f.id == id)?;
                Some((f.kind.specs().get(i)?, *f.params.get(i)?))
            }
        }
    }
    pub fn param_label(&self, t: AutoTarget) -> String {
        let name = self.param(t).map_or("?", |p| p.0.name);
        match t {
            AutoTarget::Fx(id, _) => {
                let fx = self.fx.iter().find(|f| f.id == id).map_or("?", |f| f.kind.name());
                format!("{fx}: {name}")
            }
            _ => name.to_string(),
        }
    }
    pub fn lane(&self, t: AutoTarget) -> Option<&AutoLane> {
        self.auto.iter().find(|l| l.target == t)
    }
    pub fn lane_mut(&mut self, t: AutoTarget) -> &mut AutoLane {
        let i = self.auto.iter().position(|l| l.target == t).unwrap_or_else(|| {
            self.auto.push(AutoLane { target: t, points: vec![] });
            self.auto.len() - 1
        });
        &mut self.auto[i]
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub next_id: Id,
    pub bpm: f64,
    /// Beats per bar and beat unit.
    pub sig: (u32, u32),
    pub loop_on: bool,
    pub loop_range: (f64, f64),
    pub tracks: Vec<Track>,
    pub master: Track,
    #[serde(skip)]
    pub sources: BTreeMap<Id, Source>,
}

pub const COLORS: [[u8; 3]; 10] = [
    [94, 182, 255], [255, 138, 101], [129, 212, 130], [206, 147, 246], [255, 202, 87],
    [77, 208, 200], [244, 122, 158], [160, 176, 255], [190, 214, 90], [230, 160, 110],
];

impl Default for Project {
    fn default() -> Self {
        Self::new()
    }
}

impl Project {
    pub fn new() -> Self {
        let mut master = blank_track(MASTER, "Master", TrackKind::Bus, [200, 200, 210]);
        master.fx.push(Fx { id: 1, kind: FxKind::Limiter, on: true, params: params::defaults(FxKind::Limiter.specs()) });
        Self {
            next_id: 2,
            bpm: 120.0,
            sig: (4, 4),
            loop_on: false,
            loop_range: (0.0, 16.0),
            tracks: vec![],
            master,
            sources: BTreeMap::new(),
        }
    }
    /// What File > New gives you.
    pub fn template() -> Self {
        let mut p = Self::new();
        let i = p.add_track(TrackKind::Instrument, "Drums");
        p.tracks[i].inst = Instrument::new(InstKind::Drums);
        p.add_track(TrackKind::Instrument, "Synth");
        p.add_track(TrackKind::Audio, "Audio");
        p
    }
    pub fn new_id(&mut self) -> Id {
        self.next_id += 1;
        self.next_id - 1
    }
    pub fn add_track(&mut self, kind: TrackKind, name: &str) -> usize {
        let id = self.new_id();
        let color = COLORS[self.tracks.len() % COLORS.len()];
        self.tracks.push(blank_track(id, name, kind, color));
        self.tracks.len() - 1
    }
    pub fn add_fx(&mut self, track: Id, kind: FxKind) {
        let id = self.new_id();
        if let Some(t) = self.track_mut(track) {
            t.fx.push(Fx { id, kind, on: true, params: params::defaults(kind.specs()) });
        }
    }
    pub fn remove_track(&mut self, id: Id) {
        self.tracks.retain(|t| t.id != id);
        for t in &mut self.tracks {
            t.sends.retain(|s| s.0 != id);
            if t.output == Some(id) {
                t.output = None;
            }
        }
    }
    pub fn duplicate_track(&mut self, id: Id) -> Option<Id> {
        let i = self.tracks.iter().position(|t| t.id == id)?;
        let mut t = self.tracks[i].clone();
        t.id = self.new_id();
        t.name += " copy";
        t.armed = false;
        for f in &mut t.fx {
            let new = self.new_id();
            let fix = |a: &mut AutoTarget| {
                if let AutoTarget::Fx(id, _) = a
                    && *id == f.id
                {
                    *id = new;
                }
            };
            t.auto.iter_mut().for_each(|l| fix(&mut l.target));
            t.auto_view.iter_mut().for_each(fix);
            f.id = new;
        }
        for c in &mut t.clips {
            self.renew_clip(c);
        }
        let new = t.id;
        self.tracks.insert(i + 1, t);
        Some(new)
    }
    /// Give a copied clip and its notes fresh ids.
    pub fn renew_clip(&mut self, c: &mut Clip) {
        c.id = self.new_id();
        for n in c.notes_mut().into_iter().flatten() {
            n.id = self.new_id();
        }
    }
    pub fn track(&self, id: Id) -> Option<&Track> {
        if id == MASTER { Some(&self.master) } else { self.tracks.iter().find(|t| t.id == id) }
    }
    pub fn track_mut(&mut self, id: Id) -> Option<&mut Track> {
        if id == MASTER { Some(&mut self.master) } else { self.tracks.iter_mut().find(|t| t.id == id) }
    }
    pub fn clip(&self, id: Id) -> Option<(usize, &Clip)> {
        self.tracks.iter().enumerate().find_map(|(i, t)| t.clips.iter().find(|c| c.id == id).map(|c| (i, c)))
    }
    pub fn clip_mut(&mut self, id: Id) -> Option<&mut Clip> {
        self.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id)
    }
    pub fn add_source(&mut self, a: AudioData) -> Id {
        let id = self.new_id();
        self.sources.insert(id, Source(Arc::new(a)));
        id
    }
    pub fn source_secs(&self, id: Id) -> f64 {
        self.sources.get(&id).map_or(0.0, |s| s.0.seconds())
    }
    pub fn midi_clip(&mut self, name: &str, start: f64, len: f64) -> Clip {
        Clip { id: self.new_id(), name: name.into(), start, gain_db: 0.0, muted: false, kind: ClipKind::Midi { len, notes: vec![] } }
    }
    pub fn audio_clip(&mut self, source: Id, start: f64) -> Clip {
        let (name, len) = self.sources.get(&source).map_or((String::new(), 0.0), |s| (s.0.name.clone(), s.0.seconds()));
        Clip {
            id: self.new_id(),
            name,
            start,
            gain_db: 0.0,
            muted: false,
            kind: ClipKind::Audio { source, offset: 0.0, len, speed: 1.0, fade_in: 0.0, fade_out: 0.0 },
        }
    }
    /// Beats in one bar, in quarter notes.
    pub fn bar(&self) -> f64 {
        self.sig.0 as f64 * 4.0 / self.sig.1 as f64
    }
    pub fn beat_len(&self) -> f64 {
        4.0 / self.sig.1 as f64
    }
    pub fn end(&self) -> f64 {
        self.tracks.iter().flat_map(|t| &t.clips).map(|c| c.end(self.bpm)).fold(0.0, f64::max)
    }
    /// Split a clip at an absolute beat. Returns the id of the right half.
    pub fn split_clip(&mut self, id: Id, beat: f64) -> Option<Id> {
        let bpm = self.bpm;
        let (ti, c) = self.clip(id)?;
        if beat <= c.start + 0.02 || beat >= c.end(bpm) - 0.02 {
            return None;
        }
        let mut right = c.clone();
        self.renew_clip(&mut right);
        let new = right.id;
        // Each half keeps only the fade at its own outer edge.
        if let ClipKind::Audio { fade_in, .. } = &mut right.kind {
            *fade_in = 0.0;
        }
        right.trim_left(beat, bpm);
        if let Some(n) = right.notes_mut() {
            n.retain(|n| n.start >= -1e-9);
        }
        let left = self.clip_mut(id)?;
        let at = beat - left.start;
        if let ClipKind::Audio { fade_out, .. } = &mut left.kind {
            *fade_out = 0.0;
        }
        left.trim_right(beat, bpm, f64::MAX);
        if let Some(notes) = left.notes_mut() {
            notes.retain(|n| n.start < at - 1e-9);
            notes.iter_mut().for_each(|n| n.len = n.len.min(at - n.start));
        }
        self.tracks[ti].clips.push(right);
        Some(new)
    }
    /// Join MIDI clips that share a track into one.
    pub fn merge_midi(&mut self, ids: &BTreeSet<Id>) -> Option<Id> {
        let bpm = self.bpm;
        let t = self.tracks.iter_mut().find(|t| t.clips.iter().filter(|c| ids.contains(&c.id) && c.is_midi()).count() > 1)?;
        let (join, keep): (Vec<_>, Vec<_>) = t.clips.drain(..).partition(|c| ids.contains(&c.id) && c.is_midi());
        t.clips = keep;
        let start = join.iter().map(|c| c.start).fold(f64::MAX, f64::min);
        let end = join.iter().map(|c| c.end(bpm)).fold(0.0, f64::max);
        let mut notes = vec![];
        for c in &join {
            let len = c.len_beats(bpm);
            let audible = c.notes().iter().filter(|n| n.start >= 0.0 && n.start < len);
            notes.extend(audible.map(|n| Note { start: n.start + c.start - start, len: n.len.min(len - n.start), ..*n }));
        }
        let first = join.into_iter().min_by(|a, b| a.start.total_cmp(&b.start))?;
        let id = first.id;
        t.clips.push(Clip { start, kind: ClipKind::Midi { len: end - start, notes }, ..first });
        Some(id)
    }
    pub fn used_sources(&self) -> BTreeSet<Id> {
        let clips = self.tracks.iter().flat_map(|t| &t.clips).filter_map(|c| match c.kind {
            ClipKind::Audio { source, .. } => Some(source),
            _ => None,
        });
        clips.chain(self.tracks.iter().filter_map(|t| t.inst.source)).collect()
    }
    /// Bring a project loaded from disk into a state the engine and UI can rely on.
    pub fn sanitize(&mut self) {
        let fin = |v: f64, d: f64| if v.is_finite() { v } else { d };
        self.bpm = fin(self.bpm, 120.0).clamp(20.0, 400.0);
        self.sig.0 = self.sig.0.clamp(1, 32);
        if ![1, 2, 4, 8, 16].contains(&self.sig.1) {
            self.sig.1 = 4;
        }
        let (a, b) = self.loop_range;
        self.loop_range = if a >= 0.0 && b > a + 0.01 && b.is_finite() { (a, b) } else { (0.0, 16.0) };
        self.master.id = MASTER;
        self.master.kind = TrackKind::Bus;
        self.master.clips.clear();
        let buses: Vec<Id> = self.tracks.iter().filter(|t| t.kind == TrackKind::Bus).map(|t| t.id).collect();
        let sources = &self.sources;
        let mut max_id = self.sources.keys().copied().max().unwrap_or(0);
        for t in self.tracks.iter_mut().chain([&mut self.master]) {
            max_id = max_id.max(t.id);
            t.vol_db = VOLUME.clamp(t.vol_db);
            t.pan = PAN.clamp(t.pan);
            params::repair(&mut t.inst.params, t.inst.kind.specs());
            t.inst.source = t.inst.source.filter(|s| sources.contains_key(s));
            for f in &mut t.fx {
                max_id = max_id.max(f.id);
                params::repair(&mut f.params, f.kind.specs());
            }
            if t.kind == TrackKind::Bus {
                t.output = None;
                t.sends.clear();
                t.clips.clear();
            }
            t.output = t.output.filter(|o| buses.contains(o));
            t.sends.retain(|s| buses.contains(&s.0));
            for l in &mut t.auto {
                l.points.retain(|p| p.0.is_finite() && p.1.is_finite());
                l.points.iter_mut().for_each(|p| p.1 = p.1.clamp(0.0, 1.0));
                l.points.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            t.clips.retain_mut(|c| {
                max_id = max_id.max(c.id);
                c.start = fin(c.start, 0.0).max(0.0);
                c.gain_db = if c.gain_db.is_finite() { c.gain_db.clamp(-60.0, 24.0) } else { 0.0 };
                let ok = match &mut c.kind {
                    ClipKind::Midi { len, notes } => {
                        notes.retain(|n| n.start.is_finite() && n.len.is_finite() && n.vel.is_finite() && n.pitch < 128);
                        for n in notes.iter_mut() {
                            max_id = max_id.max(n.id);
                            n.vel = n.vel.clamp(0.0, 1.0);
                            n.len = n.len.max(0.01);
                        }
                        len.is_finite() && *len > 0.0
                    }
                    ClipKind::Audio { source, offset, len, speed, fade_in, fade_out } => {
                        *fade_in = fin(*fade_in, 0.0);
                        *fade_out = fin(*fade_out, 0.0);
                        sources.contains_key(source) && offset.is_finite() && *offset >= 0.0 && len.is_finite() && *len > 0.0 && *speed > 0.01 && *speed < 100.0
                    }
                };
                c.fix_fades();
                ok
            });
        }
        self.next_id = self.next_id.max(max_id + 1);
    }
}

fn blank_track(id: Id, name: &str, kind: TrackKind, color: [u8; 3]) -> Track {
    Track {
        id,
        name: name.into(),
        color,
        kind,
        inst: Instrument::new(InstKind::Synth),
        vol_db: 0.0,
        pan: 0.0,
        mute: false,
        solo: false,
        armed: false,
        output: None,
        sends: vec![],
        fx: vec![],
        clips: vec![],
        auto: vec![],
        auto_view: None,
    }
}

pub fn db_to_gain(db: f32) -> f32 {
    if db <= VOLUME.min { 0.0 } else { 10f32.powf(db / 20.0) }
}
pub fn gain_to_db(g: f32) -> f32 {
    20.0 * g.max(1e-6).log10()
}

pub fn pitch_name(p: u8) -> String {
    const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", N[p as usize % 12], p as i32 / 12 - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: Id, start: f64, len: f64) -> Note {
        Note { id, pitch: 60, vel: 0.8, start, len }
    }

    #[test]
    fn split_midi() {
        let mut p = Project::template();
        let mut c = p.midi_clip("c", 4.0, 8.0);
        c.notes_mut().unwrap().extend([note(100, 0.0, 6.0), note(101, 4.0, 1.0)]);
        let id = c.id;
        p.tracks[0].clips.push(c);
        let r = p.split_clip(id, 8.0).unwrap();
        let (l, r) = (p.clip(id).unwrap().1, p.clip(r).unwrap().1);
        assert_eq!((l.start, l.end(120.0), r.start, r.end(120.0)), (4.0, 8.0, 8.0, 12.0));
        assert_eq!((l.notes().len(), l.notes()[0].len), (1, 4.0));
        assert_eq!((r.notes().len(), r.notes()[0].start), (1, 0.0));
        assert!(p.split_clip(id, 4.0).is_none());
    }

    #[test]
    fn split_and_trim_audio() {
        let mut p = Project::template();
        let s = p.add_source(AudioData::new("a", 1000, vec![vec![0.5; 4000]]));
        let c = p.audio_clip(s, 0.0);
        let id = c.id;
        p.tracks[2].clips.push(c);
        let r = p.split_clip(id, 2.0).unwrap(); // 120 bpm: 1 s
        let ClipKind::Audio { offset, len, .. } = p.clip(r).unwrap().1.kind else { panic!() };
        assert!((offset - 1.0).abs() < 1e-9 && (len - 3.0).abs() < 1e-9);
        // Cannot be pulled out past either end of the recording.
        let c = p.clip_mut(r).unwrap();
        c.trim_left(0.0, 120.0);
        c.trim_right(100.0, 120.0, 4.0);
        assert!(c.start.abs() < 1e-9 && (c.end(120.0) - 8.0).abs() < 1e-9);
    }

    #[test]
    fn automation_interpolates() {
        let l = AutoLane { target: AutoTarget::Volume, points: vec![(1.0, 0.0), (3.0, 1.0)] };
        assert_eq!((l.value(0.0), l.value(2.0), l.value(9.0)), (Some(0.0), Some(0.5), Some(1.0)));
    }

    #[test]
    fn duplicated_track_shares_no_ids() {
        let mut p = Project::template();
        let t = p.tracks[1].id;
        p.add_fx(t, FxKind::Delay);
        let fx = p.tracks[1].fx[0].id;
        p.tracks[1].lane_mut(AutoTarget::Fx(fx, 2)).points.push((0.0, 0.5));
        let n = p.duplicate_track(t).unwrap();
        let d = p.track(n).unwrap();
        assert_ne!(d.fx[0].id, fx);
        assert_eq!(d.auto[0].target, AutoTarget::Fx(d.fx[0].id, 2));
    }
}
