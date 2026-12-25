//! Controls for fingers: edit bar, page tabs, playable keyboard, project list.

use super::{anim, widgets::*};
use crate::app::{Action, App, Focus, Tab};
use crate::dsp::drum_for;
use crate::io::{self, FileIn};
use crate::model::*;
use crate::params::InstKind;
use crate::platform::{self, Want};
use egui::{Align2, Color32, Key, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

impl App {
    /// Bigger targets when fingers are used. Called whenever that changes.
    pub(crate) fn touch_style(&self, ctx: &egui::Context) {
        hexa_ui::touch(ctx, self.touch);
    }

    /// What the keyboard and right mouse button do elsewhere.
    pub(crate) fn edit_bar(&mut self, ui: &mut Ui) {
        egui::ScrollArea::horizontal().id_salt("edit").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(self.can_undo(), egui::Button::new("Undo")).clicked() {
                    self.undo();
                }
                if ui.add_enabled(self.can_redo(), egui::Button::new("Redo")).clicked() {
                    self.redo();
                }
                ui.separator();
                let notes = self.show_editor && self.tab == Tab::Clip && self.open_clip.and_then(|c| self.p.clip(c)).is_some_and(|c| c.1.is_midi());
                // Buttons act on what is on screen.
                if self.compact {
                    self.focus = if notes { Focus::Notes } else { Focus::Arrange };
                }
                if self.focus == Focus::Arrange && ui.selectable_label(self.boxing, "Box select").clicked() {
                    self.boxing = !self.boxing;
                }
                let some = if self.focus == Focus::Notes { !self.notes.is_empty() } else { !self.clips.is_empty() };
                let list: [(&str, bool, fn(&mut App)); 6] = [
                    ("Delete", some, App::delete),
                    ("Copy", some, App::copy),
                    ("Paste", true, App::paste),
                    ("Duplicate", some, App::duplicate),
                    ("Split", self.focus == Focus::Arrange, App::split),
                    ("Select all", true, App::select_all),
                ];
                for (n, on, f) in list {
                    if ui.add_enabled(on, egui::Button::new(n)).clicked() {
                        f(self);
                    }
                }
            });
        });
    }

    pub(crate) fn page_tabs(&mut self, ui: &mut Ui) {
        ui.spacing_mut().button_padding.x = 2.0;
        let mut chosen = Rect::NOTHING;
        ui.columns(5, |c| {
            // Beside the pages because it works with each of them.
            let keys = &mut c[4];
            let text = RichText::new("Keys").strong().color(if self.show_keys { ACCENT } else { DIM });
            let size = vec2(keys.available_width(), 32.0);
            if keys.add_sized(size, egui::Button::selectable(self.show_keys, text)).clicked() {
                self.show_keys = !self.show_keys;
                self.play_something();
            }
            for (ui, (tab, name)) in c.iter_mut().zip([(None, "Song"), (Some(Tab::Clip), "Clip"), (Some(Tab::Devices), "Sound"), (Some(Tab::Mixer), "Mixer")]) {
                let on = if self.show_editor { Some(self.tab) == tab } else { tab.is_none() };
                let size = vec2(ui.available_width(), 32.0);
                let text = RichText::new(name).strong().color(if on { ACCENT } else { DIM });
                let r = ui.add_sized(size, egui::Button::selectable(on, text));
                if on {
                    chosen = r.rect;
                }
                if r.clicked() {
                    self.show_editor = tab.is_some();
                    self.tab = tab.unwrap_or(self.tab);
                }
            }
        });
        if chosen.is_positive() {
            anim::underline(ui, "page", chosen);
        }
    }

    /// Piano keys or drum pads that play the selected track, with as many fingers as you like.
    pub(crate) fn play_surface(&mut self, ui: &mut Ui) {
        let drums = self.track.and_then(|t| self.p.track(t)).is_some_and(|t| t.kind == TrackKind::Instrument && t.inst.kind == InstKind::Drums);
        let size = vec2(ui.available_width(), if self.compact { 112.0 } else { 130.0 });
        let (r, _) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let side = Rect::from_min_size(r.min, vec2(if drums { 0.0 } else { 44.0 }, r.height()));
        let area = Rect::from_min_max(pos2(side.right() + if drums { 0.0 } else { 4.0 }, r.top()), r.max);

        // Later entries lie on top.
        let mut keys: Vec<(u8, Rect, String)> = vec![];
        if drums {
            let all: Vec<(u8, &str)> = (35..=59u8).filter_map(|p| drum_for(p).map(|d| (p, d.1))).fold(vec![], |mut v, d| {
                if !v.iter().any(|o: &(u8, &str)| o.1 == d.1) {
                    v.push(d);
                }
                v
            });
            let cols = all.len().div_ceil(2).max(1);
            let (w, h) = (area.width() / cols as f32, area.height() / 2.0);
            for (i, (p, name)) in all.into_iter().enumerate() {
                let at = area.min + vec2((i % cols) as f32 * w, (i / cols) as f32 * h);
                keys.push((p, Rect::from_min_size(at, vec2(w, h)).shrink(2.0), name.into()));
            }
        } else {
            for (i, (label, d)) in [("+", 1), ("-", -1)].into_iter().enumerate() {
                let b = Rect::from_min_size(side.min + vec2(0.0, i as f32 * (side.height() - 40.0)), vec2(44.0, 40.0));
                if ui.put(b, egui::Button::new(label)).on_hover_text("Octave").clicked() {
                    self.octave = (self.octave + d).clamp(0, 8);
                }
            }
            text(ui.painter(), side.center(), Align2::CENTER_CENTER, format!("C{}", self.octave), 13.0, TEXT);
            let whites = (area.width() / 40.0).floor().clamp(7.0, 28.0) as usize;
            let w = area.width() / whites as f32;
            let base = (self.octave + 1) * 12;
            let mut blacks = vec![];
            for i in 0..whites {
                let pc = [0, 2, 4, 5, 7, 9, 11][i % 7];
                let pitch = base + (i / 7 * 12) as i32 + pc;
                if pitch > 127 {
                    break;
                }
                let k = Rect::from_min_size(area.min + vec2(i as f32 * w, 0.0), vec2(w, area.height()));
                keys.push((pitch as u8, k.shrink2(vec2(0.5, 0.0)), if pc == 0 { pitch_name(pitch as u8) } else { String::new() }));
                if !matches!(pc, 4 | 11) && pitch < 127 && i + 1 < whites {
                    blacks.push((pitch as u8 + 1, Rect::from_min_size(pos2(k.right() - w * 0.3, k.top()), vec2(w * 0.6, area.height() * 0.6)), String::new()));
                }
            }
            keys.extend(blacks);
        }
        let hit = |p: egui::Pos2| keys.iter().rev().find(|k| k.1.contains(p)).map(|k| (k.0, k.1));
        // Harder nearer the front edge of a key, as on many touch instruments.
        let force = |p: egui::Pos2, k: Rect| 0.45 + 0.5 * ((p.y - k.top()) / k.height()).clamp(0.0, 1.0);

        let mut now = self.fingers.clone();
        let mut vel = std::collections::BTreeMap::new();
        let covered = ui.ctx().layer_id_at(area.center()).is_some_and(|l| l != ui.layer_id());
        let (events, any_touch) = ui.input(|i| (i.events.clone(), i.any_touches()));
        let mut place = |id: u64, pos: egui::Pos2, down: bool| {
            // A finger that began elsewhere does not play when it slides over.
            let new = hit(pos).filter(|_| down && !covered);
            match new {
                Some((k, r)) => {
                    vel.insert(k, force(pos, r));
                    now.insert(id, k);
                }
                None => {
                    now.remove(&id);
                }
            }
        };
        let mut touched = false;
        for e in &events {
            if let egui::Event::Touch { id, phase, pos, .. } = e {
                touched = true;
                match phase {
                    egui::TouchPhase::Start => place(id.0, *pos, true),
                    egui::TouchPhase::Move if self.fingers.contains_key(&id.0) => place(id.0, *pos, true),
                    egui::TouchPhase::Move => {}
                    _ => place(id.0, *pos, false),
                }
            }
        }
        const MOUSE: u64 = u64::MAX;
        if !any_touch && !touched {
            let (down, press, pos) = ui.input(|i| (i.pointer.primary_down(), i.pointer.primary_pressed(), i.pointer.latest_pos()));
            if let Some(p) = pos.filter(|_| press || self.fingers.contains_key(&MOUSE)) {
                place(MOUSE, p, down);
            }
            now.retain(|k, _| *k == MOUSE);
        }
        let old: std::collections::BTreeSet<u8> = self.fingers.values().copied().collect();
        let new: std::collections::BTreeSet<u8> = now.values().copied().collect();
        self.fingers = now;
        for k in old.difference(&new) {
            self.play_key(*k, 0.0);
        }
        for k in new.difference(&old) {
            self.play_key(*k, vel.get(k).copied().unwrap_or(0.8));
        }

        let p = ui.painter_at(area);
        for (k, r, name) in &keys {
            let on = new.contains(k);
            let black = !drums && matches!(k % 12, 1 | 3 | 6 | 8 | 10);
            let c = match (drums, black) {
                (true, _) => Color32::from_rgb(64, 64, 66),
                (_, true) => Color32::from_rgb(30, 30, 32),
                _ => Color32::from_rgb(214, 218, 226),
            };
            // Lights up at once and fades when let go.
            let lit = anim::follow(ui.ctx(), ui.scope_id().with(("key", *k)), on as u8 as f32, 9.0, on);
            let c = mix(c, ACCENT, lit);
            p.rect(*r, 3.0, c, Stroke::new(1.0, BG), egui::StrokeKind::Inside);
            let ink = if drums && !on { TEXT } else { Color32::from_rgb(32, 32, 34) };
            let (at, a) = if drums { (r.center(), Align2::CENTER_CENTER) } else { (r.center_bottom() - vec2(0.0, 5.0), Align2::CENTER_BOTTOM) };
            text(&p.with_clip_rect(r.intersect(area)), at, a, name, 11.0, ink);
        }
    }
    pub(crate) fn release_fingers(&mut self) {
        for (_, k) in std::mem::take(&mut self.fingers) {
            self.play_key(k, 0.0);
        }
    }

    pub(crate) fn library_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(mut name) = self.naming.take() {
            let mut answer = None;
            egui::Modal::new(egui::Id::unique("naming")).show(ctx, |ui| {
                ui.set_width(300.0);
                ui.heading("Name this project");
                ui.add_space(4.0);
                let e = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY));
                caption(&e, "Project name");
                if !e.has_focus() && !e.lost_focus() && !ui.data(|d| d.get_temp(e.id).unwrap_or(false)) {
                    e.request_focus();
                    ui.data_mut(|d| d.insert_temp(e.id, true));
                }
                if platform::library().contains(&name) && self.name() != name {
                    ui.label(RichText::new("A project with this name exists and will be replaced.").color(ACCENT));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if hexa_ui::primary(ui, &hexa_ui::MUSIC, "Save").clicked() || (e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        answer = Some(false);
                    }
                });
                if answer.is_some() {
                    ui.data_mut(|d| d.remove::<bool>(e.id));
                }
            });
            self.naming = Some(name);
            match answer {
                Some(true) => self.save_named(),
                Some(false) => self.cancel_naming(),
                None => {}
            }
        }
        if !self.show_library {
            return;
        }
        let names = platform::library();
        let mut open = true;
        let mut chosen = None;
        window(ctx, "Projects").open(&mut open).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 60.0).min(400.0));
            if names.is_empty() {
                ui.label(RichText::new("Projects you save will be listed here.").color(DIM));
            }
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 170.0).max(80.0)).auto_shrink([false, true]).show(ui, |ui| {
                for n in &names {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.deleting.as_ref() == Some(n) {
                                if ui.button("Keep").clicked() {
                                    self.deleting = None;
                                }
                                if ui.button(RichText::new("Delete for good").color(RED)).clicked() {
                                    platform::library_delete(n);
                                    let gone = platform::library_path(n);
                                    self.set.recent.retain(|r| *r != gone);
                                    if self.path.as_ref() == Some(&gone) {
                                        self.forget_path();
                                    }
                                    self.deleting = None;
                                }
                            } else if ui.button("Delete").clicked() {
                                self.deleting = Some(n.clone());
                            }
                            let b = egui::Button::new(n).truncate();
                            if ui.add_sized(vec2(ui.available_width(), ui.spacing().interact_size.y), b).clicked() {
                                chosen = Some(FileIn::from(platform::library_path(n).as_path()));
                            }
                        });
                    });
                }
            });
            ui.separator();
            if ui.button("Open a project file...").clicked() {
                platform::pick(Want::Open, "HexaMusic project", io::PROJECT_EXTS, false);
                self.show_library = false;
            }
        });
        if let Some(f) = chosen {
            self.show_library = false;
            self.request(Action::Open(Some(f)));
        } else if !open {
            (self.show_library, self.deleting) = (false, None);
        }
    }
}

/// A dialog that fits small screens.
pub(crate) fn window<'a>(ctx: &egui::Context, title: &'a str) -> egui::Window<'a> {
    let c = ctx.content_rect();
    egui::Window::new(title).collapsible(false).resizable(false).pivot(Align2::CENTER_CENTER).default_pos(c.center()).max_width(c.width() - 24.0)
}
/// Scrolls the contents of a dialog when the screen is too low for them.
pub(crate) fn fit(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    let h = (ui.ctx().content_rect().height() - 80.0).max(100.0);
    egui::ScrollArea::vertical().max_height(h).show(ui, f);
}
