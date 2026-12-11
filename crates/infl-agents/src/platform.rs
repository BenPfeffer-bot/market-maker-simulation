//! A dealer on the auction platforms, and before the axes on the broker's board.
//!
//! What it knows: the invitations, the frozen mids and the flashes of the platforms it has
//! joined, its own interests, the screen, what it holds and its own view; on the board, the
//! axes of others, without names. It posts only what cuts its inventory. It pulls when the
//! screen has left the frozen mid behind by more than half the width, against it, with the
//! reaction of [`crate::auction`], and does not post through its view by more than that.
//!
//! An axe it answers once: a check at its price if that is worth dealing, an enquiry for a
//! price if there is none and it would cut the inventory. It is indicative, so the owner has
//! the last word.

use std::collections::BTreeMap;

use infl_core::{Bp8, Instrument, PLATFORM_MIN_MM, Party, PlatformLine, Side, SimTime, Tenor};
use rand::RngExt;
use rand_chacha::ChaCha8Rng;

use crate::params::{
    AUCTION_MAX_MM, AUCTION_POST_DELAY_S, AUCTION_REPOST_MS, AUCTION_THRESHOLD_MM, AUCTION_THROUGH,
    AUCTION_WITHDRAW_PROB_PER_S, AXE_ANSWER_S, PLATFORM_CURIOUS_DARK, PLATFORM_CURIOUS_FLASH,
    PLATFORM_JOIN_NEED, VOICE_MIN_EDGE, fly_width_bp, idb_clip_mm, idb_width_bp, spread_width_bp,
};
use crate::{Action, Top};

/// A platform as one trader sees it, from its invitation to its close.
#[derive(Clone, Debug, PartialEq)]
pub struct PlatformSeen {
    pub id: u64,
    pub flashes: bool,
    pub invited_at: SimTime,
    pub opens_at: SimTime,
    pub lines: Vec<PlatformLine>,
    /// In the open window; none for who has not joined.
    pub window: Option<Vec<WindowLine>>,
    /// Joined, or left for good.
    pub answered: bool,
}

/// A line of an open window, as one who joined sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLine {
    pub line: PlatformLine,
    pub mid: Bp8,
    /// Always false on a dark platform.
    pub flashing: bool,
    /// Its own interest: side, size, until when it rests.
    pub own: Option<(Side, i64, SimTime)>,
}

/// An axe of someone else, whom it does not know, without an open enquiry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxeSeen {
    pub id: u64,
    pub instr: Instrument,
    pub side: Side,
    pub size_mm: i64,
    pub px: Option<Bp8>,
}

/// What the dealer brings: its own information, by pillar.
#[derive(Clone, Copy, Debug)]
pub struct PlatformDesk<'a> {
    pub t: SimTime,
    pub dt_ms: i64,
    pub pillars: &'a [Tenor],
    pub pv01: &'a [f64],
    pub best: &'a [(Top, Top)],
    pub inventory_mm: &'a [i64],
    /// Its view of the fair, bp.
    pub own_bp: &'a [f64],
    /// Where it would buy and sell (see `Dealer::on_voice`), bp.
    pub worth_bp: &'a [[f64; 2]],
    /// The most it posts on a line, EUR mm.
    pub max_mm: i64,
    /// The lines off the EA pillars it holds and sees (the FR lines).
    pub others: &'a [OtherLine],
}

/// A line off the EA pillars as a dealer holds and sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OtherLine {
    pub line: PlatformLine,
    pub inventory_mm: i64,
    /// Its view, bp.
    pub own_bp: f64,
    /// The mid of the screen, bp.
    pub mid_bp: Option<f64>,
    /// Half the usual width of the screen, bp.
    pub half_width_bp: f64,
    /// Its price is a yield, which its buyer wants high: a linker's.
    pub in_yield: bool,
}

impl OtherLine {
    fn price_sign(&self) -> f64 {
        if self.in_yield { -1.0 } else { 1.0 }
    }
}

impl PlatformDesk<'_> {
    fn pillar(&self, instr: Instrument) -> Option<usize> {
        let hicp = instr.is_hicp();
        hicp.then(|| self.pillars.iter().position(|t| *t == instr.tenor()))?
    }

    fn other(&self, line: PlatformLine) -> Option<&OtherLine> {
        self.others.iter().find(|o| o.line == line)
    }

    /// What would cut its inventory on `line`: side, and how much at most.
    fn need(&self, line: PlatformLine) -> Option<(Side, i64)> {
        let held = |i| Some(self.inventory_mm[self.pillar(i)?]);
        let side = |mm: i64| if mm > 0 { Side::Sell } else { Side::Buy };
        let (side, mm) = match line {
            _ if self.other(line).is_some() => {
                let mm = self.other(line)?.inventory_mm;
                (side(mm), mm.abs())
            }
            // Not among the bonds or rate lines it quotes.
            PlatformLine::Bond(..)
            | PlatformLine::Fixing(_)
            | PlatformLine::Roll(_)
            | PlatformLine::Switch(_) => {
                return None;
            }
            PlatformLine::Outright(i) => {
                let mm = held(i)?;
                (side(mm), mm.abs())
            }
            PlatformLine::Spread(s) => {
                let (short, long) = (held(s.short_leg())?, held(s.long_leg())?);
                let pv01 = |i| Some(self.pv01[self.pillar(i)?]);
                let ratio = pv01(s.short_leg())? / pv01(s.long_leg())?;
                // Both legs shrink: they are held on opposite sides.
                let mm = if short * long < 0 {
                    long.abs().min((short.abs() as f64 * ratio) as i64)
                } else {
                    0
                };
                (side(long), mm)
            }
            PlatformLine::Fly(f) => {
                let [short, belly, long] = f.instruments();
                let (s, b, l) = (held(short)?, held(belly)?, held(long)?);
                let pv01 = |i| Some(self.pv01[self.pillar(i)?]);
                // The belly a wing held covers: each wing carries half the belly's DV01.
                let cover =
                    |w, mm: i64| Some((mm.abs() as f64 * 2.0 * pv01(w)? / pv01(belly)?) as i64);
                // All three shrink: both wings held against the belly.
                let mm = if s * b < 0 && l * b < 0 {
                    b.abs().min(cover(short, s)?).min(cover(long, l)?)
                } else {
                    0
                };
                (side(b), mm)
            }
        };
        (mm > 0).then_some((side, mm))
    }

    /// Its view of a line, the mid of the screen, and half the usual width, bp.
    fn levels(&self, line: PlatformLine) -> Option<(f64, Option<f64>, f64)> {
        let at = |i: Instrument| {
            let k = self.pillar(i)?;
            let (bid, offer) = self.best[k];
            let mid = bid.zip(offer);
            let mid = mid.map(|(b, o)| (b.0.as_bp() + o.0.as_bp()) / 2.0);
            Some((self.own_bp[k], mid))
        };
        if let Some(o) = self.other(line) {
            // In a price its buyer wants low, as the others.
            let s = o.price_sign();
            return Some((s * o.own_bp, o.mid_bp.map(|m| s * m), o.half_width_bp));
        }
        match line {
            PlatformLine::Bond(..)
            | PlatformLine::Fixing(_)
            | PlatformLine::Roll(_)
            | PlatformLine::Switch(_) => None,
            PlatformLine::Outright(i) => {
                let (own, mid) = at(i)?;
                Some((own, mid, idb_width_bp(i.tenor().n_years()) / 2.0))
            }
            PlatformLine::Spread(s) => {
                let (short, long) = (at(s.short_leg())?, at(s.long_leg())?);
                let mid = long.1.zip(short.1).map(|(l, s)| l - s);
                let width = spread_width_bp(s.short().n_years(), s.long().n_years());
                Some((long.0 - short.0, mid, width / 2.0))
            }
            PlatformLine::Fly(f) => {
                let [short, belly, long] = f.instruments().map(at);
                let (s, b, l) = (short?, belly?, long?);
                let mid = s.1.zip(b.1).zip(l.1).map(|((s, b), l)| 2.0 * b - s - l);
                let [ys, yb, yl] = [f.short(), f.belly(), f.long()].map(Tenor::n_years);
                Some((2.0 * b.0 - s.0 - l.0, mid, fly_width_bp(ys, yb, yl) / 2.0))
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Plan {
    /// When it decides whether to join.
    decides_at: SimTime,
    decided: bool,
    /// Its first interest is not before.
    posts_at: SimTime,
}

/// A dealer's behaviour on the platforms and the board. Its RNG is its own stream.
#[derive(Clone, Debug)]
pub struct PlatformTrader {
    by: Party,
    rng: ChaCha8Rng,
    plans: BTreeMap<u64, Plan>,
    /// Not again on a line before.
    posts_at: BTreeMap<(u64, PlatformLine), SimTime>,
    /// Axes it has seen: when it decides on it, and whether it has.
    axes: BTreeMap<u64, (SimTime, bool)>,
}

impl PlatformTrader {
    pub fn new(by: Party, rng: ChaCha8Rng) -> Self {
        Self {
            by,
            rng,
            plans: BTreeMap::new(),
            posts_at: BTreeMap::new(),
            axes: BTreeMap::new(),
        }
    }

    pub fn on_step(
        &mut self,
        desk: &PlatformDesk,
        platforms: &[PlatformSeen],
        out: &mut Vec<Action>,
    ) {
        for p in platforms {
            let plan = self.plan(p);
            if !p.answered && !plan.decided && desk.t >= plan.decides_at {
                self.decide(desk, p, out);
            }
            for l in p.window.iter().flatten() {
                self.act(desk, p.id, l, plan.posts_at, out);
            }
        }
    }

    /// Drawn when it is invited: the order of the platforms is that of the day.
    fn plan(&mut self, p: &PlatformSeen) -> Plan {
        if let Some(plan) = self.plans.get(&p.id) {
            return *plan;
        }
        let until_open_s = (p.opens_at.0 - p.invited_at.0) / SimTime::SECOND;
        let decides_s = self.rng.random_range(0..=until_open_s + 60);
        let first_s = self.rng.random_range(AUCTION_POST_DELAY_S);
        let plan = Plan {
            decides_at: p.invited_at.plus(decides_s * SimTime::SECOND),
            decided: false,
            posts_at: p.opens_at.plus(first_s * SimTime::SECOND),
        };
        self.plans.insert(p.id, plan);
        plan
    }

    /// Joins when it has something to do there, else sometimes out of curiosity.
    fn decide(&mut self, desk: &PlatformDesk, p: &PlatformSeen, out: &mut Vec<Action>) {
        if let Some(plan) = self.plans.get_mut(&p.id) {
            plan.decided = true;
        }
        let needs = p.lines.iter().filter_map(|l| desk.need(*l));
        let needs = needs.filter(|(_, mm)| *mm > AUCTION_THRESHOLD_MM).count();
        let prob = match (needs, p.flashes) {
            (0, true) => PLATFORM_CURIOUS_FLASH,
            (0, false) => PLATFORM_CURIOUS_DARK,
            _ => PLATFORM_JOIN_NEED,
        };
        if self.rng.random::<f64>() < prob {
            out.push(Action::JoinPlatform {
                by: self.by,
                platform_id: p.id,
            });
        }
    }

    fn act(
        &mut self,
        desk: &PlatformDesk,
        platform_id: u64,
        l: &WindowLine,
        first: SimTime,
        out: &mut Vec<Action>,
    ) {
        let Some((own_bp, screen, half)) = desk.levels(l.line) else {
            return;
        };
        let sign = desk.other(l.line).map_or(1.0, OtherLine::price_sign);
        let mid = sign * l.mid.as_bp();
        // The market fell: a buyer at the frozen mid overpays.
        let hurts = |side: Side| screen.is_some_and(|s| side.sign() as f64 * (mid - s) > half);
        let need = desk.need(l.line);
        if let Some((side, mm, rests_until)) = l.own {
            if desk.t < rests_until {
                return;
            }
            let reduces = need.is_some_and(|(s, most)| s == side && mm <= most);
            let prob = AUCTION_WITHDRAW_PROB_PER_S * desk.dt_ms as f64 / SimTime::SECOND as f64;
            if !reduces || (hurts(side) && self.rng.random::<f64>() < prob) {
                out.push(Action::PullPlatform {
                    by: self.by,
                    platform_id,
                    line: l.line,
                });
            }
            return;
        }
        let key = (platform_id, l.line);
        let waits = first.max(self.posts_at.get(&key).copied().unwrap_or(first));
        // Someone is there: worth posting less.
        let least = if l.flashing {
            PLATFORM_MIN_MM
        } else {
            AUCTION_THRESHOLD_MM + 1
        };
        let Some((side, mm)) = need.filter(|(_, mm)| *mm >= least) else {
            return;
        };
        let dear = side.sign() as f64 * (mid - own_bp) > AUCTION_THROUGH * half;
        let size_mm = mm.min(desk.max_mm);
        if desk.t < waits || hurts(side) || dear || size_mm < PLATFORM_MIN_MM {
            return;
        }
        self.posts_at.insert(key, desk.t.plus(AUCTION_REPOST_MS));
        out.push(Action::Intent {
            agent: self.by,
            archetype: "dealer".into(),
            informed: false,
            text: format!(
                "platform: {side} {size_mm}mm {} interest to cut its inventory",
                l.line
            ),
        });
        out.push(Action::PlatformInterest {
            by: self.by,
            platform_id,
            line: l.line,
            side,
            size_mm,
        });
    }

    /// Looks at the board. Away from the market, it does not.
    pub fn on_board(&mut self, desk: &PlatformDesk, axes: &[AxeSeen], out: &mut Vec<Action>) {
        for a in axes {
            let seen = self.axes.get(&a.id).copied();
            let (at, done) = seen.unwrap_or_else(|| {
                let s = self.rng.random_range(AXE_ANSWER_S);
                (desk.t.plus(s * SimTime::SECOND), false)
            });
            let due = !done && desk.t >= at;
            self.axes.insert(a.id, (at, done || due));
            if !due {
                continue;
            }
            let side = a.side.opposite();
            let line = PlatformLine::Outright(a.instr);
            let cuts = desk.need(line).filter(|(s, _)| *s == side);
            let cuts_mm = cuts.map_or(0, |(_, mm)| mm);
            let wants = match a.px {
                Some(px) => desk.takes(a.instr, side, px, cuts_mm > 0),
                None => cuts_mm > AUCTION_THRESHOLD_MM,
            };
            let most = if cuts_mm > 0 {
                cuts_mm.min(desk.max_mm)
            } else {
                idb_clip_mm(a.instr.tenor().n_years())
            };
            let size_mm = a.size_mm.min(most);
            if wants && size_mm > 0 {
                out.push(Action::Enquire {
                    by: self.by,
                    axe_id: a.id,
                    size_mm,
                    px: a.px,
                });
            }
        }
    }
}

impl PlatformDesk<'_> {
    /// It would do `side` at `px`: no worse than where it would trade, and with an edge unless
    /// that `cuts` its inventory.
    pub fn takes(&self, instr: Instrument, side: Side, px: Bp8, cuts: bool) -> bool {
        let Some(i) = self.pillar(instr) else {
            return false;
        };
        let worth = self.worth_bp[i][usize::from(side == Side::Sell)];
        let half = idb_width_bp(instr.tenor().n_years()) / 2.0;
        let edge = if cuts { 0.0 } else { VOICE_MIN_EDGE * half };
        side.sign() as f64 * (worth - px.as_bp()) >= edge
    }
}

impl Default for PlatformDesk<'_> {
    fn default() -> Self {
        Self {
            t: SimTime(0),
            dt_ms: SimTime::SECOND,
            pillars: &[],
            pv01: &[],
            best: &[],
            inventory_mm: &[],
            own_bp: &[],
            worth_bp: &[],
            max_mm: AUCTION_MAX_MM,
            others: &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    const ME: Party = Party::Dealer(1);

    /// 5y at 200, 10y at 210, 30y at 230, half-widths of 0.5 bp; the first `inventory.len()`.
    struct Room {
        pillars: Vec<Tenor>,
        inventory: Vec<i64>,
        own: Vec<f64>,
        best: Vec<(Top, Top)>,
        worth: Vec<[f64; 2]>,
        pv01: Vec<f64>,
    }

    fn room<const N: usize>(inventory: [i64; N]) -> Room {
        let top = |bp: i64| (Some((Bp8(bp * 8 - 4), 25)), Some((Bp8(bp * 8 + 4), 25)));
        let (years, bp, pv01) = ([5, 10, 30], [200, 210, 230], [480.0, 920.0, 2400.0]);
        Room {
            pillars: years[..N]
                .iter()
                .map(|y| Tenor::years(*y).unwrap())
                .collect(),
            inventory: inventory.to_vec(),
            own: bp[..N].iter().map(|b| *b as f64).collect(),
            best: bp[..N].iter().map(|b| top(*b)).collect(),
            worth: bp[..N].iter().map(|b| [*b as f64; 2]).collect(),
            pv01: pv01[..N].to_vec(),
        }
    }

    impl Room {
        fn desk(&self, t_s: i64) -> PlatformDesk<'_> {
            PlatformDesk {
                t: SimTime(t_s * 1000),
                pillars: &self.pillars,
                pv01: &self.pv01,
                best: &self.best,
                inventory_mm: &self.inventory,
                own_bp: &self.own,
                worth_bp: &self.worth,
                ..PlatformDesk::default()
            }
        }
    }

    fn line(s: &str) -> PlatformLine {
        s.parse().unwrap()
    }

    fn window(l: &str, mid: i64, flashing: bool) -> PlatformSeen {
        PlatformSeen {
            id: 1,
            flashes: true,
            invited_at: SimTime(0),
            opens_at: SimTime(300_000),
            lines: vec![line(l)],
            window: Some(vec![WindowLine {
                line: line(l),
                mid: Bp8(mid),
                flashing,
                own: None,
            }]),
            answered: true,
        }
    }

    fn trader(seed: u64) -> PlatformTrader {
        PlatformTrader::new(ME, ChaCha8Rng::seed_from_u64(seed))
    }

    /// Its interest, if it posts one once any delay is over.
    fn posts(r: &Room, p: &PlatformSeen) -> Option<(Side, i64)> {
        let mut out = Vec::new();
        trader(1).on_step(&r.desk(400), std::slice::from_ref(p), &mut out);
        out.iter().find_map(|a| match a {
            Action::PlatformInterest { side, size_mm, .. } => Some((*side, *size_mm)),
            _ => None,
        })
    }

    #[test]
    fn it_posts_what_cuts_its_inventory_up_to_its_maximum() {
        let ten = window("10y", 1680, false);
        assert_eq!(posts(&room([0, 30]), &ten), Some((Side::Sell, 30)));
        assert_eq!(posts(&room([0, -80]), &ten), Some((Side::Buy, 50)));
        assert_eq!(posts(&room([0, 20]), &ten), None, "not above the threshold");
        assert_eq!(posts(&room([300, 0]), &ten), None, "of that line");
    }

    #[test]
    fn a_flash_is_worth_a_smaller_interest_but_not_below_the_minimum() {
        let flash = window("10y", 1680, true);
        assert_eq!(posts(&room([0, 12]), &flash), Some((Side::Sell, 12)));
        assert_eq!(posts(&room([0, 9]), &flash), None);
    }

    /// 5s10s: 100mm of 5y is worth 100 × 480 / 920 = 52.2mm of 10y.
    #[test]
    fn golden_a_spread_cuts_both_legs() {
        let spread = window("5s10s", 80, false);
        assert_eq!(posts(&room([-100, 40]), &spread), Some((Side::Sell, 40)));
        assert_eq!(posts(&room([50, -40]), &spread), Some((Side::Buy, 26)));
        assert_eq!(posts(&room([100, 40]), &spread), None, "same side");
    }

    /// 5s10s30s at 2 × 210 − 200 − 230 = −10 bp. Each wing carries half the belly's DV01: 30mm of
    /// 5y covers 30 × 2 × 480 / 920 = 31.3mm of 10y, 40mm of 30y covers 40 × 2 × 2400 / 920 =
    /// 208.7mm, so 40mm of 10y held against both is cut by 31mm.
    #[test]
    fn golden_a_fly_cuts_its_three_legs() {
        let fly = window("5s10s30s", -80, false);
        assert_eq!(posts(&room([-30, 40, -40]), &fly), Some((Side::Sell, 31)));
        assert_eq!(posts(&room([30, -40, 40]), &fly), Some((Side::Buy, 31)));
        assert_eq!(
            posts(&room([30, 40, -40]), &fly),
            None,
            "a wing on the same side"
        );
        assert_eq!(
            posts(&room([-20, 40, -40]), &fly),
            None,
            "not above the threshold"
        );
    }

    /// An FR line is cut from its own inventory, never from the EA pillar of its tenor.
    #[test]
    fn an_fr_line_is_cut_from_its_own_inventory() {
        let fr = |inventory_mm| OtherLine {
            line: line("fr10y"),
            inventory_mm,
            own_bp: 230.0,
            mid_bp: Some(230.0),
            half_width_bp: 0.75,
            in_yield: false,
        };
        let window = window("fr10y", 1840, false);
        let r = room([0, 300]);
        let post = |o: OtherLine| {
            let others = [o];
            let desk = PlatformDesk {
                others: &others,
                ..r.desk(400)
            };
            let mut out = Vec::new();
            trader(1).on_step(&desk, std::slice::from_ref(&window), &mut out);
            out.iter().find_map(|a| match a {
                Action::PlatformInterest { side, size_mm, .. } => Some((*side, *size_mm)),
                _ => None,
            })
        };
        assert_eq!(post(fr(-30)), Some((Side::Buy, 30)));
        assert_eq!(post(fr(0)), None, "300mm of EA 10y is not FR");
    }

    /// A linker held long is sold: frozen 1 bp of yield under its view the bond is dear, a good
    /// sale; 1 bp over it is cheap, through its view.
    #[test]
    fn a_linker_is_judged_in_yield() {
        let r = room([0, 0]);
        let post = |frozen_bp8: i64| {
            let others = [OtherLine {
                line: line("bond#3"),
                inventory_mm: 40,
                own_bp: 70.0,
                mid_bp: Some(70.0),
                half_width_bp: 0.75,
                in_yield: true,
            }];
            let desk = PlatformDesk {
                others: &others,
                ..r.desk(400)
            };
            let mut out = Vec::new();
            let w = window("bond#3", frozen_bp8, false);
            trader(1).on_step(&desk, std::slice::from_ref(&w), &mut out);
            out.iter().find_map(|a| match a {
                Action::PlatformInterest { side, size_mm, .. } => Some((*side, *size_mm)),
                _ => None,
            })
        };
        assert_eq!(post(552), Some((Side::Sell, 40)), "69 bp: dear, it sells");
        assert_eq!(post(568), None, "71 bp: cheap, through its view");
    }

    #[test]
    fn it_posts_neither_through_its_view_nor_against_the_screen() {
        // It buys. Frozen 0.5 bp above its view: as far as it goes; 0.625: no.
        for (mid, posted) in [(1680, true), (1684, true), (1685, false), (1660, true)] {
            let ten = window("10y", mid, false);
            assert_eq!(posts(&room([0, -30]), &ten).is_some(), posted, "{mid}");
        }
        // The screen fell by 1 bp since the freeze; its view has not.
        let mut r = room([0, -30]);
        r.best[1] = (Some((Bp8(1668), 25)), Some((Bp8(1676), 25)));
        assert_eq!(posts(&r, &window("10y", 1680, false)), None);
        assert!(posts(&room([0, 30]), &window("10y", 1680, false)).is_some());
    }

    #[test]
    fn it_pulls_what_no_longer_cuts_once_it_may() {
        let own = |rests: i64| {
            let mut p = window("10y", 1680, true);
            let l = &mut p.window.as_mut().unwrap()[0];
            l.own = Some((Side::Sell, 25, SimTime(rests * 1000)));
            p
        };
        let pulled = |inventory, rests| {
            let mut out = Vec::new();
            trader(1).on_step(&room(inventory).desk(400), &[own(rests)], &mut out);
            out.iter().any(|a| matches!(a, Action::PullPlatform { .. }))
        };
        assert!(!pulled([0, 30], 390), "it still cuts");
        assert!(pulled([0, 10], 390));
        assert!(pulled([0, -10], 400));
        assert!(!pulled([0, 10], 401), "it rests");
    }

    #[test]
    fn it_joins_mostly_when_it_has_something_to_do_there() {
        let mut joined = [0; 2];
        for seed in 0..200 {
            for (k, inventory) in [[0, 40], [0, 0]].into_iter().enumerate() {
                let p = PlatformSeen {
                    window: None,
                    answered: false,
                    ..window("10y", 1680, false)
                };
                let mut out = Vec::new();
                let (mut d, r) = (trader(seed), room(inventory));
                d.on_step(&r.desk(360), std::slice::from_ref(&p), &mut out);
                d.on_step(&r.desk(361), &[p], &mut out);
                assert!(out.len() <= 1, "it decides once");
                joined[k] += out.len();
            }
        }
        assert!(
            joined[0] > 160 && (20..100).contains(&joined[1]),
            "{joined:?}"
        );
    }

    /// Its answer to an axe in the 10y.
    fn answers(r: &Room, side: Side, px: Option<i64>) -> Option<(i64, Option<Bp8>)> {
        let axe = AxeSeen {
            id: 1,
            instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
            side,
            size_mm: 40,
            px: px.map(Bp8),
        };
        let mut out = Vec::new();
        let mut d = trader(1);
        d.on_board(&r.desk(0), &[axe], &mut out);
        assert!(out.is_empty(), "it takes its time");
        d.on_board(&r.desk(100), &[axe], &mut out);
        d.on_board(&r.desk(101), &[axe], &mut out);
        assert!(out.len() <= 1, "once");
        out.iter().find_map(|a| match a {
            Action::Enquire { size_mm, px, .. } => Some((*size_mm, *px)),
            _ => None,
        })
    }

    #[test]
    fn it_answers_an_axe_that_suits_it() {
        // The axe buys. Long 30: it asks for a price, for what it holds.
        assert_eq!(answers(&room([0, 30]), Side::Buy, None), Some((30, None)));
        assert_eq!(answers(&room([0, 30]), Side::Sell, None), None);
        assert_eq!(answers(&room([0, 0]), Side::Buy, None), None);
        // Flat, its worth is 210: it wants an edge of 0.125 bp, and does a clip.
        let at = |px| answers(&room([0, 0]), Side::Buy, Some(px));
        assert_eq!(at(1680), None);
        assert_eq!(at(1681), Some((25, Some(Bp8(1681)))));
        // Long: none is needed.
        let long = room([0, 60]);
        let px = Some(Bp8(1680));
        assert_eq!(answers(&long, Side::Buy, Some(1680)), Some((40, px)));
        assert_eq!(answers(&long, Side::Buy, Some(1679)), None);
    }
}
