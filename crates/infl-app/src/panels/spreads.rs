//! The broker's spreads and flies beside their implied price, and what only the outrights
//! imply: other spreads, flies and forwards.
//!
//! A click on a price of the broker's screen prepares the line that trades it in the command
//! bar; a click on the name shows its depth on the IDB panel. Each side of an implied price
//! crosses the outright market, as someone executing the legs separately would:
//!
//! - spread `AsBs`, bp, long minus short (PLAN.md §2.3): bid = bid(B) - offer(A),
//!   offer = offer(B) - bid(A);
//! - fly `AsBsCs`, bp, `2·B - A - C` (PLAN.md §2.3): bid = 2·bid(B) - offer(A) - offer(C),
//!   offer = 2·offer(B) - bid(A) - bid(C);
//! - forward `AYBY`, bp, see [`forward_zc`]: it rises with the long rate and falls
//!   with the short one, so bid = long bid over short offer, and conversely.

use egui::{Grid, Label, Rect, RichText, Role, ScrollArea, Sense, Ui, WidgetInfo};
use infl_core::{Bp8, FlyId, Instrument, Party, Side, SpreadId, Tenor};
use infl_curves::forward_zc;
use infl_guide::Spot;
use infl_sim::debrief::Product;
use infl_venue::Order;

use super::market::{Quote, ROW, change_colour, change_text, dash};
use super::{Viewer, spread_px};
use crate::marks::{self, Rank};
use crate::prefs::palette;

const PER_BP: f64 = Bp8::PER_BP as f64;
/// Ticks in a rate of 1 (100%).
const PER_RATE: f64 = 10_000.0 * PER_BP;

/// An instrument implied by outrights; tenors in years.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SpreadDef {
    Spread(u32, u32),
    Fly(u32, u32, u32),
    /// Starts in the first number of years and lasts the second.
    Forward(u32, u32),
}

const SPREADS: [SpreadDef; 7] = [
    SpreadDef::Spread(2, 5),
    SpreadDef::Spread(5, 10),
    SpreadDef::Spread(10, 30),
    SpreadDef::Spread(2, 10),
    SpreadDef::Spread(5, 30),
    SpreadDef::Spread(10, 20),
    SpreadDef::Spread(20, 30),
];
pub(super) const FLIES: [SpreadDef; 2] = [SpreadDef::Fly(2, 5, 10), SpreadDef::Fly(5, 10, 30)];
pub(super) const FORWARDS: [SpreadDef; 6] = [
    SpreadDef::Forward(1, 1),
    SpreadDef::Forward(2, 3),
    SpreadDef::Forward(5, 5),
    SpreadDef::Forward(10, 10),
    SpreadDef::Forward(5, 10),
    SpreadDef::Forward(10, 20),
];

impl SpreadDef {
    pub(super) fn name(self) -> String {
        match self {
            Self::Spread(a, b) => format!("{a}s{b}s"),
            Self::Fly(a, b, c) => format!("{a}s{b}s{c}s"),
            Self::Forward(a, n) => format!("{a}Y{n}Y FWD"),
        }
    }

    /// Implied prices; `quote` gives the outright of a tenor, `None` if not on screen.
    pub(super) fn price(self, quote: impl Fn(u32) -> Option<Quote>) -> Implied {
        let q = |years| quote(years).unwrap_or(Quote::NONE);
        match self {
            Self::Spread(a, b) => spread(&q(a), &q(b)),
            Self::Fly(a, b, c) => fly(&q(a), &q(b), &q(c)),
            Self::Forward(a, n) => match (Tenor::years(a), Tenor::years(a + n)) {
                (Some(s), Some(e)) => forward((s, &q(a)), (e, &q(a + n))),
                _ => Implied::default(),
            },
        }
    }
}

/// Implied prices, and the change, in bp.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Implied {
    bid: Option<f64>,
    mid: Option<f64>,
    offer: Option<f64>,
    pub(super) change_bp: Option<f64>,
}

impl Implied {
    /// Bid, mid, offer, change. Spreads are signed, forwards are rates.
    pub(super) fn cells(&self, signed: bool) -> [String; 4] {
        let price = |x: Option<f64>| {
            dash(x.map(|x| {
                if signed {
                    // Multiples of 1/16 bp are exact in thousandths before rounding.
                    format!("{:+.3}", (x * 1000.0).round() / 1000.0)
                } else {
                    // Adding zero takes the sign off a negative zero.
                    format!("{:.2}", (x * 100.0).round() / 100.0 + 0.0)
                }
            }))
        };
        [
            price(self.bid),
            price(self.mid),
            price(self.offer),
            dash(self.change_bp.map(change_text)),
        ]
    }
}

/// A linear combination of outrights, in bp: `(weight, outright)`. Each side of the
/// result takes the worse side of every leg.
fn package(legs: &[(f64, &Quote)]) -> Implied {
    let sum = |value: &dyn Fn(f64, &Quote) -> Option<f64>| {
        legs.iter()
            .map(|(w, q)| Some(w * value(*w, q)?))
            .sum::<Option<f64>>()
            .map(|ticks| ticks / PER_BP)
    };
    let side = |w: f64, q: &Quote, bid: bool| {
        if (w > 0.0) == bid {
            q.bid_ticks()
        } else {
            q.offer_ticks()
        }
    };
    let mid = sum(&|_, q| q.mid_ticks());
    let open = sum(&|_, q| q.open);
    Implied {
        bid: sum(&|w, q| side(w, q, true)),
        mid,
        offer: sum(&|w, q| side(w, q, false)),
        change_bp: mid.zip(open).map(|(m, o)| m - o),
    }
}

fn spread(short: &Quote, long: &Quote) -> Implied {
    package(&[(1.0, long), (-1.0, short)])
}

fn fly(short: &Quote, belly: &Quote, long: &Quote) -> Implied {
    package(&[(2.0, belly), (-1.0, short), (-1.0, long)])
}

fn forward(short: (Tenor, &Quote), long: (Tenor, &Quote)) -> Implied {
    let ((a, qa), (b, qb)) = (short, long);
    let rate = |za: Option<f64>, zb: Option<f64>| {
        forward_zc(a, za? / PER_RATE, b, zb? / PER_RATE).map(|f| f * 10_000.0)
    };
    let mid = rate(qa.mid_ticks(), qb.mid_ticks());
    let open = rate(qa.open, qb.open);
    Implied {
        bid: rate(qa.offer_ticks(), qb.bid_ticks()),
        mid,
        offer: rate(qa.bid_ticks(), qb.offer_ticks()),
        change_bp: mid.zip(open).map(|(m, o)| m - o),
    }
}

/// Columns of the broker's spreads: header and width in characters.
const TRADED: [(&str, usize); 8] = [
    ("", 7),
    ("mm", 3),
    ("bid", 7),
    ("offer", 7),
    ("mm", 3),
    ("imp bid", 7),
    ("imp off", 7),
    ("chg bp", 6),
];

/// One of the broker's spreads or flies.
struct Traded {
    id: Product,
    /// Best price and its whole size, and the size the player can trade there: none if the
    /// price is only the player's. Bid, then offer.
    best: [Option<(Bp8, i64, Option<i64>)>; 2],
    /// The player has orders, and whose price is at the top, by side.
    mine: bool,
    mine_at_top: [bool; 2],
    implied: Implied,
}

impl Traded {
    fn new(id: Product, tops: [Option<(Bp8, i64)>; 2], own: &[Order], implied: Implied) -> Self {
        let at = |side: Side, px: Bp8| {
            let here = own.iter().filter(|o| o.side == side && o.px == px);
            here.map(|o| o.size_mm).sum::<i64>()
        };
        let sides = [Side::Buy, Side::Sell];
        let best = [0, 1].map(|k| {
            let (px, mm) = tops[k]?;
            let others = mm - at(sides[k], px);
            Some((px, mm, (others > 0).then_some(others)))
        });
        let top = |k: usize| best[k].is_some_and(|(px, ..)| at(sides[k], px) > 0);
        Self {
            id,
            best,
            mine: !own.is_empty(),
            mine_at_top: [top(0), top(1)],
            implied,
        }
    }

    fn name(&self) -> String {
        format!("{}{}", self.id, if self.mine { "*" } else { "" })
    }

    /// The columns after the name.
    fn cells(&self) -> [String; 7] {
        let px = |k: usize| dash(self.best[k].map(|(p, ..)| spread_px(p)));
        let size = |k: usize| dash(self.best[k].map(|(_, mm, _)| mm.to_string()));
        let [bid, _, offer, change] = self.implied.cells(true);
        [size(0), px(0), px(1), size(1), bid, offer, change]
    }

    /// The line that trades at the bid (0) or the offer (1), if one can.
    fn order(&self, k: usize) -> Option<String> {
        let (_, _, others) = self.best[k]?;
        let verb = ["hit", "lift"][k];
        Some(format!("{verb} {} {}", self.id, others?))
    }
}

pub fn spreads(ui: &mut Ui, v: &mut Viewer<'_>) {
    let pal = palette(ui);
    let s = &*v.session;
    let quote = |years: u32| {
        let i = s
            .sim()
            .pillar_of(Instrument::HicpZc(Tenor::years(years)?))?;
        Some(Quote::of(s, i))
    };
    let of = |id: SpreadId| SpreadDef::Spread(id.short().n_years(), id.long().n_years());
    let of_fly = |id: FlyId| {
        let [a, b, c] = [id.short(), id.belly(), id.long()].map(Tenor::n_years);
        SpreadDef::Fly(a, b, c)
    };
    let (listed, listed_flies) = (s.sim().spreads(), s.sim().flies());
    let implied_only: Vec<SpreadDef> = SPREADS
        .into_iter()
        .filter(|d| !listed.iter().any(|id| of(*id) == *d))
        .collect();
    let implied_flies: Vec<SpreadDef> = FLIES
        .into_iter()
        .filter(|d| !listed_flies.iter().any(|id| of_fly(*id) == *d))
        .collect();
    let line = |id: Product, book: Option<&infl_venue::OrderBook>, def: SpreadDef| {
        let book = book?;
        Some(Traded::new(
            id,
            [Side::Buy, Side::Sell].map(|side| s.best(book, side)),
            &s.own_orders(book),
            def.price(quote),
        ))
    };
    let spreads = listed
        .iter()
        .filter_map(|id| line(Product::Spread(*id), s.sim().spread_book(*id), of(*id)));
    let flies = listed_flies.iter().filter_map(|id| {
        let mut t = line(Product::Fly(*id), s.sim().fly_book(*id), of_fly(*id))?;
        // Each side the better of the spread book and the outright legs, as the dealers hedge;
        // without the player's orders once closed, as `Session::best`.
        let over = s.is_over();
        let (bid, offer) = s.sim().implied_fly(*id, |p| !over || p != Party::Player);
        (t.implied.bid, t.implied.offer) = (bid.map(Bp8::as_bp), offer.map(Bp8::as_bp));
        Some(t)
    });
    let traded: Vec<Traded> = spreads.chain(flies).collect();
    let mut clicked = Clicked::default();
    ScrollArea::both().id_salt("spreads").show(ui, |ui| {
        traded_grid(ui, &traded, &mut clicked);
        ui.add_space(6.0);
        ui.label(RichText::new("implied by outrights").color(pal.dim))
            .on_hover_text(
                "Bid and offer cross the outright IDB market leg by leg. Flies are \
                 2 x belly - wings. A forward AYBY starts in A years and lasts B years: \
                 annual compounding, no seasonality.",
            );
        Grid::new("spreads")
            .striped(true)
            .num_columns(5)
            .min_row_height(ROW)
            .spacing([8.0, pal.gap])
            .show(ui, |ui| {
                section(ui, "SPREADS bp", &implied_only, &quote);
                section(ui, "FLIES bp", &implied_flies, &quote);
                section(ui, "FORWARDS bp", &FORWARDS, &quote);
            });
    });
    if let Some(k) = clicked.depth {
        v.wanted.idb = Some(v.session.sim().pillars().len() + k);
    }
    if let Some(line) = clicked.order {
        v.bar.set(line);
    }
}

/// What was clicked on the broker's screen.
#[derive(Default)]
struct Clicked {
    /// Index of the listed spread.
    depth: Option<usize>,
    order: Option<String>,
}

fn traded_grid(ui: &mut Ui, traded: &[Traded], clicked: &mut Clicked) {
    let pal = palette(ui);
    if traded.is_empty() {
        return;
    }
    // The name and prices of the spread and the fly the tutorial trades.
    let (mut spread, mut fly) = (Rect::NOTHING, Rect::NOTHING);
    ui.label(RichText::new("SPREADS bp, broker's screen and implied").color(pal.dim))
        .on_hover_text(
            "Long tenor less short one; size of the long leg, EUR mm. A fly is 2 x belly - \
             wings; size of the belly, each wing half its DV01. Click a price to prepare the \
             trade, a name to see its depth and post. * you have orders.",
        );
    Grid::new("traded")
        .striped(true)
        .num_columns(TRADED.len())
        .min_row_height(ROW)
        .min_col_width(0.0)
        .spacing([8.0, pal.gap])
        .show(ui, |ui| {
            for (h, w) in TRADED {
                ui.label(RichText::new(format!("{h:>w$}")).color(pal.dim));
            }
            ui.end_row();
            for (n, t) in traded.iter().enumerate() {
                let name = format!("{:<w$}", t.name(), w = TRADED[0].1);
                let name = Label::new(RichText::new(name).strong())
                    .selectable(false)
                    .sense(Sense::click());
                let r = ui
                    .add(name)
                    .on_hover_text("click: depth, and where to post");
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, t.name()));
                if r.clicked() {
                    clicked.depth = Some(n);
                }
                let mut prices = r.rect;
                for (c, (text, (_, w))) in t.cells().iter().zip(&TRADED[1..]).enumerate() {
                    let rich = RichText::new(format!("{text:>w$}", w = *w));
                    match c {
                        1 | 2 => prices = prices.union(price(ui, t, c - 1, text, rich, clicked)),
                        4 | 5 => {
                            ui.label(rich.color(pal.dim));
                        }
                        6 => {
                            ui.label(rich.color(change_colour(&pal, t.implied.change_bp)));
                        }
                        _ => {
                            ui.label(rich);
                        }
                    }
                }
                match (t.id, t.id.to_string().as_str()) {
                    (Product::Fly(_), "5s10s30s") => fly = prices,
                    (Product::Spread(_), "5s10s") => spread = prices,
                    _ => {}
                }
                ui.end_row();
            }
        });
    for (spot, row) in [(Spot::Spread, spread), (Spot::Flies, fly)] {
        if row.is_positive() {
            // Pointed at only when the whole row is in sight.
            let seen = ui.clip_rect().contains_rect(row);
            let at = if seen { row } else { Rect::NOTHING };
            marks::reveal(ui, spot, Rank::First, at, row);
        }
    }
}

/// The bid (`k` 0) or the offer (1) of the broker's screen, and where it is.
fn price(
    ui: &mut Ui,
    t: &Traded,
    k: usize,
    text: &str,
    rich: RichText,
    clicked: &mut Clicked,
) -> Rect {
    let pal = palette(ui);
    let colour = if t.mine_at_top[k] {
        pal.mine
    } else {
        pal.strong
    };
    let rich = rich.strong().color(colour);
    let order = t.order(k);
    let sense = match order {
        Some(_) => Sense::click(),
        None => Sense::hover(),
    };
    let hint = match &order {
        Some(line) => format!("click: {line}"),
        None if t.best[k].is_some() => "your order".into(),
        None => "no price".into(),
    };
    let r = ui
        .add(Label::new(rich).selectable(false).sense(sense))
        .on_hover_text(hint);
    let side = ["bid", "offer"][k];
    let label = format!("{} {side} {text}", t.id);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, order.is_some(), &label));
    if r.clicked() && order.is_some() {
        clicked.order = order;
    }
    r.rect
}

fn section(ui: &mut Ui, title: &str, defs: &[SpreadDef], quote: &impl Fn(u32) -> Option<Quote>) {
    let pal = palette(ui);
    ui.label(
        RichText::new(format!("{title:<10}"))
            .color(pal.dim)
            .strong(),
    );
    for h in ["bid", "MID", "offer", "chg bp"] {
        ui.label(RichText::new(format!("{h:>8}")).color(pal.dim));
    }
    ui.end_row();
    for d in defs {
        let p = d.price(quote);
        ui.label(RichText::new(d.name()).strong());
        let cells = p.cells(!matches!(d, SpreadDef::Forward(..)));
        for (c, text) in cells.iter().enumerate() {
            let t = RichText::new(format!("{text:>8}"));
            ui.label(match c {
                1 => t.strong().color(pal.strong),
                3 => t.color(change_colour(&pal, p.change_bp)),
                _ => t,
            });
        }
        ui.end_row();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(bid: Option<i64>, offer: Option<i64>, open: Option<f64>) -> Quote {
        Quote {
            bid: bid.map(|p| (Bp8(p), 25)),
            offer: offer.map(|p| (Bp8(p), 25)),
            open,
        }
    }

    fn two_way(bid: i64, offer: i64, open: f64) -> Quote {
        quote(Some(bid), Some(offer), Some(open))
    }

    #[track_caller]
    fn near(got: Option<f64>, want: f64) {
        let got = got.expect("a value");
        assert!((got - want).abs() < 1e-9, "{got} vs {want}");
    }

    fn y(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    // Golden 5s10s, ticks of 1/8 bp. 5y 207.000 / 207.500 = 1656 / 1660 (open 1652);
    // 10y 209.000 / 209.625 = 1672 / 1677 (open 1672).
    // bid   = bid(10y) - offer(5y) = 1672 - 1660 = 12 ticks = 1.500 bp
    // offer = offer(10y) - bid(5y) = 1677 - 1656 = 21 ticks = 2.625 bp
    // mid   = 1674.5 - 1658 = 16.5 ticks = 2.0625 bp
    // open  = 1672 - 1652 = 20 ticks = 2.5 bp, change = -0.4375 bp
    #[test]
    fn golden_spread() {
        let five = two_way(1656, 1660, 1652.0);
        let ten = two_way(1672, 1677, 1672.0);
        let s = spread(&five, &ten);
        near(s.bid, 1.5);
        near(s.offer, 2.625);
        near(s.mid, 2.0625);
        near(s.change_bp, -0.4375);
    }

    // Golden 2s5s10s = 2·5y - 2y - 10y. 2y 1800 / 1804 (open 1800), 5y 1656 / 1660
    // (open 1652), 10y 1672 / 1677 (open 1672).
    // bid   = 2·1656 - 1804 - 1677 = -169 ticks = -21.125 bp
    // offer = 2·1660 - 1800 - 1672 = -152 ticks = -19.000 bp
    // mid   = 2·1658 - 1802 - 1674.5 = -160.5 ticks = -20.0625 bp
    // open  = 2·1652 - 1800 - 1672 = -168 ticks = -21 bp, change = +0.9375 bp
    #[test]
    fn golden_fly() {
        let two = two_way(1800, 1804, 1800.0);
        let five = two_way(1656, 1660, 1652.0);
        let ten = two_way(1672, 1677, 1672.0);
        let f = fly(&two, &five, &ten);
        near(f.bid, -21.125);
        near(f.offer, -19.0);
        near(f.mid, -20.0625);
        near(f.change_bp, 0.9375);
    }

    // Golden 1y1y, bp. 1y 199.5 / 200.5 (1596 / 1604 ticks), 2y 299.5 / 300.5
    // (2396 / 2404); mids 200 and 300 bp, i.e. rates of 2% and 3%.
    // mid   = 1.03² / 1.02 - 1 = 400.980392156863 bp
    // bid   = bid(2y) over offer(1y): 1.02995² / 1.02005 - 1
    //       = 1.0607970025 / 1.02005 - 1 = 399.460835253174 bp
    // offer = offer(2y) over bid(1y): 1.03005² / 1.01995 - 1
    //       = 1.0610030025 / 1.01995 - 1 = 402.500147066033 bp
    // open  = both at 200 bp: 200 bp, so the change is 200.980392156863 bp.
    #[test]
    fn golden_forward() {
        let one = two_way(1596, 1604, 1600.0);
        let two = two_way(2396, 2404, 1600.0);
        let f = forward((y(1), &one), (y(2), &two));
        near(f.mid, 400.980_392_156_863);
        near(f.bid, 399.460_835_253_174);
        near(f.offer, 402.500_147_066_033);
        near(f.change_bp, 200.980_392_156_863);
    }

    // Each side stands alone: without the 5y offer there is no spread bid, hence no mid
    // and no change, but the offer (10y offer, 5y bid) is still there.
    #[test]
    fn a_missing_leg_side_gives_dashes() {
        let five = quote(Some(1656), None, Some(1652.0));
        let ten = two_way(1672, 1677, 1672.0);
        let s = spread(&five, &ten);
        assert!(s.bid.is_none() && s.mid.is_none() && s.change_bp.is_none());
        near(s.offer, 2.625);
        assert_eq!(s.cells(true), ["-", "-", "+2.625", "-"].map(String::from));

        let f = forward((y(5), &five), (y(10), &ten));
        assert!(f.bid.is_none() && f.mid.is_none() && f.change_bp.is_none());
        assert!(f.offer.is_some());

        let two = two_way(1800, 1804, 1800.0);
        let f = fly(&two, &five, &ten);
        assert!(f.offer.is_none() && f.mid.is_none());
        near(f.bid, -21.125);

        let none = quote(None, None, None);
        assert_eq!(spread(&none, &none).cells(true), ["-"; 4]);
    }

    // Forwards are rates in bp, unsigned, to the hundredth; none reads "-0.00".
    #[test]
    fn forward_cells_are_in_bp() {
        for (x, want) in [
            (400.980_392, "400.98"),
            (-12.345_6, "-12.35"),
            (-0.001, "0.00"),
        ] {
            let f = Implied {
                mid: Some(x),
                ..Implied::default()
            };
            assert_eq!(f.cells(false)[1], want);
        }
    }

    // Half-tick mids round away from zero: 16.8125 and 18.9375 bp, and negatives alike.
    #[test]
    fn half_tick_spreads_round_the_same_way() {
        for (x, want) in [
            (16.8125, "+16.813"),
            (18.9375, "+18.938"),
            (-16.8125, "-16.813"),
        ] {
            let s = Implied {
                mid: Some(x),
                ..Implied::default()
            };
            assert_eq!(s.cells(true)[1], want);
        }
    }

    // Prices without an opening mid have no change.
    #[test]
    fn no_open_no_change() {
        let five = quote(Some(1656), Some(1660), None);
        let s = spread(&five, &two_way(1672, 1677, 1672.0));
        near(s.mid, 2.0625);
        assert!(s.change_bp.is_none());
    }

    #[test]
    fn names() {
        assert_eq!(SpreadDef::Spread(2, 5).name(), "2s5s");
        assert_eq!(SpreadDef::Fly(5, 10, 30).name(), "5s10s30s");
        // Starts in 10 years, lasts 20: the 10y and the 30y.
        assert_eq!(SpreadDef::Forward(10, 20).name(), "10Y20Y FWD");
    }
}
