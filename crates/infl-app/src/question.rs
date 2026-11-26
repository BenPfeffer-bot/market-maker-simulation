//! The line above the command bar where a broker's question cannot be missed.
//!
//! It keeps its place all session long, so that a question moves nothing under the pointer. Its
//! buttons cannot have the keyboard, which is the command bar's. What has just come is not
//! answered by a press that was meant for something else, be it the question before.

use std::collections::BTreeMap;

use egui::{Align, Button, Color32, Context, Frame, Label, Layout, RichText, Sense, Ui};

use crate::brokers::{Ask, Question, questions};
use crate::keymap::{Action, Keymap, text};
use crate::panels::held;
use crate::prefs::palette;
use crate::session::Session;

/// How long a question is in sight before it can be answered by a press, wall seconds.
pub const ARM_S: f64 = 0.4;
/// The last seconds, of another colour.
const LAST_MS: i64 = 3_000;

/// What it remembers between frames.
#[derive(Default)]
pub struct QuestionLine {
    /// When each came in sight, wall seconds.
    since: BTreeMap<(Ask, u64), f64>,
    /// The first due, and when it became so: the line showed another one before.
    first: Option<((Ask, u64), f64)>,
}

impl QuestionLine {
    /// Follows the questions; to call every frame.
    pub fn follow(&mut self, s: &Session, now: f64) -> Vec<Question> {
        let all = questions(s);
        self.since
            .retain(|key, _| all.iter().any(|q| q.key() == *key));
        for q in &all {
            self.since.entry(q.key()).or_insert(now);
        }
        let first = all.first().map(Question::key);
        if self.first.map(|f| f.0) != first {
            self.first = first.map(|key| (key, now));
        }
        all
    }

    /// Whether `q` has been on the line, as the first due, long enough.
    fn line_armed(&self, q: &Question, now: f64) -> bool {
        self.first
            .is_some_and(|(key, t)| key == q.key() && now - t >= ARM_S)
    }

    /// Whether `q` has been in sight long enough in the panel, which shows them all.
    pub fn armed(&self, q: &Question, now: f64) -> bool {
        let since = self.since.get(&q.key());
        since.is_some_and(|t| now - t >= ARM_S)
    }

    /// The line that answers what is first due, if a press may answer it now.
    pub fn answer(&self, all: &[Question], first: bool, now: f64) -> Option<String> {
        let q = all.first().filter(|q| self.line_armed(q, now))?;
        let mut all = q.answers();
        match (first, all.len()) {
            (false, _) => all.pop().map(|a| a.1),
            (true, 2) => Some(all.swap_remove(0).1),
            // Buy or sell: a key does not choose.
            (true, _) => None,
        }
    }

    /// Draws the first due. Returns the line of the button pressed.
    pub fn show(
        &self,
        ui: &mut Ui,
        all: &[Question],
        s: &Session,
        keymap: &Keymap,
        now: f64,
    ) -> Option<String> {
        let pal = palette(ui);
        let height = line_height(ui.ctx());
        let t = s.sim().time();
        let fill = match all.first() {
            None => Color32::TRANSPARENT,
            Some(q) if q.deadline.0 - t.0 <= LAST_MS => pal.bad,
            Some(_) => pal.alert,
        };
        let mut send = None;
        Frame::new().fill(fill).inner_margin(2.0).show(ui, |ui| {
            let room = egui::Vec2::new(ui.available_width(), height);
            ui.allocate_ui_with_layout(room, Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_size(room);
                let Some(q) = all.first() else {
                    let idle = RichText::new("no broker waits for you").color(pal.dim);
                    ui.add(Label::new(idle).truncate());
                    return;
                };
                let strong = |text: String| RichText::new(text).strong().color(pal.on_tag);
                // What the buttons answer comes first and is never cut: where there is no room
                // the buttons go, and nothing is answered on a price that is not read.
                ui.add(Label::new(strong(q.price.clone())).extend());
                let head = format!("{} {}", q.word(), q.left(t));
                ui.add(Label::new(strong(head).size(pal.size(16.0))).extend());
                let answers = q.answers();
                let n = answers.len();
                for (k, (word, line)) in answers.into_iter().enumerate() {
                    let key = match k {
                        _ if k + 1 == n => keymap.shortcut(Action::Leave),
                        0 if n == 2 => keymap.shortcut(Action::Take),
                        _ => None,
                    };
                    let key = key.map(|k| format!(" {}", text(k))).unwrap_or_default();
                    // Of this question: a press on the one before does not answer it.
                    let id = egui::Id::unique(("question", q.key(), &word));
                    // No FOCUSABLE: the keyboard is the command bar's.
                    let button = Button::new(format!("{word}{key}")).sense(Sense::CLICK);
                    if held(ui, id, |ui| ui.add(button).clicked()) && self.line_armed(q, now) {
                        send = Some(line);
                    }
                }
                let paused = if s.pacer().paused() {
                    "PAUSED, `go` to answer  "
                } else {
                    ""
                };
                let more = match all.len() {
                    1 => String::new(),
                    n => format!("  +{} more", n - 1),
                };
                let what = format!("{paused}{} {}{more}", q.broker, q.about);
                ui.add(Label::new(strong(what)).truncate());
            });
        });
        send
    }
}

/// Of the line, whatever is in it.
fn line_height(ctx: &Context) -> f32 {
    let style = ctx.global_style();
    let button = style.spacing.interact_size.y;
    let text = egui::TextStyle::Button.resolve(&style).size;
    button.max(text * 1.25 + 2.0 * style.spacing.button_padding.y) + 2.0
}

/// What a key that answers would answer now: the broker's question first due, else an enquiry
/// or an invitation of the platforms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyTarget {
    Question((Ask, u64)),
    Platform(crate::panels::platforms::Asked),
}

/// One press, one answer: a key answers only what has been its target long enough, whatever
/// answered before, so that it never crosses from one to another.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KeyArming {
    /// The target and since when, wall seconds.
    on: Option<(KeyTarget, f64)>,
}

impl KeyArming {
    /// Follows the target; to call every frame and before a key is read.
    pub(crate) fn follow(&mut self, target: Option<KeyTarget>, now: f64) {
        if self.on.map(|(t, _)| t) != target {
            self.on = target.map(|t| (t, now));
        }
    }

    pub(crate) fn armed(&self, now: f64) -> bool {
        self.on.is_some_and(|(_, since)| now - since >= ARM_S)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::platforms::Asked;

    #[test]
    fn a_new_target_waits_whatever_was_there_before() {
        let mut k = KeyArming::default();
        let check = KeyTarget::Question((Ask::Check, 4));
        let enquiry = KeyTarget::Platform(Asked::Enquiry(9));
        assert!(!k.armed(0.0));
        k.follow(Some(check), 0.0);
        assert!(!k.armed(0.3));
        k.follow(Some(check), 0.5);
        assert!(k.armed(0.5), "the same one");
        // It ends; what was behind it becomes the target now.
        k.follow(Some(enquiry), 0.6);
        assert!(!k.armed(0.6) && !k.armed(0.9));
        assert!(k.armed(1.0));
        k.follow(None, 1.1);
        assert!(!k.armed(5.0));
        k.follow(Some(enquiry), 5.0);
        assert!(!k.armed(5.1), "back again is new again");
    }
}
