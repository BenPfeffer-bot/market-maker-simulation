//! `infl-cli chart`: a journal as an HTML page of charts.
//!
//! Fixture `tests/fixtures/before_inputs.jsonl` (scenario 2026-03-03, 2026-03-03T00:00Z =
//! 1772496000 s): six Brent ticks 07:00:00–07:00:30 (79.48 79.47 79.48 79.5 79.48 79.46), all in
//! the 07:00 bar (1772496000 + 25200 = 1772521200): O 79.48 H 79.5 L 79.46 C 79.46.
//! One 10Y IDB print at 07:00:20 (1772521220), px 1676 Bp8 = 1676/8 = 209.5 bp = 2.095 %.

use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

/// Charts `journal` and returns the command's stdout and the page.
fn chart(journal: &Path) -> (String, String) {
    let out = journal.with_extension("html");
    let o = Process::new(env!("CARGO_BIN_EXE_infl-cli"))
        .arg("chart")
        .arg(journal)
        .arg("--out")
        .arg(&out)
        .current_dir(root())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let page = std::fs::read_to_string(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    (String::from_utf8_lossy(&o.stdout).into_owned(), page)
}

fn fixture() -> String {
    std::fs::read_to_string(root().join("crates/infl-cli/tests/fixtures/before_inputs.jsonl"))
        .unwrap()
}

fn tmp(name: &str, text: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn a_journal_charts_to_one_html_page() {
    let (_, page) = chart(&tmp("chart_whole.jsonl", &fixture()));
    assert!(page.contains("const brent = [[1772521200,79.48,79.5,79.46,79.46]];"));
    assert!(
        page.contains("const fair = [[1772521200,2.09]];"),
        "fair 10Y at 07:00"
    );
    assert!(page.contains("const prints = [[1772521220,2.095]];"));
    assert!(page.contains("lightweight-charts@5.3.0"));
    assert!(page.contains("attributionLogo: true"));
    assert!(page.contains("https://www.tradingview.com/"));
}

/// The fair curve is debrief-only: a journal without its trailer (a game still running) hides it.
#[test]
fn a_cut_journal_charts_without_the_fair() {
    let text = fixture();
    let cut = &text[..text.rfind("{\"Trailer\"").unwrap()];
    let (out, page) = chart(&tmp("chart_cut.jsonl", cut));
    assert!(out.contains("note: no trailer"), "{out}");
    assert!(page.contains("const fair = [];"));
    assert!(page.contains("const prints = [[1772521220,2.095]];"));
}

/// The header is not hashed: a journal from someone else may carry any scenario id.
#[test]
fn the_scenario_id_is_escaped_in_the_page() {
    let text = fixture().replacen("2026-03-03", "</title><script>x&y</script>", 1);
    let (_, page) = chart(&tmp("chart_hostile.jsonl", &text));
    assert!(!page.contains("<script>x"));
    assert!(page.contains("&lt;/title&gt;&lt;script&gt;x&amp;y&lt;/script&gt; seed 7"));
}
