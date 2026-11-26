//! A negative rate is a rate, not an option.

use std::path::Path;
use std::process::Command;

#[test]
fn a_negative_rate_is_priced() {
    for rate in ["-50", "-50.5"] {
        let o = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
            .args(["price", "zcis", "2y", rate, "25mm"])
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{rate}: {err}");
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(out.contains("ZCIS 2y -50."), "{out}");
    }
}
