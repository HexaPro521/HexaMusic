//! Insert effects. Buffers are allocated in `new`, never while processing.

use crate::dsp::{Svf, SvfCoef};
use crate::model::db_to_gain;
use crate::params::FxKind;
use std::f32::consts::{PI, TAU};

/// RBJ biquad, transposed direct form II, stereo.
#[derive(Clone, Copy, Default)]
struct Biquad {
    c: [f32; 5],
    z: [[f32; 2]; 2],
}
impl Biquad {
    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        self.c = [b[0] / a[0], b[1] / a[0], b[2] / a[0], a[1] / a[0], a[2] / a[0]];
    }
    fn peak(&mut self, hz: f32, db: f32, q: f32, sr: f32) {
        let (w, a) = (TAU * hz.min(sr * 0.45) / sr, 10f32.powf(db / 40.0));
        let al = w.sin() / (2.0 * q);
        let c = -2.0 * w.cos();
        self.set([1.0 + al * a, c, 1.0 - al * a], [1.0 + al / a, c, 1.0 - al / a]);
    }
    fn shelf(&mut self, hz: f32, db: f32, high: bool, sr: f32) {
        let (w, a) = (TAU * hz.min(sr * 0.45) / sr, 10f32.powf(db / 40.0));
        let c = if high { -w.cos() } else { w.cos() };
        let s = 2.0 * a.sqrt() * w.sin() * std::f32::consts::FRAC_1_SQRT_2;
        let (p, m) = (a + 1.0, a - 1.0);
        let f = if high { -1.0 } else { 1.0 };
        self.set(
            [a * (p - m * c + s), f * 2.0 * a * (m - p * c), a * (p - m * c - s)],
            [p + m * c + s, f * -2.0 * (m + p * c), p + m * c - s],
        );
    }
    #[inline]
    fn run(&mut self, x: f32, ch: usize) -> f32 {
        let (c, z) = (&self.c, &mut self.z[ch]);
        let y = c[0] * x + z[0];
        z[0] = c[1] * x - c[3] * y + z[1];
        z[1] = c[2] * x - c[4] * y;
        y
    }
}

/// Fractional delay line.
struct Line {
    buf: Vec<f32>,
    w: usize,
}
impl Line {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len.max(4)], w: 0 }
    }
    #[inline]
    fn push(&mut self, x: f32) {
        self.w = if self.w + 1 >= self.buf.len() { 0 } else { self.w + 1 };
        self.buf[self.w] = x;
    }
    /// `d` samples ago; 0 is the sample just pushed.
    #[inline]
    fn get(&self, d: f32) -> f32 {
        let n = self.buf.len();
        let d = d.clamp(0.0, (n - 2) as f32);
        let i = d as usize;
        let at = |i: usize| self.buf[(self.w + n - i) % n];
        let (a, b) = (at(i), at(i + 1));
        a + (b - a) * (d - i as f32)
    }
}

struct Comb {
    buf: Vec<f32>,
    i: usize,
    lp: f32,
}
struct Allpass {
    buf: Vec<f32>,
    i: usize,
}

enum State {
    Eq([Biquad; 4], [f32; 10]),
    Filter([Svf; 2], f32),
    Comp(f32),
    Gate { env: f32, gain: f32, hold: f32 },
    Dist([Svf; 2]),
    Crush { hold: [f32; 2], count: f32 },
    Chorus([Line; 2], f32),
    Phaser { z: [[f32; 6]; 2], fb: [f32; 2], ph: f32 },
    Trem(f32),
    Delay { l: [Line; 2], lp: [f32; 2], time: f32 },
    Reverb(Box<Verb>),
    Util,
    Limit(f32),
}

struct Verb {
    pre: Line,
    combs: [[Comb; 8]; 2],
    aps: [[Allpass; 4]; 2],
    cut: Svf,
}

pub struct FxRt {
    s: State,
    sr: f32,
}

/// Delay times in beats for the "Sync" choices after "Free".
const SYNC: [f32; 7] = [0.25, 1.0 / 3.0, 0.5, 0.75, 1.0, 1.5, 2.0];

impl FxRt {
    pub fn new(kind: FxKind, sr: f32) -> Self {
        let line = |s: f32| Line::new((s * sr) as usize + 4);
        let s = match kind {
            FxKind::Eq => State::Eq(Default::default(), [f32::NAN; 10]),
            FxKind::Filter => State::Filter(Default::default(), 0.0),
            FxKind::Compressor => State::Comp(0.0),
            FxKind::Gate => State::Gate { env: 0.0, gain: 0.0, hold: 0.0 },
            FxKind::Distortion => State::Dist(Default::default()),
            FxKind::Crusher => State::Crush { hold: [0.0; 2], count: 0.0 },
            FxKind::Chorus => State::Chorus([line(0.05), line(0.05)], 0.0),
            FxKind::Phaser => State::Phaser { z: Default::default(), fb: [0.0; 2], ph: 0.0 },
            FxKind::Tremolo => State::Trem(0.0),
            FxKind::Delay => State::Delay { l: [line(6.1), line(6.1)], lp: [0.0; 2], time: -1.0 },
            FxKind::Reverb => {
                let k = sr / 44100.0;
                let len = |n: usize, ch: usize| ((n + ch * 23) as f32 * k) as usize;
                const C: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
                const A: [usize; 4] = [556, 441, 341, 225];
                State::Reverb(Box::new(Verb {
                    pre: line(0.16),
                    combs: [0, 1].map(|ch| C.map(|n| Comb { buf: vec![0.0; len(n, ch)], i: 0, lp: 0.0 })),
                    aps: [0, 1].map(|ch| A.map(|n| Allpass { buf: vec![0.0; len(n, ch)], i: 0 })),
                    cut: Svf::default(),
                }))
            }
            FxKind::Utility => State::Util,
            FxKind::Limiter => State::Limit(1.0),
        };
        Self { s, sr }
    }

    pub fn process(&mut self, p: &[f32], bpm: f32, l: &mut [f32], r: &mut [f32]) {
        let sr = self.sr;
        let mix = |dry: f32, wet: f32, m: f32| dry + (wet - dry) * m;
        let coef_ms = |ms: f32| 1.0 - (-1.0 / (ms * 0.001 * sr)).exp();
        let n = l.len();
        let it = l.iter_mut().zip(r.iter_mut());
        match &mut self.s {
            State::Eq(b, last) => {
                if last[..] != p[..10] {
                    last.copy_from_slice(&p[..10]);
                    b[0].shelf(p[0], p[1], false, sr);
                    b[1].peak(p[2], p[3], p[4], sr);
                    b[2].peak(p[5], p[6], p[7], sr);
                    b[3].shelf(p[8], p[9], true, sr);
                }
                for (l, r) in it {
                    for b in b.iter_mut() {
                        *l = b.run(*l, 0);
                        *r = b.run(*r, 1);
                    }
                }
            }
            State::Filter(f, ph) => {
                *ph = (*ph + p[3] * n as f32 / sr).fract();
                let c = SvfCoef::new(p[1] * ((*ph * TAU).sin() * p[4]).exp2(), p[2], sr);
                for (l, r) in it {
                    *l = mix(*l, f[0].run(*l, &c, p[0] as u8), p[5]);
                    *r = mix(*r, f[1].run(*r, &c, p[0] as u8), p[5]);
                }
            }
            State::Comp(env) => {
                let (att, rel) = (coef_ms(p[2]), coef_ms(p[3]));
                let (slope, makeup) = (1.0 - 1.0 / p[1], db_to_gain(p[4]));
                for (l, r) in it {
                    // Smooth the gain reduction itself, in dB, with a 6 dB soft knee.
                    let over = 20.0 * l.abs().max(r.abs()).max(1e-6).log10() - p[0];
                    let red = slope * if over <= -3.0 { 0.0 } else if over < 3.0 { (over + 3.0).powi(2) / 12.0 } else { over };
                    *env += (red - *env) * if red > *env { att } else { rel };
                    let g = 10f32.powf(-*env / 20.0) * makeup;
                    *l = mix(*l, *l * g, p[5]);
                    *r = mix(*r, *r * g, p[5]);
                }
            }
            State::Gate { env, gain, hold } => {
                let (thr, att, rel, det) = (db_to_gain(p[0]), coef_ms(p[1]), coef_ms(p[3]), coef_ms(10.0));
                for (l, r) in it {
                    let x = l.abs().max(r.abs());
                    *env = if x > *env { x } else { *env + (x - *env) * det };
                    if *env > thr {
                        *hold = p[2] * 0.001 * sr;
                    } else {
                        *hold -= 1.0;
                    }
                    let open = *hold > 0.0;
                    *gain += (open as u8 as f32 - *gain) * if open { att } else { rel };
                    *l *= *gain;
                    *r *= *gain;
                }
            }
            State::Dist(f) => {
                let (g, out) = (db_to_gain(p[1]), db_to_gain(p[3]));
                let c = SvfCoef::new(p[2], 0.0, sr);
                let shape = |x: f32| match p[0] as u8 {
                    0 => (x + 0.15).tanh() - 0.1489,
                    1 => x.clamp(-1.0, 1.0),
                    _ => (x * PI * 0.5).sin(),
                };
                for (l, r) in it {
                    *l = mix(*l, f[0].run(shape(*l * g), &c, 0) * out, p[4]);
                    *r = mix(*r, f[1].run(shape(*r * g), &c, 0) * out, p[4]);
                }
            }
            State::Crush { hold, count } => {
                let q = (p[0] - 1.0).exp2();
                for (l, r) in it {
                    *count += 1.0;
                    if *count >= p[1] {
                        *count -= p[1];
                        *hold = [(*l * q).round() / q, (*r * q).round() / q];
                    }
                    *l = mix(*l, hold[0], p[2]);
                    *r = mix(*r, hold[1], p[2]);
                }
            }
            State::Chorus(d, ph) => {
                for (l, r) in it {
                    *ph = (*ph + p[0] / sr).fract();
                    for (i, x) in [l, r].into_iter().enumerate() {
                        let m = ((*ph + i as f32 * 0.25) * TAU).sin() * 0.5 + 0.5;
                        let wet = d[i].get((p[2] + p[1] * m) * 0.001 * sr);
                        d[i].push(*x + wet * p[3]);
                        *x = mix(*x, wet, p[4]);
                    }
                }
            }
            State::Phaser { z, fb, ph } => {
                *ph = (*ph + p[0] * n as f32 / sr).fract();
                let mut k = [0.0; 2];
                for (i, k) in k.iter_mut().enumerate() {
                    let m = ((*ph + i as f32 * 0.15) * TAU).sin() * p[1];
                    let t = (PI * (900.0 * (m * 2.0).exp2()).min(sr * 0.4) / sr).tan();
                    *k = (t - 1.0) / (t + 1.0);
                }
                for (l, r) in it {
                    for (i, x) in [l, r].into_iter().enumerate() {
                        let mut y = *x + fb[i] * p[2];
                        for z in &mut z[i] {
                            let o = k[i] * y + *z;
                            *z = y - k[i] * o;
                            y = o;
                        }
                        fb[i] = y;
                        *x = mix(*x, y, p[3]);
                    }
                }
            }
            State::Trem(ph) => {
                for (l, r) in it {
                    *ph = (*ph + p[0] / sr).fract();
                    let g = |o: f32| 1.0 - p[1] * (0.5 + 0.5 * ((*ph + o) * TAU).sin());
                    *l *= g(0.0);
                    *r *= g(p[2] * 0.5);
                }
            }
            State::Delay { l: d, lp, time } => {
                let secs = match p[0] as usize {
                    0 => p[1] * 0.001,
                    i => SYNC[i - 1] * 60.0 / bpm,
                };
                let target = (secs * sr).min(sr * 6.0);
                if *time < 0.0 {
                    *time = target;
                }
                let damp = 1.0 - (-TAU * p[3] / sr).exp();
                let ping = p[4] == 1.0;
                for (l, r) in it {
                    *time += (target - *time) * 0.0005;
                    let w = [d[0].get(*time - 1.0), d[1].get(*time - 1.0)];
                    for i in 0..2 {
                        lp[i] += (w[i] - lp[i]) * damp;
                    }
                    if ping {
                        d[0].push((*l + *r) * 0.5 + lp[1] * p[2]);
                        d[1].push(lp[0] * p[2].max(0.05));
                    } else {
                        d[0].push(*l + lp[0] * p[2]);
                        d[1].push(*r + lp[1] * p[2]);
                    }
                    *l += w[0] * p[5];
                    *r += w[1] * p[5];
                }
            }
            State::Reverb(v) => {
                let (fb, damp) = (0.7 + 0.28 * p[0], p[1] * 0.6);
                let pre = p[2] * 0.001 * sr;
                let c = SvfCoef::new(p[4], 0.0, sr);
                let (w1, w2) = (0.5 + 0.5 * p[3], 0.5 - 0.5 * p[3]);
                for (l, r) in it {
                    v.pre.push((*l + *r) * 0.5);
                    let x = v.cut.run(v.pre.get(pre), &c, 2) * 0.03;
                    let mut o = [0.0f32; 2];
                    for (ch, o) in o.iter_mut().enumerate() {
                        for c in &mut v.combs[ch] {
                            let y = c.buf[c.i];
                            c.lp = y + (c.lp - y) * damp;
                            c.buf[c.i] = x + c.lp * fb;
                            c.i = if c.i + 1 == c.buf.len() { 0 } else { c.i + 1 };
                            *o += y;
                        }
                        for a in &mut v.aps[ch] {
                            let y = a.buf[a.i];
                            a.buf[a.i] = *o + y * 0.5;
                            a.i = if a.i + 1 == a.buf.len() { 0 } else { a.i + 1 };
                            *o = y - *o;
                        }
                    }
                    let (a, b) = (o[0] * w1 + o[1] * w2, o[1] * w1 + o[0] * w2);
                    *l = mix(*l, a * 3.0, p[5]);
                    *r = mix(*r, b * 3.0, p[5]);
                }
            }
            State::Util => {
                let g = db_to_gain(p[0]) * if p[2] == 1.0 { -1.0 } else { 1.0 };
                for (l, r) in it {
                    let (m, s) = ((*l + *r) * 0.5, (*l - *r) * 0.5 * p[1]);
                    *l = (m + s) * g;
                    *r = (m - s) * g;
                }
            }
            State::Limit(gain) => {
                let (g, ceil, rel) = (db_to_gain(p[0]), db_to_gain(p[1]), coef_ms(p[2]));
                for (l, r) in it {
                    let (a, b) = (*l * g, *r * g);
                    let want = (ceil / a.abs().max(b.abs()).max(1e-9)).min(1.0);
                    // Instant attack: the ceiling is never exceeded.
                    *gain = if want < *gain { want } else { *gain + (want - *gain) * rel };
                    *gain = gain.min(want);
                    *l = a * *gain;
                    *r = b * *gain;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::defaults;

    fn run(kind: FxKind, p: &[f32], input: impl Fn(usize) -> f32, n: usize) -> Vec<f32> {
        let mut fx = FxRt::new(kind, 48000.0);
        let mut l: Vec<f32> = (0..n).map(input).collect();
        let mut r = l.clone();
        for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            fx.process(p, 120.0, l, r);
        }
        l
    }
    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }
    fn sine(hz: f32, a: f32) -> impl Fn(usize) -> f32 {
        move |i| (i as f32 * hz * TAU / 48000.0).sin() * a
    }

    /// Every effect, at every extreme, with a loud then silent input, stays finite and bounded.
    #[test]
    fn all_effects_stable() {
        for &k in FxKind::ALL {
            for m in 0..3 {
                let p: Vec<f32> = k.specs().iter().map(|s| [s.def, s.min, s.max][m]).collect();
                let out = run(k, &p, |i| if i < 24000 { sine(110.0, 0.9)(i) } else { 0.0 }, 96000);
                assert!(out.iter().all(|x| x.is_finite() && x.abs() < 200.0), "{k:?} setting {m}");
            }
        }
    }
    #[test]
    fn eq_boosts_its_band_only() {
        let mut p = defaults(FxKind::Eq.specs());
        p[2] = 1000.0;
        p[3] = 12.0;
        let gain = |hz| rms(&run(FxKind::Eq, &p, sine(hz, 0.1), 48000)[24000..]) / (0.1 * std::f32::consts::FRAC_1_SQRT_2);
        assert!((gain(1000.0) - 3.98).abs() < 0.1, "{}", gain(1000.0));
        assert!((gain(15000.0) - 1.0).abs() < 0.1);
        let mut p = defaults(FxKind::Eq.specs());
        p[1] = 12.0;
        p[9] = -12.0;
        let gain = |hz| rms(&run(FxKind::Eq, &p, sine(hz, 0.1), 48000)[24000..]) / (0.1 * std::f32::consts::FRAC_1_SQRT_2);
        assert!(gain(30.0) > 3.4 && gain(18000.0) < 0.3, "{} {}", gain(30.0), gain(18000.0));
    }
    #[test]
    fn limiter_holds_ceiling() {
        let p = [12.0, -1.0, 80.0];
        let out = run(FxKind::Limiter, &p, sine(100.0, 1.0), 48000);
        assert!(out.iter().all(|x| x.abs() <= db_to_gain(-1.0) + 1e-4));
        assert!(rms(&out) > 0.5);
    }
    #[test]
    fn compressor_ratio() {
        // 0 dB peak in, threshold -20, ratio 4: about 15 dB of reduction.
        let p = [-20.0, 4.0, 0.1, 500.0, 0.0, 1.0];
        let g = rms(&run(FxKind::Compressor, &p, sine(1000.0, 1.0), 96000)[48000..]) / std::f32::consts::FRAC_1_SQRT_2;
        let db = 20.0 * g.log10();
        assert!((-15.6..-13.5).contains(&db), "{db}");
    }
    #[test]
    fn delay_is_on_time() {
        let mut p = defaults(FxKind::Delay.specs());
        p[0] = 5.0; // quarter at 120 bpm: 24000 samples
        p[4] = 0.0;
        let out = run(FxKind::Delay, &p, |i| (i == 0) as u8 as f32, 30000);
        let at = (100..30000).max_by(|&a, &b| out[a].abs().total_cmp(&out[b].abs())).unwrap();
        assert!((at as i32 - 24000).abs() <= 1, "{at}");
    }
}
