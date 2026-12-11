//! `infl-cli chart`: a journal as a standalone HTML page drawn by TradingView Lightweight
//! Charts (Apache-2.0, <https://github.com/tradingview/lightweight-charts>). The library is
//! loaded pinned from unpkg, never vendored; its attribution logo stays on and the page footer
//! carries the NOTICE text with a link to tradingview.com, as its licence asks.
//!
//! Drawn: Brent in 5-minute candles, the latent fair HICPxT 10Y ZC (debrief-only, like
//! `infl-cli debrief`: left out of a journal without its trailer) and the 10Y IDB prints.

use std::path::Path;

use infl_core::{DriverId, Event, Instrument, SimTime};

use crate::AnyResult;

const BAR_S: i64 = 300;

pub fn html(journal: &Path, out: Option<&Path>) -> AnyResult<()> {
    let (j, whole) = match infl_journal::read_complete(journal) {
        Ok(j) => (j, true),
        Err(infl_journal::JournalError::Truncated) => {
            println!("note: no trailer, charting up to the last whole event, without the fair");
            (infl_journal::read_cut(journal)?, false)
        }
        Err(e) => return Err(format!("{}: {e}", journal.display()).into()),
    };
    let path = out.map_or_else(|| journal.with_extension("html"), Path::to_path_buf);
    std::fs::write(&path, page(&j, whole))?;
    println!("{} -> {}", journal.display(), path.display());
    Ok(())
}

/// Appends a point, keeping the last value of a second: the library wants strictly rising times.
fn push(series: &mut Vec<(i64, f64)>, t: i64, x: f64) {
    match series.last_mut() {
        Some(last) if last.0 == t => last.1 = x,
        _ => series.push((t, x)),
    }
}

/// `fair_shown`: draw the debrief-only fair curve, only for a whole journal (a game that is over).
fn page(j: &infl_journal::Journal, fair_shown: bool) -> String {
    // shortcut: a scenario id that is not a date puts the sim clock on 1970-01-01.
    let day0 = chrono::NaiveDate::parse_from_str(&j.header.scenario_id, "%Y-%m-%d")
        .map_or(0, |d| {
            d.and_time(chrono::NaiveTime::MIN).and_utc().timestamp()
        });
    let secs = |t: SimTime| day0 + t.millis() / 1000;
    let mut candles: Vec<(i64, [f64; 4])> = Vec::new();
    let (mut fair, mut prints) = (Vec::new(), Vec::new());
    for r in &j.events {
        match &r.event {
            Event::DriverTick {
                driver: DriverId::Brent,
                value: v,
            } => {
                let bar = secs(r.t) / BAR_S * BAR_S;
                match candles.last_mut() {
                    Some((b, c)) if *b == bar => *c = [c[0], c[1].max(*v), c[2].min(*v), *v],
                    _ => candles.push((bar, [*v; 4])),
                }
            }
            Event::FairCurveSnapshot { pillars } if fair_shown => {
                if let Some((_, pct)) = pillars.iter().find(|(t, _)| t.n_years() == 10) {
                    push(&mut fair, secs(r.t), *pct);
                }
            }
            Event::IdbTrade {
                instr: Instrument::HicpZc(t),
                px,
                ..
            } if t.n_years() == 10 => push(&mut prints, secs(r.t), px.as_percent()),
            _ => {}
        }
    }
    let line = |s: &[(i64, f64)]| {
        let pts: Vec<String> = s.iter().map(|(t, x)| format!("[{t},{x}]")).collect();
        format!("[{}]", pts.join(","))
    };
    let bars: Vec<String> = candles
        .iter()
        .map(|(t, [o, h, l, c])| format!("[{t},{o},{h},{l},{c}]"))
        .collect();
    TEMPLATE
        .replace(
            "{{TITLE}}",
            &format!("{} seed {}", j.header.scenario_id, j.header.seed)
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;"),
        )
        .replace("{{BRENT}}", &format!("[{}]", bars.join(",")))
        .replace("{{FAIR}}", &line(&fair))
        .replace("{{PRINTS}}", &line(&prints))
}

const TEMPLATE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Charts {{TITLE}}</title>
<script src="https://unpkg.com/lightweight-charts@5.3.0/dist/lightweight-charts.standalone.production.js" integrity="sha384-qGyrXqhWsMe1Lr86L5fJi0yolgjPNWh66KdDZpqJs28GQzwhNfqrIi26VP6NJ0EP" crossorigin="anonymous"></script>
<style>html,body{margin:0;height:100%;background:#131722;color:#d1d4dc;font:13px sans-serif}
#chart{height:calc(100% - 28px)}footer{padding:6px 10px}a{color:#8ab4f8}</style></head>
<body><div id="chart"></div>
<footer>{{TITLE}} · pane 1: Brent, 5-min candles · pane 2: HICPxT 10Y ZC, fair (line) and IDB prints (dots), % ·
Charts: TradingView Lightweight Charts™, Copyright (c) 2025 TradingView, Inc. <a href="https://www.tradingview.com/">tradingview.com</a></footer>
<script>
const brent = {{BRENT}};
const fair = {{FAIR}};
const prints = {{PRINTS}};
const L = LightweightCharts;
const chart = L.createChart(document.getElementById('chart'), {
  autoSize: true,
  layout: { background: { color: '#131722' }, textColor: '#d1d4dc', attributionLogo: true },
  grid: { vertLines: { color: '#2a2e39' }, horzLines: { color: '#2a2e39' } },
  timeScale: { timeVisible: true, secondsVisible: false },
});
chart.addSeries(L.CandlestickSeries, {}, 0)
  .setData(brent.map(([time, open, high, low, close]) => ({ time, open, high, low, close })));
chart.addSeries(L.LineSeries, { color: '#f5a623', lineWidth: 2, title: 'fair 10Y' }, 1)
  .setData(fair.map(([time, value]) => ({ time, value })));
chart.addSeries(L.LineSeries, { color: '#4fc3f7', lineVisible: false, pointMarkersVisible: true, title: 'IDB 10Y' }, 1)
  .setData(prints.map(([time, value]) => ({ time, value })));
chart.timeScale().fitContent();
</script></body></html>
"#;
