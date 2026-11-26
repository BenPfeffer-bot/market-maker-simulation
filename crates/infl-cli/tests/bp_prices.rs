//! Outright prices of `infl-cli price` and `infl-cli run` are in basis points.

use std::path::Path;
use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(args)
        .output()
        .unwrap()
}

/// Standard output of a command that succeeds.
fn out(args: &[&str]) -> String {
    let o = cli(args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

// 244.875 bp, written one way only; the fair rate is some 200 bp, not 2%.
#[test]
fn a_swap_is_priced_in_bp() {
    {
        let text = out(&["price", "zcis", "10y", "244.875", "25mm"]);
        let first = text.lines().next().unwrap();
        assert!(first.contains("ZCIS 10y 244.875 bp "), "{first}");
        let fair = text.lines().find(|l| l.contains("fair ZC rate")).unwrap();
        let words: Vec<&str> = fair.split_whitespace().collect();
        let (tick, exact): (f64, f64) = (
            words[3].parse().unwrap(),
            words[4].trim_start_matches('(').parse().unwrap(),
        );
        assert!((100.0..300.0).contains(&tick), "{fair}");
        assert!((tick - exact).abs() <= 0.0631, "nearest eighth: {fair}");
        assert_eq!(words[5], "bp)", "{fair}");
        assert!(!text.contains("2.44875"), "{text}");
    }
    for short in ["244+7", "244 7/8"] {
        let o = cli(&["price", "zcis", "10y", short, "25mm"]);
        assert!(!o.status.success(), "{short}");
        let e = String::from_utf8_lossy(&o.stderr);
        assert!(e.contains("write 244.875"), "{e}");
    }
    let o = cli(&["price", "zcis", "10y", "2.45", "25mm"]);
    assert!(!o.status.success());
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(e.contains("prices are in bp"), "{e}");
}

// The opening 10y of the scenario is 2.09%: 209 bp.
#[test]
fn the_day_prints_its_curve_in_bp() {
    let text = out(&["run", "2026-03-03", "--no-noise"]);
    let mut lines = text.lines().skip(1);
    let title = lines.next().unwrap();
    assert!(title.contains("ZC curve, bp"), "{title}");
    let header: Vec<&str> = lines.next().unwrap().split_whitespace().collect();
    let first: Vec<&str> = lines
        .find(|l| l.trim_start().starts_with("07:00:00"))
        .unwrap()
        .split_whitespace()
        .collect();
    let ten = header.iter().position(|h| *h == "10y").unwrap();
    let bp: f64 = first[ten].parse().unwrap();
    assert!((bp - 209.0).abs() < 0.01, "{first:?}");
}
