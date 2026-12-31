//! Drives the real interface with a simulated mouse and keyboard.
//! Set HEXA_SHOTS to a folder to also save pictures.

use crate::app::{Action, App, Focus, Tab};
use crate::model::*;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};

type H = Harness<'static, Option<App>>;

fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(|ui, a: &mut Option<App>| a.get_or_insert_with(|| App::bare(ui.ctx())).frame(ui), None);
    h.run_steps(3);
    h
}
fn demo() -> H {
    let mut h = harness();
    app(&mut h).perform(Action::Demo);
    h.run_steps(3);
    h
}
fn app(h: &mut H) -> &mut App {
    h.state_mut().as_mut().unwrap()
}
fn button(h: &mut H, at: Pos2, b: PointerButton, pressed: bool, m: Modifiers) {
    h.event(Event::ModifiersChanged(m));
    h.event(Event::PointerButton { pos: at, button: b, pressed, modifiers: m });
    h.step();
}
fn drag(h: &mut H, from: Pos2, to: Pos2, m: Modifiers) {
    h.event(Event::PointerMoved(from));
    h.step();
    button(h, from, PointerButton::Primary, true, m);
    for i in 1..=6 {
        h.event(Event::PointerMoved(from + (to - from) * i as f32 / 6.0));
        h.step();
    }
    button(h, to, PointerButton::Primary, false, m);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
}
fn click(h: &mut H, at: Pos2, b: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.step();
    button(h, at, b, true, Modifiers::NONE);
    button(h, at, b, false, Modifiers::NONE);
    h.run_steps(2);
}
/// Middle of a track's lane at a beat.
fn lane(h: &mut H, track: usize, beat: f64) -> Pos2 {
    let a = &app(h).arr;
    pos2(a.px(beat), a.rows[track].1 + 35.0)
}
fn clip(h: &mut H, track: usize, i: usize) -> Clip {
    app(h).p.tracks[track].clips[i].clone()
}
fn note_pos(h: &mut H, n: &Note) -> Pos2 {
    let v = &app(h).piano;
    pos2(v.area.left() + ((n.start + n.len * 0.5 - v.x) * v.ppb) as f32, v.area.top() + (v.top - n.pitch as f32 + 0.5) * v.key_h)
}

#[test]
fn move_copy_and_trim_clips() {
    let mut h = demo();
    let (a, b) = (lane(&mut h, 1, 2.0), lane(&mut h, 1, 34.0));
    drag(&mut h, a, b, Modifiers::NONE);
    let moved = app(&mut h).p.tracks[1].clips.iter().map(|c| c.start).collect::<Vec<_>>();
    assert_eq!(moved, [16.0, 32.0]);
    app(&mut h).undo();
    h.run_steps(2);
    assert_eq!(clip(&mut h, 1, 0).start, 0.0, "one undo restores a whole drag");

    drag(&mut h, a, b, Modifiers::COMMAND);
    let mut s: Vec<f64> = app(&mut h).p.tracks[1].clips.iter().map(|c| c.start).collect();
    s.sort_by(f64::total_cmp);
    assert_eq!(s, [0.0, 16.0, 32.0]);

    // Right edge of the drum clip that ends at 32.
    let (a, b) = (lane(&mut h, 0, 32.0) - vec2(2.0, 0.0), lane(&mut h, 0, 24.0) - vec2(2.0, 0.0));
    drag(&mut h, a, b, Modifiers::NONE);
    assert_eq!(clip(&mut h, 0, 1).end(112.0), 24.0);
    let (a, b) = (lane(&mut h, 0, 16.0) + vec2(2.0, 0.0), lane(&mut h, 0, 18.0) + vec2(2.0, 0.0));
    app(&mut h).p.tracks[0].clips.remove(0);
    drag(&mut h, a, b, Modifiers::NONE);
    let c = clip(&mut h, 0, 0);
    assert_eq!((c.start, c.end(112.0)), (18.0, 24.0));
}

#[test]
fn dragging_to_the_wrong_kind_of_track_is_refused() {
    let mut h = demo();
    let (a, b) = (lane(&mut h, 4, 18.0), lane(&mut h, 5, 18.0));
    drag(&mut h, a, b, Modifiers::NONE);
    assert_eq!((app(&mut h).p.tracks[4].clips.len(), app(&mut h).p.tracks[5].clips.len()), (1, 0));
}

#[test]
fn marquee_copy_paste_delete() {
    let mut h = demo();
    let (a, b) = (lane(&mut h, 1, 36.0), lane(&mut h, 3, 20.0));
    drag(&mut h, a, b, Modifiers::NONE);
    assert_eq!(app(&mut h).clips.len(), 3);
    h.event(Event::Copy);
    h.step();
    app(&mut h).seek(32.0);
    h.event(Event::Paste("HexaMusic".into()));
    h.run_steps(2);
    assert_eq!(app(&mut h).p.end(), 48.0);
    let n = |h: &mut H| app(h).p.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
    assert_eq!(n(&mut h), 12);
    h.key_press(Key::Delete);
    h.run_steps(2);
    assert_eq!(n(&mut h), 9);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(2);
    assert_eq!(n(&mut h), 12);
}

#[test]
fn new_clip_and_notes() {
    let mut h = harness();
    let at = lane(&mut h, 1, 5.0);
    h.event(Event::PointerMoved(at));
    h.step();
    for _ in 0..2 {
        button(&mut h, at, PointerButton::Primary, true, Modifiers::NONE);
        button(&mut h, at, PointerButton::Primary, false, Modifiers::NONE);
    }
    h.run_steps(3);
    let c = clip(&mut h, 1, 0);
    assert_eq!((c.start, c.len_beats(120.0), app(&mut h).tab), (4.0, 8.0, Tab::Clip));

    // Draw: a click adds a note on the grid, a drag gives it length.
    let v = &app(&mut h).piano;
    let (area, ppb) = (v.area, v.ppb);
    let p = pos2(area.left() + (1.05 * ppb) as f32, area.center().y);
    drag(&mut h, p, p + vec2((1.9 * ppb) as f32, 0.0), Modifiers::NONE);
    let n = clip(&mut h, 1, 0).notes()[0];
    assert_eq!((n.start, n.len), (1.0, 2.0));

    // Move it a third up and one beat later.
    let from = note_pos(&mut h, &n);
    let to = from + vec2(ppb as f32, -4.0 * app(&mut h).piano.key_h);
    drag(&mut h, from, to, Modifiers::NONE);
    let m = clip(&mut h, 1, 0).notes()[0];
    assert_eq!((m.start, m.pitch, m.len), (2.0, n.pitch + 4, 2.0));

    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    assert_eq!(clip(&mut h, 1, 0).notes()[0].pitch, n.pitch + 5);

    // Ctrl-drag copies.
    let m = clip(&mut h, 1, 0).notes()[0];
    let from = note_pos(&mut h, &m);
    drag(&mut h, from, from + vec2((2.0 * ppb) as f32, 0.0), Modifiers::COMMAND);
    assert_eq!(clip(&mut h, 1, 0).notes().len(), 2);

    assert_eq!(app(&mut h).focus, Focus::Notes);
    let m = clip(&mut h, 1, 0).notes()[0];
    let at = note_pos(&mut h, &m);
    click(&mut h, at, PointerButton::Secondary);
    assert_eq!(clip(&mut h, 1, 0).notes().len(), 1);
}

#[test]
fn chords_and_arpeggios() {
    use super::piano::chord;
    assert_eq!(chord(0, 60, 0, 0), [60]);
    // D in C major is minor; so is A in C major.
    assert_eq!(chord(1, 62, 0, 1), [62, 65, 69]);
    assert_eq!(chord(1, 57, 0, 1), [57, 60, 64]);
    assert_eq!(chord(8, 120, 0, 0), [120, 124, 127]);
    let mut h = demo();
    let id = clip(&mut h, 1, 0).id;
    app(&mut h).open(id);
    app(&mut h).p.clip_mut(id).unwrap().notes_mut().unwrap().clear();
    app(&mut h).piano.chord = 2;
    h.run_steps(3);
    let v = &app(&mut h).piano;
    let (area, ppb) = (v.area, v.ppb);
    let p = pos2(area.left() + (1.05 * ppb) as f32, area.center().y);
    drag(&mut h, p, p + vec2((1.9 * ppb) as f32, 0.0), Modifiers::NONE);
    let notes = clip(&mut h, 1, 0).notes().to_vec();
    assert_eq!(notes.len(), 3);
    assert!(notes.iter().all(|n| n.start == 1.0 && n.len == 2.0));
    assert_eq!((notes[1].pitch - notes[0].pitch, notes[2].pitch - notes[0].pitch), (4, 7));
    shot(&mut h, "chord");
    h.get_by_label("Arpeggio").click();
    h.run_steps(3);
    let c = clip(&mut h, 1, 0);
    let made = c.notes();
    assert!(made.len() > 3 && made.windows(2).all(|n| n[1].start > n[0].start), "{made:?}");
    app(&mut h).undo();
    h.run_steps(2);
    assert_eq!(clip(&mut h, 1, 0).notes().len(), 3);
}

#[test]
fn chord_rows() {
    let mut h = demo();
    let c = clip(&mut h, 1, 0);
    app(&mut h).open(c.id);
    app(&mut h).p.clip_mut(c.id).unwrap().notes_mut().unwrap().clear();
    h.run_steps(3);
    let bar = app(&mut h).p.bar();
    for times in 1..=2 {
        h.get_by_label("Chord row").click();
        h.run_steps(4);
        if times == 1 { shot(&mut h, "chord-row") }
        h.get_by_label("Pop:  C  G  Am  F").click();
        h.run_steps(4);
        let c = clip(&mut h, 1, 0);
        assert_eq!(c.notes().len(), 16 * times);
        let last = c.notes().iter().map(|n| n.start + n.len).fold(0.0, f64::max);
        assert_eq!(last, bar * 4.0 * times as f64);
        assert_eq!(app(&mut h).notes.len(), 16);
    }
    app(&mut h).undo();
    h.run_steps(2);
    assert_eq!(clip(&mut h, 1, 0).notes().len(), 16);
    shot(&mut h, "chord-row-notes");
}

#[test]
fn automation_points() {
    let mut h = demo();
    let (y, x) = (app(&mut h).arr.rows[3].1 + 66.0, app(&mut h).arr.px(8.0));
    let n = app(&mut h).p.tracks[3].auto[0].points.len();
    click(&mut h, pos2(x, y + 10.0), PointerButton::Primary);
    let pts = app(&mut h).p.tracks[3].auto[0].points.clone();
    assert_eq!((pts.len(), pts[1].0), (n + 1, 8.0));
    drag(&mut h, pos2(x, y + 10.0), pos2(x, y + 40.0), Modifiers::NONE);
    let pts = app(&mut h).p.tracks[3].auto[0].points.clone();
    assert!(pts.len() == n + 1 && pts[1].1 < 0.4, "{pts:?}");
    click(&mut h, pos2(x, y + 40.0), PointerButton::Secondary);
    assert_eq!(app(&mut h).p.tracks[3].auto[0].points.len(), n);
}

#[test]
fn audio_import_edit_and_export() {
    let dir = std::env::temp_dir().join(format!("hexamusic-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("tone.wav");
    let tone: Vec<f32> = (0..96000).map(|i| (i as f32 * 0.05).sin() * 0.25).collect();
    crate::io::save_audio(&wav, &[tone.clone(), tone], 48000, crate::io::Format::Wav24).unwrap();
    let wait = |h: &mut H| {
        for _ in 0..500 {
            h.step();
            if app(h).jobs.is_empty() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("job did not finish");
    };
    let mut h = harness();
    app(&mut h).import(wav.as_path(), 4.0, None);
    wait(&mut h);
    let c = clip(&mut h, 2, 0);
    assert_eq!((c.start, c.end(120.0)), (4.0, 8.0));
    app(&mut h).tab = Tab::Clip;
    h.run_steps(2);
    shot(&mut h, "wave");
    h.get_by_label("Normalize").click();
    h.run_steps(1);
    wait(&mut h);
    h.get_by_label("Stretch").click();
    h.run_steps(1);
    wait(&mut h);
    let ClipKind::Audio { source, len, .. } = clip(&mut h, 2, 0).kind else { panic!() };
    assert!((len - 2.0).abs() < 1e-6);
    let peak = app(&mut h).p.sources[&source].0.ch[0].iter().fold(0.0f32, |a, s| a.max(s.abs()));
    assert!((peak - 0.966).abs() < 0.02, "{peak}");

    let out = dir.join("out.wav");
    app(&mut h).render(Some(out.clone()));
    wait(&mut h);
    let a = crate::io::load_audio(&out).unwrap();
    assert!(a.seconds() >= 3.99 && a.ch[0][120000..].iter().any(|s| s.abs() > 0.5));
    let song = dir.join("s.hexamusic");
    assert!(app(&mut h).save_to(song.clone()) && !app(&mut h).dirty());
    app(&mut h).perform(Action::New);
    app(&mut h).perform(Action::Open(Some(song.as_path().into())));
    h.run_steps(2);
    assert_eq!(clip(&mut h, 2, 0).start, 4.0);
    std::fs::remove_dir_all(dir).unwrap();
}

fn phone(size: egui::Vec2) -> H {
    let mut h = Harness::builder().with_size(size).with_step_dt(1.0 / 60.0).build_ui_state(|ui, a: &mut Option<App>| a.get_or_insert_with(|| App::bare(ui.ctx())).frame(ui), None);
    h.run_steps(3);
    app(&mut h).touch = true;
    app(&mut h).perform(Action::Demo);
    h.run_steps(3);
    h
}
/// Fingers as Android and browsers report them: touches, plus a pointer that follows the first one.
fn finger(h: &mut H, id: u64, at: Pos2, phase: egui::TouchPhase) {
    h.event(Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(id), phase, pos: at, force: None });
    if id == 1 {
        h.event(Event::PointerMoved(at));
        if phase != egui::TouchPhase::Move {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: phase == egui::TouchPhase::Start, modifiers: Modifiers::NONE });
        }
        if phase == egui::TouchPhase::End {
            h.event(Event::PointerGone);
        }
    }
    h.step();
}
fn swipe(h: &mut H, from: Pos2, to: Pos2) {
    finger(h, 1, from, egui::TouchPhase::Start);
    for i in 1..=8 {
        finger(h, 1, from + (to - from) * i as f32 / 8.0, egui::TouchPhase::Move);
    }
    finger(h, 1, to, egui::TouchPhase::End);
    h.run_steps(2);
}
fn tap(h: &mut H, at: Pos2) {
    finger(h, 1, at, egui::TouchPhase::Start);
    finger(h, 1, at, egui::TouchPhase::End);
    h.run_steps(2);
}
fn wait_apart(h: &mut H) {
    h.run_steps(40); // so two taps are not a double-tap
}

#[test]
fn fingers_scroll_zoom_and_move_clips() {
    let mut h = phone(vec2(412.0, 860.0));
    assert!(app(&mut h).compact && !app(&mut h).show_editor);
    // Empty space scrolls and changes nothing.
    let before = app(&mut h).p.clone();
    let at = lane(&mut h, 4, 2.0);
    let ppb = app(&mut h).arr.ppb;
    swipe(&mut h, at + vec2(80.0, 0.0), at - vec2(24.0, 0.0));
    let x = app(&mut h).arr.x * ppb;
    assert!((x - 104.0).abs() < 1.0, "{x}");
    assert!(app(&mut h).p == before && app(&mut h).clips.is_empty());
    app(&mut h).arr.x = 0.0;
    h.run_steps(2);

    // A clip moves by a bar.
    let (a, b) = (lane(&mut h, 0, 2.0), lane(&mut h, 0, 6.0));
    app(&mut h).p.tracks[0].clips.truncate(1);
    h.run_steps(2);
    swipe(&mut h, a, b);
    assert_eq!(clip(&mut h, 0, 0).start, 4.0);

    // A second finger turns a drag that has begun into a zoom, and the clip goes back.
    let a = lane(&mut h, 0, 8.0);
    finger(&mut h, 1, a, egui::TouchPhase::Start);
    for i in 1..=5 {
        finger(&mut h, 1, a + vec2(12.0 * i as f32, 0.0), egui::TouchPhase::Move);
    }
    assert_ne!(clip(&mut h, 0, 0).start, 4.0);
    finger(&mut h, 2, a - vec2(40.0, 0.0), egui::TouchPhase::Start);
    for i in 1..=5 {
        finger(&mut h, 1, a + vec2(60.0 + 12.0 * i as f32, 0.0), egui::TouchPhase::Move);
    }
    finger(&mut h, 2, a - vec2(40.0, 0.0), egui::TouchPhase::End);
    finger(&mut h, 1, a, egui::TouchPhase::End);
    h.run_steps(3);
    assert_eq!(clip(&mut h, 0, 0).start, 4.0);
    assert!(app(&mut h).arr.ppb > ppb * 1.2, "{} {ppb}", app(&mut h).arr.ppb);
}

#[test]
fn fingers_draw_and_erase_notes() {
    let mut h = phone(vec2(860.0, 400.0));
    let id = clip(&mut h, 1, 0).id;
    app(&mut h).open(id);
    app(&mut h).p.clip_mut(id).unwrap().notes_mut().unwrap().clear();
    app(&mut h).piano.framed = false;
    h.run_steps(3);
    let (area, ppb) = (app(&mut h).piano.area, app(&mut h).piano.ppb);
    assert!(area.height() > 90.0, "{area:?}");
    let at = pos2(area.left() + (1.1 * ppb) as f32, area.center().y);
    let count = |h: &mut H| clip(h, 1, 0).notes().len();
    swipe(&mut h, at, at + vec2(0.0, 40.0));
    assert_eq!(count(&mut h), 0, "scrolling must not add notes");
    tap(&mut h, at);
    assert_eq!((count(&mut h), clip(&mut h, 1, 0).notes()[0].start), (1, 1.0));
    wait_apart(&mut h);
    let n = clip(&mut h, 1, 0).notes()[0];
    let at = note_pos(&mut h, &n);
    finger(&mut h, 1, at, egui::TouchPhase::Start);
    h.run_steps(60);
    finger(&mut h, 1, at, egui::TouchPhase::End);
    h.run_steps(2);
    assert_eq!(count(&mut h), 0, "holding erases");
    app(&mut h).undo();
    h.run_steps(2);
    assert_eq!(count(&mut h), 1);
}

#[test]
fn screen_piano_plays_chords() {
    let mut h = phone(vec2(860.0, 400.0));
    app(&mut h).track = Some(app(&mut h).p.tracks[1].id);
    app(&mut h).show_keys = true;
    h.run_steps(3);
    // The keys are drawn above the page tabs.
    let y = h.get_by_label("Mixer").rect().top() - 20.0;
    finger(&mut h, 1, pos2(100.0, y), egui::TouchPhase::Start);
    finger(&mut h, 2, pos2(300.0, y), egui::TouchPhase::Start);
    let held: Vec<u8> = app(&mut h).fingers.values().copied().collect();
    assert!(held.len() == 2 && held[0] < held[1], "{held:?}");
    finger(&mut h, 2, pos2(340.0, y), egui::TouchPhase::Move);
    assert!(app(&mut h).fingers[&2] > held[1]);
    finger(&mut h, 1, pos2(100.0, y), egui::TouchPhase::End);
    finger(&mut h, 2, pos2(340.0, y), egui::TouchPhase::End);
    assert!(app(&mut h).fingers.is_empty());
}

#[test]
fn project_list_saves_opens_and_deletes() {
    use crate::platform;
    let dir = std::env::temp_dir().join(format!("hexamusic-list-{}", std::process::id()));
    crate::io::DATA_DIR.set(dir.clone()).unwrap();
    let mut h = phone(vec2(412.0, 860.0));
    app(&mut h).library = true;
    app(&mut h).p.bpm = 99.0;
    h.run_steps(2);
    // New asks to save, saving asks for a name, and only then the new project opens.
    app(&mut h).request(Action::New);
    h.run_steps(2);
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert_eq!(app(&mut h).naming.as_deref(), Some("Song 1"));
    shot(&mut h, "naming");
    app(&mut h).naming = Some("My: song".into());
    h.run_steps(2);
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert_eq!(platform::library(), ["My_ song"]);
    assert_eq!((app(&mut h).p.bpm, app(&mut h).dirty()), (120.0, false));

    app(&mut h).request(Action::Open(None));
    h.run_steps(3);
    shot(&mut h, "projects");
    h.get_by_label("My_ song").click();
    h.run_steps(3);
    assert_eq!((app(&mut h).p.bpm, app(&mut h).name()), (99.0, "My_ song".to_string()));
    assert!(!app(&mut h).dirty() && !app(&mut h).show_library);

    // A project from elsewhere is a new one here until it is saved.
    let bytes = crate::io::project_bytes(&crate::demo::song()).unwrap();
    app(&mut h).perform(Action::Open(Some(crate::io::FileIn::mem("other.hexa", bytes))));
    assert!(app(&mut h).dirty() && app(&mut h).path.is_none() && app(&mut h).p.bpm == 112.0);

    app(&mut h).show_library = true;
    h.run_steps(3);
    // The edit bar behind the list has a Delete too; the list is drawn last.
    h.get_all_by_label("Delete").last().unwrap().click();
    h.run_steps(2);
    assert_eq!(platform::library().len(), 1, "asks first");
    h.get_by_label("Delete for good").click();
    h.run_steps(2);
    assert!(platform::library().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn phone_pages_draw() {
    for (name, size) in [("tall", vec2(412.0, 860.0)), ("wide", vec2(860.0, 400.0)), ("tablet", vec2(1180.0, 780.0))] {
        let mut h = phone(size);
        shot(&mut h, &format!("{name}-song"));
        let first = clip(&mut h, 1, 0).id;
        app(&mut h).open(first);
        h.run_steps(3);
        shot(&mut h, &format!("{name}-clip"));
        app(&mut h).tab = Tab::Devices;
        h.run_steps(3);
        shot(&mut h, &format!("{name}-sound"));
        app(&mut h).tab = Tab::Mixer;
        h.run_steps(3);
        shot(&mut h, &format!("{name}-mixer"));
        app(&mut h).show_editor = false;
        app(&mut h).show_keys = true;
        h.run_steps(3);
        shot(&mut h, &format!("{name}-keys"));
        app(&mut h).track = Some(app(&mut h).p.tracks[0].id);
        app(&mut h).show_help = true;
        h.run_steps(3);
        shot(&mut h, &format!("{name}-pads-help"));
        app(&mut h).show_help = false;
        app(&mut h).show_settings = true;
        h.run_steps(3);
        shot(&mut h, &format!("{name}-settings"));
    }
}

#[test]
fn every_panel_draws() {
    let mut h = harness();
    shot(&mut h, "empty");
    let mut h = demo();
    let first = clip(&mut h, 2, 0).id;
    app(&mut h).open(first);
    h.run_steps(3);
    shot(&mut h, "piano");
    let d = clip(&mut h, 0, 0).id;
    app(&mut h).open(d);
    h.run_steps(3);
    shot(&mut h, "drums");
    for kind in crate::params::FxKind::ALL {
        let t = app(&mut h).p.tracks[4].id;
        app(&mut h).track = Some(t);
        app(&mut h).tab = Tab::Devices;
        app(&mut h).p.add_fx(t, *kind);
    }
    h.run_steps(3);
    shot(&mut h, "devices");
    app(&mut h).tab = Tab::Mixer;
    h.run_steps(3);
    shot(&mut h, "mixer");
    app(&mut h).show_export = true;
    let size = app(&mut h).arr.lanes.height();
    h.run_steps(30);
    assert_eq!(app(&mut h).arr.lanes.height(), size, "panels must hold still");
    shot(&mut h, "export");
    app(&mut h).show_help = true;
    h.run_steps(3);
    shot(&mut h, "dialogs");
}

/// How long the window would sleep before drawing again.
fn rest(h: &H) -> std::time::Duration {
    h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap()
}

#[test]
fn motion_settles_and_leaves_the_song_alone() {
    let mut h = demo();
    let n = clip(&mut h, 2, 0).id;
    app(&mut h).open(n);
    h.run_steps(120);
    assert!(rest(&h).as_millis() > 300, "an idle window must stop drawing, not {:?}", rest(&h));
    let before = app(&mut h).p.clone();

    // Many things at once: a deleted, a moved and a new clip, a deleted note, a new track, an open lane.
    let a = app(&mut h);
    a.p.tracks[0].clips.remove(0);
    a.p.tracks[1].clips[0].start += 16.0;
    a.p.clip_mut(n).unwrap().notes_mut().unwrap().remove(0);
    a.p.tracks[3].auto_view = Some(AutoTarget::Volume);
    a.add_track(TrackKind::Audio);
    a.tab = Tab::Mixer;
    a.toast("Hello");
    a.show_keys = true;
    let want = a.p.clone();
    h.run_steps(4);
    assert!(rest(&h).as_millis() < 20);
    assert_eq!(app(&mut h).motion.clips.ghosts.len(), 1);
    shot(&mut h, "moving");
    app(&mut h).toasts.clear(); // these keep real time, which a test does not
    h.run_steps(120);
    assert!(app(&mut h).motion.clips.ghosts.is_empty() && rest(&h).as_millis() > 300, "{:?}", rest(&h));
    assert!(app(&mut h).p == want, "motion must not change the song");
    shot(&mut h, "settled");
    app(&mut h).undo();
    h.run_steps(60);
    assert!(app(&mut h).p == before);

    // Switched off, nothing moves: one frame is enough.
    app(&mut h).set.animations = false;
    h.run_steps(2);
    app(&mut h).p.tracks[0].clips.remove(0);
    app(&mut h).p.tracks[1].auto_view = Some(AutoTarget::Volume);
    h.step();
    assert!(app(&mut h).motion.clips.ghosts.is_empty());
    let rows = app(&mut h).arr.rows.clone();
    h.run_steps(20);
    assert_eq!(app(&mut h).arr.rows, rows);
}

#[test]
fn view_glides_after_the_playhead() {
    for on in [true, false] {
        let mut h = demo();
        let n = clip(&mut h, 2, 0).id;
        app(&mut h).open(n);
        app(&mut h).set.animations = on;
        h.run_steps(20);
        shot(&mut h, "before");
        app(&mut h).shared.playing.store(true, std::sync::atomic::Ordering::Relaxed);
        app(&mut h).arr.ppb = 60.0;
        app(&mut h).shared.set_beat(30.0);
        h.step();
        let x = app(&mut h).arr.x;
        h.run_steps(60);
        let a = &app(&mut h).arr;
        let end = 30.0 - a.lanes.width() as f64 / a.ppb * 0.05;
        assert!((a.x - end).abs() < 0.02, "{} {end}", a.x);
        assert_eq!(x < end - 1.0, on);
        app(&mut h).shared.set_beat(2.1);
        app(&mut h).levels.insert(MASTER, [0.6, 0.4]);
        h.run_steps(20);
        shot(&mut h, if on { "playing" } else { "playing-still" });
    }
}

#[test]
fn unsaved_changes_are_protected() {
    let mut h = demo();
    app(&mut h).add_track(TrackKind::Audio);
    h.run_steps(2);
    app(&mut h).request(Action::New);
    h.run_steps(2);
    assert_eq!(app(&mut h).p.tracks.len(), 7, "nothing is lost before the question is answered");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(app(&mut h).confirm.is_none() && app(&mut h).p.tracks.len() == 7);
    app(&mut h).request(Action::New);
    h.run_steps(2);
    h.get_by_label("Don't save").click();
    h.run_steps(2);
    assert_eq!(app(&mut h).p.tracks.len(), 3);
}

fn shot(h: &mut H, name: &str) {
    if let Some(d) = std::env::var_os("HEXA_SHOTS") {
        h.render().unwrap().save(std::path::Path::new(&d).join(format!("{name}.png"))).unwrap();
    }
}

/// Records notes and, when HEXA_TEST_INPUT names an input device, audio. Silent.
/// Run with `cargo test --lib real_recording -- --ignored --nocapture`.
#[test]
#[ignore]
fn real_recording() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let input = std::env::var("HEXA_TEST_INPUT").ok();
    let a = app(&mut h);
    a.p.master.mute = true;
    a.p.tracks[1].armed = true;
    a.p.tracks[2].armed = input.is_some();
    a.set.input = input.clone();
    a.open_audio(&ctx);
    a.seek(4.0);
    a.record(); // one bar of count-in, two seconds
    let run = |h: &mut H, ms: u64| {
        let t = std::time::Instant::now();
        while t.elapsed().as_millis() < ms as u128 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    run(&mut h, 500);
    app(&mut h).play_key(40, 0.9); // during the count-in: heard, not recorded
    run(&mut h, 100);
    app(&mut h).play_key(40, 0.0);
    run(&mut h, 2000);
    app(&mut h).play_key(60, 0.9);
    run(&mut h, 500);
    app(&mut h).play_key(60, 0.0);
    run(&mut h, 500);
    app(&mut h).stop();
    run(&mut h, 200);
    let c = clip(&mut h, 1, 0);
    println!("{:?} at {}", c.notes(), c.start);
    assert!(c.start == 4.0 && c.notes().len() == 1 && c.notes()[0].pitch == 60);
    assert!((c.notes()[0].len - 1.0).abs() < 0.15 && (0.8..1.6).contains(&c.notes()[0].start));
    if input.is_some() {
        let c = clip(&mut h, 2, 0);
        println!("audio at {} to {}", c.start, c.end(120.0));
        assert!((c.start - 4.0).abs() < 0.1 && (c.end(120.0) - 7.1).abs() < 0.6);
    }
    app(&mut h).undo();
    assert!(app(&mut h).p.tracks[1].clips.is_empty());
}
