//! Window frame: menus, transport bar, panels, dialogs.

use super::touch::{fit, window};
use super::{anim, widgets::*};
use crate::app::{Action, App, GRIDS, Tab};
use crate::io::Format;
use crate::model::*;
use egui::{Align2, Color32, Key, Rect, RichText, Sense, Stroke, Ui, vec2};
use std::sync::atomic::Ordering::Relaxed;

impl App {
    /// One complete frame.
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.begin(&ctx);
        let title = self.title();
        if ui.data(|d| d.get_temp::<String>(egui::Id::unique("title"))) != Some(title.clone()) {
            ui.data_mut(|d| d.insert_temp(egui::Id::unique("title"), title.clone()));
            #[cfg(target_arch = "wasm32")]
            crate::platform::set_title(&title);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        anim::apply(&ctx, self.set.animations);
        self.adapt(&ctx, ui.available_size());
        let bar = egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(8, 4));
        hexa_ui::strip(ui, &hexa_ui::MUSIC);
        if self.compact {
            self.compact_frame(ui, bar);
            self.dialogs(&ctx);
            return self.end(&ctx);
        }
        egui::Panel::top("menu").frame(bar).show(ui, |ui| self.menu(ui));
        egui::Panel::top("transport").frame(bar.inner_margin(egui::Margin::symmetric(8, 6))).show(ui, |ui| self.transport(ui));
        egui::Panel::bottom("status").frame(bar.inner_margin(egui::Margin::symmetric(8, 3))).show(ui, |ui| self.status(ui));
        let mut keys = self.show_keys;
        egui::Panel::bottom("keys").frame(bar).resizable(false).show_collapsible(ui, &mut keys, |ui| self.play_surface(ui));
        if self.touch {
            egui::Panel::bottom("edit").frame(bar).show(ui, |ui| self.edit_bar(ui));
        }
        egui::Panel::bottom("editor").frame(bar).resizable(true).default_size(330.0).size_range(150.0..=620.0).show(ui, |ui| self.editor(ui));
        egui::CentralPanel::no_frame().show(ui, |ui| self.arrange(ui));
        self.dialogs(&ctx);
        self.end(&ctx);
    }

    /// Choose the layout for the space there is and whether fingers are in use.
    fn adapt(&mut self, ctx: &egui::Context, size: egui::Vec2) {
        self.compact = size.x < 900.0 || size.y < 560.0;
        let (touched, moused) = ctx.input(|i| (i.any_touches(), i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. })) && !i.any_touches()));
        let was = self.touch;
        self.touch = (was || touched) && !moused;
        let id = egui::Id::unique("touch-style");
        if ctx.data(|d| d.get_temp(id).unwrap_or(false)) != self.touch {
            ctx.data_mut(|d| d.insert_temp(id, self.touch));
            self.touch_style(ctx);
        }
        if !self.show_keys && !self.fingers.is_empty() {
            self.release_fingers();
        }
    }

    /// Phone layout: one page at a time.
    fn compact_frame(&mut self, ui: &mut Ui, bar: egui::Frame) {
        let low = ui.available_height() < 480.0;
        egui::Panel::top("transport").frame(bar).show(ui, |ui| {
            egui::ScrollArea::horizontal().id_salt("transport").auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| self.transport(ui));
        });
        egui::Panel::bottom("pages").frame(bar).show(ui, |ui| self.page_tabs(ui));
        if self.audio.as_ref().is_some_and(|a| a.is_capturing()) || self.audio_error.is_some() || !self.jobs.is_empty() {
            egui::Panel::bottom("status").frame(bar).show(ui, |ui| self.status(ui));
        }
        let mut keys = self.show_keys;
        egui::Panel::bottom("keys").frame(bar).resizable(false).show_collapsible(ui, &mut keys, |ui| self.play_surface(ui));
        let editing = !self.show_editor || self.tab == Tab::Clip;
        if editing && !(low && self.show_keys) {
            egui::Panel::bottom("edit").frame(bar).show(ui, |ui| self.edit_bar(ui));
        }
        let at = if self.show_editor { 1 + self.tab as i32 } else { 0 };
        if self.show_editor {
            egui::CentralPanel::default().frame(bar).show(ui, |ui| anim::page(ui, "phone", at, |ui| self.editor(ui)));
        } else {
            egui::CentralPanel::no_frame().show(ui, |ui| anim::page(ui, "phone", at, |ui| self.arrange(ui)));
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| self.menus(ui));
    }
    fn menus(&mut self, ui: &mut Ui) {
        ui.scope(|ui| {
            let phone = self.compact || self.touch;
            let item = |ui: &mut Ui, name: &str, key: &str| {
                let hit = ui.add(egui::Button::new(name).shortcut_text(if phone { String::new() } else { keys(ui.ctx(), key) })).clicked();
                if hit {
                    // The phone menu is nested deeper than egui closes by itself.
                    egui::Popup::close_all(ui.ctx());
                }
                hit
            };
            ui.menu_button("File", |ui| {
                ui.set_min_width(230.0);
                if item(ui, "New", "Ctrl+N") {
                    self.request(Action::New);
                }
                if item(ui, "Open...", "Ctrl+O") {
                    self.request(Action::Open(None));
                }
                let recent = self.set.recent.clone();
                ui.add_enabled_ui(!recent.is_empty(), |ui| {
                    ui.menu_button("Open recent", |ui| {
                        for f in recent {
                            if ui.button(f.file_stem().unwrap_or_default().to_string_lossy()).on_hover_text(f.to_string_lossy()).clicked() {
                                self.request(Action::Open(Some(f.as_path().into())));
                            }
                        }
                    });
                });
                if item(ui, "Open demo song", "") {
                    self.request(Action::Demo);
                }
                ui.separator();
                if item(ui, "Save", "Ctrl+S") {
                    self.save(false);
                }
                if item(ui, "Save as...", "Ctrl+Shift+S") {
                    self.save(true);
                }
                if self.library && item(ui, "Save a copy as a file...", "") {
                    self.share_project();
                }
                ui.separator();
                if item(ui, "Import audio or MIDI...", "Ctrl+I") {
                    self.import_dialog();
                }
                if item(ui, "Export audio...", "Ctrl+E") {
                    self.show_export = true;
                }
                if item(ui, "Export MIDI...", "") {
                    self.export_midi();
                }
                if crate::platform::EXIT {
                    ui.separator();
                    if item(ui, "Exit", "") {
                        self.request(Action::Quit);
                    }
                }
            });
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(200.0);
                if ui.add_enabled(self.can_undo(), egui::Button::new("Undo").shortcut_text(keys(ui.ctx(), "Ctrl+Z"))).clicked() {
                    self.undo();
                }
                if ui.add_enabled(self.can_redo(), egui::Button::new("Redo").shortcut_text(keys(ui.ctx(), "Ctrl+Y"))).clicked() {
                    self.redo();
                }
                ui.separator();
                for (n, k, f) in [
                    ("Cut", "Ctrl+X", App::cut as fn(&mut App)),
                    ("Copy", "Ctrl+C", App::copy),
                    ("Paste", "Ctrl+V", App::paste),
                    ("Duplicate", "Ctrl+D", App::duplicate),
                    ("Delete", "Del", App::delete),
                    ("Select all", "Ctrl+A", App::select_all),
                    ("Split at playhead", "S", App::split),
                ] {
                    if item(ui, n, k) {
                        f(self);
                    }
                }
            });
            ui.menu_button("Track", |ui| {
                ui.set_min_width(220.0);
                for (n, k, t) in [("Add instrument track", "Ctrl+T", TrackKind::Instrument), ("Add audio track", "Ctrl+Shift+T", TrackKind::Audio), ("Add bus", "", TrackKind::Bus)] {
                    if item(ui, n, k) {
                        self.add_track(t);
                    }
                }
                ui.separator();
                if let Some(id) = self.track.filter(|t| *t != MASTER) {
                    if ui.button("Duplicate selected track").clicked() {
                        self.track = self.p.duplicate_track(id).or(self.track);
                    }
                    if ui.button("Delete selected track").clicked() {
                        self.delete_track(id);
                    }
                }
            });
            ui.menu_button("Options", |ui| {
                ui.set_min_width(200.0);
                if ui.button("Devices...").clicked() {
                    self.show_settings = true;
                }
                ui.checkbox(&mut self.set.count_in, "Count in one bar before recording");
                ui.checkbox(&mut self.set.animations, "Animations");
                if ui.button("Stop all sound").clicked() {
                    self.stop();
                    if let Some(a) = &mut self.audio {
                        a.send(crate::engine::Cmd::Panic);
                    }
                }
            });
            ui.menu_button("Help", |ui| {
                if item(ui, if phone { "Gestures" } else { "Shortcuts and mouse" }, "F1") {
                    self.show_help = true;
                }
            });
        });
    }

    fn transport(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_height(34.0);
            if self.compact {
                ui.menu_button("Menu", |ui| self.menus(ui));
            }
            let (playing, recording) = (self.playing(), self.rec.is_some());
            let turn = std::f64::consts::PI * self.beat() / self.p.beat_len();
            let beat = |on: bool, rest: f32, by: f64| if on && anim::on(ui.ctx()) { (turn * by).cos() as f32 } else { rest };
            let (pulse, swing) = (beat(playing && recording, 1.0, 2.0) * 0.5 + 0.5, beat(playing, 1.0, 1.0));
            if icon_button(ui, Icon::Start, false, TEXT, 0.0, "Go to start (Home)").clicked() {
                self.seek(0.0);
            }
            if icon_button(ui, Icon::Stop, false, TEXT, 0.0, "Stop").clicked() {
                self.stop_button();
            }
            let tip = if playing { "Pause (Space)" } else { "Play (Space)" };
            if icon_button(ui, Icon::Play, playing && !recording, GREEN, playing as u8 as f32, tip).clicked() {
                self.play_pause();
            }
            if icon_button(ui, Icon::Record, recording, RED, pulse, "Record onto armed tracks (R)").clicked() {
                self.record();
            }
            if icon_button(ui, Icon::Loop, self.p.loop_on, ACCENT, 0.0, "Loop (L)").clicked() {
                self.p.loop_on = !self.p.loop_on;
            }
            if icon_button(ui, Icon::Metronome, self.metronome(), BLUE, if self.metronome() { swing } else { 1.0 }, "Metronome (M)").clicked() {
                self.shared.metronome.fetch_xor(true, Relaxed);
            }
            ui.add_space(4.0);

            // Position display.
            let (r, _) = ui.allocate_exact_size(vec2(178.0, 34.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(r, 4.0, BG);
            let b = self.beat();
            let (bar, unit) = (self.p.bar(), self.p.beat_len());
            let n = (b / bar + 1e-9).floor();
            let beat = ((b - n * bar) / unit + 1e-9).floor();
            let tick = ((b - n * bar - beat * unit) / unit * 100.0).max(0.0) as i32;
            let c = if recording { RED } else { ACCENT };
            // The counter flashes on each beat, more on the first of a bar.
            let since = (b / unit).fract() * unit * 60.0 / self.p.bpm;
            let flash = if playing && anim::on(ui.ctx()) { (-since * 9.0).exp() as f32 * if beat == 0.0 { 0.75 } else { 0.35 } } else { 0.0 };
            let c = mix(c, Color32::WHITE, flash);
            p.text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, format!("{:>3}.{}.{:02}", n as i64 + 1, beat as i64 + 1, tick), egui::FontId::monospace(17.0), c);
            let s = b * 60.0 / self.p.bpm;
            p.text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, format!("{}:{:04.1}", (s / 60.0) as i64, s % 60.0), egui::FontId::monospace(12.0), DIM);

            ui.add_space(4.0);
            ui.add(egui::DragValue::new(&mut self.p.bpm).range(20.0..=400.0).speed(0.2).max_decimals(2).suffix(" BPM")).on_hover_text("Tempo. Drag, or click to type.");
            if ui.button("Tap").on_hover_text("Tap the tempo").clicked() {
                self.tap_tempo();
            }
            ui.add(egui::DragValue::new(&mut self.p.sig.0).range(1..=32).speed(0.05)).on_hover_text("Beats per bar");
            ui.label("/");
            caption(&egui::ComboBox::from_id_salt("unit").width(40.0).selected_text(self.p.sig.1.to_string()).show_ui(ui, |ui| {
                for d in [2, 4, 8, 16] {
                    ui.selectable_value(&mut self.p.sig.1, d, d.to_string());
                }
            }).response, "Beat unit");
            ui.separator();
            ui.label("Grid");
            let name = GRIDS.iter().find(|g| g.1 == self.grid).map_or("", |g| g.0);
            caption(&egui::ComboBox::from_id_salt("grid").width(66.0).height(300.0).selected_text(name).show_ui(ui, |ui| {
                for (n, g) in GRIDS {
                    ui.selectable_value(&mut self.grid, g, n);
                }
            }).response, "Grid");
            ui.separator();
            if !self.compact && toggle(ui, &mut self.show_keys, "Piano", ACCENT, "Show keys or drum pads that play the selected track").changed() && self.show_keys {
                self.play_something();
            }
            if !self.touch {
                toggle(ui, &mut self.typing, "Keys", ACCENT, "Play notes with the computer keyboard: A W S E D F ... and Z / X to change octave");
            }
            if self.typing {
                ui.label(RichText::new(format!("C{}", self.octave)).color(DIM));
            }
            let end = if self.compact { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
            ui.with_layout(end, |ui| {
                let (r, m) = ui.allocate_exact_size(vec2(if self.compact { 80.0 } else { ui.available_width().clamp(60.0, 150.0) }, 14.0), Sense::click());
                meter(ui.painter(), r, self.levels.get(&MASTER).copied().unwrap_or_default(), self.holds.get(&MASTER).copied().unwrap_or_default(), false);
                if m.on_hover_text(format!("Master level. Highest peak {}. Click to reset.", db_text(gain_to_db(self.peak)))).clicked() {
                    self.peak = 0.0;
                }
            });
        });
    }

    /// The on-screen keys need an instrument to play.
    pub(crate) fn play_something(&mut self) {
        let inst = |t: &&Track| t.kind == TrackKind::Instrument;
        if !self.p.tracks.iter().filter(inst).any(|t| t.armed || Some(t.id) == self.track) {
            self.track = self.p.tracks.iter().find(inst).map(|t| t.id).or(self.track);
        }
    }

    fn editor_tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (t, n, tip) in [(Tab::Clip, "Clip editor", "F2"), (Tab::Devices, "Instrument & effects", "F3"), (Tab::Mixer, "Mixer", "F4")] {
                let r = ui.selectable_label(self.tab == t, n).on_hover_text(tip);
                if self.tab == t {
                    anim::underline(ui, "tab", r.rect);
                }
                if r.clicked() {
                    self.tab = t;
                }
            }
            ui.add_space(12.0);
            let what = match self.tab {
                Tab::Clip => self.open_clip.and_then(|c| self.p.clip(c)).map(|(t, c)| format!("{}: {}", self.p.tracks[t].name, c.name)),
                Tab::Devices => self.track.and_then(|t| self.p.track(t)).map(|t| t.name.clone()),
                Tab::Mixer => None,
            };
            ui.label(RichText::new(what.unwrap_or_default()).color(DIM));
        });
        ui.separator();
    }
    fn editor(&mut self, ui: &mut Ui) {
        if !self.compact {
            self.editor_tabs(ui);
            anim::page(ui, "editor", self.tab as i32, |ui| self.editor_page(ui));
        } else {
            self.editor_page(ui);
        }
        // Claim what is left so the panel keeps its size.
        ui.expand_to_include_rect(ui.max_rect());
    }
    fn editor_page(&mut self, ui: &mut Ui) {
        match self.tab {
            Tab::Clip => match self.open_clip.and_then(|c| self.p.clip(c)).map(|c| (c.1.id, c.1.is_midi())) {
                Some((id, true)) => self.piano(ui, id),
                Some((id, false)) => self.wave(ui, id),
                None => {
                    let msg = if self.touch { "Tap a clip in the song to edit it here" } else { "Click a clip in the song to edit it here" };
                    ui.centered_and_justified(|ui| ui.label(RichText::new(msg).color(DIM)));
                }
            },
            Tab::Devices => self.devices(ui),
            Tab::Mixer => self.mixer(ui),
        }
    }

    fn status(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let small = |s: String, c: Color32| RichText::new(s).size(11.0).color(c);
            match (&self.audio, &self.audio_error) {
                (Some(a), _) => {
                    let load = f32::from_bits(self.shared.load.load(Relaxed)) * 100.0;
                    ui.label(small(format!("{}  {} Hz", a.name, a.sr), DIM));
                    ui.label(small(format!("CPU {load:.0}%"), if load > 80.0 { RED } else { DIM }));
                    if a.is_capturing() {
                        let (secs, peak) = a.capture_status();
                        let c = if peak >= 0.99 { RED } else { ACCENT };
                        ui.label(small(format!("Recording {secs:.1} s, input {}", db_text(gain_to_db(peak))), c));
                    }
                }
                (None, Some(e)) => {
                    ui.label(small(e.clone(), RED));
                    if ui.small_button("Devices...").clicked() {
                        self.show_settings = true;
                    }
                }
                _ => {}
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for j in &self.jobs {
                    let x = f32::from_bits(j.progress.load(Relaxed));
                    if x > 0.0 && ui.small_button("Cancel").clicked() {
                        j.cancel.store(true, Relaxed);
                    }
                    if x > 0.0 {
                        ui.add(egui::ProgressBar::new(x).desired_width(140.0).desired_height(12.0));
                    } else {
                        ui.add(egui::Spinner::new().size(12.0));
                    }
                    ui.label(small(j.name.clone(), TEXT));
                }
            });
        });
    }

    // -------------------------------------------------------------- dialogs

    /// Height of the phone's status bar.
    fn top_inset(&self, _ctx: &egui::Context) -> f32 {
        #[cfg(target_os = "android")]
        return crate::platform::lock(&crate::platform::INSETS)[1] / _ctx.pixels_per_point();
        #[cfg(not(target_os = "android"))]
        0.0
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
        // On phones the buttons in use are at the bottom.
        let (corner, dir) = if self.compact { (Align2::RIGHT_TOP, 1.0) } else { (Align2::RIGHT_BOTTOM, -1.0) };
        let mut y = if self.compact { 58.0 + self.top_inset(ctx) } else { -34.0 };
        for t in &self.toasts {
            let c = if t.error { RED } else { GREEN };
            let id = egui::Id::unique(("toast", t.id));
            let now = web_time::Instant::now();
            let here = anim::toast(ctx, (now - t.born).as_secs_f32(), t.until.saturating_duration_since(now).as_secs_f32());
            let at = vec2(-14.0 + 40.0 * (1.0 - here), anim::ease(ctx, id.with("y"), y, 16.0));
            let r = egui::Area::new(id).fade_in(false).constrain(false).anchor(corner, at).order(egui::Order::Tooltip).interactable(false).show(ctx, |ui| {
                ui.multiply_opacity(here);
                egui::Frame::new().fill(PANEL2).stroke(Stroke::new(1.0, c)).corner_radius(5.0).inner_margin(10.0).show(ui, |ui| {
                    ui.set_max_width(440.0);
                    ui.label(&t.text);
                });
            });
            y += dir * (r.response.rect.height() + 6.0);
        }
        self.library_dialogs(ctx);
        if let Some(a) = self.confirm.clone() {
            let mut done = false;
            egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.heading("Save changes?");
                ui.label("This project has changes that are not saved.");
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if hexa_ui::primary(ui, &hexa_ui::MUSIC, "Save").clicked() {
                        done = self.save_then(a.clone());
                        self.confirm = None;
                    }
                    if ui.button("Don't save").clicked() {
                        done = true;
                    }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        self.confirm = None;
                    }
                });
            });
            if done {
                self.confirm = None;
                self.perform(a);
            }
        }
        if self.recover.is_some() {
            let mut answer = None;
            egui::Modal::new(egui::Id::unique("recover")).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.heading("Recover your work?");
                ui.label(if self.library { "HexaMusic stopped while opening your last project. Try again?" } else { "HexaMusic did not close normally last time. An automatic backup of unsaved work was found." });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Recover").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Discard backup").clicked() {
                        answer = Some(false);
                    }
                });
            });
            if let Some(a) = answer {
                self.resolve_recovery(a);
            }
        }
        if self.show_export {
            self.export_window(ctx);
        }
        if self.show_settings {
            self.settings_window(ctx);
        } else {
            self.devices = None;
        }
        let mut help = self.show_help;
        let (title, list) = if self.touch { ("Gestures", GESTURES) } else { ("Shortcuts and mouse", HELP) };
        window(ctx, title).open(&mut help).show(ctx, |ui| fit(ui, |ui| {
            egui::Grid::new("help").num_columns(2).spacing(vec2(24.0, 5.0)).show(ui, |ui| {
                for (k, v) in list {
                    ui.label(RichText::new(keys(ctx, k)).strong().color(if v.is_empty() { ACCENT } else { TEXT }));
                    ui.label(keys(ctx, v));
                    ui.end_row();
                }
            });
        }));
        self.show_help = help;
    }

    fn export_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut go = false;
        window(ctx, "Export audio").open(&mut open).show(ctx, |ui| fit(ui, |ui| {
            let e = &mut self.export;
            egui::Grid::new("export").num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
                ui.label("Format");
                caption(&egui::ComboBox::from_id_salt("fmt").width(170.0).selected_text(e.format.label()).show_ui(ui, |ui| {
                    for f in Format::ALL {
                        ui.selectable_value(&mut e.format, f, f.label());
                    }
                }).response, "Format");
                ui.end_row();
                ui.label("Sample rate");
                caption(&egui::ComboBox::from_id_salt("rate").width(170.0).selected_text(format!("{} Hz", e.rate)).show_ui(ui, |ui| {
                    let rates: &[u32] = if matches!(e.format, Format::Mp3(_)) { &[44100, 48000] } else { &[44100, 48000, 88200, 96000] };
                    for r in rates {
                        ui.selectable_value(&mut e.rate, *r, format!("{r} Hz"));
                    }
                }).response, "Sample rate");
                if matches!(e.format, Format::Mp3(_)) {
                    e.rate = e.rate.min(48000);
                }
                ui.end_row();
                ui.label("Range");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut e.loop_only, false, "Whole song");
                    ui.selectable_value(&mut e.loop_only, true, "Loop only");
                });
                ui.end_row();
            });
            ui.checkbox(&mut e.normalize, "Normalize to -0.3 dB");
            ui.checkbox(&mut e.stems, "One file per track (stems)");
            ui.add_space(8.0);
            go = hexa_ui::primary(ui, &hexa_ui::MUSIC, "Export...").clicked();
        }));
        self.show_export = open && !go;
        if go {
            self.export_audio();
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if self.devices.is_none() {
            self.devices = Some((crate::audio::output_names(), crate::audio::input_names()));
        }
        let (outs, ins) = self.devices.clone().unwrap_or_default();
        let midi = self.midi_names();
        let before = self.set.clone();
        let mut open = true;
        let mut rescan = false;
        let wide = (ctx.content_rect().width() - 200.0).clamp(120.0, 300.0);
        window(ctx, "Devices").open(&mut open).show(ctx, |ui| fit(ui, |ui| {
            let s = &mut self.set;
            let device = |ui: &mut Ui, id: &str, v: &mut Option<String>, list: &[String]| {
                let name = v.clone().unwrap_or(crate::platform::DEFAULT_DEVICE.into());
                caption(&egui::ComboBox::from_id_salt(id).width(wide).truncate().selected_text(name).show_ui(ui, |ui| {
                    ui.selectable_value(v, None, crate::platform::DEFAULT_DEVICE);
                    for d in list {
                        ui.selectable_value(v, Some(d.clone()), d);
                    }
                }).response, id);
            };
            egui::Grid::new("set").num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
                ui.label("Output");
                device(ui, "Output device", &mut s.output, &outs);
                ui.end_row();
                ui.label("Recording input");
                device(ui, "Recording input", &mut s.input, &ins);
                ui.end_row();
                ui.label("Buffer");
                let name = |b: u32| if b == 0 { "Automatic".to_string() } else { format!("{b} samples") };
                caption(&egui::ComboBox::from_id_salt("buf").width(wide).selected_text(name(s.buffer)).show_ui(ui, |ui| {
                    for b in [0, 128, 256, 512, 1024, 2048] {
                        ui.selectable_value(&mut s.buffer, b, name(b));
                    }
                }).response, "Buffer");
                ui.end_row();
                ui.label("Recording offset");
                ui.add(egui::DragValue::new(&mut s.rec_offset_ms).range(-500.0..=500.0).speed(0.5).suffix(" ms")).on_hover_text("Raise this if recordings land late, lower it if they land early");
                ui.end_row();
                ui.label("MIDI inputs");
                ui.vertical(|ui| {
                    if midi.is_empty() {
                        ui.label(RichText::new("None connected").color(DIM));
                    }
                    for m in &midi {
                        let mut on = !s.midi_off.contains(m);
                        if ui.checkbox(&mut on, m).changed() {
                            if on { s.midi_off.retain(|x| x != m) } else { s.midi_off.push(m.clone()) }
                        }
                    }
                });
                ui.end_row();
                ui.label("Graphics");
                ui.allocate_ui(vec2(wide, 0.0), |ui| {
                    ui.set_max_width(wide);
                    ui.add(egui::Label::new(RichText::new(&self.gpu).color(DIM)).wrap());
                });
                ui.end_row();
            });
            ui.add_space(6.0);
            rescan = ui.button("Look for devices again").clicked();
            #[cfg(target_arch = "wasm32")]
            if ui.button("Connect MIDI keyboards...").clicked() {
                crate::platform::midi_open(true);
            }
            #[cfg(target_arch = "wasm32")]
            if rescan {
                crate::platform::scan_devices();
            }
        }));
        self.show_settings = open;
        let key = |s: &crate::io::Settings| (s.output.clone(), s.input.clone(), s.buffer, s.midi_off.clone());
        if rescan || key(&before) != key(&self.set) {
            self.devices = None;
            self.open_audio(ctx);
        }
        if before != self.set {
            crate::platform::save_settings(&self.set);
        }
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Start,
    Stop,
    /// Pause while playing.
    Play,
    Record,
    Loop,
    Metronome,
}

/// `life` moves the icon: Play turns into Pause from 0 to 1, Record pulses, the needle swings from -1 to 1.
fn icon_button(ui: &mut Ui, icon: Icon, on: bool, color: Color32, life: f32, tip: &str) -> egui::Response {
    let (r, s) = ui.allocate_exact_size(vec2(36.0, 32.0), Sense::click());
    s.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let p = ui.painter();
    let ease = |k: &str, v: f32| anim::ease(ui.ctx(), s.id.with(k), v, 22.0);
    let (lit, hot) = (ease("on", on as u8 as f32), ease("hot", s.hovered() as u8 as f32));
    let press = ease("press", s.is_pointer_button_down_on() as u8 as f32);
    p.rect_filled(r.shrink(press * 2.0), 4.0, mix(mix(PANEL2, LINE, hot), mix(PANEL2, color, 0.35), lit));
    let c = r.center() + vec2(0.0, press);
    let ink = mix(TEXT, color, lit);
    let tri = |a: egui::Pos2, w: f32, h: f32| egui::Shape::convex_polygon(vec![a + vec2(0.0, -h), a + vec2(w, 0.0), a + vec2(0.0, h)], ink, Stroke::NONE);
    match icon {
        Icon::Start => {
            p.rect_filled(Rect::from_center_size(c - vec2(6.0, 0.0), vec2(2.5, 13.0)), 0.0, ink);
            p.add(tri(c + vec2(6.0, 0.0), -10.0, 6.5));
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_center_size(c, vec2(12.0, 12.0)), 1.0, ink);
        }
        Icon::Play => {
            let t = ease("play", life);
            if t <= 0.0 {
                p.add(tri(c - vec2(5.0, 0.0), 12.0, 7.5));
            } else {
                // Each half of the triangle becomes a bar.
                for (play, pause) in [([-5.0, 7.5, 1.0, 3.75], [-6.0, 6.5, -2.0, 6.5]), ([1.0, 3.75, 7.0, 0.1], [2.0, 6.5, 6.0, 6.5])] {
                    let [l, a, r, b] = std::array::from_fn(|i| egui::lerp(play[i]..=pause[i], t));
                    p.add(egui::Shape::convex_polygon(vec![c + vec2(l, -a), c + vec2(r, -b), c + vec2(r, b), c + vec2(l, a)], ink, Stroke::NONE));
                }
            }
        }
        Icon::Record => {
            if lit > 0.0 {
                p.circle_filled(c, 6.5 + 5.0 * life, RED.gamma_multiply(0.35 * lit * (1.0 - 0.6 * life)));
            }
            p.circle_filled(c, 6.5, RED);
        }
        Icon::Loop => {
            p.rect_stroke(Rect::from_center_size(c, vec2(17.0, 10.0)), 5.0, Stroke::new(2.0, ink), egui::StrokeKind::Middle);
            p.add(tri(c + vec2(-2.0, -5.0), 6.0, 4.0));
        }
        Icon::Metronome => {
            let (a, b) = (c + vec2(-6.5, 7.0), c + vec2(6.5, 7.0));
            p.add(egui::Shape::closed_line(vec![a, c + vec2(-3.0, -7.5), c + vec2(3.0, -7.5), b], Stroke::new(1.5, ink)));
            p.line_segment([c + vec2(0.0, 4.0), c + vec2(6.0 * ease("swing", life), -6.0)], Stroke::new(1.5, ink));
        }
    }
    s.on_hover_text(tip)
}

const GESTURES: &[(&str, &str)] = &[
    ("Song", ""),
    ("Drag empty space", "Scroll; pinch to zoom"),
    ("Double-tap a lane", "New MIDI clip"),
    ("Double-tap a clip", "Edit it"),
    ("Drag a clip", "Move it; drag its edges to trim"),
    ("Hold a clip", "Menu"),
    ("Box select", "Drag a box around clips"),
    ("Hold a track name", "Rename, move, delete"),
    ("Clip", ""),
    ("Tap", "Add a note (in Draw)"),
    ("Drag a note's end", "Change its length"),
    ("Hold a note", "Erase it"),
    ("Select", "Drag a box around notes"),
    ("Sound and mixer", ""),
    ("Drag a knob", "Double-tap resets it, hold to automate"),
    ("Keys", "Play and record the selected track"),
];

const HELP: &[(&str, &str)] = &[
    ("Transport", ""),
    ("Space / R / L / M", "Play or pause / record / loop / metronome"),
    ("Home, End, Left, Right", "Move the playhead"),
    ("Song", ""),
    ("Double-click a lane", "New MIDI clip"),
    ("Drag a clip", "Move it; Ctrl copies, Alt ignores the grid"),
    ("Drag a clip's edge", "Trim; drag the dots on audio clips to fade"),
    ("S, Ctrl+D, Ctrl+J", "Split at playhead, duplicate, join MIDI clips"),
    ("A button on a track", "Automation: click to add, right-click to delete a point"),
    ("Piano roll", ""),
    ("Click / right-click", "Add / erase a note"),
    ("Ctrl+drag on empty space", "Select notes with a box"),
    ("Arrow keys", "Move selected notes; Shift+Up or Down for octaves"),
    ("B", "Switch between Draw and Select"),
    ("Everywhere", ""),
    ("Ctrl+wheel, Shift+wheel", "Zoom, scroll sideways"),
    ("Drag a knob", "Shift for fine control, double-click to reset, right-click to automate"),
    ("Ctrl+Z, Ctrl+Y", "Undo, redo"),
    ("Ctrl+S, Ctrl+O, Ctrl+I, Ctrl+E", "Save, open, import, export"),
];
