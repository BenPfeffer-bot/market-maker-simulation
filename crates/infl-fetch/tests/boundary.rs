//! The network stays out of the simulator: only `infl-cli` may depend on this crate.

use std::fs;
use std::path::Path;

/// Whether any table of a manifest (dependencies, dev, build, per target) names `krate`,
/// under its own name or renamed.
fn names(v: &toml::Value, krate: &str) -> bool {
    match v {
        toml::Value::Table(t) => t.iter().any(|(k, v)| {
            let renamed = k == "package" && v.as_str() == Some(krate);
            k == krate || renamed || names(v, krate)
        }),
        _ => false,
    }
}

fn dependents(krate: &str) -> Vec<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = Vec::new();
    for dir in fs::read_dir(crates).unwrap() {
        let Ok(text) = fs::read_to_string(dir.unwrap().path().join("Cargo.toml")) else {
            continue;
        };
        let mut manifest: toml::Table = text.parse().unwrap();
        let package = manifest.remove("package").unwrap();
        if names(&toml::Value::Table(manifest), krate) {
            out.push(package["name"].as_str().unwrap().to_owned());
        }
    }
    out.sort();
    out
}

#[test]
fn only_infl_cli_depends_on_infl_fetch() {
    assert_eq!(dependents("infl-fetch"), ["infl-cli"]);
}

#[test]
fn nothing_depends_on_infl_cli() {
    assert_eq!(dependents("infl-cli"), [""; 0]);
}

#[test]
fn infl_fetch_itself_only_needs_infl_core() {
    let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
    let manifest: toml::Table = text.unwrap().parse().unwrap();
    let internal: Vec<&String> = manifest["dependencies"]
        .as_table()
        .unwrap()
        .keys()
        .filter(|k| k.starts_with("infl-"))
        .collect();
    assert_eq!(internal, ["infl-core"]);
}
