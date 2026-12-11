//! Market microstructure placeholders (PLAN.md Q1, Q2): to calibrate with desk input.

/// Typical IDB bid/offer width in bp by tenor (years).
pub fn idb_width_bp(years: u32) -> f64 {
    match years {
        0..=1 => 2.0,
        2..=4 => 1.5,
        5 => 1.0,
        6..=7 => 1.25,
        8..=10 => 1.0,
        11..=15 => 1.5,
        16..=20 => 2.0,
        21..=25 => 2.5,
        _ => 2.0,
    }
}

/// A dealer leaves a resting IDB price alone until its target moves at least this many
/// eighths away (placeholder, reference/assumptions.md). Without it every drift across a tick
/// boundary re-posts, so the screen (and the broker) moves constantly even when the market
/// is calm; with it, screen activity follows market conditions.
pub const REQUOTE_TOLERANCE_EIGHTHS: i64 = 2;

/// Typical IDB clip in EUR mm by tenor.
pub fn idb_clip_mm(years: u32) -> i64 {
    if years <= 12 { 25 } else { 10 }
}

/// Half-width a dealer charges a client on an RFQ: tighter than screen for small tickets,
/// wider for large ones.
pub fn rfq_half_bp(years: u32, size_mm: i64) -> f64 {
    idb_width_bp(years) / 2.0 * (0.6 + 0.4 * size_mm as f64 / 50.0)
}

/// Skew of a dealer's prices, bp per EUR/bp of its inventory in the tenor: 2 bp per 100k,
/// about what 0.02 bp per mm was worth in the 10y (920 EUR/bp per mm).
pub const SKEW_BP_PER_DV01: f64 = 2.0e-5;
/// A dealer does not quote a client RFQ that could take its inventory in the tenor beyond
/// this, EUR/bp (placeholder, reference/assumptions.md): a 100mm 30y ticket, 243k, fits from flat.
pub const RFQ_CAP_DV01: f64 = 300_000.0;
/// A dealer hedges on the IDB above this inventory in a tenor, EUR/bp (75mm of 10y).
pub const HEDGE_THRESHOLD_DV01: f64 = 70_000.0;
/// Hedging clip, EUR/bp (design review).
pub const HEDGE_CLIP_DV01: f64 = 25_000.0;
/// Time between two hedges of one dealer in one tenor (design review).
pub const HEDGE_EVERY_MS: i64 = 10 * 60_000;

/// Flow hedging, the rule of a named bank's dealer instead of the three above (D,
/// reference/assumptions.md): once a client dealt with it in a tenor, it keeps this share of its
/// bucket limit there, its neighbours' risk netted by the tenor kernel of the flow impact, and
/// lays off the rest; it starts once that rest is a hedging clip or more. A flow desk warehouses
/// some and lays off the bulk. With 10 % (and no netting nor clip) the five banks traded up to
/// 194 times a day between themselves, against the 100 of `market_sanity.rs`.
pub const FLOW_KEEP_SHARE: f64 = 0.3;
/// It starts this long after the client, seconds: long enough for the client's own impact (5 min
/// decay) to fade and for other clients to offset part of it, at a time nobody can count on.
pub const FLOW_WAIT_S: std::ops::RangeInclusive<i64> = 600..=1200;
pub const FLOW_EVERY_S: std::ops::RangeInclusive<i64> = 30..=90;
/// It crosses a half-width through its own view, the touch of a dealer that holds nothing; beyond
/// its bucket limit, up to (1 + this x aggressiveness) half-widths, to get back under it. Paying
/// through as a rule only passes the risk from bank to bank: the whole street holds the same.
pub const FLOW_PAY: f64 = 2.0;
/// A flow hedge is a whole number of hedging clips, at most this many; what is left below one
/// waits for more (fewer, bigger trades: a long-end clip used to be filled by 6mm orders).
pub const FLOW_CLIPS: i64 = 2;

/// Hedging clip in EUR mm, to the nearest 5mm (at least 5).
pub fn hedge_clip_mm(pv01: f64) -> i64 {
    ((HEDGE_CLIP_DV01 / pv01 / 5.0).round() as i64).max(1) * 5
}

/// EA flash prints: a dealer pulls its quotes this long before (design review). Every print has
/// its own, by importance: `infl_core::Window`; these are those of importance 3.
pub const PRINT_PULL_MS: i64 = infl_core::Window::FLASH.pull_ms;
/// Prints: it comes back this long after, seconds (design review).
pub const PRINT_BACK_S: std::ops::RangeInclusive<i64> =
    infl_core::Window::FLASH.back_s.0..=infl_core::Window::FLASH.back_s.1;
/// Prints: it quotes normally again this long after.
pub const PRINT_NORMAL_MS: i64 = infl_core::Window::FLASH.wide_ms;
/// Prints: width and size of its quotes until then, as a multiple and a divisor.
pub const PRINT_WIDTH: f64 = 2.0;
pub const PRINT_SIZE_DIVISOR: i64 = 2;

/// Spreads: width of a dealer's quotes, as a multiple of the widths of the legs (default
/// awaiting the desk).
pub const SPREAD_WIDTH: f64 = 0.6;
/// Spreads: a dealer takes a price richer than its legs this long after it first sees it,
/// seconds (default awaiting the desk).
pub const SPREAD_TAKE_S: std::ops::RangeInclusive<i64> = 2..=10;

/// Typical bid/offer width of a spread in bp, by the tenors of its legs (years).
pub fn spread_width_bp(short: u32, long: u32) -> f64 {
    SPREAD_WIDTH * (idb_width_bp(short) + idb_width_bp(long))
}

/// Typical clip of a spread, EUR mm of its long leg: 20, 10 beyond 12y (default awaiting the
/// desk). At 25 the three clips on the 5s10s screen move it by 0.65 bp, more than the half-width
/// of 0.6 they cost: sweeping it and back paid on some days.
pub fn spread_clip_mm(long: u32) -> i64 {
    if long <= 12 { 20 } else { 10 }
}

/// Flies: width of a dealer's quotes, as a multiple of the widths of the legs, the belly counted
/// twice (default awaiting the desk): about half of what crossing the two spreads costs.
pub const FLY_WIDTH: f64 = 0.3;

/// Typical bid/offer width of a fly in bp, by the tenors of its legs (years).
pub fn fly_width_bp(short: u32, belly: u32, long: u32) -> f64 {
    FLY_WIDTH * (idb_width_bp(short) + 2.0 * idb_width_bp(belly) + idb_width_bp(long))
}

/// Typical clip of a fly, EUR mm of its belly: 20, 10 beyond 12y (default awaiting the desk).
pub fn fly_clip_mm(belly: u32) -> i64 {
    if belly <= 12 { 20 } else { 10 }
}

/// Auctions: a dealer posts interest when its inventory is above this, EUR mm.
pub const AUCTION_THRESHOLD_MM: i64 = 20;
/// Auctions: largest interest a dealer posts, EUR mm.
pub const AUCTION_MAX_MM: i64 = 50;
/// Auctions: a dealer posts its first interest this long after the opening, seconds.
pub const AUCTION_POST_DELAY_S: std::ops::RangeInclusive<i64> = 5..=90;
/// Auctions: a dealer waits this long before posting again on an instrument.
pub const AUCTION_REPOST_MS: i64 = 20_000;
/// Auctions: probability per second that a dealer without interest tests a flash (once per
/// instrument and session).
pub const AUCTION_TEST_PROB_PER_S: f64 = 0.003;
/// Auctions: probability per second that a dealer notices that the market has left the
/// frozen mid by more than half the IDB width, against its interest, and pulls it.
pub const AUCTION_WITHDRAW_PROB_PER_S: f64 = 0.25;
/// Auctions: a dealer trades at a frozen mid up to this many IDB half-widths through its own
/// view.
pub const AUCTION_THROUGH: f64 = 1.0;
/// Auctions: time constant of the slow view a dealer also judges a frozen mid against, so that
/// a run-up of the last minute does not carry its own yardstick with it, ms (placeholder).
pub const AUCTION_SLOW_VIEW_MS: i64 = 60_000;
/// Auctions: size of a test, EUR mm.
pub const AUCTION_TEST_MM: i64 = 10;
/// Auctions: a test is pulled after this long, seconds.
pub const AUCTION_TEST_S: std::ops::RangeInclusive<i64> = 3..=8;
/// Auctions: skew of a tester's IDB quotes towards the side it learnt, bp.
pub const AUCTION_LESSON_BP: f64 = 0.25;
/// Auctions: how long that skew lasts.
pub const AUCTION_LESSON_MS: i64 = 180_000;

/// Platforms: probability that a dealer joins when it has an interest to post there, and that
/// it does when it has none, by kind (D, reference/assumptions.md).
pub const PLATFORM_JOIN_NEED: f64 = 0.95;
pub const PLATFORM_CURIOUS_FLASH: f64 = 0.3;
pub const PLATFORM_CURIOUS_DARK: f64 = 0.1;
/// Axes: a dealer looks into one this long after it first sees it, seconds (D).
pub const AXE_ANSWER_S: std::ops::RangeInclusive<i64> = 5..=60;

/// Brokers: a price starts a check from this size, EUR mm: the standard clip of its tenor
/// (placeholder, reference/assumptions.md). A smaller one is opened at once, unchecked: shown and
/// tradable like any price, but it never asks or kills a resting order, even when it improves
/// its side of the screen.
pub fn check_min_mm(years: u32) -> i64 {
    idb_clip_mm(years)
}

/// Brokers: prices a dealer gives by voice per hour when nothing happens and it holds nothing,
/// before those that would not be inside the screen. All the magnitudes below are placeholders
/// (reference/assumptions.md).
pub const VOICE_CALLS_PER_HOUR: f64 = 6.0;
/// Brokers: the recent move is measured from an average of this time constant, in half-widths
/// of the screen; each adds as many calls again, up to the maximum.
pub const VOICE_MOVE_MS: i64 = 5 * 60_000;
pub const VOICE_MAX_MOVE: f64 = 4.0;
/// Brokers: each time it holds this in a tenor adds as many calls again, up to the maximum,
/// EUR/bp.
pub const VOICE_INVENTORY_DV01: f64 = HEDGE_THRESHOLD_DV01;
pub const VOICE_MAX_INVENTORY: f64 = 2.0;
/// Brokers: below this in a tenor it shows either side, above it the one that cuts it, EUR/bp.
pub const VOICE_FLAT_DV01: f64 = 10_000.0;
/// Brokers: what it asks for, against its view, to add to its risk, in half-widths.
pub const VOICE_MIN_EDGE: f64 = 0.25;
/// Brokers: a price opened stays on the screen this long at most.
pub const VOICE_HOLD_MS: i64 = 60_000;
/// Brokers: a dealer hears a check of a fresh order with the largest probability, of an old one
/// with the smallest, with this time constant; a price that is worth dealing adds the boost.
pub const VOICE_ANSWER_MAX: f64 = 0.95;
pub const VOICE_ANSWER_MIN: f64 = 0.6;
pub const VOICE_STALE_MS: i64 = 20 * 60_000;
pub const VOICE_EDGE_BOOST: f64 = 0.15;
/// Brokers: and answers this long after, seconds.
pub const VOICE_ANSWER_S: std::ops::RangeInclusive<i64> = 2..=8;
/// Brokers: it answers a repeat this long after, seconds.
pub const VOICE_REPLY_S: std::ops::RangeInclusive<i64> = 1..=5;
/// Brokers: and spins, when that would not cut its risk, with this probability.
pub const VOICE_SPIN_PROB: f64 = 0.3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_fly_widths_and_clips() {
        // 2s5s10s: 0.3 × (1.5 + 2 × 1.0 + 1.0) = 1.35 bp; 5s10s30s: 0.3 × (1.0 + 2 × 1.0 + 2.0)
        // = 1.5 bp; 10s15s30s: 0.3 × (1.0 + 2 × 1.5 + 2.0) = 1.8 bp.
        for (legs, bp) in [((2, 5, 10), 1.35), ((5, 10, 30), 1.5), ((10, 15, 30), 1.8)] {
            let got = fly_width_bp(legs.0, legs.1, legs.2);
            assert!((got - bp).abs() < 1e-12, "{legs:?}: {got}");
        }
        assert_eq!([5, 10, 12, 15, 20].map(fly_clip_mm), [20, 20, 20, 10, 10]);
    }

    #[test]
    fn golden_spread_widths_and_clips() {
        // 0.6 × (1.5 + 1.0), (1.5 + 1.0), (1.0 + 1.0), (1.0 + 2.0).
        let widths = [(2, 5, 1.5), (2, 10, 1.5), (5, 10, 1.2), (10, 30, 1.8)];
        for (short, long, bp) in widths {
            let got = spread_width_bp(short, long);
            assert!((got - bp).abs() < 1e-12, "{short}s{long}s: {got}");
        }
        assert_eq!(
            [5, 10, 12, 15, 30].map(spread_clip_mm),
            [20, 20, 20, 10, 10]
        );
    }

    #[test]
    fn golden_hedge_clip() {
        // 25k EUR/bp: 1y 25,000/98 = 255mm, 10y 25,000/920 = 27 → 25mm, 30y 10.3 → 10mm.
        assert_eq!(
            [98.0, 920.0, 2_434.0, 25_000.0].map(hedge_clip_mm),
            [255, 25, 10, 5]
        );
    }
}
