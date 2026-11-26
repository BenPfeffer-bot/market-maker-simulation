//! The talks with the brokers: who, on the left; what was said, on the right.

use egui::{Button, Frame, Id, Label, Margin, Panel, RichText, ScrollArea, Sense, Ui};
use infl_core::{BrokerId, Side, SimTime};
use serde::{Deserialize, Serialize};

use super::{Viewer, held};
use crate::brokers::{From, Message, Question, Tone, all, left, word};
use crate::prefs::{Palette, palette};

/// Which talk is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrokersView {
    pub broker: u8,
}

impl Default for BrokersView {
    fn default() -> Self {
        Self {
            broker: BrokerId::DEFAULT.0,
        }
    }
}

impl BrokersView {
    /// In range, whatever was saved.
    fn id(self) -> BrokerId {
        let id = BrokerId(self.broker);
        if id.exists() { id } else { BrokerId::DEFAULT }
    }
}

pub fn brokers(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BrokersView, pane: Id) {
    let pal = palette(ui);
    if !v.session.prefs().brokers {
        let text = "this session is without prices given to brokers: see Settings, SESSION";
        ui.label(RichText::new(text).color(pal.dim));
        return;
    }
    Panel::left(pane.with("who"))
        .resizable(false)
        .exact_size((0.3 * ui.available_width()).min(pal.size(150.0)))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("who")
                .auto_shrink(false)
                .show(ui, |ui| list(ui, v, view, pane));
        });
    let margin = Margin {
        left: 6,
        ..Margin::ZERO
    };
    Frame::new()
        .inner_margin(margin)
        .show(ui, |ui| talk(ui, v, view.id(), pane));
}

/// The conversations.
fn list(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BrokersView, pane: Id) {
    let pal = palette(ui);
    let now = v.session.sim().time();
    for b in all() {
        let log = &v.session.view().brokers;
        let asks = v.questions.iter().find(|q| q.broker == b);
        let unread = log.unread(b);
        let name = match (asks, unread) {
            // Its word is on the right, and in the line above the bar.
            (Some(q), _) => format!("{b} {}", q.left(now)),
            (None, 0) => b.to_string(),
            (None, n) => format!("{b} ({n})"),
        };
        let mut text = RichText::new(name);
        if asks.is_some() && view.id() != b {
            text = text.color(pal.alert).strong();
        } else if asks.is_some() {
            // Its own background: the colour would be lost on it.
            text = text.strong();
        } else if unread > 0 {
            text = text.strong();
        }
        let chosen = view.id() == b;
        let r = held(ui, pane.with(("talk", b.0)), |ui| {
            ui.add(Button::selectable(chosen, text).truncate())
        });
        ui.ctx()
            .accesskit_node_builder(r.id, |node| node.set_label(format!("talk with {b}")));
        if r.clicked() {
            view.broker = b.0;
        }
        let last = log.lines(b).pop();
        let last = last.map(|m| m.text.clone()).unwrap_or_default();
        ui.add(Label::new(RichText::new(last).color(pal.dim)).truncate());
    }
}

/// What waits for the player, its prices not shown yet, and what was said.
fn talk(ui: &mut Ui, v: &mut Viewer<'_>, b: BrokerId, pane: Id) {
    let pal = palette(ui);
    let now = v.session.sim().time();
    let mut send = None;
    let asked: Vec<Question> = v
        .questions
        .iter()
        .filter(|q| q.broker == b)
        .cloned()
        .collect();
    for q in &asked {
        let line = ui.horizontal_wrapped(|ui| {
            let text = format!("{} {}", q.word(), q.left(now));
            ui.label(RichText::new(text).strong().color(pal.alert));
            for (word, line) in q.answers() {
                let id = pane.with(("answer", q.key(), &word));
                let label = format!("{word} {}", q.id);
                let button = Button::new(word).sense(Sense::CLICK);
                let r = held(ui, id, |ui| ui.add(button));
                ui.ctx()
                    .accesskit_node_builder(r.id, |node| node.set_label(label));
                if r.clicked() && v.question_line.armed(q, v.now) {
                    send = Some(line);
                }
            }
            ui.label(RichText::new(&q.text).strong().color(pal.strong));
        });
        v.clear.push(line.response.rect.intersect(ui.clip_rect()));
    }
    for w in v.session.sim().player_shows() {
        if w.broker != b || w.told.is_some() || v.session.is_over() {
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            let id = pane.with(("withdraw", w.id));
            let button = Button::new("withdraw").sense(Sense::CLICK);
            let r = held(ui, id, |ui| ui.add(button));
            ui.ctx().accesskit_node_builder(r.id, |node| {
                node.set_label(format!("withdraw {}", w.id));
            });
            if r.clicked() {
                send = Some(format!("withdraw {}", w.id));
            }
            // Being checked or waiting for another's check: the desk is not told which.
            let what = format!(
                "{} {} {} {}  #{}, at the broker",
                w.instr,
                w.px,
                word(w.side),
                w.size_mm,
                w.id
            );
            ui.label(RichText::new(what).color(pal.mine));
        });
    }
    if v.session.sim().colour() && !v.session.is_over() {
        let workup = workups(ui, v, b, pane);
        let asked = ask(ui, v, b, pane);
        send = send.or(workup).or(asked);
    }
    if let Some(line) = send {
        v.bar.send(line);
    }
    ui.separator();
    ScrollArea::vertical()
        .id_salt(("talk", b.0))
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            let log = &v.session.view().brokers;
            // Above what the broker says to everyone.
            if log.messages(b).next().is_none() {
                let text = "nothing yet: `show 10y 245 bid 25` gives a price to this desk's first \
                            broker, `@2` or `@3` at the end to another";
                ui.add(Label::new(RichText::new(text).color(pal.dim)).wrap());
            }
            for m in log.lines(b) {
                message(ui, m, &pal, &asked, now);
            }
        });
    v.session.read_broker(b);
}

/// The work-ups of this broker: to be the next asked, or to take back what one wants.
fn workups(ui: &mut Ui, v: &Viewer<'_>, b: BrokerId, pane: Id) -> Option<String> {
    let pal = palette(ui);
    let now = v.session.sim().time();
    let mut send = None;
    for w in v.session.sim().player_workups() {
        if w.broker != b || w.turn.is_some() {
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            let (word, line) = match w.wants {
                Some(_) => ("take back", format!("no #{}", w.id)),
                None => ("in", format!("in #{}", w.id)),
            };
            let button = Button::new(word).sense(Sense::CLICK);
            let r = held(ui, pane.with(("workup", w.id, word)), |ui| ui.add(button));
            ui.ctx().accesskit_node_builder(r.id, |node| {
                node.set_label(line.clone());
            });
            if r.clicked() {
                send = Some(line);
            }
            let wants = match w.wants {
                Some((Side::Buy, mm)) => format!(", you want {mm} to buy"),
                Some((Side::Sell, mm)) => format!(", you want {mm} to sell"),
                None => String::new(),
            };
            let left = left(w.ends, now);
            let text = format!("work-up #{} {} {}{wants}  {left}", w.id, w.instr, w.px);
            ui.label(RichText::new(text).color(pal.mine));
        });
    }
    send
}

/// Asks this broker about a tenor.
fn ask(ui: &mut Ui, v: &Viewer<'_>, b: BrokerId, pane: Id) -> Option<String> {
    let pal = palette(ui);
    let mut send = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("ask").color(pal.dim));
        for tenor in v.session.sim().pillars() {
            let line = match b {
                BrokerId::DEFAULT => format!("ask {tenor}"),
                b => format!("ask {tenor} @{}", b.0),
            };
            let button = Button::new(tenor.to_string()).small().sense(Sense::CLICK);
            let r = held(ui, pane.with(("ask", tenor)), |ui| ui.add(button));
            ui.ctx().accesskit_node_builder(r.id, |node| {
                node.set_label(line.clone());
            });
            if r.clicked() {
                send = Some(line);
            }
        }
    });
    send
}

fn message(ui: &mut Ui, m: &Message, pal: &Palette, asked: &[Question], now: SimTime) {
    let open = asked
        .iter()
        .find(|q| q.id == m.about && m.ask == Some(q.ask));
    let (who, colour) = match m.from {
        From::Me => ("you".to_string(), pal.mine),
        From::Broker => (m.broker.to_string(), pal.text),
    };
    let colour = match m.tone {
        Tone::Asks if open.is_some() => pal.alert,
        Tone::Bad => pal.bad,
        Tone::Traded => pal.mine,
        Tone::Chatter => pal.dim,
        _ => colour,
    };
    let left = open.map(|q| format!("  {}", left(q.deadline, now)));
    let mark = if m.from == From::Me { ">" } else { "<" };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("{} {who} {mark}", m.t)).color(pal.dim));
        let text = format!("{}{}", m.text, left.unwrap_or_default());
        let text = RichText::new(text).color(colour);
        ui.label(if open.is_some() || m.tone == Tone::Bad {
            text.strong()
        } else {
            text
        });
    });
}
