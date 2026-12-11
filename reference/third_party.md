# Third-party licences and data terms

What the repository and the packages contain or fetch that is not its own. The code of the
repository is under the MIT licence (`LICENSE`); what is listed here keeps its own terms.

## Rust dependencies

`Cargo.lock` lists them. Licences read with `cargo metadata` on 2026-11-25:

| Licence | Crates | What it asks |
|---|---|---|
| MIT and/or Apache-2.0 (most of them), ISC, Zlib, BSD-2/3-Clause, 0BSD, Unlicense | ~430 | keep their notices in what is distributed |
| Unicode-3.0 | `icu_*`, `zerovec`, `yoke`, `litemap`, `tinystr`… | keep the notice |
| BSL-1.0 | `clipboard-win`, `error-code` (Windows) | keep the notice in source copies |
| CDLA-Permissive-2.0 | `webpki-roots` (the root certificates, as data) | keep the notice |
| OFL-1.1 and Ubuntu Font Licence 1.0 | `epaint_default_fonts`: the fonts built into the program | fonts may be shipped inside a program; not sold alone, not renamed if modified |
| MPL-2.0 | `colored`, only in tests (not in the packages) | file-level copyleft on that crate's own files |
| choice that includes Apache-2.0 or MIT | `self_cell` (Apache-2.0 OR GPL-2.0-only), `r-efi` (… OR LGPL-2.1-or-later) | the permissive choice is taken |
| Apache-2.0 | `parquet` =60.2.0 (default features off, `snap` on), with `snap` (BSD-3-Clause), only in `infl-export` (`infl-cli export --parquet`), added 2026-11-30 | keep the notice |

`parquet` needs `chrono`'s `clock` feature: under feature unification every `--workspace` build
compiles `chrono` with it, so `chrono::Utc::now()` compiles in the sim crates too. The rule
"nothing below `infl-sim` touches wall-clock time" (PLAN.md §1.2) is held by review, as it always
was for `std::time`.

The packages of a release contain these crates compiled. Their notices are not gathered yet: a
tool such as `cargo about` would make the file to ship with them.

## Data in the repository

| Data | Source | Terms |
|---|---|---|
| HICPxT fixings, flash releases, published history (`data/fixings`, `scenarios/*/series.toml`, `scenario.toml`) | Eurostat | free reuse, source to be acknowledged (Eurostat copyright and licence policy; Commission Decision 2011/833/EU) |
| FRCPIxT fixings (`data/fixings/frcpixt_fr_i15.csv`) | INSEE | free reuse with the source and the date (Licence Ouverte / Open Licence 2.0) |
| Terms of government bonds (`scenarios/*/bonds.toml`) | Finanzagentur, BOE, Banco de España, Banca d'Italia, AFT | public facts; each source in the scenario's `SOURCES.md` |
| Calendar and news wire (`calendar.toml`, `news.toml`) | official calendars and press pages, each with its link | facts restated in our own words, no text copied |
| Names of real banks (`scenarios/banks.toml`) | public lists of primary dealers | names only, as a setting; no logo, figure or person, nothing they do is theirs |
| Opening curves, Brent intraday path, all prices and behaviours | **synthetic** | ours |

The provenance of every number is in `scenarios/SOURCES.md`, `scenarios/<day>/SOURCES.md`,
`scenarios/<day>/provenance.toml` and `data/fixings/SOURCES.md`.

## Voices (not in the repository, not in the packages)

`tools/fetch_voices.sh` fetches them on the user's machine, from their official pages, checked
against pinned SHA-256 ([voice.md](voice.md)).

| What | Licence | How it is used |
|---|---|---|
| Piper voices `fr_FR-siwis-medium`, `en_GB-alan-medium` | stated in each voice's `MODEL_CARD` (to read before any redistribution) | data read by Piper |
| piper-tts 1.8.0 | GPL-3.0 | installed in its own Python environment and **run as a separate process**; never linked, never shipped |
| Parakeet TDT 0.6b v3 (NVIDIA) | CC-BY-4.0 | model files read by sherpa-onnx; credit NVIDIA if ever redistributed |
| sherpa-onnx 2.0.3 | Apache-2.0 | static library linked only with the `listen` feature, which the release packages do not use |
| ElevenLabs | its terms of service | optional, paid for, with the user's own key |

## What constrains the choice of a licence

- **GPL-2.0-only is not possible** for the programs as built: several dependencies are Apache-2.0
  only (`ring` is Apache-2.0 AND ISC), which GPL-2.0 does not accept. MIT, Apache-2.0,
  MIT OR Apache-2.0 (the Rust custom), MPL-2.0, GPL-3.0 and AGPL-3.0 are all compatible.
- **Piper's GPL-3.0 does not reach the code** as long as it stays a separate process fetched by the
  user. Bundling piper-tts in a package would make that package carry GPL-3.0 terms.
- **Data are not code**: whatever licence the code gets, the Eurostat and INSEE files keep their
  own terms and their source lines; a separate statement for `data/` and `scenarios/` (e.g.
  CC-BY-4.0 for what is ours) is clearer than one licence for all.
- **The release packages** must carry the notices of the crates above (MIT, Apache-2.0, BSD,
  Unicode, OFL): not done yet.
- **Real bank names** are a matter of trademarks and fair description, not of licence: they are
  names only, and the README says that nothing they do in the game is theirs.
