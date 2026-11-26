//! `infl-cli fetch`: public data, by hand. The only command that uses the network.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, NaiveDate};
use infl_fetch::{Outcome, UreqTransport, fetch_hicpxt};

use crate::AnyResult;

pub fn hicpxt(cache: &Path, vintages: &Path) -> AnyResult<()> {
    let o = fetch_hicpxt(&mut UreqTransport::default(), cache, vintages, today()?)?;
    print!("{}", render(&o));
    Ok(())
}

/// Today in UTC; it only names the vintage.
fn today() -> AnyResult<NaiveDate> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let now = DateTime::from_timestamp(secs.try_into()?, 0).ok_or("clock out of range")?;
    Ok(now.date_naive())
}

fn render(o: &Outcome) -> String {
    let mut out = format!(
        "HICPxT, dataset last update {}, raw sha256 {}\n",
        o.last_update, o.sha256
    );
    let path = o.vintage.display();
    if !o.written {
        out.push_str(&format!("nothing new since {path}: nothing written\n"));
        return out;
    }
    out.push_str(&format!("wrote {path}\n"));
    let Some(previous) = &o.previous else {
        out.push_str("first vintage: nothing to compare with\n");
        return out;
    };
    out.push_str(&format!("compared with {}:\n", previous.display()));
    for m in &o.new_months {
        out.push_str(&format!("  new      {m}\n"));
    }
    for r in &o.revisions {
        out.push_str(&format!("  revised  {r}\n"));
    }
    if o.revisions.is_empty() {
        out.push_str("  no revision\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_fetch::Revision;

    fn outcome() -> Outcome {
        Outcome {
            sha256: "ab".into(),
            last_update: "18/11/26".into(),
            vintage: "v/2026-11-24.csv".into(),
            written: true,
            previous: None,
            revisions: Vec::new(),
            new_months: Vec::new(),
        }
    }

    #[test]
    fn the_report_says_what_was_written_and_revised() {
        let first = render(&outcome());
        assert!(first.contains("wrote v/2026-11-24.csv") && first.contains("first vintage"));
        let revised = render(&Outcome {
            previous: Some("v/2026-11-01.csv".into()),
            revisions: vec![Revision {
                month: "2025-12".parse().unwrap(),
                old: 128.91,
                new: 128.89,
            }],
            new_months: vec!["2026-10".parse().unwrap()],
            ..outcome()
        });
        for want in [
            "2026-11-01",
            "2025-12: 128.91 -> 128.89",
            "new      2026-10",
        ] {
            assert!(revised.contains(want), "{want}: {revised}");
        }
        let same = render(&Outcome {
            written: false,
            ..outcome()
        });
        assert!(same.contains("nothing written") && !same.contains("wrote"));
    }
}
