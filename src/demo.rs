//! A short original tune that shows what the program can do.

use crate::model::*;
use crate::params::{FxKind, InstKind};

pub fn song() -> Project {
    let mut p = Project::new();
    p.bpm = 112.0;
    p.loop_range = (0.0, 32.0);
    let add = |p: &mut Project, name: &str, inst: Instrument, vol: f32| {
        let i = p.add_track(TrackKind::Instrument, name);
        p.tracks[i].inst = inst;
        p.tracks[i].vol_db = vol;
        i
    };
    let drums = add(&mut p, "Drums", Instrument::new(InstKind::Drums), -3.0);
    let bass = add(&mut p, "Bass", Instrument::synth("Deep Bass"), -6.0);
    let pad = add(&mut p, "Pad", Instrument::synth("Warm Pad"), -11.0);
    let pluck = add(&mut p, "Pluck", Instrument::synth("Pluck"), -9.0);
    let lead = add(&mut p, "Lead", Instrument::synth("Super Saw Lead"), -13.0);
    let verb = p.add_track(TrackKind::Bus, "Reverb");
    let bus = p.tracks[verb].id;
    p.add_fx(bus, FxKind::Reverb);
    p.tracks[verb].fx[0].params[5] = 1.0;
    p.tracks[verb].vol_db = -6.0;
    for (i, db) in [(drums, -22.0), (pad, -8.0), (pluck, -10.0), (lead, -9.0)] {
        p.tracks[i].sends.push((bus, db));
    }
    for i in [pluck, lead] {
        let id = p.tracks[i].id;
        p.add_fx(id, FxKind::Delay);
    }

    let clip = |p: &mut Project, t: usize, name: &str, start: f64, len: f64, notes: &[(u8, f32, f64, f64)]| {
        let mut c = p.midi_clip(name, start, len);
        let v = notes.iter().map(|&(pitch, vel, start, len)| Note { id: p.new_id(), pitch, vel, start, len }).collect();
        c.kind = ClipKind::Midi { len, notes: v };
        p.tracks[t].clips.push(c);
    };

    // A minor: Am F C G
    let roots = [57u8, 53, 48, 55];
    let chords: [[u8; 3]; 4] = [[57, 60, 64], [57, 60, 65], [55, 60, 64], [55, 59, 62]];
    for sec in 0..2 {
        let at = sec as f64 * 16.0;
        let mut d = vec![];
        for bar in 0..4 {
            let b = bar as f64 * 4.0;
            for k in [0.0, 1.5, 2.5] {
                d.push((36, 0.95, b + k, 0.25));
            }
            d.push((38, 0.9, b + 1.0, 0.25));
            d.push((38, 0.9, b + 3.0, 0.25));
            for h in 0..8 {
                let open = h == 7 && bar % 2 == 1;
                d.push((if open { 46 } else { 42 }, if h % 2 == 0 { 0.7 } else { 0.45 }, b + h as f64 * 0.5, 0.2));
            }
        }
        d.push((49, 0.6, 0.0, 1.0));
        if sec == 1 {
            d.extend([(47, 0.7, 15.0, 0.2), (45, 0.75, 15.25, 0.2), (43, 0.8, 15.5, 0.2), (41, 0.85, 15.75, 0.2)]);
        }
        clip(&mut p, drums, "Beat", at, 16.0, &d);
        let mut b = vec![];
        let mut c = vec![];
        let mut a = vec![];
        for bar in 0..4 {
            let t = bar as f64 * 4.0;
            for (k, l) in [(0.0, 1.0), (1.5, 0.75), (2.5, 0.5), (3.0, 0.9)] {
                b.push((roots[bar] - 12, 0.85, t + k, l));
            }
            for n in chords[bar] {
                c.push((n, 0.65, t, 3.95));
            }
            for s in 0..16 {
                let n = chords[bar][[0, 1, 2, 1][s % 4]] + if s % 8 >= 4 { 24 } else { 12 };
                a.push((n, if s % 4 == 0 { 0.8 } else { 0.55 }, t + s as f64 * 0.25, 0.2));
            }
        }
        clip(&mut p, bass, "Bass line", at, 16.0, &b);
        clip(&mut p, pad, "Chords", at, 16.0, &c);
        clip(&mut p, pluck, "Arpeggio", at, 16.0, &a);
    }
    let tune = [
        (76, 0.0, 1.5), (74, 1.5, 0.5), (72, 2.0, 1.0), (74, 3.0, 1.0), (72, 4.0, 1.5), (69, 5.5, 0.5), (69, 6.0, 2.0),
        (67, 8.0, 1.5), (69, 9.5, 0.5), (72, 10.0, 1.0), (76, 11.0, 1.0), (74, 12.0, 3.0), (71, 15.0, 1.0),
    ];
    let tune: Vec<_> = tune.iter().map(|&(n, s, l)| (n, 0.8, s, l * 0.95)).collect();
    clip(&mut p, lead, "Melody", 16.0, 16.0, &tune);
    // The arpeggio opens up over the first half.
    let cutoff = AutoTarget::Inst(9);
    let spec = &crate::params::SYNTH[9];
    p.tracks[pluck].lane_mut(cutoff).points = vec![(0.0, spec.to_norm(180.0)), (16.0, spec.to_norm(900.0)), (32.0, spec.to_norm(500.0))];
    p.tracks[pluck].auto_view = Some(cutoff);
    p
}

#[cfg(test)]
mod tests {
    #[test]
    fn demo_is_loud_enough_and_clean() {
        let p = super::song();
        let [l, r] = crate::engine::render_offline(&p, &Default::default(), 48000, (0.0, 32.0), 5.0, |_| true).unwrap();
        let peak = l.iter().chain(&r).fold(0.0f32, |a, x| a.max(x.abs()));
        let rms = (l.iter().map(|x| x * x).sum::<f32>() / l.len() as f32).sqrt();
        println!("peak {peak} rms {rms}");
        assert!(peak <= 0.97 && peak > 0.3 && rms > 0.04, "peak {peak} rms {rms}");
    }
}
