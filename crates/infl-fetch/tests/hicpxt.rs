//! Eurostat HICPxT: parsing, cache and vintages, with the fixture transport (no network).

use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use infl_core::YearMonth;
use infl_fetch::eurostat::{self, Table};
use infl_fetch::{FetchError, FixtureTransport, Outcome, USER_AGENT, fetch_hicpxt};

const HEADER: &str =
    "DATAFLOW,LAST UPDATE,freq,unit,coicop18,geo,TIME_PERIOD,OBS_VALUE,OBS_FLAG,CONF_STATUS";

/// One row as Eurostat sends it.
fn row(unit: &str, month: &str, value: &str) -> String {
    format!("ESTAT:PRC_HICP_MINR(1.0),18/11/26 11:00:00,M,{unit},TOT_X_TBC,EA,{month},{value},,\n")
}

/// Public extract of the committed series (data/fixings/hicpxt_ea_i15.csv).
const VALUES: [(&str, &str); 4] = [
    ("2025-12", "128.91"),
    ("2026-01", "128.15"),
    ("2026-02", "128.98"),
    ("2026-03", "130.63"),
];

fn body(values: &[(&str, &str)]) -> String {
    let mut s = format!("{HEADER}\n");
    for (m, v) in values {
        s += &row("I15", m, v);
    }
    s
}

fn month(s: &str) -> YearMonth {
    s.parse().unwrap()
}

fn parse(text: &str) -> Result<Table, FetchError> {
    eurostat::parse(text.as_bytes())
}

#[track_caller]
fn refused(text: &str, why: &str) {
    let e = parse(text).expect_err(why).to_string();
    assert!(e.contains(why), "`{e}` should mention `{why}`");
}

#[test]
fn golden_parse() {
    let t = parse(&body(&VALUES)).unwrap();
    let got: Vec<(String, f64)> = t.values.iter().map(|(m, v)| (m.to_string(), *v)).collect();
    assert_eq!(got.len(), 4);
    for ((m, v), (wm, wv)) in got.iter().zip(VALUES) {
        assert_eq!(m, wm);
        assert!((v - wv.parse::<f64>().unwrap()).abs() < 1e-12);
    }
    assert_eq!(t.last_update, "18/11/26 11:00:00");
}

#[test]
fn columns_are_found_by_name_and_rows_of_other_units_are_left_out() {
    let text = "geo,OBS_VALUE,TIME_PERIOD,unit,freq,coicop18,LAST UPDATE\n\
                EA,102.5,2026-01,I25,M,TOT_X_TBC,18/11/26 11:00:00\n\
                EA,128.15,2026-01,I15,M,TOT_X_TBC,18/11/26 11:00:00\n\
                EA20,129.00,2026-01,I15,M,TOT_X_TBC,18/11/26 11:00:00\n\
                EA,127.00,2026-01,I15,M,CP00,18/11/26 11:00:00\n";
    let t = parse(text).unwrap();
    assert_eq!(t.values.len(), 1);
    assert!((t.values[&month("2026-01")] - 128.15).abs() < 1e-12);
    // Windows line ends and quoted fields are still CSV.
    let quoted = body(&VALUES[..1])
        .replace("18/11/26 11:00:00", "\"18/11/26, 11:00\"")
        .replace('\n', "\r\n");
    let t = parse(&quoted).unwrap();
    assert_eq!(t.last_update, "18/11/26, 11:00");
}

#[test]
fn a_missing_value_at_the_end_is_not_a_fixing_but_a_hole_is_an_error() {
    let mut v = VALUES.to_vec();
    v[3].1 = "";
    let t = parse(&body(&v)).unwrap();
    assert_eq!(*t.values.last_key_value().unwrap().0, month("2026-02"));
    v[1].1 = "";
    refused(&body(&v), "2026-01");
}

#[test]
fn bad_bodies_are_refused() {
    let whole = body(&VALUES);
    // Cut in the middle of the last line, then just before its end of line.
    refused(&whole[..whole.len() - 20], "truncated");
    refused(whole.trim_end(), "truncated");
    refused("", "empty");
    refused("<?xml version=\"1.0\"?>\n<Fault>busy</Fault>\n", "column");
    refused(&format!("{HEADER}\n"), "no value");
    refused(&whole.replace("130.63", "n/a"), "n/a");
    refused(&whole.replace("130.63", "-1"), "-1");
    refused(&whole.replace("130.63", "NaN"), "NaN");
    refused(&whole.replace("2026-03", "2026-13"), "2026-13");
    refused(
        &format!("{whole}{}", row("I15", "2026-03", "130.70")),
        "twice",
    );
}

#[test]
fn a_series_that_is_not_2015_100_is_refused() {
    let year = |level: f64| {
        let values: Vec<(String, String)> = (1..=12)
            .map(|m| (format!("2015-{m:02}"), format!("{level}")))
            .collect();
        let refs: Vec<(&str, &str)> = values
            .iter()
            .map(|(m, v)| (m.as_str(), v.as_str()))
            .collect();
        body(&refs)
    };
    assert!(parse(&year(100.0)).is_ok());
    refused(&year(78.2), "2015=100");
}

// ---------- fetch ----------

/// A cache and a vintage directory of their own.
struct Dirs {
    cache: PathBuf,
    vintages: PathBuf,
}

impl Dirs {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        Self {
            cache: dir.join("cache"),
            vintages: dir.join("vintages/hicpxt_ea"),
        }
    }

    fn fetch(&self, status: u16, body: &str, day: &str) -> Result<Outcome, FetchError> {
        let mut t = FixtureTransport::new(status, body.as_bytes());
        let day: NaiveDate = day.parse().unwrap();
        let r = fetch_hicpxt(&mut t, &self.cache, &self.vintages, day);
        assert_eq!(t.requested(), [eurostat::HICPXT_URL]);
        r
    }

    /// Every file, with its content.
    fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        for dir in [&self.cache.join("eurostat"), &self.vintages] {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for e in entries {
                let p = e.unwrap().path();
                out.push((p.clone(), fs::read(&p).unwrap()));
            }
        }
        out.sort();
        out
    }
}

#[test]
fn a_first_fetch_writes_a_cached_raw_and_a_vintage() {
    let d = Dirs::new("first");
    let text = body(&VALUES);
    let o = d.fetch(200, &text, "2026-11-24").unwrap();
    assert!(o.written && o.revisions.is_empty() && o.new_months.is_empty());
    assert_eq!(o.previous, None);
    assert_eq!(o.vintage, d.vintages.join("2026-11-24.csv"));
    let raw = d.cache.join("eurostat").join(format!("{}.raw", o.sha256));
    assert_eq!(fs::read_to_string(raw).unwrap(), text);
    let csv = fs::read_to_string(&o.vintage).unwrap();
    for want in [
        "# Source: Eurostat",
        eurostat::HICPXT_URL,
        "# Retrieved: 2026-11-24",
        "18/11/26 11:00:00",
        o.sha256.as_str(),
        "\nmonth,index\n2025-12,128.91\n",
        "\n2026-03,130.63\n",
    ] {
        assert!(csv.contains(want), "{want}: {csv}");
    }
    assert_eq!(d.files().len(), 2, "and nothing else is left behind");
}

#[test]
fn identical_data_writes_nothing() {
    let d = Dirs::new("identical");
    let text = body(&VALUES);
    d.fetch(200, &text, "2026-11-24").unwrap();
    let before = d.files();
    for day in ["2026-11-24", "2026-11-25"] {
        let o = d.fetch(200, &text, day).unwrap();
        assert!(!o.written);
        assert_eq!(o.vintage, d.vintages.join("2026-11-24.csv"));
        assert_eq!(d.files(), before, "{day}");
    }
}

#[test]
fn the_same_values_in_another_body_do_not_make_a_vintage() {
    let d = Dirs::new("same_values");
    d.fetch(200, &body(&VALUES), "2026-11-24").unwrap();
    let later = body(&VALUES).replace("18/11/26", "25/11/26");
    let o = d.fetch(200, &later, "2026-11-25").unwrap();
    assert!(!o.written);
    assert_eq!(fs::read_dir(&d.vintages).unwrap().count(), 1);
}

#[test]
fn a_revision_is_reported_by_month_against_the_latest_vintage() {
    let d = Dirs::new("revised");
    d.fetch(200, &body(&VALUES[..3]), "2026-11-24").unwrap();
    let first = fs::read(d.vintages.join("2026-11-24.csv")).unwrap();
    let mut v = VALUES.to_vec();
    v[0].1 = "128.89";
    let o = d.fetch(200, &body(&v), "2026-12-17").unwrap();
    assert!(o.written);
    assert_eq!(o.previous, Some(d.vintages.join("2026-11-24.csv")));
    let lines: Vec<String> = o.revisions.iter().map(ToString::to_string).collect();
    assert_eq!(lines, ["2025-12: 128.91 -> 128.89"]);
    assert_eq!(o.new_months, [month("2026-03")]);
    assert_eq!(fs::read(d.vintages.join("2026-11-24.csv")).unwrap(), first);
    // The next comparison is with that one.
    let o = d.fetch(200, &body(&v), "2026-12-18").unwrap();
    assert!(!o.written && o.vintage.ends_with("2026-12-17.csv"));
}

#[test]
fn an_existing_vintage_is_never_overwritten() {
    let d = Dirs::new("overwrite");
    d.fetch(200, &body(&VALUES[..3]), "2026-11-24").unwrap();
    let first = fs::read(d.vintages.join("2026-11-24.csv")).unwrap();
    let e = d.fetch(200, &body(&VALUES), "2026-11-24").unwrap_err();
    assert!(e.to_string().contains("2026-11-24.csv"), "{e}");
    assert_eq!(fs::read(d.vintages.join("2026-11-24.csv")).unwrap(), first);
    // Nor one written behind the latest.
    let e = d.fetch(200, &body(&VALUES), "2026-11-23").unwrap_err();
    assert!(e.to_string().contains("older"), "{e}");
    assert_eq!(fs::read_dir(&d.vintages).unwrap().count(), 1);
}

#[test]
fn a_lost_month_is_refused() {
    let d = Dirs::new("lost");
    d.fetch(200, &body(&VALUES), "2026-11-24").unwrap();
    for (from, to) in [(0, 3), (1, 4)] {
        let e = d
            .fetch(200, &body(&VALUES[from..to]), "2026-11-25")
            .unwrap_err();
        let lost = if from == 0 { "2026-03" } else { "2025-12" };
        assert!(e.to_string().contains(lost), "{e}");
    }
    assert_eq!(fs::read_dir(&d.vintages).unwrap().count(), 1);
}

#[test]
fn an_http_error_writes_nothing() {
    let d = Dirs::new("http");
    let e = d.fetch(503, "busy", "2026-11-24").unwrap_err();
    assert!(e.to_string().contains("503"), "{e}");
    assert!(d.files().is_empty());
    // A body that does not parse is kept for inspection, but makes no vintage.
    d.fetch(200, "oops\n", "2026-11-24").unwrap_err();
    assert!(!d.vintages.exists());
}

#[test]
fn a_damaged_vintage_is_an_error_not_a_first_fetch() {
    let d = Dirs::new("damaged");
    fs::create_dir_all(&d.vintages).unwrap();
    fs::write(
        d.vintages.join("2026-11-01.csv"),
        "month,index\n2026-01,x\n",
    )
    .unwrap();
    let e = d.fetch(200, &body(&VALUES), "2026-11-24").unwrap_err();
    assert!(e.to_string().contains("2026-11-01.csv"), "{e}");
}

#[test]
fn a_value_with_more_decimals_is_kept_and_is_not_a_revision_of_itself() {
    let d = Dirs::new("decimals");
    let mut v = VALUES.to_vec();
    v[0].1 = "129.123";
    d.fetch(200, &body(&v), "2026-11-24").unwrap();
    let csv = fs::read_to_string(d.vintages.join("2026-11-24.csv")).unwrap();
    assert!(csv.contains("\n2025-12,129.123\n2026-01,128.15\n"), "{csv}");
    let o = d.fetch(200, &body(&v), "2026-11-25").unwrap();
    assert!(!o.written && o.revisions.is_empty(), "{:?}", o.revisions);
}

#[test]
fn a_level_is_written_with_at_least_two_decimals() {
    let d = Dirs::new("two_decimals");
    let mut v = VALUES.to_vec();
    v[0].1 = "128.9";
    d.fetch(200, &body(&v), "2026-11-24").unwrap();
    let csv = fs::read_to_string(d.vintages.join("2026-11-24.csv")).unwrap();
    assert!(csv.contains("\n2025-12,128.90\n"), "{csv}");
}

#[test]
fn a_vintage_level_that_is_not_a_number_is_an_error() {
    // `nan` compares equal to nothing and different from nothing: it would hide revisions.
    for bad in ["nan", "inf", "-inf"] {
        let d = Dirs::new(&format!("level_{bad}"));
        fs::create_dir_all(&d.vintages).unwrap();
        let text = format!("month,index\n2026-01,{bad}\n");
        fs::write(d.vintages.join("2026-11-01.csv"), text).unwrap();
        let e = d
            .fetch(200, &body(&VALUES), "2026-11-24")
            .expect_err(bad)
            .to_string();
        assert!(e.contains("2026-11-01.csv") && e.contains(bad), "{e}");
    }
}

#[test]
fn a_cached_raw_that_no_longer_matches_its_name_is_an_error() {
    let d = Dirs::new("corrupt_raw");
    let text = body(&VALUES);
    let o = d.fetch(200, &text, "2026-11-24").unwrap();
    let raw = d.cache.join("eurostat").join(format!("{}.raw", o.sha256));
    fs::write(&raw, "truncated").unwrap();
    let e = d.fetch(200, &text, "2026-11-25").unwrap_err().to_string();
    assert!(e.contains(&o.sha256) && e.contains("SHA-256"), "{e}");
}

#[test]
fn a_transport_failure_is_reported() {
    let d = Dirs::new("down");
    let mut t = FixtureTransport::failing("connection refused");
    let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
    let e = fetch_hicpxt(&mut t, &d.cache, &d.vintages, day).unwrap_err();
    assert!(e.to_string().contains("connection refused"), "{e}");
}

#[test]
fn the_user_agent_is_generic() {
    let ua = USER_AGENT.to_lowercase();
    for private in ["infl", "@", "http"] {
        assert!(!ua.contains(private), "{ua}");
    }
}

#[test]
fn the_committed_fixings_file_reads_as_a_vintage() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/fixings/hicpxt_ea_i15.csv");
    let t = infl_fetch::vintage::read(&p).unwrap();
    assert!((t[&month("2025-12")] - 128.91).abs() < 1e-12);
}
