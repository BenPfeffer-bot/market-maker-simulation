//! Push to talk on the desk, with a microphone and a recogniser that are not real: what is said
//! is read back, and only what is confirmed is sent.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::Store;
use common::ui::{Desk, app, click, desk_of, painted, press, shows, type_text};
use eframe::Storage;
use egui::{Event, Key, Modifiers};
use infl_app::keymap::Action;
use infl_app::store::{Saved, VOICE_KEY};
use infl_app::talk::{Seen, Talk};
use infl_app::voice::VoicePrefs;
use infl_core::{Command, Instrument, Side, Tenor};
use infl_voice::hear::phrase::{Quoted, Target};
use infl_voice::hear::readback::Desk as _;
use infl_voice::listen::{Ear, EarState, Mic, Problem, RATE, Recogniser};

const SIZE: [f32; 2] = [1600.0, 950.0];

/// What the trader says next, and whether the microphone is open.
#[derive(Clone, Default)]
struct Room {
    says: Arc<Mutex<String>>,
    open: Arc<AtomicBool>,
    refused: Arc<AtomicBool>,
}

impl Mic for Room {
    fn open(&mut self) -> Result<(), Problem> {
        if self.refused.load(Ordering::SeqCst) {
            return Err(Problem::Permission);
        }
        self.open.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn level(&mut self) -> Option<f32> {
        Some(0.2)
    }
    fn close(&mut self) -> Result<(Vec<f32>, u32), Problem> {
        self.open.store(false, Ordering::SeqCst);
        Ok((vec![0.1; RATE as usize], RATE))
    }
}
impl Recogniser for Room {
    fn text(&mut self, _: &[f32]) -> Option<String> {
        Some(self.says.lock().unwrap().clone())
    }
}

fn desk() -> (Desk, Room) {
    let room = Room::default();
    let (mic, recogniser) = (room.clone(), room.clone());
    let mut app = app();
    let ear = Ear::spawn(move || Ok(Box::new(recogniser)), move || Box::new(mic));
    app.talk = Talk::with_ear(ear, &VoicePrefs::default());
    let mut h = desk_of(app, SIZE);
    until(&mut h, |h| h.state().talk.state() == Some(EarState::Ready));
    (h, room)
}

/// Frames until `ok`.
#[track_caller]
fn until(h: &mut Desk, ok: impl Fn(&Desk) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ok(h) {
        assert!(Instant::now() < end, "{:?}", h.state().bar.message);
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
}

fn key(h: &mut Desk, key: Key, pressed: bool) {
    h.event(Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

/// Holds the key, says it, lets go, and waits for what comes of it.
fn say(h: &mut Desk, room: &Room, text: &str) {
    *room.says.lock().unwrap() = text.into();
    until(h, |h| h.state().talk.state() == Some(EarState::Ready));
    let before = h.state().session.view().squawk.len();
    key(h, Key::F4, true);
    until(h, |_| room.open.load(Ordering::SeqCst));
    key(h, Key::F4, false);
    until(h, |h| h.state().session.view().squawk.len() > before);
}

/// Lets `s` seconds of the frame clock go by.
fn wait(h: &mut Desk, s: f64) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + s);
    h.step();
    h.run_steps(2);
}

fn last(h: &Desk) -> String {
    let squawk = &h.state().session.view().squawk;
    squawk.back().unwrap().text.clone()
}

/// Under target/, to be looked at, when `INFL_PICTURES` is set: rendering needs a GPU adapter,
/// which a CI runner does not have.
fn picture(h: &mut Desk, name: &str) {
    if std::env::var_os("INFL_PICTURES").is_none() {
        return;
    }
    if let Ok(image) = h.render() {
        let path = common::root().join(format!("target/infl-app-voice-{name}.png"));
        image.save(path).unwrap();
    }
}

fn ten() -> Instrument {
    Instrument::HicpZc(Tenor::years(10).unwrap())
}

fn position(h: &Desk) -> i64 {
    let sim = h.state().session.sim();
    sim.player_book().position(ten())
}

#[test]
fn a_trade_is_said_read_back_and_confirmed_by_a_key() {
    let (mut h, room) = desk();
    assert!(!room.open.load(Ordering::SeqCst));
    say(&mut h, &room, "lift ten year for twenty-five");
    let offer = Seen(&h.state().session).best(Target::Outright(ten()), Side::Sell);
    let offer = infl_voice::said::figures(offer.unwrap());
    assert_eq!(
        last(&h),
        format!("tu lèves l'offer, 10y, {offer}, 25 mio, confirmé ?")
    );
    assert!(painted(&h).iter().any(|t| t.contains("confirmé ?")));
    assert!(
        painted(&h)
            .iter()
            .any(|t| t.contains("Entrée ou « confirme »"))
    );
    assert_eq!(position(&h), 0, "nothing yet");
    picture(&mut h, "read-back");
    // Too soon to be meant.
    press(&mut h, Key::Enter);
    assert_eq!(position(&h), 0);
    wait(&mut h, 1.1);
    press(&mut h, Key::Enter);
    assert_eq!(position(&h), 25);
    assert_eq!(h.state().bar.input, "");
    let (m, err) = h.state().bar.message.clone().unwrap();
    assert!(!err && m.starts_with("lift 10y 25"), "{m}");
    assert!(h.state().talk.dialogue.pending().is_none());
    // A letter is a letter.
    type_text(&mut h, "y");
    assert_eq!(h.state().bar.input, "y");
}

#[test]
fn a_price_is_confirmed_by_voice_and_goes_to_the_broker() {
    let (mut h, room) = desk();
    let mid = Seen(&h.state().session)
        .mid(Target::Outright(ten()))
        .unwrap();
    // In words the desk says: the bid half a bp under the mid, on the grid.
    let px = infl_core::Bp8(((mid - 2.0) * 8.0).round() as i64);
    let words = infl_voice::words::price(px, infl_voice::Lang::Fr);
    say(&mut h, &room, &format!("dix ans, {words} bid, pour dix"));
    say(&mut h, &room, "confirme");
    let shown = |c: &Command| matches!(c, Command::Show { px: p, size_mm: 10, .. } if *p == px);
    let sent = h.state().bar.message.clone().unwrap().0;
    assert!(sent.starts_with(&format!("show 10y {px} bid 10")), "{sent}");
    let line = sent.split(':').next().unwrap();
    assert!(shown(&line.parse().unwrap()));
}

#[test]
fn silence_and_no_send_nothing() {
    let (mut h, room) = desk();
    say(&mut h, &room, "lift ten year for twenty-five");
    wait(&mut h, 4.5);
    assert_eq!(last(&h), "pas confirmé, rien n'est parti");
    press(&mut h, Key::Enter);
    assert_eq!(position(&h), 0);
    for no in ["key", "voice"] {
        say(&mut h, &room, "lift ten year for twenty-five");
        if no == "key" {
            wait(&mut h, 0.5);
            press(&mut h, Key::Escape);
        } else {
            say(&mut h, &room, "non");
        }
        assert_eq!(last(&h), "annulé, rien n'est parti", "{no}");
        wait(&mut h, 1.1);
        press(&mut h, Key::Enter);
        assert_eq!(position(&h), 0);
    }
}

#[test]
fn what_is_not_understood_is_asked_again() {
    let (mut h, room) = desk();
    say(&mut h, &room, "ten year bid two ten twenty-five");
    assert!(last(&h).contains("n'est pas clair, répète"), "{}", last(&h));
    assert!(h.state().talk.dialogue.pending().is_none());
    say(&mut h, &room, "deal");
    assert!(last(&h).starts_with("laquelle ?"), "{}", last(&h));
    assert_eq!(
        h.state()
            .session
            .view()
            .tape
            .iter()
            .filter(|t| t.mine)
            .count(),
        0
    );
}

#[test]
fn the_microphone_is_open_only_while_the_key_is_held_and_it_shows() {
    let (mut h, room) = desk();
    assert!(!shows(&h, "MICRO OUVERT"));
    key(&mut h, Key::F4, true);
    until(&mut h, |h| shows(h, "MICRO OUVERT"));
    assert!(room.open.load(Ordering::SeqCst));
    picture(&mut h, "microphone");
    key(&mut h, Key::F4, false);
    until(&mut h, |h| h.state().talk.state() == Some(EarState::Ready));
    assert!(!room.open.load(Ordering::SeqCst));
    h.run_steps(2);
    assert!(!shows(&h, "MICRO OUVERT"));
    // Nor with the window in the background.
    key(&mut h, Key::F4, true);
    until(&mut h, |_| room.open.load(Ordering::SeqCst));
    h.input_mut().focused = false;
    h.step();
    until(&mut h, |_| !room.open.load(Ordering::SeqCst));
    assert!(h.state().talk.dialogue.pending().is_none());
}

#[test]
fn it_does_not_listen_while_another_field_is_typed_in() {
    let (mut h, room) = desk();
    click(&mut h, "Settings");
    click(&mut h, "VOICE");
    picture(&mut h, "settings");
    click(&mut h, "voice folder");
    key(&mut h, Key::F4, true);
    h.run_steps(5);
    std::thread::sleep(Duration::from_millis(100));
    assert!(!room.open.load(Ordering::SeqCst));
    assert_eq!(h.state().talk.state(), Some(EarState::Ready));
    key(&mut h, Key::F4, false);
    // Nor does Y answer there.
    press(&mut h, Key::Escape);
}

#[test]
fn what_is_being_typed_is_not_an_answer() {
    let (mut h, room) = desk();
    say(&mut h, &room, "lift ten year for twenty-five");
    wait(&mut h, 0.5);
    type_text(&mut h, "p");
    h.event(Event::Text("y".into()));
    press(&mut h, Key::Y);
    assert_eq!(h.state().bar.input, "py");
    assert_eq!(position(&h), 0);
    assert!(h.state().talk.dialogue.pending().is_some());
}

#[test]
fn a_refusal_of_the_microphone_is_explained() {
    let (mut h, room) = desk();
    room.refused.store(true, Ordering::SeqCst);
    key(&mut h, Key::F4, true);
    until(&mut h, |h| shows(h, "Confidentialité"));
    picture(&mut h, "refused");
    key(&mut h, Key::F4, false);
    assert_eq!(h.state().talk.state(), Some(EarState::Ready));
    // It was answered: nothing else is expected of the key that comes up.
    wait(&mut h, 11.0);
    assert!(!shows(&h, "does not answer"));
}

#[test]
fn the_key_can_be_changed_and_is_kept() {
    let (mut h, room) = desk();
    assert!(h.state().keymap.shortcut(Action::Take).is_some());
    h.state_mut().voice_prefs.talk_key = "F9".into();
    key(&mut h, Key::F4, true);
    h.run_steps(3);
    key(&mut h, Key::F4, false);
    std::thread::sleep(Duration::from_millis(60));
    assert!(!room.open.load(Ordering::SeqCst));
    key(&mut h, Key::F9, true);
    until(&mut h, |_| room.open.load(Ordering::SeqCst));
    key(&mut h, Key::F9, false);
    let mut store = Store::default();
    h.state().store(&mut store);
    assert_eq!(Saved::load(&store).voice.talk_key, "F9");
    // Unreadable, it costs nothing else.
    store.set_string(VOICE_KEY, "{".into());
    let saved = Saved::load(&store);
    assert_eq!(saved.voice, VoicePrefs::default());
    assert!(saved.notices[0].contains("settings of the voice"));
}

#[test]
fn paused_a_confirmed_line_is_refused_like_a_typed_one() {
    let (mut h, room) = desk();
    say(&mut h, &room, "lift ten year for twenty-five");
    press(&mut h, Key::F8);
    wait(&mut h, 1.1);
    press(&mut h, Key::Enter);
    assert!(h.state().bar.message.as_ref().unwrap().0.contains("paused"));
    assert_eq!(position(&h), 0);
}

#[test]
fn the_state_of_the_voice_is_on_the_squawk() {
    let (h, _) = desk();
    assert!(shows(&h, "voice: off"));
}

/// The first letter of a typed command is not an answer: typing `yours` while a lift waits.
#[test]
fn a_command_typed_while_a_read_back_waits_is_that_command() {
    let (mut h, room) = desk();
    say(&mut h, &room, "lift ten year for twenty-five");
    wait(&mut h, 1.1);
    type_text(&mut h, "yours 10y 25");
    press(&mut h, Key::Enter);
    assert_eq!(position(&h), -25, "it sold, as typed");
    assert!(
        h.state().talk.dialogue.pending().is_some(),
        "the lift still waits"
    );
    // A second Enter at once ends nothing more.
    press(&mut h, Key::Enter);
    assert_eq!(position(&h), -25);
    type_text(&mut h, "no");
    assert_eq!(h.state().bar.input, "no");
    assert!(h.state().talk.dialogue.pending().is_some());
}
