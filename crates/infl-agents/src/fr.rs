//! How a dealer quotes the FRCPI lines of the broker screen (M8, header flag `frcpi`): FR ZC
//! outrights and the FR–EA spread. A pure rule; the sim keeps the orders, the inventories and
//! the view (`infl-sim/src/frcpi.rs`).
//!
//! The dealer quotes two ways around its view, skewed by its inventory on the line, in a clip,
//! and stops adding to an inventory beyond a cap. Around a print it is out, then wide and small,
//! with the outright dealers' timings. Every number below is a placeholder awaiting the desk
//! (`reference/assumptions.md`).

use infl_core::rng::stream_seed;
use infl_core::{Bp8, Instrument, Party, SimTime, Window};
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};

use crate::params::{PRINT_SIZE_DIVISOR, PRINT_WIDTH, SKEW_BP_PER_DV01, idb_width_bp};
use crate::{ceil_tick, floor_tick};

/// FR ZC width as a multiple of the EA ZC width of the tenor: the FR market is thinner.
pub const FR_ZC_WIDTH: f64 = 1.5;
/// FR–EA width as a multiple of the EA ZC width: the legs hedge each other.
pub const FR_EA_WIDTH: f64 = 0.75;
/// Clip of every FR line, EUR mm.
pub const FR_CLIP_MM: i64 = 10;
/// A dealer does not add to an inventory on a line beyond this, EUR mm.
pub const FR_CAP_MM: i64 = 50;
/// A side that traded is refilled no sooner than this.
pub const FR_REFILL_MS: i64 = 10_000;
/// Standard deviation of a dealer's own view of a line around the fair, bp, drawn once.
pub const FR_VIEW_NOISE_BP: f64 = 0.1;

/// A dealer's own view of each of `n` FR lines around the fair, bp: drawn once at the start of
/// the session from its stream `frcpi/<party>`, which nothing else draws from.
pub fn fr_view_offsets(seed: u64, who: Party, n: usize) -> Vec<f64> {
    let mut rng = ChaCha8Rng::seed_from_u64(stream_seed(seed, &format!("frcpi/{who}")));
    (0..n)
        .map(|_| {
            let z: f64 = StandardNormal.sample(&mut rng);
            FR_VIEW_NOISE_BP * z
        })
        .collect()
}

/// Where a dealer stands with respect to the prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrPhase {
    Normal,
    /// Out: from the pull of a print's window to the latest return of the outright dealers.
    Pulled,
    /// Back, twice as wide and half the size, until the window's wide time after.
    Wide,
}

/// The phase at `t` given the scheduled prints and their windows.
pub fn fr_phase(t: SimTime, prints: &[(SimTime, Window)]) -> FrPhase {
    let mut phase = FrPhase::Normal;
    for (p, w) in prints {
        let since = t.0 - p.0;
        let back = w.back_s.1 * SimTime::SECOND;
        if (-w.pull_ms..back).contains(&since) {
            return FrPhase::Pulled;
        }
        if (back..w.wide_ms).contains(&since) {
            phase = FrPhase::Wide;
        }
    }
    phase
}

/// A two-way, either side possibly missing: (price, EUR mm).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrQuote {
    pub bid: Option<(Bp8, i64)>,
    pub offer: Option<(Bp8, i64)>,
}

/// The quote of a dealer on an FR line: around `view_bp`, skewed by `inventory_mm` held on the
/// line (+ = long, PV01 of `pv01_per_mm` EUR/bp per mm). A side is quoted only if, with the
/// sizes it has open (bid, offered) on the other lines of the tenor, it stays within the cap.
pub fn fr_quote(
    instr: Instrument,
    view_bp: f64,
    inventory_mm: i64,
    pv01_per_mm: f64,
    open_mm: (i64, i64),
    phase: FrPhase,
) -> FrQuote {
    let none = FrQuote {
        bid: None,
        offer: None,
    };
    let mult = match instr {
        Instrument::FrZc(_) => FR_ZC_WIDTH,
        Instrument::FrEa(_) => FR_EA_WIDTH,
        Instrument::HicpZc(_) | Instrument::Bond(_) => return none,
    };
    let (wide, size) = match phase {
        FrPhase::Pulled => return none,
        FrPhase::Normal => (1.0, FR_CLIP_MM),
        FrPhase::Wide => (PRINT_WIDTH, FR_CLIP_MM / PRINT_SIZE_DIVISOR),
    };
    let half = mult * wide * idb_width_bp(instr.tenor().n_years()) / 2.0;
    let centre = view_bp - SKEW_BP_PER_DV01 * inventory_mm as f64 * pv01_per_mm;
    FrQuote {
        bid: (inventory_mm + open_mm.0 + size <= FR_CAP_MM)
            .then(|| (floor_tick(centre - half), size)),
        offer: (inventory_mm - open_mm.1 - size >= -FR_CAP_MM)
            .then(|| (ceil_tick(centre + half), size)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Party, Tenor};

    #[test]
    fn a_dealers_views_are_its_own_and_reproducible() {
        let a = fr_view_offsets(42, Party::Dealer(1), 12);
        assert_eq!(a, fr_view_offsets(42, Party::Dealer(1), 12));
        assert_ne!(a, fr_view_offsets(42, Party::Dealer(2), 12));
        assert_ne!(a, fr_view_offsets(43, Party::Dealer(1), 12));
        // 12 draws of N(0, 0.1): all within 4 sd.
        assert!(a.iter().all(|x| x.abs() < 4.0 * FR_VIEW_NOISE_BP), "{a:?}");
        assert!(a.iter().any(|x| x.abs() > 1e-6));
    }

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    #[test]
    fn golden_fr_zc_quote() {
        // 10y: EA width 1.0 bp, FR 1.5 bp. View 177.0, flat: 176.25 / 177.75, 10mm.
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            0,
            880.0,
            (0, 0),
            FrPhase::Normal,
        );
        assert_eq!(q.bid, Some((Bp8(1410), 10)));
        assert_eq!(q.offer, Some((Bp8(1422), 10)));
        // Long 20mm at 880 EUR/bp: skew 2e-5 · 17,600 = 0.352 bp, centre 176.648:
        // bid floor(175.898 · 8 = 1407.18) = 1407, offer ceil(177.398 · 8 = 1419.18) = 1420.
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            20,
            880.0,
            (0, 0),
            FrPhase::Normal,
        );
        assert_eq!(q.bid, Some((Bp8(1407), 10)));
        assert_eq!(q.offer, Some((Bp8(1420), 10)));
    }

    #[test]
    fn golden_fr_ea_quote() {
        // 10y: 0.75 · 1.0 bp around −32.0: −32.375 / −31.625.
        let q = fr_quote(
            Instrument::FrEa(ty(10)),
            -32.0,
            0,
            880.0,
            (0, 0),
            FrPhase::Normal,
        );
        assert_eq!(q.bid, Some((Bp8(-259), 10)));
        assert_eq!(q.offer, Some((Bp8(-253), 10)));
    }

    #[test]
    fn a_dealer_stops_adding_beyond_its_cap() {
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            45,
            880.0,
            (0, 0),
            FrPhase::Normal,
        );
        assert!(q.bid.is_none() && q.offer.is_some());
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            -40,
            880.0,
            (0, 0),
            FrPhase::Normal,
        );
        assert!(q.bid.is_some() && q.offer.is_some());
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            -41,
            880.0,
            (0, 0),
            FrPhase::Normal,
        );
        assert!(q.offer.is_none());
        // 40mm long with 10mm bid on the other line: no room for a second bid.
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            40,
            880.0,
            (10, 0),
            FrPhase::Normal,
        );
        assert!(q.bid.is_none() && q.offer.is_some());
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            -40,
            880.0,
            (0, 10),
            FrPhase::Normal,
        );
        assert!(q.bid.is_some() && q.offer.is_none());
    }

    #[test]
    fn golden_around_a_print() {
        let print = SimTime::from_hms(11, 0, 0);
        let at = |h, m, s| fr_phase(SimTime::from_hms(h, m, s), &[(print, Window::FLASH)]);
        assert_eq!(at(10, 58, 59), FrPhase::Normal);
        assert_eq!(at(10, 59, 0), FrPhase::Pulled);
        assert_eq!(at(11, 0, 59), FrPhase::Pulled);
        assert_eq!(at(11, 1, 0), FrPhase::Wide);
        assert_eq!(at(11, 4, 59), FrPhase::Wide);
        assert_eq!(at(11, 5, 0), FrPhase::Normal);
        // Wide: 3 bp around 177.0 in 5mm; out: nothing.
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            0,
            880.0,
            (0, 0),
            FrPhase::Wide,
        );
        assert_eq!(q.bid, Some((Bp8(1404), 5)));
        assert_eq!(q.offer, Some((Bp8(1428), 5)));
        let q = fr_quote(
            Instrument::FrZc(ty(10)),
            177.0,
            0,
            880.0,
            (0, 0),
            FrPhase::Pulled,
        );
        assert!(q.bid.is_none() && q.offer.is_none());
    }
}
