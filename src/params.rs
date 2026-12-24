//! Parameter tables. Every knob in the program is described here once; the UI,
//! automation, file format and DSP all index into these tables.

use serde::{Deserialize, Serialize};

pub const MAX_PARAMS: usize = 28;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Unit {
    None,
    Db,
    Hz,
    Ms,
    Sec,
    Pct,
    Semi,
    Cent,
    Oct,
    Ratio,
}

#[derive(Debug)]
pub struct Param {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub def: f32,
    pub unit: Unit,
    pub log: bool,
    pub choices: &'static [&'static str],
}

const fn lin(name: &'static str, min: f32, max: f32, def: f32, unit: Unit) -> Param {
    Param { name, min, max, def, unit, log: false, choices: &[] }
}
const fn log(name: &'static str, min: f32, max: f32, def: f32, unit: Unit) -> Param {
    Param { name, min, max, def, unit, log: true, choices: &[] }
}
const fn pick(name: &'static str, choices: &'static [&'static str], def: f32) -> Param {
    Param { name, min: 0.0, max: (choices.len() - 1) as f32, def, unit: Unit::None, log: false, choices }
}

impl Param {
    pub fn clamp(&self, v: f32) -> f32 {
        if !v.is_finite() {
            return self.def;
        }
        let v = v.clamp(self.min, self.max);
        if self.choices.is_empty() { v } else { v.round() }
    }
    pub fn to_norm(&self, v: f32) -> f32 {
        let v = self.clamp(v);
        if self.log {
            (v / self.min).ln() / (self.max / self.min).ln()
        } else {
            (v - self.min) / (self.max - self.min)
        }
    }
    pub fn from_norm(&self, n: f32) -> f32 {
        let n = n.clamp(0.0, 1.0);
        self.clamp(if self.log {
            self.min * (self.max / self.min).powf(n)
        } else {
            self.min + n * (self.max - self.min)
        })
    }
    pub fn format(&self, v: f32) -> String {
        if !self.choices.is_empty() {
            return self.choices[(v.round().max(0.0) as usize).min(self.choices.len() - 1)].to_string();
        }
        match self.unit {
            Unit::None => {
                if self.max - self.min >= 4.0 { format!("{v:.0}") } else { format!("{v:.2}") }
            }
            Unit::Db => format!("{v:+.1} dB"),
            Unit::Hz if v >= 1000.0 => format!("{:.2} kHz", v / 1000.0),
            Unit::Hz if v < 20.0 => format!("{v:.2} Hz"),
            Unit::Hz => format!("{v:.0} Hz"),
            Unit::Ms if v < 10.0 => format!("{v:.1} ms"),
            Unit::Ms => format!("{v:.0} ms"),
            Unit::Sec if v < 1.0 => format!("{:.0} ms", v * 1000.0),
            Unit::Sec => format!("{v:.2} s"),
            Unit::Pct => format!("{:.0}%", v * 100.0),
            Unit::Semi => format!("{v:+.0} st"),
            Unit::Cent => format!("{v:+.0} ct"),
            Unit::Oct => format!("{v:+.1} oct"),
            Unit::Ratio => format!("{v:.1}:1"),
        }
    }
}

pub fn defaults(specs: &[Param]) -> Vec<f32> {
    specs.iter().map(|p| p.def).collect()
}

/// Make a stored parameter vector valid for `specs` (older files, hand-edited files).
pub fn repair(v: &mut Vec<f32>, specs: &[Param]) {
    v.truncate(specs.len());
    for p in &specs[v.len()..] {
        v.push(p.def);
    }
    for (v, p) in v.iter_mut().zip(specs) {
        *v = p.clamp(*v);
    }
}

// ---------------------------------------------------------------- instruments

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum InstKind {
    Synth,
    Drums,
    Sampler,
    SoundFont,
}

impl InstKind {
    pub const ALL: [InstKind; 4] = [InstKind::Synth, InstKind::Drums, InstKind::Sampler, InstKind::SoundFont];
    pub fn name(self) -> &'static str {
        match self {
            InstKind::Synth => "Hexa Synth",
            InstKind::Drums => "Drum Machine",
            InstKind::Sampler => "Sampler",
            InstKind::SoundFont => "SoundFont",
        }
    }
    pub fn specs(self) -> &'static [Param] {
        match self {
            InstKind::Synth => SYNTH,
            InstKind::Drums => DRUMS,
            InstKind::Sampler => SAMPLER,
            InstKind::SoundFont => SOUNDFONT,
        }
    }
}

use Unit::*;

const WAVES: &[&str] = &["Sine", "Triangle", "Saw", "Square", "Pulse"];

pub static SYNTH: &[Param] = &[
    pick("Osc 1", WAVES, 2.0),
    pick("Osc 2", WAVES, 3.0),
    lin("Osc 2 Semi", -24.0, 24.0, 0.0, Semi),
    lin("Osc 2 Fine", -50.0, 50.0, 6.0, Cent),
    lin("Osc Mix", 0.0, 1.0, 0.35, Pct),
    lin("Noise", 0.0, 1.0, 0.0, Pct),
    pick("Unison", &["1", "2", "3", "4", "5", "6", "7"], 0.0),
    lin("Spread", 0.0, 60.0, 14.0, Cent),
    pick("Filter", &["Low-pass", "Band-pass", "High-pass"], 0.0),
    log("Cutoff", 30.0, 18000.0, 3200.0, Hz),
    lin("Resonance", 0.0, 1.0, 0.15, Pct),
    lin("Filter Env", -6.0, 6.0, 1.5, Oct),
    lin("Key Track", 0.0, 1.0, 0.3, Pct),
    log("F Attack", 0.001, 5.0, 0.004, Sec),
    log("F Decay", 0.005, 8.0, 0.35, Sec),
    lin("F Sustain", 0.0, 1.0, 0.3, Pct),
    log("F Release", 0.005, 8.0, 0.3, Sec),
    log("Attack", 0.001, 5.0, 0.004, Sec),
    log("Decay", 0.005, 8.0, 0.4, Sec),
    lin("Sustain", 0.0, 1.0, 0.75, Pct),
    log("Release", 0.005, 8.0, 0.2, Sec),
    log("LFO Rate", 0.05, 20.0, 5.0, Hz),
    lin("LFO>Pitch", 0.0, 200.0, 0.0, Cent),
    lin("LFO>Cutoff", 0.0, 4.0, 0.0, Oct),
    lin("Glide", 0.0, 0.5, 0.0, Sec),
    lin("Level", -36.0, 6.0, -8.0, Db),
];

pub static DRUMS: &[Param] = &[
    log("Kick Tune", 30.0, 90.0, 48.0, Hz),
    log("Kick Decay", 0.08, 1.5, 0.35, Sec),
    lin("Kick Click", 0.0, 1.0, 0.4, Pct),
    log("Snare Tune", 110.0, 320.0, 185.0, Hz),
    log("Snare Decay", 0.05, 0.6, 0.16, Sec),
    lin("Snare Snap", 0.0, 1.0, 0.6, Pct),
    log("Hat Tone", 3000.0, 12000.0, 7500.0, Hz),
    log("Hat Decay", 0.02, 0.3, 0.06, Sec),
    lin("Tom Tune", -12.0, 12.0, 0.0, Semi),
    log("Cym Decay", 0.3, 4.0, 1.3, Sec),
    lin("Drive", 0.0, 1.0, 0.15, Pct),
    lin("Level", -36.0, 6.0, -4.0, Db),
];

pub static SAMPLER: &[Param] = &[
    lin("Root Key", 0.0, 127.0, 60.0, None),
    lin("Tune", -100.0, 100.0, 0.0, Cent),
    lin("Start", 0.0, 1.0, 0.0, Pct),
    pick("Mode", &["Gate", "One-shot", "Loop"], 0.0),
    log("Attack", 0.001, 5.0, 0.001, Sec),
    log("Decay", 0.005, 8.0, 1.0, Sec),
    lin("Sustain", 0.0, 1.0, 1.0, Pct),
    log("Release", 0.005, 8.0, 0.08, Sec),
    log("Cutoff", 30.0, 18000.0, 18000.0, Hz),
    lin("Level", -36.0, 6.0, -3.0, Db),
];

pub static SOUNDFONT: &[Param] = &[lin("Level", -36.0, 12.0, 0.0, Db)];

pub struct Preset {
    pub name: &'static str,
    pub set: &'static [(usize, f32)],
}

/// Synth presets, written as differences from the defaults.
pub static SYNTH_PRESETS: &[Preset] = &[
    Preset { name: "Init", set: &[] },
    Preset {
        name: "Super Saw Lead",
        set: &[(1, 2.0), (3, 9.0), (4, 0.5), (6, 6.0), (7, 24.0), (9, 9000.0), (11, 0.5), (20, 0.3), (25, -10.0)],
    },
    Preset {
        name: "Warm Pad",
        set: &[(1, 1.0), (4, 0.4), (6, 4.0), (7, 18.0), (9, 900.0), (11, 1.2), (13, 1.2), (14, 2.5), (15, 0.6), (16, 1.5), (17, 0.7), (18, 1.0), (19, 0.85), (20, 1.4), (21, 0.3), (23, 0.4), (25, -9.0)],
    },
    Preset {
        name: "Deep Bass",
        set: &[(0, 2.0), (1, 0.0), (2, -12.0), (3, 0.0), (4, 0.5), (9, 280.0), (10, 0.25), (11, 2.4), (14, 0.22), (15, 0.1), (18, 0.6), (19, 0.6), (20, 0.08), (25, -4.0)],
    },
    Preset {
        name: "Acid",
        set: &[(4, 0.0), (9, 240.0), (10, 0.82), (11, 3.6), (14, 0.18), (15, 0.0), (18, 0.4), (19, 0.5), (20, 0.05), (24, 0.05), (25, -8.0)],
    },
    Preset {
        name: "Pluck",
        set: &[(0, 2.0), (1, 2.0), (3, 7.0), (4, 0.5), (6, 2.0), (9, 500.0), (10, 0.2), (11, 3.5), (14, 0.16), (15, 0.0), (18, 0.45), (19, 0.0), (20, 0.25), (25, -5.0)],
    },
    Preset {
        name: "Electric Keys",
        set: &[(0, 0.0), (1, 0.0), (2, 12.0), (3, 2.0), (4, 0.22), (9, 6000.0), (11, 0.0), (18, 1.8), (19, 0.12), (20, 0.35), (21, 4.5), (22, 3.0), (25, -5.0)],
    },
    Preset {
        name: "Organ",
        set: &[(0, 0.0), (1, 0.0), (2, 12.0), (3, 0.0), (4, 0.45), (9, 12000.0), (11, 0.0), (17, 0.004), (19, 1.0), (20, 0.05), (21, 6.0), (22, 6.0), (25, -8.0)],
    },
    Preset {
        name: "Strings",
        set: &[(0, 2.0), (1, 2.0), (3, 11.0), (4, 0.5), (6, 4.0), (7, 16.0), (9, 2600.0), (11, 0.4), (13, 0.3), (17, 0.18), (18, 1.0), (19, 0.9), (20, 0.5), (21, 5.2), (22, 5.0), (25, -10.0)],
    },
    Preset {
        name: "Chip Square",
        set: &[(0, 3.0), (4, 0.0), (9, 16000.0), (11, 0.0), (19, 0.8), (20, 0.03), (25, -12.0)],
    },
    Preset {
        name: "Wind Noise",
        set: &[(0, 0.0), (4, 0.0), (5, 0.9), (8, 1.0), (9, 900.0), (10, 0.6), (11, 0.0), (17, 0.8), (20, 1.5), (21, 0.2), (23, 1.5), (25, -8.0)],
    },
];

// -------------------------------------------------------------------- effects

macro_rules! fx_kinds {
    ($($id:ident, $name:literal, $specs:expr;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
        pub enum FxKind { $($id),* }
        impl FxKind {
            pub const ALL: &'static [FxKind] = &[$(FxKind::$id),*];
            pub fn name(self) -> &'static str { match self { $(FxKind::$id => $name),* } }
            pub fn specs(self) -> &'static [Param] {
                match self { $(FxKind::$id => { static S: &[Param] = $specs; S }),* }
            }
        }
    };
}

fx_kinds! {
    Eq, "Equalizer", &[
        log("Low Freq", 30.0, 500.0, 100.0, Hz), lin("Low Gain", -18.0, 18.0, 0.0, Db),
        log("Mid 1 Freq", 80.0, 5000.0, 500.0, Hz), lin("Mid 1 Gain", -18.0, 18.0, 0.0, Db), log("Mid 1 Q", 0.3, 8.0, 1.0, None),
        log("Mid 2 Freq", 300.0, 12000.0, 2500.0, Hz), lin("Mid 2 Gain", -18.0, 18.0, 0.0, Db), log("Mid 2 Q", 0.3, 8.0, 1.0, None),
        log("High Freq", 1500.0, 16000.0, 8000.0, Hz), lin("High Gain", -18.0, 18.0, 0.0, Db),
    ];
    Filter, "Filter", &[
        pick("Type", &["Low-pass", "Band-pass", "High-pass"], 0.0), log("Cutoff", 30.0, 18000.0, 1200.0, Hz),
        lin("Resonance", 0.0, 1.0, 0.2, Pct), log("LFO Rate", 0.05, 20.0, 0.5, Hz), lin("LFO Depth", 0.0, 4.0, 0.0, Oct),
        lin("Mix", 0.0, 1.0, 1.0, Pct),
    ];
    Compressor, "Compressor", &[
        lin("Threshold", -60.0, 0.0, -18.0, Db), log("Ratio", 1.0, 20.0, 4.0, Ratio), log("Attack", 0.1, 200.0, 8.0, Ms),
        log("Release", 5.0, 2000.0, 120.0, Ms), lin("Makeup", 0.0, 24.0, 0.0, Db), lin("Mix", 0.0, 1.0, 1.0, Pct),
    ];
    Gate, "Noise Gate", &[
        lin("Threshold", -80.0, 0.0, -45.0, Db), log("Attack", 0.1, 100.0, 1.0, Ms), log("Hold", 1.0, 500.0, 40.0, Ms),
        log("Release", 5.0, 2000.0, 100.0, Ms),
    ];
    Distortion, "Distortion", &[
        pick("Type", &["Warm", "Hard", "Fold"], 0.0), lin("Drive", 0.0, 40.0, 12.0, Db), log("Tone", 500.0, 18000.0, 7000.0, Hz),
        lin("Output", -24.0, 6.0, -6.0, Db), lin("Mix", 0.0, 1.0, 1.0, Pct),
    ];
    Crusher, "Bitcrusher", &[
        lin("Bits", 2.0, 16.0, 8.0, None), log("Downsample", 1.0, 40.0, 4.0, None), lin("Mix", 0.0, 1.0, 1.0, Pct),
    ];
    Chorus, "Chorus", &[
        log("Rate", 0.05, 8.0, 0.7, Hz), lin("Depth", 0.1, 10.0, 3.0, Ms), lin("Delay", 1.0, 30.0, 12.0, Ms),
        lin("Feedback", 0.0, 0.9, 0.0, Pct), lin("Mix", 0.0, 1.0, 0.4, Pct),
    ];
    Phaser, "Phaser", &[
        log("Rate", 0.05, 8.0, 0.4, Hz), lin("Depth", 0.0, 1.0, 0.8, Pct), lin("Feedback", 0.0, 0.9, 0.4, Pct),
        lin("Mix", 0.0, 1.0, 0.5, Pct),
    ];
    Tremolo, "Tremolo", &[
        log("Rate", 0.1, 20.0, 5.0, Hz), lin("Depth", 0.0, 1.0, 0.5, Pct), lin("Stereo", 0.0, 1.0, 0.0, Pct),
    ];
    Delay, "Delay", &[
        pick("Sync", &["Free", "1/16", "1/8T", "1/8", "1/8 dot", "1/4", "1/4 dot", "1/2"], 4.0), log("Time", 5.0, 2000.0, 350.0, Ms),
        lin("Feedback", 0.0, 0.95, 0.4, Pct), log("Tone", 500.0, 18000.0, 5000.0, Hz), pick("Ping-pong", &["Off", "On"], 1.0),
        lin("Mix", 0.0, 1.0, 0.25, Pct),
    ];
    Reverb, "Reverb", &[
        lin("Size", 0.0, 1.0, 0.7, Pct), lin("Damping", 0.0, 1.0, 0.4, Pct), lin("Pre-delay", 0.0, 150.0, 12.0, Ms),
        lin("Width", 0.0, 1.0, 1.0, Pct), log("Low Cut", 20.0, 1000.0, 150.0, Hz), lin("Mix", 0.0, 1.0, 0.25, Pct),
    ];
    Utility, "Gain & Width", &[
        lin("Gain", -36.0, 24.0, 0.0, Db), lin("Width", 0.0, 2.0, 1.0, Pct), pick("Invert", &["Off", "On"], 0.0),
    ];
    Limiter, "Limiter", &[
        lin("Input", 0.0, 24.0, 0.0, Db), lin("Ceiling", -12.0, 0.0, -0.3, Db), log("Release", 5.0, 1000.0, 80.0, Ms),
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sane() {
        let all = InstKind::ALL.iter().map(|k| k.specs()).chain(FxKind::ALL.iter().map(|k| k.specs()));
        for specs in all {
            assert!(specs.len() <= MAX_PARAMS);
            for p in specs {
                assert!(p.min < p.max && p.def >= p.min && p.def <= p.max, "{}", p.name);
                assert!(!p.log || p.min > 0.0, "{} is log but reaches zero", p.name);
                assert!((p.from_norm(p.to_norm(p.def)) - p.def).abs() <= p.def.abs() * 1e-3 + 1e-4, "{}", p.name);
            }
        }
        for pr in SYNTH_PRESETS {
            for &(i, v) in pr.set {
                assert_eq!(SYNTH[i].clamp(v), v, "{} / {}", pr.name, SYNTH[i].name);
            }
        }
    }
}
