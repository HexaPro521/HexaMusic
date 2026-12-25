//! Motion. It only changes how things are drawn: the project, and what a click hits, are already
//! where they are going. Everything settles by itself, so an idle window stops redrawing.

use super::widgets::*;
use crate::model::Id;
use egui::{Color32, Context, Painter, Rect, Shape, Ui, pos2, vec2};
use std::collections::HashMap;

/// Whether the user wants animations. Kept as egui's own animation time, which its windows also follow.
pub fn on(ctx: &Context) -> bool {
    ctx.global_style().animation_time > 0.0
}
pub fn apply(ctx: &Context, want: bool) {
    if on(ctx) != want {
        hexa_ui::motion(ctx, want);
    }
}
pub fn dt(ctx: &Context) -> f32 {
    ctx.input(|i| i.stable_dt).min(0.1)
}
fn out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Follows `to` smoothly; a higher rate is quicker. A value that was not on screen a moment ago starts there.
pub fn ease(ctx: &Context, id: egui::Id, to: f32, rate: f32) -> f32 {
    follow(ctx, id, to, rate, false)
}
/// As `ease`, but `now` keeps up exactly, for what the pointer is holding.
pub fn follow(ctx: &Context, id: egui::Id, to: f32, rate: f32, now: bool) -> f32 {
    let pass = ctx.cumulative_pass_nr();
    let old = ctx.data(|d| d.get_temp::<(f32, u64)>(id)).filter(|o| !now && o.1 + 2 >= pass && on(ctx));
    let mut v = old.map_or(to, |o| o.0);
    if v != to {
        v += (to - v) * (1.0 - (-dt(ctx) * rate).exp());
        if (to - v).abs() < 0.004 { v = to } else { ctx.request_repaint() }
    }
    ctx.data_mut(|d| d.insert_temp(id, (v, pass)));
    v
}
pub fn ease_on(ctx: &Context, id: egui::Id, on: bool) -> f32 {
    ease(ctx, id, on as u8 as f32, 22.0)
}

/// Brightness of a note `play` beats into its clip: a flash, a steady light, then a short tail.
pub fn glow(moving: bool, play: f64, start: f64, len: f64, beat_secs: f64) -> f32 {
    let (since, past) = (((play - start) * beat_secs) as f32, ((play - start - len) * beat_secs) as f32);
    if since < 0.0 {
        return 0.0;
    }
    if !moving {
        return if past < 0.0 { 0.75 } else { 0.0 };
    }
    (0.55 + 0.45 * (-since / 0.12).exp()) * (1.0 - past / 0.25).clamp(0.0, 1.0)
}

/// Light behind a moving playhead.
pub fn trail(p: &Painter, x: f32, y: egui::Rangef, c: Color32, strength: f32) {
    if strength > 0.0 && on(p.ctx()) {
        let mut m = egui::Mesh::default();
        for (x, c) in [(x - 42.0, Color32::TRANSPARENT), (x, c.gamma_multiply(0.16 * strength * p.opacity()))] {
            m.colored_vertex(pos2(x, y.min), c);
            m.colored_vertex(pos2(x, y.max), c);
        }
        m.add_triangle(0, 1, 2);
        m.add_triangle(1, 2, 3);
        p.add(Shape::mesh(m));
    }
}

/// Line under the chosen one of several tabs; it slides to the next.
pub fn underline(ui: &Ui, id: &str, r: Rect) {
    let id = ui.scope_id().with(id);
    let at = |k: &str, v| ease(ui.ctx(), id.with(k), v, 22.0);
    let x = at("l", r.left() + 4.0)..=at("r", r.right() - 4.0);
    ui.painter().rect_filled(Rect::from_x_y_ranges(x, r.bottom() - 2.0..=r.bottom()), 1.0, ACCENT);
}

/// Draws one of several pages; changing to another number slides it in from that side.
pub fn page(ui: &mut Ui, id: &str, at: i32, f: impl FnOnce(&mut Ui)) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique(("page", id));
    let (old, mut dir, mut t) = ctx.data(|d| d.get_temp::<(i32, f32, f32)>(id)).unwrap_or((at, 0.0, 1.0));
    if old != at {
        (dir, t) = (if at > old { 1.0 } else { -1.0 }, 0.0);
    }
    t = if on(&ctx) { (t + dt(&ctx) / 0.2).min(1.0) } else { 1.0 };
    ctx.data_mut(|d| d.insert_temp(id, (at, dir, t)));
    if t >= 1.0 {
        return f(ui);
    }
    ctx.request_repaint();
    let (layer, was) = (ui.layer_id(), ui.opacity());
    let first = ctx.graphics_mut(|g| g.entry(layer).next_idx());
    ui.multiply_opacity(out(t));
    f(ui);
    ui.set_opacity(was);
    let by = egui::emath::TSTransform::from_translation(vec2(dir * 28.0 * (1.0 - out(t)), 0.0));
    ctx.graphics_mut(|g| {
        let g = g.entry(layer);
        g.transform_range(first, g.next_idx(), by);
    });
}

/// Turns the page smoothly when the view follows the playhead.
#[derive(Default)]
pub struct Glide(Option<(f64, f64)>);
impl Glide {
    /// Scrolling by hand since the last frame ends it.
    pub fn step(&mut self, ctx: &Context, x: &mut f64, to: Option<f64>, ppb: f64) {
        let to = to.or(self.0.filter(|g| g.1 == *x).map(|g| g.0));
        self.0 = None;
        let Some(to) = to else { return };
        let left = (to - *x) * (-dt(ctx) as f64 * 13.0).exp();
        if on(ctx) && (left * ppb).abs() > 0.5 {
            *x = to - left;
            self.0 = Some((to, *x));
            ctx.request_repaint();
        } else {
            *x = to;
        }
    }
}

struct Item {
    group: u64,
    x: f64,
    len: f64,
    y: f32,
    dx: f64,
    dy: f32,
    /// From 0 when new to 1; below 0 it is waiting its turn.
    age: f32,
    color: Color32,
    seen: bool,
}
pub struct Ghost {
    pub x: f64,
    pub len: f64,
    pub y: f32,
    pub color: Color32,
    /// 1 when removed, falling to 0.
    pub left: f32,
}
/// How far from its real place something is drawn, and how much of it is there.
pub struct Pose {
    pub dx: f64,
    pub dy: f32,
    pub size: f32,
}
/// Remembers clips or notes between frames, so that new ones grow, moved ones glide and deleted ones fade.
#[derive(Default)]
pub struct Stage {
    items: HashMap<Id, Item>,
    pub ghosts: Vec<Ghost>,
    scope: Option<Id>,
    primed: bool,
    on: bool,
    dt: f32,
}
impl Stage {
    /// Another scope is another set of things, which are simply there.
    pub fn start(&mut self, ctx: &Context, scope: Id) {
        if self.scope != Some(scope) {
            *self = Self { scope: Some(scope), ..Self::default() };
        }
        (self.on, self.dt) = (on(ctx), dt(ctx));
        self.items.values_mut().for_each(|i| i.seen = false);
    }
    /// `y` only animates together with `group`, so scrolling and moving rows do not count as moves.
    #[allow(clippy::too_many_arguments)]
    pub fn place(&mut self, id: Id, group: u64, x: f64, len: f64, y: f32, color: Color32, first: f32) -> Pose {
        let age = if self.primed { 0.0 } else { first };
        let i = self.items.entry(id).or_insert(Item { group, x, len, y, dx: 0.0, dy: 0.0, age, color, seen: true });
        // A start that moves together with the length is a trimmed edge, which must stay under the pointer.
        if i.len == len {
            i.dx += i.x - x;
        }
        if i.group != group {
            i.dy += i.y - y;
        }
        (i.group, i.x, i.len, i.y, i.color, i.seen) = (group, x, len, y, color, true);
        if self.on {
            let k = (-self.dt * 24.0).exp();
            (i.dx, i.dy, i.age) = (i.dx * k as f64, i.dy * k, (i.age + self.dt / 0.2).min(1.0));
        } else {
            (i.dx, i.dy, i.age) = (0.0, 0.0, 1.0);
        }
        if i.dx.abs() < 0.002 {
            i.dx = 0.0;
        }
        if i.dy.abs() < 0.01 {
            i.dy = 0.0;
        }
        Pose { dx: i.dx, dy: i.dy, size: out(i.age) }
    }
    pub fn finish(&mut self, ctx: &Context) {
        self.primed = true;
        self.ghosts.iter_mut().for_each(|g| g.left -= self.dt / 0.18);
        let (on, ghosts) = (self.on, &mut self.ghosts);
        self.items.retain(|_, i| {
            if !i.seen && on {
                ghosts.push(Ghost { x: i.x, len: i.len, y: i.y, color: i.color, left: 1.0 });
            }
            i.seen
        });
        ghosts.retain(|g| on && g.left > 0.0);
        if !ghosts.is_empty() || self.items.values().any(|i| i.age < 1.0 || i.dx != 0.0 || i.dy != 0.0) {
            ctx.request_repaint();
        }
    }
}

/// A track's place in the song: top edge, open part of its automation lane, and how much it has appeared.
#[derive(Clone, Copy)]
pub struct Row {
    pub y: f32,
    pub auto: f32,
    pub shown: f32,
}
#[derive(Default)]
pub struct Motion {
    pub clips: Stage,
    pub notes: Stage,
    rows: HashMap<Id, Row>,
}
impl Motion {
    /// Takes where each track belongs (with 0 or 1 for its automation lane), gives where to draw it.
    pub fn rows(&mut self, ctx: &Context, to: &[(Id, f32, f32)]) -> Vec<Row> {
        let (k, fresh, on) = (1.0 - (-dt(ctx) * 20.0).exp(), self.rows.is_empty(), on(ctx));
        let mut busy = false;
        let v: Vec<Row> = to
            .iter()
            .map(|&(id, y, auto)| {
                let end = Row { y, auto, shown: 1.0 };
                let mut r = self.rows.get(&id).copied().unwrap_or(Row { shown: if fresh { 1.0 } else { 0.0 }, ..end });
                for (v, to, eps) in [(&mut r.y, y, 0.3), (&mut r.auto, auto, 0.005), (&mut r.shown, 1.0, 0.01)] {
                    *v += (to - *v) * k;
                    if !on || (to - *v).abs() < eps { *v = to } else { busy = true }
                }
                r
            })
            .collect();
        self.rows = to.iter().map(|t| t.0).zip(v.iter().copied()).collect();
        if busy {
            ctx.request_repaint();
        }
        v
    }
}

/// How far in a message is: 0 off screen, 1 in place.
pub fn toast(ctx: &Context, age: f32, left: f32) -> f32 {
    if !on(ctx) {
        return 1.0;
    }
    if age < 0.22 || left < 0.22 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f32(left - 0.21));
    }
    out(age / 0.22) * out(left / 0.22)
}
