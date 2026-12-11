//! What a trader looks up: the news wire, the history of published series, the fixings, and
//! what the screens showed so far this session. Display only: nothing here reaches the sim.

use std::collections::BTreeMap;
use std::path::Path;

use infl_core::{DriverId, Event, EventRecord, MacroPrint, PrintKind, SimTime, Tenor};
use infl_curves::{FixingSeries, Seasonality};
use infl_scenario::Scenario;
use infl_scenario::news::NewsWire;
use infl_scenario::series::SeriesBook;

/// Sampling period of the screens.
pub const SAMPLE_MS: i64 = 30 * SimTime::SECOND;

/// Oldest mid that stands for the one before an event.
pub use infl_sim::debrief::STALE_MS;

/// Years of fixings the seasonality of the sheets is estimated on (assumption, see
/// `reference/assumptions.md`).
pub const SEASONAL_YEARS: u32 = 10;

#[derive(Clone, Debug)]
pub struct Reference {
    pub news: NewsWire,
    pub series: SeriesBook,
    /// Known on the morning of the day.
    pub fixings: FixingSeries,
    /// Estimated on `fixings`; `None` if they are too short.
    pub seasonality: Option<Seasonality>,
    pub samples: Samples,
}

impl Reference {
    /// Of the scenario in `dir`.
    /// `day_end`: of the scenario's day; a game may close before it.
    pub fn load(
        dir: &Path,
        scenario: &Scenario,
        day_end: SimTime,
        fixings: &Path,
    ) -> Result<Self, String> {
        let csv =
            std::fs::read_to_string(fixings).map_err(|e| format!("{}: {e}", fixings.display()))?;
        let fixings = FixingSeries::from_csv_str(&csv)
            .map_err(|e| e.to_string())?
            .known_as_of(scenario.date);
        let seasonality = fixings
            .last()
            .and_then(|(last, _)| Seasonality::estimate(&fixings, last, SEASONAL_YEARS).ok());
        Ok(Self {
            news: NewsWire::load(dir, day_end).map_err(|e| e.to_string())?,
            series: SeriesBook::load(dir).map_err(|e| e.to_string())?,
            fixings,
            seasonality,
            samples: Samples::new(&scenario.discount_open),
        })
    }
}

/// The last macro prints that came out together.
#[derive(Clone, Debug, PartialEq)]
pub struct LastPrints {
    pub at: SimTime,
    /// Surprises in percentage points, headline then core.
    pub headline: Option<f64>,
    pub core: Option<f64>,
}

/// The public state of the screens on a regular grid of sim time: IDB mids in bp, Brent in
/// per cent (100 × log), the other drivers as they are. A hole where a screen had no mid.
#[derive(Clone, Debug, Default)]
pub struct Samples {
    next: SimTime,
    times: Vec<SimTime>,
    mids: Vec<Vec<Option<f64>>>,
    drivers: BTreeMap<DriverId, Vec<Option<f64>>>,
    last: BTreeMap<DriverId, f64>,
    prints: Option<LastPrints>,
    /// €STR zero rates, bp: they do not move in this game.
    rates: Vec<(Tenor, f64)>,
}

impl Samples {
    pub fn new(discount: &[(Tenor, f64)]) -> Self {
        let rates = discount.iter().map(|(t, r)| (*t, r * 10_000.0)).collect();
        Self {
            rates,
            ..Self::default()
        }
    }

    /// Folds `events`, then samples `mids` (bp, by pillar) if a period has passed at `now`.
    pub fn update(
        &mut self,
        now: SimTime,
        events: &[EventRecord],
        mids: impl FnOnce() -> Vec<Option<f64>>,
    ) {
        for r in events {
            match &r.event {
                Event::DriverTick { driver, value } => {
                    self.last.insert(*driver, *value);
                }
                Event::MacroRelease(p) => self.print(r.t, p),
                _ => {}
            }
        }
        if now < self.next {
            return;
        }
        self.next = SimTime((now.0.div_euclid(SAMPLE_MS) + 1) * SAMPLE_MS);
        let before = self.times.len();
        self.times.push(now);
        for (i, mid) in mids().into_iter().enumerate() {
            if self.mids.len() <= i {
                self.mids.push(vec![None; before]);
            }
            self.mids[i].push(mid);
        }
        for (driver, value) in &self.last {
            let x = match driver {
                DriverId::Brent => (*value > 0.0).then(|| 100.0 * value.ln()),
                _ => Some(*value),
            };
            self.drivers
                .entry(*driver)
                .or_insert_with(|| vec![None; before])
                .push(x);
        }
    }

    fn print(&mut self, t: SimTime, p: &MacroPrint) {
        let mut all = match self.prints.take() {
            Some(l) if l.at == t => l,
            _ => LastPrints {
                at: t,
                headline: None,
                core: None,
            },
        };
        match p.kind {
            PrintKind::HicpFlashHeadline => all.headline = Some(p.surprise()),
            PrintKind::HicpFlashCore => all.core = Some(p.surprise()),
            // The matrix hover shows EA flash surprises; other prints have their macro card.
            _ => {}
        }
        self.prints = Some(all);
    }

    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    pub fn times(&self) -> &[SimTime] {
        &self.times
    }

    /// Mids of a pillar, bp.
    pub fn mid(&self, pillar: usize) -> &[Option<f64>] {
        self.mids.get(pillar).map_or(&[], Vec::as_slice)
    }

    /// The drivers that ticked, in order.
    pub fn drivers(&self) -> impl Iterator<Item = (DriverId, &[Option<f64>])> {
        self.drivers.iter().map(|(d, v)| (*d, v.as_slice()))
    }

    /// €STR zero rate of `tenor`, bp.
    pub fn rate(&self, tenor: Tenor) -> Option<f64> {
        let at = |t: &(Tenor, f64)| t.0 == tenor;
        self.rates.iter().find(|r| at(r)).map(|(_, r)| *r)
    }

    pub fn last_prints(&self) -> Option<&LastPrints> {
        self.prints.as_ref()
    }

    /// Change of `values` around `at`: from the last one known before it to the first one
    /// known `after` later, or the last there is until then. Screens empty themselves around a
    /// print, so a sample on the grid is often a hole there; nothing older than
    /// [`STALE_MS`] is used.
    pub fn around(&self, values: &[Option<f64>], at: SimTime, after: i64) -> Option<f64> {
        let known = |k: usize| Some((self.times[k], (*values.get(k)?)?));
        let cut = self.times.partition_point(|t| *t < at);
        let (t0, from) = (0..cut).rev().find_map(known)?;
        if at.0 - t0.0 > STALE_MS {
            return None;
        }
        let due = self.times.partition_point(|t| t.0 < at.0 + after);
        let n = self.times.len();
        let (_, to) = (due..n)
            .find_map(known)
            .or_else(|| (cut..due.min(n)).rev().find_map(known))?;
        Some(to - from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> SimTime {
        s.parse().unwrap()
    }
    fn record(at: &str, event: Event) -> EventRecord {
        EventRecord {
            seq: 0,
            t: t(at),
            event,
        }
    }
    fn brent(at: &str, value: f64) -> EventRecord {
        let driver = DriverId::Brent;
        record(at, Event::DriverTick { driver, value })
    }
    fn release(at: &str, kind: PrintKind, actual: f64) -> EventRecord {
        let p = MacroPrint {
            id: "p".into(),
            kind,
            actual,
            consensus: 1.7,
            prior: 1.7,
        };
        record(at, Event::MacroRelease(p))
    }

    #[test]
    fn samples_fall_on_the_grid_once_each_whatever_the_steps() {
        let mut s = Samples::default();
        for at in [
            "07:00:07", "07:00:20", "07:00:30", "07:00:31", "07:01:10", "07:01:12",
        ] {
            s.update(t(at), &[], || vec![Some(200.0)]);
        }
        let seen: Vec<String> = s
            .times()
            .iter()
            .map(|t| t.to_string()[..8].into())
            .collect();
        assert_eq!(seen, ["07:00:07", "07:00:30", "07:01:10"]);
        assert_eq!(s.mid(0).len(), 3);
        assert!(s.mid(1).is_empty());
    }

    // Brent 80 then 80.8: 100 ln 1.01 = 0.995033 %.
    #[test]
    fn brent_is_kept_in_per_cent_and_a_late_driver_has_holes_before() {
        let mut s = Samples::default();
        s.update(t("07:00"), &[], || vec![None]);
        s.update(t("07:00:30"), &[brent("07:00:29", 80.0)], || {
            vec![Some(1.0)]
        });
        s.update(t("07:01"), &[brent("07:00:59", 80.8)], || vec![Some(2.0)]);
        let (d, v) = s.drivers().next().unwrap();
        assert_eq!((d, v.len(), v[0]), (DriverId::Brent, 3, None));
        let change = v[2].unwrap() - v[1].unwrap();
        assert!((change - 0.995_033).abs() < 1e-6, "{change}");
        assert_eq!(s.mid(0), [None, Some(1.0), Some(2.0)]);
    }

    #[test]
    fn prints_of_one_time_are_one_event_and_the_move_starts_before_it() {
        let mut s = Samples::default();
        s.update(t("10:59:30"), &[], || vec![Some(200.0)]);
        let both = [
            release("11:00", PrintKind::HicpFlashHeadline, 1.9),
            release("11:00", PrintKind::HicpFlashCore, 1.6),
        ];
        s.update(t("11:00"), &both, || vec![Some(206.0)]);
        s.update(t("11:00:30"), &[], || vec![Some(207.5)]);
        let p = s.last_prints().unwrap();
        assert_eq!(p.at, t("11:00"));
        assert!((p.headline.unwrap() - 0.2).abs() < 1e-9);
        assert!((p.core.unwrap() + 0.1).abs() < 1e-9);
        let mid = s.mid(0);
        // After 0 s: 206 - 200; a minute later there is nothing yet, so the last one.
        assert_eq!(s.around(mid, p.at, 0), Some(6.0));
        assert_eq!(s.around(mid, p.at, SimTime::MINUTE), Some(7.5));
        assert_eq!(s.around(mid, t("10:59:00"), 0), None, "nothing before");
        s.update(
            t("12:00"),
            &[release("12:00", PrintKind::HicpFlashCore, 1.7)],
            || vec![None],
        );
        assert_eq!(s.last_prints().unwrap().headline, None, "a new event");
    }

    // The screens empty before the print and come back after: 200 at 10:59, holes, then 206 at
    // 11:06, so +6; at 11:05 exactly there is no mid.
    #[test]
    fn holes_around_a_print_are_stepped_over_but_not_old_ones() {
        let mut s = Samples::default();
        for (at, mid) in [
            ("10:59:00", Some(200.0)),
            ("10:59:30", None),
            ("11:00:00", None),
            ("11:03:00", Some(205.0)),
            ("11:05:00", None),
            ("11:06:00", Some(206.0)),
        ] {
            s.update(t(at), &[], || vec![mid]);
        }
        let after = 5 * SimTime::MINUTE;
        assert_eq!(s.around(s.mid(0), t("11:00"), after), Some(6.0));
        let mut s = Samples::default();
        s.update(t("10:49:00"), &[], || vec![Some(200.0)]);
        s.update(t("11:03:00"), &[], || vec![Some(205.0)]);
        assert_eq!(
            s.around(s.mid(0), t("11:00"), after),
            None,
            "11 minutes old"
        );
    }
}
