//! Reading and writing files.

use crate::model::*;
use crate::params::InstKind;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use symphonia::core::io::MediaSource;

pub type Res<T> = Result<T, String>;
fn s<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

pub const AUDIO_EXT: &[&str] = &["wav", "mp3", "flac", "ogg", "m4a", "aac", "mp4", "aif", "aiff"];
pub const MIDI_EXT: &[&str] = &["mid", "midi"];
/// The app's own file type.
pub const PROJECT_EXT: &str = "hexamusic";
/// What older versions called it. Files the program keeps for itself still have this name, so that
/// projects and recovery files of older versions are found.
pub const KEPT_EXT: &str = "hexa";
pub const PROJECT_EXTS: &[&str] = &[PROJECT_EXT, KEPT_EXT];

pub fn ext(p: &Path) -> String {
    p.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}
fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// A file the user chose: on disk, or already in memory where programs cannot see the disk.
#[derive(Clone, PartialEq, Debug)]
pub struct FileIn {
    pub name: String,
    pub path: Option<PathBuf>,
    pub data: Option<Arc<Vec<u8>>>,
}
impl FileIn {
    pub fn mem(name: impl Into<String>, data: Vec<u8>) -> Self {
        Self { name: name.into(), path: None, data: Some(Arc::new(data)) }
    }
    pub fn bytes(&self) -> Res<Cow<'_, [u8]>> {
        match (&self.data, &self.path) {
            (Some(d), _) => Ok(Cow::Borrowed(d)),
            (None, Some(p)) => std::fs::read(p).map(Cow::Owned).map_err(s("Cannot open file")),
            _ => Err("The file is empty".into()),
        }
    }
    pub fn ext(&self) -> String {
        ext(Path::new(&self.name))
    }
    pub fn stem(&self) -> String {
        stem(Path::new(&self.name))
    }
}
impl From<&Path> for FileIn {
    fn from(p: &Path) -> Self {
        Self { name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(), path: Some(p.into()), data: None }
    }
}

// --------------------------------------------------------------------- audio

pub fn load_audio(path: &Path) -> Res<AudioData> {
    decode(&path.into())
}
pub fn decode(f: &FileIn) -> Res<AudioData> {
    let src: Box<dyn MediaSource> = match (&f.data, &f.path) {
        (None, Some(p)) => Box::new(File::open(p).map_err(s("Cannot open file"))?),
        _ => Box::new(Cursor::new(f.bytes()?.into_owned())),
    };
    decode_from(&f.name, src)
}
fn decode_from(name: &str, src: Box<dyn MediaSource>) -> Res<AudioData> {
    use symphonia::core::{errors::Error, formats::TrackType, formats::probe::Hint, io::MediaSourceStream};
    let mut hint = Hint::new();
    hint.with_extension(&ext(Path::new(name)));
    let mss = MediaSourceStream::new(src, Default::default());
    let mut format = symphonia::default::get_probe().probe(&hint, mss, Default::default(), Default::default()).map_err(s("Not a supported audio file"))?;
    let track = format.default_track(TrackType::Audio).ok_or("The file has no audio")?;
    let id = track.id;
    let codec = track.codec_params.as_ref().and_then(|c| c.audio()).ok_or("The file has no audio")?;
    let mut dec = symphonia::default::get_codecs().make_audio_decoder(codec, &Default::default()).map_err(s("Unsupported audio format"))?;
    let (mut sr, mut out, mut planes) = (0, Vec::<Vec<f32>>::new(), Vec::<Vec<f32>>::new());
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(Error::ResetRequired) => break,
            // A truncated file still yields what came before.
            Err(_) if !out.is_empty() => break,
            Err(e) => return Err(format!("Cannot read audio: {e}")),
        };
        if packet.track_id != id {
            continue;
        }
        match dec.decode(&packet) {
            Ok(buf) => {
                if sr == 0 {
                    sr = buf.spec().rate();
                    out = vec![vec![]; buf.num_planes().clamp(1, 2)];
                }
                planes.clear();
                buf.copy_to_vecs_planar(&mut planes);
                for (o, p) in out.iter_mut().zip(&planes) {
                    o.extend_from_slice(p);
                }
            }
            Err(Error::DecodeError(_) | Error::IoError(_)) => continue,
            Err(e) => return Err(format!("Cannot decode audio: {e}")),
        }
    }
    if out.first().is_none_or(Vec::is_empty) {
        return Err("The file contains no audio".into());
    }
    Ok(AudioData::new(stem(Path::new(name)), sr, out))
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Format {
    Wav16,
    Wav24,
    Wav32,
    Mp3(u32),
}
impl Format {
    pub const ALL: [Format; 6] = [Format::Wav16, Format::Wav24, Format::Wav32, Format::Mp3(320), Format::Mp3(192), Format::Mp3(128)];
    pub fn label(self) -> String {
        match self {
            Format::Wav16 => "WAV 16-bit".into(),
            Format::Wav24 => "WAV 24-bit".into(),
            Format::Wav32 => "WAV 32-bit float".into(),
            Format::Mp3(k) => format!("MP3 {k} kbps"),
        }
    }
    pub fn ext(self) -> &'static str {
        if matches!(self, Format::Mp3(_)) { "mp3" } else { "wav" }
    }
}

pub fn save_audio(path: &Path, audio: &[Vec<f32>; 2], sr: u32, f: Format) -> Res<()> {
    std::fs::write(path, encode_audio(audio, sr, f)?).map_err(s("Cannot write file"))
}
fn encode_mp3(l: &[f32], r: &[f32], sr: u32, kbps: u32) -> Res<Vec<u8>> {
    use mp3lame_encoder::{Bitrate, Builder, DualPcm, FlushNoGap, Quality};
    let rate = match kbps {
        128 => Bitrate::Kbps128,
        192 => Bitrate::Kbps192,
        _ => Bitrate::Kbps320,
    };
    let e = |e| format!("MP3 encoder: {e:?}");
    let mut enc = Builder::new()
        .ok_or("MP3 encoder is unavailable")?
        .with_num_channels(2).map_err(e)?
        .with_sample_rate(sr).map_err(e)?
        .with_brate(rate).map_err(e)?
        .with_quality(Quality::Best).map_err(e)?
        .build().map_err(e)?;
    let mut out = Vec::new();
    for (l, r) in l.chunks(1 << 16).zip(r.chunks(1 << 16)) {
        out.reserve(mp3lame_encoder::max_required_buffer_size(l.len()));
        enc.encode_to_vec(DualPcm { left: l, right: r }, &mut out).map_err(|e| format!("MP3 encoder: {e:?}"))?;
    }
    out.reserve(7200);
    enc.flush_to_vec::<FlushNoGap>(&mut out).map_err(|e| format!("MP3 encoder: {e:?}"))?;
    Ok(out)
}
pub fn encode_audio([l, r]: &[Vec<f32>; 2], sr: u32, f: Format) -> Res<Vec<u8>> {
    if let Format::Mp3(kbps) = f {
        return encode_mp3(l, r, sr, kbps);
    }
    let (bits, fmt) = match f {
        Format::Wav16 => (16, hound::SampleFormat::Int),
        Format::Wav24 => (24, hound::SampleFormat::Int),
        _ => (32, hound::SampleFormat::Float),
    };
    let spec = hound::WavSpec { channels: 2, sample_rate: sr, bits_per_sample: bits, sample_format: fmt };
    let mut out = Cursor::new(vec![]);
    let mut w = hound::WavWriter::new(&mut out, spec).map_err(s("Cannot write file"))?;
    let mut rng = crate::dsp::Rng::new(77);
    let max = ((1i64 << (bits - 1)) - 1) as f32;
    for (l, r) in l.iter().zip(r) {
        for &x in [l, r] {
            if f == Format::Wav32 {
                w.write_sample(x)
            } else {
                // Triangular dither hides 16-bit rounding.
                let d = if f == Format::Wav16 { (rng.next() + rng.next()) * 0.5 } else { 0.0 };
                w.write_sample((x.clamp(-1.0, 1.0) * max + d).round().clamp(-max, max) as i32)
            }
            .map_err(s("Cannot write file"))?;
        }
    }
    w.finalize().map_err(s("Cannot write file"))?;
    Ok(out.into_inner())
}

pub fn load_font(path: &str) -> Res<Arc<rustysynth::SoundFont>> {
    parse_font(BufReader::new(File::open(path).map_err(s("Cannot open SoundFont"))?))
}
pub fn parse_font(mut f: impl Read) -> Res<Arc<rustysynth::SoundFont>> {
    rustysynth::SoundFont::new(&mut f).map(Arc::new).map_err(|e| format!("Not a usable SoundFont: {e:?}"))
}

// ---------------------------------------------------------------------- MIDI

/// Adds one instrument track per part. Returns how many tracks were added.
/// Tempo and meter are taken from the file only when `set_tempo` is given.
pub fn import_midi(p: &mut Project, bytes: &[u8], name: &str, at: f64, set_tempo: bool) -> Res<usize> {
    use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
    let smf = Smf::parse(bytes).map_err(s("Not a valid MIDI file"))?;
    let tpb = match smf.header.timing {
        Timing::Metrical(t) => t.as_int().max(1) as f64,
        Timing::Timecode(fps, sub) => fps.as_f32() as f64 * sub as f64 * 60.0 / p.bpm,
    };
    #[derive(Default)]
    struct Part {
        notes: Vec<(u8, f32, f64, f64)>,
        program: u8,
    }
    // Keyed by (track, channel), so single-track files are split by channel as well.
    let mut parts: BTreeMap<(usize, u8), Part> = BTreeMap::new();
    let mut names: BTreeMap<usize, String> = BTreeMap::new();
    let (mut tempo, mut sig) = (None, None);
    for (ti, track) in smf.tracks.iter().enumerate() {
        let mut tick = 0u64;
        let mut open: BTreeMap<(u8, u8), Vec<(f64, f32)>> = BTreeMap::new();
        for ev in track {
            tick += ev.delta.as_int() as u64;
            let beat = tick as f64 / tpb;
            match ev.kind {
                TrackEventKind::Midi { channel, message } => {
                    let ch = channel.as_int();
                    let part = parts.entry((ti, ch)).or_default();
                    let mut close = |key: u8| {
                        if let Some(v) = open.get_mut(&(ch, key))
                            && !v.is_empty()
                        {
                            let (start, vel) = v.remove(0);
                            part.notes.push((key, vel, start, (beat - start).max(0.02)));
                        }
                    };
                    match message {
                        MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                            open.entry((ch, key.as_int())).or_default().push((beat, vel.as_int() as f32 / 127.0));
                        }
                        MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => close(key.as_int()),
                        MidiMessage::ProgramChange { program } if part.notes.is_empty() => part.program = program.as_int(),
                        _ => {}
                    }
                }
                TrackEventKind::Meta(MetaMessage::Tempo(t)) if tempo.is_none() => tempo = Some(60e6 / t.as_int().max(1) as f64),
                TrackEventKind::Meta(MetaMessage::TimeSignature(n, d, ..)) if sig.is_none() => sig = Some((n as u32, 1u32 << d.min(4))),
                TrackEventKind::Meta(MetaMessage::TrackName(n)) => {
                    names.entry(ti).or_insert_with(|| String::from_utf8_lossy(n).trim().to_string());
                }
                _ => {}
            }
        }
    }
    parts.retain(|_, part| !part.notes.is_empty());
    if parts.is_empty() {
        return Err("The MIDI file contains no notes".into());
    }
    if set_tempo {
        p.bpm = tempo.unwrap_or(120.0).clamp(20.0, 400.0);
        p.sig = sig.unwrap_or((4, 4));
        p.sig.0 = p.sig.0.clamp(1, 32);
    }
    let count = parts.len();
    for ((ti, ch), part) in parts {
        let drums = ch == 9;
        let label = names.get(&ti).filter(|n| !n.is_empty()).cloned();
        let label = label.unwrap_or_else(|| if drums { "Drums".into() } else { format!("{name} {}", ch + 1) });
        let i = p.add_track(TrackKind::Instrument, &label);
        p.tracks[i].inst = if drums { Instrument::new(InstKind::Drums) } else { Instrument::synth(gm_preset(part.program)) };
        if !drums {
            p.tracks[i].inst.preset = part.program as i32;
            p.tracks[i].vol_db = -6.0;
        }
        let end = part.notes.iter().map(|n| n.2 + n.3).fold(0.0, f64::max);
        let len = (end / p.bar()).ceil().max(1.0) * p.bar();
        let mut c = p.midi_clip(&label, at, len);
        let notes = part.notes.into_iter().map(|(pitch, vel, start, len)| Note { id: p.new_id(), pitch, vel, start, len }).collect();
        c.kind = ClipKind::Midi { len, notes };
        p.tracks[i].clips.push(c);
    }
    Ok(count)
}

/// Closest built-in sound for a General MIDI program.
fn gm_preset(program: u8) -> &'static str {
    match program {
        0..=15 => "Electric Keys",
        16..=23 => "Organ",
        24..=31 | 45..=46 | 104..=111 => "Pluck",
        32..=39 => "Deep Bass",
        40..=55 => "Strings",
        80 => "Chip Square",
        56..=87 => "Super Saw Lead",
        88..=103 => "Warm Pad",
        _ => "Electric Keys",
    }
}

pub fn export_midi(p: &Project) -> Res<Vec<u8>> {
    use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind, num::*};
    const TPB: f64 = 480.0;
    let meta = |delta: u32, m| TrackEvent { delta: u28::new(delta), kind: TrackEventKind::Meta(m) };
    let mut tracks = vec![vec![
        meta(0, MetaMessage::Tempo(u24::new((60e6 / p.bpm).round() as u32))),
        meta(0, MetaMessage::TimeSignature(p.sig.0 as u8, p.sig.1.trailing_zeros() as u8, 24, 8)),
        meta(0, MetaMessage::EndOfTrack),
    ]];
    let mut next = 0u8;
    for t in p.tracks.iter().filter(|t| t.kind == TrackKind::Instrument) {
        let ch = if t.inst.kind == InstKind::Drums {
            9
        } else {
            next = (next + 1) % 15;
            let c = (next + 14) % 15;
            if c >= 9 { c + 1 } else { c }
        };
        // (tick, note off first, pitch, velocity)
        let mut ev: Vec<(u32, bool, u8, u8)> = vec![];
        for c in t.clips.iter().filter(|c| !c.muted) {
            let len = c.len_beats(p.bpm);
            for n in c.notes().iter().filter(|n| n.start >= 0.0 && n.start < len) {
                let a = ((c.start + n.start) * TPB).round() as u32;
                let b = ((c.start + (n.start + n.len).min(len)) * TPB).round() as u32;
                ev.push((a, true, n.pitch, (n.vel * 127.0).round().clamp(1.0, 127.0) as u8));
                ev.push((b.max(a + 1), false, n.pitch, 0));
            }
        }
        ev.sort();
        let mut out = vec![meta(0, MetaMessage::TrackName(t.name.as_bytes()))];
        let mut last = 0;
        for (tick, on, key, vel) in ev {
            let (key, vel) = (u7::new(key), u7::new(vel));
            let message = if on { MidiMessage::NoteOn { key, vel } } else { MidiMessage::NoteOff { key, vel } };
            out.push(TrackEvent { delta: u28::new(tick - last), kind: TrackEventKind::Midi { channel: u4::new(ch), message } });
            last = tick;
        }
        out.push(meta(0, MetaMessage::EndOfTrack));
        tracks.push(out);
    }
    if tracks.len() == 1 {
        return Err("There are no instrument tracks to export".into());
    }
    let smf = Smf { header: Header::new(Format::Parallel, Timing::Metrical(u15::new(TPB as u16))), tracks };
    let mut out = vec![];
    smf.write_std(&mut out).map_err(s("Cannot write MIDI"))?;
    Ok(out)
}

// ------------------------------------------------------------------- project

const MAGIC: &[u8; 8] = b"HEXAMUS1";

#[derive(Serialize, Deserialize)]
struct SourceHead {
    id: Id,
    name: String,
    sr: u32,
    channels: usize,
    frames: usize,
}
#[derive(Serialize, Deserialize)]
struct Head<P> {
    project: P,
    sources: Vec<SourceHead>,
}

/// One self-contained file: header, JSON, then the audio as 32-bit float.
fn write_project(w: &mut impl Write, p: &Project) -> std::io::Result<()> {
    let used = p.used_sources();
    let sources: Vec<(&Id, &Source)> = p.sources.iter().filter(|s| used.contains(s.0)).collect();
    let head = Head {
        project: p,
        sources: sources.iter().map(|(id, s)| SourceHead { id: **id, name: s.0.name.clone(), sr: s.0.sr, channels: s.0.ch.len(), frames: s.0.frames() }).collect(),
    };
    let json = serde_json::to_vec(&head)?;
    w.write_all(MAGIC)?;
    w.write_all(&(json.len() as u64).to_le_bytes())?;
    w.write_all(&json)?;
    for (_, s) in &sources {
        for x in s.0.ch.iter().flatten() {
            w.write_all(&x.to_le_bytes())?;
        }
    }
    Ok(())
}
pub fn project_bytes(p: &Project) -> Res<Vec<u8>> {
    let mut v = vec![];
    write_project(&mut v, p).map_err(s("Cannot save"))?;
    Ok(v)
}
/// Written beside the target and renamed, so a crash cannot damage an existing file.
pub fn save_project(path: &Path, p: &Project) -> Res<()> {
    let tmp = path.with_extension("hexa.tmp");
    let write = || -> std::io::Result<()> {
        let mut w = BufWriter::with_capacity(1 << 20, File::create(&tmp)?);
        write_project(&mut w, p)?;
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Cannot save: {e}")
    })
}

pub fn load_project(path: &Path) -> Res<Project> {
    let file = File::open(path).map_err(s("Cannot open project"))?;
    let len = file.metadata().map_err(s("Cannot open project"))?.len();
    read_project(BufReader::with_capacity(1 << 20, file), len)
}
pub fn parse_project(b: &[u8]) -> Res<Project> {
    read_project(b, b.len() as u64)
}
fn read_project(mut r: impl Read, mut left: u64) -> Res<Project> {
    let bad = || "This is not a HexaMusic project, or it is damaged".to_string();
    let mut b = [0u8; 16];
    r.read_exact(&mut b).map_err(|_| bad())?;
    left -= 16;
    let len = u64::from_le_bytes(b[8..].try_into().unwrap());
    if &b[..8] != MAGIC || len > left {
        return Err(bad());
    }
    left -= len;
    let mut json = vec![0; len as usize];
    r.read_exact(&mut json).map_err(|_| bad())?;
    let head: Head<Project> = serde_json::from_slice(&json).map_err(|e| format!("{} ({e})", bad()))?;
    let mut p = head.project;
    for h in head.sources {
        let bytes = (h.frames as u64).checked_mul(4).ok_or_else(bad)?;
        if !(1..=2).contains(&h.channels) || bytes.checked_mul(h.channels as u64).is_none_or(|b| b > left) {
            return Err(bad());
        }
        left -= bytes * h.channels as u64;
        let mut ch = vec![];
        for _ in 0..h.channels {
            let mut raw = vec![0u8; bytes as usize];
            r.read_exact(&mut raw).map_err(|_| bad())?;
            ch.push(raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect());
        }
        p.sources.insert(h.id, Source(Arc::new(AudioData::new(h.name, h.sr, ch))));
    }
    p.sanitize();
    Ok(p)
}

// ------------------------------------------------------------------ settings

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub output: Option<String>,
    pub input: Option<String>,
    /// Frames; 0 lets the system decide.
    pub buffer: u32,
    /// MIDI inputs the user switched off.
    pub midi_off: Vec<String>,
    /// Added to the measured latency when placing recordings, in milliseconds.
    pub rec_offset_ms: f32,
    pub count_in: bool,
    pub animations: bool,
    pub recent: Vec<PathBuf>,
    /// Phones and browsers may end the program at any time, so it reopens where it was.
    pub session: Session,
}
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub path: Option<PathBuf>,
    /// The session copy is newer than the saved project.
    pub unsaved: bool,
    /// Set while reopening. Still set at the next start if that crashed.
    pub opening: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self { output: None, input: None, buffer: 0, midi_off: vec![], rec_offset_ms: 0.0, count_in: true, animations: true, recent: vec![], session: Session::default() }
    }
}

/// Set once at start on systems where the program is told where to keep its files.
pub static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
pub fn data_dir() -> PathBuf {
    DATA_DIR.get().cloned().unwrap_or_else(|| {
        let var = |v| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
        let dir = if cfg!(windows) {
            var("APPDATA")
        } else if cfg!(target_os = "macos") {
            var("HOME").map(|h| h.join("Library/Application Support"))
        } else {
            var("XDG_DATA_HOME").or_else(|| Some(var("HOME")?.join(".local/share")))
        };
        dir.unwrap_or_else(std::env::temp_dir).join("HexaMusic")
    })
}
impl Settings {
    pub fn remember(&mut self, p: &Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.to_path_buf());
        self.recent.truncate(8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hexamusic-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }
    fn tone() -> [Vec<f32>; 2] {
        let f = |hz: f32| (0..48000).map(|i| (i as f32 * hz * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect::<Vec<f32>>();
        [f(440.0), f(660.0)]
    }

    #[test]
    fn audio_round_trips() {
        for f in [Format::Wav16, Format::Wav24, Format::Wav32, Format::Mp3(320)] {
            let path = tmp(&format!("{f:?}.{}", f.ext()).replace(['(', ')'], ""));
            save_audio(&path, &tone(), 48000, f).unwrap();
            let a = load_audio(&path).unwrap();
            assert_eq!((a.sr, a.ch.len()), (48000, 2), "{f:?}");
            assert!((a.frames() as i32 - 48000).abs() < 3000, "{f:?} {}", a.frames());
            let ups = a.ch[0][12000..36000].windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as i32;
            assert!((ups - 220).abs() < 3, "{f:?} {ups}");
            if f != Format::Mp3(320) {
                assert!(a.ch[1].iter().zip(&tone()[1]).all(|(a, b)| (a - b).abs() < 1e-4), "{f:?}");
            }
        }
        std::fs::write(tmp("junk.wav"), b"not audio at all").unwrap();
        assert!(load_audio(&tmp("junk.wav")).is_err());
    }

    #[test]
    fn project_round_trips() {
        let mut p = crate::demo::song();
        let [l, r] = tone();
        let src = p.add_source(AudioData::new("tone", 48000, vec![l, r]));
        let c = p.audio_clip(src, 3.0);
        let i = p.add_track(TrackKind::Audio, "rec");
        p.tracks[i].clips.push(c);
        let path = tmp("p.hexamusic");
        save_project(&path, &p).unwrap();
        save_project(&path, &p).unwrap(); // replaces an existing file
        let q = load_project(&path).unwrap();
        assert!(q.tracks == p.tracks && q.master == p.master && q.bpm == p.bpm);
        assert_eq!(q.sources[&src].0.ch, p.sources[&src].0.ch);
        // Damage must be reported, never panic.
        let bytes = std::fs::read(&path).unwrap();
        for cut in [0, 5, 16, 200, bytes.len() / 2, bytes.len() - 1] {
            std::fs::write(tmp("cut.hexa"), &bytes[..cut]).unwrap();
            assert!(load_project(&tmp("cut.hexa")).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn midi_round_trips() {
        let p = crate::demo::song();
        let bytes = export_midi(&p).unwrap();
        let mut q = Project::new();
        let n = import_midi(&mut q, &bytes, "x", 0.0, true).unwrap();
        assert_eq!(n, p.tracks.iter().filter(|t| t.kind == TrackKind::Instrument).count());
        assert!((q.bpm - p.bpm).abs() < 0.01);
        let flat = |p: &Project| {
            let mut v: Vec<(u8, i64, i64)> = p
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .flat_map(|c| c.notes().iter().map(move |n| (n.pitch, ((c.start + n.start) * 480.0).round() as i64, (n.len * 480.0).round() as i64)))
                .collect();
            v.sort();
            v
        };
        assert_eq!(flat(&p), flat(&q));
        assert!(import_midi(&mut q, b"MThd garbage", "x", 0.0, true).is_err());
    }
}
