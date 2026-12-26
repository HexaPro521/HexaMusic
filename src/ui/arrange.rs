//! The song timeline: track headers, clips and automation.

use super::{anim, widgets::*};
use crate::app::{App, Drag, Focus};
use crate::model::*;
use crate::params::InstKind;
use egui::{Align2, Color32, CursorIcon, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use std::sync::atomic::Ordering::Relaxed;

const RULER: f32 = 34.0;
const ROW: f32 = 66.0;
/// How far from an edge a finger may land.
const FINGER: f32 = 16.0;
const AUTO: f32 = 54.0;
const MUTED: Color32 = Color32::from_rgb(114, 114, 116);

pub enum Kind {
    Move,
    Left,
    Right,
    FadeIn,
    FadeOut,
    Marquee,
    Point { track: Id, target: AutoTarget, index: usize },
}

pub struct View {
    pub ppb: f64,
    pub x: f64,
    pub y: f32,
    pub drag: Option<Drag<Kind>>,
    /// Clip under the pointer when the drag began.
    grabbed: Id,
    loop_from: f64,
    pub lanes: Rect,
    /// (track, top, height without automation) of each row last drawn.
    pub rows: Vec<(Id, f32, f32)>,
    menu: Option<(Id, f64)>,
    /// Two fingers are, or just were, on the screen.
    pinched: bool,
    /// One finger is scrolling.
    panning: bool,
    glide: anim::Glide,
}
impl Default for View {
    fn default() -> Self {
        Self { ppb: 26.0, x: 0.0, y: 0.0, drag: None, grabbed: 0, loop_from: 0.0, lanes: Rect::NOTHING, rows: vec![], menu: None, pinched: false, panning: false, glide: Default::default() }
    }
}
impl View {
    fn beat(&self, x: f32) -> f64 {
        self.x + (x - self.lanes.left()) as f64 / self.ppb
    }
    pub fn px(&self, b: f64) -> f32 {
        self.lanes.left() + ((b - self.x) * self.ppb) as f32
    }
    fn row(&self, y: f32) -> Option<Id> {
        self.rows.iter().rev().find(|r| y >= r.1).map(|r| r.0)
    }
    /// Where a file dropped from Explorer should go.
    pub fn drop_target(&self, p: Option<Pos2>) -> Option<(f64, Option<Id>)> {
        let p = p.filter(|p| self.lanes.contains(*p))?;
        Some((self.beat(p.x).max(0.0), self.row(p.y)))
    }
}

enum Hit {
    Clip(Id, Zone),
    Point(Id, AutoTarget, Option<usize>),
    Empty(Option<Id>),
}
#[derive(PartialEq, Clone, Copy)]
enum Zone {
    Body,
    Left,
    Right,
    FadeIn,
    FadeOut,
}

impl App {
    /// Width of the track headers.
    fn head(&self) -> f32 {
        if self.compact { 138.0 } else { 236.0 }
    }
    pub(crate) fn arrange(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let lanes = Rect::from_min_max(full.min + vec2(self.head(), RULER), full.max - vec2(0.0, 12.0));
        let ruler = Rect::from_min_max(pos2(lanes.left(), full.top()), pos2(lanes.right(), lanes.top()));
        self.arr.lanes = lanes;

        let mut y = 0.0;
        let mut places = vec![];
        for t in &self.p.tracks {
            let auto = t.auto_view.is_some() as u8 as f32;
            places.push((t.id, y, auto));
            y += ROW + AUTO * auto;
        }
        let content = y + 44.0;
        let y = lanes.top() - self.arr.y + y;
        let rows = self.motion.rows(ui.ctx(), &places);
        self.arr.rows = places.iter().zip(&rows).map(|(p, r)| (p.0, lanes.top() - self.arr.y + r.y, ROW)).collect();
        self.scroll(ui, full, content);
        self.follow_playhead(ui.ctx(), lanes.width());

        let bg = ui.painter_at(full);
        bg.rect_filled(full, 0.0, BG);
        self.lanes(ui, lanes, &rows);
        self.ruler(ui, ruler);
        self.headers(ui, Rect::from_min_max(pos2(full.left(), lanes.top()), pos2(lanes.left(), full.bottom())), y, &rows);
        let corner = Rect::from_min_max(full.min, pos2(lanes.left(), lanes.top()));
        bg.rect_filled(corner, 0.0, PANEL);
        self.track_buttons(ui, corner);
        let bar = Rect::from_min_max(pos2(lanes.left(), lanes.bottom()), full.max);
        let total = self.p.end().max(64.0) + 32.0;
        hscroll(ui, bar, "arr-scroll", &mut self.arr.x, lanes.width() as f64 / self.arr.ppb, total);
        bg.vline(lanes.left(), full.y_range(), Stroke::new(1.0, LINE));
    }

    fn scroll(&mut self, ui: &Ui, area: Rect, content: f32) {
        let two = ui.input(|i| i.multi_touch()).filter(|m| area.contains(m.center_pos) && ui.is_enabled());
        if let Some(m) = two {
            // The first finger may have begun to move something; two fingers only look around.
            if let Some(d) = self.arr.drag.take()
                && !matches!(d.kind, Kind::Marquee)
            {
                self.p = *d.base;
            }
            let at = self.arr.beat(m.center_pos.x - m.translation_delta.x);
            self.arr.ppb = (self.arr.ppb * m.zoom_delta as f64).clamp(1.0, 400.0);
            self.arr.x = at - (m.center_pos.x - self.arr.lanes.left()) as f64 / self.arr.ppb;
            self.arr.y -= m.translation_delta.y;
            self.arr.pinched = true;
        } else if !ui.input(|i| i.any_touches()) {
            self.arr.pinched = false;
        }
        if two.is_none() && ui.rect_contains_pointer(area) {
            let (d, z, ptr) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.hover_pos()));
            if z != 1.0
                && let Some(p) = ptr
            {
                let at = self.arr.beat(p.x);
                self.arr.ppb = (self.arr.ppb * z as f64).clamp(1.0, 400.0);
                self.arr.x = at - (p.x - self.arr.lanes.left()) as f64 / self.arr.ppb;
            } else {
                self.arr.x -= d.x as f64 / self.arr.ppb;
                self.arr.y -= d.y;
            }
        }
        self.arr.x = self.arr.x.max(0.0);
        self.arr.y = self.arr.y.clamp(0.0, (content - self.arr.lanes.height()).max(0.0));
    }
    fn follow_playhead(&mut self, ctx: &egui::Context, width: f32) {
        let mut to = None;
        if self.follow && self.playing() && self.arr.drag.is_none() {
            let (b, view) = (self.beat(), width as f64 / self.arr.ppb);
            if b > self.arr.x + view * 0.95 || b < self.arr.x {
                to = Some((b - view * 0.05).max(0.0));
            }
        }
        self.arr.glide.step(ctx, &mut self.arr.x, to, self.arr.ppb);
    }

    fn ruler(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter_at(r);
        p.rect_filled(r, 0.0, PANEL);
        let strip = Rect::from_min_max(r.min, pos2(r.right(), r.top() + 13.0));
        let bars = Rect::from_min_max(pos2(r.left(), strip.bottom()), r.max);
        p.rect_filled(strip, 0.0, Color32::from_rgb(27, 27, 29));
        let (a, b) = self.p.loop_range;
        let c = mix(Color32::from_rgb(88, 84, 76), ACCENT, anim::ease_on(ui.ctx(), ui.scope_id().with("loop-on"), self.p.loop_on));
        let lr = Rect::from_x_y_ranges(self.arr.px(a)..=self.arr.px(b), strip.y_range().shrink(2.0));
        p.rect_filled(lr, 2.0, c);
        bar_labels(&p, bars, self.arr.x, self.arr.ppb, self.p.bar());

        let s = ui.interact(strip, ui.scope_id().with("loop"), Sense::click_and_drag());
        let s = s.on_hover_text("Drag to set the loop. Click to turn it on or off (L).").on_hover_cursor(CursorIcon::ResizeHorizontal);
        if s.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let at = self.arr.beat(p.x);
            // Grab an existing edge, or start a new range.
            let near = 7.0 / self.arr.ppb;
            self.arr.loop_from = if (at - a).abs() < near { b } else if (at - b).abs() < near { a } else { self.snap(at) };
        }
        if s.dragged()
            && let Some(p) = s.interact_pointer_pos()
        {
            let (f, t) = (self.arr.loop_from, self.snap(self.arr.beat(p.x)).max(0.0));
            if (t - f).abs() > 0.05 {
                self.p.loop_range = (f.min(t), f.max(t));
                self.p.loop_on = true;
            }
        } else if s.clicked() {
            self.p.loop_on = !self.p.loop_on;
        }
        let s = ui.interact(bars, ui.scope_id().with("seek"), Sense::click_and_drag());
        if s.is_pointer_button_down_on()
            && ui.input(|i| i.pointer.any_pressed() || i.pointer.is_moving())
            && self.rec.is_none()
            && let Some(p) = s.interact_pointer_pos()
        {
            self.seek(self.snap(self.arr.beat(p.x)));
        }
        let x = self.arr.px(self.beat());
        p.add(egui::Shape::convex_polygon(vec![pos2(x - 6.0, r.bottom() - 9.0), pos2(x + 6.0, r.bottom() - 9.0), pos2(x, r.bottom())], TEXT, Stroke::NONE));
        p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, LINE));
    }

    // -------------------------------------------------------------- headers

    fn track_buttons(&mut self, ui: &mut Ui, r: Rect) {
        ui.scope_builder(UiBuilder::new().max_rect(r.shrink2(vec2(8.0, 6.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.menu_button("+ Add track", |ui| {
                    for (k, n) in [(TrackKind::Instrument, "Instrument track"), (TrackKind::Audio, "Audio track"), (TrackKind::Bus, "Bus (group or effect return)")] {
                        if ui.button(n).clicked() {
                            self.add_track(k);
                        }
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !self.compact {
                        toggle(ui, &mut self.follow, "Follow", ACCENT, "Scroll along with the playhead");
                    }
                });
            });
        });
    }

    fn headers(&mut self, ui: &mut Ui, area: Rect, end: f32, at: &[anim::Row]) {
        let clip = ui.clip_rect().intersect(area);
        ui.painter_at(area).rect_filled(area, 0.0, PANEL);
        let rows = self.arr.rows.clone();
        for (i, (id, y, _)) in rows.iter().copied().enumerate() {
            let Some(row) = at.get(i) else { continue };
            let r = Rect::from_min_size(pos2(area.left() - 30.0 * (1.0 - row.shown), y), vec2(self.head(), ROW + AUTO * row.auto));
            if !r.intersects(area) || self.p.tracks.get(i).is_none_or(|t| t.id != id) {
                continue;
            }
            let mut child = ui.new_child(UiBuilder::new().id_salt(("head", id)).max_rect(r));
            child.set_clip_rect(clip.intersect(r));
            child.set_opacity(row.shown);
            self.header(&mut child, r, i);
        }
        if rows.is_empty() {
            text(&ui.painter_at(area), pos2(area.center().x, end + 30.0), Align2::CENTER_CENTER, "Add a track to begin", 13.0, DIM);
        }
    }

    fn header(&mut self, ui: &mut Ui, r: Rect, i: usize) {
        let id = self.p.tracks[i].id;
        let bg = ui.interact(r, ui.scope_id().with("bg"), if self.touch { Sense::click_and_drag() } else { Sense::click() });
        if bg.dragged() {
            self.arr.y -= bg.drag_delta().y;
        }
        let narrow = self.compact;
        if bg.clicked() {
            self.select_track(id);
        }
        if bg.double_clicked() {
            self.renaming = Some(id);
        }
        let selected = self.track == Some(id);
        let color = rgb(self.p.tracks[i].color);
        let p = ui.painter().clone();
        let lit = anim::ease_on(ui.ctx(), ui.scope_id().with("lit"), selected);
        p.rect_filled(r.shrink2(vec2(0.0, 0.5)), 0.0, mix(PANEL, Color32::from_rgb(52, 52, 54), lit));
        p.rect_filled(Rect::from_min_size(r.min, vec2(5.0, r.height() - 1.0)), 0.0, color);
        p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, LINE));
        let m = Rect::from_min_size(pos2(r.right() - 13.0, r.top() + 5.0), vec2(7.0, ROW - 11.0));
        meter(&p, m, self.levels.get(&id).copied().unwrap_or_default(), self.holds.get(&id).copied().unwrap_or_default(), true);

        let mut menu = None;
        bg.context_menu(|ui| self.track_menu(ui, i, &mut menu));

        let inner = Rect::from_min_max(r.min + vec2(12.0, 5.0), pos2(r.right() - 18.0, r.top() + ROW - 4.0));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            let big = self.touch;
            ui.spacing_mut().item_spacing = vec2(if narrow { 2.0 } else { 4.0 }, 5.0);
            if narrow {
                ui.spacing_mut().interact_size.y = 18.0;
            }
            let rename = self.renaming == Some(id);
            let t = &mut self.p.tracks[i];
            ui.horizontal(|ui| {
                ui.set_height(20.0);
                if rename {
                    let e = ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(if narrow { 100.0 } else { 150.0 }));
                    if e.lost_focus() {
                        self.renaming = None;
                    } else {
                        e.request_focus();
                    }
                } else {
                    let kind = match t.kind {
                        TrackKind::Audio => "Audio",
                        TrackKind::Bus => "Bus",
                        TrackKind::Instrument => match t.inst.kind {
                            InstKind::Drums => "Drums",
                            InstKind::Synth => "Synth",
                            InstKind::Sampler => "Sampler",
                            InstKind::SoundFont => "SoundFont",
                        },
                    };
                    let name = egui::RichText::new(&t.name).size(13.5).strong();
                    ui.add(egui::Label::new(name).truncate().sense(Sense::hover())).on_hover_text(format!("{kind} track. Double-click to rename, right-click for more."));
                }
            });
            ui.horizontal(|ui| {
                toggle(ui, &mut t.mute, "M", BLUE, "Mute");
                toggle(ui, &mut t.solo, "S", ACCENT, "Solo");
                if t.kind != TrackKind::Bus {
                    let tip = if t.kind == TrackKind::Audio { "Arm: record the audio input here" } else { "Arm: record and play notes here" };
                    toggle(ui, &mut t.armed, "R", RED, tip);
                }
                let mut on = t.auto_view.is_some();
                if toggle(ui, &mut on, "A", GREEN, "Show automation").changed() {
                    let first = t.auto.iter().find(|l| !l.points.is_empty()).map_or(AutoTarget::Volume, |l| l.target);
                    t.auto_view = on.then_some(first);
                }
                // Volume and pan are in the mixer when there is no room here.
                if !narrow {
                    fader(ui, &mut t.vol_db, vec2(if big { 48.0 } else { 72.0 }, 18.0), false);
                    mini_knob(ui, &PAN, &mut t.pan, color);
                }
            });
        });

        if let Some(target) = self.p.tracks[i].auto_view {
            let a = Rect::from_min_max(pos2(r.left() + 12.0, r.top() + ROW), pos2(r.right() - 8.0, r.top() + ROW + AUTO - 4.0));
            ui.scope_builder(UiBuilder::new().max_rect(a), |ui| {
                let t = &mut self.p.tracks[i];
                let mut pick = target;
                caption(&egui::ComboBox::from_id_salt("target").width(a.width() - 10.0).truncate().selected_text(t.param_label(target)).height(360.0).show_ui(ui, |ui| {
                    for o in targets(t) {
                        let mark = if t.lane(o).is_some_and(|l| !l.points.is_empty()) { "* " } else { "" };
                        let label = format!("{mark}{}", t.param_label(o));
                        ui.selectable_value(&mut pick, o, label);
                    }
                }).response, "Automated parameter");
                if t.param(pick).is_some() {
                    t.auto_view = Some(pick);
                } else {
                    t.auto_view = Some(AutoTarget::Volume);
                }
                if t.lane(pick).is_some_and(|l| !l.points.is_empty()) && ui.small_button("Clear lane").clicked() {
                    t.auto.retain(|l| l.target != pick);
                }
            });
        }
        if ui.ui_contains_pointer() && ui.input(|i| i.pointer.primary_pressed()) {
            self.select_track(id);
        }
        match menu {
            Some(TrackCmd::Delete) => self.delete_track(id),
            Some(TrackCmd::Duplicate) => self.track = self.p.duplicate_track(id).or(self.track),
            Some(TrackCmd::Up) if i > 0 => self.p.tracks.swap(i, i - 1),
            Some(TrackCmd::Down) if i + 1 < self.p.tracks.len() => self.p.tracks.swap(i, i + 1),
            Some(TrackCmd::Rename) => self.renaming = Some(id),
            Some(TrackCmd::Color(c)) => self.p.tracks[i].color = c,
            _ => {}
        }
    }

    fn track_menu(&mut self, ui: &mut Ui, i: usize, out: &mut Option<TrackCmd>) {
        self.track = Some(self.p.tracks[i].id);
        for (n, c) in [("Rename", TrackCmd::Rename), ("Duplicate track", TrackCmd::Duplicate), ("Move up", TrackCmd::Up), ("Move down", TrackCmd::Down)] {
            if ui.button(n).clicked() {
                *out = Some(c);
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for c in COLORS {
                let (r, s) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::click());
                ui.painter().rect_filled(r, 3.0, rgb(c));
                if s.clicked() {
                    *out = Some(TrackCmd::Color(c));
                    ui.close();
                }
            }
        });
        ui.separator();
        if ui.button("Delete track").clicked() {
            *out = Some(TrackCmd::Delete);
        }
    }

    // ---------------------------------------------------------------- lanes

    fn lanes(&mut self, ui: &mut Ui, area: Rect, at: &[anim::Row]) {
        let p = ui.painter_at(area);
        for (i, &(id, y, h)) in self.arr.rows.iter().enumerate() {
            let lit = anim::ease_on(ui.ctx(), ui.scope_id().with(("lane", id)), self.track == Some(id));
            let c = mix(BG, mix(Color32::from_rgb(25, 25, 27), Color32::from_rgb(30, 30, 32), lit), at[i].shown);
            p.rect_filled(Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), h)), 0.0, c);
            if at[i].auto > 0.0 {
                p.rect_filled(Rect::from_min_size(pos2(area.left(), y + h), vec2(area.width(), AUTO * at[i].auto)), 0.0, Color32::from_rgb(20, 20, 22));
            }
        }
        grid(&p, area, self.arr.x, self.arr.ppb, self.p.bar(), self.p.beat_len(), self.grid());
        if self.p.loop_on {
            let (a, b) = self.p.loop_range;
            p.rect_filled(Rect::from_x_y_ranges(self.arr.px(a)..=self.arr.px(b), area.y_range()), 0.0, ACCENT.gamma_multiply(0.045));
        }

        let r = ui.interact(area, ui.scope_id().with("lanes"), Sense::click_and_drag());
        self.lane_input(ui, &r);

        let mut stage = std::mem::take(&mut self.motion.clips);
        stage.start(ui.ctx(), 0);
        let up = area.top() - self.arr.y;
        for (i, &(id, y, h)) in self.arr.rows.iter().enumerate() {
            let t = &self.p.tracks[i];
            for c in &t.clips {
                // The clips of a song that was just opened arrive from the top left.
                let wait = -(i as f32 * 0.2 + (c.start - self.arr.x).max(0.0) as f32 * 0.02).min(3.0);
                let color = if c.muted { MUTED } else { rgb(t.color) };
                let pose = stage.place(c.id, id, c.start, c.len_beats(self.p.bpm), y - up, color, wait);
                let (x, top) = (self.arr.px(c.start + pose.dx), y + pose.dy);
                let w = self.arr.px(c.end(self.p.bpm)) - self.arr.px(c.start);
                let rect = Rect::from_x_y_ranges(x..=x + w, top + 1.0..=top + h - 2.0);
                if rect.intersects(area) {
                    let mut p = p.clone();
                    p.multiply_opacity(pose.size);
                    self.draw_clip(&p, area, rect.shrink2(vec2(0.0, h * 0.3 * (1.0 - pose.size))), t, c);
                }
            }
            if let Some(target) = t.auto_view {
                let r = Rect::from_min_size(pos2(area.left(), y + h), vec2(area.width(), AUTO));
                let mut p = p.with_clip_rect(area.intersect(Rect::from_min_size(r.min, vec2(r.width(), AUTO * at[i].auto))));
                p.multiply_opacity(at[i].auto);
                self.draw_auto(&p, r, t, target);
            }
            p.hline(area.x_range(), y + h - 0.5, Stroke::new(1.0, LINE_SOFT));
        }
        stage.finish(ui.ctx());
        for g in &stage.ghosts {
            let y = up + g.y + ROW * 0.3 * (1.0 - g.left);
            let r = Rect::from_x_y_ranges(self.arr.px(g.x)..=self.arr.px(g.x + g.len), y + 1.0..=y + ROW * (0.4 + 0.6 * g.left) - 2.0);
            p.rect_filled(r, 3.0, g.color.gamma_multiply(0.4 * g.left));
        }
        self.motion.clips = stage;
        // Growing region while recording.
        if let Some(rec) = &self.rec {
            for (i, &(_, y, h)) in self.arr.rows.iter().enumerate() {
                if self.p.tracks[i].armed {
                    let x = Rect::from_x_y_ranges(self.arr.px(rec.from)..=self.arr.px(self.beat()), y + 1.0..=y + h - 2.0);
                    p.rect(x, 3.0, RED.gamma_multiply(0.25), Stroke::new(1.0, RED), StrokeKind::Inside);
                }
            }
        }
        if let Some(d) = &self.arr.drag
            && matches!(d.kind, Kind::Marquee)
            && let Some(at) = r.interact_pointer_pos()
        {
            p.rect(Rect::from_two_pos(d.from, at), 0.0, ACCENT.gamma_multiply(0.1), Stroke::new(1.0, ACCENT), StrokeKind::Middle);
        }
        let x = self.arr.px(self.beat());
        let c = if self.rec.is_some() { RED } else { TEXT };
        anim::trail(&p, x, area.y_range(), c, anim::ease_on(ui.ctx(), ui.scope_id().with("trail"), self.playing()));
        p.vline(x, area.y_range(), Stroke::new(1.5, c));
        if self.p.end() == 0.0 && self.rec.is_none() && self.jobs.is_empty() {
            let msg = if self.touch {
                "Double-tap an instrument lane to add a clip.\nTo hear a finished song, choose Menu > File > Open demo song."
            } else {
                "Double-click an instrument lane to add a MIDI clip, or drop audio and MIDI files here.\nTo hear a finished song, choose File > Open demo song."
            };
            // In as many lines as a phone needs.
            let mut job = egui::text::LayoutJob::simple(msg.into(), egui::FontId::proportional(13.0), DIM, area.width() - 24.0);
            job.halign = egui::Align::Center;
            let g = p.layout_job(job);
            p.galley(area.center_bottom() - vec2(0.0, 34.0 + g.size().y), g, DIM);
        }
    }

    fn draw_clip(&self, p: &egui::Painter, area: Rect, r: Rect, t: &Track, c: &Clip) {
        let color = if c.muted { MUTED } else { rgb(t.color) };
        let sel = self.clips.contains(&c.id);
        let lit = anim::ease_on(p.ctx(), egui::Id::unique(("clip", c.id)), sel);
        let fill = mix(BG, color, 0.32 + 0.18 * lit);
        let p = p.with_clip_rect(r.expand(1.0).intersect(p.clip_rect()));
        p.rect_filled(r, 3.0, fill);
        let title = Rect::from_min_size(r.min, vec2(r.width(), 14.0));
        p.rect_filled(title, 3.0, mix(BG, color, 0.75 + 0.25 * lit));
        let body = Rect::from_min_max(pos2(r.left(), title.bottom() + 2.0), r.max - vec2(0.0, 3.0));
        let ink = mix(color, Color32::WHITE, 0.45);
        let vis = body.x_range().intersection(area.x_range());
        match &c.kind {
            ClipKind::Midi { len, notes } => {
                let play = self.beat() - c.start;
                let live = self.playing() && !c.muted && !t.mute && (0.0..len + 1.0).contains(&play);
                let moving = anim::on(p.ctx());
                let (lo, hi) = notes.iter().fold((127, 0), |a, n| (a.0.min(n.pitch), a.1.max(n.pitch)));
                let (lo, hi) = (lo.saturating_sub(2) as f32, hi as f32 + 2.0);
                let h = (body.height() / (hi - lo).max(12.0)).clamp(1.5, 5.0);
                for n in notes.iter().filter(|n| n.start >= 0.0 && n.start < *len) {
                    let x = r.left() + (n.start * self.arr.ppb) as f32;
                    let w = ((n.len.min(len - n.start) * self.arr.ppb) as f32 - 1.0).max(1.5);
                    if x + w < vis.min || x > vis.max {
                        continue;
                    }
                    let y = body.bottom() - (n.pitch as f32 - lo) / (hi - lo) * body.height();
                    let g = if live { anim::glow(moving, play, n.start, n.len.min(len - n.start), 60.0 / self.p.bpm) } else { 0.0 };
                    p.rect_filled(Rect::from_min_size(pos2(x, y - h / 2.0), vec2(w, h)).expand(g), 0.0, mix(ink, Color32::WHITE, g));
                }
            }
            ClipKind::Audio { source, offset, len, speed, fade_in, fade_out } => {
                let Some(src) = self.p.sources.get(source) else { return };
                let spp = 60.0 / self.p.bpm / self.arr.ppb; // seconds per pixel
                let (mid, half) = (body.center().y, body.height() / 2.0);
                let g = db_to_gain(c.gain_db);
                let mut x = vis.min.floor();
                while x < vis.max {
                    let s = (x - r.left()) as f64 * spp;
                    let (lo, hi) = src.0.peak(offset + s * speed, offset + (s + spp) * speed);
                    let mut g = g;
                    if s < *fade_in {
                        g *= (s / fade_in).max(0.0) as f32;
                    }
                    if len - s < *fade_out {
                        g *= ((len - s) / fade_out).max(0.0) as f32;
                    }
                    let (a, b) = (mid - (hi * g).clamp(-1.0, 1.0) * half, mid - (lo * g).clamp(-1.0, 1.0) * half);
                    p.vline(x + 0.5, a..=b.max(a + 1.0), Stroke::new(1.0, ink));
                    x += 1.0;
                }
                let line = Stroke::new(1.0, TEXT);
                let (fi, fo) = ((fade_in / spp) as f32, (fade_out / spp) as f32);
                if fi > 0.0 {
                    p.line_segment([body.left_bottom(), pos2(r.left() + fi, body.top())], line);
                }
                if fo > 0.0 {
                    p.line_segment([body.right_bottom(), pos2(r.right() - fo, body.top())], line);
                }
                if sel {
                    p.circle_filled(pos2(r.left() + fi.max(4.0), body.top() + 1.0), 3.5, TEXT);
                    p.circle_filled(pos2(r.right() - fo.max(4.0), body.top() + 1.0), 3.5, TEXT);
                }
            }
        }
        let x = title.left().max(area.left()) + 4.0;
        text(&p, pos2(x, title.center().y), Align2::LEFT_CENTER, &c.name, 10.5, Color32::from_rgb(18, 18, 20));
        if lit > 0.0 {
            p.rect_stroke(r, 3.0, Stroke::new(1.5, TEXT.gamma_multiply(lit)), StrokeKind::Inside);
        }
    }

    fn draw_auto(&self, p: &egui::Painter, r: Rect, t: &Track, target: AutoTarget) {
        let Some((spec, now)) = t.param(target) else { return };
        let y = |v: f32| r.bottom() - 5.0 - v * (r.height() - 10.0);
        let color = rgb(t.color);
        let pts = t.lane(target).map_or(&[][..], |l| &l.points);
        if pts.is_empty() {
            p.hline(r.x_range(), y(spec.to_norm(now)), Stroke::new(1.0, color.gamma_multiply(0.4)));
            text(p, r.left_top() + vec2(8.0, 4.0), Align2::LEFT_TOP, "Click to add automation points", 10.0, DIM);
            return;
        }
        let mut line = vec![pos2(r.left(), y(t.lane(target).and_then(|l| l.value(self.arr.x)).unwrap_or(0.0)))];
        line.extend(pts.iter().map(|q| pos2(self.arr.px(q.0), y(q.1))).filter(|q| r.x_range().contains(q.x)));
        let end = self.arr.beat(r.right());
        line.push(pos2(r.right(), y(t.lane(target).and_then(|l| l.value(end)).unwrap_or(0.0))));
        p.line(line, Stroke::new(1.5, color));
        for q in pts {
            let at = pos2(self.arr.px(q.0), y(q.1));
            if r.x_range().contains(at.x) {
                p.circle(at, 4.0, BG, Stroke::new(1.5, color));
                if p.ctx().pointer_hover_pos().is_some_and(|m| m.distance(at) < 8.0) {
                    text(p, at + vec2(8.0, 0.0), Align2::LEFT_CENTER, spec.format(spec.from_norm(q.1)), 10.5, TEXT);
                }
            }
        }
    }

    // ---------------------------------------------------------------- input

    fn hit(&self, at: Pos2) -> Hit {
        let near_point = if self.touch { FINGER } else { 9.0 };
        let near_dot = if self.touch { FINGER } else { 7.0 };
        let Some(i) = self.arr.rows.iter().rposition(|r| at.y >= r.1) else { return Hit::Empty(None) };
        let (id, y, h) = self.arr.rows[i];
        let t = &self.p.tracks[i];
        if at.y >= y + h {
            let Some(target) = t.auto_view.filter(|_| at.y < y + h + AUTO) else { return Hit::Empty(None) };
            let pts = t.lane(target).map_or(&[][..], |l| &l.points);
            let near = |q: &(f64, f32)| pos2(self.arr.px(q.0), auto_y(y + h, q.1)).distance(at);
            let best = (0..pts.len()).min_by(|&a, &b| near(&pts[a]).total_cmp(&near(&pts[b])));
            return Hit::Point(id, target, best.filter(|&b| near(&pts[b]) < near_point));
        }
        // Later clips are drawn on top.
        for c in t.clips.iter().rev() {
            let (a, b) = (self.arr.px(c.start), self.arr.px(c.end(self.p.bpm)));
            if at.x < a || at.x > b {
                continue;
            }
            if let ClipKind::Audio { fade_in, fade_out, .. } = c.kind
                && self.clips.contains(&c.id)
                && b - a > 30.0
            {
                let px = self.p.bpm / 60.0 * self.arr.ppb;
                let hy = y + 18.0;
                if at.distance(pos2(a + ((fade_in * px) as f32).max(4.0), hy)) < near_dot {
                    return Hit::Clip(c.id, Zone::FadeIn);
                }
                if at.distance(pos2(b - ((fade_out * px) as f32).max(4.0), hy)) < near_dot {
                    return Hit::Clip(c.id, Zone::FadeOut);
                }
            }
            let edge = ((b - a) * 0.25).min(if self.touch { FINGER } else { 7.0 });
            let z = if at.x < a + edge { Zone::Left } else if at.x > b - edge { Zone::Right } else { Zone::Body };
            return Hit::Clip(c.id, z);
        }
        Hit::Empty(Some(id))
    }

    fn lane_input(&mut self, ui: &mut Ui, r: &egui::Response) {
        if self.arr.pinched {
            return;
        }
        let mods = ui.input(|i| i.modifiers);
        if self.arr.drag.is_none()
            && let Some(at) = r.hover_pos()
        {
            let icon = match self.hit(at) {
                Hit::Clip(_, Zone::Left | Zone::Right) => CursorIcon::ResizeHorizontal,
                Hit::Clip(_, Zone::FadeIn | Zone::FadeOut) => CursorIcon::Crosshair,
                Hit::Clip(..) => CursorIcon::Grab,
                Hit::Point(..) => CursorIcon::Crosshair,
                Hit::Empty(_) => CursorIcon::Default,
            };
            ui.ctx().set_cursor_icon(icon);
        }
        // Selection happens on press so a drag moves what was grabbed.
        if r.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) {
            self.focus = Focus::Arrange;
            if let Some(at) = r.interact_pointer_pos() {
                match self.hit(at) {
                    Hit::Clip(id, _) => {
                        self.track = self.p.clip(id).map(|c| self.p.tracks[c.0].id);
                        // Shift toggles; Ctrl only adds, because Ctrl-drag copies.
                        if mods.command || (mods.shift && !self.clips.remove(&id)) {
                            self.clips.insert(id);
                        } else if !mods.shift && !self.clips.contains(&id) {
                            self.clips = [id].into();
                        }
                        self.open_quietly(id);
                    }
                    Hit::Empty(t) => {
                        // A finger may be about to scroll; a tap clears below.
                        if !mods.shift && !mods.command && !self.touch {
                            self.clips.clear();
                        }
                        self.track = t.or(self.track);
                    }
                    Hit::Point(t, ..) => self.track = Some(t),
                }
            }
        }
        // One finger on empty space scrolls, unless asked to select.
        let empty = |a: &Self| ui.input(|i| i.pointer.press_origin()).is_some_and(|p| matches!(a.hit(p), Hit::Empty(_)));
        let pan = self.touch && !self.boxing && self.arr.drag.is_none();
        if pan && r.dragged_by(PointerButton::Primary) && (self.arr.panning || (r.drag_started() && empty(self))) {
            let d = r.drag_delta();
            self.arr.panning = true;
            self.arr.x = (self.arr.x - d.x as f64 / self.arr.ppb).max(0.0);
            self.arr.y -= d.y;
            return;
        }
        self.arr.panning = false;
        if r.drag_started_by(PointerButton::Primary)
            && let Some(from) = ui.input(|i| i.pointer.press_origin())
        {
            let base = Box::new(self.p.clone());
            let kind = match self.hit(from) {
                Hit::Clip(id, z) => {
                    self.arr.grabbed = id;
                    match z {
                        Zone::Body => Kind::Move,
                        Zone::Left => Kind::Left,
                        Zone::Right => Kind::Right,
                        Zone::FadeIn => Kind::FadeIn,
                        Zone::FadeOut => Kind::FadeOut,
                    }
                }
                Hit::Point(track, target, i) => {
                    let index = i.unwrap_or_else(|| self.add_point(track, target, from));
                    Kind::Point { track, target, index }
                }
                Hit::Empty(_) => Kind::Marquee,
            };
            // A point added just now must survive restoring the base.
            let base = if matches!(kind, Kind::Point { .. }) { Box::new(self.p.clone()) } else { base };
            self.arr.drag = Some(Drag { kind, base, from });
        }
        if let Some(d) = self.arr.drag.take()
            && let Some(at) = ui.input(|i| i.pointer.latest_pos())
        {
            if r.dragged_by(PointerButton::Primary) {
                // Keep going when the pointer reaches the side of the window.
                let edge = if at.x > self.arr.lanes.right() - 12.0 { 1.0 } else if at.x < self.arr.lanes.left() + 4.0 { -1.0 } else { 0.0 };
                if edge != 0.0 {
                    self.arr.x = (self.arr.x + edge * 8.0 / self.arr.ppb).max(0.0);
                    ui.ctx().request_repaint();
                }
                self.drag_clips(&d, at, mods);
                self.arr.drag = Some(d);
            }
        }
        if r.double_clicked()
            && let Some(at) = r.interact_pointer_pos()
        {
            match self.hit(at) {
                Hit::Clip(id, _) => self.open(id),
                Hit::Empty(Some(t)) => self.new_midi_clip(t, self.arr.beat(at.x)),
                _ => {}
            }
        } else if r.clicked()
            && let Some(at) = r.interact_pointer_pos()
        {
            match self.hit(at) {
                Hit::Point(t, target, None) => {
                    self.add_point(t, target, at);
                }
                Hit::Empty(_) if self.touch => self.clips.clear(),
                _ => {}
            }
        }
        if r.secondary_clicked()
            && let Some(at) = r.interact_pointer_pos()
        {
            self.arr.menu = match self.hit(at) {
                Hit::Clip(id, _) => Some((id, self.arr.beat(at.x))),
                Hit::Point(t, target, Some(i)) => {
                    if let Some(t) = self.p.track_mut(t) {
                        t.lane_mut(target).points.remove(i);
                    }
                    None
                }
                Hit::Empty(Some(t)) => Some((t, self.arr.beat(at.x))),
                _ => None,
            };
        }
        if let Some((id, beat)) = self.arr.menu {
            r.context_menu(|ui| self.lane_menu(ui, id, beat));
        }
    }
    /// Show a clip in the editor without switching to that tab.
    fn open_quietly(&mut self, id: Id) {
        let was = (self.tab, self.show_editor);
        self.open(id);
        (self.tab, self.show_editor) = was;
    }
    fn add_point(&mut self, track: Id, target: AutoTarget, at: Pos2) -> usize {
        let beat = self.snap(self.arr.beat(at.x)).max(0.0);
        let top = self.arr.rows.iter().find(|r| r.0 == track).map_or(0.0, |r| r.1 + r.2);
        let v = auto_v(top, at.y);
        let Some(t) = self.p.track_mut(track) else { return 0 };
        let pts = &mut t.lane_mut(target).points;
        let i = pts.partition_point(|p| p.0 <= beat);
        pts.insert(i, (beat, v));
        i
    }
    pub(crate) fn new_midi_clip(&mut self, track: Id, beat: f64) {
        if self.p.track(track).is_none_or(|t| t.kind != TrackKind::Instrument) {
            return;
        }
        let bar = self.p.bar();
        let start = (beat / bar).floor().max(0.0) * bar;
        let name = self.p.track(track).map_or(String::new(), |t| t.name.clone());
        let c = self.p.midi_clip(&name, start, bar * 2.0);
        let id = c.id;
        if let Some(t) = self.p.track_mut(track) {
            t.clips.push(c);
        }
        self.clips = [id].into();
        self.open(id);
    }

    fn drag_clips(&mut self, d: &Drag<Kind>, at: Pos2, mods: egui::Modifiers) {
        let bpm = d.base.bpm;
        // Alt suspends the grid.
        let snap = |a: &Self, b: f64| if mods.alt { b } else { a.snap(b) };
        let delta = (at.x - d.from.x) as f64 / self.arr.ppb;
        if matches!(d.kind, Kind::Marquee) {
            let area = Rect::from_two_pos(d.from, at);
            let mut sel = std::collections::BTreeSet::new();
            for (i, &(_, y, h)) in self.arr.rows.iter().enumerate() {
                for c in &self.p.tracks[i].clips {
                    let r = Rect::from_x_y_ranges(self.arr.px(c.start)..=self.arr.px(c.end(bpm)), y..=y + h);
                    if r.intersects(area) {
                        sel.insert(c.id);
                    }
                }
            }
            self.clips = sel;
            return;
        }
        if let Kind::Point { track, target, index } = d.kind {
            self.p = (*d.base).clone();
            let top = self.arr.rows.iter().find(|r| r.0 == track).map_or(0.0, |r| r.1 + r.2);
            let beat = snap(self, self.arr.beat(at.x)).max(0.0);
            if let Some(t) = self.p.track_mut(track) {
                let pts = &mut t.lane_mut(target).points;
                let lo = if index > 0 { pts[index - 1].0 } else { 0.0 };
                let hi = pts.get(index + 1).map_or(f64::MAX, |p| p.0);
                pts[index] = (beat.clamp(lo, hi), auto_v(top, at.y));
            }
            return;
        }
        let Some((from_row, g)) = d.base.clip(self.arr.grabbed) else { return };
        let g = g.clone();
        let mut p = (*d.base).clone();
        let ids: Vec<Id> = if self.clips.contains(&g.id) { self.clips.iter().copied().filter(|c| d.base.clip(*c).is_some()).collect() } else { vec![g.id] };
        match d.kind {
            Kind::Move => {
                let row = self.arr.row(at.y).and_then(|r| p.tracks.iter().position(|t| t.id == r)).unwrap_or(from_row);
                let mut rows = row as isize - from_row as isize;
                let first = ids.iter().filter_map(|i| d.base.clip(*i)).map(|c| c.1.start).fold(f64::MAX, f64::min);
                let mut shift = snap(self, g.start + delta) - g.start;
                if shift.abs() < 1e-9 && delta.abs() * self.arr.ppb < 3.0 {
                    shift = 0.0;
                }
                let shift = shift.max(-first);
                let fits = |rows: isize| {
                    ids.iter().filter_map(|i| d.base.clip(*i)).all(|(t, c)| {
                        let kind = if c.is_midi() { TrackKind::Instrument } else { TrackKind::Audio };
                        usize::try_from(t as isize + rows).ok().and_then(|t| d.base.tracks.get(t)).is_some_and(|t| t.kind == kind)
                    })
                };
                if !fits(rows) {
                    rows = 0;
                }
                for id in &ids {
                    let Some((t, c)) = d.base.clip(*id) else { continue };
                    let mut c = c.clone();
                    if mods.command {
                        // The copy stays behind and the original travels, so the selection holds.
                        let mut copy = c.clone();
                        p.renew_clip(&mut copy);
                        p.tracks[t].clips.push(copy);
                    }
                    p.tracks[t].clips.retain(|c| c.id != *id);
                    c.start += shift;
                    p.tracks[(t as isize + rows) as usize].clips.push(c);
                }
            }
            Kind::Left => {
                let to = snap(self, g.start + delta) - g.start;
                for c in ids.iter() {
                    if let Some(c) = p.clip_mut(*c) {
                        c.trim_left(c.start + to, bpm);
                    }
                }
            }
            Kind::Right => {
                let end = g.end(bpm);
                let to = snap(self, end + delta) - end;
                for id in ids.iter() {
                    let secs = match p.clip(*id).map(|c| &c.1.kind) {
                        Some(ClipKind::Audio { source, .. }) => p.source_secs(*source),
                        _ => 0.0,
                    };
                    if let Some(c) = p.clip_mut(*id) {
                        c.trim_right(c.end(bpm) + to, bpm, secs);
                    }
                }
            }
            Kind::FadeIn | Kind::FadeOut => {
                let s = delta * 60.0 / bpm;
                if let Some(c) = p.clip_mut(g.id)
                    && let ClipKind::Audio { len, fade_in, fade_out, .. } = &mut c.kind
                {
                    if matches!(d.kind, Kind::FadeIn) {
                        *fade_in = (*fade_in + s).clamp(0.0, *len - *fade_out);
                    } else {
                        *fade_out = (*fade_out - s).clamp(0.0, *len - *fade_in);
                    }
                }
            }
            Kind::Marquee | Kind::Point { .. } => {}
        }
        self.p = p;
    }

    fn lane_menu(&mut self, ui: &mut Ui, id: Id, beat: f64) {
        let Some((ti, c)) = self.p.clip(id) else {
            if self.p.track(id).is_some_and(|t| t.kind == TrackKind::Instrument) && ui.button("New MIDI clip").clicked() {
                self.new_midi_clip(id, beat);
            }
            if ui.button("Import file here...").clicked() {
                self.seek(self.snap(beat));
                self.import_dialog();
            }
            if ui.button("Paste").clicked() {
                self.seek(self.snap(beat));
                self.focus = Focus::Arrange;
                self.paste();
            }
            return;
        };
        let (midi, muted, track) = (c.is_midi(), c.muted, self.p.tracks[ti].id);
        self.focus = Focus::Arrange;
        ui.set_min_width(190.0);
        if ui.button("Open in editor").clicked() {
            self.open(id);
        }
        if let Some(c) = self.p.clip_mut(id) {
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(130.0));
            });
        }
        ui.separator();
        if ui.button("Split here").clicked() {
            self.p.split_clip(id, self.snap(beat));
        }
        if ui.button("Split at playhead    S").clicked() {
            self.split();
        }
        if ui.button(keys(ui.ctx(), "Duplicate    Ctrl+D")).clicked() {
            self.duplicate();
        }
        if ui.button("Repeat 4 times").clicked() {
            (0..3).for_each(|_| self.duplicate());
        }
        if midi && self.clips.len() > 1 && ui.button(keys(ui.ctx(), "Join clips    Ctrl+J")).clicked() {
            self.p.merge_midi(&self.clips.clone());
        }
        if ui.button(if muted { "Unmute clip" } else { "Mute clip" }).clicked() {
            for c in self.clips.clone() {
                if let Some(c) = self.p.clip_mut(c) {
                    c.muted = !muted;
                }
            }
        }
        if ui.button("Set loop to clip").clicked()
            && let Some((_, c)) = self.p.clip(id)
        {
            self.p.loop_range = (c.start, c.end(self.p.bpm));
            self.p.loop_on = true;
        }
        if !midi && ui.button("Use as sampler sound").clicked() {
            self.sampler_from(id, track);
        }
        ui.separator();
        if ui.button(keys(ui.ctx(), "Cut    Ctrl+X")).clicked() {
            self.cut();
        }
        if ui.button(keys(ui.ctx(), "Copy    Ctrl+C")).clicked() {
            self.copy();
        }
        if ui.button("Delete    Del").clicked() {
            self.delete();
        }
    }
    fn sampler_from(&mut self, clip: Id, _track: Id) {
        let Some((_, c)) = self.p.clip(clip) else { return };
        let ClipKind::Audio { source, .. } = c.kind else { return };
        let name = c.name.clone();
        let i = self.p.add_track(TrackKind::Instrument, &name);
        self.p.tracks[i].inst = Instrument::new(InstKind::Sampler);
        self.p.tracks[i].inst.source = Some(source);
        self.track = Some(self.p.tracks[i].id);
        self.tab = crate::app::Tab::Devices;
    }
    pub(crate) fn metronome(&self) -> bool {
        self.shared.metronome.load(Relaxed)
    }
}

enum TrackCmd {
    Rename,
    Duplicate,
    Up,
    Down,
    Delete,
    Color([u8; 3]),
}

fn auto_y(top: f32, v: f32) -> f32 {
    top + AUTO - 5.0 - v * (AUTO - 10.0)
}
fn auto_v(top: f32, y: f32) -> f32 {
    ((top + AUTO - 5.0 - y) / (AUTO - 10.0)).clamp(0.0, 1.0)
}

/// Everything on a track that can be automated.
pub fn targets(t: &Track) -> Vec<AutoTarget> {
    let mut v = vec![AutoTarget::Volume, AutoTarget::Pan];
    if t.kind == TrackKind::Instrument {
        v.extend((0..t.inst.params.len()).map(AutoTarget::Inst));
    }
    for f in &t.fx {
        v.extend((0..f.params.len()).map(|i| AutoTarget::Fx(f.id, i)));
    }
    v
}
