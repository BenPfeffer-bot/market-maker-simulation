//! The market's numbers as the lessons use them.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use infl_core::{Bp8, Instrument, Tenor, YearMonth};
use infl_curves::reference::{daily_reference, reference_months};
use infl_curves::releases::hicp_final_release;
use infl_curves::{FixingSeries, InflationCurve, Seasonality};
use infl_implied::{Product, Pv01};
use infl_pricing::bond::settlement;
use infl_pricing::{Direction, Zcis};

use super::bp;
use super::linkers::linker_dv01_per_mm;
use crate::content::amount;
use crate::view::DeskView;

/// What the lessons look at: mids, prices and DV01 by tenor. An empty screen gives an example.
#[derive(Clone, Debug, PartialEq)]
pub struct Numbers {
    touch: BTreeMap<Tenor, (f64, f64)>,
    pv01: Pv01,
    live: bool,
}

/// Tenors a lesson cannot do without.
const NEEDED: [u32; 4] = [2, 5, 10, 30];

/// The zero-par lesson's conclusion on the screen's curve: rising before ten years, falling,
/// on both sides of the 10y.
const ZERO_PAR: [&str; 3] = [
    "tous les taux d'avant dix ans sont sous le 10y, donc un titre à coupons de dix ans montre un breakeven sous le zéro-coupon 10y, sans que personne se trompe.",
    "tous les taux d'avant dix ans sont au-dessus du 10y, donc un titre à coupons de dix ans montre un breakeven au-dessus du zéro-coupon 10y, sans que personne se trompe.",
    "des taux d'avant dix ans sont au-dessus du 10y, d'autres en dessous : seuls les flux, chaque taux pesé par son paiement, disent de quel côté du zéro-coupon 10y tombe un titre à coupons de dix ans.",
];

fn years(n: u32) -> Tenor {
    Tenor::years(n).unwrap_or(Tenor::years(1).expect("one year"))
}

impl Numbers {
    /// `touch`: bid and offer in bp by tenor; `pv01`: EUR/bp per million.
    pub fn new(touch: BTreeMap<Tenor, (f64, f64)>, pv01: Pv01) -> Self {
        let has = |n: &u32| touch.contains_key(&years(*n)) && pv01.contains_key(&years(*n));
        if NEEDED.iter().all(has) {
            Self {
                touch,
                pv01,
                live: true,
            }
        } else {
            Self::example()
        }
    }

    /// Synthetic levels and DV01, when the screen is empty.
    pub fn example() -> Self {
        let mids = [(2, 200.0), (5, 205.0), (9, 209.0), (10, 210.0), (30, 223.0)];
        let pv01 = [
            (2, 195.0),
            (5, 480.0),
            (9, 840.0),
            (10, 920.0),
            (30, 2_430.0),
        ];
        Self {
            touch: mids
                .into_iter()
                .map(|(n, z)| (years(n), (z - 0.5, z + 0.5)))
                .collect(),
            pv01: pv01.into_iter().map(|(n, x)| (years(n), x)).collect(),
            live: false,
        }
    }

    /// What the desk has before the eyes.
    pub fn of(v: &DeskView) -> Self {
        let mut touch = BTreeMap::new();
        let mut pv01 = BTreeMap::new();
        for (instr, (bid, offer)) in &v.touch {
            // The lessons are on the EA swap curve only.
            let Instrument::HicpZc(t) = instr else {
                continue;
            };
            touch.insert(*t, (bid.as_bp(), offer.as_bp()));
            pv01.insert(*t, v.book.pv01_table().get(*t));
        }
        Self::new(touch, pv01)
    }

    /// The numbers are the market's.
    pub fn live(&self) -> bool {
        self.live
    }

    pub fn pv01(&self) -> &Pv01 {
        &self.pv01
    }

    /// Mid of a tenor: a straight line between its neighbours by years, flat beyond.
    pub fn mid(&self, t: Tenor) -> Option<f64> {
        let mids: BTreeMap<Tenor, f64> = self
            .touch
            .iter()
            .map(|(t, (b, o))| (*t, (b + o) / 2.0))
            .collect();
        interpolate(&mids, t)
    }

    /// Where a ten-year coupon bond's breakeven, an average of the zero-coupon rates of its
    /// dates, sits against the 10y: under it when every tenor of the screen before ten years is
    /// under the 10y (the mids are straight lines between them, flat before), above when every
    /// one is above, and only the flows tell otherwise.
    fn zero_par(&self) -> &'static str {
        let ten = years(10);
        let Some(z10) = self.mid(ten) else {
            return ZERO_PAR[2];
        };
        let before: Vec<f64> = self
            .touch
            .range(..ten)
            .filter_map(|(t, _)| self.mid(*t))
            .collect();
        if before.iter().all(|z| *z < z10) {
            ZERO_PAR[0]
        } else if before.iter().all(|z| *z > z10) {
            ZERO_PAR[1]
        } else {
            ZERO_PAR[2]
        }
    }

    /// Values of the placeholders of the lessons.
    pub fn vars(&self) -> BTreeMap<String, String> {
        let z = |n: u32| self.mid(years(n)).unwrap_or(0.0);
        let touch = |n: u32| {
            self.touch
                .get(&years(n))
                .copied()
                .unwrap_or((z(n) - 0.5, z(n) + 0.5))
        };
        let pv = |n: u32| self.pv01.get(&years(n)).copied().unwrap_or(1.0);
        let level = |p: Product| p.level(|t| self.mid(t)).unwrap_or(0.0);
        let spread = Product::spread(years(10), years(30));
        let spread = spread.map_or(0.0, level);
        let fly = Product::fly(years(5), years(10), years(30)).map_or(0.0, level);
        let forward = Product::forward(years(10), years(20));
        let at = |p: Option<Product>| p.map_or(0.0, level);
        let weights = forward.and_then(|p| p.weights(|t| self.mid(t)));
        let weight = |n: usize| weights.as_ref().map_or(0.0, |w| w[n].1);
        let cap = |n: u32| ((1.0 + z(n) / 10_000.0).powi(n as i32) - 1.0) * 100.0;
        let mm10 = (25.0 * pv(30) / pv(10)).round();
        let belly = 25.0 * pv(10);
        let wing = |n: u32| (belly / 2.0 / pv(n)).round().max(1.0);
        // An inflation that leaves a 10y holder flat: the forward 9y1y.
        let breakeven = Product::forward(years(9), years(1));
        let (bid10, offer10) = touch(10);
        let (bid30, offer30) = touch(30);
        let pairs: Vec<(&str, String)> = vec![
            ("z2", bp(z(2))),
            ("z5", bp(z(5))),
            ("z9", bp(z(9))),
            ("z10", bp(z(10))),
            ("z30", bp(z(30))),
            ("bid10", bp(bid10)),
            ("offer10", bp(offer10)),
            ("bid30", bp(bid30)),
            ("offer30", bp(offer30)),
            ("cap10", format!("{:.1}", cap(10))),
            ("cap30", format!("{:.1}", cap(30))),
            ("pv2", amount(pv(2))),
            ("pv5", amount(pv(5))),
            ("pv10", amount(pv(10))),
            ("pv30", amount(pv(30))),
            ("dv30", amount(25.0 * pv(30))),
            ("mm10", format!("{mm10:.0}")),
            ("s1030", bp(spread)),
            ("s1030_bid", bp(bid30 - offer10)),
            ("s1030_offer", bp(offer30 - bid10)),
            ("fly51030", bp(fly)),
            ("dvbelly", amount(belly)),
            ("wing5", format!("{:.0}", wing(5))),
            ("wing30", format!("{:.0}", wing(30))),
            ("f1020", bp(at(forward))),
            ("w_long", format!("{:.2}", weight(1))),
            ("w_short", format!("{:.2}", -weight(0))),
            ("impl_bid30", bp(bid10 + (bid30 - offer10))),
            ("lock10", bp(offer30 - spread)),
            ("roll", format!("{:.2}", 9.0 * (z(9) - z(10)))),
            ("breakeven", bp(at(breakeven))),
            ("s510", bp(z(10) - z(5))),
            ("zero_par", self.zero_par().to_owned()),
            ("hedge_swap_dv", amount(25.0 * pv(10))),
            ("hedge_linker_dv", amount(linker_dv01_per_mm())),
            (
                "hedge_mm",
                format!("{:.0}", 25.0 * pv(10) / linker_dv01_per_mm()),
            ),
        ];
        pairs
            .into_iter()
            .chain(BOND_FACTS.iter().cloned())
            .chain(INDEX_FACTS.iter().cloned())
            .map(|(name, value)| (name.to_owned(), value))
            .collect()
    }
}

/// The euro-area HICPxT and the French CPI ex-tobacco as the desk loads them, Eurostat and
/// INSEE (`data/fixings/SOURCES.md`).
pub(super) const HICPXT: &str = include_str!("../../../../data/fixings/hicpxt_ea_i15.csv");
pub(super) const FRCPIXT: &str = include_str!("../../../../data/fixings/frcpixt_fr_i15.csv");

/// The day of the shipped scenario, `scenarios/2026-03-03`: the lessons on the index work on it.
pub(super) fn lesson_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, 3).expect("a date")
}

/// Years of monthly changes the desk estimates seasonality on, as `infl-app` does.
pub(super) const SEASONAL_YEARS: u32 = 10;

pub(super) const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

/// « janvier 2026 ».
pub(super) fn month_name(m: YearMonth) -> String {
    format!("{} {}", MONTHS[m.month() as usize - 1], m.year())
}

/// « de janvier 2026 », « d'août 2026 ».
pub(super) fn of_month(m: YearMonth) -> String {
    let name = month_name(m);
    if name.starts_with(['a', 'o']) {
        format!("d'{name}")
    } else {
        format!("de {name}")
    }
}

/// « 1er mars 2026 », « 5 mars 2026 ».
pub(super) fn date_name(d: NaiveDate) -> String {
    let day = match d.day() {
        1 => "1er".to_owned(),
        n => n.to_string(),
    };
    format!("{day} {} {}", MONTHS[d.month0() as usize], d.year())
}

/// A curve that only reads published months: the pillar is never reached.
pub(super) fn published(fixings: FixingSeries) -> InflationCurve {
    let (last, _) = fixings.last().expect("at least one fixing");
    InflationCurve::new(last, vec![(years(1), 0.0)], Seasonality::none(), fixings)
        .expect("the last fixing is the base")
}

/// The figures of the lessons on the index, worked by the engine on the shipped fixings. The
/// same whatever the screen.
static BOND_FACTS: LazyLock<Vec<(&'static str, String)>> =
    LazyLock::new(super::linkers::bond_facts);

static INDEX_FACTS: LazyLock<Vec<(&'static str, String)>> = LazyLock::new(index_facts);

fn index_facts() -> Vec<(&'static str, String)> {
    // Only what was published on the lesson day, as the desk sees it.
    let known = super::linkers::known(HICPXT);
    let (hicp, s) = (known.fixings, known.seasonality);
    let fr = super::linkers::known(FRCPIXT).fixings;
    // Both indices on the last month they both have, and their change over twelve months, in %.
    let month = hicp
        .last()
        .expect("fixings")
        .0
        .min(fr.last().expect("fixings").0);
    let on = |s: &FixingSeries| {
        let x = s.get(month).expect("published");
        let before = s.get(month.add_months(-12)).expect("a year of fixings");
        (x, (x / before - 1.0) * 100.0)
    };
    let (h_last, h_yoy) = on(&hicp);
    let (f_last, f_yoy) = on(&fr);
    // A linker bought on the lesson day settles two days later and reads an interpolated
    // reference; a swap traded the same day takes one month's index, no interpolation.
    let day = lesson_day();
    let settle = settlement(day);
    let (first, second, weight) = reference_months(settle);
    let at = |m: YearMonth| hicp.get(m).expect("published");
    let reference = daily_reference(&published(hicp.clone()), settle).expect("published");
    let swap = Zcis::spot_start(day, years(10), Bp8(0), 1, Direction::PayFixed);
    let base = swap.base_month();
    let pct = |x: f64| format!("{:.2}", x * 100.0);
    let december = YearMonth::new(day.year() - 1, 12).expect("december");
    // Log changes add up; the index moves by e^sum − 1.
    let to_june = s.cumulative(december, YearMonth::new(day.year(), 6).expect("june"));
    let june_rise = to_june.exp_m1();
    let release = |m: YearMonth| hicp_final_release(m).map_or_else(String::new, date_name);
    vec![
        ("index_month", month_name(month)),
        ("hicp_last", format!("{h_last:.2}")),
        ("hicp_yoy", format!("{h_yoy:.2}")),
        ("fr_last", format!("{f_last:.2}")),
        ("fr_yoy", format!("{f_yoy:.2}")),
        ("day", date_name(day)),
        ("settle", date_name(settle)),
        ("ref_first_of", of_month(first)),
        ("ref_second_of", of_month(second)),
        ("ref_first", format!("{:.2}", at(first))),
        ("ref_second", format!("{:.2}", at(second))),
        ("ref_weight", format!("{weight:.4}")),
        ("ref_index", format!("{reference:.5}")),
        ("swap_base_of", of_month(base)),
        ("swap_base", format!("{:.2}", at(base))),
        ("swap_end_of", of_month(swap.end_month())),
        ("season_years", SEASONAL_YEARS.to_string()),
        ("season_jan", pct(s.factor(1))),
        ("season_mar", pct(s.factor(3))),
        ("season_jul", pct(s.factor(7))),
        ("season_june", pct(june_rise)),
        ("season_be2", format!("{:.0}", to_june * 10_000.0 / 2.0)),
        ("release_second", release(second)),
        ("release_next", release(second.add_months(1))),
        ("release_next_of", of_month(second.add_months(1))),
    ]
}

fn interpolate(mids: &BTreeMap<Tenor, f64>, t: Tenor) -> Option<f64> {
    let before = mids.range(..=t).next_back();
    let after = mids.range(t..).next();
    let years = |t: &Tenor| f64::from(t.n_years());
    Some(match (before, after) {
        (Some((a, x)), Some((b, y))) if a < b => {
            x + (y - x) * (years(&t) - years(a)) / (years(b) - years(a))
        }
        (Some((_, x)), _) | (None, Some((_, x))) => *x,
        (None, None) => return None,
    })
}
