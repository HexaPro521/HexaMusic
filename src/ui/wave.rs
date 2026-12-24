//! Audio clip editor.

use super::widgets::*;
use crate::app::{App, Focus};
use crate::edit::AudioOp;
use crate::model::*;
use egui::{Align2, Color32, Rect, Sense, Stroke, Ui, pos2, vec2};

pub struct View {
    /// Pixels per second; 0 means fit the clip.
    pps: f64,
    x: f64,
    /// Selected seconds of the source.
    pub sel: Option<(f64, f64)>,
    gain: f32,
    stretch: f32,
    semis: f32,
}
impl Default for View {
    fn default() -> Self {
        Self { pps: 0.0, x: 0.0, sel: None, gain: 3.0, stretch: 100.0, semis: 0.0 }
    }
}

impl App {
    pub(crate) fn wave(&mut self, ui: &mut Ui, clip: Id) {
        let Some((ti, c)) = self.p.clip(clip) else { return };
        let ClipKind::Audio { source, offset, len, speed, .. } = c.kind else { return };
        let (start, muted) = (c.start, c.muted);
        let color = rgb(self.p.tracks[ti].color);
        let Some(src) = self.p.sources.get(&source).cloned() else { return };
        let bpm = self.p.bpm;

        let mut op = None;
        let roomy = !self.compact;
        tool_row(ui, "wave-tools", roomy, |ui| {
            for (n, o, tip) in [
                ("Normalize", AudioOp::Normalize, "Raise the level until the peak is just below 0 dB"),
                ("Reverse", AudioOp::Reverse, "Play backwards"),
                ("Fade in", AudioOp::FadeIn, "Fade in over the selection"),
                ("Fade out", AudioOp::FadeOut, "Fade out over the selection"),
                ("Silence", AudioOp::Silence, "Replace with silence"),
                ("Cut", AudioOp::Cut, "Remove the selection and close the gap"),
                ("Crop", AudioOp::Crop, "Keep only the selection"),
            ] {
                if ui.button(n).on_hover_text(tip).clicked() {
                    op = Some(o);
                }
            }
            ui.separator();
            ui.add(egui::DragValue::new(&mut self.wave.gain).range(-48.0..=48.0).speed(0.1).suffix(" dB"));
            if ui.button("Gain").clicked() {
                op = Some(AudioOp::Gain(self.wave.gain));
            }
            ui.add(egui::DragValue::new(&mut self.wave.stretch).range(25.0..=400.0).speed(0.5).suffix(" %"));
            if ui.button("Stretch").on_hover_text("Change length, keep pitch").clicked() {
                op = Some(AudioOp::Stretch(self.wave.stretch as f64 / 100.0));
            }
            ui.add(egui::DragValue::new(&mut self.wave.semis).range(-24.0..=24.0).speed(0.05).suffix(" st"));
            if ui.button("Pitch").on_hover_text("Change pitch, keep length").clicked() {
                op = Some(AudioOp::Pitch(self.wave.semis));
            }
        });
        tool_row(ui, "wave-clip", roomy, |ui| {
            let Some(c) = self.p.clip_mut(clip) else { return };
            ui.label("Clip gain");
            ui.add(egui::DragValue::new(&mut c.gain_db).range(-60.0..=24.0).speed(0.1).fixed_decimals(1).suffix(" dB"));
            if let ClipKind::Audio { len, speed, fade_in, fade_out, .. } = &mut c.kind {
                ui.label("Speed");
                let mut s = *speed;
                if ui.add(egui::DragValue::new(&mut s).range(0.1..=8.0).speed(0.005).fixed_decimals(3).suffix(" x")).on_hover_text("Speed and pitch together, like tape").changed() {
                    let k = *speed / s;
                    *len *= k;
                    *fade_in *= k;
                    *fade_out *= k;
                    *speed = s;
                }
                ui.label("Fade in");
                ui.add(egui::DragValue::new(fade_in).range(0.0..=*len - *fade_out).speed(0.005).fixed_decimals(3).suffix(" s"));
                ui.label("Fade out");
                ui.add(egui::DragValue::new(fade_out).range(0.0..=*len - *fade_in).speed(0.005).fixed_decimals(3).suffix(" s"));
            }
            let mut m = muted;
            if ui.checkbox(&mut m, "Mute").changed() {
                c.muted = m;
            }
            let sel = self.wave.sel.map(|(a, b)| format!("Selected {:.3} s.  ", (b - a).abs())).unwrap_or_else(|| "Edits apply to the whole clip. Drag to select a part.  ".into());
            let info = format!("{sel}{} Hz, {}", src.0.sr, if src.0.ch.len() == 2 { "stereo" } else { "mono" });
            if !roomy {
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.add(egui::Label::new(egui::RichText::new(info).color(DIM).size(11.0)).truncate()));
        });
        if let Some(op) = op {
            self.audio_op(clip, op);
        }

        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let r = Rect::from_min_max(full.min, full.max - vec2(0.0, 11.0));
        if r.height() < 20.0 {
            return;
        }
        let span = len * speed;
        let v = &mut self.wave;
        if v.pps == 0.0 {
            v.pps = r.width() as f64 / (span * 1.04).max(0.001);
            v.x = (offset - span * 0.02).max(0.0);
        }
        let two = ui.input(|i| i.multi_touch()).filter(|m| r.contains(m.center_pos));
        if let Some(m) = two {
            let at = v.x + (m.center_pos.x - m.translation_delta.x - r.left()) as f64 / v.pps;
            v.pps = (v.pps * m.zoom_delta as f64).clamp(1.0, src.0.sr as f64 * 4.0);
            v.x = at - (m.center_pos.x - r.left()) as f64 / v.pps;
        } else if ui.rect_contains_pointer(r) {
            let (d, z, ptr) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.hover_pos()));
            if let Some(p) = ptr {
                // There is nothing to scroll vertically, so the wheel zooms.
                let z = z as f64 * (d.y as f64 * 0.004).exp();
                let at = v.x + (p.x - r.left()) as f64 / v.pps;
                v.pps = (v.pps * z).clamp(1.0, src.0.sr as f64 * 4.0);
                v.x = at - (p.x - r.left()) as f64 / v.pps - d.x as f64 / v.pps;
            }
        }
        v.x = v.x.max(0.0);
        let (pps, x0) = (v.pps, v.x);
        let px = |s: f64| r.left() + ((s - x0) * pps) as f32;
        let secs = |x: f32| x0 + (x - r.left()) as f64 / pps;
        let p = ui.painter_at(r);
        p.rect_filled(r, 0.0, BG);
        p.rect_filled(Rect::from_x_y_ranges(px(offset)..=px(offset + span), r.y_range()), 0.0, mix(BG, color, 0.12));

        let mut step = 0.001;
        while step * pps < 60.0 {
            step *= if (step * 1000.0_f64).log10().fract().abs() < 0.01 { 5.0 } else { 2.0 };
        }
        let mut i = (x0 / step).floor() as i64;
        while (i as f64 * step) < secs(r.right()) {
            let x = px(i as f64 * step);
            p.vline(x, r.y_range(), Stroke::new(1.0, LINE_SOFT));
            text(&p, pos2(x + 3.0, r.top() + 2.0), Align2::LEFT_TOP, format!("{:.3}", i as f64 * step).trim_end_matches('0').trim_end_matches('.'), 9.5, DIM);
            i += 1;
        }
        let (mid, half) = (r.center().y, r.height() / 2.0 - 8.0);
        p.hline(r.x_range(), mid, Stroke::new(1.0, LINE));
        if pps > src.0.sr as f64 / 2.0 {
            let k = src.0.sr as f64;
            let line = |c: &[f32]| ((x0 * k) as usize..=((secs(r.right()) * k) as usize + 1)).filter_map(|i| Some(pos2(px(i as f64 / k), mid - c.get(i)? * half))).collect::<Vec<_>>();
            p.line(line(&src.0.ch[0]), Stroke::new(1.5, color));
        } else {
            let mut x = r.left();
            while x < r.right() {
                let (a, b) = (secs(x), secs(x + 1.0));
                if a >= src.0.seconds() {
                    break;
                }
                let (lo, hi) = src.0.peak(a, b);
                let inside = a >= offset && a < offset + span;
                let c = if inside { color } else { LINE };
                let (t, u) = (mid - hi.min(1.0) * half, mid - lo.max(-1.0) * half);
                p.vline(x + 0.5, t..=u.max(t + 1.0), Stroke::new(1.0, c));
                x += 1.0;
            }
        }
        if let Some((a, b)) = self.wave.sel {
            p.rect_filled(Rect::from_x_y_ranges(px(a.min(b))..=px(a.max(b)), r.y_range()), 0.0, Color32::from_white_alpha(38));
        }
        let play = (self.beat() - start) * 60.0 / bpm;
        if (0.0..=len).contains(&play) {
            p.vline(px(offset + play * speed), r.y_range(), Stroke::new(1.5, TEXT));
        }

        let s = ui.interact(r, ui.scope_id().with("wave"), Sense::click_and_drag());
        if let Some(at) = s.interact_pointer_pos().filter(|_| two.is_none()) {
            let at = secs(at.x).clamp(0.0, src.0.seconds());
            self.focus = Focus::Arrange;
            if s.drag_started()
                && let Some(o) = ui.input(|i| i.pointer.press_origin())
            {
                self.wave.sel = Some((secs(o.x).clamp(0.0, src.0.seconds()), at));
            } else if s.dragged() {
                if let Some(sel) = &mut self.wave.sel {
                    sel.1 = at;
                }
            } else if s.clicked() {
                self.wave.sel = None;
                if self.rec.is_none() {
                    self.seek(start + (at - offset) / speed * bpm / 60.0);
                }
            }
        }
        let bar = Rect::from_min_max(pos2(r.left(), r.bottom()), full.max);
        hscroll(ui, bar, "wave-scroll", &mut self.wave.x, r.width() as f64 / pps, src.0.seconds());
    }
}
