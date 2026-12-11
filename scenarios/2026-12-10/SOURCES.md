# Sources — scenario 2026-12-10

Thursday 10 December 2026, a day with no scheduled euro-area print. The first day whose opening
curves come from data rather than from hand-set numbers: the snapshots of the curves repository
(main at `7df1337`), observation tables built from public
sources (Bundesbank, Banco de España, ECB, Eurostat via iice). Everything they do not cover is
done as in `scenarios/2026-03-03`.

## Vendored snapshots (`snapshots/`, pinned by `[[snapshot]]` in `provenance.toml`)

Rebuilt on 2026-12-11 at `7df1337` (`breakeven build`, `zc_curve build`, `egb build`) from the
raw cache of that repository (`vintage` 2026-12-11 in the rows); no new download. Each file was
imported with `infl-cli scenario import 2026-12-10 --from <repo>/data/snapshots --file <f> --series …`,
which checks the file's SHA-256 against the repository's `SOURCES.toml` and keeps, per series,
the latest row available at the 07:00 CET open (no look-ahead). Rows are verbatim.

| File | Rows kept | As of | Public source behind it | Status |
|---|---|---|---|---|
| `hicpxt_zc_synth_curve.csv` | ZC 1y 2y 5y 10y, and their `extrap` flags | 9 Dec close | Bund€i cash breakevens (Bundesbank prices and Svensson curve), HICPxT seasonality from Eurostat fixings | **synthetic**: no public ZCIS quote exists; it is the cash breakeven with ι = 0 |
| `breakeven_observations.csv` | `be_zc_de_5y`, `be_zc_de_10y` | 9 Dec close | Bundesbank linker prices and Svensson curve | derived (public) |
| `bund_curve_observations.csv` | `bund_zc_{1,2,3,5,7,10,15,20,30}y`, continuous | 9 Dec close | Bundesbank Svensson parameters | derived (public) |
| `egb_spreads_observations.csv` | `spread_es_de_10y` (4 Dec, out 9 Dec), `spread_fr_de_10y_m`, `spread_it_de_10y_m` (October 2026, out 15 Nov) | as stated | Banco de España daily yields; ECB convergence yields (monthly) | derived (public) |

Not vendored, not used: the forwards (1y1y, 2y3y, 5y5y) and carry/roll files, and the par yields.

The curves repository is private, so a reader of this tree cannot resolve `7df1337`. Its snapshots are
not committed there either (`data/` is git-ignored): the
`sha256` of `provenance.toml` can be checked only by rebuilding at `7df1337` from the raw cache.
`infl-cli scenario validate` re-hashes the vendored rows and refuses any row available after the
open.

## Inputs of the day

| Input | How | Status |
|---|---|---|
| HICPxT ZC 1y 2y 5y 10y | the snapshot's synthetic curve: 2.103 2.103 2.080 2.086%; 1y and 2y are flat from the shortest Bund€i (`extrap` = 1) | **synthetic** |
| HICPxT ZC 3y 4y 7y | linear in rate between those pillars | **synthetic** |
| HICPxT ZC 12y to 30y | the snapshot's 10y plus the 3 March curve less its own 10y (+3, +7, +12, +14, +15 bp): no Bund€i past 2046 to anchor them | **synthetic** |
| €STR zero curve | Bund zero rate less the 3 March synthetic Bund z-spread (0 bp to 2y, 8 at 5y, 20 at 10y, 45 at 30y): Bunds price on the snapshot, the Bund–swap spread stays the placeholder of 3 March | derived from the snapshot and a synthetic spread |
| Bund z-spread (`bonds.toml`) | that of 3 March, kept | synthetic |
| FR, IT, ES z-spreads | Germany plus the 3 March spread to Germany, scaled so that its 10y is the snapshot's (FR 147.4 bp, IT 126.4, ES 45.9; scale 2.680, 2.298, 1.313). The 10y comes from the snapshot, the term structure is synthetic: scaling widens the short end too (FR 2y 25 → 67 bp) and the long French end (30y 214 bp over Bund) is likely too wide. A shift instead (10y of the snapshot less 10y of 3 March) would give FR 30y about 172 bp. To the desk (D), `reference/assumptions.md` | derived 10y, synthetic shape |
| Bund€i iota (`bonds.toml`) | 0 bp at 5y and 10y: the snapshot's ZC curve less its breakevens is 0.0 bp at both, so Bund€i price on the published breakevens (test `the_snapshot_day_prices_on_its_snapshots`, within 4 bp) | derived |
| Other iotas, repo, pass-through | those of 3 March | synthetic |
| Bond terms | those of 3 March (`scenarios/2026-03-03/SOURCES.md`), less the OATi 2036 | public |
| Brent | flat at 77.74 (3 March's previous settlement) with the seeded bridge; no Brent figure of December read, no previous settlement shown | **synthetic** |
| Prints, headlines, news, calendar, macro, series | none: nothing collected for this day | — |
| Platforms (`platforms.toml`) | those of 3 March | synthetic |
| HICPxT fixings | `data/fixings/hicpxt_ea_i15.csv`, cut at what was known on 10 Dec (last: October 2026, out 18 Nov) | public |

## Gaps

- **No FRCPIxT after January 2026** in `data/fixings/frcpixt_fr_i15.csv`: the OATi 2036 (FRCPIxT) is
  left out of `bonds.toml`, and the day has no `frcpi.toml`, so no FR ZC or FR–EA lines. Extending
  the French fixings (base 2025 chained to 2015) would bring both back.
- **€STR** is not in the snapshots; the Bund–€STR spread is the placeholder of 3 March. Its 1y
  (2.986%) is the Svensson 1y, loosely fitted below 2y, and it sets the repo too (repo = €STR):
  not checked against the €STR fixing or the ECB deposit rate of December 2026.
- **No consensus or print** was collected: a quiet day by construction, not a record of the day.
