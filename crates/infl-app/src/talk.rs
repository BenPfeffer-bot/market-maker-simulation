//! Push to talk on the desk: the key, the indicator of the microphone, the read-back that waits
//! to be confirmed, and the settings of the voice.
//!
//! What is heard becomes a line of the command bar's parser, sent as if it were typed once the
//! player has confirmed it (`infl_voice::hear::dialogue`). The key works from the command bar,
//! which nearly always has the keyboard, and not while another field is typed in.

use egui::{
    Align2, Area, Context, Event, Frame, Id, Key, Modifiers, Order, ProgressBar, Rect, RichText,
    TextEdit, Ui, Vec2,
};
use infl_core::{Bp8, DEFAULT_CLIP_MM, Side};
use infl_voice::Lang;
use infl_voice::hear::dialogue::{CONFIRM_S, Dialogue, Out, Tone};
use infl_voice::hear::phrase::{Quoted, Target};
use infl_voice::hear::readback::{Desk, Question, Waits};
use infl_voice::listen::{self, Ear, EarState, Outcome, Problem};

use crate::app::{DeskApp, Screen};
use crate::keymap::Keymap;
use crate::prefs::{Palette, palette};
use crate::session::Session;
use crate::view::SquawkKind;
use crate::voice::{Status, VoicePrefs};

/// How long what went wrong stays in sight, seconds.
const TOLD_S: f64 = 6.0;
/// The recogniser is stuck after that, seconds.
const STUCK_S: f64 = 10.0;
/// The folder of the recogniser's model, among the voices.
const MODEL: &str = "parakeet";
/// Function keys offered.
const KEYS: std::ops::RangeInclusive<u32> = 1..=20;

/// What it remembers between frames.
#[derive(Default)]
pub struct Talk {
    ear: Option<Ear>,
    /// Why there is none.
    pub why_not: Option<String>,
    /// The settings it was started with, and whether the session has a voice.
    started: Option<(VoicePrefs, bool)>,
    pub dialogue: Dialogue,
    held: bool,
    /// Nothing has come yet of the last press.
    asked: bool,
    /// Since when, once the key is up.
    awaited: Option<f64>,
    /// What went wrong, and when.
    told: Option<(String, f64)>,
    /// The folder of the models, while it is typed.
    folder: Option<String>,
    /// When the command bar last had something in it: Enter then is the end of a typed line.
    typed_at: Option<f64>,
}

/// After that long with nothing in the command bar, Enter answers a read-back, wall seconds.
const TYPED_S: f64 = 1.0;

impl Talk {
    /// Listens with `ear`, in a session without a voice (tests).
    pub fn with_ear(ear: Ear, prefs: &VoicePrefs) -> Self {
        Self {
            ear: Some(ear),
            started: Some((prefs.clone(), false)),
            ..Self::default()
        }
    }

    pub fn state(&self) -> Option<EarState> {
        self.ear.as_ref().map(Ear::state)
    }

    /// Starts listening, or stops, as the settings say. The model is loaded elsewhere.
    fn follow(&mut self, prefs: &VoicePrefs, voice: bool) {
        let same = |(p, v): &(VoicePrefs, bool)| {
            (p.talk, &p.folder, *v) == (prefs.talk, &prefs.folder, voice)
        };
        if self.started.as_ref().is_some_and(same) {
            return;
        }
        self.started = Some((prefs.clone(), voice));
        self.ear = None;
        self.why_not = None;
        self.dialogue.clear();
        (self.held, self.asked, self.awaited) = (false, false, None);
        if !prefs.talk {
            return;
        }
        if !voice {
            self.why_not = Some("started with --voice off".into());
            return;
        }
        let found = prefs.voices().find(MODEL);
        let ear = match found {
            Some(dir) => listen::start(&dir),
            None => Err("no model, see reference/voice.md".into()),
        };
        match ear {
            Ok(e) => self.ear = Some(e),
            Err(e) => self.why_not = Some(e),
        }
    }
}

/// The key of push to talk.
pub fn talk_key(prefs: &VoicePrefs) -> Option<Key> {
    Key::from_name(&prefs.talk_key)
}

/// What a broker is asked against: what the player sees.
pub struct Seen<'a>(pub &'a Session);

impl Quoted for Seen<'_> {
    fn mid(&self, target: Target) -> Option<f64> {
        let sim = self.0.sim();
        match target {
            Target::Outright(i) => self.is_quoted(target).then(|| sim.mark_bp(i)),
            Target::Spread(s) => Some(sim.spread_book(s)?.mid_bp8()? / 8.0),
        }
    }

    fn is_quoted(&self, target: Target) -> bool {
        let sim = self.0.sim();
        match target {
            Target::Outright(i) => sim.pillar_of(i).is_some(),
            Target::Spread(s) => sim.spread_book(s).is_some(),
        }
    }
}

impl Desk for Seen<'_> {
    fn best(&self, target: Target, side: Side) -> Option<Bp8> {
        let sim = self.0.sim();
        let book = match target {
            Target::Outright(i) => sim.order_book(sim.pillar_of(i)?),
            Target::Spread(s) => sim.spread_book(s)?,
        };
        self.0.best(book, side).map(|(px, _)| px)
    }

    fn questions(&self) -> Vec<Question> {
        if self.0.is_over() {
            return Vec::new();
        }
        let checks = self.0.sim().player_checks().into_iter().map(|c| Question {
            waits: Waits::Check,
            id: c.id,
            instr: c.instr,
            side: c.side,
            px: c.px,
            mm: c.size_mm,
        });
        let shows = self.0.sim().player_shows().into_iter();
        let told = shows.filter(|w| w.told.is_some()).map(|w| Question {
            waits: Waits::Repeat,
            id: w.id,
            instr: w.instr,
            side: w.side,
            px: w.px,
            mm: w.size_mm,
        });
        checks.chain(told).collect()
    }

    fn own_orders(&self) -> Vec<(Target, Side, u64, Bp8)> {
        if self.0.is_over() {
            return Vec::new();
        }
        let sim = self.0.sim();
        let outrights = sim.player_orders().into_iter();
        let outrights = outrights.map(|(i, o)| (Target::Outright(i), o.side, o.id, o.px));
        let spreads = sim.player_spread_orders().into_iter();
        let spreads = spreads.map(|(s, o)| (Target::Spread(s), o.side, o.id, o.px));
        outrights.chain(spreads).collect()
    }

    fn brokers(&self) -> bool {
        self.0.prefs().brokers
    }

    fn default_mm(&self) -> i64 {
        DEFAULT_CLIP_MM
    }
}

impl DeskApp {
    /// Reads the key of push to talk and the keys that answer a read-back, before anything else
    /// does, and follows what is heard.
    pub(crate) fn talk(&mut self, ctx: &Context, now: f64) {
        let voice = self.session.voice_status() != Status::Off;
        self.talk.follow(&self.voice_prefs, voice);
        let lang = self.session.persona().lang;
        // The session may have been replaced by another one, or be over.
        let on = !self.session.is_over() && self.screen == Screen::Desk;
        if !on {
            self.talk.dialogue.clear();
        }
        self.talk.dialogue.aloud = self.session.is_heard();
        let typed_in = self.auction.editing() || self.typing.elsewhere();
        let free = on && !typed_in && self.settings.capturing.is_none();
        self.hold_to_talk(ctx, free, now);
        let mut outs = Vec::new();
        if !self.bar.input.is_empty() {
            self.talk.typed_at = Some(now);
        }
        let typed = self.talk.typed_at.is_some_and(|t| now - t < TYPED_S);
        if free && self.bar.input.is_empty() && self.talk.dialogue.pending().is_some() {
            outs = self.answer_keys(ctx, lang, now, typed);
        }
        if let Some(outcome) = self.talk.ear.as_ref().and_then(Ear::outcome) {
            // It may come with the key still down: too long, or no microphone.
            (self.talk.asked, self.talk.awaited) = (false, None);
            self.session.hush(false);
            let d = &mut self.talk.dialogue;
            match outcome {
                Outcome::Texts(texts, _) if on => {
                    self.talk.told = None;
                    outs.extend(d.heard(&texts, &Seen(&self.session), lang, now));
                }
                Outcome::Texts(..) => d.unheard(now),
                Outcome::Problem(p) => {
                    d.unheard(now);
                    self.talk.told = problem_text(&p, lang).map(|t| (t, now));
                }
            }
        }
        if self.talk.awaited.is_some_and(|t| now - t > STUCK_S) {
            (self.talk.asked, self.talk.awaited) = (false, None);
            self.talk.dialogue.unheard(now);
            self.session.hush(false);
            let text = "push to talk does not answer: turn it off and on in the settings";
            self.talk.told = Some((text.into(), now));
        }
        outs.extend(self.talk.dialogue.tick(lang, now));
        for out in outs {
            match out {
                Out::Say {
                    screen,
                    spoken,
                    tone,
                } => {
                    let kind = match tone {
                        Tone::Asks | Tone::Plain => SquawkKind::Info,
                        Tone::Bad => SquawkKind::Error,
                    };
                    if tone == Tone::Bad {
                        self.talk.told = Some((screen.clone(), now));
                    }
                    self.session.broker_replies(kind, screen, spoken);
                }
                Out::Send(line) => drop(self.run(&line)),
            }
        }
        let live = self.talk.held
            || self.talk.dialogue.pending().is_some()
            || matches!(
                self.talk.state(),
                Some(EarState::Opening | EarState::Listening(_) | EarState::Thinking)
            );
        if live {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    /// The microphone is open while the key is down, and not otherwise.
    fn hold_to_talk(&mut self, ctx: &Context, free: bool, now: f64) {
        let Some(key) = talk_key(&self.voice_prefs) else {
            return;
        };
        if self.talk.ear.is_none() {
            // It does nothing, and says why.
            let pressed = free && ctx.input(|i| i.key_pressed(key));
            if pressed && let Some(why) = &self.talk.why_not {
                self.talk.told = Some((format!("push to talk: {why}"), now));
            }
            return;
        }
        let (down, focused) = ctx.input(|i| {
            let plain = i.modifiers.is_none() || i.modifiers.matches_exact(Modifiers::NONE);
            (i.key_down(key) && (plain || self.talk.held), i.focused)
        });
        // Pressed now: not a key that was already down when it became free to speak.
        let pressed = ctx.input(|i| i.key_pressed(key));
        let taken = |e: &Event| matches!(e, Event::Key { key: k, pressed: true, .. } if *k == key);
        ctx.input_mut(|i| i.events.retain(|e| !taken(e)));
        let Some(ear) = &self.talk.ear else { return };
        match (self.talk.held, down && focused) {
            (false, true) if free && !pressed => {}
            (false, true) if free && ear.state() != EarState::Ready => {
                let why = match ear.state() {
                    EarState::Loading => "the model is loading".into(),
                    EarState::Off(why) => why,
                    _ => "one thing at a time".into(),
                };
                self.talk.told = Some((format!("push to talk: {why}"), now));
            }
            (false, true) if free => {
                (self.talk.held, self.talk.asked) = (true, true);
                self.talk.told = None;
                self.talk.dialogue.listen(now);
                self.session.hush(true);
                ear.press();
            }
            (true, false) => {
                self.talk.held = false;
                self.talk.awaited = self.talk.asked.then_some(now);
                // The window lost the keyboard: nobody meant to end there.
                if focused {
                    ear.release();
                } else {
                    ear.abandon();
                }
            }
            _ => {}
        }
    }

    /// Enter sends and Escape cancels, with nothing in the command bar. No letter answers: a
    /// command that starts with one (`yours`, `no`) is typed, never taken for an answer. Enter
    /// within a second of a line in the bar ends that line and answers nothing.
    fn answer_keys(&mut self, ctx: &Context, lang: Lang, now: f64, typed: bool) -> Vec<Out> {
        let mut pressed = None;
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                Event::Key {
                    key: k @ (Key::Enter | Key::Escape),
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } if modifiers.is_none() && !(typed && *k == Key::Enter) => {
                    if !repeat {
                        pressed = Some(*k);
                    }
                    false
                }
                _ => true,
            });
        });
        let seen = Seen(&self.session);
        match pressed {
            Some(Key::Enter) => self.talk.dialogue.key_yes(&seen, lang, now),
            Some(_) => self.talk.dialogue.key_no(lang),
            None => Vec::new(),
        }
    }

    /// Over everything else: the microphone, what is read back, what went wrong.
    pub(crate) fn show_talk(&mut self, ctx: &Context, area: Rect) {
        let now = self.last_time.unwrap_or(0.0);
        let pal = palette(ctx);
        let lang = self.session.persona().lang;
        let state = self
            .talk
            .state()
            .filter(|_| self.talk.held || is_busy(&self.talk));
        let told = self.talk.told.clone();
        let told = told.filter(|(_, t)| now - t < TOLD_S).map(|(text, _)| text);
        let pending = self.talk.dialogue.pending().map(|p| p.written(lang));
        let shown = matches!(
            state,
            Some(EarState::Opening | EarState::Listening(_) | EarState::Thinking)
        );
        if !shown && pending.is_none() && told.is_none() {
            return;
        }
        if told.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let left = self.talk.dialogue.left(now);
        let typing = !self.bar.input.is_empty();
        Area::new(Id::unique("talk"))
            .order(Order::Foreground)
            .interactable(false)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(area.center_bottom() - Vec2::new(0.0, 8.0))
            .show(ctx, |ui| {
                let frame = Frame::popup(ui.style()).stroke((2.0, pal.alert));
                frame.show(ui, |ui| {
                    ui.set_max_width((area.width() - 40.0).min(pal.size(760.0)));
                    if let Some(s) = state.filter(|_| shown) {
                        microphone(ui, &pal, &s, lang);
                    }
                    if let Some(text) = &pending {
                        let big = RichText::new(text).size(pal.size(18.0)).strong();
                        ui.label(big.color(pal.alert));
                        answers(ui, &pal, left.unwrap_or(0.0), typing, lang);
                    }
                    if let Some(text) = &told {
                        ui.label(RichText::new(text).color(pal.bad));
                    }
                });
            });
    }

    /// The tab of the settings.
    pub(crate) fn voice_settings(&mut self, ui: &mut Ui) {
        let pal = palette(ui);
        ui.label(self.session.voice_status().text());
        ui.horizontal(|ui| {
            ui.label("folder of the models");
            let mut text = self.talk.folder.take();
            let typed = text.get_or_insert_with(|| self.voice_prefs.folder.clone());
            let field = TextEdit::singleline(typed)
                .hint_text("where they usually are")
                .desired_width(320.0)
                .id(Id::unique("voice folder"));
            let r = ui.add(field);
            self.typing.track(&r);
            ui.ctx()
                .accesskit_node_builder(r.id, |node| node.set_label("voice folder"));
            // Not at each letter.
            if r.has_focus() {
                self.talk.folder = text;
            } else if let Some(text) = text.filter(|t| *t != self.voice_prefs.folder) {
                self.voice_prefs.folder = text;
                self.session.set_voice_prefs(&self.voice_prefs);
            }
        });
        let text = "ElevenLabs may speak (paid for by your key; off: the local voice only)";
        if ui.checkbox(&mut self.voice_prefs.eleven, text).changed() {
            self.session.set_voice_prefs(&self.voice_prefs);
        }
        ui.separator();
        ui.checkbox(
            &mut self.voice_prefs.talk,
            "push to talk: hold the key, speak, let go; nothing is sent before you confirm",
        );
        ui.horizontal(|ui| {
            ui.label("key to hold");
            let name = self.voice_prefs.talk_key.clone();
            egui::ComboBox::from_id_salt("talk key")
                .selected_text(&name)
                .show_ui(ui, |ui| {
                    for n in KEYS {
                        let k = format!("F{n}");
                        if taken_by(&self.keymap, &k).is_none() {
                            ui.selectable_value(&mut self.voice_prefs.talk_key, k.clone(), k);
                        }
                    }
                });
            if let Some(other) = taken_by(&self.keymap, &self.voice_prefs.talk_key) {
                let text = format!("also `{other}`, which it hides");
                ui.label(RichText::new(text).color(pal.bad));
            }
        });
        let state = match (self.talk.state(), &self.talk.why_not) {
            _ if !self.voice_prefs.talk => "off".to_string(),
            (Some(EarState::Loading), _) => "loading the model".into(),
            (Some(EarState::Off(why)), _) => why,
            (Some(_), _) => "ready: the microphone is open only while the key is held".into(),
            (None, Some(why)) => why.clone(),
            (None, None) => String::new(),
        };
        ui.label(RichText::new(format!("push to talk: {state}")).color(pal.dim));
        ui.label(RichText::new("setup and phrases: reference/voice.md").color(pal.dim));
    }
}

fn is_busy(t: &Talk) -> bool {
    t.state() == Some(EarState::Thinking)
}

/// The action that has this key.
fn taken_by(keymap: &Keymap, key: &str) -> Option<String> {
    let key = Key::from_name(key)?;
    keymap.actions().into_iter().find_map(|a| {
        let s = keymap.shortcut(a)?;
        (s.logical_key == key && s.modifiers.is_none()).then(|| keymap.name(a))
    })
}

fn microphone(ui: &mut Ui, pal: &Palette, state: &EarState, lang: Lang) {
    let fr = lang == Lang::Fr;
    let (text, colour, level) = match state {
        EarState::Opening if fr => ("micro : il s'ouvre…", pal.alert, None),
        EarState::Opening => ("microphone opening…", pal.alert, None),
        EarState::Listening(l) if fr => ("● MICRO OUVERT, parle", pal.bad, Some(*l)),
        EarState::Listening(l) => ("● MICROPHONE OPEN, speak", pal.bad, Some(*l)),
        _ if fr => ("micro fermé, je comprends…", pal.dim, None),
        _ => ("microphone closed, understanding…", pal.dim, None),
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).color(colour).strong());
        if let Some(l) = level {
            // Speech is far below full scale: a square root shows it.
            let bar = ProgressBar::new(l.clamp(0.0, 1.0).sqrt())
                .desired_width(120.0)
                .fill(colour);
            ui.add(bar);
        }
    });
}

/// How to answer a read-back, and the time left.
fn answers(ui: &mut Ui, pal: &Palette, left: f64, typing: bool, lang: Lang) {
    let keys = match (lang, typing) {
        (Lang::Fr, false) => "Entrée ou « confirme » : envoyer     Échap ou « non » : rien",
        (Lang::Fr, true) => {
            "« confirme » : envoyer     « non » : rien     (Entrée : vide la ligne)"
        }
        (Lang::En, false) => "Enter or \"confirm\": send     Escape or \"no\": nothing",
        (Lang::En, true) => "\"confirm\": send     \"no\": nothing     (Enter: clear the line)",
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(keys).color(pal.strong));
        let bar = ProgressBar::new((left / CONFIRM_S) as f32)
            .desired_width(90.0)
            .fill(pal.alert);
        ui.add(bar);
        ui.label(RichText::new(format!("{left:.0} s")).color(pal.dim));
    });
}

/// What the player is told; `None`: nothing worth it.
fn problem_text(p: &Problem, lang: Lang) -> Option<String> {
    let fr = lang == Lang::Fr;
    let text = match p {
        Problem::TooShort if fr => "tiens la touche pendant que tu parles".into(),
        Problem::TooShort => "hold the key while you speak".into(),
        Problem::Quiet if fr => "micro ouvert mais rien entendu : parle plus près".into(),
        Problem::Quiet => "the microphone was open and nothing was heard".into(),
        Problem::NoMicrophone if fr => "pas de micro sur cette machine".into(),
        Problem::NoMicrophone => "no microphone".into(),
        Problem::Microphone(e) if fr => format!("micro : {e}"),
        Problem::Microphone(e) => format!("microphone: {e}"),
        Problem::Permission if fr => {
            "le micro ne donne que du silence : autorise le programme qui a \
            lancé le desk (le terminal) dans Réglages Système > Confidentialité et sécurité > \
            Microphone, puis relance (reference/voice.md)"
                .into()
        }
        Problem::Permission => "the microphone gives silence only: allow the program that started \
            the desk (the terminal) in System Settings > Privacy & Security > Microphone, then \
            start again (reference/voice.md)"
            .into(),
    };
    Some(text)
}
