//! Synthetic variants of a scenario day that differ only by the surprise of its prints, so that
//! a policy cannot learn the day's script ("the market rises after the print").
//!
//! A variant of surprise s (tenths of a percentage point) sets `actual = consensus + s/10` for
//! every `[[prints]]` entry of `scenario.toml`, headline and core alike, and renames the `id` to
//! `<base>-<u|d|n><|s|>`. A mirrored variant (`-bm`) also reflects the Brent anchors of
//! `drivers.csv` around the first one (v' = 2 v₀ - v, to the cent), so that the day's oil trend
//! changes sign. Nothing else changes (curves, headlines, news). The variants are training
//! material, written outside `scenarios/`, never shipped as scenarios.

use std::path::Path;

/// How a variant differs from its day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Variant {
    /// Surprise of every print, tenths of a percentage point.
    pub surprise_tenths: i32,
    /// The Brent anchors reflected around the first one.
    pub brent_mirrored: bool,
}

impl Variant {
    /// The id of this variant of `base`.
    pub fn id(&self, base: &str) -> String {
        let s = self.surprise_tenths;
        let sign = match s.signum() {
            1 => 'u',
            -1 => 'd',
            _ => 'n',
        };
        let brent = if self.brent_mirrored { "-bm" } else { "" };
        format!("{base}-{sign}{}{brent}", s.unsigned_abs())
    }
}

/// `drivers.csv` with the Brent anchors reflected around the first one.
pub fn mirrored_drivers(csv: &str) -> Result<String, String> {
    // In cents, so that the reflection is exact to the cent.
    let cents = |v: &str| -> Result<i64, String> {
        let x: f64 = v.trim().parse().map_err(|e| format!("Brent `{v}`: {e}"))?;
        Ok((x * 100.0).round() as i64)
    };
    let mut first = None;
    let mut out = String::with_capacity(csv.len());
    for line in csv.lines() {
        let fields: Vec<&str> = line.split(',').collect();
        match fields.as_slice() {
            [time, driver, value] if driver.trim() == "brent" => {
                let c = cents(value)?;
                let c0 = *first.get_or_insert(c);
                let m = 2 * c0 - c;
                if m <= 0 {
                    return Err(format!("Brent {value} reflected below zero"));
                }
                out.push_str(&format!("{time},{driver},{}.{:02}", m / 100, m % 100));
            }
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    if first.is_none() {
        return Err("drivers.csv: no Brent anchor".into());
    }
    Ok(out)
}

/// `scenario.toml` with that surprise.
pub fn variant_toml(text: &str, id: &str, surprise_tenths: i32) -> Result<String, String> {
    // Sections: the top level, then one per `[...]` header, kept in order.
    let mut sections: Vec<Vec<String>> = vec![Vec::new()];
    for line in text.lines() {
        if line.trim_start().starts_with('[') {
            sections.push(Vec::new());
        }
        sections
            .last_mut()
            .expect("one at least")
            .push(line.to_owned());
    }
    let key = |line: &str, k: &str| {
        let (lhs, rhs) = line.split_once('=')?;
        (lhs.trim() == k).then(|| rhs.trim().to_owned())
    };
    let mut renamed = false;
    for line in &mut sections[0] {
        if key(line, "id").is_some() {
            *line = format!("id = \"{id}\"");
            renamed = true;
        }
    }
    if !renamed {
        return Err("scenario.toml: no top-level `id`".into());
    }
    for section in sections.iter_mut().skip(1) {
        if section[0].trim() != "[[prints]]" {
            continue;
        }
        let consensus = section
            .iter()
            .find_map(|l| key(l, "consensus"))
            .ok_or("a print without `consensus`")?;
        let consensus: f64 = consensus
            .parse()
            .map_err(|e| format!("consensus `{consensus}`: {e}"))?;
        // In thousandths of a point, so that 1.7 + 0.3 is 2.0 exactly.
        let thousandths = (consensus * 1000.0).round() as i64 + 100 * i64::from(surprise_tenths);
        let actual = thousandths as f64 / 1000.0;
        let at = section
            .iter()
            .position(|l| key(l, "actual").is_some())
            .ok_or("a print without `actual`")?;
        section[at] = format!("actual = {actual:?}");
    }
    let mut out = sections.concat().join("\n");
    out.push('\n');
    Ok(out)
}

/// Writes under `out` these variants of `base` of `scenarios_dir`, and a copy
/// of its `banks.toml`; their ids.
pub fn write_variants(
    scenarios_dir: &Path,
    base: &str,
    out: &Path,
    variants: &[Variant],
) -> Result<Vec<String>, String> {
    let io = |what: &Path, e: std::io::Error| format!("{}: {e}", what.display());
    let from = scenarios_dir.join(base);
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| io(p, e));
    let toml = read(&from.join("scenario.toml"))?;
    let drivers = read(&from.join("drivers.csv"))?;
    let banks = read(&scenarios_dir.join("banks.toml"))?;
    // Written beside, then renamed: two runs sharing `out` never read half a file.
    let write = |p: &Path, text: &str| {
        // Unique to this process and this call: threads of one process share the pid.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = p.with_extension(format!("tmp{}-{n}", std::process::id()));
        std::fs::write(&tmp, text).map_err(|e| io(&tmp, e))?;
        std::fs::rename(&tmp, p).map_err(|e| io(p, e))
    };
    std::fs::create_dir_all(out).map_err(|e| io(out, e))?;
    write(&out.join("banks.toml"), &banks)?;
    let mut ids = Vec::with_capacity(variants.len());
    for v in variants {
        let id = v.id(base);
        let dir = out.join(&id);
        std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
        write(
            &dir.join("scenario.toml"),
            &variant_toml(&toml, &id, v.surprise_tenths)?,
        )?;
        let drivers = if v.brent_mirrored {
            mirrored_drivers(&drivers)?
        } else {
            drivers.clone()
        };
        write(&dir.join("drivers.csv"), &drivers)?;
        ids.push(id);
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_scenario::Scenario;

    fn shipped() -> &'static Path {
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios"))
    }

    fn v(surprise_tenths: i32, brent_mirrored: bool) -> Variant {
        Variant {
            surprise_tenths,
            brent_mirrored,
        }
    }

    #[test]
    fn ids_name_the_sign_and_the_size() {
        assert_eq!(v(2, false).id("2026-03-03"), "2026-03-03-u2");
        assert_eq!(v(-3, false).id("2026-03-03"), "2026-03-03-d3");
        assert_eq!(v(0, true).id("2026-03-03"), "2026-03-03-n0-bm");
    }

    #[test]
    fn mirrored_brent_is_reflected_around_its_first_anchor() {
        let csv = "# comment\ntime,driver,value\n06:00,brent,78.60\n08:00,brent,79.40\n20:30,brent,81.45\n";
        // 2 · 78.60 - 79.40 = 77.80; 2 · 78.60 - 81.45 = 75.75.
        let want = "# comment\ntime,driver,value\n06:00,brent,78.60\n08:00,brent,77.80\n20:30,brent,75.75\n";
        assert_eq!(mirrored_drivers(csv).unwrap(), want);
    }

    #[test]
    fn a_variant_changes_the_surprise_of_every_print_and_nothing_else() {
        let dir = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/tmp/variants-test"
        ));
        let all = [v(-2, false), v(0, true), v(3, false)];
        let ids = write_variants(shipped(), "2026-03-03", dir, &all).unwrap();
        let base = Scenario::load(&shipped().join("2026-03-03")).unwrap();
        // The shipped day: 1.9 vs 1.7 headline, 2.4 vs 2.2 core.
        assert_eq!(base.prints.len(), 2);
        for (id, s) in ids.iter().zip([-0.2, 0.0, 0.3]) {
            let v = Scenario::load(&dir.join(id)).unwrap();
            assert_eq!(&v.id, id);
            assert_eq!(v.prints.len(), base.prints.len());
            for (p, b) in v.prints.iter().zip(&base.prints) {
                assert!((p.print.surprise() - s).abs() < 1e-9, "{id}: {:?}", p.print);
                assert!((p.print.consensus - b.print.consensus).abs() < 1e-12);
                assert_eq!(p.time, b.time);
            }
            assert_eq!(v.inflation_open, base.inflation_open);
            let drivers = |d: &Path| std::fs::read_to_string(d.join("drivers.csv")).unwrap();
            let shipped_drivers = drivers(&shipped().join("2026-03-03"));
            let want = if id.ends_with("-bm") {
                mirrored_drivers(&shipped_drivers).unwrap()
            } else {
                shipped_drivers
            };
            assert_eq!(drivers(&dir.join(id)), want);
        }
        assert!(dir.join("banks.toml").exists());
    }
}
