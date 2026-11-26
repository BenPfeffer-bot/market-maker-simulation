//! The second of a print: the RFQs open then are cancelled, one asked after it is not.

use infl_core::{
    Event, EventRecord, Instrument, MacroPrint, Party, PrintKind, Side, SimTime, Tenor,
};
use infl_sim::debrief::{FlowOutcome, reveal};

fn asked(rfq_id: u64) -> [Event; 2] {
    let client = Party::Client(5);
    [
        Event::AgentIntent {
            agent: client,
            archetype: "macro HF".into(),
            informed: false,
            text: "chasing the print".into(),
        },
        Event::RfqIn {
            rfq_id,
            client,
            instr: Instrument::HicpZc(Tenor::years(2).unwrap()),
            client_side: Side::Buy,
            size_mm: 25,
            deadline: SimTime::from_hms(11, 0, 20),
            panel: vec![Party::Dealer(1)],
        },
    ]
}

/// The dealers are away at the print: they pass on it at once, so it ends in its second.
#[test]
fn an_rfq_asked_in_the_second_of_a_print_is_not_cancelled_by_it() {
    let (before, print) = (SimTime::from_hms(10, 59, 50), SimTime::from_hms(11, 0, 0));
    let release = Event::MacroRelease(MacroPrint {
        id: "flash".into(),
        kind: PrintKind::HicpFlashHeadline,
        actual: 1.9,
        consensus: 1.7,
        prior: 1.7,
    });
    let mut events: Vec<(SimTime, Event)> = Vec::new();
    events.extend(asked(1).map(|e| (before, e)));
    events.push((print, release));
    events.push((print, Event::RfqNoTrade { rfq_id: 1 }));
    events.extend(asked(2).map(|e| (print, e)));
    let pass = Event::RfqPass {
        rfq_id: 2,
        by: Party::Dealer(1),
    };
    events.push((print, pass));
    events.push((print, Event::RfqNoTrade { rfq_id: 2 }));
    let events: Vec<EventRecord> = events
        .into_iter()
        .enumerate()
        .map(|(k, (t, event))| EventRecord {
            seq: k as u64,
            t,
            event,
        })
        .collect();
    let outcomes: Vec<FlowOutcome> = reveal(&events).into_iter().map(|f| f.outcome).collect();
    assert_eq!(
        outcomes,
        [
            FlowOutcome::RfqCancelled { rfq_id: 1 },
            FlowOutcome::RfqNoTrade { rfq_id: 2 },
        ]
    );
}
