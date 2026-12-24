//! Instrument and effect panels for the selected track.

use super::widgets::*;
use crate::app::App;
use crate::model::*;
use crate::params::{self, FxKind, InstKind, Param, SYNTH_PRESETS};
use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};

/// Knobs grouped as they appear on the synth panel.
const SYNTH_GROUPS: [(&str, &[usize]); 6] = [
    ("Oscillators", &[0, 1, 2, 3, 4, 5]),
    ("Unison", &[6, 7, 24, 25]),
    ("Filter", &[8, 9, 10, 11, 12]),
    ("Filter envelope", &[13, 14, 15, 16]),
    ("Volume envelope", &[17, 18, 19, 20]),
    ("LFO", &[21, 22, 23]),
];

impl App {
    pub(crate) fn devices(&mut self, ui: &mut Ui) {
        let Some(id) = self.track.filter(|t| self.p.track(*t).is_some()) else {
            ui.centered_and_justified(|ui| ui.label(RichText::new("Select a track to see its instrument and effects").color(DIM)));
            return;
        };
        let color = rgb(self.p.track(id).unwrap().color);
        let mut cmd = None;
        let mut show_auto = None;
        egui::ScrollArea::horizontal().id_salt(("dev", id)).auto_shrink(false).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                if self.p.track(id).is_some_and(|t| t.kind == TrackKind::Instrument) {
                    self.instrument(ui, id, color, &mut show_auto);
                }
                let Some(t) = self.p.track_mut(id) else { return };
                let n = t.fx.len();
                for i in 0..n {
                    let lanes: Vec<AutoTarget> = t.auto.iter().filter(|l| !l.points.is_empty()).map(|l| l.target).collect();
                    let fx = &mut t.fx[i];
                    let fid = fx.id;
                    let c = if fx.on { color } else { LINE };
                    ui.push_id(fid, |ui| {
                        panel(ui, c, |ui| {
                            ui.horizontal(|ui| {
                                toggle(ui, &mut fx.on, "ON", GREEN, "Turn the effect on or off");
                                ui.label(RichText::new(fx.kind.name()).strong());
                                ui.add_space(8.0);
                                if i > 0 && ui.small_button("<").on_hover_text("Move earlier").clicked() {
                                    cmd = Some((i, Cmd::Left));
                                }
                                if i + 1 < n && ui.small_button(">").on_hover_text("Move later").clicked() {
                                    cmd = Some((i, Cmd::Right));
                                }
                                if ui.small_button("x").on_hover_text("Remove").clicked() {
                                    cmd = Some((i, Cmd::Remove));
                                }
                            });
                            let cols = fx.params.len().div_ceil(2).max(3);
                            knobs(ui, fx.kind.specs(), &mut fx.params, &(0..fx.kind.specs().len()).collect::<Vec<_>>(), cols, c, &|k| lanes.contains(&AutoTarget::Fx(fid, k)), &mut |k| show_auto = Some(AutoTarget::Fx(fid, k)));
                        });
                    });
                }
                ui.vertical(|ui| {
                    ui.add_space(8.0);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.menu_button("+ Add effect", |ui| {
                        for k in FxKind::ALL {
                            if ui.button(k.name()).clicked() {
                                cmd = Some((0, Cmd::Add(*k)));
                            }
                        }
                    });
                });
            });
        });
        if let Some((i, c)) = cmd {
            match c {
                Cmd::Add(k) => self.p.add_fx(id, k),
                _ => {
                    if let Some(t) = self.p.track_mut(id) {
                        match c {
                            Cmd::Left => t.fx.swap(i, i - 1),
                            Cmd::Right => t.fx.swap(i, i + 1),
                            _ => {
                                let gone = t.fx.remove(i).id;
                                t.auto.retain(|l| !matches!(l.target, AutoTarget::Fx(f, _) if f == gone));
                                if matches!(t.auto_view, Some(AutoTarget::Fx(f, _)) if f == gone) {
                                    t.auto_view = Some(AutoTarget::Volume);
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(a) = show_auto {
            if id == MASTER {
                self.toast("The master has no automation lane");
            } else if let Some(t) = self.p.track_mut(id) {
                t.auto_view = Some(a);
            }
        }
    }

    fn instrument(&mut self, ui: &mut Ui, id: Id, color: Color32, show_auto: &mut Option<AutoTarget>) {
        let fonts = &self.fonts;
        let sources = &self.p.sources;
        let Some(t) = self.p.tracks.iter_mut().find(|t| t.id == id) else { return };
        let lanes: Vec<AutoTarget> = t.auto.iter().filter(|l| !l.points.is_empty()).map(|l| l.target).collect();
        let auto = |k: usize| lanes.contains(&AutoTarget::Inst(k));
        let (mut load_sample, mut load_font) = (false, false);
        let mut kind = t.inst.kind;
        panel(ui, color, |ui| {
            ui.horizontal(|ui| {
                caption(&egui::ComboBox::from_id_salt("inst").width(120.0).selected_text(RichText::new(kind.name()).strong()).show_ui(ui, |ui| {
                    for k in InstKind::ALL {
                        ui.selectable_value(&mut kind, k, k.name());
                    }
                }).response, "Instrument");
                match t.inst.kind {
                    InstKind::Synth => {
                        let name = SYNTH_PRESETS.iter().find(|p| Instrument::synth(p.name).params == t.inst.params).map_or("Custom", |p| p.name);
                        ui.label("Preset");
                        caption(&egui::ComboBox::from_id_salt("preset").width(130.0).selected_text(name).height(400.0).show_ui(ui, |ui| {
                            for p in SYNTH_PRESETS {
                                if ui.selectable_label(p.name == name, p.name).clicked() {
                                    t.inst.params = Instrument::synth(p.name).params;
                                }
                            }
                        }).response, "Preset");
                    }
                    InstKind::Sampler => {
                        if ui.button("Load sample...").clicked() {
                            load_sample = true;
                        }
                        let name = t.inst.source.and_then(|s| sources.get(&s)).map_or("No sample loaded", |s| &s.0.name);
                        ui.label(RichText::new(name).color(DIM));
                    }
                    InstKind::SoundFont => {
                        if ui.button("Load .sf2...").clicked() {
                            load_font = true;
                        }
                        if let Some(f) = t.inst.sf2.as_ref().and_then(|f| fonts.get(f)) {
                            let mut list: Vec<_> = f.get_presets().iter().map(|p| (p.get_bank_number(), p.get_patch_number(), p.get_name())).collect();
                            list.sort();
                            let now = (t.inst.bank, t.inst.preset);
                            let name = list.iter().find(|p| (p.0, p.1) == now).map_or("Choose a sound", |p| p.2);
                            caption(&egui::ComboBox::from_id_salt("sf").width(190.0).height(420.0).selected_text(name).show_ui(ui, |ui| {
                                for (b, n, name) in list {
                                    if ui.selectable_label((b, n) == now, format!("{b}:{n:03}  {name}")).clicked() {
                                        (t.inst.bank, t.inst.preset) = (b, n);
                                    }
                                }
                            }).response, "SoundFont sound");
                        } else {
                            let msg = if t.inst.sf2.is_some() { "SoundFont not found" } else { "Load a SoundFont file to hear this track" };
                            ui.label(RichText::new(msg).color(DIM));
                        }
                    }
                    InstKind::Drums => {
                        ui.label(RichText::new("Kick C2, snare D2, hats F#2 and A#2").color(DIM));
                    }
                }
            });
            let specs = t.inst.kind.specs();
            let mut lane = |k| *show_auto = Some(AutoTarget::Inst(k));
            if t.inst.kind == InstKind::Synth {
                ui.horizontal_top(|ui| {
                    for (name, idx) in SYNTH_GROUPS {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(name).size(10.5).color(color));
                            let cols = if idx.len() > 4 { 3 } else { 2 };
                            knobs(ui, specs, &mut t.inst.params, idx, cols, color, &auto, &mut lane);
                        });
                    }
                });
            } else {
                knobs(ui, specs, &mut t.inst.params, &(0..specs.len()).collect::<Vec<_>>(), 6, color, &auto, &mut lane);
            }
        });
        if kind != t.inst.kind {
            // Keep the sample and SoundFont so switching back loses nothing.
            t.inst.kind = kind;
            t.inst.params = params::defaults(kind.specs());
            t.auto.retain(|l| !matches!(l.target, AutoTarget::Inst(_)));
            if matches!(t.auto_view, Some(AutoTarget::Inst(_))) {
                t.auto_view = Some(AutoTarget::Volume);
            }
            self.piano.framed = false;
        }
        if load_font {
            self.load_font(id);
        }
        if load_sample {
            self.load_sample(id);
        }
    }
}

#[derive(Clone, Copy)]
enum Cmd {
    Left,
    Right,
    Remove,
    Add(FxKind),
}

fn panel(ui: &mut Ui, color: Color32, f: impl FnOnce(&mut Ui)) {
    let r = egui::Frame::new().fill(PANEL2).stroke(Stroke::new(1.0, LINE)).corner_radius(5.0).inner_margin(8.0).show(ui, |ui| ui.vertical(f));
    let r = r.response.rect;
    ui.painter().hline(r.x_range().shrink(4.0), r.top() + 1.0, Stroke::new(2.0, color));
}

#[allow(clippy::too_many_arguments)]
fn knobs(ui: &mut Ui, specs: &'static [Param], v: &mut [f32], idx: &[usize], cols: usize, color: Color32, auto: &dyn Fn(usize) -> bool, show: &mut dyn FnMut(usize)) {
    ui.spacing_mut().item_spacing = vec2(3.0, 6.0);
    for row in idx.chunks(cols) {
        ui.horizontal(|ui| {
            for &i in row {
                let s = &specs[i];
                let r = if s.choices.is_empty() {
                    knob(ui, s, &mut v[i], color, auto(i))
                } else {
                    choice(ui, s, &mut v[i], i)
                };
                r.context_menu(|ui| {
                    if ui.button(format!("Automate {}", s.name)).clicked() {
                        show(i);
                    }
                    if ui.button("Reset").clicked() {
                        v[i] = s.def;
                    }
                });
            }
        });
    }
}

fn choice(ui: &mut Ui, s: &Param, v: &mut f32, salt: usize) -> egui::Response {
    let w = 78.0;
    ui.allocate_ui(vec2(w, 62.0), |ui| {
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.add_space(1.0);
            ui.label(RichText::new(s.name).size(9.5).color(DIM));
            ui.spacing_mut().button_padding = vec2(4.0, 2.0);
            let mut n = v.round() as usize;
            caption(&egui::ComboBox::from_id_salt(salt).width(w).truncate().selected_text(RichText::new(s.choices[n.min(s.choices.len() - 1)]).size(11.0)).show_ui(ui, |ui| {
                for (i, c) in s.choices.iter().enumerate() {
                    ui.selectable_value(&mut n, i, *c);
                }
            }).response, s.name);
            *v = n as f32;
        });
        ui.interact(ui.min_rect(), ui.scope_id().with("menu"), Sense::hover())
    })
    .inner
}
