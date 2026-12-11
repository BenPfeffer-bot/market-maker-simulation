//! What the player may read of the events of the platforms and of the board: the only place
//! that turns them into text, for the terminal and the desk.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Event, Party, PlatformLine, Side, side_word};

/// A line for the player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TapeLine {
    pub text: String,
    /// About what the player did or is asked.
    pub mine: bool,
}

/// Reads the events in order.
#[derive(Clone, Debug, Default)]
pub struct PlatformTape {
    names: BTreeMap<u64, String>,
    joined: BTreeSet<u64>,
    /// The player's interests: platform and line.
    interests: BTreeMap<u64, (u64, PlatformLine)>,
    /// The player's axes.
    axes: BTreeSet<u64>,
    enquiries: BTreeSet<u64>,
    /// How the desk names a line when it is not its journal name: a bond by its code.
    line_names: BTreeMap<PlatformLine, String>,
}

impl PlatformTape {
    /// A tape that names these lines so.
    pub fn naming(line_names: BTreeMap<PlatformLine, String>) -> Self {
        Self {
            line_names,
            ..Self::default()
        }
    }

    fn line_name(&self, line: PlatformLine) -> String {
        self.line_names
            .get(&line)
            .cloned()
            .unwrap_or_else(|| line.to_string())
    }

    /// The line of an event, if the player may see it.
    pub fn read(&mut self, e: &Event) -> Option<TapeLine> {
        let me = Party::Player;
        let (text, mine) = match e {
            Event::PlatformInvite {
                platform_id: id,
                name,
                kind,
                broker,
                opens_at,
                closes_at,
            } => {
                self.names.insert(*id, name.clone());
                let what = format!("platform #{id} {name} ({kind}, {broker})");
                let answer = format!("join {id} / decline {id}");
                (format!("{what} {opens_at} to {closes_at}: {answer}"), true)
            }
            Event::PlatformJoin { platform_id, by } if *by == me => {
                self.joined.insert(*platform_id);
                (format!("you join {}", self.name(*platform_id)), true)
            }
            Event::PlatformDecline { platform_id, by } if *by == me => {
                (format!("you decline {}", self.name(*platform_id)), true)
            }
            Event::PlatformLeave { platform_id, by } if *by == me => {
                self.joined.remove(platform_id);
                (format!("you leave {}", self.name(*platform_id)), true)
            }
            Event::PlatformOpen {
                platform_id,
                closes_at,
                ..
            } if self.joined.contains(platform_id) => {
                let name = self.name(*platform_id);
                (format!("{name} open until {closes_at}, mids frozen"), true)
            }
            Event::PlatformInterest {
                platform_id,
                interest_id,
                by,
                line,
                side,
                size_mm,
            } if *by == me => {
                self.interests.insert(*interest_id, (*platform_id, *line));
                let (name, side) = (self.name(*platform_id), side_word(*side));
                let line = self.line_name(*line);
                let text = format!("{name}: your interest, {side} {line} {size_mm}mm");
                (text, true)
            }
            Event::PlatformPull {
                platform_id,
                interest_id,
            } => {
                let (_, line) = self.interests.remove(interest_id)?;
                let (name, line) = (self.name(*platform_id), self.line_name(line));
                (format!("{name}: your interest in {line} is off"), true)
            }
            Event::PlatformTrade {
                platform_id,
                line,
                buyer,
                seller,
                px,
                size_mm,
                ..
            } if *buyer == me || *seller == me => {
                let side = bought(*buyer == me);
                let (name, px) = (self.name(*platform_id), line.px_text(*px));
                let line = self.line_name(*line);
                let text = format!("{name}: you {side} {line} {size_mm}mm at {px}");
                (text, true)
            }
            Event::PlatformResult {
                platform_id,
                line,
                px,
                size_mm,
            } => {
                let (name, px) = (self.name(*platform_id), line.px_text(*px));
                let line = self.line_name(*line);
                (format!("{name} result: {line} {px} {size_mm}mm"), false)
            }
            Event::PlatformClose { platform_id } => {
                self.interests.retain(|_, (id, _)| id != platform_id);
                (format!("{} closed", self.name(*platform_id)), false)
            }
            Event::AxePost {
                axe_id,
                by,
                instr,
                side,
                size_mm,
                px,
            } => {
                if *by == me {
                    self.axes.insert(*axe_id);
                }
                let who = match side {
                    Side::Buy => "buyer",
                    Side::Sell => "seller",
                };
                let at = px.map(|p| format!(" at {p}")).unwrap_or_default();
                let text = format!("axe #{axe_id} on the board: {who} of {size_mm}mm {instr}{at}");
                (text, *by == me)
            }
            Event::AxeClose { axe_id, end } => {
                (format!("axe #{axe_id}: {end}"), self.axes.remove(axe_id))
            }
            Event::AxeEnquiry {
                enquiry_id: id,
                axe_id,
                size_mm,
                px,
                ..
            } if self.axes.contains(axe_id) => {
                self.enquiries.insert(*id);
                let on = format!("enquiry #{id} on axe #{axe_id}");
                let text = match px {
                    Some(px) => format!(
                        "{on}: {size_mm}mm at {px}, still there? (axe deal {id} / axe pass {id})"
                    ),
                    None => format!(
                        "{on}: your price for {size_mm}mm? (axe quote {id} <price> / axe pass {id})"
                    ),
                };
                (text, true)
            }
            Event::AxeEnquiryClose { enquiry_id, end } if self.enquiries.remove(enquiry_id) => {
                (format!("enquiry #{enquiry_id}: {end}"), true)
            }
            Event::AxeTrade {
                instr,
                buyer,
                seller,
                px,
                size_mm,
                ..
            } if *buyer == me || *seller == me => {
                let side = bought(*buyer == me);
                (format!("axe: you {side} {instr} {size_mm}mm at {px}"), true)
            }
            _ => return None,
        };
        Some(TapeLine { text, mine })
    }

    fn name(&self, id: u64) -> String {
        let name = self.names.get(&id).map_or("platform", String::as_str);
        format!("#{id} {name}")
    }
}

fn bought(yes: bool) -> &'static str {
    side_word(if yes { Side::Buy } else { Side::Sell })
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{AxeEnd, Bp8, BrokerId, EnquiryEnd, Instrument, PlatformKind, SimTime, Tenor};

    const ME: Party = Party::Player;
    const OTHER: Party = Party::Dealer(1);

    fn ten() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }

    fn invite() -> Event {
        Event::PlatformInvite {
            platform_id: 2,
            name: "Belly".into(),
            kind: PlatformKind::SwapsDark,
            broker: BrokerId(2),
            opens_at: SimTime::from_hms(8, 30, 0),
            closes_at: SimTime::from_hms(8, 35, 0),
        }
    }

    fn interest(by: Party) -> Event {
        Event::PlatformInterest {
            platform_id: 2,
            interest_id: 7,
            by,
            line: ten().into(),
            side: Side::Sell,
            size_mm: 25,
        }
    }

    fn trade(buyer: Party, seller: Party) -> Event {
        Event::PlatformTrade {
            platform_id: 2,
            trade_id: 1,
            line: ten().into(),
            buyer,
            seller,
            px: Bp8(1672),
            size_mm: 10,
            legs: None,
        }
    }

    fn join(by: Party) -> Event {
        Event::PlatformJoin { platform_id: 2, by }
    }

    fn open() -> Event {
        Event::PlatformOpen {
            platform_id: 2,
            mids: vec![(ten().into(), Bp8(1672))],
            closes_at: SimTime::from_hms(8, 35, 0),
        }
    }

    fn result() -> Event {
        Event::PlatformResult {
            platform_id: 2,
            line: ten().into(),
            px: Bp8(1672),
            size_mm: 40,
        }
    }

    /// The lines of some events, after the invitation.
    fn lines(events: &[Event]) -> Vec<String> {
        let mut tape = PlatformTape::default();
        tape.read(&invite()).unwrap();
        let read = events.iter().filter_map(|e| tape.read(e));
        read.map(|l| l.text).collect()
    }

    #[test]
    fn an_invitation_says_how_to_answer() {
        let l = PlatformTape::default().read(&invite()).unwrap();
        assert_eq!(
            l.text,
            "platform #2 Belly (swaps dark, BRK2) 08:30:00 to 08:35:00: join 2 / decline 2"
        );
    }

    #[test]
    fn who_has_not_joined_reads_the_results_only() {
        let pull = Event::PlatformPull {
            platform_id: 2,
            interest_id: 7,
        };
        let close = Event::PlatformClose { platform_id: 2 };
        let leave = Event::PlatformLeave {
            platform_id: 2,
            by: OTHER,
        };
        let others = [
            join(OTHER),
            open(),
            interest(OTHER),
            trade(OTHER, Party::Dealer(2)),
            pull,
            leave,
        ];
        assert!(lines(&others).is_empty());
        assert_eq!(
            lines(&[result(), close]),
            ["#2 Belly result: 10y 209.000 40mm", "#2 Belly closed"]
        );
    }

    #[test]
    fn who_has_joined_reads_its_own_interests_and_fills() {
        let pull = |interest_id| Event::PlatformPull {
            platform_id: 2,
            interest_id,
        };
        let mine = [
            join(ME),
            open(),
            interest(ME),
            trade(OTHER, ME),
            trade(ME, OTHER),
            trade(OTHER, Party::Dealer(2)),
            pull(8),
            pull(7),
            pull(7),
        ];
        assert_eq!(
            lines(&mine),
            [
                "you join #2 Belly",
                "#2 Belly open until 08:35:00, mids frozen",
                "#2 Belly: your interest, sell 10y 25mm",
                "#2 Belly: you sell 10y 10mm at 209.000",
                "#2 Belly: you buy 10y 10mm at 209.000",
                "#2 Belly: your interest in 10y is off",
            ]
        );
    }

    #[test]
    fn a_spread_is_priced_in_its_own_way() {
        let e = Event::PlatformResult {
            platform_id: 2,
            line: "5s10s".parse().unwrap(),
            px: Bp8(-170),
            size_mm: 20,
        };
        assert_eq!(lines(&[e]), ["#2 Belly result: 5s10s -21.25 20mm"]);
    }

    #[test]
    fn the_board_and_its_enquiries() {
        let axe = |by| Event::AxePost {
            axe_id: 1,
            by,
            instr: ten(),
            side: Side::Buy,
            size_mm: 25,
            px: None,
        };
        let asked = |px| Event::AxeEnquiry {
            enquiry_id: 4,
            axe_id: 1,
            by: OTHER,
            size_mm: 10,
            px,
            deadline: SimTime::from_hms(8, 0, 30),
        };
        let done = Event::AxeTrade {
            trade_id: 3,
            enquiry_id: 4,
            instr: ten(),
            buyer: ME,
            seller: OTHER,
            px: Bp8(1672),
            size_mm: 10,
        };
        let end = Event::AxeEnquiryClose {
            enquiry_id: 4,
            end: EnquiryEnd::Away,
        };
        let close = Event::AxeClose {
            axe_id: 1,
            end: AxeEnd::Expired,
        };
        let px = Some(Bp8(1672));
        let mine = [axe(ME), asked(None), asked(px), done, end.clone(), close];
        assert_eq!(
            lines(&mine),
            [
                "axe #1 on the board: buyer of 25mm 10y",
                "enquiry #4 on axe #1: your price for 10mm? (axe quote 4 <price> / axe pass 4)",
                "enquiry #4 on axe #1: 10mm at 209.000, still there? (axe deal 4 / axe pass 4)",
                "axe: you buy 10y 10mm at 209.000",
                "enquiry #4: price not accepted",
                "axe #1: expired",
            ]
        );
        // Someone else's axe has no name, and what is asked of it is not told.
        assert_eq!(
            lines(&[axe(OTHER), asked(None), end]),
            ["axe #1 on the board: buyer of 25mm 10y"]
        );
    }
}
