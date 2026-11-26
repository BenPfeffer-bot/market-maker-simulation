//! Instrument sheets: one page per index and per listed instrument. What it is, its
//! conventions with their public sources, fixings, seasonality, dates to come.
//!
//! Conventions are those of the code (`infl-pricing` `zcis`, `infl-curves` `inflation`); the
//! dates are computed by it. Fixings are the ones known on the morning of the day.

use egui::{Grid, Id, RichText, ScrollArea, Ui};
use infl_core::{Bp8, SpreadId, Tenor, YearMonth};
use infl_curves::FixingSeries;
use infl_curves::releases::hicp_final_release;
use infl_pricing::{Direction, Zcis};
use infl_scenario::calendar::{NaiveDate, day_label};
use serde::{Deserialize, Serialize};

use super::Viewer;
use super::link::source_link;
use crate::prefs::palette;
use crate::reference::{Reference, SEASONAL_YEARS};

/// Fixings listed.
const FIXINGS: usize = 13;

const EUROSTAT: &str = "https://ec.europa.eu/eurostat/web/hicp";
const EUROSTAT_PROTOCOL: &str = "https://ec.europa.eu/eurostat/web/hicp/information-data";
const TARGET: &str = "https://www.ecb.europa.eu/paym/target/html/index.en.html";

/// The page of a sheet panel, by name: `HICPxT`, `10y`, `2s10s`. Another name: the index.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetView {
    pub page: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Index,
    Outright(Tenor),
    Spread(SpreadId),
}

impl Page {
    fn name(self) -> String {
        match self {
            Page::Index => "HICPxT".into(),
            Page::Outright(t) => t.to_string(),
            Page::Spread(s) => s.to_string(),
        }
    }
}

fn pages(tenors: &[Tenor], spreads: &[SpreadId]) -> Vec<Page> {
    let mut out = vec![Page::Index];
    out.extend(tenors.iter().map(|t| Page::Outright(*t)));
    out.extend(spreads.iter().map(|s| Page::Spread(*s)));
    out
}

pub fn sheet(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut SheetView, pane: Id) {
    let s = &*v.session;
    let all = pages(s.sim().pillars(), &s.sim().spreads());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for p in &all {
            let name = p.name();
            let on = view.page == name || (*p == Page::Index && view.page.is_empty());
            if ui.selectable_label(on, &name).clicked() {
                view.page = name;
            }
        }
    });
    ui.separator();
    let page = all
        .iter()
        .find(|p| p.name() == view.page)
        .copied()
        .unwrap_or(Page::Index);
    let day = s.scenario().date;
    ScrollArea::vertical()
        .id_salt(pane.with(("sheet", page.name())))
        .auto_shrink(false)
        .show(ui, |ui| match page {
            Page::Index => index(ui, s.reference(), day),
            Page::Outright(t) => outright(ui, s.reference(), day, t),
            Page::Spread(id) => spread(ui, s.reference(), day, id),
        });
}

fn heading(ui: &mut Ui, text: &str) {
    let pal = palette(ui);
    ui.add_space(4.0);
    ui.label(RichText::new(text).color(pal.dim));
}

fn facts(ui: &mut Ui, id: &str, rows: &[(&str, String)]) {
    let pal = palette(ui);
    Grid::new(id)
        .striped(true)
        .num_columns(2)
        .spacing([10.0, pal.gap])
        .show(ui, |ui| {
            for (name, value) in rows {
                ui.label(RichText::new(*name).color(pal.dim));
                ui.label(value);
                ui.end_row();
            }
        });
}

fn index(ui: &mut Ui, r: &Reference, day: NaiveDate) {
    ui.label(RichText::new("HICPxT: euro-area HICP, all items without tobacco").strong());
    ui.label(
        "The index the swaps of this desk fix on: harmonised consumer prices of the euro area, \
         tobacco left out, not seasonally adjusted, changing composition. Published monthly \
         with the final HICP; the flash gives rates, not this index.",
    );
    heading(ui, "CONVENTIONS");
    facts(
        ui,
        "index facts",
        &[
            ("publisher", "Eurostat, 11:00 CET/CEST".into()),
            (
                "release",
                "final, about mid month after; set once for swaps".into(),
            ),
            (
                "reference",
                "2015 = 100 in this file (2025 = 100 since February 2026)".into(),
            ),
            (
                "lag in swaps",
                "3 months, whole month, no interpolation".into(),
            ),
        ],
    );
    source_link(ui, EUROSTAT);
    fixings(ui, &r.fixings);
    seasonality(ui, r);
    upcoming(ui, r, day);
}

/// The swap traded on `day`. Its rate and size do not matter to its dates.
fn swap(day: NaiveDate, t: Tenor) -> Zcis {
    Zcis::spot_start(day, t, Bp8(0), 1, Direction::PayFixed)
}

/// Dates and fixings of a swap traded on `day`.
fn outright_facts(r: &Reference, day: NaiveDate, t: Tenor) -> Vec<(&'static str, String)> {
    let z = swap(day, t);
    let fixing = |m: YearMonth| match r.fixings.get(m) {
        Some(x) => format!("{m}: {x:.2}"),
        None => format!("{m}: not published"),
    };
    vec![
        ("trade date", z_day(day)),
        ("effective", format!("{} (T+2 TARGET)", z_day(z.effective))),
        ("maturity", format!("{} (unadjusted)", z_day(z.maturity()))),
        (
            "payment",
            format!("{} (modified following)", z_day(z.payment_date())),
        ),
        ("base fixing", fixing(z.base_month())),
        ("end fixing", fixing(z.end_month())),
        (
            "inflation leg",
            "N x (I end / I base - 1), once, at maturity".into(),
        ),
        (
            "fixed leg",
            format!("N x ((1 + K)^{} - 1), once, at maturity", t.n_years()),
        ),
        ("quote", "K in bp, tick 1/8 bp; buy = pay fixed".into()),
    ]
}

fn z_day(d: NaiveDate) -> String {
    d.format("%a %-d %b %Y").to_string()
}

fn outright(ui: &mut Ui, r: &Reference, day: NaiveDate, t: Tenor) {
    ui.label(RichText::new(format!("HICPxT zero-coupon swap, {t}")).strong());
    ui.label(
        "One exchange at maturity: the growth of the index against a fixed rate compounded \
         yearly. Long inflation = pays fixed.",
    );
    heading(ui, "CONVENTIONS AND DATES, traded today");
    facts(ui, "outright facts", &outright_facts(r, day, t));
    ui.label("Interbank practice as in the ISDA 2008 Inflation Derivatives Definitions; TARGET:");
    source_link(ui, TARGET);
    fixings(ui, &r.fixings);
    if let Some(s) = &r.seasonality {
        let base = swap(day, t).base_month();
        heading(ui, "SEASONALITY");
        ui.label(format!(
            "Base month {base}: factor of its calendar month {:+.2}% of index. Base and end \
             months are the same month of the year, so a whole-year swap carries none; a \
             broken date does.",
            s.factor(base.month()) * 100.0
        ));
    }
    upcoming(ui, r, day);
}

fn spread(ui: &mut Ui, r: &Reference, day: NaiveDate, id: SpreadId) {
    ui.label(RichText::new(format!("{id}: HICPxT ZC spread")).strong());
    ui.label(format!(
        "{} less {}, in bp. Buying it is a steepener: long inflation in the {}, short in the \
         {}. Both swaps fix on the same base month; the short leg is sized to the DV01 of the \
         long one.",
        id.long(),
        id.short(),
        id.long(),
        id.short()
    ));
    for t in [id.short(), id.long()] {
        heading(ui, &format!("LEG {t}"));
        facts(ui, &format!("leg {t}"), &outright_facts(r, day, t));
    }
    upcoming(ui, r, day);
}

/// Last levels, with the changes a trader reads.
fn fixings(ui: &mut Ui, f: &FixingSeries) {
    heading(ui, "FIXINGS, known this morning");
    Grid::new("fixings")
        .striped(true)
        .num_columns(4)
        .spacing([12.0, 1.0])
        .show(ui, |ui| {
            for h in ["month", "index", "m/m", "y/y"] {
                ui.label(RichText::new(h).color(palette(ui).dim));
            }
            ui.end_row();
            for [m, level, mm, yy] in fixing_rows(f) {
                for cell in [m, level, mm, yy] {
                    ui.label(RichText::new(cell).monospace());
                }
                ui.end_row();
            }
        });
}

/// Newest first.
fn fixing_rows(f: &FixingSeries) -> Vec<[String; 4]> {
    let all: Vec<(YearMonth, f64)> = f.iter().collect();
    all.iter()
        .rev()
        .take(FIXINGS)
        .map(|(m, x)| {
            let change = |n: i32| {
                f.get(m.add_months(-n)).map_or_else(
                    || "-".to_string(),
                    |old| format!("{:+.1}%", (x / old - 1.0) * 100.0),
                )
            };
            [m.to_string(), format!("{x:.2}"), change(1), change(12)]
        })
        .collect()
}

fn seasonality(ui: &mut Ui, r: &Reference) {
    let Some(s) = &r.seasonality else {
        return;
    };
    heading(ui, "SEASONALITY, % of index by calendar month");
    ui.label(format!(
        "Mean monthly change of the last {SEASONAL_YEARS} years less the trend; the twelve sum \
         to zero."
    ));
    Grid::new("seasonality")
        .num_columns(6)
        .spacing([12.0, 1.0])
        .show(ui, |ui| {
            for m in 1..=12_u32 {
                let name = MONTHS[m as usize - 1];
                let text = format!("{name} {:+.2}", s.factor(m) * 100.0);
                ui.label(RichText::new(text).monospace());
                if m % 6 == 0 {
                    ui.end_row();
                }
            }
        });
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The next finals, which set the index: `(month, day)`, at most two.
fn next_finals(f: &FixingSeries, day: NaiveDate) -> Vec<(YearMonth, NaiveDate)> {
    let Some((last, _)) = f.last() else {
        return Vec::new();
    };
    (1..=3)
        .map(|k| last.add_months(k))
        .filter_map(|m| Some((m, hicp_final_release(m)?)))
        .filter(|(_, d)| *d > day)
        .take(2)
        .collect()
}

fn upcoming(ui: &mut Ui, r: &Reference, day: NaiveDate) {
    heading(ui, "DATES TO COME");
    for (m, d) in next_finals(&r.fixings, day) {
        ui.label(format!(
            "{}  HICPxT of {m}, with the final HICP, 11:00",
            day_label(d)
        ));
    }
    ui.label("Flashes and the other releases are in the macro calendar.");
    source_link(ui, EUROSTAT_PROTOCOL);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate {
        "2026-03-03".parse().unwrap()
    }
    fn y(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }
    fn series() -> FixingSeries {
        FixingSeries::from_csv_str(
            "month,index\n2025-01,100.0\n2025-11,128.68\n2025-12,128.91\n2026-01,102.0\n",
        )
        .unwrap()
    }

    // Tuesday 3 March 2026 + 2 TARGET days = Thursday 5 March; ten years on, 5 March 2036, a
    // Wednesday. Three months before: December 2025 and December 2035.
    #[test]
    fn golden_dates_of_a_ten_year_traded_on_the_day() {
        let z = swap(day(), y(10));
        assert_eq!(z_day(z.effective), "Thu 5 Mar 2026");
        assert_eq!(z_day(z.payment_date()), "Wed 5 Mar 2036");
        assert_eq!(z.base_month().to_string(), "2025-12");
        assert_eq!(z.end_month().to_string(), "2035-12");
    }

    // 102 / 100 - 1 = 2.0% over the year; 102 / 128.91 - 1 = -20.9% on the month (made up).
    #[test]
    fn golden_fixing_rows_newest_first_with_dashes_for_what_is_not_there() {
        let rows = fixing_rows(&series());
        assert_eq!(rows[0], ["2026-01", "102.00", "-20.9%", "+2.0%"]);
        assert_eq!(rows[2], ["2025-11", "128.68", "-", "-"]);
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn the_next_finals_are_after_the_day() {
        let next: Vec<String> = next_finals(&series(), day())
            .iter()
            .map(|(m, d)| format!("{m} {d}"))
            .collect();
        assert_eq!(next, ["2026-02 2026-03-18", "2026-03 2026-04-16"]);
        assert!(next_finals(&FixingSeries::from_pairs([]), day()).is_empty());
    }

    #[test]
    fn a_page_for_the_index_and_every_listed_instrument() {
        let tenors = [y(2), y(5)];
        let spread = SpreadId::new(y(2), y(5)).unwrap();
        let names: Vec<String> = pages(&tenors, &[spread]).iter().map(|p| p.name()).collect();
        assert_eq!(names, ["HICPxT", "2y", "5y", "2s5s"]);
    }
}
