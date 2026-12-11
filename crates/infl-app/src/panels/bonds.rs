//! Government bonds: with bonds on, each linker's screen in real yield and its cash breakeven's,
//! whose prices prepare a trade as the broker grid's do; then, read only, nominal and linker
//! quotes, real yields, cash breakevens, iotas, breakeven flies and forwards, carry. Synthetic
//! levels, public mids only (see [`crate::bonds`]).

use egui::{Grid, Label, RichText, Role, ScrollArea, Sense, Ui, WidgetInfo};
use infl_core::bond::LinkerIndex;
use infl_core::{BondBook, Bp8, Side};
use infl_market::{MarketParams, print_jump_bp};
use infl_pricing::sheet::{BondQuote, BondSheet};

use super::{Viewer, held};
use crate::bonds::Drivers;
use crate::lines::{self, Line};
use crate::marks::{self, Rank};
use crate::menu::labelled_button;
use crate::prefs::{Palette, palette};
use crate::price::spread_px;
use crate::view::CalendarRow;
use infl_guide::Spot;

/// The linker the tutorial trades.
const TAUGHT: &str = "DBRI33";

/// Said above the sheet.
pub const SYNTHETIC: &str = "synthetic levels (bonds.toml), priced at the public mids of the \
                             screen: read only";

pub fn bonds(ui: &mut Ui, v: &mut Viewer<'_>, pane: egui::Id) {
    let pal = palette(ui);
    // The screens trade: above what is read only.
    if v.session.sim().bonds_on() {
        if let Some(line) = screens(ui, v, &pal, pane) {
            v.bar.set(line);
        }
        ui.separator();
    }
    let switches = v.session.sim().switch_screens();
    if !switches.is_empty() {
        let title = "SWITCHES (long less short; real or nominal yield, or breakeven), bp, \
                     sizes EUR mm of the long; lift buys the long";
        let rows = switches.into_iter().map(|s| Rate {
            name: s.code,
            bid: s.bid,
            offer: s.offer,
            fair_bp: s.sheet_bp,
            held_mm: s.held_mm,
        });
        if let Some(line) = rate_grid(ui, &pal, pane.with("switches"), title, rows.collect()) {
            v.bar.set(line);
        }
        ui.separator();
    }
    let rates = v.session.sim().rate_screens();
    if !rates.is_empty() {
        let title = "FIXINGS (YoY HICPxT of the next prints) and ROLLS (next month's ZC less \
                     today's), bp, sizes EUR mm; lift pays";
        let rows = rates.into_iter().map(|s| Rate {
            name: s.line.to_string(),
            bid: s.bid,
            offer: s.offer,
            fair_bp: s.fair_bp,
            held_mm: s.held_mm,
        });
        if let Some(line) = rate_grid(ui, &pal, pane, title, rows.collect()) {
            v.bar.set(line);
        }
        ui.separator();
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(SYNTHETIC).color(pal.dim));
        let lessons = held(ui, pane.with("lessons"), |ui| {
            labelled_button(ui, "lessons", "bond lessons in MATHS")
        });
        if lessons {
            v.wanted.maths = true;
        }
    });
    if v.session.sim().macro_on() {
        let view = v.session.view();
        let brent = view.brent.back().map(|(_, b)| *b);
        let text = explained(view.brent_open, brent, &view.calendar);
        ui.add(Label::new(RichText::new(text).color(pal.dim)).wrap());
    }
    let Some(sheet) = v.session.bond_sheet() else {
        ui.label(RichText::new("no bonds in this scenario").color(pal.dim));
        return;
    };
    let sheet = sheet.clone();
    ScrollArea::both()
        .id_salt(pane.with("sheet"))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
            nominals(ui, &sheet, &pal, pane);
            ui.separator();
            linkers(ui, &sheet, &pal, pane);
            ui.separator();
            packages(ui, &sheet, &pal, pane);
        });
}

/// With `macro` on: what the drivers explain of the 10y swap's move since the open, Brent and
/// each print out (as [`crate::bonds::Drivers`] reads them), and where the sheet puts it; and the
/// FR–EA spread move French CPI news gives the OATi projection.
fn explained(brent_open: Option<f64>, brent: Option<f64>, calendar: &[CalendarRow]) -> String {
    let d = Drivers::of(brent_open, brent, calendar);
    let p = MarketParams::default();
    let out = calendar.iter().filter(|c| c.released);
    let prints: Vec<(&str, f64)> = out
        .zip(&d.surprises)
        .map(|(c, s)| (c.print.kind.label(), print_jump_bp(&p, s, 10.0)))
        .collect();
    let from_brent = Drivers {
        brent: d.brent,
        surprises: Vec::new(),
    };
    let each: Vec<String> = prints
        .iter()
        .filter(|(_, bp)| bp.abs() >= 0.05)
        .map(|(name, bp)| format!("{name} {bp:+.1}"))
        .collect();
    let each = match each.is_empty() {
        true => "none moved it yet".into(),
        false => each.join(", "),
    };
    let text = format!(
        "drivers since the open, 10y swap: {:+.1} bp = Brent {:+.1} + prints {:+.1} ({each}); \
         the sheet moves nominal yields with what they explain, the rest of the swaps' move \
         (flow) goes to the iotas",
        d.explain_bp(10.0),
        from_brent.explain_bp(10.0),
        prints.iter().map(|(_, bp)| bp).sum::<f64>(),
    );
    match d.fr_ea_bp(10.0) {
        fr if fr.abs() >= 0.05 => format!(
            "{text}; French CPI moves the FR–EA spread {fr:+.1} bp at 10y, which the OATi \
             projection takes on top of the EA swaps"
        ),
        _ => text,
    }
}

/// The linkers' screens and their breakevens' (`Sim::bond_screen`), with the implied breakeven
/// and the sheet's levels; the line a click on a price prepares.
fn screens(ui: &mut Ui, v: &Viewer<'_>, pal: &Palette, pane: egui::Id) -> Option<String> {
    let sim = v.session.sim();
    let mut clicked = None;
    let title = "SCREENS: linker in real yield, cash breakeven in bp (sizes EUR mm of face); \
                 lift buys the bond, or the breakeven (long the linker, short its comparator)";
    ui.label(RichText::new(title).strong());
    let iotas = sim
        .bond_linkers()
        .first()
        .and_then(|c| sim.bond_screen(c))
        .is_some_and(|s| s.sheet_iota_bp.is_some());
    Grid::new(pane.with("screens"))
        .striped(true)
        .show(ui, |ui| {
            let mut words = vec![
                "linker",
                "size",
                "real bid",
                "real off",
                "size",
                "sheet",
                "BE bid",
                "BE off",
                "implied BE",
                "sheet BE",
                "vs",
            ];
            if iotas {
                words.extend(["IO bid", "IO off", "sheet IO"]);
            }
            head(ui, pal, &words);
            for code in sim.bond_linkers() {
                let Some(sc) = sim.bond_screen(&code) else {
                    continue;
                };
                let mine = sim
                    .player_bond_order_lines()
                    .iter()
                    .any(|(c, ..)| *c == code);
                let name = RichText::new(format!("{code}{}", if mine { "*" } else { "" }));
                let name = ui.label(name.strong()).rect;
                let mut row = name;
                let linker = Line::Bond {
                    code: code.clone(),
                    book: BondBook::Linker,
                };
                let be = Line::Bond {
                    code: code.clone(),
                    book: BondBook::Breakeven,
                };
                let [bid, offer] = lines::top(v.session, &linker);
                ui.label(size(bid));
                clicked = price(ui, pane, &linker, Side::Buy, bid).or(clicked.take());
                clicked = price(ui, pane, &linker, Side::Sell, offer).or(clicked.take());
                ui.label(size(offer));
                ui.label(format!("{:.2}", sc.sheet_real_bp));
                let [bid, offer] = lines::top(v.session, &be);
                clicked = price(ui, pane, &be, Side::Buy, bid).or(clicked.take());
                clicked = price(ui, pane, &be, Side::Sell, offer).or(clicked.take());
                ui.label(match sc.implied_be {
                    (Some(b), Some(o)) => format!("{b:.2}/{o:.2}"),
                    _ => "-".into(),
                });
                ui.label(format!("{:.2}", sc.sheet_be_bp));
                row = row.union(ui.label(RichText::new(&sc.comparator).color(pal.dim)).rect);
                if let Some(sheet) = sc.sheet_iota_bp {
                    let io = Line::Bond {
                        code: code.clone(),
                        book: BondBook::Iota,
                    };
                    let [bid, offer] = lines::top(v.session, &io);
                    clicked = price(ui, pane, &io, Side::Buy, bid).or(clicked.take());
                    clicked = price(ui, pane, &io, Side::Sell, offer).or(clicked.take());
                    ui.label(format!("{sheet:.2}"));
                }
                if code == TAUGHT {
                    let at = super::market::in_sight(ui, name, row);
                    marks::reveal(ui, Spot::Linker, Rank::First, at, name);
                }
                ui.end_row();
            }
        });
    if sim.nominals_on() {
        clicked = nominal_screens(ui, v, pal, pane).or(clicked);
    }
    clicked
}

/// The nominals' own screens (`nominals`, `Sim::nominal_screen`), in yield: a breakeven's
/// comparator is dealt at their mid.
fn nominal_screens(ui: &mut Ui, v: &Viewer<'_>, pal: &Palette, pane: egui::Id) -> Option<String> {
    let sim = v.session.sim();
    let mut clicked = None;
    let title = "NOMINAL SCREENS: in yield (sizes EUR mm of face); lift buys the bond";
    ui.label(RichText::new(title).strong());
    Grid::new(pane.with("nominal screens"))
        .striped(true)
        .show(ui, |ui| {
            head(ui, pal, &["nominal", "size", "bid", "off", "size", "sheet"]);
            for code in sim.bond_nominals() {
                let Some(n) = sim.nominal_screen(&code) else {
                    continue;
                };
                let mine = sim
                    .player_bond_order_lines()
                    .iter()
                    .any(|(c, ..)| *c == code);
                ui.label(RichText::new(format!("{code}{}", if mine { "*" } else { "" })).strong());
                let line = Line::Bond {
                    code,
                    book: BondBook::Linker,
                };
                ui.label(size(n.bid));
                clicked = price(ui, pane, &line, Side::Buy, n.bid).or(clicked.take());
                clicked = price(ui, pane, &line, Side::Sell, n.offer).or(clicked.take());
                ui.label(size(n.offer));
                ui.label(format!("{:.2}", n.sheet_bp));
                ui.end_row();
            }
        });
    clicked
}

/// A line of a book quoted in bp: a rate line or a switch.
struct Rate {
    name: String,
    bid: Option<(Bp8, i64)>,
    offer: Option<(Bp8, i64)>,
    fair_bp: f64,
    held_mm: i64,
}

/// Books quoted in bp, the rate lines' (`fixings`, `rolls`) or the switches': a click on a
/// price prepares what takes it, as on the bond screens.
fn rate_grid(
    ui: &mut Ui,
    pal: &Palette,
    pane: egui::Id,
    title: &str,
    rows: Vec<Rate>,
) -> Option<String> {
    let mut clicked = None;
    ui.label(RichText::new(title).strong());
    Grid::new(pane.with("rate screens"))
        .striped(true)
        .show(ui, |ui| {
            head(
                ui,
                pal,
                &["line", "size", "bid", "off", "size", "fair", "yours"],
            );
            for s in rows {
                let name = s.name;
                ui.label(RichText::new(&name).strong());
                ui.label(size(s.bid));
                for (verb, top) in [("hit", s.bid), ("lift", s.offer)] {
                    let Some((px, mm)) = top else {
                        ui.label("-");
                        continue;
                    };
                    let take = format!("{verb} {name} {mm}");
                    let label = Label::new(spread_px(px))
                        .selectable(false)
                        .sense(Sense::click());
                    let id = pane.with(("rate", name.clone(), verb));
                    let r =
                        held(ui, id, |ui| ui.add(label)).on_hover_text(format!("click: {take}"));
                    if r.clicked() {
                        clicked = Some(take);
                    }
                }
                ui.label(size(s.offer));
                ui.label(format!("{:.2}", s.fair_bp));
                ui.label(format!("{:+}", s.held_mm));
                ui.end_row();
            }
        });
    clicked
}

fn size(top: Option<(Bp8, i64)>) -> String {
    top.map_or("-".into(), |(_, mm)| mm.to_string())
}

/// A price of a bond screen: a click prepares what takes it, the bid hit, the offer lifted.
fn price(
    ui: &mut Ui,
    pane: egui::Id,
    line: &Line,
    side: Side,
    top: Option<(Bp8, i64)>,
) -> Option<String> {
    let Some((px, mm)) = top else {
        ui.label("-");
        return None;
    };
    let text = spread_px(px);
    let take = lines::take(line, side, mm);
    let verb = take.split(' ').next().unwrap_or_default();
    let label = Label::new(text.clone())
        .selectable(false)
        .sense(Sense::click());
    let id = pane.with(("price", line.to_string(), verb));
    let r = held(ui, id, |ui| ui.add(label)).on_hover_text(format!("click: {take}"));
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{line} {verb} {text}")));
    r.clicked().then_some(take)
}

fn head(ui: &mut Ui, pal: &Palette, words: &[&str]) {
    for w in words {
        ui.label(RichText::new(*w).color(pal.dim));
    }
    ui.end_row();
}

fn nominals(ui: &mut Ui, sheet: &BondSheet, pal: &Palette, pane: egui::Id) {
    ui.label(RichText::new(format!("NOMINALS, settle {}", sheet.settle)).strong());
    Grid::new(pane.with("nominals"))
        .striped(true)
        .show(ui, |ui| {
            head(
                ui,
                pal,
                &[
                    "bond",
                    "clean",
                    "yield %",
                    "z bp",
                    "par bp",
                    "proceeds",
                    "carry bp/m",
                ],
            );
            for q in sheet.quotes.iter().filter(|q| q.linker.is_none()) {
                ui.label(&q.code);
                ui.label(format!("{:.3}", q.clean));
                ui.label(format!("{:.3}", 100.0 * q.annual_yield));
                ui.label(format!("{:+.1}", q.z_bp));
                ui.label(format!("{:+.1}", q.par_bp));
                ui.label(format!("{:+.1}", q.proceeds_bp));
                ui.label(format!("{:+.1}", q.carry_bp));
                ui.end_row();
            }
        });
}

fn linkers(ui: &mut Ui, sheet: &BondSheet, pal: &Palette, pane: egui::Id) {
    ui.label(
        RichText::new(
            "LINKERS (real price and yield; cash BE = nominal - real, Fisher BE = \
             (1 + nominal)/(1 + real) - 1; DV01 in EUR per bp for 1mm, real face for the \
             linker, its comparator's beside it; iota = z-spread less its comparator's)",
        )
        .strong(),
    );
    Grid::new(pane.with("linkers"))
        .striped(true)
        .show(ui, |ui| {
            head(
                ui,
                pal,
                &[
                    "bond",
                    "index",
                    "ratio",
                    "real clean",
                    "cash",
                    "real %",
                    "adj %",
                    "cash BE bp",
                    "Fisher BE bp",
                    "Fisher-cash",
                    "real DV01",
                    "comp DV01",
                    "swap BE bp",
                    "iota z",
                    "iota par",
                    "iota proc",
                    "BE carry bp/m",
                ],
            );
            let linkers = sheet
                .quotes
                .iter()
                .filter_map(|q| Some((q, q.linker.as_ref()?)));
            for (q, l) in linkers {
                let comparator = |code: &str| sheet.get(code).map(|c: &BondQuote| c.par_bp);
                ui.label(&q.code);
                ui.label(match l.index {
                    LinkerIndex::HicpXt => "HICPxT",
                    LinkerIndex::FrCpiXt => "FRCPIxT",
                });
                ui.label(format!("{:.5}", l.ratio));
                ui.label(format!("{:.3}", q.clean));
                ui.label(format!("{:.3}", q.dirty));
                ui.label(format!("{:.3}", 100.0 * q.annual_yield));
                ui.label(format!("{:.3}", 100.0 * l.adjusted_yield));
                ui.label(format!("{:.1}", 1e4 * l.breakeven));
                ui.label(format!("{:.1}", 1e4 * l.fisher_breakeven));
                ui.label(format!("{:+.2}", 1e4 * (l.fisher_breakeven - l.breakeven)));
                ui.label(format!("{:.0}", l.real_dv01_per_mm));
                let dv01 = sheet.get(&l.comparator).map(|c| c.dv01_per_mm);
                ui.label(dv01.map_or("-".into(), |x| format!("{x:.0}")));
                ui.label(format!("{:.1}", 1e4 * l.swap_breakeven));
                ui.label(format!("{:+.1}", l.iota_bp));
                let par = comparator(&l.comparator).map(|c| q.par_bp - c);
                ui.label(par.map_or("-".into(), |x| format!("{x:+.1}")));
                ui.label(format!("{:+.1}", l.proceeds_iota_bp));
                ui.label(format!("{:+.1}", l.breakeven_carry_bp));
                ui.end_row();
            }
        });
}

fn packages(ui: &mut Ui, sheet: &BondSheet, pal: &Palette, pane: egui::Id) {
    ui.label(RichText::new("BREAKEVEN FLIES (adjusted, 2 × belly − wings)").strong());
    Grid::new(pane.with("flies")).striped(true).show(ui, |ui| {
        head(ui, pal, &["short", "belly", "long", "bp"]);
        for f in &sheet.flies {
            ui.label(&f.short);
            ui.label(&f.belly);
            ui.label(&f.long);
            ui.label(format!("{:+.1}", f.bp));
            ui.end_row();
        }
    });
    ui.label(RichText::new("FORWARD BREAKEVENS").strong());
    Grid::new(pane.with("forwards"))
        .striped(true)
        .show(ui, |ui| {
            head(ui, pal, &["near", "far", "bp"]);
            for f in &sheet.forwards {
                ui.label(&f.near);
                ui.label(&f.far);
                ui.label(format!("{:.1}", 1e4 * f.rate));
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{MacroPrint, PrintKind, SimTime};

    /// A French CPI flash 1.5 vs 1.0: the FR–EA spread +2.8 bp at 10y (0.806·35/10), shown.
    #[test]
    fn the_explanation_shows_the_fr_ea_move_of_a_french_cpi_print() {
        let row = |released| CalendarRow {
            t: SimTime::from_hms(8, 45, 0),
            print: MacroPrint {
                id: "FR".into(),
                kind: PrintKind::FrCpiFlash,
                actual: 1.5,
                consensus: 1.0,
                prior: 1.0,
            },
            released,
        };
        let text = explained(None, None, &[row(true)]);
        assert!(text.contains("FR–EA spread +2.8 bp at 10y"), "{text}");
        assert!(!explained(None, None, &[row(false)]).contains("FR–EA"));
    }
}
