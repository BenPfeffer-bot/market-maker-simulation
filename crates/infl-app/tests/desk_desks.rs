//! Other OS windows of the same game. A renderer of their own stands for the window system: they
//! are not embedded in the main one, and each has its keys, its focus and its picture.

mod common;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use common::ui::{Desk, app, desk_of, painted, type_text};
use common::{Store, open, play};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, Vec2, ViewportCommand};
use egui::{ViewportEvent, ViewportId, ViewportInfo};
use infl_app::app::DeskApp;
use infl_app::brokers;
use infl_app::desks::SavedDesks;
use infl_app::keymap::{Action, Keymap};
use infl_app::layout::{Area, Layout};
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session};
use infl_app::store::{DESKS_KEY, Saved};
use infl_app::tutor::Show;
use infl_core::{Bp8, Instrument, Side, SimTime, Tenor};

const SIZE: [f32; 2] = [1_400.0, 900.0];

/// What the window system gives to the windows, and what they drew.
#[derive(Default)]
struct Fake {
    events: BTreeMap<u64, Vec<Event>>,
    close: BTreeSet<u64>,
    focused: Option<u64>,
    drawn: BTreeMap<u64, Vec<(String, Rect)>>,
    time: f64,
}

thread_local! {
    static FAKE: RefCell<Fake> = RefCell::default();
}

fn fake<R>(f: impl FnOnce(&mut Fake) -> R) -> R {
    FAKE.with_borrow_mut(f)
}

fn key_of(v: ViewportId) -> u64 {
    v.0.value()
}

fn texts(s: &Shape, out: &mut Vec<(String, Rect)>) {
    match s {
        Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        Shape::Text(t) => out.push((t.galley.job.text.clone(), s.visual_bounding_rect())),
        _ => {}
    }
}

/// The windows are real ones.
fn windows(h: &mut Desk) {
    h.ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(|ctx, mut vp| {
        let id = vp.ids.this;
        let key = key_of(id);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::from(SIZE));
        let raw = fake(|f| {
            f.time += 0.001;
            let mut info = ViewportInfo {
                focused: Some(f.focused == Some(key)),
                inner_rect: Some(screen),
                outer_rect: Some(screen.translate(Vec2::new(40.0, 30.0))),
                monitor_size: Some(Vec2::new(3_000.0, 2_000.0)),
                ..Default::default()
            };
            if f.close.remove(&key) {
                info.events.push(ViewportEvent::Close);
            }
            egui::RawInput {
                viewport_id: id,
                viewports: [(id, info)].into_iter().collect(),
                screen_rect: Some(screen),
                time: Some(f.time),
                focused: f.focused == Some(key),
                events: f.events.remove(&key).unwrap_or_default(),
                ..Default::default()
            }
        });
        let mut out = ctx.run_ui(raw, |ui| (vp.viewport_ui_cb)(ui));
        // Nobody paints them.
        out.textures_delta.clear();
        let mut drawn = Vec::new();
        out.shapes.iter().for_each(|s| texts(&s.shape, &mut drawn));
        fake(|f| f.drawn.insert(key, drawn));
    });
    h.run_steps(3);
}

fn desk(mut a: DeskApp) -> Desk {
    a.tips.show = Show::Off;
    with_tips(a)
}

fn with_tips(a: DeskApp) -> Desk {
    let mut h = desk_of(a, SIZE);
    windows(&mut h);
    h
}

fn key(h: &Desk, k: usize) -> u64 {
    key_of(h.state().desks.list()[k].viewport())
}

/// What the kth other window shows.
fn shown(h: &Desk, k: usize) -> Vec<String> {
    let key = key(h, k);
    fake(|f| f.drawn[&key].iter().map(|(t, _)| t.clone()).collect())
}

fn has(h: &Desk, k: usize, text: &str) -> bool {
    shown(h, k).iter().any(|t| t.contains(text))
}

fn focus(h: &mut Desk, k: Option<usize>) {
    let k = k.map(|k| key(h, k));
    fake(|f| f.focused = k);
    let root = h.input_mut().viewports.entry(ViewportId::ROOT).or_default();
    root.focused = Some(k.is_none());
    // A tip is measured again for the window it goes to.
    h.run_steps(12);
}

fn send(h: &mut Desk, k: usize, events: Vec<Event>) {
    let key = key(h, k);
    fake(|f| f.events.entry(key).or_default().extend(events));
    h.run_steps(1);
}

fn press(h: &mut Desk, k: usize, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        let event = Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        send(h, k, vec![event]);
    }
    h.run_steps(2);
}

fn type_in(h: &mut Desk, k: usize, text: &str) {
    send(h, k, vec![Event::Text(text.into())]);
    h.run_steps(1);
}

fn click(h: &mut Desk, k: usize, text: &str) {
    let key = key(h, k);
    let found = fake(|f| {
        f.drawn[&key]
            .iter()
            .find(|(t, _)| t == text)
            .or_else(|| f.drawn[&key].iter().find(|(t, _)| t.contains(text)))
            .cloned()
    });
    let pos = found.unwrap_or_else(|| panic!("no `{text}`")).1.center();
    send(h, k, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        let event = Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        send(h, k, vec![event]);
    }
    h.run_steps(3);
}

fn open_window(h: &mut Desk) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::N);
    h.run_steps(4);
}

fn ids(a: &DeskApp) -> Vec<u32> {
    let docks = std::iter::once(&a.dock).chain(a.desks.list().iter().map(|d| &d.dock));
    let docked = docks.flat_map(|d| d.iter_all_tabs().map(|(_, p)| p.id));
    docked
        .chain(a.windows.list().iter().map(|w| w.pane.id))
        .collect()
}

#[track_caller]
fn all_distinct(a: &DeskApp) {
    let ids = ids(a);
    let set: BTreeSet<_> = ids.iter().collect();
    assert_eq!(set.len(), ids.len(), "{ids:?}");
}

fn kinds(a: &DeskApp, k: usize) -> Vec<&'static str> {
    let tabs = a.desks.list()[k].dock.iter_all_tabs();
    tabs.map(|(_, p)| p.kind.name()).collect()
}

#[test]
fn the_shortcut_opens_windows_of_the_same_game() {
    let mut h = desk(app());
    let before = h.state().layout();
    open_window(&mut h);
    open_window(&mut h);
    let a = h.state();
    assert_eq!(a.desks.list().len(), 2);
    assert_eq!(a.layout(), before, "the main one is as it was");
    let names: BTreeSet<&str> = a.desks.list().iter().map(|d| &*d.workspace).collect();
    assert_eq!(names.len(), 2, "each its own workspace: {names:?}");
    assert!(!names.contains(a.workspaces.current()));
    all_distinct(a);
    // The same session, its status line and its command bar in each.
    for k in 0..2 {
        assert!(has(&h, k, "stop-loss") && has(&h, k, "LIVE"));
        assert!(has(&h, k, "no broker waits"), "the question line");
    }
    // One of them opens another.
    press(&mut h, 1, Key::N, Modifiers::COMMAND);
    assert_eq!(h.state().desks.list().len(), 3);
    all_distinct(h.state());
}

#[test]
fn each_window_has_its_own_command_bar() {
    let mut h = desk(app());
    open_window(&mut h);
    type_text(&mut h, "lift 10");
    type_in(&mut h, 0, "x5");
    assert_eq!(h.state().bar.input, "lift 10");
    assert_eq!(h.state().desks.list()[0].bar.input, "x5");
    press(&mut h, 0, Key::Enter, Modifiers::NONE);
    assert_eq!(h.state().session.pacer().accel(), 5);
    let d = &h.state().desks.list()[0];
    assert!(d.bar.input.is_empty());
    assert_eq!(d.bar.message, Some(("x5: ×5".into(), false)));
    assert!(h.state().bar.message.is_none());
    assert_eq!(h.state().bar.input, "lift 10");
    // Its keys: space pauses on an empty line, Escape clears its own.
    press(&mut h, 0, Key::Space, Modifiers::NONE);
    assert!(h.state().session.pacer().paused());
    type_in(&mut h, 0, "go");
    press(&mut h, 0, Key::Escape, Modifiers::NONE);
    assert!(h.state().desks.list()[0].bar.input.is_empty());
    assert_eq!(h.state().bar.input, "lift 10");
}

/// A workspace of the window alone: the panel that the command line of `lift` comes from.
fn spreads(h: &mut Desk) {
    h.state_mut().workspaces = {
        let mut w = infl_app::workspace::Workspaces::new(6);
        let pane = Pane::new(PaneKind::Spreads, 1);
        w.save_as("Elsewhere", &Layout::docked(Area::tabs(vec![pane])))
            .unwrap();
        w
    };
    open_window(h);
    click(h, 0, "Window 2");
    click(h, 0, "Elsewhere");
}

#[test]
fn a_panel_fills_the_bar_of_its_window_or_the_main_one_without() {
    let mut h = desk(app());
    open_window(&mut h);
    let layout = Layout::docked(Area::tabs(vec![Pane::new(PaneKind::Spreads, 900)]));
    h.state_mut().desks.list_mut()[0].dock = layout.build().0;
    h.run_steps(3);
    let click_offer = |h: &mut Desk| {
        // A price of the first row.
        let key = key(h, 0);
        let row = fake(|f| {
            f.drawn[&key]
                .iter()
                .find(|(t, _)| t.trim() == "5s10s")
                .cloned()
                .unwrap_or_else(|| panic!("{:?}", f.drawn[&key]))
        });
        let prices: Vec<Rect> = fake(|f| {
            f.drawn[&key]
                .iter()
                .filter(|(t, r)| (r.center().y - row.1.center().y).abs() < 4.0 && t.contains('.'))
                .map(|(_, r)| *r)
                .collect()
        });
        let pos = prices[1].center();
        send(h, 0, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            send(
                h,
                0,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        let root = &h.output().viewport_output[&ViewportId::ROOT];
        let focused = root.commands.contains(&ViewportCommand::Focus);
        h.run_steps(2);
        focused
    };
    assert!(!click_offer(&mut h));
    let own = h.state().desks.list()[0].bar.input.clone();
    assert!(own.contains("5s10s"), "{own}");
    assert!(h.state().bar.input.is_empty());
    // Without a bar of its own.
    h.state_mut().desks.list_mut()[0].bars = false;
    h.run_steps(3);
    assert!(!has(&h, 0, "stop-loss") && has(&h, 0, "no broker waits"));
    assert!(click_offer(&mut h), "the main window is called");
    assert!(h.state().bar.input.contains("5s10s"));
}

#[test]
fn a_window_shows_a_copy_of_a_workspace() {
    let mut h = desk(app());
    spreads(&mut h);
    assert_eq!(kinds(h.state(), 0), ["SPREADS / FWD"]);
    assert_eq!(h.state().desks.list()[0].workspace, "Elsewhere");
    assert_eq!(
        h.state().workspaces.current(),
        "Elsewhere",
        "as `save_as` left it"
    );
    all_distinct(h.state());
    // The main one goes to it too, and elsewhere: nobody's panel gets another's id.
    for name in ["Risk", "Elsewhere", "Broker", "Elsewhere"] {
        h.state_mut().switch_workspace(name);
        h.run_steps(2);
        all_distinct(h.state());
        assert_eq!(kinds(h.state(), 0), ["SPREADS / FWD"]);
    }
    // A panel opened here is in this window; opened there, in the other.
    h.state_mut().open(PaneKind::Pnl);
    h.run_steps(2);
    assert_eq!(kinds(h.state(), 0), ["SPREADS / FWD"]);
    click(&mut h, 0, "Panels");
    click(&mut h, 0, "SQUAWK");
    assert!(kinds(h.state(), 0).contains(&"SQUAWK"));
    all_distinct(h.state());
    // Back to what was saved, not to what the main window left there.
    click(&mut h, 0, "Window 2");
    click(&mut h, 0, "reset");
    assert_eq!(kinds(h.state(), 0), ["SPREADS / FWD"]);
    all_distinct(h.state());
}

#[test]
fn a_closed_window_is_gone_and_the_others_stay() {
    let mut h = desk(app());
    let before = h.state().layout();
    for _ in 0..3 {
        open_window(&mut h);
    }
    let of = |h: &Desk| -> Vec<u32> { h.state().desks.list().iter().map(|d| d.id).collect() };
    assert_eq!(of(&h), [1, 2, 3]);
    focus(&mut h, Some(1));
    assert_eq!(h.state().focus, 2);
    let closed = key(&h, 1);
    fake(|f| f.close.insert(closed));
    h.run_steps(3);
    assert_eq!(of(&h), [1, 3]);
    assert_eq!(h.state().focus, 0, "nobody has what it had");
    click(&mut h, 0, "Window 2");
    click(&mut h, 0, "close");
    assert_eq!(of(&h), [3]);
    assert_eq!(h.state().layout(), before);
    assert!(h.state().bar.input.is_empty());
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// Seed 11, an order of the player checked just now.
fn checked() -> Session {
    let mut s = open(11, JournalTo::Off);
    for hour in 8..17 {
        let t = SimTime::from_hms(hour, 0, 0);
        play(&mut s, t, false);
        s.submit("x1").unwrap();
        for years in [2, 3, 4, 5, 7, 10, 12, 15, 20, 30] {
            let side = if years % 2 == 0 {
                Side::Buy
            } else {
                Side::Sell
            };
            let book = s.sim().order_book(s.sim().pillar_of(zc(years)).unwrap());
            if let Some((best, _)) = book.best(side) {
                let px = Bp8(best.0 + side.sign());
                let _ = s.submit(&format!("{} {years}y {px} 5", brokers::word(side)));
            }
        }
        s.submit("x10").unwrap();
        while s.sim().time() < t.plus(50 * SimTime::MINUTE) {
            if !s.sim().player_checks().is_empty() {
                s.submit("x1").unwrap();
                return s;
            }
            s.tick(0.1);
        }
        let _ = s.submit("cxl all");
    }
    panic!("never checked");
}

#[test]
fn a_question_is_in_every_window_and_the_focused_one_answers_it() {
    let mut h = desk(DeskApp::new(checked(), None));
    open_window(&mut h);
    open_window(&mut h);
    h.state_mut().session.submit("pause").unwrap();
    h.state_mut().desks.list_mut()[1].bars = false;
    focus(&mut h, Some(1));
    h.run_steps(450);
    for k in 0..2 {
        assert!(has(&h, k, "CHECK"), "{:?}", shown(&h, k));
        assert!(!has(&h, k, "no broker waits"));
    }
    assert!(painted(&h).iter().any(|t| t.contains("CHECK")));
    h.state_mut().session.submit("go").unwrap();
    // The bare one, which has the keyboard, by the key.
    press(&mut h, 1, Key::F3, Modifiers::NONE);
    assert!(h.state().session.sim().player_checks().is_empty());
    for k in 0..2 {
        assert!(has(&h, k, "no broker waits"));
    }
}

#[test]
fn a_tip_is_in_the_window_that_has_the_focus() {
    let mut a = app();
    let ten = zc(10);
    for _ in 0..60 {
        let held = a.session.sim().player_book().position(ten);
        if held >= 105 {
            break;
        }
        let line = format!("lift 10y {}", (105 - held).min(25));
        let _ = a.session.submit(&line);
        let end = a.session.sim().time().plus(30 * SimTime::SECOND);
        a.session.submit("x4").unwrap();
        while a.session.sim().time() < end {
            a.session.tick(0.25);
        }
        a.session.submit("x1").unwrap();
    }
    for t in infl_guide::TIPS.iter().filter(|t| t.id != "limite.dv01") {
        a.tips.silenced.insert(t.id.into());
    }
    let mut h = with_tips(a);
    open_window(&mut h);
    h.run_steps(4);
    let never = h.state().session.tutor().ui("card.never");
    let here = |h: &Desk| painted(h).contains(&never);
    let there = |h: &Desk| shown(h, 0).contains(&never);
    assert!(h.state().tip.rect().is_some(), "a tip is up");
    assert!(here(&h) && !there(&h));
    focus(&mut h, Some(0));
    assert!(!here(&h) && there(&h));
    // The player goes to another application: it stays where it was.
    fake(|f| f.focused = None);
    h.run_steps(3);
    assert!(!here(&h) && there(&h));
    focus(&mut h, None);
    assert!(here(&h) && !there(&h));
}

#[test]
fn windows_are_saved_and_come_back() {
    let mut h = desk(app());
    open_window(&mut h);
    open_window(&mut h);
    h.state_mut().desks.list_mut()[1].bars = false;
    h.run_steps(3);
    let mut store = Store::default();
    h.state().store(&mut store);
    let again = DeskApp::restored(open(11, JournalTo::Off), Saved::load(&store));
    let of = |a: &DeskApp| -> Vec<(String, bool, Vec<&'static str>, [f32; 2])> {
        let list = a.desks.list().iter().enumerate();
        list.map(|(k, d)| (d.workspace.clone(), d.bars, kinds(a, k), d.place.get().1))
            .collect()
    };
    assert_eq!(of(&again), of(h.state()));
    assert_eq!(again.desks.list()[0].place.get().0, Some([40.0, 30.0]));
    assert_eq!(of(&again)[0].3, SIZE);
    all_distinct(&again);
    assert!(again.bar.message.is_none());
    // The default layout is asked for: no window.
    let mut saved = Saved::load(&store);
    saved.reset_layout();
    let reset = DeskApp::restored(open(11, JournalTo::Off), saved);
    assert!(reset.desks.list().is_empty());
}

fn cycles(store: &mut Store) -> DeskApp {
    for _ in 0..2 {
        let a = DeskApp::restored(open(11, JournalTo::Off), Saved::load(store));
        a.store(store);
    }
    DeskApp::restored(open(11, JournalTo::Off), Saved::load(store))
}

/// What cannot be read is written back or kept aside, whatever is stored since.
#[test]
fn a_window_that_cannot_be_read_is_not_lost() {
    let mut a = app();
    a.new_window();
    a.new_window();
    let mut store = Store::default();
    a.store(&mut store);
    let text = store.0[DESKS_KEY].clone();
    let values: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
    assert_eq!(values.len(), 2);

    // One of another shape costs only itself, and comes back with the version that reads it.
    let mut odd = values.clone();
    odd[0]["bars"] = "Both".into();
    store
        .0
        .insert(DESKS_KEY.into(), serde_json::to_string(&odd).unwrap());
    let a = cycles(&mut store);
    assert_eq!(a.desks.list().len(), 1);
    let message = a.bar.message.clone().unwrap().0;
    assert!(message.contains("window is unreadable"), "{message}");
    assert!(store.0[DESKS_KEY].contains("Both"));
    assert!(store.0.keys().all(|k| !k.contains("unreadable")));

    // A panel of another version is left out, its text kept.
    let unknown = text.replacen("\"kind\":\"Risk\"", "\"kind\":\"Telex\"", 1);
    assert_ne!(unknown, text);
    store.0.insert(DESKS_KEY.into(), unknown.clone());
    let a = cycles(&mut store);
    assert_eq!(a.desks.list().len(), 2);
    assert_eq!(store.0[&format!("{DESKS_KEY}/unreadable")], unknown);

    // Cut: kept whole.
    let cut = text[..text.len() - 3].to_owned();
    store.0.insert(DESKS_KEY.into(), cut.clone());
    let a = cycles(&mut store);
    assert!(a.desks.list().is_empty());
    assert!(store.0.values().any(|t| *t == cut));
    // Values out of range are repaired.
    let mut far = values;
    far[0]["pos"] = serde_json::json!([1e30, 0.0]);
    far[0]["size"] = serde_json::json!([1.0, 1e9]);
    let (read, notices) = SavedDesks::read(far);
    assert!(notices.is_empty());
    let mut saved = Saved::default();
    saved.desks = read;
    let a = DeskApp::restored(open(11, JournalTo::Off), saved);
    assert_eq!(a.desks.list()[0].place.get(), (None, [200.0, 8_000.0]));
}

#[test]
fn the_shortcut_is_kept_and_given_to_the_keys_of_before() {
    let default = Keymap::default();
    let cmd_n = default.shortcut(Action::NewWindow).unwrap();
    assert_eq!(infl_app::keymap::text(cmd_n), "Cmd+N");
    let (again, dropped) = Keymap::from_saved(default.to_saved());
    assert!(dropped.is_empty() && again == default, "{dropped:?}");
    let mut keys = Keymap::default();
    // Ctrl+N itself moves the cursor on macOS.
    let ctrl = egui::KeyboardShortcut::new(Modifiers::CTRL, Key::N);
    assert!(keys.bind(Action::Pause, ctrl).is_err());
    keys.unbind(Action::NewWindow);
    assert!(keys.bind(Action::NewWindow, cmd_n).is_ok());
    // Saved by the version before.
    let mut v = serde_json::to_value(Keymap::default().to_saved()).unwrap();
    v["version"] = 1.into();
    let bindings = v["bindings"].as_array_mut().unwrap();
    bindings.retain(|b| b[0] != "NewWindow");
    let (old, dropped) = Keymap::from_saved(serde_json::from_value(v).unwrap());
    assert!(dropped.is_empty());
    assert_eq!(old.shortcut(Action::NewWindow), Some(cmd_n));
}

/// Writes `target/infl-app-desks.png`: here the other window is embedded. Needs a GPU adapter.
#[test]
#[ignore = "writes a picture"]
fn pictures() {
    let mut a = app();
    a.tips.show = Show::Off;
    a.new_window();
    let mut h = desk_of(a, [1_900.0, 1_000.0]);
    h.run_steps(5);
    let out = common::root().join("target/infl-app-desks.png");
    h.render().unwrap().save(out).unwrap();
}
