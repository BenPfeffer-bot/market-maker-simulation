//! What the book would be worth if it had to be closed now.

use infl_core::{Instrument, Side};

use crate::Book;

/// PnL in EUR if every open position were closed at once: on the opposite touch of the
/// others' prices, less what closing the whole book would move the market by, felt across
/// tenors and before any decay. Everything it reads is public, but for the parameters of the
/// impact.
///
/// `mark_bp` gives the mark of the official PnL, `touch_bp(instr, side)` the best price of the
/// others on `side` and `impact_bp(from, onto, q)` the impact in bp on `onto` of a signed flow
/// of q EUR/bp (+ = paid) in `from`, at once.
pub fn exit_pnl(
    book: &Book,
    mark_bp: impl Fn(Instrument) -> f64,
    touch_bp: impl Fn(Instrument, Side) -> f64,
    impact_bp: impl Fn(Instrument, Instrument, f64) -> f64,
) -> f64 {
    let open: Vec<(Instrument, f64)> = book
        .positions()
        .into_iter()
        .map(|(i, _)| (i, book.dv01(i)))
        .collect();
    let cost: f64 = open
        .iter()
        .map(|&(i, dv01)| {
            let touch = touch_bp(i, if dv01 > 0.0 { Side::Buy } else { Side::Sell });
            let impact: f64 = open.iter().map(|&(j, q)| impact_bp(j, i, -q)).sum();
            dv01 * (mark_bp(i) - touch - impact)
        })
        .sum();
    book.pnl(mark_bp) - cost
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pv01Table, TradeRecord, TradeRole, TradeVenue};
    use infl_core::{Bp8, Party, SimTime, Tenor};

    fn instr(n: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(n).unwrap())
    }

    /// `(tenor, side, px in bp8 ticks, mm)` with 600 EUR/bp per mm of 7y and 900 of 10y.
    fn book(trades: &[(u32, Side, i64, i64)]) -> Book {
        let pv01 = [(instr(7).tenor(), 600.0), (instr(10).tenor(), 900.0)];
        let mut b = Book::new(Pv01Table::from_map(pv01.into_iter().collect()));
        for (n, side, px, size_mm) in trades {
            b.add_trade(TradeRecord {
                t: SimTime(0),
                instr: instr(*n),
                side: *side,
                px: Bp8(*px),
                size_mm: *size_mm,
                counterparty: Party::Dealer(1),
                venue: TradeVenue::Idb(1),
                role: TradeRole::IdbAggressive,
                mid_bp: 245.0,
                fair_bp: 245.0,
                mid_is_fair: false,
                order_seq: 0,
                impact_dv01: 0.0,
            });
        }
        b
    }

    /// 7y 249.5 - 250.5, 10y 244.5 - 245.5; 0.5 bp per 90k EUR/bp, 60% of it on the other
    /// tenor.
    fn exit(b: &Book) -> f64 {
        let mark = |i: Instrument| if i == instr(7) { 250.0 } else { 245.0 };
        exit_pnl(
            b,
            mark,
            |i, side| mark(i) - side.sign() as f64 * 0.5,
            |from, onto, q| if from == onto { 1.0 } else { 0.6 } * 0.5 * q / 90_000.0,
        )
    }

    #[test]
    fn golden_exit_of_two_tenors() {
        // Long 25mm of 7y (15,000 EUR/bp) at 249.0, short 50mm of 10y (45,000) at 245.25.
        // PnL at mid: 15,000·1 + 45,000·0.25 = 26,250.
        // Closing sells 15,000 of 7y and buys 45,000 of 10y: 7y −0.08333 + 0.6·0.25 =
        // +0.06667 bp, 10y +0.25 − 0.6·0.08333 = +0.2 bp.
        // 7y sold at 249.5 + 0.06667: 15,000·(−0.5 + 0.06667) = −6,500.
        // 10y bought at 245.5 + 0.2: −45,000·(0.5 + 0.2) = −31,500.
        let b = book(&[(7, Side::Buy, 1992, 25), (10, Side::Sell, 1962, 50)]);
        let got = exit(&b);
        assert!((got + 11_750.0).abs() < 1e-6, "{got}");
        // Long both: the two sales weigh on each other. Closing: 7y −0.08333 − 0.15 =
        // −0.23333, 10y −0.25 − 0.05 = −0.3; 15,000·(1 − 0.5 − 0.23333) = 4,000 and
        // 45,000·(−0.25 − 0.5 − 0.3) = −47,250.
        let b = book(&[(7, Side::Buy, 1992, 25), (10, Side::Buy, 1962, 50)]);
        let got = exit(&b);
        assert!((got + 43_250.0).abs() < 1e-6, "{got}");
    }

    #[test]
    fn a_flat_book_exits_at_its_pnl() {
        // Bought and sold 25mm: (245.25 − 244.875)·22,500 = 8,437.5, nothing to close.
        let mut trades = vec![(10, Side::Buy, 1959, 25), (10, Side::Sell, 1962, 25)];
        let b = book(&trades);
        let mark = b.pnl(|_| 245.0);
        assert!((mark - 8_437.5).abs() < 1e-9 && (exit(&b) - mark).abs() < f64::MIN_POSITIVE);
        // A flat tenor next to an open one changes nothing either.
        trades.push((7, Side::Buy, 2000, 25));
        let with = exit(&book(&trades)) - mark;
        let alone = exit(&book(&trades[2..]));
        assert!((with - alone).abs() < 1e-9 && alone < 0.0);
    }
}
