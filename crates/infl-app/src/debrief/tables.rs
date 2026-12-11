//! Attribution and reveal tabs.

use egui::{Color32, Grid, Id, Rect, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};
use infl_risk::{BUCKETS, PnlSplit, TradeRole};
use infl_sim::debrief::{Debrief, LimitsReport, LineRow, humanise, limit_name};

use super::{CLOSE, DebriefView, Names, text};
use crate::panels::blotter::role;
use crate::panels::toggle;
use crate::prefs::{Palette, palette};
use crate::price::product_px;

type Component = (&'static str, fn(&PnlSplit) -> f64);

const COMPONENTS: [Component; 9] = [
    ("client edge", |s| s.client_edge),
    ("bid/offer earned", |s| s.bid_offer_earned),
    ("bid/offer paid", |s| s.bid_offer_paid),
    ("spread", |s| s.spread),
    ("auction", |s| s.auction),
    ("own impact", |s| s.own_impact),
    ("market", |s| s.market),
    ("carry", |s| s.carry),
    ("basis", |s| s.basis),
];

pub(super) fn colour(pal: &Palette, x: f64) -> Color32 {
    if x.abs() < 0.5 {
        pal.dim
    } else if x > 0.0 {
        pal.up
    } else {
        pal.down
    }
}

fn amount(pal: &Palette, x: f64, width: usize) -> RichText {
    RichText::new(format!("{:>width$}", text::eur(x))).color(colour(pal, x))
}

/// Head of a component's column, where nine of them share a line.
fn head(name: &str) -> String {
    name.replace("bid/offer", "b/o")
}

/// Width in characters of the EUR column of the component `name`.
fn width(name: &str) -> usize {
    head(name).len().max(AMOUNT)
}

/// Characters of a `-1,234,567`.
const AMOUNT: usize = 10;

fn header<'a>(ui: &mut Ui, columns: impl IntoIterator<Item = &'a str>) {
    let pal = palette(ui);
    for h in columns {
        ui.label(RichText::new(h).color(pal.dim));
    }
}

fn split_header(ui: &mut Ui, columns: &[&str]) {
    let pal = palette(ui);
    header(ui, columns.iter().copied());
    for name in COMPONENTS.iter().map(|(n, _)| *n).chain(["total"]) {
        let w = width(name);
        ui.label(RichText::new(format!("{:>w$}", head(name))).color(pal.dim));
    }
    ui.end_row();
}

fn split_cells(ui: &mut Ui, s: &PnlSplit) {
    let pal = palette(ui);
    for (name, get) in COMPONENTS {
        ui.label(amount(&pal, get(s), width(name)));
    }
    ui.label(amount(&pal, s.total(), AMOUNT).strong());
    ui.end_row();
}

/// Bar from the middle of its cell, `max` filling half of it.
fn diverging_bar(ui: &mut Ui, x: f64, max: f64) {
    let pal = palette(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(240.0, 14.0), Sense::hover());
    let mid = rect.center().x;
    let len = (x / max.max(1e-9)) as f32 * rect.width() / 2.0;
    let bar = Rect::from_x_y_ranges(mid.min(mid + len)..=mid.max(mid + len), rect.y_range());
    ui.painter().rect_filled(bar, 0.0, colour(&pal, x));
    ui.painter()
        .vline(mid, rect.y_range(), Stroke::new(1.0, pal.dim));
}

/// What was behind a trade of the player: an agent's flow, or how it was done.
pub(super) fn behind(d: &Debrief, row: &LineRow) -> (String, bool) {
    if let Some(k) = row.flow {
        let f = &d.flows[k].flow;
        return (f.archetype.clone(), f.informed);
    }
    let how = match row.line.role {
        TradeRole::IdbAggressive => "own IDB order",
        TradeRole::SpreadAggressive => "own spread order",
        TradeRole::Auction => "auction",
        TradeRole::Rfq | TradeRole::IdbPassive | TradeRole::SpreadPassive => "dealer quote",
    };
    (how.into(), false)
}

pub(super) fn attribution(ui: &mut Ui, d: &Debrief, names: &Names) {
    ScrollArea::both()
        .id_salt("attribution")
        .auto_shrink(false)
        .show(ui, |ui| {
            total(ui, d);
            ui.separator();
            prints(ui, d);
            moves(ui, d);
            limits(ui, &d.limits);
            ui.separator();
            by_instrument(ui, d);
            ui.separator();
            by_group(ui, d);
            ui.separator();
            by_trade(ui, d, names);
            // The horizontal scroll bar floats over the foot: keep it off the last line.
            ui.add_space(16.0);
        });
}

fn total(ui: &mut Ui, d: &Debrief) {
    let pal = palette(ui);
    let s = &d.attribution.total;
    let max = COMPONENTS
        .iter()
        .map(|(_, get)| get(s).abs())
        .fold(s.total().abs(), f64::max);
    Grid::new("total").num_columns(3).show(ui, |ui| {
        for (name, get) in COMPONENTS {
            ui.label(name);
            ui.label(amount(&pal, get(s), AMOUNT));
            diverging_bar(ui, get(s), max);
            ui.end_row();
        }
        ui.label(RichText::new("total").strong());
        ui.label(amount(&pal, s.total(), AMOUNT).strong());
        diverging_bar(ui, s.total(), max);
        ui.end_row();
    });
    let mut bonds = d.bond_pnl.map_or(String::new(), |b| {
        format!(
            " Of the swaps: the bonds, {} EUR, are not attributed.",
            text::eur(b)
        )
    });
    if let Some(r) = d.rate_pnl {
        bonds += &format!(
            " The fixings and the rolls, {} EUR, are not attributed either.",
            text::eur(r)
        );
    }
    ui.label(
        RichText::new(format!(
            "EUR; total less book PnL {:.2}. Carry and basis: zero intraday on ZC outrights. \
             Own impact vs market is approximate.{bonds}",
            (s.total() - d.swap_pnl()).abs()
        ))
        .color(pal.dim),
    );
}

/// Each index print against what the curve priced at the open (`infl_sim::debrief::prints`).
fn prints(ui: &mut Ui, d: &Debrief) {
    if d.prints.is_empty() {
        return;
    }
    let title = "PRICED AT THE OPEN VS THE PRINTS: the breakeven is a price, not a forecast";
    ui.label(RichText::new(title).strong());
    for p in &d.prints {
        ui.label(p.text());
    }
    ui.separator();
}

/// With `macro` on, what each print did, with the line the CLI prints
/// (`infl_sim::debrief::PrintMove::text`).
fn moves(ui: &mut Ui, d: &Debrief) {
    if d.moves.is_empty() {
        return;
    }
    ui.label(RichText::new(infl_sim::debrief::MOVES_TITLE).strong());
    for m in &d.moves {
        ui.label(m.text());
    }
    ui.separator();
}

fn limits(ui: &mut Ui, r: &LimitsReport) {
    let pal = palette(ui);
    ui.label(RichText::new("LIMITS AND HOD").strong());
    Grid::new("limits").striped(true).show(ui, |ui| {
        header(ui, ["", "warnings", "breaches", "min >100%", "worst"]);
        ui.end_row();
        for l in &r.limits {
            let c = if l.breaches > 0 {
                pal.down
            } else if l.warnings > 0 {
                pal.alert
            } else {
                pal.text
            };
            ui.label(limit_name(&l.limit));
            ui.label(RichText::new(l.warnings.to_string()).color(c));
            ui.label(RichText::new(l.breaches.to_string()).color(c));
            ui.label(RichText::new(format!("{:.1}", l.minutes_over)).color(c));
            ui.label(RichText::new(format!("{:.0}%", l.worst * 100.0)).color(c));
            ui.end_row();
        }
    });
    if r.prints.is_empty() {
        ui.label(RichText::new("no print before the end of the session").color(pal.dim));
    } else {
        ui.label("DV01 held at the prints, EUR/bp");
        Grid::new("at_prints").striped(true).show(ui, |ui| {
            let buckets = BUCKETS.map(|b| format!("{b}y"));
            header(ui, ["", ""]);
            for name in buckets.iter().map(String::as_str).chain(["total"]) {
                ui.label(RichText::new(format!("{name:>AMOUNT$}")).color(pal.dim));
            }
            ui.end_row();
            for p in &r.prints {
                ui.label(p.t.to_string());
                ui.label(p.label());
                // No colours: a sign here is a direction, not a gain or a loss.
                for x in p.buckets {
                    ui.label(format!("{:>AMOUNT$}", text::eur(x)));
                }
                let total = format!("{:>AMOUNT$}", text::eur(p.total()));
                ui.label(RichText::new(total).strong());
                ui.end_row();
            }
        });
    }
    match &r.first_warning {
        None => {
            ui.label(RichText::new("no warning").color(pal.dim));
        }
        Some(w) => {
            let (n, s) = (r.hod_messages, text::plural(r.hod_messages));
            ui.label(format!("head of desk: {n} message{s}"));
            ui.label(
                RichText::new(format!("first warning {}: {}", w.t, humanise(&w.text)))
                    .color(pal.alert),
            );
            ui.label(format!(
                "PnL {} then, {} from there to the end",
                text::eur(w.pnl),
                text::eur(w.pnl_since)
            ));
        }
    }
}

fn by_instrument(ui: &mut Ui, d: &Debrief) {
    ui.label(RichText::new("BY INSTRUMENT").strong());
    Grid::new("by_instr").striped(true).show(ui, |ui| {
        split_header(ui, &[""]);
        for (instr, s) in &d.attribution.by_instr {
            ui.label(instr.to_string());
            split_cells(ui, s);
        }
    });
}

fn by_group(ui: &mut Ui, d: &Debrief) {
    ui.label(RichText::new("BY GROUP (who was behind the trade)").strong());
    Grid::new("by_group")
        .striped(true)
        .min_col_width(0.0)
        .show(ui, |ui| {
            split_header(ui, &["", "", "trades", "mm", "packages", "mm"]);
            for g in &d.groups {
                ui.label(&g.label);
                informed(ui, g.informed);
                ui.label(g.trades.to_string());
                ui.label(g.size_mm.to_string());
                ui.label(g.packages.to_string());
                ui.label(g.packages_mm.to_string());
                split_cells(ui, &g.split);
            }
        });
}

fn by_trade(ui: &mut Ui, d: &Debrief, names: &Names) {
    let pal = palette(ui);
    ui.label(RichText::new("BY TRADE").strong());
    if d.lines.is_empty() {
        ui.label(RichText::new("no trades").color(pal.dim));
        return;
    }
    ui.label(RichText::new(d.counts().to_string()).color(pal.dim));
    Grid::new("by_trade")
        .striped(true)
        .min_col_width(0.0)
        .show(ui, |ui| {
            let columns = [
                "#", "", "time", "you", "px", "mid", "how", "with", "behind", "",
            ];
            split_header(ui, &columns);
            for (n, row) in d.lines.iter().enumerate() {
                let l = &row.line;
                let (who, is_informed) = behind(d, row);
                ui.label((n + 1).to_string());
                let open = if l.is_package() {
                    let label = format!("legs of #{}", n + 1);
                    let id = Id::unique(("debrief legs", n));
                    toggle(ui, id, "", pal.mine, Some(&label))
                } else {
                    ui.label("");
                    false
                };
                ui.label(l.t.to_string());
                ui.label(
                    RichText::new(format!("{} {} {}", l.side, l.size_mm, l.what)).color(pal.mine),
                );
                ui.label(product_px(l.what, l.px));
                ui.label(mid(d, row));
                ui.label(role(l.role));
                ui.label(names.of(l.counterparty));
                ui.label(who);
                informed(ui, is_informed);
                split_cells(ui, &row.split);
                for leg in l.legs.iter().filter(|_| open).map(|k| &d.trades[*k]) {
                    let t = &leg.trade;
                    ui.label("");
                    ui.label("");
                    ui.label(RichText::new("leg").color(pal.dim));
                    ui.label(format!("{} {} {}", t.side, t.size_mm, t.instr));
                    ui.label(t.px.to_string());
                    ui.label(outright_mid(t.mid_bp));
                    for _ in 0..4 {
                        ui.label("");
                    }
                    split_cells(ui, &leg.split);
                }
            }
        });
}

fn outright_mid(bp: f64) -> String {
    format!("{bp:.4}")
}

/// The mid a line is measured against.
fn mid(d: &Debrief, row: &LineRow) -> String {
    let mids: Vec<f64> = row
        .line
        .legs
        .iter()
        .map(|&k| d.trades[k].trade.mid_bp)
        .collect();
    legs_mid(&mids)
}

/// The mid of a line from its legs' mids, shortest first: of a package, priced as the package.
fn legs_mid(mids: &[f64]) -> String {
    match *mids {
        [short, long] => format!("{:.4} bp", long - short),
        [short, belly, long] => format!("{:.4} bp", 2.0 * belly - short - long),
        _ => outright_mid(mids[0]),
    }
}

fn informed(ui: &mut Ui, yes: bool) {
    let pal = palette(ui);
    ui.label(RichText::new(if yes { "INFORMED" } else { "" }).color(pal.alert));
}

pub(super) fn reveal(ui: &mut Ui, v: &mut DebriefView) {
    let pal = palette(ui);
    let (d, names) = (&v.debrief, &v.names);
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut v.informed_only, "informed only");
        ui.checkbox(&mut v.untraded_auctions, "auctions without a trade");
        let (listed, hidden) = d.listed_flows(v.informed_only, v.untraded_auctions);
        let count = format!("{} of {} flows", listed.len(), d.flows.len());
        ui.label(RichText::new(count).color(pal.dim));
        if hidden > 0 {
            let s = text::plural(hidden);
            let text = format!("({hidden} auction line{s} without a trade hidden)");
            ui.label(RichText::new(text).color(pal.dim));
        }
        ui.label(
            RichText::new("markout at the close: dealer side, + = the dealer made money")
                .color(pal.dim),
        );
    });
    policies(ui, d);
    ScrollArea::both()
        .id_salt("reveal")
        .auto_shrink(false)
        .show(ui, |ui| {
            Grid::new("reveal").striped(true).show(ui, |ui| {
                header(
                    ui,
                    [
                        "time",
                        "agent",
                        "",
                        "order",
                        "outcome",
                        "you",
                        "    bp",
                        "       EUR",
                        "why",
                    ],
                );
                ui.end_row();
                for row in d.listed_flows(v.informed_only, v.untraded_auctions).0 {
                    let f = &row.flow;
                    ui.label(f.t.to_string());
                    ui.label(format!("{} {}", names.of(f.agent), f.archetype));
                    informed(ui, f.informed);
                    ui.label(text::order(f));
                    let mine = !row.player_trades.is_empty();
                    ui.label(
                        RichText::new(names.tell(&text::outcome(&f.outcome))).color(if mine {
                            pal.mine
                        } else {
                            pal.text
                        }),
                    );
                    ui.label(text::player(f));
                    match (row.markouts_bp[CLOSE], row.markouts_eur[CLOSE]) {
                        (Some(bp), Some(e)) => {
                            ui.label(RichText::new(format!("{bp:+6.2}")).color(colour(&pal, e)));
                            ui.label(amount(&pal, e, AMOUNT));
                        }
                        _ => {
                            ui.label("");
                            ui.label("");
                        }
                    }
                    ui.label(RichText::new(&f.reason).color(pal.dim));
                    ui.end_row();
                }
            });
        });
}

/// What each bank's trader policy did and why: one fold per bank, above the flows.
fn policies(ui: &mut Ui, d: &Debrief) {
    if d.policies.is_empty() {
        return;
    }
    let pal = palette(ui);
    let title = "TRADER POLICIES: a knob moving into another third of its range, and the \
                 features that weighed most";
    ui.label(RichText::new(title).strong());
    let mut banks: Vec<(&str, &str)> = Vec::new();
    for l in &d.policies {
        if !banks.iter().any(|(b, _)| *b == l.bank) {
            banks.push((&l.bank, &l.policy));
        }
    }
    for (bank, policy) in banks {
        let mine: Vec<_> = d.policies.iter().filter(|l| l.bank == bank).collect();
        let n = mine.len();
        let head = format!("{bank} runs {policy}, {n} change{}", text::plural(n));
        egui::CollapsingHeader::new(head)
            .id_salt(("policy", bank))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt(("policy lines", bank))
                    .max_height(160.0)
                    .show(ui, |ui| {
                        for l in mine {
                            ui.label(RichText::new(format!("{}  {}", l.t, l.text)).color(pal.dim));
                        }
                    });
            });
    }
    ui.separator();
}

#[cfg(test)]
mod tests {
    use super::*;

    // 209.3125 bp: 1674.5 ticks, half an eighth shown exactly.
    #[test]
    fn the_mid_of_an_outright_is_in_bp() {
        assert_eq!(outright_mid(209.3125), "209.3125");
    }

    // Spread 5y − 2y; fly 2·5y − 2y − 10y = 426.5 − 224 − 210 = −7.5 bp.
    #[test]
    fn the_mid_of_a_package_is_priced_as_the_package() {
        assert_eq!(legs_mid(&[224.0, 213.25]), "-10.7500 bp");
        assert_eq!(legs_mid(&[224.0, 213.25, 210.0]), "-7.5000 bp");
    }

    // Every field is named: a new component does not compile without a place here.
    #[test]
    fn the_components_shown_add_up_to_the_total() {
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
        let shown: f64 = COMPONENTS.iter().map(|(_, get)| get(&all)).sum();
        assert!((shown - all.total()).abs() < 1e-6, "{shown}");
        assert!(COMPONENTS.iter().any(|(name, _)| *name == "spread"));
    }
}
