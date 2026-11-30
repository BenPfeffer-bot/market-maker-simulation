//! The banks of the interdealer market: `scenarios/banks.toml`, shared by every scenario. Schema,
//! validation and who sits where; what a temperament does is in `infl-agents`.
//!
//! Six banks are fictional, names included. The real names are public and nothing else: how the
//! bank under one behaves is drawn from the seed, by seat, and is not a function of the name.

use std::path::Path;

use infl_core::rng::stream_seed;
use serde::Deserialize;

/// Current schema version of `banks.toml`.
const SCHEMA_VERSION: u32 = 1;
/// The player's and the five others.
const BANKS: usize = 6;
/// A bucket limit below two hedging clips would leave a bank unable to trade, EUR/bp.
const MIN_BUCKET_DV01: f64 = 50_000.0;

/// Errors raised while loading the banks.
#[derive(Debug, thiserror::Error)]
pub enum BankError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("banks.toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("banks.toml: {0}")]
    Invalid(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBanks {
    schema_version: u32,
    #[serde(default)]
    traders: Vec<String>,
    bank: Vec<Bank>,
    #[serde(default)]
    name: Vec<BankName>,
}

/// A real bank: its public name and the simulator's code for it, nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BankName {
    pub code: String,
    pub name: String,
}

/// What `banks.toml` holds.
#[derive(Clone, Debug, PartialEq)]
pub struct BankFile {
    /// The fictional ones.
    pub banks: Vec<Bank>,
    pub names: Vec<BankName>,
    /// Invented, for the traders of `names`.
    pub traders: Vec<String>,
}

/// A fictional bank and its inflation trader.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bank {
    pub code: String,
    pub name: String,
    pub trader: String,
    pub limits: BankLimits,
    pub flow: FlowMix,
    pub temperament: Temperament,
    /// A trained policy its trader runs instead of its temperament when the session runs with
    /// policies: a weights file, relative to the scenarios directory (`policies/<name>.toml`).
    /// Seated under a real name, it goes with the temperament.
    #[serde(default)]
    pub policy: Option<String>,
}

/// Risk limits of a bank's inflation desk.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BankLimits {
    /// EUR/bp.
    pub bucket_dv01: f64,
    /// EUR/bp.
    pub total_dv01: f64,
    /// EUR.
    pub stop_loss: f64,
}

/// Probability that a client of each kind asks the bank.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowMix {
    pub ldi: f64,
    pub insurer: f64,
    pub macro_hf: f64,
    pub rv_hf: f64,
    pub corporate: f64,
}

/// How its trader behaves.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Temperament {
    /// Multiple of the typical width.
    pub width: f64,
    /// Time between two requotes, seconds.
    pub requote_s: i64,
    /// Time before it acts on what it sees, seconds.
    pub reaction_s: i64,
    /// How readily it takes a stale price and shades a hedge it expects, 0 to 1.
    pub aggressiveness: f64,
    /// How far it moves its prices on what it believes of the others' positions, 0 to 1.
    pub lean: f64,
}

impl Bank {
    fn check(&self) -> Result<(), String> {
        let code = &self.code;
        check_code(code)?;
        for (what, text) in [("name", &self.name), ("trader", &self.trader)] {
            if text.trim().is_empty() {
                return Err(format!("{code} has no {what}"));
            }
        }
        if let Some(policy) = &self.policy {
            check_policy_path(policy).map_err(|why| format!("{code}: policy {why}"))?;
        }
        let (l, f, t) = (&self.limits, &self.flow, &self.temperament);
        let probability = 0.0..=1.0;
        // A NaN is in no range.
        for (what, x, range) in [
            ("limits.bucket_dv01", l.bucket_dv01, MIN_BUCKET_DV01..=1e7),
            ("limits.total_dv01", l.total_dv01, l.bucket_dv01..=1e7),
            ("limits.stop_loss", l.stop_loss, 1.0..=1e8),
            ("flow.ldi", f.ldi, probability.clone()),
            ("flow.insurer", f.insurer, probability.clone()),
            ("flow.macro_hf", f.macro_hf, probability.clone()),
            ("flow.rv_hf", f.rv_hf, probability.clone()),
            ("flow.corporate", f.corporate, probability.clone()),
            ("temperament.width", t.width, 0.8..=1.6),
            ("temperament.requote_s", t.requote_s as f64, 1.0..=60.0),
            ("temperament.reaction_s", t.reaction_s as f64, 1.0..=5.0),
            (
                "temperament.aggressiveness",
                t.aggressiveness,
                probability.clone(),
            ),
            ("temperament.lean", t.lean, probability),
        ] {
            if !range.contains(&x) {
                let (low, high) = (range.start(), range.end());
                let what = what.trim_start_matches("limits.");
                return Err(format!("{code}: {what} is {x}, not in {low} to {high}"));
            }
        }
        Ok(())
    }
}

/// A relative path that stays inside the scenarios directory, to a `.toml` file.
fn check_policy_path(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    let inside = p
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !inside || p.extension().is_none_or(|e| e != "toml") {
        return Err(format!(
            "`{path}` is not a .toml file under the scenarios directory"
        ));
    }
    Ok(())
}

fn check_code(code: &str) -> Result<(), String> {
    if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) {
        return Ok(());
    }
    Err(format!("code `{code}` is not three capital letters"))
}

/// `0..n` in an order drawn from the seed.
fn drawn(seed: u64, what: &str, n: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|i| (stream_seed(seed, &format!("banks/{what}/{i}")), *i));
    order
}

impl BankFile {
    fn knows(&self, code: &str) -> Result<(), BankError> {
        let banks = self.banks.iter().map(|b| &b.code);
        let names = self.names.iter().map(|n| &n.code);
        let codes: Vec<&String> = banks.chain(names).collect();
        if codes.iter().any(|c| c.eq_ignore_ascii_case(code)) {
            return Ok(());
        }
        let list: Vec<&str> = codes.into_iter().map(String::as_str).collect();
        let list = list.join(", ");
        Err(BankError::Invalid(format!("no bank `{code}` ({list})")))
    }

    /// The six banks of a game played for `code`. A fictional one: the six of the file. A real
    /// name: itself and five others drawn from the seed, the player's first; the limits, the flow
    /// and the temperament of each seat are drawn from the seed alone, among those of the file.
    pub fn seated(&self, code: &str, seed: u64) -> Result<Vec<Bank>, BankError> {
        self.knows(code)?;
        let mine = |n: &&BankName| n.code.eq_ignore_ascii_case(code);
        let Some(player) = self.names.iter().find(mine) else {
            return Ok(self.banks.clone());
        };
        let order = drawn(seed, "names", self.names.len());
        let others = order.into_iter().map(|i| &self.names[i]);
        let names = std::iter::once(player).chain(others.filter(|n| !mine(n)));
        let traders = drawn(seed, "traders", self.traders.len());
        let seats = drawn(seed, "seats", self.banks.len());
        let seat = |((name, trader), seat): ((&BankName, usize), usize)| Bank {
            code: name.code.clone(),
            name: name.name.clone(),
            trader: self.traders[trader].clone(),
            ..self.banks[seat].clone()
        };
        Ok(names.zip(traders).zip(seats).map(seat).collect())
    }
}

/// The fictional banks of `banks.toml`, parsed and checked.
pub fn banks_from_str(text: &str) -> Result<Vec<Bank>, BankError> {
    Ok(bank_file_from_str(text)?.banks)
}

/// Parses and checks `banks.toml`.
pub fn bank_file_from_str(text: &str) -> Result<BankFile, BankError> {
    let raw: RawBanks = toml::from_str(text)?;
    let invalid = |why: String| Err(BankError::Invalid(why));
    if raw.schema_version != SCHEMA_VERSION {
        return invalid(format!("schema_version {} unsupported", raw.schema_version));
    }
    if raw.bank.len() != BANKS {
        return invalid(format!("{BANKS} banks, not {}", raw.bank.len()));
    }
    for (i, b) in raw.bank.iter().enumerate() {
        b.check().map_err(BankError::Invalid)?;
        let others = &raw.bank[..i];
        for (same, text) in [
            (others.iter().any(|o| o.code == b.code), &b.code),
            (others.iter().any(|o| o.name == b.name), &b.name),
        ] {
            if same {
                return invalid(format!("{text} is there twice"));
            }
        }
    }
    for (i, n) in raw.name.iter().enumerate() {
        check_code(&n.code).map_err(BankError::Invalid)?;
        if n.name.trim().is_empty() {
            return invalid(format!("{} has no name", n.code));
        }
        let before = &raw.name[..i];
        let code =
            before.iter().any(|o| o.code == n.code) || raw.bank.iter().any(|b| b.code == n.code);
        let name =
            before.iter().any(|o| o.name == n.name) || raw.bank.iter().any(|b| b.name == n.name);
        for (same, text) in [(code, &n.code), (name, &n.name)] {
            if same {
                return invalid(format!("{text} is there twice"));
            }
        }
    }
    for (i, t) in raw.traders.iter().enumerate() {
        if t.trim().is_empty() || raw.traders[..i].contains(t) {
            return invalid(format!("trader `{t}` is empty or there twice"));
        }
    }
    if !raw.name.is_empty() && (raw.name.len() < BANKS || raw.traders.len() < BANKS) {
        return invalid(format!("names and traders for {BANKS} banks at least"));
    }
    Ok(BankFile {
        banks: raw.bank,
        names: raw.name,
        traders: raw.traders,
    })
}

/// The text of `banks.toml` of a scenarios directory.
pub fn read_banks(scenarios_dir: &Path) -> Result<String, BankError> {
    let path = scenarios_dir.join("banks.toml");
    std::fs::read_to_string(&path).map_err(|source| BankError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// The text of a bank's policy file, `path` relative to a scenarios directory (checked when
/// `banks.toml` was parsed).
pub fn read_policy(scenarios_dir: &Path, path: &str) -> Result<String, BankError> {
    check_policy_path(path).map_err(BankError::Invalid)?;
    let path = scenarios_dir.join(path);
    std::fs::read_to_string(&path).map_err(|source| BankError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// The bank of that code (in any case), and the others in order.
pub fn choose(banks: &[Bank], code: &str) -> Result<(Bank, Vec<Bank>), BankError> {
    let mine = |b: &Bank| b.code.eq_ignore_ascii_case(code);
    let Some(bank) = banks.iter().find(|b| mine(b)) else {
        let codes: Vec<&str> = banks.iter().map(|b| b.code.as_str()).collect();
        let list = codes.join(", ");
        return Err(BankError::Invalid(format!("no bank `{code}` ({list})")));
    };
    let others = banks.iter().filter(|b| !mine(b)).cloned().collect();
    Ok((bank.clone(), others))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: &str = include_str!("../../../scenarios/banks.toml");

    fn shipped() -> Vec<Bank> {
        banks_from_str(SHIPPED).unwrap()
    }

    /// The shipped file with one edit.
    fn edited(from: &str, to: &str) -> Result<Vec<Bank>, BankError> {
        assert!(SHIPPED.contains(from), "{from}");
        banks_from_str(&SHIPPED.replacen(from, to, 1))
    }

    #[track_caller]
    fn refused(from: &str, to: &str, why: &str) {
        let e = edited(from, to).unwrap_err().to_string();
        assert!(e.contains(why), "`{e}` does not say `{why}`");
    }

    const KDM_TEMPER: &str = "temperament = { width = 1.0, requote_s = 6, reaction_s = 1, aggressiveness = 0.9, lean = 0.7 }";

    #[test]
    fn a_bank_may_name_a_policy_under_the_scenarios_directory() {
        let with = format!("{KDM_TEMPER}\npolicy = \"policies/kdm.toml\"");
        let banks = edited(KDM_TEMPER, &with).unwrap();
        let kdm = banks.iter().find(|b| b.code == "KDM").unwrap();
        assert_eq!(kdm.policy.as_deref(), Some("policies/kdm.toml"));
        for bad in [
            "../kdm.toml",
            "/tmp/kdm.toml",
            "policies/kdm.json",
            "policies/../../x.toml",
        ] {
            refused(
                KDM_TEMPER,
                &format!("{KDM_TEMPER}\npolicy = \"{bad}\""),
                "policy",
            );
        }
    }

    /// Under a real name, the policy goes with the temperament it was trained for.
    #[test]
    fn a_seated_bank_keeps_the_policy_of_its_temperament() {
        let with = format!("{KDM_TEMPER}\npolicy = \"policies/kdm.toml\"");
        let file = bank_file_from_str(&SHIPPED.replacen(KDM_TEMPER, &with, 1)).unwrap();
        for seed in 0..20 {
            for b in file.seated("BNP", seed).unwrap() {
                let kdm = (b.temperament.requote_s, b.temperament.reaction_s) == (6, 1);
                assert_eq!(b.policy.is_some(), kdm, "{}", b.code);
            }
        }
    }

    #[test]
    fn a_policy_file_is_read_from_the_scenarios_directory() {
        let dir = std::env::temp_dir().join(format!("infl-policy-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("policies")).unwrap();
        std::fs::write(dir.join("policies/kdm.toml"), "hidden = 1\n").unwrap();
        assert_eq!(
            read_policy(&dir, "policies/kdm.toml").unwrap(),
            "hidden = 1\n"
        );
        assert!(matches!(
            read_policy(&dir, "policies/none.toml"),
            Err(BankError::Io { .. })
        ));
        assert!(read_policy(&dir, "../x.toml").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_shipped_file_has_six_banks_with_their_limits_flow_and_temperament() {
        let banks = shipped();
        let codes: Vec<&str> = banks.iter().map(|b| b.code.as_str()).collect();
        assert_eq!(codes, ["ORS", "KDM", "HLB", "BTV", "NRV", "CLG"]);
        let k = &banks[1];
        assert_eq!(
            (k.name.as_str(), k.trader.as_str()),
            ("Kestrel Dunmore", "Rory Pellwether")
        );
        assert!((k.limits.bucket_dv01 - 300_000.0).abs() < 1e-9);
        assert!((k.limits.total_dv01 - 500_000.0).abs() < 1e-9);
        assert!((k.limits.stop_loss - 800_000.0).abs() < 1e-9);
        assert!((k.flow.rv_hf - 0.85).abs() < 1e-12);
        assert_eq!((k.temperament.requote_s, k.temperament.reaction_s), (6, 1));
        assert!((k.temperament.aggressiveness - 0.9).abs() < 1e-12);
    }

    #[test]
    fn a_bank_list_that_makes_no_market_is_refused() {
        refused(
            "schema_version = 1",
            "schema_version = 2",
            "schema_version 2",
        );
        refused("code = \"KDM\"", "code = \"ORS\"", "ORS is there twice");
        refused(
            "name = \"Kestrel Dunmore\"",
            "name = \"Orsenne Marchés\"",
            "is there twice",
        );
        refused("code = \"KDM\"", "code = \"kdm\"", "three capital letters");
        refused("trader = \"Maud Orlac\"", "trader = \" \"", "has no trader");
        let five = SHIPPED.rsplit_once("[[bank]]").unwrap().0;
        let e = banks_from_str(five).unwrap_err().to_string();
        assert!(e.contains("6 banks, not 5"), "{e}");
        // A misspelt field is not silently ignored.
        refused("requote_s = 8", "requote = 8", "requote");
    }

    #[test]
    fn limits_must_hold_a_clip_and_make_sense_together() {
        refused(
            "bucket_dv01 = 120000.0",
            "bucket_dv01 = 20000.0",
            "CLG: bucket_dv01",
        );
        refused(
            "bucket_dv01 = 120000.0",
            "bucket_dv01 = nan",
            "CLG: bucket_dv01",
        );
        refused(
            "total_dv01 = 250000.0",
            "total_dv01 = 100000.0",
            "CLG: total_dv01",
        );
        refused("stop_loss = 400000.0", "stop_loss = 0.0", "CLG: stop_loss");
        refused("stop_loss = 400000.0", "stop_loss = inf", "CLG: stop_loss");
    }

    #[test]
    fn flow_and_temperament_stay_in_their_ranges() {
        refused("ldi = 0.40", "ldi = 1.1", "CLG: flow.ldi");
        refused("ldi = 0.40", "ldi = -0.1", "CLG: flow.ldi");
        refused("width = 1.3", "width = 0.5", "CLG: temperament.width");
        refused("width = 1.3", "width = nan", "CLG: temperament.width");
        refused(
            "requote_s = 15",
            "requote_s = 0",
            "BTV: temperament.requote_s",
        );
        for bad in ["reaction_s = 0", "reaction_s = 6"] {
            refused("reaction_s = 5", bad, "HLB: temperament.reaction_s");
        }
        refused(
            "aggressiveness = 0.9",
            "aggressiveness = 2.0",
            "KDM: temperament.aggressiveness",
        );
        refused("lean = 0.9", "lean = -0.5", "NRV: temperament.lean");
    }

    #[test]
    fn choosing_a_bank_leaves_the_five_others_in_order() {
        let (mine, others) = choose(&shipped(), "hlb").unwrap();
        assert_eq!(mine.code, "HLB");
        let codes: Vec<&str> = others.iter().map(|b| b.code.as_str()).collect();
        assert_eq!(codes, ["ORS", "KDM", "BTV", "NRV", "CLG"]);
        let e = choose(&shipped(), "XYZ").unwrap_err().to_string();
        assert!(
            e.contains("XYZ") && e.contains("ORS, KDM, HLB, BTV, NRV, CLG"),
            "{e}"
        );
    }

    fn file() -> BankFile {
        bank_file_from_str(SHIPPED).unwrap()
    }

    /// Who a seat behaves like.
    fn characters(banks: &[Bank]) -> Vec<(BankLimits, FlowMix, Temperament)> {
        banks
            .iter()
            .map(|b| (b.limits, b.flow, b.temperament))
            .collect()
    }

    #[test]
    fn a_real_name_has_a_code_and_nothing_else() {
        let names = file().names;
        assert_eq!(names.len(), 16);
        assert_eq!(
            (names[0].code.as_str(), names[0].name.as_str()),
            ("BNP", "BNP Paribas")
        );
        for extra in [
            "trader = \"A\"",
            "limits = {}",
            "flow = {}",
            "temperament = {}",
            "color = \"#fff\"",
        ] {
            let with = format!("name = \"UBS\"\n{extra}");
            refused("name = \"UBS\"", &with, "unknown field");
        }
        refused("code = \"UBS\"", "code = \"BNP\"", "BNP is there twice");
        refused("code = \"UBS\"", "code = \"ORS\"", "ORS is there twice");
        refused("code = \"UBS\"", "code = \"ubs\"", "three capital letters");
        refused("name = \"UBS\"", "name = \"Citi\"", "Citi is there twice");
        refused("\"Clio Marsanne\"", "\"Maud Orlac\"", "there twice");
        assert!(SHIPPED.contains("BEHAVIOURS ARE\n# FICTIONAL"));
    }

    #[test]
    fn a_game_for_a_real_name_is_against_five_others_drawn_from_the_seed() {
        let f = file();
        let mut tables = std::collections::BTreeSet::new();
        for seed in 0..40 {
            let banks = f.seated("bnp", seed).unwrap();
            assert_eq!(banks.len(), 6);
            assert_eq!(banks[0].name, "BNP Paribas");
            let codes: Vec<String> = banks.iter().map(|b| b.code.clone()).collect();
            let distinct: std::collections::BTreeSet<_> = codes.iter().collect();
            assert_eq!(distinct.len(), 6, "{codes:?}");
            assert!(codes.iter().all(|c| f.names.iter().any(|n| n.code == *c)));
            let traders: std::collections::BTreeSet<_> = banks.iter().map(|b| &b.trader).collect();
            assert_eq!(traders.len(), 6);
            assert!(traders.iter().all(|t| f.traders.contains(t)));
            assert_eq!(banks, f.seated("BNP", seed).unwrap(), "the same again");
            tables.insert(codes);
        }
        assert!(tables.len() > 35, "{} tables", tables.len());
        // A fictional one: the six of the file, whatever the seed.
        assert_eq!(f.seated("KDM", 3).unwrap(), f.banks);
        let e = f.seated("XYZ", 3).unwrap_err().to_string();
        assert!(e.contains("CLG, BNP, SGE"), "{e}");
    }

    /// Limits, flow and temperament are a function of the seed and of the seat alone.
    #[test]
    fn a_behaviour_is_never_tied_to_a_real_name() {
        let f = file();
        let mut upside_down = f.clone();
        upside_down.names.reverse();
        // By name, the behaviours met over the seeds.
        let mut met = std::collections::BTreeMap::<String, Vec<f64>>::new();
        for seed in 0..600 {
            let want = characters(&f.seated("BNP", seed).unwrap());
            let mut all = want.clone();
            let mut of_file = characters(&f.banks);
            let by_width = |c: &(BankLimits, FlowMix, Temperament)| {
                (c.2.width * 1e6 + c.0.bucket_dv01 * 1e-3) as i64
            };
            all.sort_by_key(by_width);
            of_file.sort_by_key(by_width);
            assert_eq!(all, of_file, "each of the file once");
            for name in &f.names {
                let seated = f.seated(&name.code, seed).unwrap();
                assert_eq!(characters(&seated), want, "{} {seed}", name.code);
                let other = upside_down.seated(&name.code, seed).unwrap();
                assert_eq!(characters(&other), want, "{} {seed}", name.code);
            }
            for b in f.seated("UBS", seed).unwrap() {
                met.entry(b.code)
                    .or_default()
                    .push(b.temperament.aggressiveness);
            }
        }
        let shipped = f.banks.iter().map(|b| b.temperament.aggressiveness);
        let mean = shipped.sum::<f64>() / 6.0;
        for (code, x) in met {
            // 200 draws of a standard deviation of 0.23 at least: five of the mean's.
            assert!(x.len() > 150, "{code}");
            let m = x.iter().sum::<f64>() / x.len() as f64;
            assert!((m - mean).abs() < 0.10, "{code}: {m} against {mean}");
            let kinds: std::collections::BTreeSet<i64> =
                x.iter().map(|a| (a * 10.0).round() as i64).collect();
            assert_eq!(kinds.len(), 6, "{code} met every temperament");
        }
    }

    /// Not a proof, a guard: no shipped name holds the name of an obvious real institution.
    #[test]
    fn no_shipped_name_is_an_obvious_real_institution() {
        const REAL: [&str; 43] = [
            "bnp",
            "paribas",
            "societe",
            "société",
            "generale",
            "générale",
            "socgen",
            "agricole",
            "cacib",
            "natixis",
            "bpce",
            "postale",
            "deutsche",
            "commerz",
            "unicredit",
            "intesa",
            "sanpaolo",
            "santander",
            "bbva",
            "caixa",
            "ing ",
            "rabobank",
            "abn",
            "barclays",
            "hsbc",
            "natwest",
            "lloyds",
            "nomura",
            "mizuho",
            "mufg",
            "goldman",
            "morgan",
            "citi",
            "merrill",
            "america",
            "ubs",
            "credit suisse",
            "nordea",
            "danske",
            "seb",
            "jefferies",
            "tradition",
            "kepler",
        ];
        for b in shipped() {
            for text in [&b.name, &b.trader, &b.code] {
                let text = text.to_lowercase();
                assert!(REAL.iter().all(|r| !text.contains(r)), "{text}");
            }
        }
    }
}
