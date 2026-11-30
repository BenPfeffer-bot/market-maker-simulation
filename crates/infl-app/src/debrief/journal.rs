//! Debrief of a saved journal.

use std::path::Path;

use infl_core::Party;
use infl_sim::debrief::Debrief;
use infl_sim::{Inputs, diverged, player_commands};

use super::Names;
use crate::session::who;

/// Re-runs the session journaled at `path`. A session left mid-day is accepted; an
/// incomplete journal, or one the engine does not replay exactly, is refused.
pub fn debrief_journal(
    path: &Path,
    scenarios_dir: &Path,
    fixings: &Path,
) -> Result<Debrief, String> {
    Ok(read(path, scenarios_dir, fixings)?.0)
}

/// The same, with the names of the banks, and the player's and its bank's.
pub(super) fn read(
    path: &Path,
    scenarios_dir: &Path,
    fixings: &Path,
) -> Result<(Debrief, Names, Option<String>), String> {
    debrief(path, scenarios_dir, fixings).map_err(|e| format!("{}: {e}", path.display()))
}

fn debrief(
    path: &Path,
    scenarios_dir: &Path,
    fixings: &Path,
) -> Result<(Debrief, Names, Option<String>), String> {
    let j = infl_journal::read_complete(path).map_err(|e| e.to_string())?;
    let end_t = j.trailer.as_ref().ok_or("no trailer")?.end_t;
    let inputs = Inputs::load_recorded(scenarios_dir, &j.header.scenario_id, fixings)?;
    let inputs = inputs
        .with_bank(scenarios_dir, j.header.bank.as_deref())
        .and_then(|i| i.with_policies(scenarios_dir, j.header.policies))
        .and_then(|i| i.with_hours(j.header.game.from, j.header.game.to))
        .and_then(|i| i.with_platforms(scenarios_dir, j.header.platforms))
        .map_err(|e| e.to_string())?;
    let why = diverged(j.header.inputs.as_deref(), inputs.fingerprint());
    let (_, _, sim) = inputs
        .session(Some(j.header.seed), j.header.auctions)
        .map_err(|e| format!("{e}: {why}"))?;
    let sim = sim
        .with_spreads(j.header.spreads)
        .with_brokers(j.header.brokers)
        .with_colour(j.header.colour)
        .with_quotes(j.header.quotes);
    let names = Names::of_sim(&sim);
    let bank = sim.bank(Party::Player).map(|b| b.name.clone());
    let who = who(j.header.game.player.clone(), bank);
    let d =
        Debrief::run(sim, &player_commands(&j.events), end_t).map_err(|e| format!("{e}: {why}"))?;
    d.verify(&j.events).map_err(|e| format!("{e}: {why}"))?;
    // The trailer's end time is not part of the hash.
    if d.recording.end_t != end_t {
        return Err(format!(
            "the replay diverges from the journal: it stops at {}, the journal at {end_t}: {why}",
            d.recording.end_t
        ));
    }
    Ok((d, names, who))
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::SimTime;
    use infl_journal::{Header, JournalWriter};
    use std::path::PathBuf;

    const DAY: &str = "2026-03-03";

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn scenarios() -> PathBuf {
        root().join("scenarios")
    }

    fn fixings() -> PathBuf {
        root().join("data/fixings/hicpxt_ea_i15.csv")
    }

    /// A file removed at the end of the test.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("infl_app_{}_{name}", std::process::id())))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// One minute of the day, journaled as ending at `end_t`.
    fn minute(name: &str, end_t: SimTime) -> Temp {
        let journal = Temp::new(name);
        let inputs = Inputs::load(&scenarios(), DAY, &fixings()).unwrap();
        let header = Header::new(DAY, 7).with_inputs(inputs.fingerprint().to_owned());
        let (_, _, mut sim) = inputs.session(Some(7), false).unwrap();
        sim.run_until(SimTime::from_hms(7, 1, 0), false);
        let mut w = JournalWriter::create(&journal.0, header).unwrap();
        for r in sim.take_events() {
            w.write(&r).unwrap();
        }
        w.finish(end_t).unwrap();
        journal
    }

    fn refused(journal: &Temp, scenarios: &Path, fixings: &Path) -> String {
        debrief_journal(&journal.0, scenarios, fixings)
            .map(drop)
            .unwrap_err()
    }

    #[test]
    fn a_changed_end_time_is_refused() {
        let end = SimTime::from_hms(7, 1, 0);
        let d = debrief_journal(&minute("end", end).0, &scenarios(), &fixings()).unwrap();
        assert_eq!(d.recording.end_t, end);
        // Not a step of the grid: the same events, another end. The trailer's is not hashed.
        let e = refused(&minute("off", end.plus(500)), &scenarios(), &fixings());
        assert!(e.contains("diverges") && e.contains("stops at"), "{e}");
    }

    #[test]
    fn inputs_that_no_longer_load_are_changed_inputs() {
        let j = minute("gone", SimTime::from_hms(7, 1, 0));
        let nowhere = root().join("no-such-directory");
        let loader = Inputs::load(&nowhere, DAY, &fixings()).unwrap_err();
        let e = refused(&j, &nowhere, &fixings());
        assert!(e.contains("inputs changed") && e.contains(&loader), "{e}");
    }

    #[test]
    fn inputs_that_load_but_no_longer_price_are_changed_inputs() {
        let j = minute("short", SimTime::from_hms(7, 1, 0));
        // Fixings without the months the curve is built on.
        let short = Temp::new("short.csv");
        let text = std::fs::read_to_string(fixings()).unwrap();
        let lines: Vec<&str> = text.lines().filter(|l| *l < "2025-06").collect();
        std::fs::write(&short.0, lines.join("\n")).unwrap();
        let inputs = Inputs::load(&scenarios(), DAY, &short.0).unwrap();
        let build = inputs.session(Some(7), false).map(drop).unwrap_err();
        let e = refused(&j, &scenarios(), &short.0);
        assert!(e.contains("inputs changed") && e.contains(&build), "{e}");
    }
}
