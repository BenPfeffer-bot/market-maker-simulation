//! Pinned inputs: the fingerprint of what a session reads from disk.

use std::fs;
use std::path::{Path, PathBuf};

use infl_sim::{Inputs, diverged};

const DAY: &str = "2026-03-03";

/// A private copy of the scenario and fixings.
struct Copy(PathBuf);

impl Copy {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(DAY)).unwrap();
        for f in ["scenario.toml", "drivers.csv"] {
            fs::copy(
                root.join("scenarios").join(DAY).join(f),
                dir.join(DAY).join(f),
            )
            .unwrap();
        }
        fs::copy(
            root.join("data/fixings/hicpxt_ea_i15.csv"),
            dir.join("fixings.csv"),
        )
        .unwrap();
        Self(dir)
    }

    fn edit(&self, file: &str, from: &str, to: &str) {
        let p = self.0.join(file);
        let text = fs::read_to_string(&p).unwrap();
        assert!(text.contains(from), "{file}: {from}");
        fs::write(&p, text.replace(from, to)).unwrap();
    }

    fn fingerprint(&self) -> String {
        Inputs::load(&self.0, DAY, &self.0.join("fixings.csv"))
            .unwrap()
            .fingerprint()
            .to_owned()
    }
}

#[test]
fn the_fingerprint_is_a_stable_sha256() {
    let c = Copy::new("inputs_stable");
    let f = c.fingerprint();
    assert_eq!(f.len(), 64);
    assert!(f.chars().all(|x| x.is_ascii_hexdigit()));
    assert_eq!(f, c.fingerprint());
    assert_eq!(f, Copy::new("inputs_stable_2").fingerprint());
}

#[test]
fn it_changes_with_the_scenario_the_drivers_and_a_visible_fixing() {
    let c = Copy::new("inputs_sensitive");
    let mut seen = vec![c.fingerprint()];
    let drivers = format!("{DAY}/drivers.csv");
    let scenario = format!("{DAY}/scenario.toml");
    for (file, from, to) in [
        (scenario.as_str(), "[\"10y\", 2.09]", "[\"10y\", 2.10]"),
        (drivers.as_str(), "11:00,brent,80.60", "11:00,brent,80.61"),
        ("fixings.csv", "2025-12,128.91", "2025-12,128.89"),
    ] {
        c.edit(file, from, to);
        let f = c.fingerprint();
        assert!(!seen.contains(&f), "{file}");
        seen.push(f);
    }
}

#[test]
fn it_ignores_fixings_not_visible_at_the_scenario_date() {
    let c = Copy::new("inputs_later_month");
    let f = c.fingerprint();
    let p = c.0.join("fixings.csv");
    let text = fs::read_to_string(&p).unwrap();
    fs::write(&p, format!("{}\n2026-11,134.50\n", text.trim_end())).unwrap();
    assert_eq!(c.fingerprint(), f, "a later month is appended");
    c.edit("fixings.csv", "2026-02,", "2026-02,1");
    assert_eq!(c.fingerprint(), f, "a month published on 18 March changes");
    c.edit("fixings.csv", "# Retrieved", "# Fetched");
    assert_eq!(c.fingerprint(), f, "a comment of the fixings changes");
}

#[test]
fn a_divergence_says_whether_the_inputs_or_the_engine_changed() {
    let inputs = diverged(Some("aa"), "bb");
    assert!(inputs.contains("inputs changed"), "{inputs}");
    let engine = diverged(Some("aa"), "aa");
    assert!(engine.contains("engine changed"), "{engine}");
    assert!(!engine.contains("inputs changed"), "{engine}");
    let unknown = diverged(None, "aa");
    assert!(
        unknown.contains("not pinned") && unknown.contains("or the engine"),
        "{unknown}"
    );
}

#[test]
fn recorded_inputs_that_no_longer_load_are_changed_inputs() {
    let c = Copy::new("inputs_unloadable");
    let load = || Inputs::load_recorded(&c.0, DAY, &c.0.join("fixings.csv"));
    let pinned = load().unwrap().fingerprint().to_owned();
    assert_eq!(pinned, c.fingerprint());
    c.edit(
        &format!("{DAY}/drivers.csv"),
        "08:00,brent,79.40",
        "08:00,brent,oops",
    );
    let loader = Inputs::load(&c.0, DAY, &c.0.join("fixings.csv")).unwrap_err();
    let e = load().unwrap_err();
    assert!(e.contains("inputs changed"), "{e}");
    assert!(e.contains(&loader), "{e}: no {loader}");
}
