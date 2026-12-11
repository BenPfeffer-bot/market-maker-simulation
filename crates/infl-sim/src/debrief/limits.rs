//! Limits and head of desk: their wording, and how the day went against them.

use infl_core::{Event, Instrument, LimitState, PrintKind, SimTime};
use infl_risk::{BUCKETS, LimitsConfig, Pv01Table, bucket_weights};

use super::{Recording, Sample, Timeline};

/// How much of a limit the player used.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitUse {
    /// The journal's key, see [`limit_name`].
    pub limit: String,
    /// Times the usage reached the warning level from below.
    pub warnings: usize,
    /// Times the usage reached 100%.
    pub breaches: usize,
    /// Time spent at 100% or above.
    pub minutes_over: f64,
    /// Largest usage, 1.0 = the limit.
    pub worst: f64,
}

/// What the player held when scheduled prints came out (those of one time together).
#[derive(Clone, Debug, PartialEq)]
pub struct PrintRisk {
    pub t: SimTime,
    pub kinds: Vec<PrintKind>,
    /// DV01 per [`infl_risk::BUCKETS`] just before the print, EUR/bp.
    pub buckets: [f64; 6],
}

impl PrintRisk {
    pub fn total(&self) -> f64 {
        self.buckets.iter().sum()
    }

    /// "flash HICP + core"; with macro prints, their labels: "IT HICP flash + flash HICP".
    pub fn label(&self) -> String {
        if !self.kinds.iter().all(|k| k.is_ea_flash()) {
            let mut labels: Vec<&str> = Vec::new();
            for k in &self.kinds {
                let l = match k {
                    PrintKind::HicpFlashHeadline => "flash HICP",
                    PrintKind::HicpFlashCore => "core",
                    k => k.label(),
                };
                if !labels.contains(&l) {
                    labels.push(l);
                }
            }
            return labels.join(" + ");
        }
        let headline = self.kinds.contains(&PrintKind::HicpFlashHeadline);
        let core = self.kinds.contains(&PrintKind::HicpFlashCore);
        match (headline, core) {
            (true, true) => "flash HICP + core",
            (false, true) => "flash core HICP",
            _ => "flash HICP",
        }
        .into()
    }
}

/// The first time the head of desk or a limit warned the player.
#[derive(Clone, Debug, PartialEq)]
pub struct FirstWarning {
    pub t: SimTime,
    /// As journaled, see [`humanise`].
    pub text: String,
    /// PnL at that moment, EUR.
    pub pnl: f64,
    /// PnL from then to the end of the session, EUR.
    pub pnl_since: f64,
}

/// The day against the limits and the head of desk.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitsReport {
    /// Every limit, in the engine's order.
    pub limits: Vec<LimitUse>,
    pub prints: Vec<PrintRisk>,
    pub hod_messages: usize,
    pub first_warning: Option<FirstWarning>,
}

/// `pv01` and `cfg` are those of the session `r` comes from.
pub fn limits_report(r: &Recording, pv01: &Pv01Table, cfg: &LimitsConfig) -> LimitsReport {
    LimitsReport {
        limits: limits(r, pv01, cfg),
        prints: prints(r, |s| buckets(s, &r.timeline, pv01)),
        hod_messages: r
            .events
            .iter()
            .filter(|e| matches!(e.event, Event::HodMessage { .. }))
            .count(),
        first_warning: first_warning(r),
    }
}

/// DV01 per bucket of a sample's positions on both indices, EUR/bp (as
/// [`infl_risk::Book::dv01_buckets`]).
fn buckets(s: &Sample, tl: &Timeline, pv01: &Pv01Table) -> [f64; 6] {
    let ea = tl.pillars.iter().map(|t| Instrument::HicpZc(*t));
    let fr = tl.fr_tenors.iter().map(|t| Instrument::FrZc(*t));
    let held = ea.zip(&s.positions).chain(fr.zip(&s.fr_positions));
    let mut out = [0.0; 6];
    for (instr, mm) in held {
        if *mm == 0 {
            continue;
        }
        for (b, w) in bucket_weights(instr.tenor().n_years()) {
            out[b] += w * *mm as f64 * pv01.of(instr);
        }
    }
    out
}

fn limits(r: &Recording, pv01: &Pv01Table, cfg: &LimitsConfig) -> Vec<LimitUse> {
    let keys = BUCKETS
        .iter()
        .map(|b| format!("dv01_{b}y"))
        .chain(["dv01_total".into(), "stop_loss".into()]);
    let mut rows: Vec<LimitUse> = keys
        .map(|limit| LimitUse {
            limit,
            warnings: 0,
            breaches: 0,
            minutes_over: 0.0,
            worst: 0.0,
        })
        .collect();

    // The limits report transitions only: what happens inside a breach is in the samples.
    for s in r.timeline.samples.iter().chain(&r.replaced) {
        let by_bucket = buckets(s, &r.timeline, pv01);
        let total: f64 = by_bucket.iter().sum();
        let usages = by_bucket.iter().map(|d| d.abs() / cfg.bucket_dv01).chain([
            total.abs() / cfg.total_dv01,
            (-s.pnl).max(0.0) / cfg.stop_loss,
        ]);
        for (row, usage) in rows.iter_mut().zip(usages) {
            row.worst = row.worst.max(usage);
        }
    }

    for row in &mut rows {
        let mut now = LimitState::Ok;
        let mut over_since = None;
        let mut over_ms = 0;
        for e in &r.events {
            let Event::LimitStatus {
                limit,
                usage,
                state,
            } = &e.event
            else {
                continue;
            };
            if *limit != row.limit {
                continue;
            }
            row.worst = row.worst.max(*usage);
            match (now, state) {
                (LimitState::Ok, LimitState::Warn) => row.warnings += 1,
                (LimitState::Ok | LimitState::Warn, LimitState::Breach) => {
                    row.breaches += 1;
                    over_since = Some(e.t);
                }
                (LimitState::Breach, LimitState::Ok | LimitState::Warn) => {
                    over_ms += over_since.take().map_or(0, |from| e.t.0 - from.0);
                }
                _ => {}
            }
            now = *state;
        }
        over_ms += over_since.map_or(0, |from| r.end_t.0 - from.0);
        row.minutes_over = over_ms as f64 / SimTime::MINUTE as f64;
    }
    rows
}

fn prints(r: &Recording, buckets: impl Fn(&Sample) -> [f64; 6]) -> Vec<PrintRisk> {
    let mut out: Vec<PrintRisk> = Vec::new();
    for e in &r.events {
        let Event::MacroRelease(p) = &e.event else {
            continue;
        };
        match out.last_mut() {
            Some(last) if last.t == e.t => last.kinds.push(p.kind),
            _ => out.push(PrintRisk {
                t: e.t,
                kinds: vec![p.kind],
                // What is traded in the step of the print is traded after it.
                buckets: r.timeline.at(SimTime(e.t.0 - 1)).map_or([0.0; 6], &buckets),
            }),
        }
    }
    out
}

fn first_warning(r: &Recording) -> Option<FirstWarning> {
    let (k, at) = r.events.iter().enumerate().find(|(_, e)| {
        matches!(
            e.event,
            Event::HodMessage { .. }
                | Event::LimitStatus {
                    state: LimitState::Warn | LimitState::Breach,
                    ..
                }
        )
    })?;
    let said = r.events[k..]
        .iter()
        .take_while(|e| e.t == at.t)
        .find_map(|e| match &e.event {
            Event::HodMessage { text } => Some(text.clone()),
            _ => None,
        });
    let text = match &at.event {
        Event::LimitStatus {
            limit,
            usage,
            state,
        } => said.unwrap_or_else(|| {
            let what = format!("{state:?}").to_lowercase();
            format!("{limit} {what} ({:.0}%)", usage * 100.0)
        }),
        _ => said.unwrap_or_default(),
    };

    // One sample after the step, then one after each command of that time.
    let commands = r.events[..k]
        .iter()
        .filter(|e| e.t == at.t && matches!(e.event, Event::PlayerCommand { .. }))
        .count();
    let replaced = r.replaced.iter().filter(|s| s.t == at.t);
    let last = r.timeline.at(at.t);
    let pnl = replaced.chain(last).nth(commands).or(last)?.pnl;
    let end = r.timeline.samples.last()?.pnl;
    Some(FirstWarning {
        t: at.t,
        text,
        pnl,
        pnl_since: end - pnl,
    })
}

/// The desk name of a limit journaled as `key` (`dv01_30y`: "30y DV01").
pub fn limit_name(key: &str) -> String {
    match key.strip_prefix("dv01_") {
        Some(what) => format!("{what} DV01"),
        None if key == "stop_loss" => "stop-loss".into(),
        None => key.replace('_', " "),
    }
}

/// `text` with the raw limit keys (words with an underscore) replaced by their desk names.
/// Display only: the journal keeps the original.
pub fn humanise(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let in_word = |c: char| c.is_alphanumeric() || c == '_';
        let word = &rest[..rest.find(|c| !in_word(c)).unwrap_or(rest.len())];
        if word.contains('_') {
            let name = limit_name(word);
            // The key may open the sentence.
            let mut chars = name.chars();
            match chars.next() {
                Some(first) if out.is_empty() => {
                    out.extend(first.to_uppercase());
                    out.push_str(chars.as_str());
                }
                _ => out.push_str(&name),
            }
        } else {
            out.push_str(word);
        }
        rest = &rest[word.len()..];
        let after = rest.find(in_word).unwrap_or(rest.len());
        out.push_str(&rest[..after]);
        rest = &rest[after..];
    }
    out
}
