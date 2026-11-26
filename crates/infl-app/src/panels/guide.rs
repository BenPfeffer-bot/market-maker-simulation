//! The guide: the lesson being played, the list of lessons, the goals of the day, the glossary.
//!
//! It only talks to the tutor, which cannot reach the sim.

use egui::{Id, RichText, ScrollArea, TextEdit, Ui};
use infl_guide::{LESSONS, Lesson, Look, Waits};

use super::{Viewer, held};
use crate::menu::labelled_button;
use crate::prefs::palette;

/// Of a view a lesson asks to open: the words of its button.
fn look_key(look: Look) -> &'static str {
    match look {
        Look::Screen => "look.screen",
        Look::Risk => "look.risk",
        Look::Rfqs => "look.rfqs",
        Look::Orders => "look.orders",
        Look::Glossary => "look.glossary",
        Look::Auction => "look.auction",
        Look::Messages => "look.messages",
        Look::Brokers => "look.brokers",
        Look::Debrief => "look.debrief",
    }
}

pub fn guide(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    ScrollArea::vertical()
        .id_salt("guide")
        .auto_shrink(false)
        .show(ui, |ui| {
            lesson(ui, v, pane);
            ui.separator();
            list(ui, v, pane);
            ui.separator();
            goals(ui, v);
            ui.separator();
            glossary(ui, v, pane);
        });
}

fn title(ui: &mut Ui, v: &Viewer<'_>, key: &str) {
    let text = RichText::new(v.session.tutor().ui(key)).strong();
    ui.label(text.color(palette(ui).dim));
}

/// The current lesson and its step.
fn lesson(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let pal = palette(ui);
    let tutor = v.session.tutor();
    let word = |key: &str| tutor.ui(key);
    title(ui, v, "lesson.title");
    let current = tutor.guide().lesson().zip(tutor.guide().step());
    let mut begin = None;
    let mut done = None;
    let Some((l, step)) = current else {
        ui.label(word("lesson.none"));
        said(ui, v);
        return;
    };
    let heading = format!("{}{}", tutor.content().lesson(l).title, mark(v, l));
    ui.label(RichText::new(heading).strong().color(pal.strong));
    let terms = tutor.content().lesson_terms(l);
    let terms: Vec<&str> = terms.iter().map(|e| &*e.term).collect();
    let words = format!("{} {}", word("lesson.words"), terms.join(", "));
    ui.label(RichText::new(words).color(pal.dim));
    said(ui, v);
    let at = l.steps.iter().position(|s| s.id == step.id).unwrap_or(0);
    let count = word("lesson.step")
        .replace("{n}", &(at + 1).to_string())
        .replace("{total}", &l.steps.len().to_string());
    ui.label(RichText::new(count).color(pal.alert).strong());
    let (text, hint) = v.session.with_tutor(|t, view| {
        let vars = t.vars(view);
        let hint = t.hinted().then(|| t.content().hint(step.text_key, &vars));
        (t.content().step_text(step.text_key, &vars), hint)
    });
    ui.label(RichText::new(text).color(pal.text));
    if let Some(hint) = hint {
        let hint = format!("{} {hint}", v.session.tutor().ui("lesson.hint"));
        ui.label(RichText::new(hint).color(pal.mine));
    }
    ui.horizontal_wrapped(|ui| {
        let tutor = v.session.tutor();
        // Of this step: a press on the one before does not answer this one.
        let id = pane.with(("step", l.id, step.id));
        let button = |ui: &mut Ui, key: &str| {
            held(ui, id.with(key), |ui| ui.button(tutor.ui(key)).clicked())
        };
        match step.waits_for {
            Waits::Read if button(ui, "lesson.next") => done = Some(Done::Read),
            Waits::Look(look) if button(ui, look_key(look)) => begin = Some(look),
            _ => {}
        }
        if button(ui, "lesson.skip") {
            done = Some(Done::Skip);
        }
        if button(ui, "lesson.leave") {
            done = Some(Done::Leave);
        }
    });
    v.wanted.look = v.wanted.look.or(begin);
    match done {
        Some(Done::Read) => v.session.with_tutor(|t, view| t.read(view)),
        Some(Done::Skip) => v.session.with_tutor(|t, view| t.skip(view)),
        Some(Done::Leave) => v.session.with_tutor(|t, _| t.leave()),
        None => {}
    }
}

enum Done {
    Read,
    Skip,
    Leave,
}

/// What the lesson said last.
fn said(ui: &mut Ui, v: &Viewer<'_>) {
    for line in v.session.tutor().said() {
        ui.label(RichText::new(line).color(palette(ui).dim));
    }
}

/// After the title of a lesson on what is off in this session.
fn mark(v: &Viewer<'_>, l: &Lesson) -> String {
    let tutor = v.session.tutor();
    if l.brokers && !tutor.guide().day().brokers {
        format!(" ({})", tutor.ui("lesson.brokers"))
    } else {
        String::new()
    }
}

fn list(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let pal = palette(ui);
    title(ui, v, "lesson.list");
    let mut begin = None;
    for l in LESSONS {
        let tutor = v.session.tutor();
        let text = tutor.content().lesson(l);
        let done = tutor.guide().is_done(l.id);
        ui.horizontal_wrapped(|ui| {
            let word = tutor.ui(if done { "lesson.again" } else { "lesson.begin" });
            let label = format!("{word} {}", text.title);
            let id = pane.with(("lesson", l.id));
            if held(ui, id, |ui| labelled_button(ui, &word, &label)) {
                begin = Some(l);
            }
            // A mark, not only a colour.
            let name = format!(
                "{}{}{}",
                if done { "x " } else { "" },
                text.title,
                mark(v, l)
            );
            ui.label(RichText::new(name).strong().color(pal.text));
            ui.label(RichText::new(&text.about).color(pal.dim));
        });
    }
    if let Some(l) = begin {
        v.session.with_tutor(|t, view| t.begin(l, view));
    }
}

fn goals(ui: &mut Ui, v: &mut Viewer<'_>) {
    let pal = palette(ui);
    title(ui, v, "goals.title");
    let review = v.session.with_tutor(|t, view| t.review(view));
    let tutor = v.session.tutor();
    let c = tutor.content();
    for g in &review.goals {
        let say = |key: &str| c.say(&format!("{}.{key}", g.id), &g.vars);
        let points = tutor
            .ui("goals.points")
            .replace("{points}", &infl_guide::content::amount(g.points))
            .replace("{max}", &infl_guide::content::amount(g.max));
        ui.label(RichText::new(format!("{} : {points}", say("nom"))).strong());
        ui.label(RichText::new(say("but")).color(pal.dim));
        ui.label(say("chiffres"));
        for (key, line, colour) in [
            ("goals.well", g.well, pal.up),
            ("goals.try", g.try_next, pal.alert),
        ] {
            if let Some(line) = line {
                let text = format!("{} {}", tutor.ui(key), c.say(line, &g.vars));
                ui.label(RichText::new(text).color(colour));
            }
        }
        ui.add_space(4.0);
    }
    let last = match review.score {
        Some(score) => {
            let score = infl_guide::content::amount(score);
            tutor.ui("goals.score").replace("{score}", &score)
        }
        None => tutor.ui("goals.later"),
    };
    ui.label(RichText::new(last).strong());
}

fn glossary(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let pal = palette(ui);
    title(ui, v, "glossary.title");
    let label = v.session.tutor().ui("glossary.find");
    // Of this panel, not saved with the layout.
    let id = pane.with("glossary");
    let mut query: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let field = TextEdit::singleline(&mut query)
        .id(id.with("field"))
        .hint_text(&label);
    let r = ui.add(field);
    v.typing.track(&r);
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_label(label.as_str()));
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, query.clone()));
        v.session
            .with_tutor(|t, view| t.looked(Look::Glossary, view));
    }
    let tutor = v.session.tutor();
    let found = tutor.content().search(&query);
    if found.is_empty() {
        let text = tutor.ui("glossary.none").replace("{query}", query.trim());
        ui.label(RichText::new(text).color(pal.dim));
    }
    for e in found {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&e.term).strong().color(pal.strong));
            ui.label(RichText::new(&e.text).color(pal.text));
        });
    }
}
