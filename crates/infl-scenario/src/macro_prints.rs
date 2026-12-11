//! The macro prints of a day: `macro.toml` of a scenario, read only with the header flag `macro`
//! (phase 2). Schema, validation and the synthetic draws; what a
//! print does to the curve is `infl_market::print_jump_bp`.
//!
//! ```toml
//! [[prints]]
//! id = "IT_HICP_FLASH_2026_02"
//! time = "11:00"
//! kind = "it_hicp_flash"           # infl_core::PrintKind::name
//! reference_month = "2026-02"
//! actual = 1.6                     # absent only when status = "synthetic": drawn per seed
//! consensus = 1.4                  # required: no consensus, no print
//! prior = 1.0
//! importance = 2                   # 1-3: sets the window (infl_core::Window)
//! source = "https://www.istat.it/..."
//! consensus_source = "https://..." # public press page that reports the poll; not for synthetic
//! status = "public"                # public | press | synthetic
//! ```

use std::collections::BTreeSet;
use std::path::Path;

use infl_core::{DriverId, MacroPrint, PrintKind, SimTime, Window, YearMonth, rng::stream_seed};
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};
use serde::Deserialize;

use crate::platforms::PlatformSpec;
use crate::{Scenario, ScheduledPrint};

/// Where a print's figures come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// The publisher's own page.
    Public,
    /// A public press report.
    Press,
    /// Made up for the game; its actual may be drawn per seed.
    Synthetic,
}

/// One print of `macro.toml`, validated; its actual is drawn per seed when it has none.
#[derive(Clone, Debug, PartialEq)]
pub struct MacroSpec {
    pub id: String,
    pub time: SimTime,
    pub kind: PrintKind,
    pub reference_month: YearMonth,
    /// None: drawn ([`MacroSpec::scheduled`]); only for a synthetic print.
    pub actual: Option<f64>,
    pub consensus: f64,
    pub prior: f64,
    pub importance: u8,
    pub source: String,
    pub consensus_source: Option<String>,
    pub status: Status,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    prints: Vec<RawPrint>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPrint {
    id: String,
    time: String,
    kind: String,
    reference_month: String,
    actual: Option<f64>,
    consensus: Option<f64>,
    prior: f64,
    importance: u8,
    source: String,
    consensus_source: Option<String>,
    status: Status,
}

/// Reads `<dir>/macro.toml`.
pub fn read_macro(dir: &Path) -> Result<String, String> {
    let path = dir.join("macro.toml");
    match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        r => r.map_err(|e| format!("{}: {e}", path.display())),
    }
}

/// Parses and validates `macro.toml` against its day: every kind known, every time in the session,
/// a consensus for every print, an actual unless synthetic, ids unique and not those of
/// `scenario.toml`, a final's consensus and prior equal (the flash), an ECB speech's tone in
/// {−1, 0, +1} against 0, and the national flashes of the month of the day's EA flash, on a day of EA
/// flashes of one month. Sorted by
/// time, national flashes first within a second (the read-across order).
pub fn macro_from_str(text: &str, scenario: &Scenario) -> Result<Vec<MacroSpec>, String> {
    let raw: RawFile = toml::from_str(text).map_err(|e| format!("macro.toml: {e}"))?;
    let mut ids: BTreeSet<String> = scenario.prints.iter().map(|p| p.print.id.clone()).collect();
    let mut out = Vec::new();
    for p in raw.prints {
        let spec = spec(p, scenario).map_err(|e| format!("macro.toml: {e}"))?;
        if !ids.insert(spec.id.clone()) {
            return Err(format!("macro.toml: print {} twice", spec.id));
        }
        out.push(spec);
    }
    let ea_months: BTreeSet<YearMonth> = scenario
        .prints
        .iter()
        .filter(|p| p.print.kind.is_ea_flash())
        .map(|p| p.reference_month)
        .chain(
            out.iter()
                .filter(|p| p.kind.is_ea_flash())
                .map(|p| p.reference_month),
        )
        .collect();
    if let Some(p) = out.iter().find(|p| {
        p.kind.reads_across() && !ea_months.is_empty() && !ea_months.contains(&p.reference_month)
    }) {
        return Err(format!(
            "macro.toml: {}: a national flash of another month than the EA flash of the day",
            p.id
        ));
    }
    // shortcut: `ReadAcross` keeps one sum, with no month; index it by month if a day ever needs
    // EA flashes of two months and national flashes together.
    if ea_months.len() > 1
        && let Some(p) = out.iter().find(|p| p.kind.reads_across())
    {
        return Err(format!(
            "macro.toml: {}: a national flash on a day of EA flashes of several months: the \
             read-across keeps one month",
            p.id
        ));
    }
    let has = |k: PrintKind| out.iter().any(|p| p.kind == k);
    if has(PrintKind::FrHicpFlash) && has(PrintKind::FrCpiFlash) {
        return Err(
            "macro.toml: fr_hicp_flash and fr_cpi_flash are one INSEE release: the EA \
             flash would read it across twice; list one"
                .into(),
        );
    }
    out.sort_by_key(|p| (p.time, !p.kind.reads_across()));
    Ok(out)
}

fn spec(p: RawPrint, scenario: &Scenario) -> Result<MacroSpec, String> {
    let id = p.id.trim().to_owned();
    if id.is_empty() {
        return Err("a print has no id".into());
    }
    let bad = |why: &str| Err(format!("{id}: {why}"));
    let Some(kind) = PrintKind::from_name(&p.kind) else {
        return bad(&format!("unknown kind `{}`", p.kind));
    };
    let Ok(time) = p.time.parse::<SimTime>() else {
        return bad(&format!("bad time `{}`", p.time));
    };
    if time < scenario.session_start || time > scenario.session_end {
        return bad("outside the session");
    }
    let Ok(reference_month) = p.reference_month.parse::<YearMonth>() else {
        return bad("bad reference_month");
    };
    let Some(consensus) = p.consensus else {
        return bad("no consensus: a print without a consensus stays a calendar row");
    };
    if p.actual.is_none() && p.status != Status::Synthetic {
        return bad("no actual: only a synthetic print may leave it out");
    }
    let figures = [Some(consensus), Some(p.prior), p.actual];
    if figures.iter().flatten().any(|x| !x.is_finite()) {
        return bad("figures must be finite");
    }
    if !(1..=3).contains(&p.importance) {
        return bad("importance must be 1 to 3");
    }
    if p.source.trim().is_empty() {
        return bad("empty source");
    }
    let consensus_source = p.consensus_source.filter(|s| !s.trim().is_empty());
    if consensus_source.is_none() && p.status != Status::Synthetic {
        return bad("no consensus_source: a public print needs the page that reports the poll");
    }
    if kind.is_final() && (consensus - p.prior).abs() > 1e-9 {
        return bad("a final's consensus is its flash, its prior too");
    }
    // The EIA jump is faded to the next anchor (`infl_data::replay::with_eia_jumps`): on an anchor
    // it would rewrite the published value. Refused rather than moved: the author picks the second.
    if kind == PrintKind::EiaCrudeStocks
        && scenario
            .anchors(DriverId::Brent)
            .iter()
            .any(|a| a.time == time)
    {
        return bad("EIA crude stocks on a Brent anchor: the jump would move a published value");
    }
    if kind == PrintKind::EcbSpeech {
        let tone = |x: f64| [-1.0, 0.0, 1.0].iter().any(|t| (x - t).abs() < 1e-9);
        if consensus.abs() > 1e-9 || !p.actual.is_none_or(tone) {
            return bad("an ECB speech's tone is -1, 0 or +1, against a consensus of 0");
        }
    }
    Ok(MacroSpec {
        id,
        time,
        kind,
        reference_month,
        actual: p.actual,
        consensus,
        prior: p.prior,
        importance: p.importance,
        source: p.source,
        consensus_source,
        status: p.status,
    })
}

impl MacroSpec {
    /// The print as the session schedules it. An absent actual is drawn for `seed`: consensus +
    /// `shift` + `sd`·N(0,1), rounded to the kind's published decimals, on the stream `macro/<id>`;
    /// an ECB speech's tone is that draw, clamped to ±1.
    pub fn scheduled(&self, seed: u64, shift: f64, sd: f64) -> ScheduledPrint {
        let actual = self.actual.unwrap_or_else(|| {
            let mut rng =
                ChaCha8Rng::seed_from_u64(stream_seed(seed, &format!("macro/{}", self.id)));
            let z: f64 = StandardNormal.sample(&mut rng);
            let scale = 10f64.powi(self.kind.decimals() as i32);
            let drawn = ((self.consensus + shift + sd * z) * scale).round() / scale;
            match self.kind {
                PrintKind::EcbSpeech => drawn.clamp(-1.0, 1.0),
                _ => drawn,
            }
        });
        ScheduledPrint {
            time: self.time,
            reference_month: self.reference_month,
            source: self.source.clone(),
            print: MacroPrint {
                id: self.id.clone(),
                kind: self.kind,
                actual,
                consensus: self.consensus,
                prior: self.prior,
            },
            importance: self.importance,
            status: self.status,
        }
    }
}

/// The platforms that freeze a price inside the window of a print of importance ≥ 2, from the
/// pacer's slowdown before to its end after (the window the EA flash has in `platforms.toml`).
pub fn check_platforms(prints: &[MacroSpec], platforms: &[PlatformSpec]) -> Result<(), String> {
    for p in prints.iter().filter(|p| p.importance >= 2) {
        let Some((before, after)) = Window::of(p.importance).pacer_ms else {
            continue;
        };
        let (from, to) = (p.time.plus(-before), p.time.plus(after));
        for platform in platforms {
            let (opens, closes) = (platform.opens_at, platform.closes_at);
            if opens < to && from < closes {
                return Err(format!(
                    "{} at {}: too close to the macro print {} at {}",
                    platform.name, opens, p.id, p.time
                ));
            }
        }
    }
    Ok(())
}

/// What `infl-cli scenario validate` says of the prints of the day in `dir`: its `platforms.toml`,
/// if any (valid), its `macro.toml`, if any (valid, no platform in an importance ≥ 2 window), and
/// every `print_id` of `calendar.toml`
/// naming a print of `scenario.toml` or `macro.toml` at the entry's date and time.
pub fn check_day(dir: &Path, scenario: &Scenario) -> Vec<String> {
    let mut out = Vec::new();
    // Each print by id: its time, and its figures (prior, consensus, actual) for a macro print.
    type Figures = Option<(f64, f64, Option<f64>)>;
    let mut times: Vec<(String, SimTime, Figures)> = scenario
        .prints
        .iter()
        .map(|p| (p.print.id.clone(), p.time, None))
        .collect();
    // Optional, but one that is there must load: the session refuses it with the platforms on.
    let platforms = match dir.join("platforms.toml").exists() {
        true => crate::platforms::read_platforms(dir)
            .and_then(|text| crate::platforms::platforms_from_str(&text, scenario))
            .map_err(|e| out.push(e.to_string()))
            .ok(),
        false => None,
    };
    match read_macro(dir).and_then(|text| macro_from_str(&text, scenario)) {
        Ok(prints) => {
            if let Some(platforms) = &platforms
                && let Err(e) = check_platforms(&prints, platforms)
            {
                out.push(format!("macro.toml: {e}"));
            }
            let figures = |p: &MacroSpec| Some((p.prior, p.consensus, p.actual));
            times.extend(prints.iter().map(|p| (p.id.clone(), p.time, figures(p))));
        }
        Err(e) => out.push(e),
    }
    let Ok(calendar) = crate::calendar::MacroCalendar::load(dir) else {
        return out;
    };
    for e in calendar.entries() {
        let Some(id) = &e.print_id else { continue };
        let Some((_, t, figures)) = times.iter().find(|(p, ..)| p == id) else {
            out.push(format!("calendar.toml: print_id {id}: no such print"));
            continue;
        };
        if (e.date, e.time) != (scenario.date, Some(*t)) {
            let on = scenario.date;
            out.push(format!(
                "calendar.toml: print_id {id}: the print is at {t} on {on}"
            ));
        }
        let close = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-9,
            (a, b) => a.is_none() && b.is_none(),
        };
        match figures {
            // A print of `scenario.toml`, always on: it supplies the figures.
            None if [e.prior, e.consensus, e.actual].iter().any(Option::is_some) => out.push(
                format!("calendar.toml: print_id {id}: the print supplies the figures"),
            ),
            None => {}
            // A macro print: the row shows its own figures with `macro` off, so they must be the
            // print's (one source of truth: macro.toml).
            Some((prior, consensus, actual)) => {
                let same = close(e.prior, Some(*prior))
                    && close(e.consensus, Some(*consensus))
                    && (actual.is_none() || close(e.actual, *actual));
                if !same {
                    out.push(format!(
                        "calendar.toml: print_id {id}: figures differ from macro.toml's"
                    ));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> Scenario {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/2026-03-03");
        Scenario::load(Path::new(dir)).unwrap()
    }

    /// One print of `kind` with the fields of `extra` (replacing the defaults of the same name).
    fn one(kind: &str, extra: &str) -> String {
        let kind = format!("kind = \"{kind}\"");
        let defaults = [
            "id = \"P\"",
            "time = \"10:00\"",
            &kind,
            "reference_month = \"2026-02\"",
            "actual = 1.6",
            "consensus = 1.4",
            "prior = 1.0",
            "importance = 2",
            "source = \"https://example.org/figure\"",
            "consensus_source = \"https://example.org/poll\"",
            "status = \"public\"",
        ];
        let mut fields: Vec<(String, String)> = Vec::new();
        for line in defaults.into_iter().chain(extra.lines()) {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim().to_owned(), v.trim().to_owned());
            fields.retain(|(name, _)| *name != k);
            if v != "<none>" {
                fields.push((k, v));
            }
        }
        let body: Vec<String> = fields.iter().map(|(k, v)| format!("{k} = {v}")).collect();
        format!("[[prints]]\n{}\n", body.join("\n"))
    }

    #[test]
    fn macro_toml_parses_every_kind() {
        let s = day();
        // The FR CPI flash cannot share a day with the FR HICP flash: it is parsed on its own.
        let mut text = String::new();
        let mut fr_cpi = String::new();
        for (k, kind) in PrintKind::all().enumerate() {
            let extra = match kind {
                PrintKind::EcbSpeech => "actual = 1\nconsensus = 0".to_string(),
                k if k.is_final() => "consensus = 1.0".into(),
                _ => String::new(),
            };
            // EA flashes of the month of the day's, at another time.
            let block = one(
                kind.name(),
                &format!("id = \"P{k}\"\ntime = \"12:{k:02}\"\n{extra}"),
            );
            match kind {
                PrintKind::FrCpiFlash => fr_cpi.push_str(&block),
                _ => text.push_str(&block),
            }
        }
        let prints = macro_from_str(&text, &s).unwrap();
        assert_eq!(prints.len(), PrintKind::all().count() - 1);
        let fr = macro_from_str(&fr_cpi, &s).unwrap();
        assert_eq!(fr[0].kind, PrintKind::FrCpiFlash);
        let kinds: BTreeSet<PrintKind> = prints.iter().chain(&fr).map(|p| p.kind).collect();
        assert_eq!(kinds.len(), PrintKind::all().count());
        assert!(prints.windows(2).all(|w| w[0].time <= w[1].time));
        let it = prints
            .iter()
            .find(|p| p.kind == PrintKind::ItHicpFlash)
            .unwrap();
        assert_eq!((it.importance, it.status), (2, Status::Public));
        assert!((it.actual.unwrap() - 1.6).abs() < 1e-12);
    }

    #[test]
    fn a_print_without_consensus_is_refused() {
        let err = macro_from_str(&one("ea_ppi", "consensus = <none>"), &day()).unwrap_err();
        assert!(err.contains("no consensus"), "{err}");
    }

    #[test]
    fn what_a_print_must_have() {
        let s = day();
        for (extra, why) in [
            ("kind = \"gdp\"", "unknown kind"),
            ("time = \"06:00\"", "outside the session"),
            ("actual = <none>", "no actual"),
            ("importance = 4", "importance"),
            ("consensus_source = <none>", "consensus_source"),
            ("id = \"EA_HICP_FLASH_2026_02\"", "twice"),
            (
                "reference_month = \"2026-01\"\nkind = \"it_hicp_flash\"",
                "another month",
            ),
        ] {
            let err = macro_from_str(&one("ea_ppi", extra), &s).unwrap_err();
            assert!(err.contains(why), "{extra}: {err}");
        }
        let fr = [
            one("fr_hicp_flash", "id = \"A\""),
            one("fr_cpi_flash", "id = \"B\""),
        ]
        .concat();
        let err = macro_from_str(&fr, &s).unwrap_err();
        assert!(err.contains("INSEE"), "{err}");
        let err = macro_from_str(&one("hicp_final", ""), &s).unwrap_err();
        assert!(err.contains("final"), "{err}");
        let err =
            macro_from_str(&one("ecb_speech", "actual = 0.5\nconsensus = 0"), &s).unwrap_err();
        assert!(err.contains("tone"), "{err}");
        // Synthetic: no actual, no consensus source.
        let synthetic = "status = \"synthetic\"\nactual = <none>\nconsensus_source = <none>";
        assert!(macro_from_str(&one("ea_ppi", synthetic), &s).is_ok());
    }

    #[test]
    fn national_flashes_come_first_within_a_second() {
        let text = [
            one(
                "hicp_flash_headline",
                "id = \"EA\"\ntime = \"11:00\"\nimportance = 3",
            ),
            one("it_hicp_flash", "id = \"IT\"\ntime = \"11:00\""),
        ]
        .concat();
        let prints = macro_from_str(&text, &day()).unwrap();
        let ids: Vec<&str> = prints.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["IT", "EA"]);
    }

    #[test]
    fn a_national_flash_is_refused_on_a_day_of_ea_flashes_of_two_months() {
        // The shipped day's EA flash is February's (11:00). With January's EA flash at 10:30
        // too, a February DE flash at 10:00 would be read across into January's, which comes
        // first: the read-across keeps one sum, with no month.
        let s = day();
        let january = one(
            "hicp_flash_headline",
            "id = \"EA_JAN\"\ntime = \"10:30\"\nreference_month = \"2026-01\"\nimportance = 3",
        );
        assert!(
            macro_from_str(&january, &s).is_ok(),
            "no flash to read across"
        );
        let text = [january, one("de_hicp_flash", "id = \"DE\"")].concat();
        let err = macro_from_str(&text, &s).unwrap_err();
        assert!(err.contains("several months"), "{err}");
    }

    #[test]
    fn a_synthetic_print_draws_its_actual_from_the_seed() {
        let text = one(
            "ea_ppi",
            "status = \"synthetic\"\nactual = <none>\nconsensus_source = <none>\nconsensus = 0.3",
        );
        let spec = macro_from_str(&text, &day()).unwrap().remove(0);
        let actual = |seed| spec.scheduled(seed, 0.0, 0.5).print.actual;
        assert_eq!(actual(1).to_bits(), actual(1).to_bits());
        let draws: Vec<f64> = (1..=40).map(actual).collect();
        assert!(
            draws.iter().any(|a| (a - draws[0]).abs() > 0.05),
            "{draws:?}"
        );
        // Rounded to the published decimal.
        assert!(
            draws
                .iter()
                .all(|a| ((a * 10.0).round() - a * 10.0).abs() < 1e-9)
        );
        // Mean zero surprise, sd 0.5: 40 draws keep the mean within 3·0.5/√40 ≈ 0.24.
        let mean = draws.iter().map(|a| a - 0.3).sum::<f64>() / 40.0;
        assert!(mean.abs() < 0.24, "{mean}");
        // Shifted by 1.0 (a flash drawn given the EA's), the same draws plus 1.0, to the decimal.
        let shifted = |seed| spec.scheduled(seed, 1.0, 0.5).print.actual;
        assert!((1..=40).all(|s| (shifted(s) - actual(s) - 1.0).abs() < 0.1 + 1e-9));
        // A print with its actual keeps it.
        let real = macro_from_str(&one("ea_ppi", ""), &day())
            .unwrap()
            .remove(0);
        assert!((real.scheduled(9, 0.3, 0.5).print.actual - 1.6).abs() < 1e-12);
    }

    #[test]
    fn a_platform_inside_a_macro_window_is_refused() {
        let s = day();
        let dir = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scenarios/2026-03-03"
        ));
        let text = crate::platforms::read_platforms(dir).unwrap();
        let platforms = crate::platforms::platforms_from_str(&text, &s).unwrap();
        let first = &platforms[0];
        // Importance 2 at the platform's open: refused; importance 1: no slowdown, no rule.
        let at = format!("time = \"{}\"", first.opens_at);
        let refused = macro_from_str(&one("ea_ppi", &at), &s).unwrap();
        let err = check_platforms(&refused, &platforms).unwrap_err();
        assert!(
            err.contains("too close") && err.contains(&first.name),
            "{err}"
        );
        let minor = macro_from_str(&one("ea_ppi", &format!("{at}\nimportance = 1")), &s).unwrap();
        assert!(check_platforms(&minor, &platforms).is_ok());
        // Far from every platform: fine.
        let far = macro_from_str(&one("ea_ppi", "time = \"07:01\""), &s).unwrap();
        let clear = platforms
            .iter()
            .all(|p| p.opens_at.0 > far[0].time.0 + 3 * 60_000);
        assert_eq!(check_platforms(&far, &platforms).is_ok(), clear);
    }

    #[test]
    fn no_macro_print_is_a_day_without_them() {
        let s = day();
        assert!(macro_from_str("prints = []\n", &s).unwrap().is_empty());
        assert!(macro_from_str("", &s).unwrap().is_empty());
        let missing = std::env::temp_dir().join(format!("infl-no-macro-{}", std::process::id()));
        assert_eq!(read_macro(&missing).unwrap(), "");
    }

    /// A calendar row may stand for a macro print and repeat its figures (shown with `macro` off),
    /// but only the print's; a `scenario.toml` print still supplies its own.
    #[test]
    fn a_calendar_row_repeats_its_macro_print() {
        let s = day();
        let dir = std::env::temp_dir().join(format!("infl-cal-macro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("macro.toml"), one("it_hicp_flash", "id = \"IT\"")).unwrap();
        let row = |id: &str, figures: &str| {
            format!(
                "[[entries]]\ndate = \"2026-03-03\"\ntime = \"10:00\"\ncountry = \"IT\"\n\
                 title = \"HICP flash\"\nkind = \"data\"\nimportance = 2\nprint_id = \"{id}\"\n\
                 {figures}\nsource = \"x\"\nstatus = \"public\"\n"
            )
        };
        let check = |calendar: String| {
            std::fs::write(dir.join("calendar.toml"), calendar).unwrap();
            check_day(&dir, &s)
        };
        let same = "prior = 1.0\nconsensus = 1.4\nactual = 1.6";
        assert_eq!(check(row("IT", same)), Vec::<String>::new());
        let other = check(row("IT", "prior = 1.0\nconsensus = 1.5\nactual = 1.6"));
        assert!(other[0].contains("differ"), "{other:?}");
        let flash = s.prints[0].print.id.clone();
        let flash_row =
            row(&flash, "prior = 1.0").replace("10:00", &s.prints[0].time.to_string()[..5]);
        let supplied = check(flash_row);
        assert!(
            supplied.iter().any(|e| e.contains("supplies")),
            "{supplied:?}"
        );
    }

    /// `platforms.toml` is optional, but one that is there and bad is reported, not skipped:
    /// the session would refuse to start with the platforms on.
    #[test]
    fn a_bad_platforms_file_is_reported() {
        let s = day();
        let dir = std::env::temp_dir().join(format!("infl-bad-platforms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("macro.toml"), one("it_hicp_flash", "id = \"IT\"")).unwrap();
        let _ = std::fs::remove_file(dir.join("platforms.toml"));
        assert_eq!(check_day(&dir, &s), Vec::<String>::new(), "absent is fine");
        std::fs::write(dir.join("platforms.toml"), "schema_version = [").unwrap();
        let out = check_day(&dir, &s);
        assert!(
            out.iter().any(|e| e.starts_with("platforms.toml:")),
            "{out:?}"
        );
    }

    /// Spec U10: the shipped 3 March day validates with `macro` on (its `macro.toml`, empty or
    /// absent, and its calendar's print_ids).
    #[test]
    fn scenario_2026_03_03_macro_validates() {
        let dir = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scenarios/2026-03-03"
        ));
        let s = day();
        read_macro(dir)
            .and_then(|text| macro_from_str(&text, &s))
            .unwrap();
        assert_eq!(check_day(dir, &s), Vec::<String>::new());
    }

    #[test]
    fn an_eia_print_on_a_brent_anchor_is_refused() {
        // drivers.csv has a Brent anchor at 10:00: the jump would rewrite the published value.
        let s = day();
        let err = macro_from_str(&one("eia_crude_stocks", "time = \"10:00\""), &s).unwrap_err();
        assert!(err.contains("Brent anchor"), "{err}");
        assert!(macro_from_str(&one("eia_crude_stocks", "time = \"10:01\""), &s).is_ok());
        // Another kind at an anchor time moves no Brent.
        assert!(macro_from_str(&one("ea_ppi", "time = \"10:00\""), &s).is_ok());
    }
}
