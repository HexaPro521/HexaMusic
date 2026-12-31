//! Application state and everything that is not drawing.

use crate::audio::{Audio, LiveNote, MidiIn};
use crate::edit::AudioOp;
use crate::engine::{Cmd, Fonts, Shared};
use crate::io::{self, FileIn, Settings};
pub use crate::job::ExportOpts;
use crate::job::{Out, Task};
use crate::model::*;
use crate::params::InstKind;
use crate::platform::{self, Event, Want};
use crate::ui::widgets::theme;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use web_time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Clip,
    Devices,
    Mixer,
}
/// Which area editing keys such as Delete apply to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Focus {
    Arrange,
    Notes,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    New,
    Demo,
    /// `None` asks which one.
    Open(Option<FileIn>),
    Quit,
}
pub enum Clipboard {
    Empty,
    /// Track index and clip, plus where the copied range ends.
    Clips(Vec<(usize, Clip)>, f64),
    Notes(Vec<Note>, f64),
}

/// What to do with the result of a job.
enum Then {
    /// A new clip at this beat, on this track if it still fits.
    Import(f64, Option<Id>),
    Sample(Id),
    /// An audio edit on a clip, with the clip as it was.
    Edited(Clip, AudioOp, (f64, f64)),
    Export,
}
pub struct Job {
    pub name: String,
    pub progress: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
    then: Then,
    rx: mpsc::Receiver<Result<Out, String>>,
}
pub struct Toast {
    pub text: String,
    pub error: bool,
    pub until: Instant,
    pub born: Instant,
    pub id: u64,
}

pub struct Record {
    /// Pitch, velocity, start, end.
    pub notes: Vec<(u8, f32, f64, Option<f64>)>,
    pub from: f64,
    audio: bool,
}

/// Recording has to wait for the user to allow it.
#[derive(Clone, Copy, PartialEq)]
enum Wait {
    No,
    Permission,
    Input,
}

/// A drag works on the project as it was when the drag began, so nothing accumulates.
pub struct Drag<K> {
    pub kind: K,
    pub base: Box<Project>,
    pub from: egui::Pos2,
}

pub struct App {
    pub p: Project,
    history: Vec<(u64, Project)>,
    at: usize,
    rev: u64,
    saved_rev: u64,
    pub path: Option<PathBuf>,
    pub set: Settings,
    pub audio: Option<Audio>,
    pub audio_error: Option<String>,
    /// The graphics system in use.
    pub gpu: String,
    midi: Option<MidiIn>,
    sent: Project,
    pub shared: Arc<Shared>,
    pub fonts: Fonts,
    bad_fonts: BTreeSet<String>,
    pub levels: HashMap<Id, [f32; 2]>,
    /// Highest recent level of each meter and its age in seconds.
    pub holds: HashMap<Id, [(f32, f32); 2]>,
    pub(crate) motion: crate::ui::anim::Motion,
    pub peak: f32,
    pub jobs: Vec<Job>,
    pub toasts: Vec<Toast>,
    /// False in tests: no devices, settings files or autosave.
    real: bool,
    /// Projects are kept in the program's own list instead of files the user places.
    pub library: bool,
    pub show_library: bool,
    /// Project waiting for its delete to be confirmed.
    pub deleting: Option<String>,
    /// Name being typed for a project that is about to be saved.
    pub naming: Option<String>,
    /// To do once that save is done.
    then: Option<Action>,
    frames: u32,
    /// The previous session has been asked for but is not here yet.
    restoring: bool,

    /// Narrow or low window: one panel at a time.
    pub compact: bool,
    /// Fingers rather than a mouse.
    pub touch: bool,
    /// In compact view, whether the editor is showing instead of the song.
    pub show_editor: bool,
    /// Dragging over empty space selects, also with fingers.
    pub boxing: bool,
    pub show_keys: bool,
    pub(crate) fingers: BTreeMap<u64, u8>,

    pub tab: Tab,
    pub focus: Focus,
    pub track: Option<Id>,
    pub clips: BTreeSet<Id>,
    pub open_clip: Option<Id>,
    pub notes: BTreeSet<Id>,
    pub clipboard: Clipboard,
    pub grid: f64,
    pub renaming: Option<Id>,
    pub arr: crate::ui::arrange::View,
    pub piano: crate::ui::piano::View,
    pub wave: crate::ui::wave::View,
    pub follow: bool,

    pub rec: Option<Record>,
    wait: Wait,
    awake: bool,
    play_from: f64,
    pub typing: bool,
    pub octave: i32,
    pub(crate) held: BTreeMap<u8, Vec<Id>>,
    key_notes: HashMap<egui::Key, u8>,
    audition: Option<(Id, u8, Instant)>,
    taps: Vec<Instant>,

    pub confirm: Option<Action>,
    pub recover: Option<PathBuf>,
    pub show_settings: bool,
    pub show_export: bool,
    pub show_help: bool,
    pub export: ExportOpts,
    pub devices: Option<(Vec<String>, Vec<String>)>,
    auto_at: Instant,
    auto_rev: u64,
    lock: Option<std::fs::File>,
    quitting: bool,
}

pub const GRIDS: [(&str, f64); 10] = [
    ("Bar", -1.0), ("1/2", 2.0), ("1/4", 1.0), ("1/8", 0.5), ("1/8 T", 1.0 / 3.0),
    ("1/16", 0.25), ("1/16 T", 1.0 / 6.0), ("1/32", 0.125), ("1/64", 0.0625), ("Off", 0.0),
];

impl App {
    /// The program as the user runs it.
    pub fn start(cc: &eframe::CreationContext) -> Self {
        let ctx = &cc.egui_ctx;
        let _ = platform::CTX.set(ctx.clone());
        let mut a = Self::bare(ctx);
        a.real = true;
        a.gpu = crate::gpu::describe(cc);
        eprintln!("Graphics: {}", a.gpu);
        a.library = platform::LIBRARY;
        a.touch = platform::TOUCH;
        a.set = platform::load_settings();
        if a.library {
            a.reopen();
        } else {
            a.find_autosave();
        }
        a.open_audio(ctx);
        if let Some(f) = std::env::args_os().nth(1).map(PathBuf::from) {
            a.open_file(f.as_path().into());
        }
        a
    }
    /// No devices and nothing touched on disk.
    pub fn bare(ctx: &egui::Context) -> Self {
        theme(ctx);
        let p = Project::template();
        let track = p.tracks.get(1).map(|t| t.id);
        Self {
            history: vec![(1, p.clone())],
            sent: p.clone(),
            p,
            at: 0,
            rev: 1,
            saved_rev: 1,
            path: None,
            set: Settings::default(),
            audio: None,
            audio_error: None,
            midi: None,
            shared: Arc::default(),
            fonts: Fonts::new(),
            bad_fonts: BTreeSet::new(),
            levels: HashMap::new(),
            holds: HashMap::new(),
            motion: Default::default(),
            peak: 0.0,
            jobs: vec![],
            toasts: vec![],
            real: false,
            gpu: String::new(),
            library: false,
            show_library: false,
            deleting: None,
            naming: None,
            then: None,
            frames: 0,
            restoring: false,
            compact: false,
            touch: false,
            show_editor: false,
            boxing: false,
            show_keys: false,
            fingers: BTreeMap::new(),
            tab: Tab::Devices,
            focus: Focus::Arrange,
            track,
            clips: BTreeSet::new(),
            open_clip: None,
            notes: BTreeSet::new(),
            clipboard: Clipboard::Empty,
            grid: 0.25,
            renaming: None,
            arr: Default::default(),
            piano: Default::default(),
            wave: Default::default(),
            follow: true,
            rec: None,
            wait: Wait::No,
            awake: false,
            play_from: 0.0,
            typing: false,
            octave: 4,
            held: BTreeMap::new(),
            key_notes: HashMap::new(),
            audition: None,
            taps: vec![],
            confirm: None,
            recover: None,
            show_settings: false,
            show_export: false,
            show_help: false,
            export: ExportOpts { format: io::Format::Wav24, rate: 48000, loop_only: false, normalize: false, stems: false },
            devices: None,
            auto_at: Instant::now(),
            auto_rev: 1,
            lock: None,
            quitting: false,
        }
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.say(text.into(), false, 4);
    }
    pub fn error(&mut self, text: impl Into<String>) {
        self.say(text.into(), true, 9);
    }
    fn say(&mut self, text: String, error: bool, secs: u64) {
        let (born, id) = (Instant::now(), self.toasts.last().map_or(0, |t| t.id + 1));
        self.toasts.push(Toast { text, error, until: born + Duration::from_secs(secs), born, id });
    }

    // -------------------------------------------------------------- devices

    pub fn open_audio(&mut self, ctx: &egui::Context) {
        if self.playing() {
            self.stop();
        }
        let beat = self.beat();
        self.audio = None; // release the device before reopening it
        self.midi = None;
        match Audio::open(&self.set, &self.p, &self.fonts) {
            Ok(mut a) => {
                self.sent = self.p.clone();
                a.shared.metronome.store(self.shared.metronome.load(Relaxed), Relaxed);
                self.shared = a.shared.clone();
                a.send(Cmd::Seek(beat));
                self.audio = Some(a);
                self.audio_error = None;
            }
            Err(e) => {
                self.shared = Arc::default();
                self.shared.set_beat(beat);
                self.error(e.clone());
                self.audio_error = Some(e);
            }
        }
        let ctx = ctx.clone();
        self.midi = Some(MidiIn::open(&self.set, Some(self.shared.clone()), move || ctx.request_repaint()));
    }
    pub fn midi_names(&self) -> Vec<String> {
        self.midi.as_ref().map_or(vec![], |m| m.names.clone())
    }
    fn send(&mut self, c: Cmd) {
        if let Some(a) = &mut self.audio {
            a.send(c);
        }
    }

    // ------------------------------------------------------------ transport

    pub fn beat(&self) -> f64 {
        self.shared.beat()
    }
    pub fn playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }
    pub fn seek(&mut self, b: f64) {
        let b = b.max(0.0);
        self.shared.set_beat(b);
        self.play_from = b;
        self.send(Cmd::Seek(b));
    }
    pub fn play(&mut self) {
        if self.audio.is_none() {
            let why = self.audio_error.clone().unwrap_or_else(|| "No audio device is open".into());
            return self.error(why);
        }
        self.play_from = self.beat();
        self.shared.playing.store(true, Relaxed);
        self.send(Cmd::Play { count_in: 0.0 });
    }
    pub fn stop(&mut self) {
        self.stop_waiting();
        self.send(Cmd::Stop);
        self.finish_recording();
        self.shared.playing.store(false, Relaxed);
    }
    pub fn play_pause(&mut self) {
        if self.playing() { self.stop() } else { self.play() }
    }
    /// Stop and return to where playback began; again to return to the start.
    pub fn stop_button(&mut self) {
        let to = if self.playing() { self.play_from } else { 0.0 };
        if self.playing() {
            self.stop();
        }
        self.seek(to);
    }
    pub fn record(&mut self) {
        if self.rec.is_some() || self.wait != Wait::No {
            return self.stop();
        }
        if self.playing() {
            self.stop();
        }
        if self.audio.is_none() {
            return self.play(); // explains why it cannot
        }
        if !self.p.tracks.iter().any(|t| t.armed) {
            match self.track.and_then(|t| self.p.track_mut(t)).filter(|t| t.kind != TrackKind::Bus) {
                Some(t) => t.armed = true,
                None => return self.error("Arm a track with its R button first"),
            }
        }
        let audio = self.p.tracks.iter().any(|t| t.armed && t.kind == TrackKind::Audio);
        if audio {
            match platform::microphone() {
                Some(true) => {}
                Some(false) => return self.no_microphone(),
                None => return self.wait = Wait::Permission,
            }
            if let Some(a) = &mut self.audio {
                if let Err(e) = a.start_recording(&self.set) {
                    return self.error(e);
                }
                self.wait = Wait::Input;
                return self.poll_wait();
            }
        }
        self.roll(audio);
    }
    fn no_microphone(&mut self) {
        self.error("Recording needs permission to use the microphone. You can allow it in the system's app settings.");
    }
    fn stop_waiting(&mut self) {
        if std::mem::replace(&mut self.wait, Wait::No) == Wait::Input
            && let Some(a) = &mut self.audio
        {
            a.cancel_recording();
        }
    }
    fn poll_wait(&mut self) {
        match self.wait {
            Wait::No => {}
            Wait::Permission => {
                if let Some(ok) = platform::microphone() {
                    self.wait = Wait::No;
                    if ok { self.record() } else { self.no_microphone() }
                }
            }
            Wait::Input => match self.audio.as_mut().and_then(Audio::capture_ready) {
                None => {}
                Some(Ok(())) => {
                    self.wait = Wait::No;
                    self.roll(true);
                }
                Some(Err(e)) => {
                    self.wait = Wait::No;
                    self.error(e);
                }
            },
        }
    }
    fn roll(&mut self, audio: bool) {
        self.play_from = self.beat();
        self.rec = Some(Record { notes: vec![], from: self.beat(), audio });
        self.shared.recording.store(true, Relaxed);
        self.shared.playing.store(true, Relaxed);
        let count_in = if self.set.count_in { self.p.bar() } else { 0.0 };
        self.send(Cmd::Play { count_in });
    }
    fn finish_recording(&mut self) {
        let Some(r) = self.rec.take() else { return };
        let end = self.beat();
        self.shared.recording.store(false, Relaxed);
        let mut made = false;
        if r.audio
            && let Some(take) = self.audio.as_mut().and_then(|a| a.stop_recording(self.p.bpm, self.set.rec_offset_ms))
        {
            let bpm = self.p.bpm;
            let n = self.p.sources.len() + 1;
            let src = self.p.add_source(AudioData::new(format!("Recording {n}"), take.sr, take.ch));
            let armed: Vec<usize> = (0..self.p.tracks.len()).filter(|&i| self.p.tracks[i].armed && self.p.tracks[i].kind == TrackKind::Audio).collect();
            for i in armed {
                let mut c = self.p.audio_clip(src, take.start);
                // Drop what was captured before the song position we started from.
                if c.start < r.from {
                    c.start = c.start.min(r.from);
                    let cut = (r.from - c.start) * 60.0 / bpm;
                    if let ClipKind::Audio { offset, len, .. } = &mut c.kind {
                        *offset += cut;
                        *len -= cut;
                        if *len <= 0.01 {
                            continue;
                        }
                    }
                    c.start = r.from;
                }
                self.open_clip = Some(c.id);
                self.p.tracks[i].clips.push(c);
                made = true;
            }
        }
        if !r.notes.is_empty() {
            let bar = self.p.bar();
            let first = r.notes.iter().map(|n| n.2).fold(f64::MAX, f64::min);
            let start = (first / bar).floor() * bar;
            let last = r.notes.iter().map(|n| n.3.unwrap_or(end)).fold(end, f64::max);
            let len = ((last - start) / bar - 1e-6).ceil().max(1.0) * bar;
            for i in 0..self.p.tracks.len() {
                if !self.p.tracks[i].armed || self.p.tracks[i].kind != TrackKind::Instrument {
                    continue;
                }
                let mut c = self.p.midi_clip("Recorded", start, len);
                let notes = r.notes.iter().map(|&(pitch, vel, s, e)| Note { id: self.p.new_id(), pitch, vel, start: s - start, len: (e.unwrap_or(end) - s).max(0.05) });
                let notes = notes.collect();
                c.kind = ClipKind::Midi { len, notes };
                self.open_clip = Some(c.id);
                self.p.tracks[i].clips.push(c);
                made = true;
            }
        }
        if made {
            self.tab = Tab::Clip;
        } else {
            self.toast("Nothing was recorded");
        }
    }
    pub fn tap_tempo(&mut self) {
        let now = Instant::now();
        if self.taps.last().is_some_and(|t| now - *t > Duration::from_secs(2)) {
            self.taps.clear();
        }
        self.taps.push(now);
        if self.taps.len() > 8 {
            self.taps.remove(0);
        }
        if self.taps.len() >= 3 {
            let secs = (now - self.taps[0]).as_secs_f64() / (self.taps.len() - 1) as f64;
            self.p.bpm = (60.0 / secs).clamp(20.0, 400.0).round();
        }
    }

    // ----------------------------------------------------------- live notes

    fn live_targets(&self) -> Vec<Id> {
        let inst = |t: &&Track| t.kind == TrackKind::Instrument;
        let armed: Vec<Id> = self.p.tracks.iter().filter(inst).filter(|t| t.armed).map(|t| t.id).collect();
        if armed.is_empty() { self.p.tracks.iter().filter(inst).filter(|t| Some(t.id) == self.track).map(|t| t.id).collect() } else { armed }
    }
    fn live_note(&mut self, n: LiveNote) {
        let heard = (n.beat - self.shared.latency() as f64 * self.p.bpm / 60.0).max(0.0);
        let rolling = self.shared.rolling.load(Relaxed);
        for track in self.held.remove(&n.pitch).unwrap_or_default() {
            self.send(Cmd::NoteOff { track, pitch: n.pitch });
        }
        if let Some(r) = &mut self.rec
            && let Some(open) = r.notes.iter_mut().rev().find(|o| o.0 == n.pitch && o.3.is_none())
        {
            open.3 = Some(heard.max(open.2));
        }
        if n.vel > 0.0 {
            let to = self.live_targets();
            for &track in &to {
                self.send(Cmd::NoteOn { track, pitch: n.pitch, vel: n.vel });
            }
            self.held.insert(n.pitch, to);
            if let Some(r) = self.rec.as_mut().filter(|_| rolling) {
                r.notes.push((n.pitch, n.vel, heard.max(r.from), None));
            }
        }
    }
    /// Press or release from the screen or computer keyboard.
    pub fn play_key(&mut self, pitch: u8, vel: f32) {
        self.live_note(LiveNote { pitch, vel, beat: self.beat() });
    }
    /// Short preview while editing notes.
    pub fn audition(&mut self, track: Id, pitch: u8, vel: f32) {
        if self.playing() || self.audition.is_some_and(|a| a.0 == track && a.1 == pitch) {
            return;
        }
        self.end_audition();
        self.send(Cmd::NoteOn { track, pitch, vel });
        self.audition = Some((track, pitch, Instant::now() + Duration::from_millis(250)));
    }
    fn end_audition(&mut self) {
        if let Some((track, pitch, _)) = self.audition.take() {
            self.send(Cmd::NoteOff { track, pitch });
        }
    }

    // ----------------------------------------------------------------- undo

    pub fn dirty(&self) -> bool {
        self.history[self.at].0 != self.saved_rev || self.p != self.history[self.at].1
    }
    /// Record a finished edit. Called when no gesture is in progress.
    pub fn commit(&mut self) {
        if self.p != self.history[self.at].1 {
            self.rev += 1;
            self.history.truncate(self.at + 1);
            self.history.push((self.rev, self.p.clone()));
            if self.history.len() > 300 {
                self.history.remove(0);
            }
            self.at = self.history.len() - 1;
        }
    }
    pub fn can_undo(&self) -> bool {
        self.at > 0
    }
    pub fn can_redo(&self) -> bool {
        self.at + 1 < self.history.len()
    }
    pub fn undo(&mut self) {
        self.commit();
        if self.can_undo() {
            self.at -= 1;
            self.p = self.history[self.at].1.clone();
        }
    }
    pub fn redo(&mut self) {
        if self.can_redo() {
            self.at += 1;
            self.p = self.history[self.at].1.clone();
        }
    }

    // ---------------------------------------------------------------- files

    pub fn title(&self) -> String {
        format!("{}{} - HexaMusic", if self.dirty() { "* " } else { "" }, self.name())
    }
    pub fn name(&self) -> String {
        self.path.as_ref().map_or("Untitled".into(), |p| FileIn::from(p.as_path()).stem())
    }
    fn load(&mut self, p: Project, path: Option<PathBuf>) {
        self.stop();
        self.rev += 1;
        self.history = vec![(self.rev, p.clone())];
        self.at = 0;
        self.saved_rev = self.rev;
        self.auto_rev = self.rev;
        self.track = p.tracks.first().map(|t| t.id);
        self.open_clip = p.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).next();
        self.p = p;
        self.path = path;
        self.clips.clear();
        self.notes.clear();
        self.bad_fonts.clear();
        self.arr = Default::default();
        self.piano = Default::default();
        self.wave = Default::default();
        self.motion = Default::default();
        self.seek(0.0);
    }
    /// Do `a`, first offering to save when there are unsaved changes.
    pub fn request(&mut self, a: Action) {
        self.commit();
        if self.dirty() { self.confirm = Some(a) } else { self.perform(a) }
    }
    pub fn perform(&mut self, a: Action) {
        match a {
            Action::New => self.load(Project::template(), None),
            Action::Demo => self.load(crate::demo::song(), None),
            Action::Open(None) if self.library => self.show_library = true,
            Action::Open(None) => platform::pick(Want::Open, "HexaMusic project", io::PROJECT_EXTS, false),
            Action::Open(Some(f)) => self.open_file(f),
            Action::Quit => self.quitting = true,
        }
    }
    /// Projects replace the current one; anything else is imported.
    fn open_file(&mut self, f: FileIn) {
        if !io::PROJECT_EXTS.contains(&f.ext().as_str()) {
            return self.import(f, 0.0, None);
        }
        // Only a file from the program's own list, or a normal disk, is saved back in place.
        let home = f.path.clone().filter(|p| !self.library || *p == platform::library_path(&f.stem()));
        #[cfg(target_arch = "wasm32")]
        if let (None, Some(p)) = (&f.data, &f.path) {
            return platform::fetch(Want::Open, &p.to_string_lossy());
        }
        let res = match &f.data {
            Some(d) => io::parse_project(d),
            None => io::load_project(f.path.as_deref().unwrap_or(Path::new(""))),
        };
        match res {
            Ok(p) => {
                let foreign = self.library && home.is_none();
                self.load(p, home.clone());
                match home {
                    Some(h) => self.remember(&h),
                    None if foreign => self.saved_rev = 0, // not in the list yet
                    None => {}
                }
            }
            Err(e) => {
                self.set.recent.retain(|r| Some(r) != f.path.as_ref());
                self.error(format!("{}: {e}", f.name));
            }
        }
    }
    fn remember(&mut self, p: &Path) {
        if self.real {
            self.set.remember(p);
            platform::save_settings(&self.set);
        }
    }
    /// Returns whether the project is now safely on disk.
    pub fn save(&mut self, ask: bool) -> bool {
        self.commit();
        let path = match &self.path {
            Some(p) if !ask => p.clone(),
            _ => {
                let stem = self.path.as_ref().map(|p| FileIn::from(p.as_path()).stem());
                if self.library {
                    self.naming = Some(stem.unwrap_or_else(|| self.free_name()));
                    return false;
                }
                match platform::ask_save(&format!("{}.{}", stem.unwrap_or("Untitled".into()), io::PROJECT_EXT), "HexaMusic project", io::PROJECT_EXT) {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        self.save_to(path)
    }
    fn free_name(&self) -> String {
        let have = platform::library();
        (1..).map(|n| format!("Song {n}")).find(|n| !have.contains(n)).unwrap_or_default()
    }
    /// Save under the name just typed.
    pub fn save_named(&mut self) {
        let Some(name) = self.naming.take() else { return };
        // Characters that file systems refuse.
        let clean: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
        let clean = clean.trim().trim_matches('.');
        let clean = if clean.is_empty() { self.free_name() } else { clean.to_string() };
        if self.save_to(platform::library_path(&clean))
            && let Some(a) = self.then.take()
        {
            self.perform(a);
        }
    }
    pub fn cancel_naming(&mut self) {
        (self.naming, self.then) = (None, None);
    }
    /// Save now, or ask for a name first and do `a` after that. Returns whether it is saved.
    pub fn save_then(&mut self, a: Action) -> bool {
        let ok = self.save(false);
        if self.naming.is_some() {
            self.then = Some(a);
        }
        ok
    }
    /// Give the user the project as a file to move elsewhere.
    pub fn share_project(&mut self) {
        match io::project_bytes(&self.p) {
            Ok(b) => platform::deliver(&format!("{}.{}", self.name(), io::PROJECT_EXT), b),
            Err(e) => self.error(e),
        }
    }
    fn write(&self, path: &Path) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            // Reported later if it fails.
            platform::store(&path.to_string_lossy(), &self.p);
            Ok(())
        }
        #[cfg(not(target_arch = "wasm32"))]
        io::save_project(path, &self.p)
    }
    pub fn save_to(&mut self, path: PathBuf) -> bool {
        self.commit();
        match self.write(&path) {
            Ok(()) => {
                self.saved_rev = self.history[self.at].0;
                self.toast(format!("Saved {}", FileIn::from(path.as_path()).stem()));
                self.remember(&path);
                self.path = Some(path);
                true
            }
            Err(e) => {
                self.error(e);
                false
            }
        }
    }

    pub fn import_dialog(&mut self) {
        let all: Vec<&str> = io::AUDIO_EXT.iter().chain(io::MIDI_EXT).copied().collect();
        platform::pick(Want::Import(self.beat(), self.track), "Audio and MIDI", &all, true);
    }
    pub fn import(&mut self, f: impl Into<FileIn>, at: f64, track: Option<Id>) {
        let f = f.into();
        let (e, name) = (f.ext(), f.name.clone());
        if io::MIDI_EXT.contains(&e.as_str()) {
            let first = self.p.tracks.iter().all(|t| t.clips.is_empty());
            let res = f.bytes().and_then(|b| {
                let mut p = self.p.clone();
                let n = io::import_midi(&mut p, &b, &f.stem(), at, first)?;
                Ok((p, n))
            });
            match res {
                Ok((p, n)) => {
                    self.p = p;
                    self.toast(format!("Imported {n} track{} from {name}", if n == 1 { "" } else { "s" }));
                }
                Err(e) => self.error(format!("{name}: {e}")),
            }
        } else if io::AUDIO_EXT.contains(&e.as_str()) {
            self.job(format!("Importing {name}"), Task::Decode(f), Then::Import(at, track));
        } else {
            self.error(format!("{name}: this file type is not supported"));
        }
    }
    pub fn load_sample(&mut self, track: Id) {
        platform::pick(Want::Sample(track), "Audio", io::AUDIO_EXT, false);
    }
    pub fn load_font(&mut self, track: Id) {
        platform::pick(Want::Font(track), "SoundFont", &["sf2"], false);
    }
    pub fn export_midi(&mut self) {
        match io::export_midi(&self.p) {
            Ok(bytes) => platform::deliver(&format!("{}.mid", self.name()), bytes),
            Err(e) => self.error(e),
        }
    }
    pub fn export_audio(&mut self) {
        if self.library {
            return self.render(None);
        }
        let f = self.export.format;
        let target = if self.export.stems {
            platform::ask_folder("Choose a folder for the stems")
        } else {
            platform::ask_save(&format!("{}.{}", self.name(), f.ext()), &f.label(), f.ext())
        };
        if target.is_some() {
            self.render(target);
        }
    }
    pub fn render(&mut self, target: Option<PathBuf>) {
        let empty = if self.export.loop_only { self.p.loop_range.1 <= self.p.loop_range.0 } else { self.p.end() <= 0.0 };
        if empty {
            return self.error("There is nothing to export yet");
        }
        let task = Task::Render { project: Box::new(self.p.clone()), fonts: self.fonts.clone(), opts: self.export.clone(), name: self.name(), target };
        self.job("Exporting".into(), task, Then::Export);
    }

    /// Something a dialog, the system or the browser had to say.
    pub fn event(&mut self, e: Event) {
        match e {
            Event::Files(want, files) => {
                if want == Want::Session {
                    self.restoring = false;
                    // The copy was not written in time; the saved project is next best.
                    if files.is_empty()
                        && let Some(p) = self.set.session.path.clone()
                    {
                        self.open_file(p.as_path().into());
                    }
                }
                for f in files {
                    match want {
                        Want::Open => self.open_file(f),
                        Want::Import(at, track) => self.dropped(f, at, track),
                        Want::Sample(t) => {
                            let ext = f.ext();
                            if io::AUDIO_EXT.contains(&ext.as_str()) {
                                self.job("Loading sample".into(), Task::Decode(f), Then::Sample(t));
                            } else {
                                self.error(format!("{}: this file type is not supported", f.name));
                            }
                        }
                        Want::Font(t) => match f.bytes().and_then(|b| io::parse_font(&b[..])).and_then(|font| Ok((platform::keep_font(&f)?, font))) {
                            Ok((name, font)) => {
                                #[cfg(target_arch = "wasm32")]
                                if let Some(d) = &f.data {
                                    platform::audio_font(&name, js_sys::Uint8Array::from(&d[..]));
                                }
                                self.bad_fonts.remove(&name);
                                self.fonts.insert(name.clone(), font);
                                if let Some(t) = self.p.track_mut(t) {
                                    t.inst.sf2 = Some(name);
                                    (t.inst.bank, t.inst.preset) = (0, 0);
                                }
                            }
                            Err(e) => self.error(format!("{}: {e}", f.name)),
                        },
                        Want::Session => self.restore_session(f),
                    }
                }
            }
            Event::Font(name, data) => {
                #[cfg(target_arch = "wasm32")]
                if !data.is_empty() {
                    platform::audio_font(&name, js_sys::Uint8Array::from(&data[..]));
                }
                self.font_loaded(name, if data.is_empty() { Err("this SoundFont is not stored here; load it again".into()) } else { io::parse_font(&data[..]) })
            }
            Event::Toast(t) => self.toast(t),
            Event::Error(t) => self.error(t),
            Event::NotSaved(t) => {
                self.saved_rev = 0;
                self.error(t);
            }
            Event::Hidden => self.stop(),
        }
    }
    fn font_loaded(&mut self, name: String, f: Result<Arc<rustysynth::SoundFont>, String>) {
        match f {
            Ok(font) => {
                self.bad_fonts.remove(&name);
                self.fonts.insert(name, font);
                if let Some(a) = &mut self.audio {
                    a.sync(&self.p, &self.fonts);
                }
            }
            Err(e) => {
                self.error(format!("{}: {e}", name.rsplit(['/', '\\']).next().unwrap_or(&name)));
                self.bad_fonts.insert(name);
            }
        }
    }

    // ----------------------------------------------------------------- jobs

    fn job(&mut self, name: String, task: Task, then: Then) {
        let (progress, cancel) = (Arc::default(), Arc::default());
        let rx = platform::run(task, Arc::clone(&progress), Arc::clone(&cancel));
        self.jobs.push(Job { name, progress, cancel, then, rx });
    }
    fn poll_jobs(&mut self) {
        let mut done = vec![];
        for j in std::mem::take(&mut self.jobs) {
            match j.rx.try_recv() {
                Ok(r) => done.push((r, j)),
                Err(mpsc::TryRecvError::Empty) => self.jobs.push(j),
                Err(_) => {}
            }
        }
        for (r, j) in done {
            let audio = match r {
                Err(e) => {
                    // "Importing song.mp3" becomes "song.mp3: ..."
                    let file = j.name.strip_prefix("Importing ").map_or(String::new(), |f| format!("{f}: "));
                    self.error(file + &e);
                    continue;
                }
                Ok(Out::Message(m)) => {
                    self.toast(m);
                    continue;
                }
                Ok(Out::File(name, data)) => {
                    platform::deliver(&name, data);
                    continue;
                }
                Ok(Out::Audio(a)) => a,
            };
            match (audio, j.then) {
                (_, Then::Export) => {}
                (a, Then::Sample(t)) => {
                    let id = self.p.add_source(a);
                    if let Some(t) = self.p.track_mut(t) {
                        t.inst.source = Some(id);
                    }
                }
                (a, Then::Import(at, track)) => {
                    let name = a.name.clone();
                    let src = self.p.add_source(a);
                    let c = self.p.audio_clip(src, at);
                    let end = c.end(self.p.bpm);
                    let bpm = self.p.bpm;
                    let free = |t: &Track| t.kind == TrackKind::Audio && t.clips.iter().all(|c| c.start >= end || c.end(bpm) <= at);
                    let i = self.p.tracks.iter().position(|t| Some(t.id) == track && free(t));
                    let i = i.or_else(|| self.p.tracks.iter().position(|t| t.kind == TrackKind::Audio && t.clips.is_empty()));
                    let i = i.unwrap_or_else(|| self.p.add_track(TrackKind::Audio, &name));
                    self.clips = [c.id].into();
                    self.open_clip = Some(c.id);
                    self.track = Some(self.p.tracks[i].id);
                    self.p.tracks[i].clips.push(c);
                }
                (a, Then::Edited(was, op, (from, to))) => {
                    if self.p.clip(was.id).map(|c| &c.1.kind) != Some(&was.kind) {
                        self.error("The clip changed while it was being processed, so the edit was dropped");
                        continue;
                    }
                    let id = self.p.add_source(a);
                    if let Some(c) = self.p.clip_mut(was.id)
                        && let ClipKind::Audio { source, offset, len, speed, .. } = &mut c.kind
                    {
                        *source = id;
                        let span = (to - from) / *speed;
                        match op {
                            AudioOp::Cut => *len = (*len - span).max(0.01),
                            AudioOp::Crop => (*offset, *len) = (0.0, span),
                            AudioOp::Stretch(k) => *len += span * (k - 1.0),
                            _ => {}
                        }
                        c.fix_fades();
                    }
                    self.wave.sel = None;
                }
            }
        }
    }
    /// Run an audio edit on the selection in the wave editor, or on the whole clip.
    pub fn audio_op(&mut self, clip: Id, op: AudioOp) {
        let Some((_, c)) = self.p.clip(clip) else { return };
        let ClipKind::Audio { source, offset, len, speed, .. } = c.kind else { return };
        let Some(src) = self.p.sources.get(&source).cloned() else { return };
        let whole = (offset, (offset + len * speed).min(src.0.seconds()));
        let r = self.wave.sel.map_or(whole, |(a, b)| (a.min(b).max(whole.0), a.max(b).min(whole.1)));
        if r.1 - r.0 < 0.001 {
            return self.error("The selection is outside the clip");
        }
        if op == AudioOp::Cut && r.1 - r.0 > whole.1 - whole.0 - 0.01 {
            return self.error("Select the part to cut first");
        }
        let was = c.clone();
        self.job("Processing audio".into(), Task::Edit { audio: src.0, op, from: r.0, to: r.1 }, Then::Edited(was, op, r));
    }

    // ------------------------------------------------------------- autosave

    fn auto_dir() -> PathBuf {
        io::data_dir().join("autosave")
    }
    /// Each running copy holds a lock; an autosave whose lock is free is from a crash.
    fn find_autosave(&mut self) {
        let dir = Self::auto_dir();
        let _ = std::fs::create_dir_all(&dir);
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()) {
            if io::ext(&f) == io::KEPT_EXT {
                let free = std::fs::File::open(f.with_extension("lock")).map_or(true, |l| l.try_lock().is_ok());
                if free {
                    self.recover = Some(f);
                }
            }
        }
        self.lock = std::fs::File::create(self.auto_path().with_extension("lock")).ok();
        if let Some(l) = &self.lock {
            let _ = l.try_lock();
        }
    }
    fn auto_path(&self) -> PathBuf {
        Self::auto_dir().join(format!("{}.{}", std::process::id(), io::KEPT_EXT))
    }
    pub fn resolve_recovery(&mut self, open: bool) {
        if self.library {
            return self.resolve_session(open);
        }
        let Some(f) = self.recover.take() else { return };
        if open {
            match io::load_project(&f) {
                Ok(p) => {
                    self.load(p, None);
                    self.saved_rev = 0; // still unsaved
                    // Keep the old copy until a new one exists.
                    if io::save_project(&self.auto_path(), &self.p).is_err() {
                        return self.error("Recovered, but autosave is not working. Save your project now.");
                    }
                }
                Err(e) => return self.error(e),
            }
        }
        if f != self.auto_path() {
            let _ = std::fs::remove_file(&f);
            let _ = std::fs::remove_file(f.with_extension("lock"));
        }
    }
    fn autosave(&mut self) {
        let rev = self.history[self.at].0;
        if self.library {
            return self.keep_session();
        }
        if !self.real || self.auto_at.elapsed() < Duration::from_secs(60) || rev == self.auto_rev || !self.dirty() {
            return;
        }
        (self.auto_at, self.auto_rev) = (Instant::now(), rev);
        let (p, path) = (self.p.clone(), self.auto_path());
        std::thread::spawn(move || io::save_project(&path, &p));
    }

    // Phones and browsers end programs without warning, so there the open project is
    // stored as it changes and simply comes back at the next start.

    fn keep_session(&mut self) {
        if !self.real || self.restoring || self.recover.is_some() {
            return;
        }
        let dirty = self.dirty();
        let now = io::Session { path: self.path.clone(), unsaved: dirty, opening: self.set.session.opening && self.frames < 30 };
        if now != self.set.session {
            if !dirty {
                platform::lock(&platform::LATEST).take();
                platform::remove(platform::SESSION);
            }
            self.set.session = now;
            platform::save_settings(&self.set);
            platform::set_unsaved(dirty);
        }
        let rev = self.history[self.at].0;
        if dirty && rev != self.auto_rev {
            self.auto_rev = rev;
            *platform::lock(&platform::LATEST) = Some(self.p.clone());
        }
        if self.auto_at.elapsed() > Duration::from_secs(8) {
            self.auto_at = Instant::now();
            platform::store_latest();
        }
    }
    fn reopen(&mut self) {
        let s = self.set.session.clone();
        #[cfg(target_os = "android")]
        let blame = !platform::CRASHED.load(Relaxed);
        #[cfg(not(target_os = "android"))]
        let blame = true;
        if s.opening && blame {
            // It got no further than this last time, so do not insist.
            self.recover = Some(platform::SESSION.into());
            return;
        }
        self.reopen_now();
    }
    fn reopen_now(&mut self) {
        let s = self.set.session.clone();
        self.set.session.opening = true;
        platform::save_settings(&self.set);
        if s.unsaved {
            self.restoring = true;
            platform::fetch_session();
        } else if let Some(p) = s.path {
            self.open_file(p.as_path().into());
        }
    }
    /// Try again, or give up on what was open.
    fn resolve_session(&mut self, open: bool) {
        self.recover = None;
        if open {
            self.reopen_now();
        } else {
            self.set.session = Default::default();
            platform::remove(platform::SESSION);
        }
    }
    /// The project is no longer in the list; what is on screen is now the only copy.
    pub fn forget_path(&mut self) {
        self.path = None;
        self.saved_rev = 0;
    }
    fn restore_session(&mut self, f: FileIn) {
        let data = f.bytes().unwrap_or_default();
        if let Ok(p) = io::parse_project(&data) {
            let path = self.set.session.path.clone();
            self.load(p, path);
            self.saved_rev = 0;
        }
    }

    /// Leaving normally: nothing to recover next time.
    pub fn shutdown(&mut self) {
        if self.real {
            platform::save_settings(&self.set);
            platform::store_latest();
            if self.library {
                return;
            }
            if self.quitting || !self.dirty() {
                let _ = std::fs::remove_file(self.auto_path());
            } else {
                // Ended by the system without a question: offer the work next time.
                let _ = io::save_project(&self.auto_path(), &self.p);
            }
            self.lock = None;
            let _ = std::fs::remove_file(self.auto_path().with_extension("lock"));
        }
        self.audio = None;
    }

    // ------------------------------------------------------------- editing

    /// Grid step in beats; 0 when off.
    pub fn grid(&self) -> f64 {
        if self.grid < 0.0 { self.p.bar() } else { self.grid }
    }
    pub fn snap(&self, b: f64) -> f64 {
        let g = self.grid();
        if g > 0.0 { (b / g).round() * g } else { b }
    }
    pub fn snap_floor(&self, b: f64) -> f64 {
        let g = self.grid();
        if g > 0.0 { (b / g + 1e-6).floor() * g } else { b }
    }
    pub fn select_track(&mut self, id: Id) {
        self.track = Some(id);
    }
    pub fn open(&mut self, clip: Id) {
        if self.open_clip != Some(clip) {
            self.notes.clear();
            self.wave = Default::default();
            self.piano.framed = false;
        }
        self.open_clip = Some(clip);
        self.tab = Tab::Clip;
        self.show_editor = true;
    }
    pub fn delete_track(&mut self, id: Id) {
        self.p.remove_track(id);
        if self.track == Some(id) {
            self.track = self.p.tracks.first().map(|t| t.id);
        }
    }
    pub fn add_track(&mut self, kind: TrackKind) {
        let n = self.p.tracks.iter().filter(|t| t.kind == kind).count() + 1;
        let name = match kind {
            TrackKind::Audio => "Audio",
            TrackKind::Instrument => "Instrument",
            TrackKind::Bus => "Bus",
        };
        let i = self.p.add_track(kind, &format!("{name} {n}"));
        self.track = Some(self.p.tracks[i].id);
    }
    pub fn delete(&mut self) {
        if self.focus == Focus::Notes {
            let sel = std::mem::take(&mut self.notes);
            if let Some(n) = self.open_clip.and_then(|c| self.p.clip_mut(c)).and_then(Clip::notes_mut) {
                n.retain(|n| !sel.contains(&n.id));
            }
        } else {
            let sel = std::mem::take(&mut self.clips);
            self.p.tracks.iter_mut().for_each(|t| t.clips.retain(|c| !sel.contains(&c.id)));
        }
    }
    pub fn select_all(&mut self) {
        if self.focus == Focus::Notes {
            self.notes = self.open_clip.and_then(|c| self.p.clip(c)).map(|c| c.1.notes().iter().map(|n| n.id).collect()).unwrap_or_default();
        } else {
            self.clips = self.p.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).collect();
        }
    }
    pub fn copy(&mut self) {
        if self.focus == Focus::Notes {
            let Some((_, c)) = self.open_clip.and_then(|c| self.p.clip(c)) else { return };
            let v: Vec<Note> = c.notes().iter().filter(|n| self.notes.contains(&n.id)).copied().collect();
            if !v.is_empty() {
                let end = v.iter().map(|n| n.start + n.len).fold(0.0, f64::max);
                self.clipboard = Clipboard::Notes(v, end);
            }
        } else {
            let sel = |c: &&Clip| self.clips.contains(&c.id);
            let v: Vec<(usize, Clip)> = self.p.tracks.iter().enumerate().flat_map(|(i, t)| t.clips.iter().filter(sel).map(move |c| (i, c.clone()))).collect();
            if !v.is_empty() {
                let end = v.iter().map(|c| c.1.end(self.p.bpm)).fold(0.0, f64::max);
                self.clipboard = Clipboard::Clips(v, end);
            }
        }
    }
    pub fn cut(&mut self) {
        self.copy();
        self.delete();
    }
    /// Paste with the earliest item at the playhead.
    pub fn paste(&mut self) {
        let at = self.snap(self.beat());
        match std::mem::replace(&mut self.clipboard, Clipboard::Empty) {
            Clipboard::Notes(v, end) => {
                let first = v.iter().map(|n| n.start).fold(f64::MAX, f64::min);
                if let Some(c) = self.open_clip
                    && let Some(start) = self.p.clip(c).filter(|c| c.1.is_midi()).map(|c| c.1.start)
                {
                    let len = self.p.clip(c).map_or(0.0, |c| c.1.len_beats(self.p.bpm));
                    // The playhead may be elsewhere in the song; then paste right after the original.
                    let to = if (0.0..len).contains(&(at - start)) { at - start } else { self.snap(end) };
                    self.put_notes(c, &v, to - first);
                }
                self.clipboard = Clipboard::Notes(v, end);
            }
            Clipboard::Clips(v, end) => {
                let first = v.iter().map(|c| c.1.start).fold(f64::MAX, f64::min);
                self.put_clips(&v, at - first);
                self.clipboard = Clipboard::Clips(v, end);
            }
            Clipboard::Empty => {}
        }
    }
    /// Repeat the selection straight after itself.
    pub fn duplicate(&mut self) {
        let old = std::mem::replace(&mut self.clipboard, Clipboard::Empty);
        self.copy();
        match std::mem::replace(&mut self.clipboard, old) {
            Clipboard::Notes(v, end) => {
                let first = v.iter().map(|n| n.start).fold(f64::MAX, f64::min);
                let g = self.grid().max(0.0);
                let span = if g > 0.0 { ((end - first) / g - 1e-3).ceil() * g } else { end - first };
                if let Some(c) = self.open_clip {
                    self.put_notes(c, &v, span);
                }
            }
            Clipboard::Clips(v, end) => {
                let first = v.iter().map(|c| c.1.start).fold(f64::MAX, f64::min);
                self.put_clips(&v, end - first);
            }
            Clipboard::Empty => {}
        }
    }
    fn put_notes(&mut self, clip: Id, v: &[Note], shift: f64) {
        self.notes.clear();
        let new: Vec<Note> = v.iter().map(|n| Note { id: self.p.new_id(), start: (n.start + shift).max(0.0), ..*n }).collect();
        self.notes.extend(new.iter().map(|n| n.id));
        let bar = self.p.bar();
        if let Some(c) = self.p.clip_mut(clip)
            && let ClipKind::Midi { len, notes } = &mut c.kind
        {
            notes.extend(new);
            fit_clip(len, notes, bar);
        }
    }
    fn put_clips(&mut self, v: &[(usize, Clip)], shift: f64) {
        self.clips.clear();
        for (i, c) in v {
            // The clip's own track, or the nearest one that can hold it.
            let kind = if c.is_midi() { TrackKind::Instrument } else { TrackKind::Audio };
            let Some(i) = (0..self.p.tracks.len()).filter(|&k| self.p.tracks[k].kind == kind).min_by_key(|k| k.abs_diff(*i)) else { continue };
            if let ClipKind::Audio { source, .. } = c.kind
                && !self.p.sources.contains_key(&source)
            {
                continue;
            }
            let mut c = c.clone();
            self.p.renew_clip(&mut c);
            c.start = (c.start + shift).max(0.0);
            self.clips.insert(c.id);
            self.p.tracks[i].clips.push(c);
        }
    }
    /// Split the selected clips, or whatever lies under the playhead on the selected track.
    pub fn split(&mut self) {
        let at = self.beat();
        let mut ids: Vec<Id> = self.clips.iter().copied().collect();
        if ids.is_empty()
            && let Some(t) = self.track.and_then(|t| self.p.track(t))
        {
            ids = t.clips.iter().map(|c| c.id).collect();
        }
        let done = ids.into_iter().filter_map(|c| self.p.split_clip(c, at)).count();
        if done == 0 {
            self.toast("Place the playhead over a clip to split it");
        }
    }
    pub fn nudge_notes(&mut self, semis: i32, beats: f64) {
        let sel = self.notes.clone();
        let Some((ti, _)) = self.open_clip.and_then(|c| self.p.clip(c)) else { return };
        let track = self.p.tracks[ti].id;
        let mut heard = None;
        if let Some(v) = self.open_clip.and_then(|c| self.p.clip_mut(c)).and_then(Clip::notes_mut) {
            let ok = v.iter().filter(|n| sel.contains(&n.id)).all(|n| (0..128).contains(&(n.pitch as i32 + semis)) && n.start + beats >= -1e-9);
            for n in v.iter_mut().filter(|n| ok && sel.contains(&n.id)) {
                n.pitch = (n.pitch as i32 + semis) as u8;
                n.start = (n.start + beats).max(0.0);
                heard = Some((n.pitch, n.vel));
            }
        }
        if let Some((p, v)) = heard.filter(|_| semis != 0) {
            self.audition(track, p, v);
        }
    }

    // ----------------------------------------------------------- each frame

    /// Before drawing: devices, background work, keyboard.
    pub fn begin(&mut self, ctx: &egui::Context) {
        if self.audio.as_ref().is_some_and(Audio::failed) {
            self.toast("The audio device changed; reconnecting");
            self.open_audio(ctx);
        }
        if let Some(a) = &mut self.audio {
            a.pump();
        }
        self.frames = self.frames.saturating_add(1);
        if self.real {
            platform::events().into_iter().for_each(|e| self.event(e));
        }
        self.poll_wait();
        let awake = self.playing() || self.rec.is_some();
        if awake != self.awake {
            self.awake = awake;
            platform::keep_awake(awake);
        }
        let live: Vec<LiveNote> = self.midi.as_mut().map_or(vec![], MidiIn::poll);
        live.into_iter().for_each(|n| self.live_note(n));
        if self.audition.is_some_and(|a| Instant::now() > a.2) {
            self.end_audition();
        }
        // A finished job must not be undone by a drag that restores its starting point.
        if self.arr.drag.is_none() && self.piano.drag.is_none() {
            self.poll_jobs();
        }
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let ids: Vec<Id> = self.p.tracks.iter().map(|t| t.id).chain([MASTER]).collect();
        self.peak = self.peak.max(0.0);
        for id in ids {
            let new = self.audio.as_ref().and_then(|a| a.meter(id)).map_or([0.0; 2], |m| m.take());
            let old = self.levels.entry(id).or_default();
            for c in 0..2 {
                old[c] = new[c].max(old[c] * (-dt * 6.0).exp());
            }
            let hold = self.holds.entry(id).or_default();
            for (h, l) in hold.iter_mut().zip(*old) {
                h.1 += dt;
                if h.1 > 0.8 {
                    h.0 *= (-dt * 9.0).exp();
                }
                if l >= h.0 {
                    *h = (l, 0.0);
                }
            }
            if id == MASTER {
                self.peak = self.peak.max(new[0]).max(new[1]);
            }
        }
        self.toasts.retain(|t| t.until > Instant::now());

        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            let (at, track) = self.arr.drop_target(ctx.pointer_latest_pos()).unwrap_or((self.beat(), self.track));
            let at = self.snap(at);
            if cfg!(target_arch = "wasm32") {
                platform::drop_files(Want::Import(at, track), &dropped);
            } else {
                dropped.iter().for_each(|f| self.dropped(f.path().into(), at, track));
            }
        }
        let modal = self.confirm.is_some() || self.recover.is_some() || self.naming.is_some();
        if !modal && !ctx.egui_wants_keyboard_input() {
            self.keys(ctx);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request(Action::Quit);
        }
    }

    fn dropped(&mut self, f: FileIn, at: f64, track: Option<Id>) {
        if io::PROJECT_EXTS.contains(&f.ext().as_str()) { self.request(Action::Open(Some(f))) } else { self.import(f, at, track) }
    }

    /// After drawing: record the edit and tell the engine.
    pub fn end(&mut self, ctx: &egui::Context) {
        // Load fonts the project mentions, once each.
        let want: Vec<String> = self.p.tracks.iter().filter(|t| t.inst.kind == InstKind::SoundFont).filter_map(|t| t.inst.sf2.clone()).collect();
        for f in want {
            if !self.fonts.contains_key(&f) && !self.bad_fonts.contains(&f) {
                #[cfg(target_arch = "wasm32")]
                {
                    // Listed as missing until it arrives, so it is asked for once.
                    platform::fetch_font(&f);
                    self.bad_fonts.insert(f);
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let font = io::load_font(&f);
                    self.font_loaded(f, font);
                }
            }
        }
        if self.p != self.sent {
            self.sent = self.p.clone();
            if let Some(a) = &mut self.audio {
                a.sync(&self.p, &self.fonts);
            }
        }
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if !busy {
            self.commit();
            self.autosave();
        }
        if self.open_clip.is_some_and(|c| self.p.clip(c).is_none()) {
            self.open_clip = None;
        }
        if self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let live = self.playing() || self.rec.is_some() || !self.held.is_empty() || self.levels.values().any(|l| l[0] > 0.001 || l[1] > 0.001) || self.holds.values().flatten().any(|h| h.0 > 0.001);
        if live || self.frames < 40 || self.wait != Wait::No || !self.jobs.is_empty() || self.audition.is_some() {
            ctx.request_repaint_after(Duration::from_millis(12));
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        use egui::{Event, Key, Modifiers};
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            match e {
                Event::Copy | Event::Cut => {
                    // Something must be on the system clipboard or no paste event arrives.
                    ctx.copy_text("HexaMusic".into());
                    if e == Event::Copy { self.copy() } else { self.cut() }
                }
                Event::Paste(_) | Event::PasteImage(_) => self.paste(),
                Event::Key { key, pressed, repeat, modifiers: m, .. } => {
                    if let Some(pitch) = self.key_notes.get(&key).copied().filter(|_| !pressed) {
                        self.key_notes.remove(&key);
                        self.play_key(pitch, 0.0);
                        continue;
                    }
                    if !pressed {
                        continue;
                    }
                    if self.typing && m == Modifiers::NONE {
                        const KEYS: [Key; 17] = [
                            Key::A, Key::W, Key::S, Key::E, Key::D, Key::F, Key::T, Key::G, Key::Y,
                            Key::H, Key::U, Key::J, Key::K, Key::O, Key::L, Key::P, Key::Semicolon,
                        ];
                        if let Some(i) = KEYS.iter().position(|k| *k == key) {
                            let pitch = ((self.octave + 1) * 12 + i as i32).clamp(0, 127) as u8;
                            if !repeat && !self.key_notes.contains_key(&key) {
                                self.key_notes.insert(key, pitch);
                                self.play_key(pitch, 0.8);
                            }
                            continue;
                        }
                        if key == Key::Z || key == Key::X {
                            self.octave = (self.octave + if key == Key::X { 1 } else { -1 }).clamp(0, 8);
                            continue;
                        }
                    }
                    self.shortcut(key, m);
                }
                Event::WindowFocused(false) => {
                    for (_, p) in std::mem::take(&mut self.key_notes) {
                        self.play_key(p, 0.0);
                    }
                }
                _ => {}
            }
        }
    }

    fn shortcut(&mut self, key: egui::Key, m: egui::Modifiers) {
        use egui::Key;
        let notes = self.focus == Focus::Notes && !self.notes.is_empty();
        let step = if self.grid() > 0.0 { self.grid() } else { 0.05 };
        match (m.command, m.shift, key) {
            (false, _, Key::Space) => self.play_pause(),
            (false, false, Key::Home) => self.seek(0.0),
            (false, false, Key::End) => self.seek(self.p.end()),
            (false, false, Key::R) => self.record(),
            (false, false, Key::L) => self.p.loop_on = !self.p.loop_on,
            (false, false, Key::M) => {
                self.shared.metronome.fetch_xor(true, Relaxed);
            }
            (false, false, Key::S) => self.split(),
            (false, false, Key::B) => self.piano.draw = !self.piano.draw,
            (false, false, Key::Delete | Key::Backspace) => self.delete(),
            (false, false, Key::Escape) => {
                self.clips.clear();
                self.notes.clear();
                self.wave.sel = None;
            }
            (false, false, Key::F1) => self.show_help = true,
            (false, false, Key::F2) => self.tab = Tab::Clip,
            (false, false, Key::F3) => self.tab = Tab::Devices,
            (false, false, Key::F4) => self.tab = Tab::Mixer,
            (false, s, Key::ArrowUp) if notes => self.nudge_notes(if s { 12 } else { 1 }, 0.0),
            (false, s, Key::ArrowDown) if notes => self.nudge_notes(if s { -12 } else { -1 }, 0.0),
            (false, _, Key::ArrowLeft) if notes => self.nudge_notes(0, -step),
            (false, _, Key::ArrowRight) if notes => self.nudge_notes(0, step),
            (false, _, Key::ArrowLeft) => self.seek(self.beat() - self.p.bar()),
            (false, _, Key::ArrowRight) => self.seek(self.beat() + self.p.bar()),
            (true, false, Key::Z) => self.undo(),
            (true, true, Key::Z) | (true, false, Key::Y) => self.redo(),
            (true, false, Key::A) => self.select_all(),
            (true, false, Key::D) => self.duplicate(),
            (true, s, Key::S) => {
                self.save(s);
            }
            (true, false, Key::O) => self.request(Action::Open(None)),
            (true, false, Key::N) => self.request(Action::New),
            (true, false, Key::I) => self.import_dialog(),
            (true, false, Key::E) => self.show_export = true,
            #[cfg(target_os = "macos")]
            (true, false, Key::Q) => self.request(Action::Quit),
            (true, false, Key::T) => self.add_track(TrackKind::Instrument),
            (true, true, Key::T) => self.add_track(TrackKind::Audio),
            (true, false, Key::J) => {
                if let Some(id) = self.p.merge_midi(&self.clips) {
                    self.clips = [id].into();
                }
            }
            _ => {}
        }
    }
}

/// Lengthen a MIDI clip to whole bars when notes reach past its end.
pub fn fit_clip(len: &mut f64, notes: &[Note], bar: f64) {
    let last = notes.iter().map(|n| n.start).fold(0.0, f64::max);
    if last >= *len - 1e-6 {
        *len = ((last + 1e-3) / bar).ceil() * bar;
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        #[cfg(target_os = "android")]
        {
            if self.frames == 30 {
                platform::graphics_work();
            }
            // Back: from a page to the song, from the song out of the program.
            if ui.input(|i| i.key_pressed(egui::Key::BrowserBack)) {
                if self.show_editor { self.show_editor = false } else { platform::leave() }
            }
            // Keep clear of the status bar, camera and on-screen keyboard.
            let [l, t, r, b] = platform::lock(&platform::INSETS).map(|x| x / ui.ctx().pixels_per_point());
            let full = ui.max_rect();
            ui.painter().rect_filled(full, 0.0, crate::ui::widgets::PANEL);
            let free = egui::Rect::from_min_max(full.min + egui::vec2(l, t), full.max - egui::vec2(r, b));
            ui.scope_builder(egui::UiBuilder::new().max_rect(free), |ui| self.frame(ui));
        }
        #[cfg(not(target_os = "android"))]
        self.frame(ui);
    }
    fn on_exit(&mut self, #[cfg(target_arch = "wasm32")] _: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
}
