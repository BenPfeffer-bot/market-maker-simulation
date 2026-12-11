//! `infl-cli`: headless entry point for the simulator.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use infl_core::{Bp8, Tenor, YearMonth, parse_notional_eur};
use infl_curves::{DiscountCurve, FixingSeries, InflationCurve, Seasonality};
use infl_pricing::{Direction, FrZcis, Zcis, ZcisRisk};
use infl_scenario::shipped::shipped;
use serde::Deserialize;

use play::PlayArgs;

mod bonds;
mod bot;
mod chart;
mod debrief;
mod export;
mod fetch;
mod guide;
mod platforms;
mod play;
mod rates;
mod run;
mod scenario;
mod train;

/// Headless runner for the EUR inflation market-making simulator.
#[derive(Debug, Parser)]
#[command(name = "infl-cli", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Price an instrument against curves.
    Price {
        #[command(subcommand)]
        instrument: Instrument,
    },
    /// Run a scenario day headless and print the fair curve every minute.
    Run {
        /// Scenario id (directory name under --scenarios-dir), e.g. 2026-03-03.
        scenario: String,
        /// Master seed; defaults to the scenario's default seed.
        #[arg(long)]
        seed: Option<u64>,
        #[arg(long, default_value_os_t = shipped("scenarios"))]
        scenarios_dir: PathBuf,
        /// Print a curve line every N minutes.
        #[arg(long, default_value_t = 1)]
        every_min: i64,
        /// Switch off market noise (drivers and prints only).
        #[arg(long)]
        no_noise: bool,
        /// Without the broker's auctions.
        #[arg(long)]
        no_auctions: bool,
        /// Without prices given to brokers.
        #[arg(long)]
        no_brokers: bool,
        #[arg(long, default_value_os_t = shipped("data/fixings/hicpxt_ea_i15.csv"))]
        fixings: PathBuf,
    },
    /// Play a scenario day in the terminal (type `help` once started).
    Play(PlayArgs),
    /// Let an example bot play a scenario day headless and journal it like a player's.
    Bot(bot::BotArgs),
    /// Train the trader of a named bank offline and write its weights with their provenance.
    Train(train::TrainArgs),
    /// Play a scenario day with a tutor (in French): brief, lessons, goals, review. The
    /// session is the one `play` would give for the same commands.
    Guide {
        #[command(flatten)]
        args: PlayArgs,
        /// Begin with this lesson (`lecons` lists them once started).
        #[arg(long)]
        lesson: Option<String>,
    },
    /// Re-run a complete journal and show where the PnL came from and who was behind
    /// each flow. Refused if the journal is incomplete or the re-run diverges.
    Debrief {
        journal: PathBuf,
        /// Only the flows whose agent was informed.
        #[arg(long)]
        informed: bool,
        /// Show at most N flows, in time order (default: all).
        #[arg(long, value_name = "N")]
        flows: Option<usize>,
        /// List the auction interests that never traded too.
        #[arg(long)]
        all_auctions: bool,
        /// List the prices that the others gave to brokers too.
        #[arg(long)]
        all_brokers: bool,
        /// Show the two legs under each package.
        #[arg(long)]
        legs: bool,
        #[arg(long, default_value_os_t = shipped("scenarios"))]
        scenarios_dir: PathBuf,
        #[arg(long, default_value_os_t = shipped("data/fixings/hicpxt_ea_i15.csv"))]
        fixings: PathBuf,
        /// FRCPIxT fixings of a session with `--frcpi`, as `play --fr-fixings`.
        #[arg(long, default_value_os_t = shipped("data/fixings/frcpixt_fr_i15.csv"))]
        fr_fixings: PathBuf,
    },
    /// Re-run a journal's player commands and check the event stream is identical.
    Replay {
        journal: PathBuf,
        #[arg(long, default_value_os_t = shipped("scenarios"))]
        scenarios_dir: PathBuf,
        #[arg(long, default_value_os_t = shipped("data/fixings/hicpxt_ea_i15.csv"))]
        fixings: PathBuf,
        /// FRCPIxT fixings of a session with `--frcpi`, as `play --fr-fixings`.
        #[arg(long, default_value_os_t = shipped("data/fixings/frcpixt_fr_i15.csv"))]
        fr_fixings: PathBuf,
    },
    /// Write a journal as Parquet files, one per event family, with their schema.
    Export {
        journal: PathBuf,
        /// Parquet (the only format).
        #[arg(long, required = true)]
        parquet: bool,
        /// Directory to write; default: the journal's path with `.parquet` for `.jsonl`.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Write a journal as an HTML page of charts (TradingView Lightweight Charts).
    Chart {
        journal: PathBuf,
        /// Page to write; default: the journal's path with `.html`.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Fetch public data (the only command that uses the network).
    Fetch {
        #[command(subcommand)]
        series: Series,
    },
    /// Scenario tooling.
    Scenario {
        #[command(subcommand)]
        action: ScenarioAction,
    },
}

#[derive(Debug, Subcommand)]
enum Series {
    /// Euro-area HICPxT from Eurostat: a cached raw, and a new vintage if anything changed.
    Hicpxt {
        #[arg(long, default_value = "data/cache")]
        cache_dir: PathBuf,
        #[arg(long, default_value = "data/vintages/hicpxt_ea")]
        vintages_dir: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum ScenarioAction {
    /// Check that a scenario loads and that every number has its provenance.
    Validate {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        id: Option<String>,
        /// Every scenario of --scenarios-dir.
        #[arg(long)]
        all: bool,
        #[arg(long, default_value_os_t = shipped("scenarios"))]
        scenarios_dir: PathBuf,
    },
    /// Vendor rows of a curves snapshot into a scenario: checks the file's SHA-256 against its
    /// SOURCES.toml, keeps per series the latest row known at the open, writes
    /// <id>/snapshots/<file> and prints its [[snapshot]] entry for provenance.toml. The entry's
    /// repo is the upstream's: write it as "curves repository" before publishing.
    Import {
        id: String,
        /// The snapshots directory, holding SOURCES.toml and the file.
        #[arg(long)]
        from: PathBuf,
        /// The file, e.g. bund_curve_observations.csv.
        #[arg(long)]
        file: String,
        /// Series to keep, comma-separated.
        #[arg(long, value_delimiter = ',', required = true)]
        series: Vec<String>,
        #[arg(long, default_value_os_t = shipped("scenarios"))]
        scenarios_dir: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum Instrument {
    /// EUR HICPxT zero-coupon inflation swap, spot-starting.
    Zcis {
        /// Tenor, e.g. 10y.
        tenor: Tenor,
        /// Fixed rate in bp, decimals: 244.875.
        #[arg(allow_hyphen_values = true)]
        rate: Bp8,
        /// Notional: 25mm, 1.5bn or an amount in EUR.
        notional: String,
        /// Receive fixed / pay inflation (short inflation). Default: pay fixed (long).
        #[arg(long)]
        receive: bool,
        /// Trade (and valuation) date.
        #[arg(long, default_value = "2026-03-03")]
        trade_date: NaiveDate,
        /// Curves file (TOML).
        #[arg(long, default_value_os_t = shipped("data/samples/curves_2026-03-03.toml"))]
        curves: PathBuf,
        /// HICPxT fixings file (CSV).
        #[arg(long, default_value_os_t = shipped("data/fixings/hicpxt_ea_i15.csv"))]
        fixings: PathBuf,
    },
    /// French CPI ex-tobacco zero-coupon inflation swap, spot-starting (M8): 3-month lag,
    /// daily interpolated as the OATi.
    Frzcis {
        /// Tenor, e.g. 10y.
        tenor: Tenor,
        /// Fixed rate in bp, decimals: 177.5.
        #[arg(allow_hyphen_values = true)]
        rate: Bp8,
        /// Notional: 25mm, 1.5bn or an amount in EUR.
        notional: String,
        /// Receive fixed / pay inflation (short inflation). Default: pay fixed (long).
        #[arg(long)]
        receive: bool,
        /// Trade (and valuation) date.
        #[arg(long, default_value = "2026-03-03")]
        trade_date: NaiveDate,
        /// Curves file (TOML) with a `[frcpi]` section.
        #[arg(long, default_value_os_t = shipped("data/samples/curves_2026-03-03.toml"))]
        curves: PathBuf,
        /// FRCPIxT fixings file (CSV).
        #[arg(long, default_value_os_t = shipped("data/fixings/frcpixt_fr_i15.csv"))]
        fixings: PathBuf,
    },
}

#[derive(Debug, Deserialize)]
struct CurvesFile {
    as_of: String,
    inflation: InflationSection,
    discount: DiscountSection,
    /// FRCPIxT ZC pillars, for `price frzcis`.
    #[serde(default)]
    frcpi: Option<InflationSection>,
}

#[derive(Debug, Deserialize)]
struct InflationSection {
    pillars: Vec<(String, f64)>,
    seasonality_years: u32,
}

#[derive(Debug, Deserialize)]
struct DiscountSection {
    pillars: Vec<(String, f64)>,
}

pub(crate) type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

fn percent_pillars(raw: &[(String, f64)]) -> AnyResult<Vec<(Tenor, f64)>> {
    raw.iter()
        .map(|(t, r)| Ok((t.parse::<Tenor>()?, r / 100.0)))
        .collect()
}

fn is_closed_pipe(e: &(dyn std::error::Error + 'static)) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
}

pub(crate) fn read(path: &Path) -> AnyResult<String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()).into())
}

pub(crate) fn eur(x: f64) -> String {
    let neg = x < 0.0;
    let s = format!("{:.0}", x.abs());
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{out}", if neg && s != "0" { "-" } else { "" })
}

#[allow(clippy::too_many_arguments)]
fn price_zcis(
    tenor: Tenor,
    rate: Bp8,
    notional: &str,
    receive: bool,
    trade_date: NaiveDate,
    curves: &Path,
    fixings: &Path,
) -> AnyResult<()> {
    let notional =
        parse_notional_eur(notional).ok_or_else(|| format!("invalid notional `{notional}`"))?;
    let file: CurvesFile = toml::from_str(&read(curves)?)?;
    let as_of: NaiveDate = file.as_of.parse()?;
    if as_of != trade_date {
        return Err(format!("curves are as of {as_of}, trade date is {trade_date}").into());
    }
    let known = FixingSeries::from_csv_str(&read(fixings)?)?.known_as_of(trade_date);
    let (last_month, last_level) = known.last().ok_or("no fixings known at trade date")?;
    let seasonality = Seasonality::estimate(&known, last_month, file.inflation.seasonality_years)?;

    let direction = if receive {
        Direction::ReceiveFixed
    } else {
        Direction::PayFixed
    };
    let swap = Zcis::spot_start(trade_date, tenor, rate, notional, direction);
    let base: YearMonth = swap.base_month();
    let infl = InflationCurve::new(
        base,
        percent_pillars(&file.inflation.pillars)?,
        seasonality,
        known,
    )?;
    let disc = DiscountCurve::new(trade_date, percent_pillars(&file.discount.pillars)?)?;
    let r: ZcisRisk = swap.risk(&infl, &disc)?;
    let v = &r.valuation;
    let fair = swap.fair_rate(&infl)?;

    let side = if receive {
        "receive fixed (short inflation)"
    } else {
        "pay fixed (long inflation)"
    };
    println!(
        "EUR HICPxT ZCIS {tenor} {rate} bp  {} EUR  {side}",
        eur(notional as f64)
    );
    println!(
        "  trade {trade_date}  effective {}  maturity {}  payment {}",
        swap.effective,
        swap.maturity(),
        swap.payment_date()
    );
    println!(
        "  base month {}  end month {}  (3m lag, no interpolation)",
        swap.base_month(),
        swap.end_month()
    );
    println!("  last known fixing {last_month} = {last_level:.2}");
    println!();
    println!("  I(base)          {:>12.4}", v.base_index);
    println!("  E[I(end)]        {:>12.4}", v.end_index);
    println!(
        "  index ratio      {:>12.6}   (1+K)^N {:.6}",
        v.index_ratio, v.fixed_compound
    );
    println!(
        "  fair ZC rate     {:>12}   ({:.3} bp)",
        Bp8::from_rate_nearest(fair).to_string(),
        fair * 10_000.0
    );
    println!("  DF(payment)      {:>12.6}", v.df);
    println!();
    println!("  PV               {:>12} EUR", eur(v.pv));
    println!(
        "  infl PV01        {:>12} EUR/bp (all pillars +1bp)",
        eur(r.pv01)
    );
    for (t, x) in &r.pv01_by_pillar {
        println!("    pillar {:>4}    {:>12} EUR/bp", t.to_string(), eur(*x));
    }
    println!("  discount DV01    {:>12} EUR/bp", eur(r.discount_dv01));
    println!("  carry 1d         {:>12} EUR", eur(r.carry_1d));
    let roll_bp = if r.pv01.abs() > 0.0 {
        r.carry_roll_1m / r.pv01
    } else {
        0.0
    };
    println!(
        "  carry+roll 1m    {:>12} EUR  ({roll_bp:+.2} bp of BE)",
        eur(r.carry_roll_1m)
    );
    println!();
    println!(
        "  curves: {} (synthetic), fixings: {}",
        curves.display(),
        fixings.display()
    );
    Ok(())
}

/// `price frzcis`: the FR ZCIS pricer on the `[frcpi]` pillars of the curves file.
#[allow(clippy::too_many_arguments)]
fn price_frzcis(
    tenor: Tenor,
    rate: Bp8,
    notional: &str,
    receive: bool,
    trade_date: NaiveDate,
    curves: &Path,
    fixings: &Path,
) -> AnyResult<()> {
    let notional =
        parse_notional_eur(notional).ok_or_else(|| format!("invalid notional `{notional}`"))?;
    let file: CurvesFile = toml::from_str(&read(curves)?)?;
    let as_of: NaiveDate = file.as_of.parse()?;
    if as_of != trade_date {
        return Err(format!("curves are as of {as_of}, trade date is {trade_date}").into());
    }
    let fr = file
        .frcpi
        .as_ref()
        .ok_or_else(|| format!("{}: no [frcpi] section", curves.display()))?;
    // INSEE publishes the final index around mid-M+1: known from the 1st of M+2.
    let known = FixingSeries::from_csv_str(&read(fixings)?)?.known_by_m_plus_2(trade_date);
    let (last_month, last_level) = known.last().ok_or("no fixings known at trade date")?;
    let seasonality = Seasonality::estimate(&known, last_month, fr.seasonality_years)?;
    let direction = if receive {
        Direction::ReceiveFixed
    } else {
        Direction::PayFixed
    };
    let swap = FrZcis::spot_start(trade_date, tenor, rate, notional, direction);
    // The curve is anchored like the EA one: spot month − 3.
    let base = Zcis::spot_start(trade_date, tenor, rate, 1, direction).base_month();
    let infl = InflationCurve::new(base, percent_pillars(&fr.pillars)?, seasonality, known)?;
    let disc = DiscountCurve::new(trade_date, percent_pillars(&file.discount.pillars)?)?;
    let r: ZcisRisk = swap.risk(&infl, &disc)?;
    let v = &r.valuation;
    let fair = swap.fair_rate(&infl)?;
    let side = if receive {
        "receive fixed (short inflation)"
    } else {
        "pay fixed (long inflation)"
    };
    println!(
        "FRCPIxT ZCIS {tenor} {rate} bp  {} EUR  {side}",
        eur(notional as f64)
    );
    println!(
        "  trade {trade_date}  effective {}  maturity {}  payment {}",
        swap.effective,
        swap.maturity(),
        swap.payment_date()
    );
    println!("  reference: 3m lag, daily interpolated as the OATi (PLAN.md Q7, to confirm)");
    println!("  last known fixing {last_month} = {last_level:.2}");
    println!();
    println!(
        "  I(base)          {:>12.5}   (effective date, rounded as the AFT)",
        v.base_index
    );
    println!("  E[I(end)]        {:>12.4}   (maturity date)", v.end_index);
    println!(
        "  index ratio      {:>12.6}   (1+K)^N {:.6}",
        v.index_ratio, v.fixed_compound
    );
    println!(
        "  fair ZC rate     {:>12}   ({:.3} bp)",
        Bp8::from_rate_nearest(fair).to_string(),
        fair * 10_000.0
    );
    println!("  DF(payment)      {:>12.6}", v.df);
    println!();
    println!("  PV               {:>12} EUR", eur(v.pv));
    println!(
        "  infl PV01        {:>12} EUR/bp (all FR pillars +1bp)",
        eur(r.pv01)
    );
    for (t, x) in &r.pv01_by_pillar {
        println!("    pillar {:>4}    {:>12} EUR/bp", t.to_string(), eur(*x));
    }
    println!("  discount DV01    {:>12} EUR/bp", eur(r.discount_dv01));
    println!("  carry 1d         {:>12} EUR", eur(r.carry_1d));
    println!();
    println!(
        "  curves: {} [frcpi] (synthetic), fixings: {}",
        curves.display(),
        fixings.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        None => {
            println!(
                "infl-cli {}: try `infl-cli price zcis 10y 244.875 25mm`.",
                env!("CARGO_PKG_VERSION")
            );
            Ok(())
        }
        Some(Command::Price {
            instrument:
                Instrument::Zcis {
                    tenor,
                    rate,
                    notional,
                    receive,
                    trade_date,
                    curves,
                    fixings,
                },
        }) => price_zcis(
            tenor, rate, &notional, receive, trade_date, &curves, &fixings,
        ),
        Some(Command::Price {
            instrument:
                Instrument::Frzcis {
                    tenor,
                    rate,
                    notional,
                    receive,
                    trade_date,
                    curves,
                    fixings,
                },
        }) => price_frzcis(
            tenor, rate, &notional, receive, trade_date, &curves, &fixings,
        ),
        Some(Command::Run {
            scenario,
            seed,
            scenarios_dir,
            every_min,
            no_noise,
            no_auctions,
            no_brokers,
            fixings,
        }) => run::run(
            &scenario,
            seed,
            &scenarios_dir,
            &fixings,
            every_min,
            no_noise,
            !no_auctions,
            !no_brokers,
        ),
        Some(Command::Play(args)) => play::play(&args, None),
        Some(Command::Train(args)) => train::train(&args),
        Some(Command::Bot(args)) => bot::bot(&args),
        Some(Command::Guide { args, lesson }) => play::play(&args, Some(lesson.as_deref())),
        Some(Command::Debrief {
            journal,
            informed,
            flows,
            all_auctions,
            all_brokers,
            legs,
            scenarios_dir,
            fixings,
            fr_fixings,
        }) => debrief::debrief(
            &journal,
            &scenarios_dir,
            &fixings,
            &fr_fixings,
            &debrief::View {
                informed,
                flows,
                all_auctions,
                all_brokers,
                legs,
            },
        ),
        Some(Command::Replay {
            journal,
            scenarios_dir,
            fixings,
            fr_fixings,
        }) => play::replay(&journal, &scenarios_dir, &fixings, &fr_fixings),
        Some(Command::Export {
            journal,
            parquet: _,
            out,
        }) => export::parquet(&journal, out.as_deref()),
        Some(Command::Chart { journal, out }) => chart::html(&journal, out.as_deref()),
        Some(Command::Fetch {
            series:
                Series::Hicpxt {
                    cache_dir,
                    vintages_dir,
                },
        }) => fetch::hicpxt(&cache_dir, &vintages_dir),
        Some(Command::Scenario {
            action:
                ScenarioAction::Validate {
                    id,
                    all: _,
                    scenarios_dir,
                },
        }) => scenario::validate(id.as_deref(), &scenarios_dir),
        Some(Command::Scenario {
            action:
                ScenarioAction::Import {
                    id,
                    from,
                    file,
                    series,
                    scenarios_dir,
                },
        }) => scenario::import(&scenarios_dir.join(id), &from, &file, &series),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // The reader left (`infl-cli run … | head`): nothing more to say.
        Err(e) if is_closed_pipe(e.as_ref()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eur_groups_thousands_and_has_no_negative_zero() {
        assert_eq!(eur(1_234_567.4), "1,234,567");
        assert_eq!(eur(-1_234.0), "-1,234");
        assert_eq!(eur(-999.6), "-1,000");
        assert_eq!(eur(-0.4), "0");
        assert_eq!(eur(0.0), "0");
    }
}
