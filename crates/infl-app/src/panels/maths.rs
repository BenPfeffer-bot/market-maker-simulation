//! Mathematics of the curve: lessons with the market's numbers, a calculator, and exercises
//! checked by the machine.
//!
//! It reads the market through the tutor, and counts in [`MathsPrefs`]; it gives no command.

use std::sync::LazyLock;

use egui::{Id, Key, RichText, ScrollArea, TextEdit, Ui};
use infl_guide::maths::{
    Answer, Exercise, Implied, MASTERED, MathsText, Numbers, Theme, calculate,
};
use infl_implied::{Chain, Product};

use super::{Viewer, held};
use crate::menu::labelled_button;
use crate::prefs::palette;

static TEXT: LazyLock<MathsText> = LazyLock::new(MathsText::french);

/// Where a lesson asked for from elsewhere waits for the panel to show it.
const OPEN_AT: &str = "maths open at";

/// Shows the lesson on `theme` the next time the panel is drawn: a step of the tutorial links
/// to it.
pub fn open_at(ctx: &egui::Context, theme: Theme) {
    ctx.data_mut(|d| d.insert_temp(Id::unique(OPEN_AT), theme));
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Lessons,
    Calculator,
    Exercises,
}

/// What the panel is at; its own, not saved with the layout.
#[derive(Clone, Debug, Default)]
struct View {
    tab: Tab,
    /// Into [`Theme::ALL`].
    theme: usize,
    step: usize,
    first: String,
    second: String,
    exercise: Trial,
}

/// The exercise in progress.
#[derive(Clone, Debug, Default)]
struct Trial {
    theme: usize,
    /// The number drawn, or the next one to be answered.
    number: Option<u32>,
    typed: String,
    hint: bool,
    solution: bool,
    /// Answered once, so counted.
    counted: bool,
    said: Said,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Said {
    #[default]
    Nothing,
    Right,
    RightLater,
    Wrong,
    Unreadable,
}

pub fn maths(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let id = pane.with("maths");
    let mut view: View = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let asked = ui.data_mut(|d| {
        let at = Id::unique(OPEN_AT);
        let theme = d.get_temp::<Theme>(at);
        d.remove::<Theme>(at);
        theme
    });
    if let Some(theme) = asked {
        view.tab = Tab::Lessons;
        view.theme = Theme::ALL.iter().position(|t| *t == theme).unwrap_or(0);
        view.step = 0;
    }
    ui.horizontal_wrapped(|ui| {
        for (tab, key) in [
            (Tab::Lessons, "maths.lessons"),
            (Tab::Calculator, "maths.calculator"),
            (Tab::Exercises, "maths.exercises"),
        ] {
            let word = v.session.tutor().ui(key);
            let on = view.tab == tab;
            if held(ui, id.with(key), |ui| ui.selectable_label(on, word)).clicked() {
                view.tab = tab;
            }
        }
    });
    ui.separator();
    ScrollArea::vertical()
        .id_salt(id.with("scroll"))
        .auto_shrink(false)
        .show(ui, |ui| match view.tab {
            Tab::Lessons => lessons(ui, v, &mut view, id),
            Tab::Calculator => calculator(ui, v, &mut view, id),
            Tab::Exercises => exercises(ui, v, &mut view, id),
        });
    ui.data_mut(|d| d.insert_temp(id, view));
}

fn word(v: &Viewer<'_>, key: &str) -> String {
    v.session.tutor().ui(key)
}

/// The themes as buttons, `name` each, with a mark on those mastered, under the title of their
/// part. They do not move, so nothing holds them: they wrap with the width.
fn themes(
    ui: &mut Ui,
    v: &Viewer<'_>,
    chosen: usize,
    name: impl Fn(Theme) -> String,
) -> Option<usize> {
    let mut picked = None;
    for (part, title) in &TEXT.parts {
        ui.label(RichText::new(title).strong().color(palette(ui).dim));
        ui.horizontal_wrapped(|ui| {
            let mine = Theme::ALL.into_iter().enumerate();
            for (i, theme) in mine.filter(|(_, t)| t.part() == part) {
                let label = name(theme);
                let mark = if v.maths.mastered(theme) { "x " } else { "" };
                let r = ui.selectable_label(i == chosen, format!("{mark}{label}"));
                ui.ctx()
                    .accesskit_node_builder(r.id, |node| node.set_label(label.as_str()));
                if r.clicked() {
                    picked = Some(i);
                }
            }
        });
    }
    picked
}

fn lessons(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut View, id: Id) {
    let pal = palette(ui);
    let numbers = v.session.with_tutor(|_, desk| Numbers::of(desk));
    if !numbers.live() {
        ui.label(RichText::new(word(v, "maths.example")).color(pal.alert));
    }
    let name = |t: Theme| TEXT.lesson(t).short.clone();
    if let Some(i) = themes(ui, v, view.theme, name) {
        (view.theme, view.step) = (i, 0);
    }
    ui.separator();
    // A line a reader can follow, as wide as the coach's text at most.
    let width = ui.available_width().min(pal.size(760.0));
    ui.vertical(|ui| {
        ui.set_max_width(width);
        lesson(ui, v, view, id, &numbers);
    });
}

fn lesson(ui: &mut Ui, v: &Viewer<'_>, view: &mut View, id: Id, numbers: &Numbers) {
    let pal = palette(ui);
    let theme = Theme::ALL[view.theme];
    let lesson = TEXT.lesson(theme);
    let steps = TEXT.lesson_steps(theme, numbers);
    view.step = view.step.min(steps.len() - 1);
    ui.label(RichText::new(&lesson.title).strong().color(pal.strong));
    ui.label(RichText::new(&lesson.about).color(pal.dim));
    let count = word(v, "maths.step")
        .replace("{n}", &(view.step + 1).to_string())
        .replace("{total}", &steps.len().to_string());
    ui.label(RichText::new(count).color(pal.alert).strong());
    ui.label(RichText::new(&steps[view.step]).color(pal.text));
    ui.horizontal_wrapped(|ui| {
        let button = |ui: &mut Ui, key: &str| {
            let text = word(v, key);
            held(ui, id.with(("step", key)), |ui| {
                labelled_button(ui, &text, &text)
            })
        };
        if view.step > 0 && button(ui, "maths.previous") {
            view.step -= 1;
        }
        if view.step + 1 < steps.len() && button(ui, "maths.next") {
            view.step += 1;
        }
    });
}

fn field(ui: &mut Ui, v: &mut Viewer<'_>, id: Id, label: &str, text: &mut String) -> bool {
    let shown = word(v, label);
    ui.horizontal(|ui| {
        ui.label(RichText::new(&shown).color(palette(ui).dim));
        let edit = TextEdit::singleline(text)
            .id(id.with((label, "field")))
            .hint_text(&shown);
        let r = ui.add(edit);
        v.typing.track(&r);
        ui.ctx()
            .accesskit_node_builder(r.id, |node| node.set_label(shown.as_str()));
        r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    })
    .inner
}

fn calculator(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut View, id: Id) {
    let pal = palette(ui);
    ui.label(RichText::new(word(v, "maths.calc_about")).color(pal.dim));
    field(ui, v, id, "maths.first", &mut view.first);
    field(ui, v, id, "maths.second", &mut view.second);
    if view.first.trim().is_empty() || view.second.trim().is_empty() {
        return;
    }
    ui.separator();
    match calculate(&view.first, &view.second) {
        Err(e) => {
            ui.label(RichText::new(e).color(pal.bad));
        }
        Ok(found) if found.is_empty() => {
            ui.label(RichText::new(word(v, "maths.calc_none")).color(pal.dim));
        }
        Ok(found) => {
            for line in found {
                implied(ui, v, &line);
            }
        }
    }
}

fn implied(ui: &mut Ui, v: &Viewer<'_>, line: &Implied) {
    let pal = palette(ui);
    ui.label(
        RichText::new(line.product.to_string())
            .strong()
            .color(pal.strong),
    );
    for (chain, side) in [(&line.bid, "maths.bid"), (&line.offer, "maths.offer")] {
        let name = word(v, side);
        let text = match chain {
            None => word(v, "maths.no_side").replace("{side}", &name),
            Some(c) => format!("{name} {:.3} : {}", c.bp, steps(v, c)),
        };
        ui.label(RichText::new(text).color(if chain.is_some() { pal.text } else { pal.dim }));
    }
    ui.add_space(4.0);
}

/// What a chain does: `vends 10s30s à 13.000, vends 10y à 210.000`.
fn steps(v: &Viewer<'_>, chain: &Chain) -> String {
    let mut parts = Vec::new();
    for l in &chain.links {
        let does = match l.side {
            infl_core::Side::Buy => word(v, "maths.buys"),
            infl_core::Side::Sell => word(v, "maths.sells"),
        };
        let product: Product = l.product;
        let weight = if (l.weight - 1.0).abs() > 1e-6 {
            format!(" ({:.2} ×)", l.weight)
        } else {
            String::new()
        };
        parts.push(format!(
            "{does} {product} {} {:.3}{weight}",
            word(v, "maths.at"),
            l.bp
        ));
    }
    parts.join(", ")
}

fn exercises(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut View, id: Id) {
    let pal = palette(ui);
    let name = |t: Theme| TEXT.lesson(t).short.clone();
    let picked = themes(ui, v, view.exercise.theme, name);
    if let Some(theme) = picked.filter(|i| *i != view.exercise.theme) {
        view.exercise = Trial {
            theme,
            ..Trial::default()
        };
    }
    ui.separator();
    let theme = Theme::ALL[view.exercise.theme];
    let n = *view
        .exercise
        .number
        .get_or_insert_with(|| v.maths.score(theme).seen);
    let e = Exercise::draw(theme, v.maths.seed, n, &TEXT);
    let score = v.maths.score(theme);
    let line = word(v, "maths.score")
        .replace("{right}", &score.right.to_string())
        .replace("{seen}", &score.seen.to_string())
        .replace("{run}", &score.run.to_string())
        .replace("{goal}", &MASTERED.to_string());
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(line).color(pal.dim));
        if score.mastered {
            let text = word(v, "maths.mastered");
            ui.label(RichText::new(text).strong().color(pal.up));
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new(&e.question).strong().color(pal.strong));
    answer(ui, v, view, id, theme, &e);
    let t = &mut view.exercise;
    ui.horizontal_wrapped(|ui| {
        let button = |ui: &mut Ui, key: &str| {
            let text = word(v, key);
            held(ui, id.with(("trial", key, n)), |ui| {
                labelled_button(ui, &text, &text)
            })
        };
        if button(ui, "maths.hint") {
            t.hint = true;
        }
        if button(ui, "maths.solution") {
            t.solution = true;
        }
        if t.counted && button(ui, "maths.next_exercise") {
            *t = Trial {
                theme: t.theme,
                ..Trial::default()
            };
        }
    });
    let t = &view.exercise;
    if t.number != Some(n) {
        return;
    }
    let shown = match t.said {
        Said::Nothing => None,
        Said::Right => Some(("maths.right", pal.up)),
        Said::RightLater => Some(("maths.right_later", pal.alert)),
        Said::Wrong => Some(("maths.wrong", pal.bad)),
        Said::Unreadable => Some(("maths.unreadable", pal.bad)),
    };
    if let Some((key, colour)) = shown {
        ui.label(RichText::new(word(v, key)).strong().color(colour));
    }
    for (on, key, text) in [
        (t.hint, "maths.hint_is", &e.hint),
        (t.solution, "maths.solution_is", &e.solution),
    ] {
        if on {
            let text = format!("{} {text}", word(v, key));
            ui.label(RichText::new(text).color(pal.text));
        }
    }
}

/// The field or the buttons of the answer.
fn answer(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut View, id: Id, theme: Theme, e: &Exercise) {
    let n = view.exercise.number;
    let typed = match &e.answer {
        Answer::Choice { options, .. } => {
            let mut chosen = None;
            ui.horizontal_wrapped(|ui| {
                for option in options {
                    let held_id = id.with(("option", option.as_str(), n));
                    if held(ui, held_id, |ui| labelled_button(ui, option, option)) {
                        chosen = Some(option.clone());
                    }
                }
            });
            chosen
        }
        Answer::Number { unit, .. } => {
            let t = &mut view.exercise;
            ui.horizontal(|ui| {
                let entered = field(ui, v, id, "maths.answer", &mut t.typed);
                ui.label(RichText::new(*unit).color(palette(ui).dim));
                let text = word(v, "maths.check");
                let go = held(ui, id.with(("check", n)), |ui| {
                    labelled_button(ui, &text, &text)
                });
                (entered || go).then(|| t.typed.clone())
            })
            .inner
        }
    };
    if let Some(typed) = typed {
        judge(v, &mut view.exercise, theme, e, &typed);
    }
}

/// Says whether the answer is right, and counts it the first time.
fn judge(v: &mut Viewer<'_>, t: &mut Trial, theme: Theme, e: &Exercise, typed: &str) {
    let done = matches!(t.said, Said::Right | Said::RightLater);
    let Some(right) = e.check(typed) else {
        if !done {
            t.said = Said::Unreadable;
        }
        return;
    };
    if done {
        return;
    }
    let first = !t.counted;
    let helped = t.hint || t.solution;
    if first {
        v.maths.record(theme, right, helped);
        t.counted = true;
    }
    t.said = match (right, first && !helped) {
        (true, true) => Said::Right,
        (true, false) => Said::RightLater,
        (false, _) => Said::Wrong,
    };
    if !right {
        t.hint = true;
    }
}
