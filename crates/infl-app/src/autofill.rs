//! Completion of the command bar: what the player may type next, from the grammar of the
//! commands and what the screen shows. It only proposes text; the line is sent as typed.

use infl_core::{Bp8, DEFAULT_CLIP_MM, DEFAULT_FLY_MM, Side};

/// One proposal: accepting it replaces the line with `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// The whole line once accepted, ending with a space so the next word can follow.
    pub insert: String,
    /// The word proposed, as listed.
    pub label: String,
    /// What it is, on the right of the list.
    pub detail: Option<String>,
}

/// What a line is, for the commands that take only some.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Outright,
    Spread,
    Fly,
    /// An FR line: traded on its own book, outside the broker auctions.
    Other,
    /// A linker's screen or its breakeven's: as an FR line, but one side at a time.
    Bond,
}

/// A tradable line of the session, with the others' best bid and offer when there are both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub kind: Kind,
    pub touch: Option<(Bp8, Bp8)>,
}

/// An RFQ open to the player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rfq {
    pub id: u64,
    pub instr: String,
    pub client: String,
    /// The player's side.
    pub side: Side,
    /// The side of the screen it is quoted at: the offer when the client buys, the bid when
    /// it sells.
    pub px: Option<Bp8>,
}

/// What the screen shows, built each frame from the session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub lines: Vec<Line>,
    pub rfqs: Vec<Rfq>,
}

/// What a word of a command is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// Any tradable line.
    Line,
    /// An outright only.
    Outright,
    /// A price on the side of the line before it.
    Px(Side),
    /// `bid/offer` of the line before it.
    TwoWay,
    /// A size in EUR mm, the default clip of the line before it.
    Size,
    /// An open RFQ; under `q` its screen price follows.
    Rfq,
    /// The screen price of the RFQ before it.
    RfqPx,
    Word(&'static [&'static str]),
    /// A number the screen shows elsewhere (platform, check, show): not proposed.
    Id,
}

use Slot::*;

/// A command: its verbs (the first is proposed, the others are read), what it is, its words.
/// No verb: a line first, the two-way price.
struct Template {
    verbs: &'static [&'static str],
    what: &'static str,
    slots: &'static [Slot],
}

const fn t(verbs: &'static [&'static str], what: &'static str, slots: &'static [Slot]) -> Template {
    Template { verbs, what, slots }
}

/// In the order they are proposed: trading first, the commonest first. The grammar is
/// `infl_core::Command`'s parser and `command_bar::route`.
const TEMPLATES: &[Template] = &[
    t(&["q", "quote"], "quote an RFQ", &[Rfq, RfqPx]),
    t(&["pass"], "pass an RFQ", &[Rfq]),
    t(&["lift", "mine"], "buy at the offer", &[Line, Size]),
    t(&["hit", "yours"], "sell at the bid", &[Line, Size]),
    t(&["bid", "b"], "post a bid", &[Line, Px(Side::Buy), Size]),
    t(
        &["offer", "o"],
        "post an offer",
        &[Line, Px(Side::Sell), Size],
    ),
    t(&["cxl", "cancel"], "cancel your orders", &[Word(&["all"])]),
    t(&["ask"], "ask a broker for colour", &[Outright]),
    t(&["more"], "work-up: more size", &[Size]),
    t(&["no"], "work-up: no more", &[]),
    t(&["in"], "work-up: in", &[]),
    t(
        &["int"],
        "auction interest",
        &[Outright, Word(&["buy", "sell"]), Size],
    ),
    t(&["pull"], "pull an interest", &[Outright]),
    t(&["join"], "join a platform", &[Id]),
    t(&["decline"], "decline a platform", &[Id]),
    t(&["leave"], "leave a platform", &[Id]),
    t(
        &["axe"],
        "post an axe",
        &[Outright, Word(&["buy", "sell"]), Size],
    ),
    t(&["deal"], "deal a broker's check", &[Id]),
    t(&["repeat"], "repeat a broker's check", &[Id]),
    t(&["withdraw"], "withdraw a price from a broker", &[Id]),
    t(&["private"], "keep a price private", &[Id]),
    t(&["spin"], "brokers repeat on your price", &[Id]),
    t(&["pause", "p"], "pause", &[]),
    t(&["go", "resume", "play"], "resume", &[]),
    t(&["x10"], "pace x10 (x1..x60)", &[]),
    t(&["ack"], "acknowledge the head of desk", &[]),
    t(&["mute"], "mute the voice", &[]),
    t(&["unmute"], "unmute the voice", &[]),
    t(&["voice"], "voice language", &[Word(&["fr", "en"])]),
    t(&["help"], "the commands", &[]),
    t(&["debrief"], "after the close", &[]),
    t(&["desk"], "back to the desk", &[]),
    t(&[], "two-way price", &[Line, TwoWay, Size]),
];

/// The proposals for `line` as typed, in order: the word being typed (or the next one after
/// a space) completed, from the command's template and the screen.
pub fn complete(line: &str, ctx: &Context) -> Vec<Completion> {
    let (words, start, typed) = split(line);
    let head = &line[..start];
    let mut out = Vec::new();
    let mut push = |word: String, detail: Option<String>| {
        if word.to_lowercase().starts_with(&typed.to_lowercase()) {
            out.push(Completion {
                insert: format!("{head}{word} "),
                label: word,
                detail,
            });
        }
    };
    if words.is_empty() {
        if typed.is_empty() {
            return Vec::new();
        }
        for tpl in TEMPLATES.iter().filter(|t| !t.verbs.is_empty()) {
            if !(tpl.slots.is_empty() && tpl.verbs[0].eq_ignore_ascii_case(typed)) {
                push(tpl.verbs[0].to_string(), Some(tpl.what.to_string()));
            }
        }
        // A line first is a two-way price, which a bond does not take.
        for l in ctx.lines.iter().filter(|l| l.kind != Kind::Bond) {
            push(l.name.clone(), Some(touch_text(l)));
        }
        return out;
    }
    let Some((tpl, i)) = position(&words, ctx) else {
        return out;
    };
    let line_word = || {
        let at = tpl
            .slots
            .iter()
            .position(|s| matches!(s, Line | Outright))?;
        let name = words.get(at + usize::from(!tpl.verbs.is_empty()))?;
        ctx.lines.iter().find(|l| l.name.eq_ignore_ascii_case(name))
    };
    match tpl.slots[i] {
        Line | Outright => {
            let outright = tpl.slots[i] == Outright;
            for l in ctx
                .lines
                .iter()
                .filter(|l| !outright || l.kind == Kind::Outright)
            {
                push(l.name.clone(), Some(touch_text(l)));
            }
        }
        Px(side) => {
            if let Some((b, o)) = line_word().and_then(|l| l.touch) {
                let (px, what) = match side {
                    Side::Buy => (b, "the bid"),
                    Side::Sell => (o, "the offer"),
                };
                push(px.to_string(), Some(format!("{what} on screen")));
            }
        }
        TwoWay => {
            if let Some((b, o)) = line_word().and_then(|l| l.touch) {
                push(format!("{b}/{o}"), Some("the screen".into()));
            }
        }
        Size => {
            let mm = match line_word().map(|l| l.kind) {
                Some(Kind::Fly) => DEFAULT_FLY_MM,
                _ => DEFAULT_CLIP_MM,
            };
            push(mm.to_string(), Some("EUR mm".into()));
        }
        Rfq => {
            let then_px = tpl.slots.get(i + 1) == Some(&RfqPx);
            for r in &ctx.rfqs {
                let word = match (then_px, r.px) {
                    (true, Some(px)) => format!("{} {px}", r.id),
                    _ => r.id.to_string(),
                };
                push(word, Some(rfq_text(r)));
            }
        }
        RfqPx => {
            let id = words
                .get(i)
                .and_then(|w| w.trim_start_matches('#').parse::<u64>().ok());
            let rfq = ctx.rfqs.iter().find(|r| Some(r.id) == id);
            if let Some((r, px)) = rfq.and_then(|r| Some((r, r.px?))) {
                push(px.to_string(), Some(rfq_text(r)));
            }
        }
        Word(choices) => {
            for c in choices {
                push(c.to_string(), None);
            }
        }
        Id => {}
    }
    // The last word typed in full: the command is whole, no list in the way of Escape or Enter.
    if i + 1 == tpl.slots.len() {
        out.retain(|c| !c.label.eq_ignore_ascii_case(typed));
    }
    out
}

/// The words before the one being typed, where that one starts, and what of it is typed.
fn split(line: &str) -> (Vec<&str>, usize, &str) {
    let start = line
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    (
        line[..start].split_whitespace().collect(),
        start,
        &line[start..],
    )
}

/// The template of a line begun with `words`, and the slot of the next word.
fn position(words: &[&str], ctx: &Context) -> Option<(&'static Template, usize)> {
    let verb = words.first()?.to_lowercase();
    let two_way = |l: &&Line| l.kind != Kind::Bond && l.name.eq_ignore_ascii_case(&verb);
    let a_line = ctx.lines.iter().any(|l| two_way(&l));
    let tpl = TEMPLATES
        .iter()
        .find(|t| t.verbs.contains(&verb.as_str()) || a_line && t.verbs.is_empty())?;
    let i = words.len() - usize::from(!tpl.verbs.is_empty());
    (i < tpl.slots.len()).then_some((tpl, i))
}

fn touch_text(l: &Line) -> String {
    match l.touch {
        Some((b, o)) => format!("{b} / {o}"),
        None => "no price".into(),
    }
}

fn rfq_text(r: &Rfq) -> String {
    let client = match r.side {
        Side::Buy => "sells",
        Side::Sell => "buys",
    };
    format!("{} {client} {}", r.client, r.instr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_bar::{Routed, route};

    fn line(name: &str, kind: Kind, b: i64, o: i64) -> Line {
        Line {
            name: name.into(),
            kind,
            touch: Some((Bp8(b), Bp8(o))),
        }
    }

    /// The ten years at 244.875 / 245.125, spreads and a fly, one negative, the RFQ 12 on
    /// the ten years where the client buys.
    fn ctx() -> Context {
        let o = Kind::Outright;
        Context {
            lines: vec![
                line("2y", o, 1_600, 1_604),
                line("5y", o, 1_800, 1_804),
                line("10y", o, 1_959, 1_961),
                line("12y", o, 1_990, 1_993),
                line("15y", o, 2_020, 2_024),
                line("30y", o, 2_100, 2_108),
                line("2s5s", Kind::Spread, -10, -6),
                line("5s10s", Kind::Spread, 68, 72),
                line("10s30s", Kind::Spread, 140, 146),
                line("5s10s30s", Kind::Fly, -20, -12),
            ],
            rfqs: vec![Rfq {
                id: 12,
                instr: "10y".into(),
                client: "Pension".into(),
                side: Side::Sell,
                px: Some(Bp8(1_961)),
            }],
        }
    }

    fn labels(line: &str) -> Vec<String> {
        complete(line, &ctx())
            .into_iter()
            .map(|c| c.label)
            .collect()
    }

    #[test]
    fn the_verb_is_completed() {
        let c = complete("li", &ctx());
        assert_eq!(c[0].insert, "lift ");
        assert_eq!(labels("l"), ["lift", "leave"]);
        assert_eq!(labels("P"), ["pass", "pull", "private", "pause"]);
        assert!(complete("", &ctx()).is_empty());
        assert_eq!(labels("lift"), ["lift"], "Tab gives the space");
        assert!(labels("pause").is_empty(), "a whole command");
        assert!(labels("lift 10y 25").is_empty());
    }

    #[test]
    fn the_instrument_is_completed_from_the_session() {
        assert_eq!(labels("lift 1"), ["10y", "12y", "15y", "10s30s"]);
        assert_eq!(labels("ask 1"), ["10y", "12y", "15y"], "outrights only");
        assert_eq!(complete("lift 1", &ctx())[0].insert, "lift 10y ");
        // A line typed first is a two-way price.
        assert_eq!(labels("5s"), ["5s10s", "5s10s30s"]);
        assert_eq!(labels("5s10s"), ["5s10s", "5s10s30s"]);
    }

    #[test]
    fn prices_come_from_the_screen() {
        assert_eq!(labels("bid 10y "), ["244.875"]);
        assert_eq!(labels("offer 10y "), ["245.125"]);
        assert_eq!(labels("bid 2s5s "), ["-1.250"]);
        assert_eq!(labels("10y "), ["244.875/245.125"]);
        assert_eq!(labels("10y 244.875/245.125 "), ["25"]);
        assert_eq!(labels("lift 5s10s30s "), ["20"], "a fly's default size");
        let no_touch = Context {
            lines: vec![Line {
                name: "20y".into(),
                kind: Kind::Outright,
                touch: None,
            }],
            rfqs: vec![],
        };
        assert!(complete("bid 20y ", &no_touch).is_empty());
    }

    #[test]
    fn an_rfq_is_proposed_with_its_screen_price() {
        let c = complete("q ", &ctx());
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].insert, "q 12 245.125 ");
        assert_eq!(c[0].detail.as_deref(), Some("Pension buys 10y"));
        assert_eq!(labels("q 12 "), ["245.125"]);
        assert_eq!(labels("pass "), ["12"]);
        assert!(labels("q 7 ").is_empty(), "not an open RFQ");
    }

    #[test]
    fn nothing_past_the_end_of_a_command() {
        assert!(labels("lift 10y 25 ").is_empty());
        assert!(labels("pause ").is_empty());
        assert!(labels("join ").is_empty(), "ids are not guessed");
        assert!(labels("lfit 1").is_empty(), "not a command");
    }

    /// Takes the first proposal until there is none, with an example for the words that are
    /// not proposed.
    fn finish(mut line: String, ctx: &Context) -> String {
        for _ in 0..8 {
            match complete(&line, ctx).first() {
                Some(c) => line.clone_from(&c.insert),
                None => {
                    let (words, _, typed) = split(&line);
                    match position(&words, ctx) {
                        Some((tpl, i)) if typed.is_empty() && tpl.slots[i] == Id => {
                            line.push_str("1 ");
                        }
                        _ => break,
                    }
                }
            }
        }
        line
    }

    // Every proposal, for every prefix of every command, completed to the end of its template,
    // is a line the bar accepts.
    #[test]
    fn every_completion_parses() {
        let ctx = ctx();
        let mut seeds: Vec<String> = TEMPLATES
            .iter()
            .flat_map(|t| t.verbs.first())
            .map(|v| v.to_string())
            .chain(ctx.lines.iter().map(|l| l.name.clone()))
            .collect();
        seeds.extend(["B 10y ", "quote ", "Lift 10S30S "].map(String::from));
        let mut lines = Vec::new();
        for seed in &seeds {
            let full = finish(seed.clone(), &ctx);
            let cut: Vec<usize> = full.char_indices().map(|(i, _)| i).skip(1).collect();
            lines.extend(cut.into_iter().map(|i| full[..i].to_string()));
        }
        let mut checked = 0;
        for prefix in &lines {
            for c in complete(prefix, &ctx) {
                let full = finish(c.insert.clone(), &ctx);
                match route(&full) {
                    Ok(Routed::Empty) | Err(_) => {
                        panic!("`{prefix}` → `{full}`: {:?}", route(&full))
                    }
                    Ok(_) => checked += 1,
                }
            }
        }
        assert!(checked > 300, "{checked}");
    }
}
