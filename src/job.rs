//! Slow work as plain data, so it can run on a thread or in a browser worker.

use crate::edit::AudioOp;
use crate::engine::Fonts;
use crate::io::{self, FileIn, Format, Res};
use crate::model::*;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Serialize, Deserialize)]
pub struct ExportOpts {
    pub format: Format,
    pub rate: u32,
    pub loop_only: bool,
    pub normalize: bool,
    pub stems: bool,
}

pub enum Task {
    Decode(FileIn),
    Edit { audio: Arc<AudioData>, op: AudioOp, from: f64, to: f64 },
    /// Writes to `target` (a folder for stems), or returns the finished file when there is none.
    Render { project: Box<Project>, fonts: Fonts, opts: ExportOpts, name: String, target: Option<PathBuf> },
}
pub enum Out {
    Audio(AudioData),
    File(String, Vec<u8>),
    Message(String),
}

impl Task {
    /// `progress` gets 0..1 and returns false to cancel.
    pub fn run(self, progress: &mut dyn FnMut(f32) -> bool) -> Res<Out> {
        match self {
            Task::Decode(f) => io::decode(&f).map(Out::Audio),
            Task::Edit { audio, op, from, to } => Ok(Out::Audio(crate::edit::apply(&audio, op, from, to))),
            Task::Render { project, fonts, opts, name, target } => render(*project, &fonts, &opts, name, target, progress),
        }
    }
}

fn render(p: Project, fonts: &Fonts, o: &ExportOpts, name: String, target: Option<PathBuf>, progress: &mut dyn FnMut(f32) -> bool) -> Res<Out> {
    let range = if o.loop_only { p.loop_range } else { (0.0, p.end()) };
    let tail = if o.loop_only { 0.0 } else { 10.0 };
    // Each stem is the full mix with one track soloed, so effects and sends are included.
    let mut passes = vec![];
    if o.stems {
        for (n, t) in p.tracks.iter().filter(|t| t.kind != TrackKind::Bus && !t.clips.is_empty()).enumerate() {
            let mut q = p.clone();
            q.tracks.iter_mut().for_each(|o| {
                o.solo = o.id == t.id;
                o.mute &= o.kind == TrackKind::Bus;
            });
            let clean: String = t.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
            passes.push((q, format!("{:02} {}.{}", n + 1, clean.trim(), o.format.ext())));
        }
    } else {
        passes.push((p, format!("{name}.{}", o.format.ext())));
    }
    let n = passes.len();
    let mut files = vec![];
    for (i, (q, file)) in passes.into_iter().enumerate() {
        let step = |x: f32| progress((i as f32 + x) / n as f32);
        let Some(mut out) = crate::engine::render_offline(&q, fonts, o.rate, range, tail, step) else {
            return Ok(Out::Message("Export cancelled".into()));
        };
        if o.normalize {
            let peak = out.iter().flatten().fold(0.0f32, |a, s| a.max(s.abs()));
            let g = if peak > 1e-6 { db_to_gain(-0.3) / peak } else { 1.0 };
            out.iter_mut().flatten().for_each(|s| *s *= g);
        }
        let bytes = io::encode_audio(&out, o.rate, o.format)?;
        match &target {
            Some(t) => std::fs::write(if o.stems { t.join(&file) } else { t.clone() }, bytes).map_err(|e| format!("Cannot write file: {e}"))?,
            None => files.push((file, bytes)),
        }
    }
    Ok(match (target, files.len()) {
        (Some(_), _) => Out::Message(if n > 1 { format!("Exported {n} stems") } else { "Export finished".into() }),
        (None, 1) if !o.stems => files.remove(0).into(),
        _ => Out::File(format!("{name} stems.zip"), zip(&files)),
    })
}
impl From<(String, Vec<u8>)> for Out {
    fn from(f: (String, Vec<u8>)) -> Self {
        Out::File(f.0, f.1)
    }
}

/// An uncompressed zip archive.
pub fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let crc = |d: &[u8]| {
        let table: [u32; 256] = std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }));
        !d.iter().fold(!0u32, |c, b| table[((c ^ *b as u32) & 255) as usize] ^ (c >> 8))
    };
    let (mut out, mut dir) = (vec![], vec![]);
    for (name, data) in files {
        let at = out.len() as u32;
        // Version 2.0, UTF-8 names, stored, 1 January 2026.
        let mut common = vec![20, 0, 0, 8, 0, 0, 0, 0, 0x21, 0x5C];
        common.extend(crc(data).to_le_bytes());
        common.extend((data.len() as u32).to_le_bytes());
        common.extend((data.len() as u32).to_le_bytes());
        common.extend((name.len() as u16).to_le_bytes());
        common.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(name.as_bytes());
        out.extend(data);
        dir.extend(b"PK\x01\x02\x14\x00");
        dir.extend(&common);
        dir.extend([0; 10]);
        dir.extend(at.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let (at, n) = (out.len() as u32, files.len() as u16);
    out.extend(&dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

// ------------------------------------------------ crossing to a browser worker

pub fn floats_to_bytes(ch: &[Vec<f32>]) -> Vec<u8> {
    ch.iter().flatten().flat_map(|x| x.to_le_bytes()).collect()
}
pub fn bytes_to_floats(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}
fn split(all: Vec<f32>, channels: usize) -> Vec<Vec<f32>> {
    let n = all.len() / channels.max(1);
    all.chunks_exact(n.max(1)).take(channels).map(<[f32]>::to_vec).collect()
}
/// JSON length, JSON, then raw bytes.
fn pack(head: &impl Serialize, data: &[u8]) -> Vec<u8> {
    let j = serde_json::to_vec(head).unwrap_or_default();
    let mut v = Vec::with_capacity(4 + j.len() + data.len());
    v.extend((j.len() as u32).to_le_bytes());
    v.extend(j);
    v.extend(data);
    v
}
fn unpack<T: DeserializeOwned>(b: &[u8]) -> Res<(T, &[u8])> {
    let bad = || "The background worker sent something unreadable".to_string();
    let (n, rest) = b.split_first_chunk::<4>().ok_or_else(bad)?;
    let (j, data) = rest.split_at_checked(u32::from_le_bytes(*n) as usize).ok_or_else(bad)?;
    Ok((serde_json::from_slice(j).map_err(|_| bad())?, data))
}

#[derive(Serialize, Deserialize)]
enum TaskHead {
    Decode(String),
    Edit { name: String, sr: u32, channels: usize, op: AudioOp, from: f64, to: f64 },
    Render(ExportOpts, String),
}
#[derive(Serialize, Deserialize)]
enum OutHead {
    Audio { name: String, sr: u32, channels: usize },
    File(String),
    Message(String),
}

impl Task {
    /// Fonts are not included; the worker is given those separately.
    pub fn to_bytes(&self) -> Res<Vec<u8>> {
        Ok(match self {
            Task::Decode(f) => pack(&TaskHead::Decode(f.name.clone()), &f.bytes()?),
            Task::Edit { audio: a, op, from, to } => {
                pack(&TaskHead::Edit { name: a.name.clone(), sr: a.sr, channels: a.ch.len(), op: *op, from: *from, to: *to }, &floats_to_bytes(&a.ch))
            }
            Task::Render { project, opts, name, .. } => pack(&TaskHead::Render(opts.clone(), name.clone()), &io::project_bytes(project)?),
        })
    }
    pub fn from_bytes(b: &[u8], fonts: &Fonts) -> Res<Self> {
        let (head, data) = unpack(b)?;
        Ok(match head {
            TaskHead::Decode(name) => Task::Decode(FileIn::mem(name, data.to_vec())),
            TaskHead::Edit { name, sr, channels, op, from, to } => {
                Task::Edit { audio: Arc::new(AudioData::new(name, sr, split(bytes_to_floats(data), channels))), op, from, to }
            }
            TaskHead::Render(opts, name) => Task::Render { project: Box::new(io::parse_project(data)?), fonts: fonts.clone(), opts, name, target: None },
        })
    }
}
pub fn out_to_bytes(o: Res<Out>) -> Vec<u8> {
    let r: Res<(OutHead, Vec<u8>)> = o.map(|o| match o {
        Out::Audio(a) => (OutHead::Audio { name: a.name.clone(), sr: a.sr, channels: a.ch.len() }, floats_to_bytes(&a.ch)),
        Out::File(n, d) => (OutHead::File(n), d),
        Out::Message(m) => (OutHead::Message(m), vec![]),
    });
    match r {
        Ok((h, d)) => pack(&Ok::<_, String>(h), &d),
        Err(e) => pack(&Err::<OutHead, _>(e), &[]),
    }
}
pub fn out_from_bytes(b: &[u8]) -> Res<Out> {
    let (head, data) = unpack::<Res<OutHead>>(b)?;
    Ok(match head? {
        OutHead::Audio { name, sr, channels } => Out::Audio(AudioData::new(name, sr, split(bytes_to_floats(data), channels))),
        OutHead::File(n) => Out::File(n, data.to_vec()),
        OutHead::Message(m) => Out::Message(m),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through_wire(t: Task) -> Res<Out> {
        let t = Task::from_bytes(&t.to_bytes()?, &Fonts::new())?;
        out_from_bytes(&out_to_bytes(t.run(&mut |_| true)))
    }

    #[test]
    fn tasks_survive_the_trip_to_a_worker() {
        let a = Arc::new(AudioData::new("x", 48000, vec![vec![0.1, 0.2, 0.3], vec![-0.1, -0.2, -0.3]]));
        let Ok(Out::Audio(b)) = through_wire(Task::Edit { audio: a, op: AudioOp::Reverse, from: 0.0, to: 1.0 }) else { panic!() };
        assert_eq!((b.name.as_str(), b.ch), ("x", vec![vec![0.3, 0.2, 0.1], vec![-0.3, -0.2, -0.1]]));
        let Err(e) = through_wire(Task::Decode(FileIn::mem("a.wav", b"junk".to_vec()))) else { panic!() };
        assert!(e.contains("supported"), "{e}");

        let mut p = crate::demo::song();
        p.loop_range = (0.0, 2.0);
        let opts = ExportOpts { format: Format::Wav16, rate: 44100, loop_only: true, normalize: false, stems: true };
        let stems = p.tracks.iter().filter(|t| t.kind != TrackKind::Bus && !t.clips.is_empty()).count();
        let direct = Task::Render { project: Box::new(p.clone()), fonts: Fonts::new(), opts: opts.clone(), name: "s".into(), target: None };
        let wired = Task::Render { project: Box::new(p), fonts: Fonts::new(), opts, name: "s".into(), target: None };
        let (Ok(Out::File(n, a)), Ok(Out::File(_, b))) = (direct.run(&mut |_| true), through_wire(wired)) else { panic!() };
        assert!(n == "s stems.zip" && a == b, "the worker must render the same bytes");
        assert_eq!(a[a.len() - 12] as usize, stems);
        if let Some(d) = std::env::var_os("HEXA_ZIP") {
            std::fs::write(d, a).unwrap();
        }
    }
}
