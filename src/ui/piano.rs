//! Piano roll.

use super::{anim, widgets::*};
use crate::app::{App, Drag, Focus, fit_clip};
use crate::dsp::drum_for;
use crate::edit;
use crate::model::*;
use crate::params::InstKind;
use egui::{Align2, Color32, CursorIcon, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

const RULER: f32 = 20.0;

pub enum Kind {
    Move,
    Left,
    Right,
    New,
    Marquee,
}
pub struct View {
    pub ppb: f64,
    /// Beats from the start of the clip.
    pub x: f64,
    /// Pitch at the top edge.
    pub top: f32,
    pub key_h: f32,
    pub draw: bool,
    pub drag: Option<Drag<Kind>>,
    /// False until the view has been positioned over the clip's notes.
    pub framed: bool,
    pub(crate) area: Rect,
    grabbed: Id,
    note_len: f64,
    scale: usize,
    root: usize,
    pub chord: usize,
    pressed: Option<u8>,
    pinched: bool,
    panning: bool,
    glide: anim::Glide,
}
impl Default for View {
    fn default() -> Self {
        Self { ppb: 60.0, x: 0.0, top: 84.0, key_h: 14.0, draw: true, drag: None, framed: false, area: Rect::NOTHING, grabbed: 0, note_len: 0.5, scale: 0, root: 0, chord: 0, pressed: None, pinched: false, panning: false, glide: Default::default() }
    }
}

const SCALES: [(&str, &[u8]); 9] = [
    ("No scale", &[]),
    ("Major", &[0, 2, 4, 5, 7, 9, 11]),
    ("Minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("Harmonic minor", &[0, 2, 3, 5, 7, 8, 11]),
    ("Dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("Mixolydian", &[0, 2, 4, 5, 7, 9, 10]),
    ("Major pentatonic", &[0, 2, 4, 7, 9]),
    ("Minor pentatonic", &[0, 3, 5, 7, 10]),
    ("Blues", &[0, 3, 5, 6, 7, 10]),
];
const ROOTS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// What one click adds, in semitones above the clicked note. The second fits the scale.
const CHORDS: [(&str, &[u8]); 11] = [
    ("Single notes", &[0]),
    ("Chord of the scale", &[]),
    ("Major", &[0, 4, 7]),
    ("Minor", &[0, 3, 7]),
    ("Diminished", &[0, 3, 6]),
    ("Augmented", &[0, 4, 8]),
    ("Sus 2", &[0, 2, 7]),
    ("Sus 4", &[0, 5, 7]),
    ("Seventh", &[0, 4, 7, 10]),
    ("Major seventh", &[0, 4, 7, 11]),
    ("Minor seventh", &[0, 3, 7, 10]),
];

/// Rows of chords that sound good together, as steps of the scale from 0. One chord fills a bar.
const ROWS_MAJOR: [(&str, &[usize]); 6] = [
    ("Pop", &[0, 4, 5, 3]),
    ("Fifties", &[0, 5, 3, 4]),
    ("Longing", &[5, 3, 0, 4]),
    ("Jazz", &[1, 4, 0, 5]),
    ("Canon", &[0, 4, 5, 2, 3, 0, 3, 4]),
    ("Blues, 12 bars", &[0, 0, 0, 0, 3, 3, 0, 0, 4, 3, 0, 4]),
];
const ROWS_MINOR: [(&str, &[usize]); 6] = [
    ("Epic", &[0, 5, 2, 6]),
    ("Sad", &[0, 3, 5, 4]),
    ("Going down", &[0, 6, 5, 4]),
    ("Restless", &[0, 5, 3, 4]),
    ("Calm", &[0, 2, 6, 3]),
    ("Blues, 12 bars", &[0, 0, 0, 0, 3, 3, 0, 0, 4, 3, 0, 4]),
];
/// The rows for a scale, and the scale of seven notes that their chords are made of.
fn rows(scale: usize) -> (&'static [(&'static str, &'static [usize])], &'static [u8]) {
    let s = SCALES[scale].1;
    let minor = s.contains(&3) && !s.contains(&4);
    let full = if s.len() == 7 { s } else { SCALES[if minor { 2 } else { 1 }].1 };
    (if minor { &ROWS_MINOR } else { &ROWS_MAJOR }, full)
}

/// The pitches of a chord on `pitch`. Those above the highest note are left out.
pub(super) fn chord(kind: usize, pitch: u8, root: usize, scale: usize) -> Vec<u8> {
    let steps: Vec<u8> = match CHORDS[kind].1 {
        [] => {
            // Every second note of the scale; without one, of the major scale.
            let scale = SCALES[if scale == 0 { 1 } else { scale }].1;
            let in_scale = |p: u32| scale.contains(&(((p as usize + 12 - root) % 12) as u8));
            let above: Vec<u8> = (1..=24).filter(|d| in_scale(pitch as u32 + d)).map(|d| d as u8).collect();
            vec![0, above[1], above[3]]
        }
        s => s.to_vec(),
    };
    steps.iter().map(|s| pitch + s).filter(|p| *p < 128).collect()
}

/// Screen geometry for one frame.
#[derive(Clone, Copy)]
struct Geo {
    area: Rect,
    ppb: f64,
    x: f64,
    top: f32,
    h: f32,
}
impl Geo {
    fn px(&self, b: f64) -> f32 {
        self.area.left() + ((b - self.x) * self.ppb) as f32
    }
    fn beat(&self, x: f32) -> f64 {
        self.x + (x - self.area.left()) as f64 / self.ppb
    }
    fn y(&self, pitch: f32) -> f32 {
        self.area.top() + (self.top - pitch) * self.h
    }
    fn pitch(&self, y: f32) -> i32 {
        (self.top - (y - self.area.top()) / self.h).ceil() as i32
    }
    fn note(&self, n: &Note) -> Rect {
        Rect::from_min_size(pos2(self.px(n.start), self.y(n.pitch as f32)), vec2(((n.len * self.ppb) as f32).max(3.0), self.h))
    }
}

impl App {
    pub(crate) fn piano(&mut self, ui: &mut Ui, clip: Id) {
        self.piano_tools(ui, clip);
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let keys_w = if self.compact { 46.0 } else { 78.0 };
        let vel_h = match full.height() {
            h if h < 190.0 => 0.0,
            h if h < 300.0 => 44.0,
            _ => 62.0,
        };
        let area = Rect::from_min_max(full.min + vec2(keys_w, RULER), full.max - vec2(0.0, vel_h + 11.0));
        if area.height() < 20.0 || area.width() < 20.0 {
            return;
        }
        let Some((ti, c)) = self.p.clip(clip) else { return };
        let (start, len) = (c.start, c.len_beats(self.p.bpm));
        let track = self.p.tracks[ti].id;
        let color = rgb(self.p.tracks[ti].color);
        let drums = self.p.tracks[ti].inst.kind == InstKind::Drums;
        if !self.piano.framed {
            let ps: Vec<f32> = c.notes().iter().map(|n| n.pitch as f32).collect();
            let mid = if ps.is_empty() { if drums { 43.0 } else { 62.0 } } else { (ps.iter().fold(127.0f32, |a, b| a.min(*b)) + ps.iter().fold(0.0f32, |a, b| a.max(*b))) / 2.0 };
            self.piano.top = mid + area.height() / self.piano.key_h / 2.0;
            self.piano.x = 0.0;
            self.piano.ppb = (area.width() as f64 / len.clamp(4.0, 16.0)).clamp(12.0, 140.0);
            self.piano.framed = true;
        }
        let two = ui.input(|i| i.multi_touch()).filter(|m| full.contains(m.center_pos));
        if let Some(m) = two {
            // The first finger may have begun to move something; two fingers only look around.
            if let Some(d) = self.piano.drag.take()
                && !matches!(d.kind, Kind::Marquee)
            {
                self.p = *d.base;
            }
            let v = &mut self.piano;
            let c = m.center_pos;
            let from = c - m.translation_delta;
            let (at, pitch) = (v.x + (from.x - area.left()) as f64 / v.ppb, v.top - (from.y - area.top()) / v.key_h);
            v.ppb = (v.ppb * m.zoom_delta_2d.x as f64).clamp(4.0, 800.0);
            v.key_h = (v.key_h * m.zoom_delta_2d.y).clamp(7.0, 40.0);
            v.x = at - (c.x - area.left()) as f64 / v.ppb;
            v.top = pitch + (c.y - area.top()) / v.key_h;
            v.pinched = true;
        } else if !ui.input(|i| i.any_touches()) {
            self.piano.pinched = false;
        }
        let v = &mut self.piano;
        if two.is_none() && ui.rect_contains_pointer(full) {
            let (d, z, ptr, alt) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.hover_pos(), i.modifiers.alt));
            if let Some(p) = ptr {
                if z != 1.0 {
                    let at = v.x + (p.x - area.left()) as f64 / v.ppb;
                    v.ppb = (v.ppb * z as f64).clamp(4.0, 800.0);
                    v.x = at - (p.x - area.left()) as f64 / v.ppb;
                } else if alt {
                    let at = v.top - (p.y - area.top()) / v.key_h;
                    v.key_h = (v.key_h * (d.y * 0.004).exp()).clamp(7.0, 28.0);
                    v.top = at + (p.y - area.top()) / v.key_h;
                } else {
                    v.x -= d.x as f64 / v.ppb;
                    v.top += d.y / v.key_h;
                }
            }
        }
        v.x = v.x.max(0.0);
        let rows = area.height() / v.key_h;
        v.top = v.top.clamp(rows.min(127.0), 127.0);
        let play = self.beat() - start;
        let mut to = None;
        if self.follow && self.playing() && self.piano.drag.is_none() && play >= 0.0 && play < len {
            let view = area.width() as f64 / self.piano.ppb;
            if play < self.piano.x || play > self.piano.x + view * 0.95 {
                to = Some((play - view * 0.05).max(0.0));
            }
        }
        self.piano.glide.step(ui.ctx(), &mut self.piano.x, to, self.piano.ppb);
        self.piano.area = area;
        let g = Geo { area, ppb: self.piano.ppb, x: self.piano.x, top: self.piano.top, h: self.piano.key_h };

        // Background rows.
        let p = ui.painter_at(area);
        p.rect_filled(area, 0.0, Color32::from_rgb(32, 32, 34));
        let scale = SCALES[self.piano.scale].1;
        for pitch in g.pitch(area.bottom()).max(0)..=g.pitch(area.top()).min(127) {
            let pc = pitch as usize % 12;
            let dark = if drums { pitch % 2 == 0 } else if scale.is_empty() { is_black(pitch as u8) } else { !scale.contains(&(((pc + 12 - self.piano.root) % 12) as u8)) };
            let r = Rect::from_min_size(pos2(area.left(), g.y(pitch as f32)), vec2(area.width(), g.h));
            if dark {
                p.rect_filled(r, 0.0, Color32::from_rgb(25, 25, 27));
            }
            if pc == 0 && !drums {
                p.hline(area.x_range(), r.bottom(), Stroke::new(1.0, LINE));
            }
        }
        // Grid lines follow the song, not the clip.
        grid(&p, area, g.x + start, g.ppb, self.p.bar(), self.p.beat_len(), self.grid());
        for (a, b) in [(area.left(), g.px(0.0)), (g.px(len), area.right())] {
            if b > a {
                p.rect_filled(Rect::from_x_y_ranges(a..=b, area.y_range()), 0.0, Color32::from_black_alpha(110));
            }
        }

        let r = ui.interact(area, ui.scope_id().with("notes"), Sense::click_and_drag());
        self.note_input(ui, &r, g, clip, track);
        let vel = Rect::from_min_max(pos2(area.left(), area.bottom() + 1.0), pos2(area.right(), area.bottom() + vel_h));
        if vel_h > 0.0 {
            self.velocity(ui, vel, g, clip, color);
        }

        // How brightly each key is lit by what is playing.
        let mut lit = [0.0f32; 128];
        for (k, _) in self.held.iter().filter(|h| h.1.contains(&track)) {
            lit[*k as usize & 127] = 1.0;
        }
        if let Some((_, c)) = self.p.clip(clip) {
            let mut stage = std::mem::take(&mut self.motion.notes);
            stage.start(ui.ctx(), clip);
            let moving = anim::on(ui.ctx());
            for n in c.notes() {
                let pose = stage.place(n.id, n.pitch as u64, n.start, n.len, n.pitch as f32, color, 1.0);
                let glow = if self.playing() { anim::glow(moving, play, n.start, n.len, 60.0 / self.p.bpm) } else { 0.0 };
                let key = &mut lit[n.pitch as usize & 127];
                *key = key.max(glow);
                let r = g.note(n).translate(vec2((pose.dx * g.ppb) as f32, -pose.dy * g.h));
                if !r.intersects(area) {
                    continue;
                }
                let r = r.shrink2(vec2(0.0, g.h * 0.35 * (1.0 - pose.size)));
                let mut p = p.clone();
                p.multiply_opacity(pose.size);
                let sel = self.notes.contains(&n.id);
                let fill = if sel { ACCENT } else { mix(Color32::from_rgb(56, 56, 58), color, 0.35 + n.vel * 0.65) };
                if glow > 0.0 && moving {
                    p.rect_filled(r.expand(4.0 * glow), 5.0, color.gamma_multiply(0.35 * glow));
                }
                p.rect(r.shrink(0.5), 2.0, mix(fill, Color32::WHITE, 0.65 * glow), Stroke::new(1.0, Color32::from_black_alpha(140)), StrokeKind::Inside);
                if g.h >= 12.0 && r.width() > 26.0 && !drums {
                    text(&p, r.left_center() + vec2(3.0, 0.0), Align2::LEFT_CENTER, pitch_name(n.pitch), 9.5, Color32::from_rgb(20, 20, 22));
                }
            }
            stage.finish(ui.ctx());
            for v in &stage.ghosts {
                let r = Rect::from_x_y_ranges(g.px(v.x)..=g.px(v.x + v.len), g.y(v.y)..=g.y(v.y) + g.h);
                p.rect_filled(r.shrink2(vec2(0.0, g.h * 0.35 * (1.0 - v.left))), 2.0, v.color.gamma_multiply(0.6 * v.left));
            }
            self.motion.notes = stage;
        }
        if let Some(d) = &self.piano.drag
            && matches!(d.kind, Kind::Marquee)
            && let Some(at) = r.interact_pointer_pos()
        {
            p.rect(Rect::from_two_pos(d.from, at), 0.0, ACCENT.gamma_multiply(0.1), Stroke::new(1.0, ACCENT), StrokeKind::Middle);
        }
        if (0.0..=len).contains(&play) {
            let both = ui.painter_at(area.union(vel));
            anim::trail(&both, g.px(play), (area.top()..=vel.bottom()).into(), TEXT, anim::ease_on(ui.ctx(), ui.scope_id().with("trail"), self.playing()));
            both.vline(g.px(play), area.top()..=vel.bottom(), Stroke::new(1.5, TEXT));
        }

        // Ruler: click to move the playhead.
        let ruler = Rect::from_min_max(pos2(area.left(), full.top()), area.right_top());
        let rp = ui.painter_at(ruler);
        rp.rect_filled(ruler, 0.0, PANEL);
        bar_labels(&rp, ruler, g.x + start, g.ppb, self.p.bar());
        let s = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
        if (s.clicked() || s.dragged())
            && self.rec.is_none()
            && let Some(at) = s.interact_pointer_pos()
        {
            self.seek(self.snap(start + g.beat(at.x)));
        }
        self.keyboard(ui, Rect::from_min_max(pos2(full.left(), area.top()), area.left_bottom()), g, track, drums, (&lit, color));
        let bar = Rect::from_min_max(pos2(area.left(), vel.bottom()), full.max);
        let view = area.width() as f64 / g.ppb;
        hscroll(ui, bar, "piano-scroll", &mut self.piano.x, view, len + view * 0.25);
        if vel_h > 0.0 {
            text(ui.painter(), pos2(full.left() + 4.0, vel.top() + 4.0), Align2::LEFT_TOP, "Velocity", 10.0, DIM);
        }
    }

    fn keyboard(&mut self, ui: &mut Ui, r: Rect, g: Geo, track: Id, drums: bool, (lit, color): (&[f32; 128], Color32)) {
        let p = ui.painter_at(r);
        p.rect_filled(r, 0.0, PANEL2);
        let hover = ui.input(|i| i.pointer.hover_pos()).filter(|h| r.union(g.area).contains(*h)).map(|h| g.pitch(h.y));
        for pitch in g.pitch(r.bottom()).max(0)..=g.pitch(r.top()).min(127) {
            let k = Rect::from_min_size(pos2(r.left(), g.y(pitch as f32)), vec2(r.width() - 1.0, g.h));
            let hot = hover == Some(pitch) || self.piano.pressed == Some(pitch as u8);
            if drums {
                let name = drum_for(pitch as u8).map_or("", |d| d.1);
                p.rect_filled(k, 0.0, mix(if hot { LINE } else { PANEL2 }, color, lit[pitch as usize] * 0.7));
                text(&p, k.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, name, 10.5, TEXT);
            } else {
                let black = is_black(pitch as u8);
                let white = Color32::from_rgb(214, 218, 226);
                p.rect_filled(k, 0.0, if black { white } else { mix(if hot { ACCENT } else { white }, color, lit[pitch as usize]) });
                if black {
                    let short = Rect::from_min_size(k.min, vec2(k.width() * 0.6, k.height()));
                    p.rect_filled(short, 1.0, mix(if hot { ACCENT } else { Color32::from_rgb(30, 30, 32) }, color, lit[pitch as usize]));
                    p.hline(short.right()..=k.right(), k.center().y, Stroke::new(1.0, DIM));
                } else if matches!(pitch % 12, 0 | 5) {
                    p.hline(k.x_range(), k.bottom(), Stroke::new(1.0, DIM));
                }
                if pitch % 12 == 0 || hot {
                    let ink = Color32::from_rgb(32, 32, 34);
                    text(&p, k.right_center() - vec2(5.0, 0.0), Align2::RIGHT_CENTER, pitch_name(pitch as u8), 9.5, ink);
                }
            }
        }
        let s = ui.interact(r, ui.scope_id().with("keys"), Sense::click_and_drag());
        let now = s.is_pointer_button_down_on().then(|| s.interact_pointer_pos()).flatten().map(|a| g.pitch(a.y).clamp(0, 127) as u8);
        if now != self.piano.pressed {
            if now.is_some() {
                self.select_track(track);
            }
            if let Some(old) = self.piano.pressed {
                self.play_key(old, 0.0);
            }
            if let Some(new) = now {
                self.play_key(new, 0.8);
            }
            self.piano.pressed = now;
        }
    }

    fn velocity(&mut self, ui: &mut Ui, r: Rect, g: Geo, clip: Id, color: Color32) {
        let p = ui.painter_at(r);
        p.rect_filled(r, 0.0, Color32::from_rgb(24, 24, 26));
        p.hline(r.x_range(), r.top(), Stroke::new(1.0, LINE));
        let s = ui.interact(r, ui.scope_id().with("vel"), Sense::click_and_drag());
        let value = |y: f32| ((r.bottom() - 4.0 - y) / (r.height() - 10.0)).clamp(0.01, 1.0);
        if s.is_pointer_button_down_on()
            && let Some(at) = s.interact_pointer_pos()
        {
            self.focus = Focus::Notes;
            let sel = self.notes.clone();
            let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
            if let Some(v) = self.p.clip_mut(clip).and_then(Clip::notes_mut) {
                // The note nearest the pointer; a whole selection moves together when grabbed by one of its notes.
                let near = |n: &Note, x: f32| (g.px(n.start) - x).abs();
                let grabbed = v.iter().filter(|n| near(n, press.x) < 7.0).min_by(|a, b| near(a, press.x).total_cmp(&near(b, press.x))).map(|n| (n.id, n.start));
                let group = grabbed.is_some_and(|n| sel.contains(&n.0));
                for n in v.iter_mut() {
                    let hit = if group { sel.contains(&n.id) } else { near(n, at.x) < 6.0 };
                    if hit {
                        n.vel = value(at.y);
                    }
                }
            }
        }
        let s = s.on_hover_cursor(CursorIcon::ResizeVertical);
        let _ = s;
        for n in self.p.clip(clip).map_or(&[][..], |c| c.1.notes()) {
            let x = g.px(n.start) + 2.0;
            if r.x_range().contains(x) {
                let y = r.bottom() - 4.0 - n.vel * (r.height() - 10.0);
                let c = if self.notes.contains(&n.id) { ACCENT } else { color };
                p.vline(x, y..=r.bottom(), Stroke::new(2.0, c));
                p.circle_filled(pos2(x, y), 3.0, c);
            }
        }
    }

    fn note_at(&self, clip: Id, g: Geo, at: Pos2) -> Option<(Note, Kind)> {
        let c = self.p.clip(clip)?.1;
        let n = c.notes().iter().rev().find(|n| g.note(n).contains(at))?;
        let r = g.note(n);
        let edge = (r.width() * if self.touch { 0.35 } else { 0.25 }).min(if self.touch { 18.0 } else { 7.0 });
        Some((*n, if at.x > r.right() - edge { Kind::Right } else if at.x < r.left() + edge * 0.6 { Kind::Left } else { Kind::Move }))
    }

    fn note_input(&mut self, ui: &mut Ui, r: &egui::Response, g: Geo, clip: Id, track: Id) {
        let m = ui.input(|i| i.modifiers);
        if self.piano.pinched {
            return;
        }
        // One finger on empty space scrolls while drawing; a tap adds the note.
        if self.touch && self.piano.draw && self.piano.drag.is_none() {
            let free = ui.input(|i| i.pointer.press_origin()).is_some_and(|p| self.note_at(clip, g, p).is_none());
            if r.dragged() && (self.piano.panning || (r.drag_started() && free)) {
                let d = r.drag_delta();
                self.piano.panning = true;
                self.piano.x -= d.x as f64 / g.ppb;
                self.piano.top += d.y / g.h;
                return;
            }
            self.piano.panning = false;
            if r.clicked()
                && let Some(at) = r.interact_pointer_pos()
                && self.note_at(clip, g, at).is_none()
            {
                self.focus = Focus::Notes;
                self.add_note(clip, g, at, track);
                return;
            }
            if free && !r.clicked() && ui.input(|i| i.pointer.any_down()) {
                return;
            }
        }
        // Holding a note erases it.
        if self.touch
            && r.long_touched()
            && let Some(at) = r.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos()))
            && let Some((n, _)) = self.note_at(clip, g, at)
            && let Some(v) = self.p.clip_mut(clip).and_then(Clip::notes_mut)
        {
            v.retain(|o| o.id != n.id);
            self.notes.remove(&n.id);
            self.piano.drag = None;
            return;
        }
        if self.piano.drag.is_none()
            && let Some(at) = r.hover_pos()
        {
            ui.ctx().set_cursor_icon(match self.note_at(clip, g, at) {
                Some((_, Kind::Move)) => CursorIcon::Grab,
                Some(_) => CursorIcon::ResizeHorizontal,
                None if self.piano.draw && !m.command => CursorIcon::Crosshair,
                None => CursorIcon::Default,
            });
        }
        let pressed = r.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed());
        if pressed
            && let Some(at) = r.interact_pointer_pos()
        {
            self.focus = Focus::Notes;
            let hit = self.note_at(clip, g, at);
            if ui.input(|i| i.pointer.secondary_pressed()) {
                if let Some((n, _)) = hit
                    && let Some(v) = self.p.clip_mut(clip).and_then(Clip::notes_mut)
                {
                    v.retain(|o| o.id != n.id);
                    self.notes.remove(&n.id);
                }
            } else if ui.input(|i| i.pointer.primary_pressed()) {
                let kind = match hit {
                    Some((n, kind)) => {
                        // Shift toggles; Ctrl only adds, because Ctrl-drag copies.
                        if m.command || (m.shift && !self.notes.remove(&n.id)) {
                            self.notes.insert(n.id);
                        } else if !m.shift && !self.notes.contains(&n.id) {
                            self.notes = [n.id].into();
                        }
                        self.piano.grabbed = n.id;
                        self.piano.note_len = n.len;
                        self.audition(track, n.pitch, n.vel);
                        kind
                    }
                    None if self.piano.draw && !m.command && !m.shift => {
                        self.add_note(clip, g, at, track);
                        Kind::New
                    }
                    None => {
                        if !m.shift && !m.command {
                            self.notes.clear();
                        }
                        Kind::Marquee
                    }
                };
                self.piano.drag = Some(Drag { kind, base: Box::new(self.p.clone()), from: at });
            }
        }
        // Dragging with the right button erases.
        if r.dragged_by(PointerButton::Secondary)
            && let Some(at) = r.interact_pointer_pos()
            && let Some((n, _)) = self.note_at(clip, g, at)
            && let Some(v) = self.p.clip_mut(clip).and_then(Clip::notes_mut)
        {
            v.retain(|o| o.id != n.id);
        }
        if let Some(d) = self.piano.drag.take() {
            if ui.input(|i| i.pointer.primary_down()) {
                if let Some(at) = ui.input(|i| i.pointer.latest_pos())
                    && at.distance(d.from) > 3.0
                {
                    self.drag_notes(&d, at, g, clip, track, m);
                }
                self.piano.drag = Some(d);
            }
        }
    }
    fn add_note(&mut self, clip: Id, g: Geo, at: Pos2, track: Id) {
        let pitch = g.pitch(at.y).clamp(0, 127) as u8;
        let start = (self.song_floor(clip, g.beat(at.x))).max(0.0);
        // Drums have a sound on every key, not a pitch.
        let drums = self.p.tracks.iter().any(|t| t.id == track && t.inst.kind == InstKind::Drums);
        let pitches = if drums { vec![pitch] } else { chord(self.piano.chord, pitch, self.piano.root, self.piano.scale) };
        let ids: Vec<Id> = pitches.iter().map(|_| self.p.new_id()).collect();
        let len = if self.grid() > 0.0 { self.piano.note_len.max(self.grid()) } else { self.piano.note_len };
        let bar = self.p.bar();
        if let Some(c) = self.p.clip_mut(clip)
            && let ClipKind::Midi { len: clip_len, notes } = &mut c.kind
        {
            notes.extend(ids.iter().zip(&pitches).map(|(id, pitch)| Note { id: *id, pitch: *pitch, vel: 0.8, start, len }));
            fit_clip(clip_len, notes, bar);
        }
        self.piano.grabbed = ids[0];
        self.notes = ids.into_iter().collect();
        self.audition(track, pitch, 0.8);
    }
    /// Adds one chord for each bar, from the first bar after the last note on.
    fn add_row(&mut self, clip: Id, chords: &[[u8; 4]]) {
        let bar = self.p.bar();
        let ids: Vec<Id> = (0..chords.len() * 4).map(|_| self.p.new_id()).collect();
        let Some(c) = self.p.clip_mut(clip) else { return };
        let ClipKind::Midi { len, notes } = &mut c.kind else { return };
        let end = notes.iter().map(|n| n.start + n.len).fold(0.0, f64::max);
        let from = (end / bar - 1e-6).ceil().max(0.0) * bar;
        for (i, id) in ids.iter().enumerate() {
            notes.push(Note { id: *id, pitch: chords[i / 4][i % 4], vel: 0.7, start: from + (i / 4) as f64 * bar, len: bar });
        }
        fit_clip(len, notes, bar);
        self.notes = ids.into_iter().collect();
    }
    /// Grid position at or before a clip-relative beat, on the song's grid.
    fn song_floor(&self, clip: Id, b: f64) -> f64 {
        let s = self.p.clip(clip).map_or(0.0, |c| c.1.start);
        self.snap_floor(b + s) - s
    }

    fn drag_notes(&mut self, d: &Drag<Kind>, at: Pos2, g: Geo, clip: Id, track: Id, m: egui::Modifiers) {
        let Some((_, base)) = d.base.clip(clip) else { return };
        let off = base.start;
        if matches!(d.kind, Kind::Marquee) {
            let area = Rect::from_two_pos(d.from, at);
            self.notes = base.notes().iter().filter(|n| g.note(n).intersects(area)).map(|n| n.id).collect();
            return;
        }
        let Some(grab) = base.notes().iter().find(|n| n.id == self.piano.grabbed).copied() else { return };
        let snap = |b: f64| if m.alt { b } else { self.snap(b + off) - off };
        let dx = (at.x - d.from.x) as f64 / g.ppb;
        let in_base = |id: &Id| base.notes().iter().any(|n| n.id == *id);
        let mut sel: Vec<Id> = self.notes.iter().copied().filter(in_base).collect();
        if sel.is_empty() {
            sel.push(grab.id);
        }
        let mut p = (*d.base).clone();
        let bar = p.bar();
        let min = if self.grid() > 0.0 && !m.alt { self.grid().min(0.25) } else { 0.03 };
        let mut hear = None;
        match d.kind {
            Kind::Move => {
                let picked = base.notes().iter().filter(|n| sel.contains(&n.id));
                let (lo, hi, first) = picked.fold((127, 0, f64::MAX), |a, n| (a.0.min(n.pitch as i32), a.1.max(n.pitch as i32), a.2.min(n.start)));
                let dp = (g.pitch(at.y) - g.pitch(d.from.y)).clamp(-lo, 127 - hi);
                let dt = (snap(grab.start + dx) - grab.start).max(-first.max(0.0));
                let mut copies = vec![];
                if m.command {
                    copies = base.notes().iter().filter(|n| sel.contains(&n.id)).map(|n| Note { id: p.new_id(), ..*n }).collect();
                }
                if let Some(v) = p.clip_mut(clip).and_then(Clip::notes_mut) {
                    for n in v.iter_mut().filter(|n| sel.contains(&n.id)) {
                        n.pitch = (n.pitch as i32 + dp) as u8;
                        n.start += dt;
                    }
                    // The originals travel, the copies stay behind: same result, stable selection.
                    v.extend(copies);
                }
                hear = Some((grab.pitch as i32 + dp) as u8);
            }
            Kind::Right | Kind::New => {
                let end = grab.start + grab.len;
                let to = if matches!(d.kind, Kind::New) { snap(g.beat(at.x)).max(grab.start + min) } else { snap(end + dx) };
                for n in p.clip_mut(clip).and_then(Clip::notes_mut).into_iter().flatten().filter(|n| sel.contains(&n.id)) {
                    n.len = (n.len + to - end).max(min);
                    self.piano.note_len = n.len;
                }
            }
            Kind::Left => {
                let dt = snap(grab.start + dx) - grab.start;
                for n in p.clip_mut(clip).and_then(Clip::notes_mut).into_iter().flatten().filter(|n| sel.contains(&n.id)) {
                    let dt = dt.clamp(-n.start.max(0.0), (n.len - min).max(0.0));
                    n.start += dt;
                    n.len -= dt;
                }
            }
            Kind::Marquee => {}
        }
        if let Some(c) = p.clip_mut(clip)
            && let ClipKind::Midi { len, notes } = &mut c.kind
        {
            fit_clip(len, notes, bar);
        }
        self.p = p;
        if let Some(h) = hear.filter(|h| *h != grab.pitch) {
            self.audition(track, h, grab.vel);
        }
    }

    fn piano_tools(&mut self, ui: &mut Ui, clip: Id) {
        let grid = if self.grid() > 0.0 { self.grid() } else { 0.25 };
        let sel = self.notes.clone();
        let all = sel.is_empty();
        let on = move |n: &Note| all || sel.contains(&n.id);
        // Narrow windows scroll the tools sideways; there is no room for the hint then.
        let roomy = !self.compact;
        tool_row(ui, "piano-tools", roomy, |ui| {
            if ui.selectable_label(self.piano.draw, "Draw").on_hover_text("Click to add notes, drag to set length (B)").clicked() {
                self.piano.draw = true;
            }
            if ui.selectable_label(!self.piano.draw, "Select").on_hover_text("Drag a box around notes (B). Ctrl-drag does this in Draw mode too.").clicked() {
                self.piano.draw = false;
            }
            ui.separator();
            let start = self.p.clip(clip).map_or(0.0, |c| c.1.start);
            let seed = self.p.next_id as u32;
            let Some(v) = self.p.clip_mut(clip).and_then(Clip::notes_mut) else { return };
            // Quantise to the song's grid even when the clip starts off it.
            let shift = |v: &mut Vec<Note>, d: f64| v.iter_mut().for_each(|n| n.start += d);
            for (label, k, tip) in [("Quantize", 1.0, "Move notes onto the grid"), ("50%", 0.5, "Move notes halfway to the grid")] {
                if ui.button(label).on_hover_text(tip).clicked() {
                    shift(v, start);
                    edit::quantize(v, &on, grid, k);
                    shift(v, -start);
                }
            }
            if ui.button("Swing").on_hover_text("Every second step of the grid comes later: long, short, long, short").clicked() {
                shift(v, start);
                edit::swing(v, &on, grid);
                shift(v, -start);
            }
            if ui.button("Humanize").on_hover_text("Small random changes of time and velocity").clicked() {
                edit::humanize(v, &on, seed);
                self.p.next_id += 1;
            }
            let Some(v) = self.p.clip_mut(clip).and_then(Clip::notes_mut) else { return };
            if ui.button("Legato").on_hover_text("Lengthen notes to reach the next one").clicked() {
                edit::legato(v, &on);
            }
            if ui.button("Arpeggio").on_hover_text("Play the notes of each chord one after another, on the grid").clicked() {
                let made = edit::arpeggio(v, &on, grid);
                let made: Vec<Note> = made.into_iter().map(|n| Note { id: self.p.new_id(), ..n }).collect();
                self.notes.extend(made.iter().map(|n| n.id));
                if all {
                    self.notes.clear();
                }
                if let Some(v) = self.p.clip_mut(clip).and_then(Clip::notes_mut) {
                    v.extend(made);
                }
            }
            let Some(v) = self.p.clip_mut(clip).and_then(Clip::notes_mut) else { return };
            ui.separator();
            for (label, d) in [("-12", -12i32), ("-1", -1), ("+1", 1), ("+12", 12)] {
                if ui.button(label).on_hover_text("Transpose in semitones").clicked() && v.iter().filter(|n| on(n)).all(|n| (0..128).contains(&(n.pitch as i32 + d))) {
                    v.iter_mut().filter(|n| on(n)).for_each(|n| n.pitch = (n.pitch as i32 + d) as u8);
                }
            }
            ui.separator();
            caption(&egui::ComboBox::from_id_salt("root").width(44.0).selected_text(ROOTS[self.piano.root]).show_ui(ui, |ui| {
                for (i, n) in ROOTS.iter().enumerate() {
                    ui.selectable_value(&mut self.piano.root, i, *n);
                }
            }).response, "Scale root");
            caption(&egui::ComboBox::from_id_salt("scale").width(124.0).selected_text(SCALES[self.piano.scale].0).show_ui(ui, |ui| {
                for (i, s) in SCALES.iter().enumerate() {
                    ui.selectable_value(&mut self.piano.scale, i, s.0);
                }
            }).response, "Scale");
            caption(&egui::ComboBox::from_id_salt("chord").width(124.0).selected_text(CHORDS[self.piano.chord].0).show_ui(ui, |ui| {
                for (i, c) in CHORDS.iter().enumerate() {
                    ui.selectable_value(&mut self.piano.chord, i, c.0);
                }
            }).response, "Chord that Draw adds");
            let drums = self.p.tracks.iter().any(|t| t.inst.kind == InstKind::Drums && t.clips.iter().any(|c| c.id == clip));
            if !drums {
                let (list, scale) = rows(self.piano.scale);
                let mut pick = None;
                ui.menu_button("Chord row", |ui| {
                    ui.label(egui::RichText::new("One chord for each bar, after the last note").color(DIM).size(11.0));
                    for (name, steps) in list {
                        let names: Vec<String> = steps.iter().map(|s| edit::chord_name(*s, self.piano.root, scale, &ROOTS)).collect();
                        if ui.button(format!("{name}:  {}", names.join("  "))).clicked() {
                            pick = Some(*steps);
                            ui.close();
                        }
                    }
                }).response.on_hover_text("Add chords that sound good together, in the chosen scale");
                if let Some(steps) = pick {
                    self.add_row(clip, &edit::progression(steps, self.piano.root, scale));
                }
            }
            let n = self.notes.len();
            let info = if n > 0 { format!("{n} selected") } else { keys(ui.ctx(), "Right-click erases. Ctrl+wheel zooms.") };
            if !roomy {
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.add(egui::Label::new(egui::RichText::new(info).color(DIM).size(11.0)).truncate()));
        });
    }
}

fn is_black(p: u8) -> bool {
    matches!(p % 12, 1 | 3 | 6 | 8 | 10)
}
