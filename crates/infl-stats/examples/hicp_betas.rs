//! β_c of the macro prints : the response of the EA HICP
//! y/y to the national ones, from monthly changes of the rates. Two fits: one country at a
//! time (E[ΔEA | Δcountry], what a single national print says, weight plus common shocks) and
//! the four countries together (the partial responses, what several prints of the same month
//! say once added up: the univariate ones would count the common shock once per country).
//!
//! Data: the committed Eurostat extracts of `data/calibration/` (see its SOURCES.md).
//! `cargo run -p infl-stats --example hicp_betas > data/calibration/hicp_betas.txt`

use std::collections::BTreeMap;

use infl_stats::{Fit, changes};

const MANR: &str = include_str!("../../../data/calibration/prc_hicp_manr.csv");
const COW: &str = include_str!("../../../data/calibration/prc_hicp_cow.csv");
/// FRCPIxT index: excludes tobacco, unlike the FR CPI flash, so a proxy.
const FRCPI: &str = include_str!("../../../data/fixings/frcpixt_fr_i15.csv");
const COUNTRIES: [&str; 4] = ["DE", "FR", "IT", "ES"];

/// `geo → period → value` from Eurostat SDMX-CSV.
fn read(csv: &str) -> BTreeMap<String, BTreeMap<String, f64>> {
    let mut lines = csv.lines();
    let head: Vec<&str> = lines.next().expect("header").split(',').collect();
    let col = |name| head.iter().position(|h| *h == name).expect(name);
    let (geo, period, value) = (col("geo"), col("TIME_PERIOD"), col("OBS_VALUE"));
    let mut out: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
    for line in lines.filter(|l| !l.is_empty()) {
        let f: Vec<&str> = line.split(',').collect();
        let v: f64 = f[value]
            .parse()
            .unwrap_or_else(|_| panic!("value in {line}"));
        out.entry(f[geo].to_owned())
            .or_default()
            .insert(f[period].to_owned(), v);
    }
    out
}

fn main() {
    let rates = read(MANR);
    let months: Vec<&String> = rates["EA"].keys().collect();
    let monthly = |geo: &str| -> Vec<Option<f64>> {
        let series: Vec<Option<f64>> = months.iter().map(|m| rates[geo].get(*m).copied()).collect();
        changes(&series, 1, series.len())
    };
    // changes() returns len − 1 changes, newest last: the k-th ends on months[k + 1].
    let ends = &months[1..];
    let ea = monthly("EA");
    let weights = read(COW);

    println!(
        "Monthly changes of the HICP y/y (pp), {} to {}, {} months. EA = euro area, changing composition.",
        ends[0],
        ends[ends.len() - 1],
        ends.len()
    );
    println!("Weight: Eurostat prc_hicp_cow COWEA, per mille / 10, mean 2015-2025 and 2025.");
    println!();
    println!("country  window     n   beta    se     corr   weight_mean  weight_2025");
    for c in COUNTRIES {
        let x = monthly(c);
        let w = &weights[c];
        let w_mean = w.values().sum::<f64>() / w.len() as f64 / 10.0;
        let w_last = w["2025"] / 10.0;
        print_fits(
            c,
            &x,
            &ea,
            ends,
            &format!("{w_mean:>10.1}% {w_last:>10.1}%"),
        );
    }

    // FR CPI y/y from the index, unrounded, on the same months.
    let index: BTreeMap<&str, f64> = FRCPI
        .lines()
        .filter(|l| l.starts_with(|c: char| c.is_ascii_digit()))
        .map(|l| {
            let (m, v) = l.split_once(',').expect("month,index");
            (m, v.parse().expect("index"))
        })
        .collect();
    let year_before = |m: &str| {
        let year: u32 = m[..4].parse().expect("year");
        format!("{}{}", year - 1, &m[4..])
    };
    let fr_cpi: Vec<Option<f64>> = months
        .iter()
        .map(|m| {
            let (now, then) = (index.get(m.as_str())?, index.get(year_before(m).as_str())?);
            Some(100.0 * (now / then - 1.0))
        })
        .collect();
    let x = changes(&fr_cpi, 1, fr_cpi.len());
    print_fits("FR CPI", &x, &ea, ends, "   (FRCPIxT proxy)");

    let national: Vec<Vec<Option<f64>>> = COUNTRIES.iter().map(|c| monthly(c)).collect();
    let single = Fit::of(national[0].iter().copied().zip(ea.iter().copied()));
    let solved = joint(&national[..1], &ea, ends, false).beta[0];
    assert!(
        (single.beta.expect("DE") - solved).abs() < 1e-9,
        "joint solver"
    );

    println!();
    println!("Joint fit, EA change on the four changes with a constant: beta (se), sum (se).");
    let with_fr_cpi = [&national[0], &x, &national[2], &national[3]].map(|v| v.clone());
    for (label, xs) in [
        ("DE FR IT ES", national.as_slice()),
        ("DE FRCPI IT ES", &with_fr_cpi[..]),
    ] {
        for (window, drop_2022) in [("all", false), ("ex-2022", true)] {
            let j = joint(xs, &ea, ends, drop_2022);
            let betas: Vec<String> = j
                .beta
                .iter()
                .zip(&j.se)
                .map(|(b, se)| format!("{b:.3} ({se:.3})"))
                .collect();
            println!(
                "{label:<15} {window:<8} n {:>3}  {}  sum {:.3} ({:.3})",
                j.n,
                betas.join("  "),
                j.sum,
                j.sum_se
            );
        }
    }
}

struct Joint {
    n: usize,
    beta: Vec<f64>,
    se: Vec<f64>,
    sum: f64,
    sum_se: f64,
}

/// Least squares of `y` on the `xs` and a constant, over the months where all are known:
/// β = (X'X)⁻¹X'y, var(β) = s²(X'X)⁻¹ with s² = SSE/(n − k) (Greene, multiple regression).
fn joint(xs: &[Vec<Option<f64>>], y: &[Option<f64>], ends: &[&String], drop_2022: bool) -> Joint {
    let rows: Vec<(Vec<f64>, f64)> = (0..y.len())
        .filter(|&t| !(drop_2022 && ends[t].starts_with("2022")))
        .filter_map(|t| {
            let mut row = vec![1.0];
            for x in xs {
                row.push(x[t]?);
            }
            Some((row, y[t]?))
        })
        .collect();
    let k = xs.len() + 1;
    let mut xtx = vec![vec![0.0; k]; k];
    let mut xty = vec![0.0; k];
    for (row, yt) in &rows {
        for i in 0..k {
            xty[i] += row[i] * yt;
            for j in 0..k {
                xtx[i][j] += row[i] * row[j];
            }
        }
    }
    let inv = invert(xtx);
    let beta: Vec<f64> = (0..k)
        .map(|i| (0..k).map(|j| inv[i][j] * xty[j]).sum())
        .collect();
    let sse: f64 = rows
        .iter()
        .map(|(row, yt)| (yt - row.iter().zip(&beta).map(|(a, b)| a * b).sum::<f64>()).powi(2))
        .sum();
    let s2 = sse / (rows.len() - k) as f64;
    let slopes = 1..k;
    Joint {
        n: rows.len(),
        beta: beta[1..].to_vec(),
        se: slopes.clone().map(|i| (s2 * inv[i][i]).sqrt()).collect(),
        sum: beta[1..].iter().sum(),
        sum_se: (s2
            * slopes
                .clone()
                .flat_map(|i| slopes.clone().map(move |j| (i, j)))
                .map(|(i, j)| inv[i][j])
                .sum::<f64>())
        .sqrt(),
    }
}

/// Gauss-Jordan with partial pivoting; X'X of a few well-spread regressors is invertible.
fn invert(mut a: Vec<Vec<f64>>) -> Vec<Vec<f64>> {
    let k = a.len();
    let mut inv: Vec<Vec<f64>> = (0..k)
        .map(|i| (0..k).map(|j| f64::from(u8::from(i == j))).collect())
        .collect();
    for col in 0..k {
        let pivot = (col..k)
            .max_by(|&r, &s| a[r][col].abs().total_cmp(&a[s][col].abs()))
            .expect("rows");
        assert!(a[pivot][col].abs() > 1e-12, "singular X'X");
        a.swap(col, pivot);
        inv.swap(col, pivot);
        let d = a[col][col];
        for j in 0..k {
            a[col][j] /= d;
            inv[col][j] /= d;
        }
        for r in (0..k).filter(|&r| r != col) {
            let f = a[r][col];
            for j in 0..k {
                a[r][j] -= f * a[col][j];
                inv[r][j] -= f * inv[col][j];
            }
        }
    }
    inv
}

fn print_fits(name: &str, x: &[Option<f64>], ea: &[Option<f64>], ends: &[&String], tail: &str) {
    for (window, drop_2022) in [("all", false), ("ex-2022", true)] {
        let fit = Fit::of(
            ends.iter()
                .zip(x.iter().zip(ea))
                .filter(|(m, _)| !(drop_2022 && m.starts_with("2022")))
                .map(|(_, (x, y))| (*x, *y)),
        );
        println!(
            "{name:<8} {window:<8} {:>4} {:>6.3} {:>6.3} {:>6.3} {tail}",
            fit.n,
            fit.beta.unwrap_or(f64::NAN),
            fit.beta_se.unwrap_or(f64::NAN),
            fit.corr.unwrap_or(f64::NAN),
        );
    }
}
