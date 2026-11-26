//! Who the dealers were.

use std::collections::BTreeMap;

use infl_core::Party;
use infl_data::ReplaySource;
use infl_sim::Sim;

/// The codes of the banks, if they had names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names(BTreeMap<Party, String>);

impl Names {
    pub fn of_sim(sim: &Sim<ReplaySource>) -> Self {
        let dealers = (1..).map(Party::Dealer);
        let named = dealers.map_while(|p| Some((p, sim.bank_of(p)?.to_owned())));
        Self(named.collect())
    }

    /// The code of a dealer's bank, else the name it has anyway.
    pub fn of(&self, who: Party) -> String {
        self.0.get(&who).cloned().unwrap_or_else(|| who.to_string())
    }

    /// `text` with the banks in it named. There are fewer than ten of them.
    pub fn tell(&self, text: &str) -> String {
        self.0.iter().fold(text.to_owned(), |text, (who, code)| {
            text.replace(&who.to_string(), code)
        })
    }
}
