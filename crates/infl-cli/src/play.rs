//! `infl-cli play` and `infl-cli replay`: the terminal version of the desk.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, ErrorKind, Write};
use std::path::{Path, PathBuf};

use infl_core::{
    Command, CpiIndex, DriverId, Event, EventRecord, FlyId, Instrument, Party, Side, SimTime,
    SpreadId, spread_px_text,
};
use infl_data::ReplaySource;
use infl_journal::{Header, JournalError, JournalWriter, default_journal_path};
use infl_risk::BUCKETS;
use infl_scenario::shipped::shipped;
use infl_sim::debrief::{Counts, humanise, limit_name, trade_lines};
use infl_sim::{
    Inputs, PlatformTape, Sim, Stop, diverged, hash_events, player_commands, replay_commands,
};

use crate::guide::{Coach, desk_view};
use crate::{AnyResult, eur};

const HELP: &str = "\
time      <enter>/n  next RFQ for you      w 5m / w 30s  wait      until 11:05      end  run to close
trade     q 12 244.875   quote RFQ #12         pass 12
          bid 10y 244.875 25 / offer 10y 245.125 25      10y 244.875/245.125 25  (two-way)
          lift 10y 25 / mine 10y 25   (buy best offer)   hit 10y 25 / yours 10y 25  (sell best bid)
          cxl 7 / cxl all
spreads   bid 5s10s 8.5 25 / offer 5s10s 8.625 25      5s10s 8.5/9 25  (two-way)
          lift 5s10s 25 / mine      (buy: long 10y, short 5y)      hit 5s10s 25 / yours
          price in bp, long tenor less short one, may be negative; size of the long leg
flies     bid 2s5s10s -3.5 25 / offer / 2s5s10s -4/-3 25 / lift 2s5s10s 25 / hit   (with --flies)
          2 x belly - wings in bp; buy: long the belly, short both wings; size of the belly
auction   int 10y buy 25 / int 10y sell 25   (post or replace an anonymous interest)   pull 10y / pull all
platforms join 2 / decline 2 / leave 2    int #2 10y buy 25 / int #2 5s10s sell 20    pull #2 10y / pull #2
axes      axe 10y buy 25 / axe 10y buy 25 @244.875   axe off 1   axe quote 4 244.875 / axe deal 4 / axe pass 4
brokers   show 10y 245 bid 25 / 10y 245 bid 25   (give a price; @2 at the end: to broker 2)   withdraw 4
          deal 4 / repeat 4   (your order is checked)   mine / yours   (deal on the only check)
          private 4 / spin 4   (they repeat on your price: nothing shown / open it)
colour    ask 10y / ask 10y @2   (with --colour)   more 25 / more 25 buy / no / in   (in a work-up)
frcpi     lift fr10y 10 / bid fr10y 177.5 10   (FR ZC, with --frcpi)   lift frea10y 10 / frea10y -32.5/-32 10
          FR–EA spread in bp: FR ZC less EA ZC, a package of both swaps, equal notionals
views     s  screen    r  risk    rfqs    orders    checks / shows    platforms    axes    help    quit
prices    decimals in bp, on the eighths: 244.875. Sizes in EUR mm. BUY = buy inflation (pay fixed).";

/// What to play.
#[derive(Debug, Clone, clap::Args)]
pub struct PlayArgs {
    pub scenario: String,
    #[arg(long)]
    pub seed: Option<u64>,
    #[arg(long, default_value_os_t = shipped("scenarios"))]
    pub scenarios_dir: PathBuf,
    #[arg(long, default_value_os_t = shipped("data/fixings/hicpxt_ea_i15.csv"))]
    pub fixings: PathBuf,
    /// Journal path; default runs/<scenario>_seed<seed>_<unix time>.jsonl
    #[arg(long)]
    pub journal: Option<PathBuf>,
    /// Without the broker's auctions.
    #[arg(long)]
    pub no_auctions: bool,
    /// Without the broker's ZC spreads.
    #[arg(long)]
    pub no_spreads: bool,
    /// Without prices given to brokers (show, check, repeat, spin).
    #[arg(long)]
    pub no_brokers: bool,
    /// With the brokers' colour (`ask 10y`) and work-ups (`more 25`, `no`, `in`).
    #[arg(long, conflicts_with = "no_brokers")]
    pub colour: bool,
    /// Quotes make the market: no latent fair, marks at the composite of the brokers' curves.
    #[arg(long)]
    pub quotes: bool,
    /// Trade for a bank of banks.toml, by code, against the five others.
    #[arg(long, value_name = "CODE")]
    pub bank: Option<String>,
    /// The other banks' traders run the policy files that banks.toml names for them.
    #[arg(long, requires = "bank")]
    pub policies: bool,
    /// With the four old auctions instead of the platforms and the board of axes.
    #[arg(long)]
    pub no_platforms: bool,
    /// With the broker's ZC flies (2s5s10s, 5s10s30s).
    #[arg(long)]
    pub flies: bool,
    /// With the FRCPI market: FR ZC swaps and the FR–EA spread (`fr10y`, `frea10y`).
    #[arg(long)]
    pub frcpi: bool,
    #[arg(long, default_value_os_t = shipped("data/fixings/frcpixt_fr_i15.csv"))]
    pub fr_fixings: PathBuf,
    /// With tradable linkers and cash breakevens (M9, first increment).
    #[arg(long)]
    pub bonds: bool,
    /// With the nominal book: the linkers' comparators on screens of their own (`lift oat36
    /// 10`), a breakeven's comparator dealt at its mid. Needs --bonds.
    #[arg(long, requires = "bonds")]
    pub nominals: bool,
    /// With an iota book per linker (`lift dbri33io 10`): the cash breakeven less the ZC
    /// breakeven at its maturity. Needs --bonds.
    #[arg(long, requires = "bonds")]
    pub iotas: bool,
    /// With switches and flies of bonds (`lift oatei29/36 10`, `hit dbri30/33be 10`,
    /// `lift oatei29/36/47 10`): long less short, twice the belly less the wings, bp, the bonds
    /// DV01-neutral at their mids; the nominals' with --nominals. Needs --bonds.
    #[arg(long, requires = "bonds")]
    pub switches: bool,
    /// With the fixings: the next twelve HICPxT prints in year-on-year rate (`lift mar26 25`).
    #[arg(long)]
    pub fixing_swaps: bool,
    /// With the ZC rolls: each pillar's ZC rate on the next reference month less today's
    /// (`lift roll10y 25`).
    #[arg(long)]
    pub rolls: bool,
    /// With the macro prints of the scenario's macro.toml (experimental): more kinds of print
    /// move the curve.
    #[arg(long = "macro")]
    pub macro_prints: bool,
}

pub(crate) struct Desk {
    pub(crate) sim: Sim<ReplaySource>,
    journal: JournalWriter,
    journal_path: PathBuf,
    brent: f64,
    /// When the last print came out.
    print_t: Option<SimTime>,
    my_orders: BTreeSet<u64>,
    my_rfqs: BTreeSet<u64>,
    my_interests: BTreeMap<u64, Instrument>,
    /// Flash of each instrument of the open auction, as last shown.
    flashing: BTreeMap<Instrument, bool>,
    platforms: PlatformTape,
    /// Of a guided session.
    pub(crate) coach: Option<Coach>,
    /// A broker asks the player something: time to stop.
    asked: bool,
}

/// How a trade prints on the tape, from its aggressor's side.
fn on_tape(side: Side) -> &'static str {
    match side {
        Side::Buy => "taken",
        Side::Sell => "given",
    }
}

/// A price given to a broker, by its side.
fn shown(side: Side) -> &'static str {
    match side {
        Side::Buy => "bid",
        Side::Sell => "offer",
    }
}

fn parse_duration(s: &str) -> Option<i64> {
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit())?);
    let n: i64 = n.parse().ok()?;
    match unit {
        "s" => n.checked_mul(SimTime::SECOND),
        "m" => n.checked_mul(SimTime::MINUTE),
        "h" => n.checked_mul(SimTime::HOUR),
        _ => None,
    }
}

impl Desk {
    /// What `cxl all` has left, and why.
    fn say_what_is_firm(&self) {
        for (_, o) in self.sim.player_orders() {
            if let Some(why) = self.sim.firm_reason(o.id) {
                println!("  {}  not cancelled: {why}", self.sim.time());
            }
        }
    }

    fn flush(&mut self) -> AnyResult<()> {
        let events = self.sim.take_events();
        for r in &events {
            self.journal.write(r)?;
            self.show(r);
        }
        self.show_flashes();
        if let Some(coach) = &mut self.coach {
            coach.update(&events, &desk_view(&self.sim));
        }
        Ok(())
    }

    /// Runs like `Sim::run_until`, showing the desk after every step; where an RFQ stops it, so
    /// does a broker's question.
    fn run_until(&mut self, until: SimTime, stop_on_rfq: bool) -> AnyResult<()> {
        let step = self.sim.config().step_ms;
        // What was asked before is on the screen already.
        self.asked = false;
        loop {
            let before = self.sim.time();
            let stop = self
                .sim
                .run_until(until.min(before.plus(step)), stop_on_rfq);
            self.flush()?;
            let asked = std::mem::take(&mut self.asked) && stop_on_rfq;
            if asked || stop != Stop::Time || self.sim.time() == before {
                return Ok(());
            }
        }
    }

    /// Flash changes of the open auction, from what the desk may see.
    fn show_flashes(&mut self) {
        let now: BTreeMap<Instrument, bool> = self
            .sim
            .auction()
            .map(|a| a.lines.iter().map(|l| (l.instr, l.flashing)).collect())
            .unwrap_or_default();
        for (instr, on) in &now {
            if self.flashing.get(instr).copied().unwrap_or(false) != *on {
                let what = if *on { "flashes" } else { "stops flashing" };
                println!("  {}  AUCT  {instr} {what}", self.sim.time());
            }
        }
        self.flashing = now;
    }

    /// The bank of a party, if it has a name.
    fn name(&self, who: Party) -> String {
        let bank = self.sim.bank_of(who);
        bank.map_or_else(|| who.to_string(), str::to_owned)
    }

    fn screen_line(&self, instr: Instrument) -> String {
        let Some(i) = self.sim.pillar_of(instr) else {
            return String::new();
        };
        let b = self.sim.order_book(i);
        let side = |s: Side| match b.best(s) {
            Some((p, q)) => (p.to_string(), q.to_string()),
            None => ("-".into(), "-".into()),
        };
        let (bp, bq) = side(Side::Buy);
        let (ap, aq) = side(Side::Sell);
        format!("{bp:>10} / {ap:<10} {bq:>3}x{aq:<3}")
    }

    fn show(&mut self, r: &EventRecord) {
        if let Some(line) = self.platforms.read(&r.event) {
            let asks =
                |e: &Event| matches!(e, Event::PlatformInvite { .. } | Event::AxeEnquiry { .. });
            self.asked |= asks(&r.event);
            println!("  {}  AUCT  {}", r.t, line.text);
        }
        let t = r.t;
        if let Some(line) = crate::bonds::event_line(&self.sim, &r.event) {
            println!("  {t}  {line}");
        }
        if let Some(line) = crate::rates::event_line(&r.event) {
            println!("  {t}  {line}");
        }
        match &r.event {
            Event::DriverTick {
                driver: DriverId::Brent,
                value,
            } => self.brent = *value,
            Event::Headline(h) => println!("  {t}  NEWS  {}", h.text),
            Event::MacroRelease(p) => {
                self.print_t = Some(t);
                println!(
                    "  {t}  ECO   {} {:?}: {} vs {} exp. (prior {})",
                    p.id,
                    p.kind,
                    p.kind.figure(p.actual),
                    p.kind.figure(p.consensus),
                    p.kind.figure(p.prior)
                )
            }
            Event::RfqIn {
                rfq_id,
                client,
                instr,
                client_side,
                size_mm,
                deadline,
                panel,
            } if panel.contains(&Party::Player) => {
                self.my_rfqs.insert(*rfq_id);
                let verb = match client_side {
                    Side::Buy => "BUYS",
                    Side::Sell => "SELLS",
                };
                // The live screen is only meaningful if we stopped at this RFQ.
                let screen = if t == self.sim.time() {
                    format!("   screen {}", self.screen_line(*instr))
                } else {
                    String::new()
                };
                println!(
                    "  {t}  RFQ #{rfq_id:<3} {} {verb} {instr} {size_mm}mm   {}s{screen}   (dealers in comp: {})",
                    self.sim.client_label(*client),
                    (deadline.0 - t.0) / 1000,
                    panel.len() - 1
                );
            }
            Event::RfqQuote {
                rfq_id,
                by: Party::Player,
                px,
            } => println!("  {t}  quoted #{rfq_id} @ {px}"),
            Event::RfqPass {
                rfq_id,
                by: Party::Player,
            } => println!("  {t}  passed #{rfq_id}"),
            Event::RfqWithdrawn {
                rfq_id,
                by: Party::Player,
            } => println!("  {t}  your quote on #{rfq_id} is withdrawn"),
            Event::RfqDone {
                rfq_id,
                winner,
                px,
                cover,
            } if self.my_rfqs.contains(rfq_id) => {
                if *winner == Party::Player {
                    let cover = cover.map(|c| format!(" (cover {c})")).unwrap_or_default();
                    println!("  {t}  DONE  #{rfq_id} with you @ {px}{cover}");
                } else {
                    println!("  {t}  #{rfq_id} done away");
                }
            }
            Event::RfqNoTrade { rfq_id } if self.my_rfqs.contains(rfq_id) => {
                if self.print_t == Some(t) {
                    println!("  {t}  #{rfq_id} cancelled by the client at the print")
                } else {
                    println!("  {t}  #{rfq_id} no trade")
                }
            }
            Event::IdbOrder {
                order_id,
                by: Party::Player,
                instr,
                side,
                px,
                size_mm,
            } => {
                self.my_orders.insert(*order_id);
                println!("  {t}  order #{order_id} {side} {instr} {size_mm}mm @ {px}");
            }
            Event::IdbCancel { order_id } if self.my_orders.remove(order_id) => {
                println!("  {t}  cancelled #{order_id}")
            }
            Event::IdbTrade {
                instr,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => {
                let tape = on_tape(*aggressor_side);
                if *aggressor == Party::Player || *passive == Party::Player {
                    let my_side = if *aggressor == Party::Player {
                        *aggressor_side
                    } else {
                        aggressor_side.opposite()
                    };
                    let other = if *aggressor == Party::Player {
                        passive
                    } else {
                        aggressor
                    };
                    println!(
                        "  {t}  IDB   you {my_side} {instr} {size_mm}mm @ {px} vs {}",
                        self.name(*other)
                    );
                } else {
                    println!("  {t}  tape  {instr} {px} {tape} {size_mm}");
                }
            }
            Event::SpreadOrder {
                order_id,
                by: Party::Player,
                spread,
                side,
                px,
                size_mm,
            } => {
                self.my_orders.insert(*order_id);
                let px = spread_px_text(*px);
                println!("  {t}  order #{order_id} {side} {spread} {size_mm}mm @ {px} bp");
            }
            Event::SpreadCancel { order_id } if self.my_orders.remove(order_id) => {
                println!("  {t}  cancelled #{order_id}")
            }
            Event::FrOrder {
                order_id,
                by: Party::Player,
                instr,
                side,
                px,
                size_mm,
            } => {
                self.my_orders.insert(*order_id);
                let px = if instr.is_package() {
                    format!("{} bp", spread_px_text(*px))
                } else {
                    px.to_string()
                };
                println!("  {t}  order #{order_id} {side} {instr} {size_mm}mm @ {px}");
            }
            Event::FrCancel { order_id } if self.my_orders.remove(order_id) => {
                println!("  {t}  cancelled #{order_id}")
            }
            Event::FrTrade {
                instr,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                legs,
                ..
            } => {
                let (my_side, other) = match (aggressor, passive) {
                    (Party::Player, other) => (*aggressor_side, other),
                    (other, Party::Player) => (aggressor_side.opposite(), other),
                    _ => return,
                };
                let px = match legs {
                    Some(_) => format!("{} bp", spread_px_text(*px)),
                    None => px.to_string(),
                };
                let legs = match legs {
                    Some((fr, ea)) => {
                        let t = instr.tenor();
                        let ea_side = my_side.opposite();
                        format!(
                            "  ({my_side} fr{t} {size_mm}mm @ {fr}, {ea_side} {t} {size_mm}mm @ {ea})"
                        )
                    }
                    None => String::new(),
                };
                println!(
                    "  {t}  FR    you {my_side} {instr} {size_mm}mm @ {px} vs {}{legs}",
                    self.name(*other)
                );
            }
            Event::SpreadTrade {
                spread,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                short_mm,
                short_px,
                long_px,
                ..
            } => {
                let px = spread_px_text(*px);
                let (my_side, other) = match (aggressor, passive) {
                    (Party::Player, other) => (*aggressor_side, other),
                    (other, Party::Player) => (aggressor_side.opposite(), other),
                    _ => {
                        let tape = on_tape(*aggressor_side);
                        println!("  {t}  tape  {spread} {px} {tape} {size_mm}");
                        return;
                    }
                };
                let [(short, short_side), (long, long_side)] = spread.legs(my_side);
                println!(
                    "  {t}  SPRD  you {my_side} {spread} {size_mm}mm @ {px} bp vs {}  \
                     ({short_side} {short} {short_mm}mm @ {short_px}, \
                     {long_side} {long} {size_mm}mm @ {long_px})",
                    self.name(*other)
                );
            }
            Event::FlyOrder {
                order_id,
                by: Party::Player,
                fly,
                side,
                px,
                size_mm,
            } => {
                self.my_orders.insert(*order_id);
                let px = spread_px_text(*px);
                println!("  {t}  order #{order_id} {side} {fly} {size_mm}mm @ {px} bp");
            }
            Event::FlyCancel { order_id } if self.my_orders.remove(order_id) => {
                println!("  {t}  cancelled #{order_id}")
            }
            Event::FlyTrade {
                fly,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                short_mm,
                long_mm,
                short_px,
                belly_px,
                long_px,
                ..
            } => {
                let px = spread_px_text(*px);
                let (my_side, other) = match (aggressor, passive) {
                    (Party::Player, other) => (*aggressor_side, other),
                    (other, Party::Player) => (aggressor_side.opposite(), other),
                    _ => {
                        let tape = on_tape(*aggressor_side);
                        println!("  {t}  tape  {fly} {px} {tape} {size_mm}");
                        return;
                    }
                };
                let [(a, a_side), (b, b_side), (c, c_side)] = fly.legs(my_side);
                println!(
                    "  {t}  FLY   you {my_side} {fly} {size_mm}mm @ {px} bp vs {}  \
                     ({a_side} {a} {short_mm}mm @ {short_px}, {b_side} {b} {size_mm}mm @ \
                     {belly_px}, {c_side} {c} {long_mm}mm @ {long_px})",
                    self.name(*other)
                );
            }
            Event::AuctionOpen {
                segment,
                mids,
                closes_at,
                ..
            } => {
                println!("  {t}  AUCT  {segment} open until {closes_at}, frozen mids:");
                for row in mids.chunks(6) {
                    let cells: Vec<String> =
                        row.iter().map(|(i, px)| format!("{i:>3} {px}")).collect();
                    println!("                  {}", cells.join("   "));
                }
            }
            Event::AuctionInterest {
                interest_id,
                by: Party::Player,
                instr,
                side,
                size_mm,
                ..
            } => {
                self.my_interests.insert(*interest_id, *instr);
                println!("  {t}  AUCT  your interest {side} {instr} {size_mm}mm");
            }
            Event::AuctionPull { interest_id } => {
                if let Some(instr) = self.my_interests.remove(interest_id) {
                    println!("  {t}  AUCT  pulled {instr}");
                }
            }
            Event::AuctionTrade {
                instr,
                buyer,
                seller,
                px,
                size_mm,
                ..
            } => {
                let side = match (buyer, seller) {
                    (Party::Player, _) => Some(Side::Buy),
                    (_, Party::Player) => Some(Side::Sell),
                    _ => None,
                };
                match side {
                    Some(side) => println!("  {t}  AUCT  you {side} {instr} {size_mm}mm @ {px}"),
                    None => println!("  {t}  AUCT  tape {instr} {px} {size_mm}"),
                }
            }
            Event::AuctionClose { .. } => {
                self.my_interests.clear();
                println!("  {t}  AUCT  closed");
            }
            Event::BrokerShow {
                show_id,
                broker,
                by: Party::Player,
                instr,
                side,
                px,
                size_mm,
            } => println!(
                "  {t}  {broker}  your {} {instr} {size_mm}mm @ {px}, show #{show_id}",
                shown(*side)
            ),
            Event::BrokerCheck {
                show_id,
                broker,
                owner: Party::Player,
                order_id,
                instr,
                side,
                px,
                size_mm,
                deadline,
            } => {
                self.asked = true;
                println!(
                    "  {t}  {broker}  {} on the {instr}, {size_mm}mm @ {px}: your {} #{order_id}, \
                     still there?  (deal {show_id} / repeat {show_id}, {}s)",
                    shown(*side),
                    shown(side.opposite()),
                    (deadline.0 - t.0) / 1000
                );
            }
            Event::BrokerCheckEnd {
                show_id,
                owner: Party::Player,
                end,
            } => println!("  {t}  check #{show_id}: {end}"),
            Event::BrokerRepeat {
                show_id,
                by: Party::Player,
                deadline,
            } => {
                self.asked = true;
                println!(
                    "  {t}  BRK   repeat on your show #{show_id}  (private {show_id} / spin {show_id}, {}s)",
                    (deadline.0 - t.0) / 1000
                );
            }
            Event::BrokerShowEnd {
                show_id,
                by: Party::Player,
                end,
            } => println!("  {t}  show #{show_id}: {end}"),
            Event::Colour {
                broker,
                to,
                instr,
                said,
                ..
            } if to.contains(&Party::Player) => println!("  {t}  {broker}  {instr}: {said}"),
            Event::WorkupOpen {
                workup_id,
                broker,
                instr,
                px,
                ..
            } => println!("  {t}  {broker}  working up {instr} @ {px}, work-up #{workup_id}"),
            Event::WorkupAsk {
                workup_id,
                who: Party::Player,
                side,
                deadline,
            } => {
                self.asked = true;
                let (may, how) = match side {
                    Some(side) => (format!("more to {side}"), "more 25"),
                    None => ("either side".into(), "more 25 buy / more 25 sell"),
                };
                println!(
                    "  {t}  BRK   work-up #{workup_id}: your turn, {may}?  ({how} / no, {}s)",
                    (deadline.0 - t.0) / 1000
                );
            }
            Event::WorkupTrade {
                workup_id,
                buyer,
                seller,
                instr,
                px,
                size_mm,
                ..
            } if [*buyer, *seller].contains(&Party::Player) => {
                let side = if *buyer == Party::Player {
                    "BUY"
                } else {
                    "SELL"
                };
                println!("  {t}  work-up #{workup_id}: you {side} {size_mm}mm {instr} @ {px}");
            }
            Event::WorkupEnd {
                workup_id,
                instr,
                px,
                volume_mm,
                why,
                ..
            } => println!("  {t}  work-up #{workup_id} {instr} @ {px}: {volume_mm}mm more, {why}"),
            Event::CommandRejected { reason, .. } => println!("  {t}  ! rejected: {reason}"),
            Event::LimitStatus {
                limit,
                usage,
                state,
            } => println!(
                "  {t}  LIMIT {} {state:?} {:.0}%",
                limit_name(limit),
                usage * 100.0
            ),
            Event::HodMessage { text } => println!("  {t}  HoD   {}", humanise(text)),
            _ => {}
        }
    }

    fn prompt(&self) -> String {
        format!(
            "[{} | Brent {:.2} | PnL {} | DV01 {}] > ",
            self.sim.time(),
            self.brent,
            eur(self.sim.player_total_pnl()),
            eur(self.sim.player_book().total_dv01())
        )
    }

    fn view_screen(&self) {
        println!(
            "  {:>4} {:>10}   {:<10} {:>7}   {:>6}",
            "", "bid", "offer", "size", "pos"
        );
        for t in self.sim.pillars() {
            let instr = Instrument::HicpZc(*t);
            let pos = self.sim.player_book().position(instr);
            let pos = if pos == 0 {
                String::new()
            } else {
                format!("{pos:+}")
            };
            println!(
                "  {:>4} {}   {pos:>6}",
                t.to_string(),
                self.screen_line(instr)
            );
        }
        for spread in self.sim.spreads() {
            println!("  {spread:>6} {}", self.spread_line(spread));
        }
        for fly in self.sim.flies() {
            println!("  {fly:>8} {}", self.fly_line(fly));
        }
        for instr in self.sim.fr_lines() {
            let pos = match self.sim.player_book().position(instr) {
                0 => String::new(),
                p => format!("{p:+}"),
            };
            println!("  {instr:>7} {}   {pos:>6}", self.fr_line(instr));
        }
    }

    /// A fly on its screen, in bp.
    fn fly_line(&self, fly: FlyId) -> String {
        let best = |s: Side| {
            let best = self.sim.fly_book(fly).and_then(|b| b.best(s));
            match best {
                Some((p, q)) => (spread_px_text(p), q.to_string()),
                None => ("-".into(), "-".into()),
            }
        };
        let (bp, bq) = best(Side::Buy);
        let (ap, aq) = best(Side::Sell);
        format!("{bp:>6} / {ap:<10} {bq:>3}x{aq:<3} bp")
    }

    /// An FR line on its screen: an FR ZC in bp like the outrights, an FR–EA spread like a
    /// spread.
    fn fr_line(&self, instr: Instrument) -> String {
        let best = |s: Side| {
            let best = self.sim.fr_book(instr).and_then(|b| b.best(s));
            match best {
                Some((p, q)) if instr.is_package() => (spread_px_text(p), q.to_string()),
                Some((p, q)) => (p.to_string(), q.to_string()),
                None => ("-".into(), "-".into()),
            }
        };
        let (bp, bq) = best(Side::Buy);
        let (ap, aq) = best(Side::Sell);
        format!("{bp:>9} / {ap:<10} {bq:>3}x{aq:<3}")
    }

    /// A spread on its screen, in bp.
    fn spread_line(&self, spread: SpreadId) -> String {
        let best = |s: Side| {
            let best = self.sim.spread_book(spread).and_then(|b| b.best(s));
            match best {
                Some((p, q)) => (spread_px_text(p), q.to_string()),
                None => ("-".into(), "-".into()),
            }
        };
        let (bp, bq) = best(Side::Buy);
        let (ap, aq) = best(Side::Sell);
        format!("{bp:>8} / {ap:<10} {bq:>3}x{aq:<3} bp")
    }

    fn view_risk(&self) {
        let b = self.sim.player_book();
        let lim = &self.sim.limits().cfg;
        println!("  positions (EUR mm, + = long inflation) and DV01 (EUR/bp):");
        for (instr, pos) in b.positions() {
            println!(
                "    {:>4} {pos:>+6}mm  {:>10}",
                instr.to_string(),
                eur(b.dv01(instr))
            );
        }
        println!("  buckets:");
        for (bk, d) in BUCKETS.iter().zip(b.dv01_buckets()) {
            println!(
                "    {bk:>2}y {:>10}  {:>4.0}% of {}",
                eur(d),
                d.abs() / lim.bucket_dv01 * 100.0,
                eur(lim.bucket_dv01)
            );
        }
        if self.sim.frcpi() {
            println!("  DV01 by index (EUR/bp; the limits are on the sum):");
            for index in [CpiIndex::HicpXt, CpiIndex::FrCpiXt] {
                let d = b.dv01_buckets_of(index);
                let cells: Vec<String> = BUCKETS
                    .iter()
                    .zip(d)
                    .map(|(bk, x)| format!("{bk}y {}", eur(x)))
                    .collect();
                let tot: f64 = d.iter().sum();
                println!("    {index:<8} {}  tot {}", cells.join("  "), eur(tot));
            }
        }
        let total = b.total_dv01();
        println!(
            "    tot {:>10}  {:>4.0}% of {}",
            eur(total),
            total.abs() / lim.total_dv01 * 100.0,
            eur(lim.total_dv01)
        );
        let pnl = self.sim.player_pnl();
        println!(
            "  PnL {} (marked at {})   stop-loss {} {}",
            eur(pnl),
            self.marked_at(),
            eur(-lim.stop_loss),
            if self.sim.limits().stopped_out() {
                "— STOPPED OUT, reduce only"
            } else {
                ""
            }
        );
        crate::bonds::view_risk(&self.sim);
    }

    fn view_rfqs(&self) {
        let open = self.sim.player_rfqs();
        if open.is_empty() {
            println!("  no open RFQs");
        }
        for r in open {
            let mine = r
                .quotes
                .get(&Party::Player)
                .map(|(p, _)| format!("your quote {p}"))
                .unwrap_or_else(|| "not quoted".into());
            println!(
                "  #{:<3} {} {} {} {}mm  {}s left  {mine}   screen {}",
                r.id,
                self.sim.client_label(r.client),
                r.client_side,
                r.instr,
                r.size_mm,
                (r.deadline.0 - self.sim.time().0) / 1000,
                self.screen_line(r.instr)
            );
        }
    }

    fn view_orders(&self) {
        let orders = self.sim.player_orders();
        let spreads = self.sim.player_spread_orders();
        let flies = self.sim.player_fly_orders();
        let fr = self.sim.player_fr_orders();
        if orders.is_empty() && spreads.is_empty() && flies.is_empty() && fr.is_empty() {
            println!("  no resting orders");
        }
        for (instr, o) in fr {
            let px = if instr.is_package() {
                format!("{} bp", spread_px_text(o.px))
            } else {
                o.px.to_string()
            };
            println!("  #{:<4} {} {instr} {}mm @ {px}", o.id, o.side, o.size_mm);
        }
        for (instr, o) in orders {
            println!(
                "  #{:<4} {} {instr} {}mm @ {}",
                o.id, o.side, o.size_mm, o.px
            );
        }
        for (spread, o) in spreads {
            println!(
                "  #{:<4} {} {spread} {}mm @ {} bp",
                o.id,
                o.side,
                o.size_mm,
                spread_px_text(o.px)
            );
        }
        for (fly, o) in flies {
            println!(
                "  #{:<4} {} {fly} {}mm @ {} bp",
                o.id,
                o.side,
                o.size_mm,
                spread_px_text(o.px)
            );
        }
    }

    /// The checks of the player's orders, and its prices not shown yet.
    fn marked_at(&self) -> &'static str {
        match self.sim.composite_bp() {
            Some(_) => "COMPOSITE",
            None => "IDB mid",
        }
    }

    fn view_brokers(&self) {
        let (checks, shows) = (self.sim.player_checks(), self.sim.player_shows());
        if checks.is_empty() && shows.is_empty() {
            println!("  nothing at the brokers");
        }
        let left = |t: SimTime| (t.0 - self.sim.time().0) / 1000;
        for c in checks {
            println!(
                "  #{:<4} {}  {} {} {}mm @ {} on your #{}: deal or repeat, {}s left",
                c.id,
                c.broker,
                shown(c.side),
                c.instr,
                c.size_mm,
                c.px,
                c.order_id,
                left(c.deadline)
            );
        }
        for s in shows {
            let state = match s.told {
                Some(t) => format!("repeat: private or spin, {}s left", left(t)),
                None => "checking".into(),
            };
            println!(
                "  #{:<4} {}  your {} {} {}mm @ {}: {state}",
                s.id,
                s.broker,
                shown(s.side),
                s.instr,
                s.size_mm,
                s.px
            );
        }
    }

    /// Returns false to quit.
    pub(crate) fn handle(&mut self, line: &str) -> AnyResult<bool> {
        let line = line.trim();
        let words: Vec<&str> = line.split_whitespace().collect();
        if let Some(coach) = &mut self.coach
            && coach.handle(&words, &desk_view(&self.sim))
        {
            return Ok(true);
        }
        let end = self.sim.config().end;
        match words.as_slice() {
            [] | ["n"] | ["next"] => {
                self.run_until(end, true)?;
            }
            ["w" | "wait", d] => match parse_duration(d) {
                Some(ms) => {
                    let until = SimTime(self.sim.time().0.saturating_add(ms));
                    self.run_until(until, true)?;
                }
                None => println!("  ! duration like 30s, 5m, 1h"),
            },
            ["until", t] => match t.parse::<SimTime>() {
                Ok(t) => {
                    self.run_until(t, true)?;
                }
                Err(e) => println!("  ! {e}"),
            },
            ["end"] => {
                self.run_until(end, false)?;
            }
            ["s" | "screen"] => self.view_screen(),
            ["r" | "risk" | "pnl"] => self.view_risk(),
            ["rfqs"] => self.view_rfqs(),
            ["orders"] => self.view_orders(),
            ["checks" | "shows"] => self.view_brokers(),
            ["platforms"] => crate::platforms::view(&self.sim),
            ["bonds"] => crate::bonds::view(&self.sim),
            ["rates" | "fixings" | "rolls"] => crate::rates::view(&self.sim),
            ["br"] => crate::bonds::view_risk(&self.sim),
            ["axes"] => crate::platforms::axes(&self.sim),
            ["help" | "?"] => {
                println!("{HELP}");
                if self.sim.bonds_on() {
                    println!("{}", crate::bonds::HELP);
                }
                if !self.sim.rate_screens().is_empty() {
                    println!("{}", crate::rates::HELP);
                }
                if self.coach.is_some() {
                    println!("{}", crate::guide::HELP);
                }
            }
            ["quit" | "exit"] => return Ok(false),
            _ => match line.parse::<Command>() {
                Ok(cmd) => {
                    let all = cmd == Command::CancelAll;
                    let done = self.sim.command(cmd).is_ok();
                    if all && done {
                        self.flush()?;
                        self.say_what_is_firm();
                    }
                }
                Err(e) => println!("  ! {e} (type help)"),
            },
        }
        self.flush()?;
        if let Some(coach) = &mut self.coach {
            coach.looked(&words, &desk_view(&self.sim));
        }
        Ok(!self.sim.is_over())
    }

    /// Ends the journal here; returns its hash.
    pub(crate) fn finish(self) -> AnyResult<u64> {
        let end_t = self.sim.time();
        Ok(self.journal.finish(end_t)?)
    }
}

/// Starts a session, guided by the lesson asked for or by none (`Some(None)`), or not.
pub(crate) fn open(args: &PlayArgs, guided: Option<Option<&str>>) -> AnyResult<Desk> {
    let (auctions, spreads) = (!args.no_auctions, !args.no_spreads);
    let brokers = !args.no_brokers;
    let lesson = match guided {
        Some(Some(id)) => Some(crate::guide::lesson(id)?),
        _ => None,
    };
    let inputs = Inputs::load(&args.scenarios_dir, &args.scenario, &args.fixings)?
        .with_bank(&args.scenarios_dir, args.bank.as_deref())?
        .with_policies(&args.scenarios_dir, args.policies)?;
    // A scenario without them has the old auctions.
    let there = inputs.has_platforms(&args.scenarios_dir);
    let platforms = auctions && !args.no_platforms && there;
    let inputs = inputs
        .with_platforms(&args.scenarios_dir, platforms)?
        .with_frcpi(&args.scenarios_dir, &args.fr_fixings, args.frcpi)?
        .with_bonds(
            &args.scenarios_dir,
            &args.fixings,
            &args.fr_fixings,
            args.bonds,
        )?
        .with_nominals(args.nominals)?
        .with_iotas(args.iotas)?
        .with_switches(args.switches)?
        .with_fixing_swaps(args.fixing_swaps)
        .with_rolls(args.rolls)
        .with_macro(&args.scenarios_dir, args.macro_prints)?;
    let pinned = inputs.fingerprint().to_owned();
    let (s, seed, sim) = inputs.session(args.seed, auctions)?;
    let journal = args.journal.clone();
    let journal_path = journal.unwrap_or_else(|| default_journal_path(&s.id, seed, ""));
    let header = Header::new(&s.id, seed)
        .with_auctions(auctions)
        .with_spreads(spreads)
        .with_bank(sim.bank_of(Party::Player))
        .with_brokers(brokers)
        .with_colour(args.colour && brokers)
        .with_platforms(platforms)
        .with_quotes(args.quotes)
        .with_policies(args.policies)
        .with_flies(args.flies)
        .with_frcpi(args.frcpi)
        .with_bonds(args.bonds)
        .with_nominals(args.nominals)
        .with_iotas(args.iotas)
        .with_switches(args.switches)
        .with_fixings(args.fixing_swaps)
        .with_rolls(args.rolls)
        .with_macro(args.macro_prints)
        .with_inputs(pinned);
    let sim = sim
        .with_spreads(spreads)
        .with_flies(args.flies)
        .with_brokers(brokers);
    let sim = sim
        .with_colour(args.colour && brokers)
        .with_quotes(args.quotes);
    let coach = match guided {
        Some(_) => Some(Coach::new(&s, &sim, &args.scenarios_dir.join(&s.id))?),
        None => None,
    };
    let platforms = sim.platform_tape();
    let mut desk = Desk {
        sim,
        journal: JournalWriter::create(&journal_path, header)?,
        journal_path,
        brent: f64::NAN,
        print_t: None,
        my_orders: BTreeSet::new(),
        my_rfqs: BTreeSet::new(),
        my_interests: BTreeMap::new(),
        flashing: BTreeMap::new(),
        platforms,
        coach,
        asked: false,
    };
    // Not the title: it tells the prints of the day.
    println!("{}{}  (seed {seed})", s.id, s.synthetic_note());
    if let Some(coach) = &desk.coach {
        coach.brief(&desk_view(&desk.sim));
    }
    println!("EUR HICPxT ZC market maker. You answer client RFQs and trade the IDB. Type `help`.");
    if let Some(b) = desk.sim.bank(Party::Player) {
        println!("You are {} at {} ({}).", b.trader, b.name, b.code);
    }
    desk.sim.run_until(s.session_start, false);
    desk.flush()?;
    if let Some(coach) = &mut desk.coach {
        coach.start(lesson, &desk_view(&desk.sim));
    }
    Ok(desk)
}

pub fn play(args: &PlayArgs, guided: Option<Option<&str>>) -> AnyResult<()> {
    let mut desk = open(args, guided)?;
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        print!("{}", desk.prompt());
        std::io::stdout().flush()?;
        let Some(line) = lines.next() else {
            println!();
            break;
        };
        let line = match line {
            Err(e) if e.kind() == ErrorKind::InvalidData => {
                println!("  ! {e} (type help)");
                continue;
            }
            line => line?,
        };
        if !desk.handle(&line)? {
            break;
        }
    }

    let end_t = desk.sim.time();
    let book = desk.sim.player_book();
    let c = Counts::of(&trade_lines(book.trades()));
    let packages = match c.packages {
        0 => String::new(),
        n => format!(", packages {n}, size {}mm", c.packages_mm),
    };
    println!();
    println!(
        "session stopped at {end_t}{}",
        if desk.sim.is_over() { " (close)" } else { "" }
    );
    if desk.sim.bonds_on() {
        let (n, mm) = desk.sim.player_bond_trades();
        println!(
            "swap trades {}, volume {}mm{packages}, bond trades {n}, volume {mm}mm, PnL {} \
             (swaps marked at {}, bonds at the screens' mids), exit PnL {} (swaps, touch, less \
             own impact)",
            c.trades,
            c.volume_mm,
            eur(desk.sim.player_total_pnl()),
            desk.marked_at(),
            eur(desk.sim.player_exit_pnl()),
        );
    } else {
        println!(
            "trades {}, volume {}mm{packages}, PnL {} marked at {}, exit PnL {} (touch, less own \
             impact)",
            c.trades,
            c.volume_mm,
            eur(desk.sim.player_total_pnl()),
            desk.marked_at(),
            eur(desk.sim.player_exit_pnl()),
        );
    }
    desk.view_risk();
    if let Some(coach) = &mut desk.coach {
        coach.close(&desk_view(&desk.sim));
    }
    let path = desk.journal_path.clone();
    let hash = desk.finish()?;
    println!("journal {} (hash {hash:016x})", path.display());
    println!("replay: infl-cli replay {}", path.display());
    println!("debrief: infl-cli debrief {}", path.display());
    Ok(())
}

pub fn replay(path: &Path, dir: &Path, fixings: &Path, fr_fixings: &Path) -> AnyResult<()> {
    let j = match infl_journal::read_complete(path) {
        Ok(j) => j,
        // Cut short (a crash, a session still running): replay what is there.
        Err(JournalError::Truncated) => {
            let j = infl_journal::read_cut(path)?;
            println!("note: no trailer, replaying up to the last event");
            j
        }
        Err(e) => return Err(e.into()),
    };
    let inputs = Inputs::load_recorded(dir, &j.header.scenario_id, fixings)?
        .with_bank(dir, j.header.bank.as_deref())?
        .with_policies(dir, j.header.policies)?
        .with_hours(j.header.game.from, j.header.game.to)?
        .with_platforms(dir, j.header.platforms)?
        .with_frcpi(dir, fr_fixings, j.header.frcpi)?
        .with_bonds(dir, fixings, fr_fixings, j.header.bonds)?
        .with_nominals(j.header.nominals)?
        .with_iotas(j.header.iotas)?
        .with_switches(j.header.switches)?
        .with_fixing_swaps(j.header.fixings)
        .with_rolls(j.header.rolls)
        .with_macro(dir, j.header.macro_prints)?;
    let why = diverged(j.header.inputs.as_deref(), inputs.fingerprint());
    let (_, _, sim) = inputs
        .session(Some(j.header.seed), j.header.auctions)
        .map_err(|e| format!("{e}: {why}"))?;
    let mut sim = sim
        .with_spreads(j.header.spreads)
        .with_flies(j.header.flies)
        .with_brokers(j.header.brokers)
        .with_colour(j.header.colour)
        .with_quotes(j.header.quotes);
    let commands = player_commands(&j.events);
    let end_t = j
        .trailer
        .as_ref()
        .map(|t| t.end_t)
        .or_else(|| j.events.last().map(|e| e.t))
        .ok_or("empty journal")?;
    let events = replay_commands(&mut sim, &commands, end_t)
        .map_err(|e| format!("replay MISMATCH: {e}: {why}"))?;
    let (orig, again) = (hash_events(&j.events), hash_events(&events));
    println!(
        "journal {}: {} events, {} player commands, scenario {} seed {}",
        path.display(),
        j.events.len(),
        commands.len(),
        j.header.scenario_id,
        j.header.seed
    );
    // Cut short, its last step may be missing events, which the replay has.
    let same = match j.trailer {
        Some(_) => orig == again && j.events == events,
        None => events.starts_with(&j.events),
    };
    if same {
        println!(
            "replay OK: identical event stream (hash {orig:016x}), final PnL {}",
            eur(sim.player_total_pnl())
        );
        Ok(())
    } else {
        let first = j.events.iter().zip(&events).position(|(a, b)| a != b);
        Err(format!(
            "replay MISMATCH: original {orig:016x}, replay {again:016x}, first difference at event {first:?}: {why}"
        )
        .into())
    }
}
