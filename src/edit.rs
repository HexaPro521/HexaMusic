//! Editing operations on audio and notes, independent of the UI.

use crate::model::{AudioData, Note, db_to_gain};

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum AudioOp {
    Normalize,
    Reverse,
    FadeIn,
    FadeOut,
    Silence,
    Gain(f32),
    /// Remove the range and close the gap.
    Cut,
    /// Keep only the range.
    Crop,
    /// New duration as a multiple of the old, same pitch.
    Stretch(f64),
    /// Semitones, same duration.
    Pitch(f32),
}

impl AudioOp {
    pub fn changes_length(self) -> bool {
        matches!(self, AudioOp::Cut | AudioOp::Crop | AudioOp::Stretch(_))
    }
}

/// Apply `op` to a range of seconds and return the new recording.
pub fn apply(a: &AudioData, op: AudioOp, from: f64, to: f64) -> AudioData {
    let n = a.frames();
    let i = ((from * a.sr as f64).round().max(0.0) as usize).min(n);
    let j = ((to * a.sr as f64).round().max(0.0) as usize).clamp(i, n);
    let len = (j - i).max(1) as f32;
    let mut ch = a.ch.clone();
    match op {
        AudioOp::Normalize => {
            let peak = ch.iter().flat_map(|c| &c[i..j]).fold(0.0f32, |p, s| p.max(s.abs()));
            if peak > 1e-6 {
                let g = db_to_gain(-0.3) / peak;
                ch.iter_mut().for_each(|c| c[i..j].iter_mut().for_each(|s| *s *= g));
            }
        }
        AudioOp::Reverse => ch.iter_mut().for_each(|c| c[i..j].reverse()),
        AudioOp::FadeIn => ch.iter_mut().for_each(|c| c[i..j].iter_mut().enumerate().for_each(|(k, s)| *s *= k as f32 / len)),
        AudioOp::FadeOut => ch.iter_mut().for_each(|c| c[i..j].iter_mut().enumerate().for_each(|(k, s)| *s *= 1.0 - k as f32 / len)),
        AudioOp::Silence => ch.iter_mut().for_each(|c| c[i..j].fill(0.0)),
        AudioOp::Gain(db) => ch.iter_mut().for_each(|c| c[i..j].iter_mut().for_each(|s| *s *= db_to_gain(db))),
        AudioOp::Cut => ch.iter_mut().for_each(|c| drop(c.drain(i..j))),
        AudioOp::Crop => ch.iter_mut().for_each(|c| *c = c[i..j].to_vec()),
        AudioOp::Stretch(k) => {
            let part: Vec<Vec<f32>> = ch.iter().map(|c| c[i..j].to_vec()).collect();
            for (c, s) in ch.iter_mut().zip(stretch(&part, k, a.sr)) {
                c.splice(i..j, s);
            }
        }
        AudioOp::Pitch(semi) => {
            let k = (semi as f64 / 12.0).exp2();
            let part: Vec<Vec<f32>> = ch.iter().map(|c| c[i..j].to_vec()).collect();
            for (c, s) in ch.iter_mut().zip(stretch(&part, k, a.sr)) {
                for (n, out) in c[i..j].iter_mut().enumerate() {
                    *out = crate::dsp::read(&s, n as f64 * k);
                }
            }
        }
    }
    AudioData::new(a.name.clone(), a.sr, ch)
}

/// WSOLA time stretch: overlap windows, each nudged to line up with the previous one.
/// All channels use the same nudge so the stereo image holds.
fn stretch(ch: &[Vec<f32>], k: f64, sr: u32) -> Vec<Vec<f32>> {
    let n = ch[0].len();
    let win = ((sr as usize / 20) & !1).max(64); // 50 ms
    let hop = win / 2;
    let seek = win as isize / 4;
    let out_len = (n as f64 * k).round() as usize;
    if n < win * 2 || out_len == 0 {
        // Too short for windows; plain resampling is all that makes sense.
        return ch.iter().map(|c| (0..out_len).map(|i| crate::dsp::read(c, i as f64 / k)).collect()).collect();
    }
    let mono: Vec<f32> = (0..n).map(|i| ch.iter().map(|c| c[i]).sum()).collect();
    let at = |i: isize| if i >= 0 && (i as usize) < n { mono[i as usize] } else { 0.0 };
    let window: Vec<f32> = (0..win).map(|i| 0.5 - 0.5 * (i as f32 / win as f32 * std::f32::consts::TAU).cos()).collect();
    let mut out = vec![vec![0.0f32; out_len + win]; ch.len()];
    let mut prev: isize = 0;
    let mut o = 0;
    while o < out_len {
        let ideal = (o as f64 / k) as isize;
        let mut pos = ideal;
        if o > 0 {
            // What would naturally follow the previous window.
            let next = prev + hop as isize;
            let score = |d: isize, step: usize| {
                let (mut xy, mut yy) = (0.0f32, 1e-9f32);
                for i in (0..hop).step_by(step) {
                    let (x, y) = (at(next + i as isize), at(ideal + d + i as isize));
                    xy += x * y;
                    yy += y * y;
                }
                xy / yy.sqrt()
            };
            let best = |r: &mut dyn Iterator<Item = isize>, step| r.map(|d| (score(d, step), d)).max_by(|a, b| a.0.total_cmp(&b.0)).map_or(0, |b| b.1);
            let rough = best(&mut (-seek..=seek).step_by(4), 4);
            pos = ideal + best(&mut (rough - 4..=rough + 4), 1);
        }
        for (c, out) in ch.iter().zip(&mut out) {
            for i in 0..win {
                let s = pos + i as isize;
                if s >= 0 && (s as usize) < n {
                    // The first window has nothing before it to overlap with.
                    let w = if o == 0 && i < hop { 1.0 } else { window[i] };
                    out[o + i] += c[s as usize] * w;
                }
            }
        }
        prev = pos;
        o += hop;
    }
    out.iter_mut().for_each(|c| c.truncate(out_len));
    out
}

pub fn quantize(notes: &mut [Note], sel: impl Fn(&Note) -> bool, grid: f64, strength: f64) {
    for n in notes.iter_mut().filter(|n| sel(n)) {
        n.start += ((n.start / grid).round() * grid - n.start) * strength;
    }
}

/// Every second step of the grid comes later, as in swing and shuffle: long, short, long, short.
pub fn swing(notes: &mut [Note], sel: impl Fn(&Note) -> bool, grid: f64) {
    for n in notes.iter_mut().filter(|n| sel(n)) {
        let step = (n.start / grid).round();
        // Notes that are not on the grid, or already swing, stay.
        if step.rem_euclid(2.0) == 1.0 && (n.start / grid - step).abs() < 0.1 {
            let late = (step + 1.0 / 3.0) * grid - n.start;
            n.start += late;
            n.len = (n.len - late).max(grid / 6.0);
        }
    }
}

/// Stretch each note to meet the next one that starts later.
pub fn legato(notes: &mut [Note], sel: impl Fn(&Note) -> bool) {
    let mut starts: Vec<f64> = notes.iter().filter(|n| sel(n)).map(|n| n.start).collect();
    starts.sort_by(f64::total_cmp);
    for n in notes.iter_mut().filter(|n| sel(n)) {
        let i = starts.partition_point(|s| *s <= n.start + 1e-6);
        if let Some(next) = starts.get(i) {
            n.len = next - n.start;
        }
    }
}

/// Plays the notes of each chord one after another, from the lowest up, for as long as the chord
/// lasted. The new notes have no id yet.
pub fn arpeggio(notes: &mut Vec<Note>, sel: impl Fn(&Note) -> bool, step: f64) -> Vec<Note> {
    let mut picked: Vec<Note> = notes.iter().filter(|n| sel(n)).copied().collect();
    picked.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    let mut made = vec![];
    let mut gone = vec![];
    for chord in picked.chunk_by(|a, b| (a.start - b.start).abs() < 1e-6).filter(|c| c.len() > 1) {
        let len = chord.iter().map(|n| n.len).fold(0.0, f64::max);
        gone.extend(chord.iter().map(|n| n.id));
        let count = ((len / step - 1e-6).ceil() as usize).max(1);
        made.extend((0..count).map(|i| {
            let at = i as f64 * step;
            Note { id: 0, start: chord[0].start + at, len: step.min(len - at), ..chord[i % chord.len()] }
        }));
    }
    notes.retain(|n| !gone.contains(&n.id));
    made
}

/// The three notes on a step (from 0) of a scale of seven notes, within an octave of its root.
fn triad(step: usize, root: usize, scale: &[u8]) -> [u8; 3] {
    [0, 2, 4].map(|k| ((root + scale[(step + k) % 7] as usize) % 12) as u8)
}
/// The name of a chord on a step of a scale, such as "Am".
pub fn chord_name(step: usize, root: usize, scale: &[u8], names: &[&str; 12]) -> String {
    let [a, b, c] = triad(step, root, scale).map(|p| p as usize);
    let kind = match ((b + 12 - a) % 12, (c + 12 - a) % 12) { (3, 7) => "m", (3, 6) => "dim", (4, 8) => "aug", _ => "" };
    format!("{}{kind}", names[a])
}
/// The pitches for each step: a low note, and three in the middle that move as little as possible
/// from one chord to the next.
pub fn progression(steps: &[usize], root: usize, scale: &[u8]) -> Vec<[u8; 4]> {
    let mut last: Option<[u8; 3]> = None;
    steps.iter().map(|s| {
        let t = triad(*s, root, scale);
        // The three ways to stack the chord, from every place around the middle C.
        let ways = (52..=67u8).filter_map(|low| {
            let k = t.iter().position(|p| *p == low % 12)?;
            let up = |from: u8, pc: u8| from + (pc + 12 - from % 12) % 12;
            let b = up(low, t[(k + 1) % 3]);
            Some([low, b, up(b, t[(k + 2) % 3])])
        });
        let far = |w: &[u8; 3]| match last {
            Some(l) => w.iter().zip(l).map(|(a, b)| a.abs_diff(b) as u32).sum::<u32>(),
            // The first one stands on its own root.
            None => w[0].abs_diff(60) as u32 + if w[0] % 12 == t[0] { 0 } else { 100 },
        };
        let w = ways.min_by_key(far).unwrap();
        last = Some(w);
        [36 + (t[0] + 8) % 12 + 4, w[0], w[1], w[2]]
    }).collect()
}

pub fn humanize(notes: &mut [Note], sel: impl Fn(&Note) -> bool, seed: u32) {
    let mut r = crate::dsp::Rng::new(seed.wrapping_mul(2654435761));
    for n in notes.iter_mut().filter(|n| sel(n)) {
        n.start = (n.start + r.next() as f64 * 0.02).max(0.0);
        n.vel = (n.vel + r.next() * 0.08).clamp(0.05, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chords_follow_each_other() {
        const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        let (major, harmonic) = ([0, 2, 4, 5, 7, 9, 11], [0, 2, 3, 5, 7, 8, 11]);
        let name = |s, r, k: &[u8]| chord_name(s, r, k, &NAMES);
        assert_eq!([0, 4, 5, 3, 6].map(|s| name(s, 0, &major)), ["C", "G", "Am", "F", "Bdim"]);
        assert_eq!([0, 4].map(|s| name(s, 9, &harmonic)), ["Am", "E"]);
        let p = progression(&[0, 4, 5, 3], 0, &major);
        assert_eq!(p[0][1..], [60, 64, 67]);
        for root in 0..12 {
            let all = progression(&[0, 1, 2, 3, 4, 5, 6, 0], root, &major);
            for (i, c) in all.iter().enumerate() {
                assert!((40..52).contains(&c[0]) && c[0] < c[1] && c[1] < c[2] && c[2] < c[3] && c[3] < 84, "{c:?}");
                let mut have = [c[1] % 12, c[2] % 12, c[3] % 12];
                let mut want = triad(i % 7, root, &major);
                have.sort();
                want.sort();
                assert_eq!(have, want);
                assert_eq!(c[0] % 12, triad(i % 7, root, &major)[0]);
            }
            // No voice jumps.
            assert!(all.windows(2).all(|w| (1..4).all(|k| w[0][k].abs_diff(w[1][k]) <= 5)), "{all:?}");
        }
    }

    fn tone(hz: f32, n: usize) -> AudioData {
        AudioData::new("t", 48000, vec![(0..n).map(|i| (i as f32 * hz * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect(); 2])
    }
    fn hz(a: &AudioData) -> f32 {
        let c = &a.ch[0][4800..a.frames() - 4800];
        let ups = c.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        ups as f32 * 48000.0 / c.len() as f32
    }

    #[test]
    fn stretch_keeps_pitch() {
        for k in [0.6, 1.5, 2.0] {
            let a = apply(&tone(440.0, 96000), AudioOp::Stretch(k), 0.0, 2.0);
            assert_eq!(a.frames(), (96000.0 * k) as usize);
            assert!((hz(&a) - 440.0).abs() < 5.0, "x{k}: {}", hz(&a));
            let mid = &a.ch[0][9600..a.frames() - 9600];
            let rms = (mid.iter().map(|x| x * x).sum::<f32>() / mid.len() as f32).sqrt();
            assert!((rms - 0.3536).abs() < 0.03, "x{k}: level {rms}");
        }
    }
    #[test]
    fn pitch_keeps_length() {
        let a = apply(&tone(440.0, 96000), AudioOp::Pitch(12.0), 0.0, 2.0);
        assert_eq!(a.frames(), 96000);
        assert!((hz(&a) - 880.0).abs() < 8.0, "{}", hz(&a));
    }
    #[test]
    fn ranges() {
        let a = AudioData::new("r", 10, vec![(0..100).map(|i| i as f32 / 200.0).collect()]);
        assert_eq!(apply(&a, AudioOp::Cut, 1.0, 3.0).ch[0][10], 30.0 / 200.0);
        assert_eq!(apply(&a, AudioOp::Crop, 1.0, 3.0).frames(), 20);
        assert_eq!(apply(&a, AudioOp::Reverse, 0.0, 10.0).ch[0][0], 99.0 / 200.0);
        assert_eq!(apply(&a, AudioOp::Silence, 9.0, 99.0).ch[0][95], 0.0);
        let n = apply(&a, AudioOp::Normalize, 0.0, 10.0);
        assert!((n.ch[0][99] - db_to_gain(-0.3)).abs() < 1e-5);
        assert_eq!(apply(&a, AudioOp::Crop, 3.0, 3.0).frames(), 0);
    }
    #[test]
    fn arpeggios() {
        let n = |id, pitch, start, len| Note { id, pitch, vel: 0.5, start, len };
        let mut v = vec![n(1, 67, 1.0, 1.1), n(2, 60, 1.0, 1.1), n(3, 64, 1.0, 1.1), n(4, 50, 3.0, 1.0)];
        let made = arpeggio(&mut v, |_| true, 0.25);
        // A single note is no chord.
        assert_eq!(v.iter().map(|n| n.id).collect::<Vec<_>>(), [4]);
        assert_eq!(made.iter().map(|n| n.pitch).collect::<Vec<_>>(), [60, 64, 67, 60, 64]);
        assert_eq!((made[2].start, made[2].len), (1.5, 0.25));
        assert!((made[4].start + made[4].len - 2.1).abs() < 1e-9);
    }
    #[test]
    fn note_tools() {
        let n = |start, len| Note { id: 0, pitch: 60, vel: 0.5, start, len };
        let mut v = vec![n(0.1, 0.2), n(1.05, 0.2), n(1.05, 0.3)];
        quantize(&mut v, |_| true, 0.25, 1.0);
        assert_eq!((v[0].start, v[1].start), (0.0, 1.0));
        let mut w = vec![n(0.0, 0.5), n(0.5, 0.5), n(1.0, 0.5), n(1.5, 0.5), n(1.7, 0.1)];
        swing(&mut w, |_| true, 0.5);
        let once = w.clone();
        swing(&mut w, |_| true, 0.5);
        assert_eq!(w, once);
        for (a, (start, len)) in w.iter().zip([(0.0, 0.5), (2.0 / 3.0, 1.0 / 3.0), (1.0, 0.5), (5.0 / 3.0, 1.0 / 3.0), (1.7, 0.1)]) {
            assert!((a.start - start).abs() < 1e-9 && (a.len - len).abs() < 1e-9, "{a:?}");
        }
        legato(&mut v, |_| true);
        assert_eq!((v[0].len, v[1].len), (1.0, 0.2));
    }
}
