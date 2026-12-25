//! Mixer.

use super::{anim, widgets::*};
use crate::app::{App, Tab};
use crate::model::*;
use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

const W: f32 = 104.0;

impl App {
    pub(crate) fn mixer(&mut self, ui: &mut Ui) {
        let h = ui.available_height();
        ui.horizontal_top(|ui| {
            self.strip(ui, MASTER, h);
            ui.separator();
            egui::ScrollArea::horizontal().id_salt("mixer").auto_shrink(false).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let ids: Vec<Id> = self.p.tracks.iter().map(|t| t.id).collect();
                    for id in ids {
                        self.strip(ui, id, h - 12.0);
                    }
                });
            });
        });
    }

    fn strip(&mut self, ui: &mut Ui, id: Id, h: f32) {
        let buses: Vec<(Id, String)> = self.p.tracks.iter().filter(|t| t.kind == TrackKind::Bus).map(|t| (t.id, t.name.clone())).collect();
        let level = self.levels.get(&id).copied().unwrap_or_default();
        let hold = self.holds.get(&id).copied().unwrap_or_default();
        let selected = self.track == Some(id);
        let (rect, bg) = ui.allocate_exact_size(vec2(W, h), Sense::click());
        let lit = anim::ease_on(ui.ctx(), bg.id.with("lit"), selected);
        ui.painter().rect_filled(rect, 4.0, mix(PANEL2, Color32::from_rgb(55, 55, 57), lit));
        let Some(t) = self.p.track_mut(id) else { return };
        let color = rgb(t.color);
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(W, 4.0)), 2.0, color);
        let mut go = bg.clicked();
        let mut devices = bg.double_clicked();
        let mut peak_reset = false;
        let peak = self.peak;
        let inner = rect.shrink2(vec2(7.0, 8.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("strip", id)).max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        ui.set_clip_rect(ui.clip_rect().intersect(rect));
        let ui = &mut ui;
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        ui.add(egui::Label::new(RichText::new(&t.name).strong().size(12.0)).truncate());

        // Effects, routing and sends give way to the fader when the panel is short.
        let room = h - 200.0;
        let fx_label = match t.fx.iter().filter(|f| f.on).count() {
            0 => "Effects".into(),
            1 => t.fx.iter().find(|f| f.on).map_or(String::new(), |f| f.kind.name().to_string()),
            n => format!("{n} effects"),
        };
        if ui.add_sized(vec2(W - 14.0, 18.0), egui::Button::new(RichText::new(fx_label).size(10.5)).truncate()).on_hover_text("Open this channel's effects").clicked() {
            go = true;
            devices = true;
        }
        if t.kind != TrackKind::Bus {
            let name = |o: Option<Id>| o.and_then(|o| buses.iter().find(|b| b.0 == o)).map_or("Master".into(), |b| b.1.clone());
            ui.push_id("out", |ui| {
                ui.spacing_mut().button_padding = vec2(4.0, 1.0);
                caption(&egui::ComboBox::from_id_salt("o").width(W - 14.0).truncate().selected_text(RichText::new(format!("> {}", name(t.output))).size(10.5)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut t.output, None, "Master");
                    for (b, n) in &buses {
                        ui.selectable_value(&mut t.output, Some(*b), n);
                    }
                }).response, "Output");
            });
            let fit = ((room / 20.0).floor().max(0.0) as usize).min(buses.len());
            for (b, n) in buses.iter().take(fit) {
                ui.horizontal(|ui| {
                    let i = t.sends.iter().position(|s| s.0 == *b);
                    let mut db = i.map_or(-60.0, |i| t.sends[i].1);
                    ui.add_sized(vec2(38.0, 14.0), egui::Label::new(RichText::new(n).size(10.0).color(DIM)).truncate()).on_hover_text(format!("Send to {n}"));
                    if fader(ui, &mut db, vec2(46.0, 14.0), false).changed() {
                        match i {
                            Some(i) if db <= -59.9 => drop(t.sends.remove(i)),
                            Some(i) => t.sends[i].1 = db,
                            None if db > -59.9 => t.sends.push((*b, db)),
                            None => {}
                        }
                    }
                });
            }
        }
        ui.horizontal(|ui| {
            mini_knob(ui, &PAN, &mut t.pan, color);
            toggle(ui, &mut t.mute, "M", BLUE, "Mute");
            if id != MASTER {
                toggle(ui, &mut t.solo, "S", ACCENT, "Solo");
            }
        });
        let space = ui.available_height() - 20.0;
        ui.horizontal(|ui| {
            fader(ui, &mut t.vol_db, vec2(40.0, space.max(40.0)), true);
            let (r, m) = ui.allocate_exact_size(vec2(18.0, space.max(40.0)), Sense::click());
            let bar = Rect::from_min_max(pos2(r.left(), r.top() + 8.0), pos2(r.right(), r.bottom() - 8.0));
            meter(ui.painter(), bar, level, hold, true);
            if id == MASTER {
                let over = peak > 0.999;
                ui.painter().hline(bar.x_range(), bar.bottom() - db_pos(gain_to_db(peak)) * bar.height(), Stroke::new(1.5, if over { RED } else { TEXT }));
                peak_reset = m.on_hover_text(format!("Highest peak {}. Click to reset.", db_text(gain_to_db(peak)))).clicked();
            }
        });
        ui.label(RichText::new(db_text(t.vol_db)).size(10.5).color(DIM));
        if peak_reset {
            self.peak = 0.0;
        }
        if go {
            self.track = Some(id);
        }
        if devices {
            self.tab = Tab::Devices;
        }
    }
}
