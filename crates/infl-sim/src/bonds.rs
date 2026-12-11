//! Tradable linkers and cash breakevens (M9 increment 1), with bonds on: one dealer screen per
//! linker in real yield and one per cash breakeven, quoted by the dealers from the sheet; the
//! player trades them and is booked at cash prices. Conventions: `infl_core::bond_trade` and
//! `infl_pricing::cash`.
//!
//! Nothing here moves the swaps: bond trades neither move the fair nor are hedged with swaps
//! yet. The sheet follows the swaps' public marks and the drivers out, so the bond screens
//! follow the swap screen.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use infl_agents::OtherLine;
use infl_core::bond::{BondTerms, Issuer};
use infl_core::bond_trade::{
    BOND_TICK, book_side, breakeven_leg_yields, breakeven_leg_yields_on_comparator, comparator_mm,
    implied_breakeven_bp, implied_breakeven_on_books, iota_leg_prices, iota_quote_bp, iota_swap_mm,
    iota_weights, quarter_down, quarter_up,
};
use infl_core::{
    BondBook, BondId, BondLeg, Bp8, Event, Instrument, MacroPrint, Party, PlatformKind,
    PlatformLine, Side, SimTime, Tenor, spread_px_text,
};
use infl_curves::{FixingSeries, Seasonality};
use infl_market::{MarketDataSource, MarketParams, ReadAcross, Shock, print_jump_bp};
use infl_pricing::bond::Cashflows;
use infl_pricing::cash::{cash_leg, value_eur};
use infl_pricing::sheet::{BondMarket, BondSheet, IndexData, SheetInputs};
use infl_risk::{BUCKETS, TradeRole, TradeVenue};
use infl_scenario::Scenario;
use infl_venue::{Cross, Fill, Order, OrderBook, VenueError};

use crate::{FAT_FINGER_EIGHTHS, Leg, PlatformTape, PreTrade, Sim, fat_finger, through_the_mid};

mod switches;
pub use switches::SwitchScreen;

/// How often the sheet is computed again, sim ms (and at each print).
const SHEET_EVERY_MS: i64 = 30 * SimTime::SECOND;
/// How many dealers quote the bond screens, the first of the population (D).
pub(crate) const QUOTING_DEALERS: usize = 3;
/// The most face the player may hold in a bond, EUR mm (D).
pub const MAX_BOND_FACE_MM: i64 = 250;
/// A dealer's mid moves this much per screen size of inventory, bp (D)...
const SKEW_BP_PER_SIZE: f64 = 0.25;
/// ...at most this much, bp (D), and never more than its half-width less a tick.
const MAX_SKEW_BP: f64 = 2.0;
/// A dealer stops quoting the side that would take it beyond this many screen sizes (D).
const MAX_INVENTORY_SIZES: i64 = 5;
/// Years of fixings of the seasonality, as for the instrument sheets.
const SEASONAL_YEARS: u32 = 10;

/// Width (bp of real yield) and screen size (mm of face) of a linker's screens and of its
/// breakeven's (D, bonds design §4).
fn screen_terms(issuer: Issuer, years: f64) -> (f64, i64) {
    match issuer {
        Issuer::Germany => (1.5, 10),
        Issuer::France if years >= 20.0 => (2.5, 5),
        Issuer::France => (2.0, 10),
        Issuer::Italy | Issuer::Spain => (3.0, 5),
    }
}

/// Half the fixed width at which the comparator is dealt, bp (D, bonds design §3).
fn nominal_half_bp(issuer: Issuer) -> f64 {
    match issuer {
        Issuer::Germany => 0.25,
        _ => 0.375,
    }
}

/// Reads the bond universe of scenario `scenario` in `dir` and builds its sheet, with the
/// euro-area fixings of `fixings` and the French ones of `fr_fixings`, each known by the rule
/// of its index, as the swaps on it see them; none if it has no bonds. Returns the market and
/// the texts read, for the fingerprint.
pub(crate) fn load_market(
    dir: &Path,
    scenario: &Scenario,
    fixings: &Path,
    fr_fixings: &Path,
) -> Result<Option<(BondMarket, Vec<String>)>, String> {
    let scenario_dir = dir.join(&scenario.id);
    let Some(setup) = infl_scenario::bonds::load(&scenario_dir).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let bonds_text = std::fs::read_to_string(scenario_dir.join("bonds.toml"))
        .map_err(|e| format!("bonds.toml: {e}"))?;
    let read = |path: &Path| -> Result<FixingSeries, String> {
        let csv = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        FixingSeries::from_csv_str(&csv).map_err(|e| e.to_string())
    };
    let mut visible = Vec::new();
    let mut data = |fixings: FixingSeries| -> Result<IndexData, String> {
        let (last, _) = fixings.last().ok_or("no fixing")?;
        let seasonality =
            Seasonality::estimate(&fixings, last, SEASONAL_YEARS).map_err(|e| e.to_string())?;
        let mut text = String::new();
        for (month, level) in fixings.iter() {
            text.push_str(&format!("{month},{level}\n"));
        }
        visible.push(text);
        Ok(IndexData {
            fixings,
            seasonality,
        })
    };
    let inputs = SheetInputs {
        trade_date: scenario.date,
        discount: scenario.discount_open.clone(),
        swaps: scenario.inflation_open.clone(),
        hicpxt: data(read(fixings)?.known_as_of(scenario.date))?,
        frcpixt: data(read(fr_fixings)?.known_by_m_plus_2(scenario.date))?,
    };
    let market = BondMarket::new(setup, inputs).map_err(|e| e.to_string())?;
    let mut texts = vec![bonds_text];
    texts.append(&mut visible);
    Ok(Some((market, texts)))
}

/// The screens of a linker (its iota's with `iotas`), or the one of a nominal (`nominals`).
#[derive(Clone, Debug)]
struct LinkerScreen {
    /// Places of the bond and of its comparator in the universe; a nominal has none.
    bond: usize,
    comparator: Option<usize>,
    /// The bond (in yield), then the breakeven and the iota (bp), empty for a nominal.
    books: [OrderBook; 3],
    /// Last mid of each without the player's orders at the end of a step, eighths (the sheet's
    /// level at the opening until there is one).
    last_mid_bp8: [f64; 3],
    /// With `iotas`, the ZC pillars its iota reads (index in the session's pillars, weight).
    iota: Vec<(usize, f64)>,
    width_bp: f64,
    size_mm: i64,
    half_nominal_bp: f64,
}

impl LinkerScreen {
    /// The books it has.
    fn book_kinds(&self) -> &'static [BondBook] {
        match (self.comparator, self.iota.is_empty()) {
            (Some(_), false) => &BOOKS,
            (Some(_), true) => &BOOKS[..2],
            (None, _) => &BOOKS[..1],
        }
    }
}

fn slot(book: BondBook) -> usize {
    match book {
        BondBook::Linker => 0,
        BondBook::Breakeven => 1,
        BondBook::Iota => 2,
    }
}

const BOOKS: [BondBook; 3] = [BondBook::Linker, BondBook::Breakeven, BondBook::Iota];

/// The bonds of a session.
#[derive(Clone, Debug)]
pub(crate) struct BondDesk {
    market: BondMarket,
    terms: Vec<BondTerms>,
    flows: Vec<Cashflows>,
    /// Index ratio of settlement, 1 for a nominal; fixed for the day.
    ratio: Vec<f64>,
    screens: Vec<LinkerScreen>,
    sheet: BondSheet,
    sheet_t: SimTime,
    /// A print came out since the sheet was computed.
    stale: bool,
    brent_open: Option<f64>,
    /// Prints out, as read, and what they told for the read-across.
    surprises: Vec<Shock>,
    read_across: ReadAcross,
    /// Owner, screen and book of each resting order.
    owner: BTreeMap<u64, (Party, usize, BondBook)>,
    /// Face held, by party and place in the universe, EUR mm.
    faces: BTreeMap<(Party, usize), i64>,
    /// Breakevens held, by party and screen, mm of the linker.
    breakevens: BTreeMap<(Party, usize), i64>,
    /// Iotas held, by party and screen, mm of the linker.
    iotas: BTreeMap<(Party, usize), i64>,
    /// Cash received less paid, by party, EUR cents.
    cash_cents: BTreeMap<Party, i64>,
    /// Bonds the player has traded, in the order of the universe.
    traded: BTreeSet<usize>,
    /// Of each resting breakeven order partly filled: linker filled and comparator booked, so
    /// that its fills book the comparator its whole size rounds to.
    hedged: BTreeMap<u64, (i64, i64)>,
    /// The player's fills and their linker face, EUR mm.
    player_fills: (usize, i64),
    switches: switches::Switches,
    /// The HICPxT pillars' marks of the last step, bp: the iotas' ZC breakevens read on them.
    zc_marks_bp: Vec<f64>,
}

impl BondDesk {
    pub(crate) fn new(market: BondMarket, t: SimTime) -> Result<Self, String> {
        let sheet = market.open().map_err(|e| e.to_string())?;
        let terms = market.setup().bonds.clone();
        let settle = market.settle();
        let flows = terms
            .iter()
            .map(|b| Cashflows::new(b, settle))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let ratio = sheet
            .quotes
            .iter()
            .map(|q| q.linker.as_ref().map_or(1.0, |l| l.ratio))
            .collect();
        let mut screens = Vec::new();
        for (i, b) in terms.iter().enumerate() {
            let Some(x) = &b.indexation else { continue };
            let comparator = terms
                .iter()
                .position(|c| c.code == x.comparator)
                .ok_or_else(|| format!("{}: no comparator {}", b.code, x.comparator))?;
            let q = &sheet.quotes[i];
            let be = q.linker.as_ref().map_or(0.0, |l| l.breakeven);
            let (width_bp, size_mm) = screen_terms(b.issuer, q.years);
            screens.push(LinkerScreen {
                bond: i,
                comparator: Some(comparator),
                books: Default::default(),
                last_mid_bp8: [q.annual_yield * 8e4, be * 8e4, 0.0],
                iota: Vec::new(),
                width_bp,
                size_mm,
                half_nominal_bp: nominal_half_bp(b.issuer),
            });
        }
        Ok(Self {
            market,
            terms,
            flows,
            ratio,
            screens,
            sheet,
            sheet_t: t,
            stale: false,
            brent_open: None,
            surprises: Vec::new(),
            read_across: ReadAcross::default(),
            owner: BTreeMap::new(),
            faces: BTreeMap::new(),
            breakevens: BTreeMap::new(),
            iotas: BTreeMap::new(),
            cash_cents: BTreeMap::new(),
            traded: BTreeSet::new(),
            hedged: BTreeMap::new(),
            player_fills: (0, 0),
            switches: Default::default(),
            zc_marks_bp: Vec::new(),
        })
    }

    /// Each nominal of the universe gets a screen of its own, quoted at the comparator's fixed
    /// width and the size of its issuer (D, nominal book design §3).
    fn add_nominal_screens(&mut self) {
        for (i, b) in self.terms.iter().enumerate() {
            if b.indexation.is_some() {
                continue;
            }
            let q = &self.sheet.quotes[i];
            let half_nominal_bp = nominal_half_bp(b.issuer);
            self.screens.push(LinkerScreen {
                bond: i,
                comparator: None,
                books: Default::default(),
                last_mid_bp8: [q.annual_yield * 8e4, 0.0, 0.0],
                iota: Vec::new(),
                width_bp: 2.0 * half_nominal_bp,
                size_mm: screen_terms(b.issuer, q.years).1,
                half_nominal_bp,
            });
        }
    }

    /// Every book: screen and kind, in order.
    fn books(&self) -> Vec<(usize, BondBook)> {
        let screens = self.screens.iter().enumerate();
        screens
            .flat_map(|(k, s)| s.book_kinds().iter().map(move |&b| (k, b)))
            .collect()
    }

    /// The screen of the bond at place `i`.
    fn screen_of(&self, i: usize) -> Option<usize> {
        self.screens.iter().position(|s| s.bond == i)
    }

    fn id(&self, i: usize) -> BondId {
        BondId(i as u16)
    }

    /// Sheet level of a screen's book, bp: real yield or cash breakeven.
    fn sheet_bp(&self, k: usize, book: BondBook) -> f64 {
        let q = &self.sheet.quotes[self.screens[k].bond];
        match book {
            BondBook::Linker => q.annual_yield * 1e4,
            BondBook::Breakeven => q.linker.as_ref().map_or(0.0, |l| l.breakeven * 1e4),
            // What the iota books (D, iotas spec §1, Ben's A): the cash breakeven less the ZC
            // breakeven read on the two pillars around the maturity at their marks, so that its
            // legs at their mids are the breakeven's screen. The sheet's yield iota (PLAN.md C6:
            // swap breakeven matched with seasonality) differs by a few bp: quoting it while
            // booking this was an arbitrage (review B1).
            BondBook::Iota => {
                let be = q.linker.as_ref().map_or(0.0, |l| l.breakeven * 1e4);
                iota_quote_bp(be, &self.screens[k].iota, &self.zc_marks_bp)
            }
        }
    }

    /// Mid of a book without the player, else its last one, eighths.
    fn mid_bp8(&self, k: usize, book: BondBook) -> f64 {
        let s = &self.screens[k];
        let b = slot(book);
        s.books[b]
            .mid_excluding_bp8(Party::Player)
            .unwrap_or(s.last_mid_bp8[b])
    }

    /// Yield a bond is marked at, bp: at its screen's mid, a nominal without one at the sheet.
    fn mark_bp(&self, i: usize) -> f64 {
        match self.screen_of(i) {
            Some(k) => self.mid_bp8(k, BondBook::Linker) / 8.0,
            None => self.sheet.quotes[i].annual_yield * 1e4,
        }
    }

    fn dv01_per_mm(&self, i: usize) -> f64 {
        self.sheet.quotes[i].dv01_per_mm
    }

    /// What the drivers out explain of the move of the `tau`-year swap, bp, with the session's
    /// betas `p` (those its engine moved the swaps with).
    fn explain_bp(&self, p: &MarketParams, brent: Option<f64>, tau: f64) -> f64 {
        let brent = match (self.brent_open, brent) {
            (Some(open), Some(now)) if open > 0.0 && now > 0.0 => {
                100.0 * (now / open).ln() * p.brent_beta(tau)
            }
            _ => 0.0,
        };
        let prints = self.surprises.iter();
        brent
            + prints
                .map(|shock| print_jump_bp(p, shock, tau))
                .sum::<f64>()
    }

    /// How far the prints out have moved the FR–EA swap spread at `tau` years, bp: French CPI
    /// news, which the FRCPIxT projection takes on top of the EA swaps (the FR lines' own jump).
    fn fr_ea_bp(&self, p: &MarketParams, tau: f64) -> f64 {
        let prints = self.surprises.iter();
        prints.map(|shock| shock.fr_ea_jump_bp(p, tau)).sum()
    }

    /// The faces an order of `size_mm` on a screen's book moves, `sign` the bond's side: the
    /// linker, and for a breakeven the comparator the other way, what is left to book of it
    /// once `done` (linker filled, comparator booked) is.
    fn order_legs(
        &self,
        k: usize,
        book: BondBook,
        sign: i64,
        size_mm: i64,
        done: (i64, i64),
    ) -> Vec<(usize, i64)> {
        let s = &self.screens[k];
        let mut legs = vec![(s.bond, sign * size_mm)];
        if let (BondBook::Breakeven | BondBook::Iota, Some(c)) = (book, s.comparator) {
            legs.push((c, -sign * self.comparator_due(k, done, size_mm)));
        }
        legs
    }

    /// Comparator to book for `size_mm` more of a breakeven order that has `done` (linker
    /// filled, comparator booked): the comparator of all it has filled, less what is booked.
    fn comparator_due(&self, k: usize, done: (i64, i64), size_mm: i64) -> i64 {
        let s = &self.screens[k];
        let c = s.comparator.expect("a breakeven has a comparator");
        let (l, c) = (self.dv01_per_mm(s.bond), self.dv01_per_mm(c));
        (comparator_mm(done.0 + size_mm, l, c) - done.1).max(0)
    }

    /// The pillars' marks the iotas are quoted on (bp, in the session's order).
    fn set_iota_zc(&mut self, marks: &[f64]) {
        self.zc_marks_bp = marks.to_vec();
    }

    fn hedged(&self, order_id: u64) -> (i64, i64) {
        self.hedged.get(&order_id).copied().unwrap_or((0, 0))
    }

    fn code_place(&self, code: &str) -> Option<usize> {
        self.terms.iter().position(|b| b.code == code)
    }

    fn book_of(&mut self, k: usize, book: BondBook) -> &mut OrderBook {
        &mut self.screens[k].books[slot(book)]
    }

    fn add_face(&mut self, who: Party, i: usize, mm: i64) {
        *self.faces.entry((who, i)).or_default() += mm;
        if who == Party::Player {
            self.traded.insert(i);
        }
    }

    fn add_cash(&mut self, who: Party, cents: i64) {
        *self.cash_cents.entry(who).or_default() += cents;
    }

    fn face(&self, who: Party, i: usize) -> i64 {
        self.faces.get(&(who, i)).copied().unwrap_or(0)
    }

    /// The book position of `who` on a screen's book, in its own price: a linker held is
    /// yield sold.
    fn book_position(&self, who: Party, k: usize, book: BondBook) -> i64 {
        match book {
            BondBook::Linker => -self.face(who, self.screens[k].bond),
            BondBook::Breakeven => self.breakevens.get(&(who, k)).copied().unwrap_or(0),
            BondBook::Iota => self.iotas.get(&(who, k)).copied().unwrap_or(0),
        }
    }

    /// What dealer number `j` wants on a book: (book side, price, size) of each side it quotes.
    fn dealer_quotes(
        &self,
        k: usize,
        book: BondBook,
        j: usize,
        who: Party,
        wide: bool,
    ) -> Vec<(Side, Bp8, i64)> {
        let s = &self.screens[k];
        let position = self.book_position(who, k, book);
        let at = (self.sheet_bp(k, book), s.width_bp, s.size_mm);
        quarter_quotes(at, position, j, wide)
    }
}

/// What dealer number `j` quotes around `(fair bp, width bp, size mm)` on the quarter of a bp
/// with `position` in the book's own terms: (side, price, size) of each side, skewed by the
/// position and pulled on the side that would take it past its cap. Widths double when `wide`.
pub(crate) fn quarter_quotes(
    (fair_bp, width_bp, size_mm): (f64, f64, i64),
    position: i64,
    j: usize,
    wide: bool,
) -> Vec<(Side, Bp8, i64)> {
    let width = if wide { 2.0 * width_bp } else { width_bp };
    let base_half = width / 2.0;
    let room = (base_half - 0.25).clamp(0.0, MAX_SKEW_BP);
    let skew = (SKEW_BP_PER_SIZE * position as f64 / size_mm as f64).clamp(-room, room);
    let mid = fair_bp - skew;
    let half = base_half + 0.25 * j as f64;
    let cap = MAX_INVENTORY_SIZES * size_mm;
    let mut out = Vec::with_capacity(2);
    if position + size_mm <= cap {
        out.push((Side::Buy, quarter_down((mid - half) * 8.0), size_mm));
    }
    if position - size_mm >= -cap {
        out.push((Side::Sell, quarter_up((mid + half) * 8.0), size_mm));
    }
    out
}

/// The orders to cancel and the quotes to post so that `live` becomes `wanted`, side by side:
/// a side is left alone when its one order already has the price and size.
pub(crate) fn requotes(
    wanted: &[(Side, Bp8, i64)],
    live: &[Order],
) -> (Vec<u64>, Vec<(Side, Bp8, i64)>) {
    let (mut cancel, mut post) = (Vec::new(), Vec::new());
    for side in [Side::Buy, Side::Sell] {
        let want = wanted.iter().find(|w| w.0 == side);
        let have: Vec<&Order> = live.iter().filter(|o| o.side == side).collect();
        let same = match (want, have.as_slice()) {
            (Some((_, px, mm)), [o]) => o.px == *px && o.size_mm == *mm,
            (None, []) => true,
            _ => false,
        };
        if !same {
            cancel.extend(have.iter().map(|o| o.id));
            post.extend(want.copied());
        }
    }
    (cancel, post)
}

/// A nominal's screen as the desk sees it (`nominals`).
#[derive(Clone, Debug, PartialEq)]
pub struct NominalScreen {
    pub bond: BondId,
    pub code: String,
    /// Bid and offer of the bond, in yield, with the size there (EUR mm of face): the bid
    /// yield is above the offer yield.
    pub bid: Option<(Bp8, i64)>,
    pub offer: Option<(Bp8, i64)>,
    pub sheet_bp: f64,
    pub dv01_per_mm: f64,
    pub width_bp: f64,
    pub size_mm: i64,
}

/// A linker's screens as the desk sees them.
#[derive(Clone, Debug, PartialEq)]
pub struct BondScreen {
    pub bond: BondId,
    pub code: String,
    pub comparator: String,
    /// Bid and offer of the bond, in real yield, with the size there (EUR mm of face): the
    /// bid yield is above the offer yield.
    pub linker_bid: Option<(Bp8, i64)>,
    pub linker_offer: Option<(Bp8, i64)>,
    /// Bid and offer of the cash breakeven, bp.
    pub be_bid: Option<(Bp8, i64)>,
    pub be_offer: Option<(Bp8, i64)>,
    /// Bid and offer of the iota, bp, and the level it is quoted around (the sheet's cash
    /// breakeven less the ZC breakeven of its pillars' marks, PLAN.md C6's sign); none without
    /// `iotas`.
    pub iota_bid: Option<(Bp8, i64)>,
    pub iota_offer: Option<(Bp8, i64)>,
    pub sheet_iota_bp: Option<f64>,
    /// The breakeven implied by the linker screen and the comparator's fixed-width price, bp.
    pub implied_be: (Option<f64>, Option<f64>),
    /// The sheet: real yield, cash breakeven, comparator yield, bp.
    pub sheet_real_bp: f64,
    pub sheet_be_bp: f64,
    pub sheet_nominal_bp: f64,
    /// EUR per bp of yield for 1mm of face.
    pub dv01_per_mm: f64,
    pub comparator_dv01_per_mm: f64,
    /// The dealers' width (bp) and size (mm) out of the print window.
    pub width_bp: f64,
    pub size_mm: i64,
}

/// A bond of the player's book.
#[derive(Clone, Debug, PartialEq)]
pub struct BondPosition {
    pub instr: Instrument,
    pub code: String,
    /// EUR mm of face, + long.
    pub face_mm: i64,
    /// EUR lost per bp of its own yield up (signed like the face).
    pub dv01: f64,
}

/// The player's bonds and their risk by bucket ([`infl_risk::BUCKETS`]).
#[derive(Clone, Debug, PartialEq)]
pub struct BondRisk {
    pub positions: Vec<BondPosition>,
    /// EUR per bp of breakeven up: + long inflation, like the swaps.
    pub inflation: [f64; 6],
    /// EUR per bp of nominal yields up.
    pub nominal: [f64; 6],
}

/// Weights of the buckets for a maturity in years, linear between neighbours.
fn bucket_weights_years(years: f64) -> Vec<(usize, f64)> {
    let first = f64::from(BUCKETS[0]);
    let last = f64::from(BUCKETS[BUCKETS.len() - 1]);
    if years <= first {
        return vec![(0, 1.0)];
    }
    if years >= last {
        return vec![(BUCKETS.len() - 1, 1.0)];
    }
    let hi = BUCKETS
        .iter()
        .position(|b| f64::from(*b) >= years)
        .expect("inside the range");
    let (a, b) = (f64::from(BUCKETS[hi - 1]), f64::from(BUCKETS[hi]));
    let w = (years - a) / (b - a);
    vec![(hi - 1, 1.0 - w), (hi, w)]
}

impl<S: MarketDataSource> Sim<S> {
    /// Linkers and cash breakevens are tradable, on the bonds of `market` (with the scenario's
    /// curves and fixings): none, the default, leaves the session as it was. To be called
    /// before the session starts.
    pub fn with_bonds(mut self, market: Option<BondMarket>) -> Result<Self, String> {
        assert!(!self.started, "the session has started");
        self.bonds = match market {
            Some(m) => Some(Box::new(BondDesk::new(m, self.t)?)),
            None => None,
        };
        Ok(self)
    }

    /// With `on`, each linker has an iota book (`iotas`, PLAN.md C6): the cash breakeven less
    /// the ZC breakeven at its maturity, read on the two pillars around it. Needs the bonds. Off
    /// leaves the session as it was. To be called before the session starts.
    pub fn with_iotas(mut self, on: bool) -> Result<Self, String> {
        assert!(!self.started, "the session has started");
        if !on {
            return Ok(self);
        }
        let years: Vec<f64> = self
            .market
            .pillars()
            .iter()
            .map(|t| f64::from(t.n_years()))
            .collect();
        let marks = self.zc_marks_bp();
        let d = self.bonds.as_mut().ok_or("the iotas need the bonds")?;
        for s in d.screens.iter_mut().filter(|s| s.comparator.is_some()) {
            let q = &d.sheet.quotes[s.bond];
            s.iota = iota_weights(q.years, &years);
        }
        d.set_iota_zc(&marks);
        for k in 0..d.screens.len() {
            if !d.screens[k].iota.is_empty() {
                d.screens[k].last_mid_bp8[slot(BondBook::Iota)] =
                    d.sheet_bp(k, BondBook::Iota) * 8.0;
            }
        }
        Ok(self)
    }

    fn pillar_instr(&self, pillar: usize) -> Instrument {
        Instrument::HicpZc(self.market.pillars()[pillar])
    }

    /// With `on`, the nominals have books of their own and a breakeven's comparator is dealt
    /// at its book's mid (nominal book design); needs the bonds. Off leaves the session as it
    /// was. To be called before the session starts.
    pub fn with_nominals(mut self, on: bool) -> Result<Self, String> {
        assert!(!self.started, "the session has started");
        if on {
            let d = self
                .bonds
                .as_mut()
                .ok_or("the nominal book needs the bonds")?;
            d.add_nominal_screens();
        }
        Ok(self)
    }

    // ---------- read access ----------

    /// Bonds are tradable in this session.
    pub fn bonds_on(&self) -> bool {
        self.bonds.is_some()
    }

    /// Codes of the linkers, in the order of the universe; none with bonds off.
    pub fn bond_linkers(&self) -> Vec<String> {
        self.screen_codes(true)
    }

    /// Codes of the nominals that have a book, in the order of the universe; none without the
    /// nominal book.
    pub fn bond_nominals(&self) -> Vec<String> {
        self.screen_codes(false)
    }

    /// The nominals have books in this session.
    pub fn nominals_on(&self) -> bool {
        !self.bond_nominals().is_empty()
    }

    fn screen_codes(&self, linkers: bool) -> Vec<String> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let screens = d.screens.iter();
        screens
            .filter(|s| s.comparator.is_some() == linkers)
            .map(|s| d.terms[s.bond].code.clone())
            .collect()
    }

    /// The screen of a nominal, by code.
    pub fn nominal_screen(&self, code: &str) -> Option<NominalScreen> {
        let d = self.bonds.as_ref()?;
        let i = d.code_place(code)?;
        let k = d.screen_of(i)?;
        let s = &d.screens[k];
        if s.comparator.is_some() {
            return None;
        }
        let q = &d.sheet.quotes[i];
        let book = &s.books[slot(BondBook::Linker)];
        Some(NominalScreen {
            bond: d.id(i),
            code: code.to_owned(),
            bid: book.best(Side::Sell),
            offer: book.best(Side::Buy),
            sheet_bp: q.annual_yield * 1e4,
            dv01_per_mm: q.dv01_per_mm,
            width_bp: s.width_bp,
            size_mm: s.size_mm,
        })
    }

    /// Code of a bond.
    pub fn bond_code(&self, bond: BondId) -> Option<&str> {
        let d = self.bonds.as_ref()?;
        d.terms.get(usize::from(bond.0)).map(|b| b.code.as_str())
    }

    /// The screens of a linker, by code.
    pub fn bond_screen(&self, code: &str) -> Option<BondScreen> {
        let d = self.bonds.as_ref()?;
        let i = d.code_place(code)?;
        let k = d.screen_of(i)?;
        let s = &d.screens[k];
        let ci = s.comparator?;
        let [linker, be, io] = &s.books;
        let iotas = !s.iota.is_empty();
        let q = &d.sheet.quotes[i];
        let c = &d.sheet.quotes[ci];
        // A linker book is in yield: its book sellers of yield are the bond's buyers.
        let linker_bid = linker.best(Side::Sell);
        let linker_offer = linker.best(Side::Buy);
        let yields = (linker_bid.map(|(px, _)| px), linker_offer.map(|(px, _)| px));
        let implied_be = match d.screen_of(ci) {
            Some(kc) => {
                let n = &d.screens[kc].books[slot(BondBook::Linker)];
                let n = (n.best(Side::Sell), n.best(Side::Buy));
                implied_breakeven_on_books(yields, (n.0.map(|b| b.0), n.1.map(|o| o.0)))
            }
            None => {
                implied_breakeven_bp(yields.0, yields.1, c.annual_yield * 1e4, s.half_nominal_bp)
            }
        };
        Some(BondScreen {
            bond: d.id(i),
            code: code.to_owned(),
            comparator: d.terms[ci].code.clone(),
            linker_bid,
            linker_offer,
            be_bid: be.best(Side::Buy),
            be_offer: be.best(Side::Sell),
            iota_bid: io.best(Side::Buy),
            iota_offer: io.best(Side::Sell),
            sheet_iota_bp: iotas.then(|| d.sheet_bp(k, BondBook::Iota)),
            implied_be,
            sheet_real_bp: q.annual_yield * 1e4,
            sheet_be_bp: d.sheet_bp(k, BondBook::Breakeven),
            sheet_nominal_bp: c.annual_yield * 1e4,
            dv01_per_mm: q.dv01_per_mm,
            comparator_dv01_per_mm: c.dv01_per_mm,
            width_bp: s.width_bp,
            size_mm: s.size_mm,
        })
    }

    /// The player's resting bond orders, in the books' own terms (a linker's in yield, its
    /// side the book's: `Sell` is a bid of the bond).
    pub fn player_bond_orders(&self) -> Vec<Order> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let screens = d.screens.iter().flat_map(|s| s.books.iter());
        let mut orders: Vec<Order> = screens.flat_map(|b| b.orders_of(Party::Player)).collect();
        orders.extend(self.player_switch_order_lines().into_iter().map(|l| l.3));
        orders
    }

    /// The player's bond orders with their bond, book and the bond's side.
    pub fn player_bond_order_lines(&self) -> Vec<(String, BondBook, Side, Order)> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for s in &d.screens {
            for &book in s.book_kinds() {
                for o in s.books[slot(book)].orders_of(Party::Player) {
                    let side = book_side(book, o.side);
                    out.push((d.terms[s.bond].code.clone(), book, side, o));
                }
            }
        }
        out.extend(self.player_switch_order_lines());
        out
    }

    /// The player's bonds and their risk.
    pub fn player_bond_risk(&self) -> BondRisk {
        let mut risk = BondRisk {
            positions: Vec::new(),
            inflation: [0.0; 6],
            nominal: [0.0; 6],
        };
        let Some(d) = &self.bonds else {
            return risk;
        };
        for &i in &d.traded {
            let face_mm = d.face(Party::Player, i);
            let dv01 = face_mm as f64 * d.dv01_per_mm(i);
            let linker = d.terms[i].indexation.is_some();
            for (b, w) in bucket_weights_years(d.sheet.quotes[i].years) {
                if linker {
                    risk.inflation[b] += w * dv01;
                }
                risk.nominal[b] -= w * dv01;
            }
            risk.positions.push(BondPosition {
                instr: Instrument::Bond(d.id(i)),
                code: d.terms[i].code.clone(),
                face_mm,
                dv01,
            });
        }
        risk
    }

    /// The player's bond trades (fills) and their volume, EUR mm of the linker.
    pub fn player_bond_trades(&self) -> (usize, i64) {
        self.bonds.as_ref().map_or((0, 0), |d| d.player_fills)
    }

    /// PnL of the player's bonds, EUR: what they are worth at the marks less what was paid.
    pub fn player_bond_pnl(&self) -> f64 {
        let Some(d) = &self.bonds else {
            return 0.0;
        };
        let cash = d.cash_cents.get(&Party::Player).copied().unwrap_or(0) as f64 / 100.0;
        let held: f64 = d
            .traded
            .iter()
            .map(|&i| {
                let face = d.face(Party::Player, i) as f64;
                value_eur(&d.flows[i], d.mark_bp(i), d.ratio[i], face)
            })
            .sum();
        held + cash
    }

    /// The player's whole PnL, EUR: the swaps at their marks ([`Sim::player_pnl`]) and the
    /// bonds, the fixings and the rolls at theirs. The desk, the debrief and its replayed curve
    /// all show this one.
    pub fn player_total_pnl(&self) -> f64 {
        self.player_pnl() + self.player_bond_pnl() + self.player_rate_pnl()
    }

    // ---------- clock ----------

    pub(crate) fn bonds_after_a_print(&mut self, p: &MacroPrint) {
        if let Some(d) = &mut self.bonds {
            let shock = d.read_across.take(self.market.params(), p);
            d.surprises.push(shock);
            d.stale = true;
        }
    }

    pub(crate) fn update_bond_mids(&mut self) {
        let Some(d) = &mut self.bonds else { return };
        for s in &mut d.screens {
            for (b, book) in s.books.iter().enumerate() {
                if let Some(mid) = book.mid_excluding_bp8(Party::Player) {
                    s.last_mid_bp8[b] = mid;
                }
            }
        }
        self.update_switch_mids();
    }

    /// The sheet is computed again if due, then the dealers quote the bond screens from it.
    pub(crate) fn bond_step(&mut self) {
        if self.bonds.is_none() {
            return;
        }
        self.refresh_bond_sheet();
        self.bond_dealers_quote();
    }

    /// The HICPxT pillars' marks now, bp, in the session's order.
    fn zc_marks_bp(&self) -> Vec<f64> {
        let pillars = self.market.pillars().iter();
        pillars
            .map(|t| self.mark_now_bp(Instrument::HicpZc(*t)))
            .collect()
    }

    fn refresh_bond_sheet(&mut self) {
        let brent = self.market.brent();
        let marks = self.zc_marks_bp();
        let swaps: Vec<(Tenor, f64)> = self
            .market
            .pillars()
            .iter()
            .zip(&marks)
            .map(|(t, m)| (*t, m / 1e4))
            .collect();
        let t = self.t;
        let params = self.market.params();
        let Some(d) = &mut self.bonds else { return };
        // Every step: the iota's swaps are dealt at their mids of now.
        d.set_iota_zc(&marks);
        if d.brent_open.is_none() {
            d.brent_open = brent;
        }
        let due = d.stale || t.0 - d.sheet_t.0 >= SHEET_EVERY_MS;
        if !due {
            return;
        }
        let sheet = d
            .market
            .quote(&swaps, &|tau| d.explain_bp(params, brent, tau), &|tau| {
                d.fr_ea_bp(params, tau)
            });
        if let Ok(sheet) = sheet {
            d.sheet = sheet;
        }
        d.sheet_t = t;
        d.stale = false;
    }

    /// Widths double from a print's pull to its wide time after, as for swaps (its window).
    pub(crate) fn bonds_wide(&self) -> bool {
        let t = self.t.0;
        self.prints
            .iter()
            .any(|(p, w)| t >= p.0 - w.pull_ms && t <= p.0 + w.wide_ms)
    }

    /// Each quoting dealer replaces, on each book, the side whose price or size changed.
    fn bond_dealers_quote(&mut self) {
        let wide = self.bonds_wide();
        let dealers: Vec<Party> = self
            .agents
            .dealers
            .iter()
            .take(QUOTING_DEALERS)
            .map(|d| d.party())
            .collect();
        let books = self.bonds.as_ref().map_or(Vec::new(), |d| d.books());
        for (k, book) in books {
            for (j, &who) in dealers.iter().enumerate() {
                self.requote(k, book, j, who, wide);
            }
        }
        self.switch_dealers_quote(&dealers, wide);
    }

    fn requote(&mut self, k: usize, book: BondBook, j: usize, who: Party, wide: bool) {
        let Some(d) = &self.bonds else { return };
        let wanted = d.dealer_quotes(k, book, j, who, wide);
        let live = d.screens[k].books[slot(book)].orders_of(who);
        let (cancel, post) = requotes(&wanted, &live);
        for id in cancel {
            let _ = self.cancel_bond(who, id);
        }
        for (side, px, mm) in post {
            // A dealer never crosses its own quote; a refusal leaves the side empty.
            let _ = self.post_bond(who, k, book, side, px, mm);
        }
    }

    // ---------- orders, anyone's (in the books' own sides) ----------

    fn post_bond(
        &mut self,
        by: Party,
        k: usize,
        book: BondBook,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        let order_id = self.next_order_id + 1;
        let order = Order {
            id: order_id,
            owner: by,
            side,
            px,
            size_mm,
            t: self.t,
        };
        let d = self.bonds.as_mut().ok_or("no bonds in this session")?;
        let pre = d.mid_bp8(k, BondBook::Linker);
        let (fills, rest) = d.book_of(k, book).add(order).map_err(|e| e.to_string())?;
        if rest.is_some() {
            d.owner.insert(order_id, (by, k, book));
        }
        let bond = d.id(d.screens[k].bond);
        let rests = rest.is_some();
        self.next_order_id = order_id;
        self.emit(Event::BondOrder {
            order_id,
            by,
            bond,
            book,
            side: book_side(book, side),
            px,
            size_mm,
        });
        let done = self.record_bond_fills(k, book, pre, &fills, false);
        if rests && done.0 > 0 && book == BondBook::Breakeven {
            let d = self.bonds.as_mut().expect("bonds on");
            d.hedged.insert(order_id, done);
        }
        Ok(())
    }

    fn aggress_bond(
        &mut self,
        by: Party,
        k: usize,
        book: BondBook,
        side: Side,
        size_mm: i64,
        limit: Bp8,
    ) -> Result<(), String> {
        let d = self.bonds.as_mut().ok_or("no bonds in this session")?;
        let pre = d.mid_bp8(k, BondBook::Linker);
        let fills = d.book_of(k, book).aggress(by, side, size_mm, limit);
        let fills = fills.map_err(|e| e.to_string())?;
        self.record_bond_fills(k, book, pre, &fills, false);
        Ok(())
    }

    /// Whether a resting order is on a bond screen.
    pub(crate) fn is_bond_order(&self, order_id: u64) -> bool {
        let d = self.bonds.as_ref();
        d.is_some_and(|d| d.owner.contains_key(&order_id)) || self.is_switch_order(order_id)
    }

    pub(crate) fn cancel_bond(&mut self, by: Party, order_id: u64) -> Result<(), VenueError> {
        if let Some(done) = self.cancel_switch(by, order_id) {
            return done;
        }
        let d = self
            .bonds
            .as_mut()
            .ok_or(VenueError::UnknownOrder(order_id))?;
        let (owner, k, book) = *d
            .owner
            .get(&order_id)
            .ok_or(VenueError::UnknownOrder(order_id))?;
        if owner != by {
            return Err(VenueError::NotYourOrder(order_id));
        }
        d.book_of(k, book).cancel(order_id);
        d.owner.remove(&order_id);
        d.hedged.remove(&order_id);
        self.emit(Event::BondCancel { order_id });
        Ok(())
    }

    /// Books the fills of one order on a screen's book; `pre_linker_bp8`: the linker's mid
    /// before it, at which a breakeven's linker leg is dealt. A breakeven's comparator is
    /// booked so far as its whole order rounds to, the order the player's when the player is
    /// in the fill (the order the check reserves for), else the resting one. Returns what the
    /// order's fills did (linker filled, comparator booked).
    fn record_bond_fills(
        &mut self,
        k: usize,
        book: BondBook,
        pre_linker_bp8: f64,
        fills: &[Fill],
        on_platform: bool,
    ) -> (i64, i64) {
        let mut mine = (0, 0);
        // An iota's swaps, read once before its fills: (pillar, weight, mid and fair).
        let iota: Vec<(usize, f64, PreTrade)> = match (book, &self.bonds) {
            (BondBook::Iota, Some(d)) => d.screens[k]
                .iota
                .iter()
                .map(|&(p, w)| (p, w, self.pre_trade(self.pillar_instr(p), p)))
                .collect(),
            _ => Vec::new(),
        };
        let instrs: Vec<Instrument> = iota.iter().map(|(p, ..)| self.pillar_instr(*p)).collect();
        for f in fills {
            self.next_trade_id += 1;
            let trade_id = self.next_trade_id;
            let mut swaps = Vec::new();
            let event = {
                let d = self.bonds.as_mut().expect("bonds on");
                let side = book_side(book, f.aggressor_side);
                let sign = side.sign();
                let (i, c) = (d.screens[k].bond, d.screens[k].comparator);
                let (who, other) = (f.aggressor, f.passive);
                if who == Party::Player || other == Party::Player {
                    d.player_fills = (d.player_fills.0 + 1, d.player_fills.1 + f.size_mm);
                }
                let leg = |d: &BondDesk, i: usize, y: Bp8, mm: i64| -> BondLeg {
                    cash_leg(d.id(i), &d.flows[i], y, d.ratio[i], mm).expect("a face prices")
                };
                let event = match book {
                    BondBook::Linker => {
                        let l = leg(d, i, f.px, f.size_mm);
                        d.add_face(who, i, sign * l.face_mm);
                        d.add_face(other, i, -sign * l.face_mm);
                        d.add_cash(who, -sign * l.cash_cents);
                        d.add_cash(other, sign * l.cash_cents);
                        Event::BondTrade {
                            trade_id,
                            aggressor: who,
                            aggressor_side: side,
                            passive: other,
                            passive_order: f.passive_order,
                            leg: l,
                        }
                    }
                    BondBook::Breakeven | BondBook::Iota => {
                        let c = c.expect("a breakeven has a comparator");
                        // An iota's breakeven is the ZC breakeven plus the iota, its swaps at
                        // their mids.
                        let mids: Vec<(f64, f64)> = iota
                            .iter()
                            .map(|(_, w, pre)| (*w, pre.mid_bp * 8.0))
                            .collect();
                        let (swap_px, be_px) = match book {
                            BondBook::Iota => iota_leg_prices(&mids, f.px),
                            _ => (Vec::new(), f.px),
                        };
                        // With the nominal book the comparator is dealt at its mid: the fills of
                        // a breakeven do not move it.
                        let (yl, yc) = match d.screen_of(c) {
                            Some(kc) => breakeven_leg_yields_on_comparator(
                                d.mid_bp8(kc, BondBook::Linker),
                                be_px,
                            ),
                            None => breakeven_leg_yields(pre_linker_bp8, be_px),
                        };
                        let rest = d.hedged(f.passive_order);
                        let by = if who == Party::Player { mine } else { rest };
                        let mm = d.comparator_due(k, by, f.size_mm);
                        mine = (mine.0 + f.size_mm, mine.1 + mm);
                        d.hedged
                            .insert(f.passive_order, (rest.0 + f.size_mm, rest.1 + mm));
                        let (l, n) = (leg(d, i, yl, f.size_mm), leg(d, c, yc, mm));
                        d.add_face(who, i, sign * l.face_mm);
                        d.add_face(other, i, -sign * l.face_mm);
                        d.add_face(who, c, -sign * n.face_mm);
                        d.add_face(other, c, sign * n.face_mm);
                        d.add_cash(who, sign * (n.cash_cents - l.cash_cents));
                        d.add_cash(other, -sign * (n.cash_cents - l.cash_cents));
                        let held = match book {
                            BondBook::Iota => &mut d.iotas,
                            _ => &mut d.breakevens,
                        };
                        *held.entry((who, k)).or_default() += sign * f.size_mm;
                        *held.entry((other, k)).or_default() -= sign * f.size_mm;
                        if book == BondBook::Breakeven {
                            Event::BreakevenTrade {
                                trade_id,
                                linker: d.id(i),
                                aggressor: who,
                                aggressor_side: side,
                                passive: other,
                                passive_order: f.passive_order,
                                px: f.px,
                                size_mm: f.size_mm,
                                legs: [l, n],
                            }
                        } else {
                            let dv01 = d.dv01_per_mm(i);
                            for (n, (p, w, pre)) in iota.iter().enumerate() {
                                let mm = iota_swap_mm(f.size_mm, dv01, *w, self.pv01[*p]);
                                if mm > 0 {
                                    swaps.push((n, swap_px[n], mm, *pre));
                                }
                            }
                            Event::IotaTrade {
                                trade_id,
                                linker: d.id(i),
                                aggressor: who,
                                aggressor_side: side,
                                passive: other,
                                passive_order: f.passive_order,
                                px: f.px,
                                size_mm: f.size_mm,
                                be_px,
                                legs: [l, n],
                                swaps: swaps
                                    .iter()
                                    .map(|(n, px, mm, _)| (instrs[*n], *px, *mm))
                                    .collect(),
                            }
                        }
                    }
                };
                if d.screens[k].books[slot(book)]
                    .get(f.passive_order)
                    .is_none()
                {
                    d.owner.remove(&f.passive_order);
                    d.hedged.remove(&f.passive_order);
                }
                event
            };
            self.emit(event);
            // The ZC swaps of an iota, the other way: in the swap book, as a package's legs.
            let side = book_side(book, f.aggressor_side).opposite();
            for (n, px, size_mm, pre) in swaps {
                let pillar = iota[n].0;
                let leg = Leg {
                    instr: instrs[n],
                    pillar,
                    side,
                    px,
                    size_mm,
                    venue: TradeVenue::Iota(trade_id),
                    roles: [TradeRole::SpreadAggressive, TradeRole::SpreadPassive],
                    pre,
                };
                // Crossed on a platform, an auction's fill on both sides, no flow (review C2).
                if on_platform {
                    let other = Leg {
                        side: side.opposite(),
                        ..leg
                    };
                    self.auction_fill(f.aggressor, f.passive, &leg);
                    self.auction_fill(f.passive, f.aggressor, &other);
                    continue;
                }
                let flow = self.book_fill(f.aggressor, f.passive, leg);
                self.add_flow(pillar, flow);
            }
        }
        mine
    }

    // ---------- the player's ----------

    /// The screen of a linker typed by the player.
    fn player_screen(&self, code: &str) -> Result<usize, String> {
        let d = self.bonds.as_ref().ok_or("no bonds in this session")?;
        let Some(i) = d.code_place(code) else {
            let linkers = self.bond_linkers().join(", ");
            return Err(format!("unknown bond {code} ({linkers})"));
        };
        d.screen_of(i).ok_or_else(|| {
            format!("{code} is not a linker: it trades as the comparator of a breakeven")
        })
    }

    /// Refuses what would take a leg beyond the face limit; once stopped out, what would take
    /// a leg past flat or open one. The player's resting orders that move a leg the same way,
    /// on any screen, and its platform interests but the one `except` replaces, count with the
    /// order.
    fn check_bond_order(
        &self,
        k: usize,
        book: BondBook,
        side: Side,
        size_mm: i64,
        except: Option<(u64, PlatformLine)>,
    ) -> Result<(), String> {
        let d = self.bonds.as_ref().expect("bonds on");
        if !d.screens[k].book_kinds().contains(&book) {
            let code = &d.terms[d.screens[k].bond].code;
            return Err(match book {
                BondBook::Iota if d.screens[k].comparator.is_some() => {
                    "no iotas in this session (play with --iotas)".into()
                }
                BondBook::Iota => format!("{code} has no iota: it is a nominal"),
                _ => format!("{code} has no breakeven: it is a nominal"),
            });
        }
        let legs = d.order_legs(k, book, side.sign(), size_mm, (0, 0));
        self.check_bond_legs(&legs, side, except)
    }

    /// The faces the player's platform interests in bonds and switches could still move, but
    /// the one `except` would replace: (place, mm).
    fn interest_bond_legs(&self, except: Option<(u64, PlatformLine)>) -> Vec<(usize, i64)> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let mut legs = Vec::new();
        for (line, side, mm) in self.player_interests(except) {
            match line {
                PlatformLine::Bond(b, book) => {
                    if let Some(k) = self.bond_screen_of(b) {
                        legs.extend(d.order_legs(k, book, side.sign(), mm, (0, 0)));
                    }
                }
                PlatformLine::Switch(s) => {
                    if let Some(n) = d.switch_of(s) {
                        legs.extend(d.switch_legs(n, side.sign(), mm));
                    }
                }
                _ => {}
            }
        }
        legs
    }

    /// Refuses an order of `side` moving the faces `legs` (place, mm) as
    /// [`Sim::check_bond_order`] says.
    fn check_bond_legs(
        &self,
        legs: &[(usize, i64)],
        side: Side,
        except: Option<(u64, PlatformLine)>,
    ) -> Result<(), String> {
        let d = self.bonds.as_ref().expect("bonds on");
        let me = Party::Player;
        let mut pending: Vec<(usize, i64)> = (0..d.screens.len())
            .flat_map(|j| BOOKS.map(|b| (j, b)))
            .flat_map(|(j, b)| {
                let orders = d.screens[j].books[slot(b)].orders_of(me);
                orders.into_iter().flat_map(move |o| {
                    let sign = book_side(b, o.side).sign();
                    d.order_legs(j, b, sign, o.size_mm, d.hedged(o.id))
                })
            })
            .collect();
        pending.extend(self.player_switch_pending());
        pending.extend(self.interest_bond_legs(except));
        for &(i, mm) in legs {
            let now = d.face(me, i);
            let same: i64 = pending
                .iter()
                .filter(|(j, p)| *j == i && p.signum() == mm.signum())
                .map(|(_, p)| p)
                .sum();
            let after = now + mm + same;
            if after.abs() > MAX_BOND_FACE_MM && after.abs() > now.abs() {
                return Err(format!(
                    "{} {}: beyond {MAX_BOND_FACE_MM}mm of face (now {now:+}mm)",
                    side, d.terms[i].code
                ));
            }
            let reduces = now.signum() == -mm.signum() && (mm + same).abs() <= now.abs();
            if self.limits.stopped_out() && !reduces {
                return Err("stopped out: reduce-only".into());
            }
        }
        Ok(())
    }

    fn bond_fat_finger(
        &self,
        k: usize,
        book: BondBook,
        side: Side,
        px: Bp8,
        off: (f64, f64),
    ) -> String {
        let d = self.bonds.as_ref().expect("bonds on");
        let s = &d.screens[k];
        let code = &d.terms[s.bond].code;
        let what = format!(
            "{side} {code}{} at {} bp",
            book.suffix(),
            spread_px_text(px)
        );
        let mid = format!("{:.2} bp", s.last_mid_bp8[slot(book)] / 8.0);
        fat_finger(&what, off, &mid)
    }

    /// Posts the player's order on a bond screen; `side` is the bond's.
    pub(crate) fn player_bond_post(
        &mut self,
        code: &str,
        book: BondBook,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        if code.contains('/') {
            return self.player_switch_post(code, book, side, px, size_mm);
        }
        let k = self.player_screen(code)?;
        self.check_bond_order(k, book, side, size_mm, None)?;
        let d = self.bonds.as_ref().expect("bonds on");
        let s = &d.screens[k];
        let on = book_side(book, side);
        let b = &s.books[slot(book)];
        let best = b.best_against(on.opposite(), Party::Player);
        if let Some(off) = through_the_mid(on, px, s.last_mid_bp8[slot(book)], best, false) {
            return Err(self.bond_fat_finger(k, book, side, px, off));
        }
        debug_assert!(px.0 % BOND_TICK == 0, "checked by the command");
        self.post_bond(Party::Player, k, book, on, px, size_mm)
    }

    /// Trades a bond screen at its best price, unless it is too far from the last mid.
    pub(crate) fn player_bond_aggress(
        &mut self,
        code: &str,
        book: BondBook,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        if code.contains('/') {
            return self.player_switch_aggress(code, book, side, size_mm);
        }
        let k = self.player_screen(code)?;
        self.check_bond_order(k, book, side, size_mm, None)?;
        let d = self.bonds.as_ref().expect("bonds on");
        let s = &d.screens[k];
        let on = book_side(book, side);
        let best = s.books[slot(book)].best_against(on.opposite(), Party::Player);
        let best = best.ok_or_else(|| VenueError::NoLiquidity.to_string())?;
        let off = best.0 as f64 - s.last_mid_bp8[slot(book)];
        if off.abs() > FAT_FINGER_EIGHTHS {
            return Err(self.bond_fat_finger(k, book, side, best, (off, FAT_FINGER_EIGHTHS)));
        }
        self.aggress_bond(Party::Player, k, book, on, size_mm, best)
    }

    // ---------- on the platforms ----------

    /// The bond lines a platform of `kind` lists: on a linker platform each linker and its cash
    /// breakeven; on a nominals one, with the nominal book only, each nominal and each cash
    /// breakeven.
    pub(crate) fn bond_lines(&self, kind: PlatformKind) -> Vec<PlatformLine> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let nominals = self.nominals_on();
        let listed = |k: usize, b: BondBook| {
            let linker = d.screens[k].comparator.is_some();
            match kind {
                PlatformKind::IlBonds => linker,
                PlatformKind::Nominals => nominals && (!linker || b == BondBook::Breakeven),
                _ => false,
            }
        };
        let books = d.books().into_iter().filter(|&(k, b)| listed(k, b));
        let mut lines: Vec<PlatformLine> = books
            .map(|(k, b)| PlatformLine::Bond(d.id(d.screens[k].bond), b))
            .collect();
        if kind == PlatformKind::IlBonds || nominals {
            lines.extend(self.switch_lines(kind));
        }
        lines
    }

    fn bond_screen_of(&self, bond: BondId) -> Option<usize> {
        let d = self.bonds.as_ref()?;
        d.screens.iter().position(|s| d.id(s.bond) == bond)
    }

    /// Where a platform freezes a bond line: the mid of its book without the player, else its
    /// last, eighths of real yield or of breakeven.
    pub fn bond_platform_mid_bp8(&self, bond: BondId, book: BondBook) -> Option<f64> {
        let k = self.bond_screen_of(bond)?;
        Some(self.bonds.as_ref()?.mid_bp8(k, book))
    }

    /// The line of a linker typed by the player by its code.
    pub(crate) fn player_bond_line(
        &self,
        code: &str,
        book: BondBook,
    ) -> Result<PlatformLine, String> {
        if code.contains('/') {
            return self.player_switch_line(code, book);
        }
        let k = self.player_screen(code)?;
        let d = self.bonds.as_ref().expect("bonds on");
        Ok(PlatformLine::Bond(d.id(d.screens[k].bond), book))
    }

    /// Refuses the player's interest in a bond line that its screens would refuse: beyond the
    /// face limit, or adding once stopped out.
    pub(crate) fn check_bond_interest(
        &self,
        bond: BondId,
        book: BondBook,
        side: Side,
        size_mm: i64,
        platform_id: u64,
    ) -> Result<(), String> {
        let k = self
            .bond_screen_of(bond)
            .ok_or("no such bond in this session")?;
        self.check_bond_order(
            k,
            book,
            side,
            size_mm,
            Some((platform_id, PlatformLine::Bond(bond, book))),
        )
    }

    /// A line as the desk shows it: a bond by its code, a breakeven with `BE`, an iota `IO`.
    pub fn line_name(&self, line: PlatformLine) -> String {
        match line {
            PlatformLine::Bond(b, book) => {
                let code = self.bond_code(b).unwrap_or("?");
                format!("{code}{}", book.suffix())
            }
            PlatformLine::Switch(s) => self.switch_name(s).unwrap_or_else(|| s.to_string()),
            _ => line.to_string(),
        }
    }

    /// The tape of the platforms, naming the bond lines by their codes.
    pub fn platform_tape(&self) -> PlatformTape {
        let kinds = [PlatformKind::IlBonds, PlatformKind::Nominals];
        let lines = kinds.into_iter().flat_map(|k| self.bond_lines(k));
        PlatformTape::naming(lines.map(|l| (l, self.line_name(l))).collect())
    }

    /// Two interests crossed on a platform in a bond line at its frozen level (the event is
    /// out): booked as a fill of its screen, the buyer's the bond's side.
    pub(crate) fn bond_platform_cross(&mut self, bond: BondId, book: BondBook, c: &Cross) {
        let Some(k) = self.bond_screen_of(bond) else {
            return;
        };
        let pre = self.bonds.as_ref().expect("bonds on");
        let pre = pre.mid_bp8(k, BondBook::Linker);
        let fill = Fill {
            passive_order: 0,
            passive: c.seller,
            aggressor: c.buyer,
            aggressor_side: book_side(book, Side::Buy),
            px: c.px,
            size_mm: c.size_mm,
        };
        self.record_bond_fills(k, book, pre, &[fill], true);
    }

    /// `who`'s bond lines as it sees them on a platform, if it quotes the bond screens: its
    /// position in the bond's terms, the sheet as its view, the screen's mid without its orders.
    pub(crate) fn bond_platform_desk(&self, who: Party) -> Vec<OtherLine> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let quoting = self.agents.dealers.iter().take(QUOTING_DEALERS);
        if !quoting.map(|x| x.party()).any(|p| p == who) {
            return Vec::new();
        }
        let line = |k: usize, book: BondBook| {
            let s = &d.screens[k];
            OtherLine {
                line: PlatformLine::Bond(d.id(s.bond), book),
                inventory_mm: match book {
                    BondBook::Linker => d.face(who, s.bond),
                    BondBook::Breakeven | BondBook::Iota => d.book_position(who, k, book),
                },
                own_bp: d.sheet_bp(k, book),
                mid_bp: s.books[slot(book)].mid_excluding_bp8(who).map(|m| m / 8.0),
                half_width_bp: s.width_bp / 2.0,
                in_yield: book == BondBook::Linker,
            }
        };
        let mut lines: Vec<OtherLine> = d.books().into_iter().map(|(k, b)| line(k, b)).collect();
        lines.extend(self.switch_platform_desk(who));
        lines
    }

    /// Ids of the player's resting bond orders.
    pub(crate) fn player_bond_order_ids(&self) -> Vec<u64> {
        self.player_bond_orders()
            .into_iter()
            .map(|o| o.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_and_sizes_follow_the_issuer() {
        assert_eq!(screen_terms(Issuer::Germany, 7.0), (1.5, 10));
        assert_eq!(screen_terms(Issuer::France, 10.0), (2.0, 10));
        assert_eq!(screen_terms(Issuer::France, 21.0), (2.5, 5));
        assert_eq!(screen_terms(Issuer::Italy, 7.0), (3.0, 5));
    }

    /// 7 years: between the 5y and 10y buckets, 3/5 to the 5y and 2/5 to the 10y.
    #[test]
    fn golden_bucket_weights_of_a_maturity() {
        let w = bucket_weights_years(7.0);
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].0, w[1].0), (1, 2));
        assert!((w[0].1 - 0.6).abs() < 1e-12 && (w[1].1 - 0.4).abs() < 1e-12);
        assert_eq!(bucket_weights_years(1.0), vec![(0, 1.0)]);
        assert_eq!(bucket_weights_years(31.0), vec![(5, 1.0)]);
    }

    // ---------- the player's limits ----------

    use crate::Inputs;
    use infl_core::{Command, spread_px_text};
    use infl_data::ReplaySource;
    use std::path::Path;

    /// A session with bonds at 09:05, the screens full.
    fn open(seed: u64) -> Sim<ReplaySource> {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let (dir, fixings, fr) = (
            root.join("scenarios"),
            root.join("data/fixings/hicpxt_ea_i15.csv"),
            root.join("data/fixings/frcpixt_fr_i15.csv"),
        );
        let inputs = Inputs::load(&dir, "2026-03-03", &fixings)
            .unwrap()
            .with_bonds(&dir, &fixings, &fr, true)
            .unwrap();
        let mut sim = inputs.session(Some(seed), true).unwrap().2;
        sim.run_until(SimTime::from_hms(9, 5, 0), false);
        sim
    }

    fn run(sim: &mut Sim<ReplaySource>, line: &str) -> Result<(), String> {
        sim.command(line.parse::<Command>().unwrap())
    }

    fn face(sim: &Sim<ReplaySource>, code: &str) -> i64 {
        let risk = sim.player_bond_risk();
        let p = risk.positions.iter().find(|p| p.code == code);
        p.map_or(0, |p| p.face_mm)
    }

    fn stop_out(sim: &mut Sim<ReplaySource>) {
        sim.limits.evaluate(&[0.0; 6], 0.0, -1e9);
        assert!(sim.limits().stopped_out());
    }

    /// OATEI36 and OATI36 both sell OAT36 when their breakeven is bought: two resting bids of
    /// the breakevens that each sell 130mm of it pass the face limit together.
    #[test]
    fn two_breakevens_on_one_comparator_count_together_against_the_face_limit() {
        let mut sim = open(42);
        let bid = |sim: &Sim<ReplaySource>, code: &str, mm: i64| {
            let s = sim.bond_screen(code).unwrap();
            assert_eq!(s.comparator, "OAT36");
            let px = Bp8(s.be_bid.unwrap().0.0 - BOND_TICK);
            // The smallest linker face that sells `mm` of OAT36 or more.
            let sells = |n: i64| comparator_mm(n, s.dv01_per_mm, s.comparator_dv01_per_mm);
            let mm = (1..).find(|&n| sells(n) >= mm).unwrap();
            assert!(mm < MAX_BOND_FACE_MM && sells(mm) < MAX_BOND_FACE_MM);
            format!("bid {}be {} {mm}", code.to_lowercase(), spread_px_text(px))
        };
        let first = bid(&sim, "OATEI36", 130);
        run(&mut sim, &first).unwrap();
        let second = bid(&sim, "OATI36", 130);
        let e = run(&mut sim, &second).unwrap_err();
        assert!(e.contains("OAT36") && e.contains("250mm"), "{e}");
    }

    /// Stopped out with 10mm long, a sale of 15mm would open a short.
    #[test]
    fn stopped_out_a_sale_cannot_go_through_flat() {
        let mut sim = open(42);
        run(&mut sim, "lift dbri33 10").unwrap();
        stop_out(&mut sim);
        assert_eq!(
            run(&mut sim, "hit dbri33 15").unwrap_err(),
            "stopped out: reduce-only"
        );
        assert_eq!(face(&sim, "DBRI33"), 10);
        run(&mut sim, "hit dbri33 10").unwrap();
        assert_eq!(face(&sim, "DBRI33"), 0);
    }

    /// Two resting sales of 10mm against 10mm long: the second would trade through flat.
    #[test]
    fn stopped_out_resting_sales_count_against_the_position() {
        let mut sim = open(42);
        run(&mut sim, "lift dbri33 10").unwrap();
        stop_out(&mut sim);
        let s = sim.bond_screen("DBRI33").unwrap();
        // Dearer than the dealers' offer (a lower yield): it rests.
        let px = Bp8(s.linker_offer.unwrap().0.0 - BOND_TICK);
        let line = format!("offer dbri33 {} 10", spread_px_text(px));
        run(&mut sim, &line).unwrap();
        assert_eq!(
            run(&mut sim, &line).unwrap_err(),
            "stopped out: reduce-only"
        );
    }

    /// Selling the breakeven against a long linker reduces the linker but buys its comparator,
    /// held flat: a new position, refused once stopped out.
    #[test]
    fn stopped_out_a_breakeven_cannot_open_its_comparator() {
        let mut sim = open(42);
        run(&mut sim, "lift dbri33 10").unwrap();
        stop_out(&mut sim);
        assert_eq!(
            run(&mut sim, "hit dbri33be 10").unwrap_err(),
            "stopped out: reduce-only"
        );
        assert_eq!(face(&sim, "DBR33"), 0);
    }

    /// A breakeven bought is unwound once stopped out: both legs reduce.
    #[test]
    fn stopped_out_a_breakeven_is_unwound() {
        let mut sim = open(42);
        run(&mut sim, "lift dbri33be 10").unwrap();
        stop_out(&mut sim);
        run(&mut sim, "hit dbri33be 10").unwrap();
        assert_eq!((face(&sim, "DBRI33"), face(&sim, "DBR33")), (0, 0));
    }

    /// Sizes of a breakeven on OATEI36 whose comparators, each rounded, do not add up to the
    /// comparator of their sum.
    fn uneven_pieces(sim: &Sim<ReplaySource>) -> (i64, i64) {
        let s = sim.bond_screen("OATEI36").unwrap();
        let sells = |n: i64| comparator_mm(n, s.dv01_per_mm, s.comparator_dv01_per_mm);
        let pairs = (1..=20).flat_map(|a| (1..=20).map(move |b| (a, b)));
        pairs
            .into_iter()
            .find(|&(a, b)| sells(a) + sells(b) != sells(a + b))
            .unwrap()
    }

    fn sells_oat36(sim: &Sim<ReplaySource>, mm: i64) -> i64 {
        let s = sim.bond_screen("OATEI36").unwrap();
        comparator_mm(mm, s.dv01_per_mm, s.comparator_dv01_per_mm)
    }

    /// The player's resting breakeven bid hit in two pieces sells the OAT36 its whole size
    /// rounds to, as the check reserved, not the sum of two roundings.
    #[test]
    fn a_resting_breakeven_filled_in_pieces_books_the_comparator_of_the_order() {
        let mut sim = open(42);
        let (a, b) = uneven_pieces(&sim);
        let s = sim.bond_screen("OATEI36").unwrap();
        let (bid, offer) = (s.be_bid.unwrap().0, s.be_offer.unwrap().0);
        assert!(offer.0 - bid.0 >= 2 * BOND_TICK);
        let px = Bp8(bid.0 + BOND_TICK);
        let line = format!("bid oatei36be {} {}", spread_px_text(px), a + b);
        run(&mut sim, &line).unwrap();
        let k = sim.player_screen("OATEI36").unwrap();
        for n in [a, b] {
            let d = sim.bonds.as_mut().unwrap();
            let pre = d.mid_bp8(k, BondBook::Linker);
            let book = d.book_of(k, BondBook::Breakeven);
            let fills = book.aggress(Party::Dealer(9), Side::Sell, n, px).unwrap();
            assert!(fills.iter().all(|f| f.passive == Party::Player));
            sim.record_bond_fills(k, BondBook::Breakeven, pre, &fills, false);
        }
        assert_eq!(face(&sim, "OATEI36"), a + b);
        assert_eq!(face(&sim, "OAT36"), -sells_oat36(&sim, a + b));
    }

    /// The player's lift that takes two offers sells the OAT36 its whole size rounds to.
    #[test]
    fn an_aggression_filled_in_pieces_books_the_comparator_of_the_order() {
        let mut sim = open(42);
        let (a, b) = uneven_pieces(&sim);
        let s = sim.bond_screen("OATEI36").unwrap();
        let (bid, offer) = (s.be_bid.unwrap().0, s.be_offer.unwrap().0);
        assert!(offer.0 - bid.0 >= 2 * BOND_TICK);
        let px = Bp8(offer.0 - BOND_TICK);
        let k = sim.player_screen("OATEI36").unwrap();
        for (who, n) in [(Party::Dealer(9), a), (Party::Dealer(8), b)] {
            sim.post_bond(who, k, BondBook::Breakeven, Side::Sell, px, n)
                .unwrap();
        }
        run(&mut sim, &format!("lift oatei36be {}", a + b)).unwrap();
        assert_eq!(face(&sim, "OATEI36"), a + b);
        assert_eq!(face(&sim, "OAT36"), -sells_oat36(&sim, a + b));
    }

    /// A French CPI flash 0.5 pp above its consensus moves the FR ZC curve by 70·0.5/τ bp and
    /// the EA one by β_FR^CPI = 0.194 of that: the FR–EA spread by 0.806·35/τ, 2.821 bp at 10y,
    /// 5.642 at 5y. OATI36 (FRCPIxT, 10.0y, coupon 0.1 %: its principal dominates) projects off
    /// the FR curve: its cash breakeven rises by about the 10y move more than OATEI36's (HICPxT,
    /// same comparator OAT36), which sees the EA move only, as the nominals do.
    #[test]
    fn a_fr_cpi_print_moves_the_oati_by_the_fr_ea_spread() {
        let mut sim = open(42);
        sim.refresh_bond_sheet();
        let be = |sim: &Sim<ReplaySource>, code: &str| {
            let sheet = &sim.bonds.as_ref().unwrap().sheet;
            sheet.get(code).unwrap().linker.as_ref().unwrap().breakeven * 1e4
        };
        let yield_bp = |sim: &Sim<ReplaySource>, code: &str| {
            sim.bonds
                .as_ref()
                .unwrap()
                .sheet
                .get(code)
                .unwrap()
                .annual_yield
                * 1e4
        };
        let before = (
            be(&sim, "OATI36"),
            be(&sim, "OATEI36"),
            yield_bp(&sim, "OAT36"),
        );
        let fr_cpi = MacroPrint {
            id: "FR_CPI".into(),
            kind: infl_core::PrintKind::FrCpiFlash,
            actual: 1.5,
            consensus: 1.0,
            prior: 1.0,
        };
        sim.bonds_after_a_print(&fr_cpi);
        sim.refresh_bond_sheet();
        let oati = be(&sim, "OATI36") - before.0;
        let oatei = be(&sim, "OATEI36") - before.1;
        let fr_ea = oati - oatei;
        assert!(
            (fr_ea - 2.821).abs() < 0.5,
            "OATI36 {oati:+.3} OATEI36 {oatei:+.3}"
        );
        // Nominals see what the EA move explains, nothing of the FR–EA spread: the same as for
        // an EA print of the same EA move (0.194·0.5 = 0.097 pp on the EA flash).
        let nominal = yield_bp(&sim, "OAT36") - before.2;
        let mut ea_only = open(42);
        ea_only.refresh_bond_sheet();
        let ea_print = MacroPrint {
            id: "IT".into(),
            kind: infl_core::PrintKind::HicpFinal,
            actual: 1.7 + 0.194 * 0.5,
            consensus: 1.7,
            prior: 1.7,
        };
        ea_only.bonds_after_a_print(&ea_print);
        ea_only.refresh_bond_sheet();
        let same = yield_bp(&ea_only, "OAT36") - before.2;
        assert!((nominal - same).abs() < 1e-9, "{nominal} vs {same}");
        let same_oatei = be(&ea_only, "OATEI36") - before.1;
        assert!((oatei - same_oatei).abs() < 1e-9, "{oatei} vs {same_oatei}");
    }

    /// A session whose FR CPI surprise reads nothing into the EA curve (β_FR^CPI = 0): its engine
    /// leaves the EA swaps where they are on a French CPI flash, so the sheet must too. OATEI36
    /// (HICPxT) and its comparator OAT36 do not move; OATI36 takes the whole FR jump, 70·0.5/10 =
    /// 3.5 bp at 10y, not the 0.806 of it the default β leaves (2.821).
    #[test]
    fn the_bond_sheet_reads_a_print_with_the_session_params() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let (dir, fixings, fr) = (
            root.join("scenarios"),
            root.join("data/fixings/hicpxt_ea_i15.csv"),
            root.join("data/fixings/frcpixt_fr_i15.csv"),
        );
        let scenario = Scenario::load(&dir.join("2026-03-03")).unwrap();
        let fx = FixingSeries::from_csv_str(&std::fs::read_to_string(&fixings).unwrap()).unwrap();
        let (market, _) = load_market(&dir, &scenario, &fixings, &fr)
            .unwrap()
            .unwrap();
        let mut params = MarketParams::default();
        params.macro_prints.beta_fr_cpi = 0.0;
        let mut sim = crate::build_session(&scenario, 42, &fx, params, true)
            .unwrap()
            .with_bonds(Some(market))
            .unwrap();
        sim.run_until(SimTime::from_hms(9, 5, 0), false);
        sim.refresh_bond_sheet();
        let be = |sim: &Sim<ReplaySource>, code: &str| {
            let sheet = &sim.bonds.as_ref().unwrap().sheet;
            sheet.get(code).unwrap().linker.as_ref().unwrap().breakeven * 1e4
        };
        let before = (be(&sim, "OATI36"), be(&sim, "OATEI36"));
        sim.bonds_after_a_print(&MacroPrint {
            id: "FR_CPI".into(),
            kind: infl_core::PrintKind::FrCpiFlash,
            actual: 1.5,
            consensus: 1.0,
            prior: 1.0,
        });
        sim.refresh_bond_sheet();
        let (oati, oatei) = (
            be(&sim, "OATI36") - before.0,
            be(&sim, "OATEI36") - before.1,
        );
        assert!(oatei.abs() < 1e-9, "OATEI36 moved {oatei:+.3}");
        assert!((oati - 3.5).abs() < 0.5, "OATI36 {oati:+.3}");
    }

    /// 27 Feb 2026: Eurostat's final January came out on the 25th, and the 1st of M+2 (when the
    /// FR swaps see an FR month, `known_by_m_plus_2`) is 1 March. The OATi sheet sees the FR
    /// fixings the FR swap curve sees: up to December 2025, not January.
    #[test]
    fn the_oati_sheet_sees_the_fr_fixings_of_the_fr_swaps() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let dir = root.join("scenarios");
        let fixings = root.join("data/fixings/hicpxt_ea_i15.csv");
        let fr = root.join("data/fixings/frcpixt_fr_i15.csv");
        let mut scenario = Scenario::load(&dir.join("2026-03-03")).unwrap();
        scenario.date = "2026-02-27".parse().unwrap();
        let (_, texts) = load_market(&dir, &scenario, &fixings, &fr)
            .unwrap()
            .unwrap();
        let all = FixingSeries::from_csv_str(&std::fs::read_to_string(&fr).unwrap()).unwrap();
        let text =
            |s: FixingSeries| -> String { s.iter().map(|(m, v)| format!("{m},{v}\n")).collect() };
        let swaps = all.known_by_m_plus_2(scenario.date);
        assert_eq!(swaps.last().unwrap().0.to_string(), "2025-12");
        assert_eq!(texts[2], text(swaps));
        // The euro-area table would have shown January.
        let table = all.known_as_of(scenario.date);
        assert_eq!(table.last().unwrap().0.to_string(), "2026-01");
    }
}
