//! Wording of the debrief tables.

use infl_sim::debrief::{FlowOutcome, RevealedFlow};

/// Whole EUR, signed, with thousands separators: `+12,345`.
pub fn eur(x: f64) -> String {
    if !x.is_finite() {
        return x.to_string();
    }
    let digits = format!("{:.0}", x.abs().round());
    if digits == "0" {
        return digits;
    }
    let mut out = String::from(if x < 0.0 { "-" } else { "+" });
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The "s" of `n` things.
pub fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// What a flow became.
pub fn outcome(o: &FlowOutcome) -> String {
    match o {
        FlowOutcome::RfqDone {
            winner, px, cover, ..
        } => {
            let cover = cover.map_or("no cover".into(), |c| format!("cover {c}"));
            format!("RFQ done {winner} {px}, {cover}")
        }
        FlowOutcome::RfqNoTrade { .. } => "RFQ no trade".into(),
        FlowOutcome::RfqCancelled { .. } => "RFQ cancelled at the print".into(),
        FlowOutcome::Spread {
            trade_ids,
            avg_px_bp,
        } => format!(
            "spread {} package{}, avg {avg_px_bp:.3} bp",
            trade_ids.len(),
            plural(trade_ids.len()),
        ),
        FlowOutcome::RfqOpen { .. } => "RFQ still open".into(),
        FlowOutcome::Idb {
            trade_ids,
            avg_px_bp,
        } => format!(
            "IDB {} trade{}, avg {avg_px_bp:.3} bp",
            trade_ids.len(),
            plural(trade_ids.len()),
        ),
        FlowOutcome::Auction {
            filled_mm,
            px: Some(px),
            ..
        } => format!("auction {filled_mm}mm at {px}"),
        FlowOutcome::Auction { px: None, .. } => "auction, no trade".into(),
        FlowOutcome::Nothing => "no liquidity".into(),
    }
}

/// What the agent wanted to do, if it left any flow.
pub fn order(f: &RevealedFlow) -> String {
    f.order
        .map_or("-".into(), |(what, side, mm)| format!("{side} {mm} {what}"))
}

/// The player's part in a flow: the quote, or why there is none.
pub fn player(f: &RevealedFlow) -> String {
    match f.player_quote {
        Some(px) => px.to_string(),
        None if f.player_withdrawn => "quote withdrawn".into(),
        // The print left no time to quote.
        None if f.player_asked && matches!(f.outcome, FlowOutcome::RfqCancelled { .. }) => {
            "asked".into()
        }
        None if f.player_asked => "asked, no quote".into(),
        None => "-".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Bp8, Party, SimTime};

    #[test]
    fn eur_groups_thousands_and_rounds() {
        for (x, want) in [
            (0.0, "0"),
            (-0.4, "0"),
            (0.5, "+1"),
            (-999.0, "-999"),
            (1_000.0, "+1,000"),
            (-12_345.6, "-12,346"),
            (1_234_567.0, "+1,234,567"),
            (f64::NAN, "NaN"),
        ] {
            assert_eq!(eur(x), want);
        }
    }

    #[test]
    fn outcomes_read_like_the_desk() {
        let done = |winner, cover| FlowOutcome::RfqDone {
            rfq_id: 1,
            winner,
            px: Bp8(1962),
            cover,
        };
        assert_eq!(
            outcome(&done(Party::Player, Some(Bp8(1960)))),
            "RFQ done YOU 245.250, cover 245.000"
        );
        assert_eq!(
            outcome(&done(Party::Dealer(1), None)),
            "RFQ done DLR1 245.250, no cover"
        );
        assert_eq!(
            outcome(&FlowOutcome::RfqNoTrade { rfq_id: 1 }),
            "RFQ no trade"
        );
        assert_eq!(
            outcome(&FlowOutcome::RfqCancelled { rfq_id: 1 }),
            "RFQ cancelled at the print"
        );
        let spread = |trade_ids| FlowOutcome::Spread {
            trade_ids,
            avg_px_bp: -15.3,
        };
        assert_eq!(
            outcome(&spread(vec![1, 2])),
            "spread 2 packages, avg -15.300 bp"
        );
        assert_eq!(
            outcome(&spread(vec![1])),
            "spread 1 package, avg -15.300 bp"
        );
        assert_eq!(
            outcome(&FlowOutcome::RfqOpen { rfq_id: 1 }),
            "RFQ still open"
        );
        assert_eq!(
            outcome(&FlowOutcome::Idb {
                trade_ids: vec![1, 2],
                avg_px_bp: 209.25,
            }),
            "IDB 2 trades, avg 209.250 bp"
        );
        let auction = |filled_mm, px| FlowOutcome::Auction {
            trade_ids: vec![],
            filled_mm,
            px,
        };
        assert_eq!(
            outcome(&auction(35, Some(Bp8(1962)))),
            "auction 35mm at 245.250"
        );
        assert_eq!(outcome(&auction(0, None)), "auction, no trade");
        assert_eq!(outcome(&FlowOutcome::Nothing), "no liquidity");
    }

    #[test]
    fn the_player_was_not_asked_passed_or_quoted() {
        let mut f = RevealedFlow {
            seq: 0,
            t: SimTime(0),
            agent: Party::Client(1),
            archetype: "RV fund".into(),
            informed: false,
            reason: String::new(),
            order: None,
            player_asked: false,
            player_quote: None,
            player_withdrawn: false,
            outcome: FlowOutcome::Nothing,
        };
        assert_eq!(player(&f), "-");
        f.player_asked = true;
        assert_eq!(player(&f), "asked, no quote");
        f.player_quote = Some(Bp8(1962));
        assert_eq!(player(&f), "245.250");
        // A print or the stop-out withdrew it: the player did quote.
        f.player_quote = None;
        f.player_withdrawn = true;
        assert_eq!(player(&f), "quote withdrawn");
        // A print left no time to quote.
        f.player_withdrawn = false;
        f.outcome = FlowOutcome::RfqCancelled { rfq_id: 1 };
        assert_eq!(player(&f), "asked");
    }
}
