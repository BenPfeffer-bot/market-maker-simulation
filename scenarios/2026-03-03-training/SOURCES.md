# Sources — scenario 2026-03-03-training (training day)

**The macro prints of this day are synthetic.** They were made up for the lesson `macro`
(« Un chiffre macro et le marché ») and were never published: no figure of `macro.toml` is a
release, no consensus is a poll. Their actuals are drawn per seed. Ben approved a training day of
synthetic prints for the lesson (phase 2 brief of the lesson), because the shipped 3 March day has no
macro print with a consensus the project may cite (`scenarios/2026-03-03/SOURCES.md`, section
"Macro prints").

The market is the one of Tuesday 3 March 2026, copied from `scenarios/2026-03-03`; the provenance
of every copied figure is in `scenarios/2026-03-03/SOURCES.md` (the "see SOURCES.md" of the copied
files means that one).

| File | From | Status |
|---|---|---|
| `macro.toml` | the macro test day `crates/infl-sim/tests/fixtures/macro_synthetic.toml`, with a training header and source | **synthetic**: eleven prints (PMI, PPI, DE and IT flashes, EA flash headline and core, wages, ECB rate, US core CPI, EIA crude stocks, ECB speech), round consensus placeholders, actuals drawn per seed |
| `scenario.toml` | `scenarios/2026-03-03/scenario.toml`: session, curves, previous Brent settlement, headlines of 07:00 and 15:00 | curves synthetic, Brent previous settlement press, headlines ours (paraphrased); new id and title; **no `[[prints]]`**: the published EA flash of 3 March (1.9% vs 1.7%) is not used, so no synthetic figure sits beside a published one. The 10:55 headline (the published consensus) is left out |
| `drivers.csv` | copied unchanged | Brent intraday anchors synthetic, 20:30 settlement press |
| `bonds.toml` | copied unchanged | bond terms public, levels synthetic |
| `frcpi.toml` | copied unchanged | synthetic |
| `platforms.toml` | copied unchanged | synthetic (D) |
| `provenance.toml` | the items of 3 March for what was copied, without the prints and the 10:55 headline | — |

Left out on purpose, all display only: `calendar.toml`, `news.toml` and `series.toml` of 3 March
tell the published releases of that day (the EA flash at 1.9%, the Italian flash at 1.6%, the
history of the HICP); beside synthetic prints they would contradict them. With `macro` on, the
generated wire tells the synthetic prints (previews with the consensus, then results), marked as
generated.
