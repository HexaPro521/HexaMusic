//! Look and small custom controls.

use super::anim;
use crate::model::gain_to_db;
use crate::params::Param;
use egui::{Align2, Color32, CursorIcon, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

const P: hexa_ui::Palette = hexa_ui::Palette::dark(&hexa_ui::MUSIC);
pub const BG: Color32 = P.bg;
pub const PANEL: Color32 = P.panel;
pub const PANEL2: Color32 = P.window;
pub const LINE: Color32 = P.line;
pub const LINE_SOFT: Color32 = Color32::from_rgb(38, 38, 40);
pub const TEXT: Color32 = P.text;
pub const DIM: Color32 = P.dim;
pub const ACCENT: Color32 = P.accent;
pub const RED: Color32 = Color32::from_rgb(240, 84, 84);
pub const GREEN: Color32 = Color32::from_rgb(98, 210, 130);
pub const BLUE: Color32 = Color32::from_rgb(94, 182, 255);

pub fn theme(ctx: &egui::Context) {
    ctx.set_fonts(hexa_ui::fonts());
    hexa_ui::install(ctx, &hexa_ui::MUSIC);
    ctx.set_theme(egui::Theme::Dark);
}

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

pub fn text(p: &egui::Painter, at: Pos2, a: Align2, s: impl ToString, size: f32, c: Color32) -> Rect {
    p.text(at, a, s, FontId::proportional(size), c)
}

/// Small square on/off button that lights up in its own colour.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str, color: Color32, tip: &str) -> Response {
    let mut r = lamp(ui, *on, label, color, tip);
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r
}
pub fn lamp(ui: &mut Ui, on: bool, label: &str, color: Color32, tip: &str) -> Response {
    let t = anim::ease_on(ui.ctx(), ui.next_auto_id().with("lamp"), on);
    let text = egui::RichText::new(label).size(11.0).strong().color(mix(DIM, Color32::BLACK, t));
    let b = egui::Button::new(text).min_size(if ui.spacing().interact_size.y > 24.0 { vec2(28.0, 26.0) } else { vec2(21.0, 18.0) }).fill(mix(PANEL2, color, t)).stroke(Stroke::new(1.0, LINE));
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(3.0, 1.0);
        ui.add(b)
    })
    .inner
    .on_hover_text(tip)
}

/// Drag vertically, Shift for fine control, double-click to reset.
pub fn drag_value(ui: &Ui, r: &mut Response, spec: &Param, v: &mut f32, pixels: f32) {
    let before = *v;
    if r.double_clicked() {
        *v = spec.def;
    } else if r.dragged() {
        // Kept unrounded between frames so slow drags still move stepped values.
        let d = r.drag_delta();
        let fine = if ui.input(|i| i.modifiers.shift) { 0.15 } else { 1.0 };
        let start = ui.data(|m| m.get_temp::<f32>(r.id)).unwrap_or(spec.to_norm(*v));
        let start = if r.drag_started() { spec.to_norm(*v) } else { start };
        let n = (start + (d.x * 0.4 - d.y) * fine / pixels).clamp(0.0, 1.0);
        ui.data_mut(|m| m.insert_temp(r.id, n));
        *v = spec.from_norm(n);
    }
    if *v != before {
        r.mark_changed();
    }
}

pub fn knob(ui: &mut Ui, spec: &Param, v: &mut f32, color: Color32, automated: bool) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(58.0, 62.0), Sense::click_and_drag());
    drag_value(ui, &mut r, spec, v, 160.0);
    r.widget_info(|| egui::WidgetInfo::slider(true, *v as f64, spec.name));
    let p = ui.painter_at(rect);
    let hot = r.hovered() || r.dragged();
    text(&p, pos2(rect.center().x, rect.top()), Align2::CENTER_TOP, spec.name, 9.5, DIM);
    let c = pos2(rect.center().x, rect.top() + 31.0);
    let rad = 14.0;
    let ang = |n: f32| (135.0 + 270.0 * n).to_radians();
    let arc = |a: f32, b: f32| -> Vec<Pos2> {
        let steps = ((b - a).abs() * 24.0) as usize + 2;
        (0..=steps).map(|i| c + Vec2::angled(ang(a + (b - a) * i as f32 / steps as f32)) * rad).collect()
    };
    let n = anim::follow(ui.ctx(), r.id.with("n"), spec.to_norm(*v), 20.0, r.dragged());
    let glow = anim::ease_on(ui.ctx(), r.id.with("hot"), hot);
    let zero = if spec.min < 0.0 && spec.max > 0.0 { spec.to_norm(0.0) } else { 0.0 };
    p.line(arc(0.0, 1.0), Stroke::new(3.0, LINE));
    p.line(arc(zero.min(n), zero.max(n)), Stroke::new(3.0, color));
    p.circle_filled(c, 9.0 + glow, mix(Color32::from_rgb(64, 64, 66), Color32::from_rgb(85, 85, 87), glow));
    let d = Vec2::angled(ang(n));
    p.line_segment([c + d * 3.0, c + d * 9.0], Stroke::new(2.0, TEXT));
    if automated {
        p.circle_filled(pos2(rect.right() - 6.0, rect.top() + 16.0), 2.5, RED);
    }
    text(&p, pos2(rect.center().x, rect.bottom()), Align2::CENTER_BOTTOM, spec.format(*v), 9.5, if hot { ACCENT } else { TEXT });
    r.on_hover_cursor(CursorIcon::ResizeVertical)
}

/// Knob without caption, for pan in narrow places.
pub fn mini_knob(ui: &mut Ui, spec: &Param, v: &mut f32, color: Color32) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click_and_drag());
    drag_value(ui, &mut r, spec, v, 120.0);
    let c = rect.center();
    let ang = |n: f32| (135.0 + 270.0 * n).to_radians();
    let n = anim::follow(ui.ctx(), r.id.with("n"), spec.to_norm(*v), 20.0, r.dragged());
    let (a, b) = (n.min(0.5), n.max(0.5));
    let pts: Vec<Pos2> = (0..=12).map(|i| c + Vec2::angled(ang(a + (b - a) * i as f32 / 12.0)) * 8.0).collect();
    ui.painter().circle(c, 8.0, BG, Stroke::new(2.0, LINE));
    ui.painter().line(pts, Stroke::new(2.0, color));
    ui.painter().line_segment([c, c + Vec2::angled(ang(n)) * 7.0], Stroke::new(1.5, TEXT));
    let s = pan_text(*v);
    r.widget_info(|| egui::WidgetInfo::slider(true, *v as f64, spec.name));
    r.on_hover_text(format!("Pan {s}  (double-click to centre)"))
}
pub fn pan_text(v: f32) -> String {
    match (v * 100.0).round() as i32 {
        0 => "centre".into(),
        n if n < 0 => format!("{}% L", -n),
        n => format!("{n}% R"),
    }
}

/// Position of a level on faders and meters: more room near 0 dB.
pub fn db_pos(db: f32) -> f32 {
    ((db + 60.0) / 66.0).clamp(0.0, 1.0).powf(1.8)
}
fn pos_db(n: f32) -> f32 {
    n.clamp(0.0, 1.0).powf(1.0 / 1.8) * 66.0 - 60.0
}

pub fn fader(ui: &mut Ui, db: &mut f32, size: Vec2, vertical: bool) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let len = if vertical { rect.height() - 16.0 } else { rect.width() - 10.0 };
    if r.double_clicked() {
        *db = 0.0;
        r.mark_changed();
    } else if r.dragged() {
        let d = r.drag_delta();
        let fine = if ui.input(|i| i.modifiers.shift) { 0.15 } else { 1.0 };
        *db = pos_db(db_pos(*db) + if vertical { -d.y } else { d.x } * fine / len);
        r.mark_changed();
    }
    let n = anim::follow(ui.ctx(), r.id.with("n"), db_pos(*db), 20.0, r.dragged());
    let hot = anim::ease_on(ui.ctx(), r.id.with("hot"), r.hovered() || r.dragged());
    let p = ui.painter();
    if vertical {
        let y = |n: f32| rect.bottom() - 8.0 - n * len;
        p.rect_filled(Rect::from_center_size(rect.center(), vec2(4.0, rect.height() - 8.0)), 2.0, BG);
        for d in [6.0, 0.0, -6.0, -12.0, -24.0, -48.0] {
            p.hline(rect.left()..=rect.left() + 5.0, y(db_pos(d)), Stroke::new(1.0, if d == 0.0 { DIM } else { LINE }));
        }
        let cap = Rect::from_center_size(pos2(rect.center().x, y(n)), vec2(rect.width() - 8.0, 15.0));
        p.rect(cap, 3.0, mix(Color32::from_rgb(95, 95, 97), Color32::from_rgb(112, 120, 140), hot), Stroke::new(1.0, BG), StrokeKind::Outside);
        p.hline(cap.x_range().shrink(3.0), cap.center().y, Stroke::new(1.5, TEXT));
    } else {
        let y = rect.center().y;
        let x = rect.left() + 5.0 + n * len;
        p.hline(rect.x_range(), y, Stroke::new(3.0, BG));
        p.hline(rect.left()..=x, y, Stroke::new(3.0, DIM));
        p.circle_filled(pos2(x, y), 5.0 + hot, mix(TEXT, ACCENT, hot));
    }
    r.widget_info(|| egui::WidgetInfo::slider(true, *db as f64, "Volume"));
    r.on_hover_text(format!("{} (double-click for 0 dB)", db_text(*db)))
}
pub fn db_text(db: f32) -> String {
    if db <= -59.9 { "-inf dB".into() } else { format!("{db:+.1} dB") }
}

/// `hold` marks the highest recent level with a line.
pub fn meter(p: &egui::Painter, rect: Rect, level: [f32; 2], hold: [(f32, f32); 2], vertical: bool) {
    let green = Color32::from_rgb(84, 190, 116);
    for ch in 0..2 {
        let n = db_pos(gain_to_db(level[ch]));
        let top = db_pos(gain_to_db(hold[ch].0));
        let ink = if hold[ch].0 >= 0.89 { RED } else if hold[ch].0 > 0.35 { ACCENT } else { green };
        if vertical {
            let w = (rect.width() - 1.0) / 2.0;
            let r = Rect::from_min_size(pos2(rect.left() + ch as f32 * (w + 1.0), rect.top()), vec2(w, rect.height()));
            p.rect_filled(r, 1.0, BG);
            let part = |a: f32, b: f32, c| {
                if n > a {
                    p.rect_filled(Rect::from_x_y_ranges(r.x_range(), r.bottom() - n.min(b) * r.height()..=r.bottom() - a * r.height()), 0.0, c)
                } else {
                    p.add(egui::Shape::Noop)
                };
            };
            part(0.0, db_pos(-9.0), green);
            part(db_pos(-9.0), db_pos(-1.0), ACCENT);
            part(db_pos(-1.0), 1.0, RED);
            if top > 0.02 {
                p.hline(r.x_range(), r.bottom() - top * r.height(), Stroke::new(1.0, ink));
            }
        } else {
            let h = (rect.height() - 1.0) / 2.0;
            let r = Rect::from_min_size(pos2(rect.left(), rect.top() + ch as f32 * (h + 1.0)), vec2(rect.width(), h));
            p.rect_filled(r, 1.0, BG);
            let c = if level[ch] >= 0.89 { RED } else if level[ch] > 0.35 { ACCENT } else { green };
            p.rect_filled(Rect::from_min_size(r.min, vec2(r.width() * n, h)), 1.0, c);
            if top > 0.02 {
                p.vline(r.left() + top * r.width(), r.y_range(), Stroke::new(1.0, ink));
            }
        }
    }
}

/// Horizontal scroll bar over `total` units with `view` visible, starting at `pos`.
pub fn hscroll(ui: &mut Ui, rect: Rect, id: &str, pos: &mut f64, view: f64, total: f64) {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    let total = total.max(*pos + view).max(0.001);
    if r.dragged() {
        *pos += r.drag_delta().x as f64 / rect.width() as f64 * total;
    } else if r.clicked()
        && let Some(p) = r.interact_pointer_pos()
    {
        *pos = (p.x - rect.left()) as f64 / rect.width() as f64 * total - view / 2.0;
    }
    *pos = pos.clamp(0.0, (total - view).max(0.0));
    let a = rect.left() + (*pos / total) as f32 * rect.width();
    let w = ((view / total) as f32 * rect.width()).max(20.0);
    ui.painter().rect_filled(rect, 0.0, BG);
    let c = mix(LINE, Color32::from_rgb(99, 99, 101), anim::ease_on(ui.ctx(), r.id.with("hot"), r.hovered() || r.dragged()));
    ui.painter().rect_filled(Rect::from_min_size(pos2(a, rect.top() + 2.0), vec2(w, rect.height() - 4.0)), 4.0, c);
}

/// A shortcut as it is called on this computer.
pub fn keys(ctx: &egui::Context, s: &str) -> String {
    if ctx.os().is_mac() { s.replace("Ctrl+wheel", "Cmd+wheel").replace("Ctrl", "Cmd").replace("Alt", "Option") } else { s.into() }
}

/// Bars and beats behind a timeline. Returns nothing; labels go in the ruler.
pub fn grid(p: &egui::Painter, rect: Rect, first: f64, ppb: f64, bar: f64, unit: f64, snap: f64) {
    let x = |b: f64| rect.left() + ((b - first) * ppb) as f32;
    let last = first + rect.width() as f64 / ppb;
    let lines = |step: f64, c: Color32| {
        if step <= 0.0 || step * ppb < 7.0 {
            return;
        }
        let mut i = (first / step).floor() as i64;
        while i as f64 * step <= last {
            p.vline(p.round_to_pixel_center(x(i as f64 * step)), rect.y_range(), Stroke::new(1.0, c));
            i += 1;
        }
    };
    if snap < unit {
        lines(snap, LINE_SOFT);
    }
    lines(unit, Color32::from_rgb(47, 47, 49));
    lines(bar * bar_step(ppb, bar), Color32::from_rgb(72, 72, 74));
}
/// How many bars apart labels must be to stay readable.
pub fn bar_step(ppb: f64, bar: f64) -> f64 {
    let mut s = 1.0;
    while s * bar * ppb < 38.0 {
        s *= 2.0;
    }
    s
}
pub fn bar_labels(p: &egui::Painter, rect: Rect, first: f64, ppb: f64, bar: f64) {
    let step = bar_step(ppb, bar) * bar;
    let mut i = (first / step).floor() as i64;
    while i as f64 * step <= first + rect.width() as f64 / ppb {
        let x = rect.left() + ((i as f64 * step - first) * ppb) as f32;
        p.vline(x, rect.y_range(), Stroke::new(1.0, LINE));
        text(p, pos2(x + 4.0, rect.bottom() - 2.0), Align2::LEFT_BOTTOM, (i as f64 * step / bar).round() as i64 + 1, 10.5, DIM);
        i += 1;
    }
}

/// Tell screen readers what a control without a visible caption is for.
pub fn caption(r: &Response, label: &str) {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(label));
}

/// A row of buttons that scrolls sideways where it may not fit.
pub fn tool_row(ui: &mut Ui, id: &str, roomy: bool, f: impl FnOnce(&mut Ui)) {
    use egui::scroll_area::ScrollBarVisibility::AlwaysHidden;
    if roomy {
        ui.horizontal(f);
    } else {
        egui::ScrollArea::horizontal().id_salt(id).auto_shrink([false, true]).scroll_bar_visibility(AlwaysHidden).show(ui, |ui| ui.horizontal(f));
    }
}
