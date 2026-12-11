//! `infl-cli debrief`: attribution, markouts and reveal of a journaled session.

use std::fmt::Write as _;
use std::io::{ErrorKind, Write as _};
use std::path::Path;

use infl_core::{Bp8, CheckEnd, Party, Side};
use infl_risk::{BUCKETS, HORIZONS, PnlSplit, TradeRole};
use infl_scenario::Scenario;
use infl_sim::debrief::{
    BrokerLine, CompositeRow, Debrief, FlowOutcome, FlowRow, LimitsReport, MOVES_TITLE, Markouts,
    Product, TradeLine, humanise, limit_name,
};
use infl_sim::{Inputs, diverged, player_commands};

use crate::{AnyResult, eur};

/// Above the index prints against the opening curve.
const PRINTS_TITLE: &str =
    "PRICED AT THE OPEN VS THE PRINTS: the breakeven is a price, not a forecast";

/// Largest gap between a sum of components and the PnL, EUR.
const SUM_TOLERANCE: f64 = 1e-6;

/// Which flows to show.
pub struct View {
    pub informed: bool,
    /// At most this many, in time order.
    pub flows: Option<usize>,
    /// The auction interests that never traded too.
    pub all_auctions: bool,
    /// The prices that the others gave to brokers too.
    pub all_brokers: bool,
    /// The two legs under each package.
    pub legs: bool,
}

pub fn debrief(
    path: &Path,
    dir: &Path,
    fixings: &Path,
    fr_fixings: &Path,
    view: &View,
) -> AnyResult<()> {
    let Loaded {
        scenario,
        seed,
        debrief: d,
        banks,
        bot,
    } = load(path, dir, fixings, fr_fixings)?;
    check_sum(&d)?;
    if let Some(bot) = bot {
        print(&format!("played by {bot}\n"))?;
    }
    if let Some(banks) = banks {
        print(&format!("banks: {banks}\n"))?;
    }
    print(&render(&scenario, seed, &d, view))
}

/// A journal re-run, with what its header says of who played.
struct Loaded {
    scenario: Scenario,
    seed: u64,
    debrief: Debrief,
    /// The banks' legend, with named banks.
    banks: Option<String>,
    /// The bot that played (`bot:<strategy>`), if one did.
    bot: Option<String>,
}

/// Re-runs a complete journal; refused unless the re-run is identical to it.
fn load(path: &Path, dir: &Path, fixings: &Path, fr_fixings: &Path) -> AnyResult<Loaded> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let j = infl_journal::read_complete(path).map_err(|e| at(&e))?;
    let end_t = j.trailer.as_ref().ok_or_else(|| at(&"no trailer"))?.end_t;
    let id = &j.header.scenario_id;
    let inputs = Inputs::load_recorded(dir, id, fixings)
        .and_then(|i| i.with_bank(dir, j.header.bank.as_deref()))
        .and_then(|i| i.with_policies(dir, j.header.policies))
        .and_then(|i| i.with_hours(j.header.game.from, j.header.game.to))
        .and_then(|i| i.with_platforms(dir, j.header.platforms))
        .and_then(|i| i.with_frcpi(dir, fr_fixings, j.header.frcpi))
        .and_then(|i| i.with_bonds(dir, fixings, fr_fixings, j.header.bonds))
        .and_then(|i| i.with_nominals(j.header.nominals))
        .and_then(|i| i.with_iotas(j.header.iotas))
        .and_then(|i| i.with_switches(j.header.switches))
        .map(|i| {
            i.with_fixing_swaps(j.header.fixings)
                .with_rolls(j.header.rolls)
        })
        .and_then(|i| i.with_macro(dir, j.header.macro_prints))
        .map_err(|e| at(&e))?;
    let why = diverged(j.header.inputs.as_deref(), inputs.fingerprint());
    let (scenario, seed, sim) = inputs
        .session(Some(j.header.seed), j.header.auctions)
        .map_err(|e| at(&format!("{e}: {why}")))?;
    let sim = sim
        .with_spreads(j.header.spreads)
        .with_flies(j.header.flies)
        .with_brokers(j.header.brokers)
        .with_colour(j.header.colour)
        .with_quotes(j.header.quotes);
    let banks = sim.bank_legend();
    let d = Debrief::run(sim, &player_commands(&j.events), end_t)
        .map_err(|e| at(&format!("the replay diverges from the journal: {e}: {why}")))?;
    d.verify(&j.events)
        .map_err(|e| at(&format!("{e}: {why}")))?;
    // The trailer's end time is not part of the hash.
    if d.recording.end_t != end_t {
        return Err(at(&format!(
            "the replay diverges from the journal: it stops at {}, the journal at {end_t}: {why}",
            d.recording.end_t
        ))
        .into());
    }
    // A bot names itself `bot:<strategy>` (`infl-cli bot`); a player's name is not shown.
    let bot = j.header.game.player.filter(|p| p.starts_with("bot:"));
    Ok(Loaded {
        scenario,
        seed,
        debrief: d,
        banks,
        bot,
    })
}

/// The attribution, and each way of slicing it, must sum to the PnL.
fn check_sum(d: &Debrief) -> Result<(), String> {
    let a = &d.attribution;
    for (name, sum) in [
        ("total", a.total.total()),
        ("by trade", a.by_trade.iter().map(PnlSplit::total).sum()),
        (
            "by instrument",
            a.by_instr.values().map(PnlSplit::total).sum(),
        ),
        ("by group", d.groups.iter().map(|g| g.split.total()).sum()),
    ] {
        let sum: f64 = sum;
        // A NaN fails too.
        if (sum - d.swap_pnl()).abs() <= SUM_TOLERANCE {
            continue;
        }
        return Err(format!(
            "the attribution {name} sums to {sum} EUR, the PnL of the swaps is {}",
            d.swap_pnl()
        ));
    }
    Ok(())
}

/// Writes to stdout; a closed pipe (`| head`) is not an error.
fn print(text: &str) -> AnyResult<()> {
    match std::io::stdout().write_all(text.as_bytes()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

fn render(s: &Scenario, seed: u64, d: &Debrief, view: &View) -> String {
    let mut out = String::new();
    let quotes = d.composite();
    let end = d.recording.end_t;
    let stop = if end < s.session_end {
        format!("{end}, before the close ({})", s.session_end)
    } else {
        format!("{end} (close)")
    };
    line(&mut out, format!("{} — {}  (seed {seed})", s.id, s.title));
    line(&mut out, format!("session stopped at {stop}"));
    // With bonds, the exit PnL is still of the swaps alone (`Sim::player_exit_pnl`).
    let (mut bonds, exit) = match d.bond_pnl {
        Some(b) => (format!(", bonds {}", eur(b)), "swaps only: touch"),
        None => (String::new(), "touch"),
    };
    // The fixings and the rolls are outside the attribution too, as the bonds.
    if let Some(r) = d.rate_pnl {
        bonds += &format!(", fixings and rolls {}", eur(r));
    }
    let exit = if d.rate_pnl.is_some() {
        "swaps only: touch"
    } else {
        exit
    };
    line(
        &mut out,
        format!(
            "{}, PnL {} marked at {}{bonds}, exit PnL {} ({exit}, less own impact)",
            d.counts(),
            eur(d.pnl),
            if quotes.is_empty() {
                "IDB mid"
            } else {
                "COMPOSITE"
            },
            eur(d.exit_pnl)
        ),
    );
    line(&mut out, String::new());

    let total = vec![("total".to_string(), d.attribution.total)];
    table(&mut out, "ATTRIBUTION, EUR", &total);
    line(
        &mut out,
        format!(
            "sum check OK: the components add up to the PnL within {SUM_TOLERANCE:e} EUR. \
             The own impact / market split is approximate."
        ),
    );
    line(&mut out, String::new());
    if !d.prints.is_empty() {
        line(&mut out, PRINTS_TITLE.into());
        for p in &d.prints {
            line(&mut out, p.text());
        }
        line(&mut out, String::new());
    }
    if !d.moves.is_empty() {
        line(&mut out, MOVES_TITLE.into());
        for m in &d.moves {
            line(&mut out, m.text());
        }
        line(&mut out, String::new());
    }
    let by_instr: Vec<_> = d
        .attribution
        .by_instr
        .iter()
        .map(|(i, p)| (i.to_string(), *p))
        .collect();
    table(&mut out, "BY INSTRUMENT", &by_instr);
    let by_group: Vec<_> = d
        .groups
        .iter()
        .map(|g| {
            let informed = if g.informed { " (informed)" } else { "" };
            let mut label = format!("{}{informed}", g.label);
            if g.trades > 0 {
                let _ = write!(label, ", {}x {}mm", g.trades, g.size_mm);
            }
            if g.packages > 0 {
                let (n, s) = (g.packages, plural(g.packages));
                let _ = write!(label, ", {n} package{s} {}mm", g.packages_mm);
            }
            (label, g.split)
        })
        .collect();
    table(&mut out, "BY GROUP", &by_group);

    composite(&mut out, &quotes);
    limits(&mut out, &d.limits);
    trades(&mut out, d, view.legs);
    brokers(&mut out, d, view.all_brokers);
    flows(&mut out, d, view);
    policies(&mut out, d);
    out
}

/// What each bank's trader policy did and why, by bank; nothing without policies.
fn policies(out: &mut String, d: &Debrief) {
    if d.policies.is_empty() {
        return;
    }
    line(out, String::new());
    line(
        out,
        "TRADER POLICIES (hidden during the day): a knob moving into another third of its range, \
         and the features that weighed most"
            .into(),
    );
    let mut banks: Vec<(&str, &str)> = Vec::new();
    for l in &d.policies {
        if !banks.iter().any(|(b, _)| *b == l.bank) {
            banks.push((&l.bank, &l.policy));
        }
    }
    for (bank, policy) in banks {
        let mine: Vec<_> = d.policies.iter().filter(|l| l.bank == bank).collect();
        let n = mine.len();
        line(
            out,
            format!("  {bank} runs {policy}, {n} change{}", plural(n)),
        );
        for l in mine {
            line(out, format!("    {}  {}", l.t, l.text));
        }
    }
}

/// The composite and what the dealers thought, when quotes made the market.
fn composite(out: &mut String, rows: &[CompositeRow]) {
    if rows.is_empty() {
        return;
    }
    line(
        out,
        "COMPOSITE, bp, and the dispersion of the dealers' opinions (hidden during the day)".into(),
    );
    for r in rows {
        line(
            out,
            format!(
                "  {:<5}{:>9.3} -> {:>8.3}   dispersion {:.2}, at most {:.2} at {}",
                r.tenor.to_string(),
                r.open_bp,
                r.close_bp,
                r.dispersion_bp,
                r.most_bp,
                r.most_at
            ),
        );
    }
    line(out, String::new());
}

fn line(out: &mut String, text: String) {
    out.push_str(text.trim_end());
    out.push('\n');
}

fn none(out: &mut String) {
    line(out, "  none".into());
}

type Component = (&'static str, fn(&PnlSplit) -> f64);

/// Columns of a PnL table: they add up to the total.
const COMPONENTS: [Component; 9] = [
    ("client edge", |p| p.client_edge),
    ("b/o earned", |p| p.bid_offer_earned),
    ("b/o paid", |p| p.bid_offer_paid),
    ("spread", |p| p.spread),
    ("auction", |p| p.auction),
    ("own impact", |p| p.own_impact),
    ("market", |p| p.market),
    ("carry", |p| p.carry),
    ("basis", |p| p.basis),
];

/// A PnL table: `title` and the column names, one line per row, a blank line.
fn table(out: &mut String, title: &str, rows: &[(String, PnlSplit)]) {
    let mut head = format!("{title:<44}");
    for c in COMPONENTS.iter().map(|(name, _)| *name).chain(["total"]) {
        let _ = write!(head, "{c:>12}");
    }
    line(out, head);
    for (label, p) in rows {
        let mut row = format!("  {label:<42}");
        let parts = COMPONENTS.iter().map(|(_, get)| get(p));
        for x in parts.chain([p.total()]) {
            let _ = write!(row, " {:>11}", eur(x));
        }
        line(out, row);
    }
    if rows.is_empty() {
        none(out);
    }
    line(out, String::new());
}

fn limits(out: &mut String, r: &LimitsReport) {
    line(
        out,
        format!(
            "{:<32}{:>10}{:>10}{:>11}{:>8}",
            "LIMITS AND HOD", "warnings", "breaches", "min >100%", "worst"
        ),
    );
    for l in &r.limits {
        line(
            out,
            format!(
                "  {:<30}{:>10}{:>10}{:>11.1}{:>7.0}%",
                limit_name(&l.limit),
                l.warnings,
                l.breaches,
                l.minutes_over,
                l.worst * 100.0
            ),
        );
    }
    if r.prints.is_empty() {
        line(out, "  no print before the end of the session".into());
    } else {
        let mut head = format!("  {:<36}", "DV01 held at the prints, EUR/bp");
        for b in BUCKETS {
            let _ = write!(head, "{:>11}", format!("{b}y"));
        }
        line(out, format!("{head}{:>11}", "total"));
        for p in &r.prints {
            let mut row = format!("    {}  {:<24}", p.t, p.label());
            for x in p.buckets.into_iter().chain([p.total()]) {
                let _ = write!(row, "{:>11}", eur(x));
            }
            line(out, row);
        }
    }
    match &r.first_warning {
        None => line(out, "  no warning".into()),
        Some(w) => {
            let (n, s) = (r.hod_messages, plural(r.hod_messages));
            line(out, format!("  head of desk: {n} message{s}"));
            line(
                out,
                format!("  first warning {}: {}", w.t, humanise(&w.text)),
            );
            line(
                out,
                format!(
                    "    PnL {} then, {} from there to the end",
                    eur(w.pnl),
                    eur(w.pnl_since)
                ),
            );
        }
    }
    line(out, String::new());
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn trades(out: &mut String, d: &Debrief, legs: bool) {
    let packages = d.lines.iter().any(|l| l.line.is_package());
    let hint = if packages && !legs {
        "; a package is marked out as its two legs, --legs to see them"
    } else {
        ""
    };
    line(
        out,
        format!("TRADES, markouts from your side in bp (- = past the end of the session){hint}"),
    );
    if d.lines.is_empty() {
        none(out);
        line(out, String::new());
        return;
    }
    let mut head = format!(
        "  {:<8}  {:<4} {:>6} {:>6}  {:<10}  {:<14}  {:<28}",
        "time", "you", "", "size", "price", "how", "behind it"
    );
    for h in HORIZONS {
        let _ = write!(head, "{:>8}", h.label());
    }
    line(out, format!("{head}{:>12}", "Close EUR"));
    for l in &d.lines {
        let how = match l.line.role {
            TradeRole::Rfq => "RFQ",
            TradeRole::IdbAggressive => "IDB aggr.",
            TradeRole::IdbPassive => "IDB passive",
            TradeRole::Auction => "auction",
            TradeRole::SpreadAggressive => "spread aggr.",
            TradeRole::SpreadPassive => "spread passive",
        };
        let behind = match l.flow {
            Some(k) => {
                let f = &d.flows[k].flow;
                let informed = if f.informed { " INFORMED" } else { "" };
                format!("{}{informed}", who(f.agent, &f.archetype))
            }
            None => l.line.counterparty.to_string(),
        };
        let TradeLine {
            t,
            what,
            side,
            px,
            size_mm,
            ..
        } = &l.line;
        let row = trade_row(&t.to_string(), *side, *what, *size_mm, *px);
        let row = format!("{row}  {how:<14}  {behind:<28}");
        marked_out(out, row, &l.markouts_bp, l.markouts_eur[4]);
        if l.line.is_package() && legs {
            for k in &l.line.legs {
                let leg = &d.trades[*k];
                let t = &leg.trade;
                let row = trade_row("leg", t.side, t.instr.into(), t.size_mm, t.px);
                let row = format!("{row}  {:<14}  {:<28}", "", "");
                marked_out(out, row, &leg.markouts_bp, leg.markouts_eur[4]);
            }
        }
    }
    line(out, String::new());
}

/// The prices given to brokers; nothing if there were none.
fn brokers(out: &mut String, d: &Debrief, all: bool) {
    if d.brokers.is_empty() {
        return;
    }
    let n = |f: &dyn Fn(&BrokerLine) -> bool| d.brokers.iter().filter(|l| f(l)).count();
    let checked = n(&|l| l.check.is_some());
    let ended =
        |end: CheckEnd| n(&|l| matches!(l.check, Some(c) if c.end.is_some_and(|(_, e)| e == end)));
    let shown: Vec<&BrokerLine> = d.brokers.iter().filter(|l| all || l.is_players()).collect();
    let hidden = match d.brokers.len() - shown.len() {
        0 => String::new(),
        n => format!("; {n} of the others hidden, --all-brokers"),
    };
    line(
        out,
        format!(
            "BROKERS, {} prices given, {checked} checked: {} dealt, {} repeated, {} killed{hidden}",
            d.brokers.len(),
            ended(CheckEnd::Dealt),
            ended(CheckEnd::Repeated),
            ended(CheckEnd::NoAnswer),
        ),
    );
    if shown.is_empty() {
        none(out);
    }
    for l in shown {
        line(out, broker_line(l));
    }
    line(out, String::new());
}

fn broker_line(l: &BrokerLine) -> String {
    let word = match l.side {
        Side::Buy => "bid",
        Side::Sell => "offer",
    };
    let check = match l.check {
        None => "no check".into(),
        Some(c) => {
            let end = match c.end {
                Some((t, CheckEnd::Dealt)) => format!("{t} dealt {}mm", l.dealt_mm),
                Some((t, end)) => format!("{t} {end}"),
                None => "still open".into(),
            };
            format!("{} checked {} order #{}: {end}", c.t, c.owner, c.order_id)
        }
    };
    let end = match &l.end {
        Some((t, end)) => format!("{t} {end}"),
        None => "still open".into(),
    };
    format!(
        "  {}  #{:<4} {} {:<4} {word:<5} {} {}mm @ {}  |  {check}  |  {end}",
        l.t,
        l.show_id,
        l.broker,
        l.by.to_string(),
        l.instr,
        l.size_mm,
        l.px
    )
}

/// What was traded, up to the price.
fn trade_row(head: &str, side: Side, what: Product, size_mm: i64, px: Bp8) -> String {
    format!(
        "  {head:>8}  {:<4} {:>6} {size_mm:>4}mm  {:<10}",
        side.to_string(),
        what.to_string(),
        what.px_text(px),
    )
}

/// `row` with its markouts in bp, and the one at the close in EUR.
fn marked_out(out: &mut String, mut row: String, markouts_bp: &Markouts, close: Option<f64>) {
    for m in markouts_bp {
        let _ = write!(row, "{:>8}", bp(*m));
    }
    line(out, format!("{row}{:>12}", opt_eur(close)));
}

fn flows(out: &mut String, d: &Debrief, view: &View) {
    let (kept, hidden) = d.listed_flows(view.informed, view.all_auctions);
    let hidden = match hidden {
        0 => String::new(),
        n => format!(
            " ({n} auction line{} without a trade hidden, --all-auctions)",
            plural(n)
        ),
    };
    let shown = view.flows.unwrap_or(kept.len()).min(kept.len());
    line(
        out,
        format!(
            "FLOWS, {shown} of {}{}{hidden}; markout at the close for the dealer(s) on the other side",
            kept.len(),
            if view.informed { " informed" } else { "" }
        ),
    );
    if shown == 0 {
        none(out);
        return;
    }
    line(
        out,
        format!(
            "  {:<8}  {:<8}  {:<20}  {:<16}  {:<36}  {:<10}  {:>8}{:>12}  reason",
            "time", "", "agent", "order", "outcome", "you", "bp", "EUR"
        ),
    );
    for f in &kept[..shown] {
        line(out, flow(f));
    }
}

fn flow(row: &FlowRow) -> String {
    let f = &row.flow;
    let order = match f.order {
        Some((instr, side, mm)) => format!("{side} {instr} {mm}mm"),
        None => String::new(),
    };
    let cover = |c: Option<Bp8>| c.map(|c| format!(", cover {c}")).unwrap_or_default();
    let outcome = match &f.outcome {
        FlowOutcome::RfqDone {
            winner,
            px,
            cover: c,
            ..
        } => format!("{winner} won @ {px}{}", cover(*c)),
        FlowOutcome::RfqNoTrade { .. } => "no trade".into(),
        FlowOutcome::RfqCancelled { .. } => "cancelled at the print".into(),
        FlowOutcome::RfqOpen { .. } => "still open".into(),
        FlowOutcome::Idb { avg_px_bp, .. } => format!("IDB @ {avg_px_bp:.3} bp avg"),
        FlowOutcome::Spread { avg_px_bp, .. } => format!("spread @ {avg_px_bp:.3} bp avg"),
        FlowOutcome::Auction {
            filled_mm,
            px: Some(px),
            ..
        } => format!("auction {filled_mm}mm @ {px}"),
        FlowOutcome::Auction { px: None, .. } => "auction: no trade".into(),
        FlowOutcome::Nothing => "no liquidity".into(),
    };
    let cancelled = matches!(f.outcome, FlowOutcome::RfqCancelled { .. });
    let on_rfq = cancelled
        || matches!(
            f.outcome,
            FlowOutcome::RfqDone { .. }
                | FlowOutcome::RfqNoTrade { .. }
                | FlowOutcome::RfqOpen { .. }
        );
    let you = match f.player_quote {
        Some(px) => px.to_string(),
        None if f.player_withdrawn => "withdrawn".into(),
        // The print left no time to quote.
        None if f.player_asked && cancelled => "asked".into(),
        None if f.player_asked => "no quote".into(),
        None if on_rfq => "not asked".into(),
        None if !row.player_trades.is_empty() => "filled".into(),
        None => String::new(),
    };
    format!(
        "  {}  {:<8}  {:<20}  {order:<16}  {outcome:<36}  {you:<10}  {:>8}{:>12}  {}",
        f.t,
        if f.informed { "INFORMED" } else { "" },
        who(f.agent, &f.archetype),
        bp(row.markouts_bp[4]),
        opt_eur(row.markouts_eur[4]),
        f.reason
    )
}

/// Same names as on the desk: `macro HF #3`, `DLR2`.
fn who(agent: Party, archetype: &str) -> String {
    match agent {
        Party::Client(id) => format!("{archetype} #{id}"),
        _ => agent.to_string(),
    }
}

fn bp(x: Option<f64>) -> String {
    x.map_or("-".into(), |x| format!("{x:+.2}"))
}

fn opt_eur(x: Option<f64>) -> String {
    x.map_or("-".into(), eur)
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Party, PrintKind, SimTime};
    use infl_sim::debrief::{FirstWarning, PrintRisk, RevealedFlow};

    fn idle() -> Debrief {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let (_, _, sim) = infl_sim::load_session(
            &root.join("scenarios"),
            "2026-03-03",
            &root.join("data/fixings/hicpxt_ea_i15.csv"),
            Some(42),
            false,
        )
        .unwrap();
        Debrief::run(sim, &[], SimTime::from_hms(9, 5, 0)).unwrap()
    }

    #[test]
    fn a_sum_off_the_pnl_is_an_error() {
        let mut d = idle();
        check_sum(&d).unwrap();
        d.pnl = 0.01;
        let e = check_sum(&d).unwrap_err();
        assert!(e.contains("total") && e.contains("0.01"), "{e}");
        d.pnl = f64::NAN;
        assert!(check_sum(&d).is_err());
    }

    #[test]
    fn each_breakdown_is_checked() {
        let market = |eur| PnlSplit {
            market: eur,
            ..PnlSplit::default()
        };
        let mut d = idle();
        d.pnl = 10.0;
        d.attribution.total = market(10.0);
        assert!(check_sum(&d).unwrap_err().contains("by trade"));
        d.trades = Vec::new();
        d.attribution.by_trade = vec![market(4.0), market(6.0)];
        assert!(check_sum(&d).unwrap_err().contains("by instrument"));
        let instr = infl_core::Instrument::HicpZc(infl_core::Tenor::years(10).unwrap());
        d.attribution.by_instr.insert(instr, market(10.0));
        assert!(check_sum(&d).unwrap_err().contains("by group"));
        d.groups = vec![infl_sim::debrief::Group {
            label: "x".into(),
            informed: false,
            trades: 2,
            size_mm: 50,
            packages: 0,
            packages_mm: 0,
            split: market(10.0),
        }];
        check_sum(&d).unwrap();
    }

    fn view() -> View {
        View {
            informed: false,
            flows: None,
            all_auctions: false,
            all_brokers: false,
            legs: false,
        }
    }

    fn scenario() -> Scenario {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        Scenario::load(&root.join("scenarios/2026-03-03")).unwrap()
    }

    // 209.25 bp and 2.25 bp: an outright and a spread, both in bp.
    #[test]
    fn the_averages_of_a_flow_are_in_bp() {
        let text = |outcome| {
            let reason = String::new();
            let flow_of = RevealedFlow {
                seq: 0,
                t: SimTime(0),
                agent: Party::Client(1),
                archetype: "RV fund".into(),
                informed: false,
                reason,
                order: None,
                player_asked: false,
                player_quote: None,
                player_withdrawn: false,
                outcome,
            };
            flow(&FlowRow {
                flow: flow_of,
                markouts_bp: Markouts::default(),
                markouts_eur: Markouts::default(),
                player_trades: vec![],
            })
        };
        let idb = text(FlowOutcome::Idb {
            trade_ids: vec![1, 2],
            avg_px_bp: 209.25,
        });
        assert!(idb.contains("IDB @ 209.250 bp avg"), "{idb}");
        let spread = text(FlowOutcome::Spread {
            trade_ids: vec![1],
            avg_px_bp: 2.25,
        });
        assert!(spread.contains("spread @ 2.250 bp avg"), "{spread}");
    }

    /// The lines of the block titled `title`, up to the next blank line.
    fn block<'a>(out: &'a str, title: &str) -> Vec<&'a str> {
        out.lines()
            .skip_while(|l| !l.starts_with(title))
            .take_while(|l| !l.is_empty())
            .collect()
    }

    #[test]
    fn the_limits_block_reads_like_the_desk() {
        let mut d = idle();
        let l = &mut d.limits.limits[5];
        assert_eq!(l.limit, "dv01_30y");
        (l.warnings, l.breaches) = (1, 2);
        (l.minutes_over, l.worst) = (6.04, 1.6);
        d.limits.prints = vec![PrintRisk {
            t: SimTime::from_hms(11, 0, 0),
            kinds: vec![PrintKind::HicpFlashHeadline, PrintKind::HicpFlashCore],
            buckets: [20_000.0, 0.0, 6_000.0, 4_000.0, 0.0, -140_000.0],
        }];
        d.limits.hod_messages = 4;
        d.limits.first_warning = Some(FirstWarning {
            t: SimTime::from_hms(9, 1, 0),
            text: "dv01_30y at 80% of limit. Watch it.".into(),
            pnl: 10_000.0,
            pnl_since: -210_000.0,
        });
        let out = render(&scenario(), 42, &d, &view());
        let got: Vec<String> = block(&out, "LIMITS AND HOD")
            .iter()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(
            got,
            [
                "LIMITS AND HOD warnings breaches min >100% worst",
                "2y DV01 0 0 0.0 0%",
                "5y DV01 0 0 0.0 0%",
                "10y DV01 0 0 0.0 0%",
                "15y DV01 0 0 0.0 0%",
                "20y DV01 0 0 0.0 0%",
                "30y DV01 1 2 6.0 160%",
                "total DV01 0 0 0.0 0%",
                "stop-loss 0 0 0.0 0%",
                "DV01 held at the prints, EUR/bp 2y 5y 10y 15y 20y 30y total",
                "11:00:00 flash HICP + core 20,000 0 6,000 4,000 0 -140,000 -110,000",
                "head of desk: 4 messages",
                "first warning 09:01:00: 30y DV01 at 80% of limit. Watch it.",
                "PnL 10,000 then, -210,000 from there to the end",
            ]
        );
        // Not stuck to the next block.
        assert!(out.contains("\n\nTRADES"), "{out}");
    }

    #[test]
    fn each_print_is_told_against_the_open_with_the_shared_line() {
        let mut d = idle();
        assert!(!render(&scenario(), 42, &d, &view()).contains(PRINTS_TITLE));
        let print = infl_sim::debrief::PricedPrint {
            t: SimTime::from_hms(11, 0, 0),
            month: "2026-02".parse().unwrap(),
            year_ago: 126.65,
            priced_index: 128.68,
            printed: 0.019,
            synthetic: false,
        };
        d.prints = vec![print.clone()];
        let out = render(&scenario(), 42, &d, &view());
        assert_eq!(block(&out, PRINTS_TITLE)[1], print.text(), "{out}");
    }

    #[test]
    fn a_day_inside_the_limits_says_so() {
        let out = render(&scenario(), 42, &idle(), &view());
        let block = block(&out, "LIMITS AND HOD");
        assert_eq!(
            block[block.len() - 2..],
            ["  no print before the end of the session", "  no warning",]
        );
    }

    #[test]
    fn auction_lines_without_a_trade_are_counted_not_shown() {
        let mut d = idle();
        let row = d.flows[0].clone();
        let auction = |filled_mm: i64| {
            let mut r = row.clone();
            r.flow.outcome = FlowOutcome::Auction {
                trade_ids: Vec::new(),
                filled_mm,
                px: (filled_mm > 0).then_some(Bp8(1672)),
            };
            r
        };
        d.flows = vec![auction(0), auction(10), auction(0)];
        let out = render(&scenario(), 42, &d, &view());
        let shown = block(&out, "FLOWS");
        assert!(
            shown[0].starts_with(
                "FLOWS, 1 of 1 (2 auction lines without a trade hidden, --all-auctions);"
            ),
            "{shown:?}"
        );
        assert!(shown.len() == 3 && shown[2].contains("auction 10mm @ "));
        let out = render(
            &scenario(),
            42,
            &d,
            &View {
                all_auctions: true,
                ..view()
            },
        );
        let shown = block(&out, "FLOWS");
        assert!(shown[0].starts_with("FLOWS, 3 of 3;"), "{shown:?}");
        let no_trade = |l: &&&str| l.contains("auction: no trade");
        assert_eq!(shown.iter().filter(no_trade).count(), 2);
        // Nothing left to list, but the hidden ones are still counted.
        d.flows = vec![auction(0)];
        let out = render(&scenario(), 42, &d, &view());
        assert!(
            out.contains("FLOWS, 0 of 0 (1 auction line without a trade hidden, --all-auctions);")
        );
    }

    /// Buys 10mm of 5s10s, then 25mm of 10y outright.
    fn with_a_package() -> Debrief {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let (_, _, sim) = infl_sim::load_session(
            &root.join("scenarios"),
            "2026-03-03",
            &root.join("data/fixings/hicpxt_ea_i15.csv"),
            Some(42),
            false,
        )
        .unwrap();
        let at = |m| SimTime::from_hms(9, m, 0);
        let cmd = |s: &str| s.parse().unwrap();
        let commands = [(at(0), cmd("lift 5s10s 10")), (at(1), cmd("lift 10y 25"))];
        Debrief::run(sim.with_spreads(true), &commands, at(5)).unwrap()
    }

    fn words(line: &str) -> String {
        line.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The columns shown add up to the total shown.
    #[test]
    fn the_table_shows_every_component() {
        // Every field is named: a new component does not compile without a place here.
        let all = PnlSplit {
            client_edge: 1.0,
            bid_offer_earned: 10.0,
            bid_offer_paid: 100.0,
            own_impact: 1_000.0,
            market: 10_000.0,
            carry: 100_000.0,
            basis: 1_000_000.0,
            auction: 10_000_000.0,
            spread: -32_514.0,
        };
        let mut out = String::new();
        table(&mut out, "X", &[("x".into(), all)]);
        let head = out.lines().next().unwrap();
        assert!(head.contains(" spread "), "{head}");
        let row = out.lines().nth(1).unwrap();
        let shown: Vec<i64> = row
            .split_whitespace()
            .skip(1)
            .map(|x| x.replace(',', "").parse().unwrap())
            .collect();
        let (total, parts) = shown.split_last().unwrap();
        assert_eq!(parts.iter().sum::<i64>(), *total, "{row}");
        assert_eq!(*total, 11_111_111 - 32_514);
        // Each number under its name.
        let end = |name: &str| head.find(name).unwrap() + name.len();
        assert_eq!(row.find("-32,514").unwrap() + 7, end("spread"), "{out}");
    }

    #[test]
    fn a_package_is_one_trade_line_and_not_volume() {
        let d = with_a_package();
        assert_eq!(d.trades.len(), 3);
        let out = render(&scenario(), 42, &d, &view());
        let third = out.lines().nth(2).unwrap();
        assert!(
            third.starts_with("1 trade, volume 25mm, 1 package, size 10mm, PnL "),
            "{third}"
        );
        let shown = block(&out, "TRADES");
        assert_eq!(shown.len(), 4, "{shown:?}");
        let line = words(shown[2]);
        let l = &d.lines[0].line;
        let px = l.what.px_text(l.px);
        assert!(
            line.starts_with(&format!("09:00:00 BUY 5s10s 10mm {px} spread aggr. ")),
            "{line}"
        );
        assert!(px.ends_with(" bp") && !px.contains('+') && !px.contains('/'));
        let m = &d.lines[0];
        let end = format!("{} {}", bp(m.markouts_bp[4]), opt_eur(m.markouts_eur[4]));
        assert!(line.ends_with(&end), "{line} / {end}");
        assert!(words(shown[3]).starts_with("09:01:00 BUY 10y 25mm "));
        // Columns hold whatever the line is.
        let how = |k: usize, s: &str| shown[k].find(s).unwrap();
        assert_eq!(how(2, "spread aggr."), how(3, "IDB aggr."));
        // The groups: their own, apart from outrights.
        let groups: Vec<String> = block(&out, "BY GROUP").iter().map(|l| words(l)).collect();
        assert!(
            groups
                .iter()
                .any(|g| g.starts_with("own IDB orders, 1x 25mm "))
        );
        let own = "own spread orders, 1 package 10mm ";
        assert!(groups.iter().any(|g| g.starts_with(own)), "{groups:?}");
    }

    #[test]
    fn the_legs_of_a_package_are_shown_on_demand() {
        let d = with_a_package();
        let legs = View {
            legs: true,
            ..view()
        };
        let out = render(&scenario(), 42, &d, &legs);
        let shown: Vec<String> = block(&out, "TRADES").iter().map(|l| words(l)).collect();
        assert_eq!(shown.len(), 6, "{shown:?}");
        let [short, long] = [&d.trades[0].trade, &d.trades[1].trade];
        let leg = |t: &infl_risk::TradeRecord| {
            format!("leg {} {} {}mm {}", t.side, t.instr, t.size_mm, t.px)
        };
        assert!(shown[3].starts_with(&leg(short)), "{shown:?}");
        assert!(shown[4].starts_with(&leg(long)), "{shown:?}");
        assert!(shown[3].starts_with("leg SELL 5y 19mm "));
    }

    #[test]
    fn spread_flows_and_rfqs_cancelled_at_a_print_say_so() {
        let mut row = idle().flows[0].clone();
        row.flow.player_asked = true;
        row.flow.player_quote = None;
        row.flow.outcome = FlowOutcome::RfqCancelled { rfq_id: 1 };
        let text = words(&flow(&row));
        assert!(text.contains(" cancelled at the print asked "), "{text}");
        assert!(
            !text.contains("no quote") && !text.contains("no trade"),
            "{text}"
        );
        row.flow.player_withdrawn = true;
        let text = words(&flow(&row));
        assert!(
            text.contains(" cancelled at the print withdrawn "),
            "{text}"
        );
        // A stop-out withdraws the quote of an RFQ that goes on without it.
        row.flow.outcome = FlowOutcome::RfqNoTrade { rfq_id: 1 };
        let text = words(&flow(&row));
        assert!(text.contains(" no trade withdrawn "), "{text}");

        row.flow.player_asked = false;
        row.flow.player_withdrawn = false;
        let spread = infl_sim::debrief::Product::Spread("2s10s".parse().unwrap());
        row.flow.order = Some((spread, infl_core::Side::Buy, 25));
        row.flow.outcome = FlowOutcome::Spread {
            trade_ids: vec![1, 2],
            avg_px_bp: -15.3,
        };
        let text = words(&flow(&row));
        assert!(
            text.contains(" BUY 2s10s 25mm spread @ -15.300 bp avg "),
            "{text}"
        );
    }
}
