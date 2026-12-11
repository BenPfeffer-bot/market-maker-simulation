# Sources — scenario 2026-03-03

| Item | Value | Status | Source |
|---|---|---|---|
| EA flash HICP Feb 2026, headline | 1.9% y/y (prior 1.7%) | public | Eurostat euro indicators release 2-03032026-ap, 3 Mar 2026, 11:00 CET |
| EA flash HICP Feb 2026, core | 2.4% (prior 2.2%) | public | same release |
| Consensus headline / core | 1.7% / 2.2% | public (press) | MNI median and Trading Economics consensus as reported on 3 Mar 2026; Bloomberg survey reported as "unchanged". Re-check against another public source before treating as exact. |
| Brent settlement Mon 2 Mar | 77.74 USD/bbl (+6.7%) | public (press) | Reuters coverage relayed by public outlets (e.g. Engineering News, 2 Mar 2026) |
| Brent settlement Tue 3 Mar | 81.40 USD/bbl (+3.66, +4.7%) | public (press) | Reuters coverage relayed by Yahoo Finance, 3 Mar 2026 |
| Brent intraday anchors 06:00–18:30 | 78.60 → 83.90 → 83.10 | **synthetic** | Shaped on press descriptions (gains through the European day, pared late after US naval-escort pledge). No public intraday data used. |
| Opening HICPxT ZC curve | 1y 2.45% … 30y 2.24% | **synthetic** | Inflation swap curves are paywalled. Levels placed near the pre-war 10y area (~2.1%) with a front end lifted by Monday's oil shock. To be reviewed with desk input (PLAN.md Q1, Q10) and against public cash breakevens (Bundesbank/AFT linker yields) in M11 tooling. |
| €STR zero curve | 1y 2.10% … 30y 2.85% | **synthetic** | Placeholder consistent with an ECB deposit rate of 2.00% and markets starting to price hikes. To be bootstrapped from public data in M11. |
| Headlines | 3 lines | paraphrased, **approximate times** | Written from public press summaries; never copied from wires. |
| HICPxT fixings | Eurostat | public | `data/fixings/SOURCES.md` |

## Macro calendar (`calendar.toml`, display only)

Collected on 2026-11-23 from public pages by web search and plain requests, keeping only what
was known on 3 March 2026. Every entry carries its own source. The robots.txt of every source
still cited was read again on 2026-11-25, with any rule on AI use, and allows the pages read (dmo.gov.uk,
fiscaldata and federalreserve.gov have none). Two sources were replaced that day, see "Removed" below.

- **Dates**: the issuer's or office's calendar published before 3 March where it exists (Istat,
  Finanzagentur, Banco de España for the Tesoro, MEF, NTMA, DSTA, INSEE's February release for its final,
  Destatis for the CPI final). For Eurostat, INE, INSEE industrial
  production and the other Destatis releases, the date is read on the release itself or on the office's current 2026 calendar: these
  offices schedule months ahead, but that the date was displayed on 3 March is inferred.
- **Times**: Eurostat 11:00 CET is its impartial-access protocol; Istat and the Finanzagentur
  state theirs. INSEE 08:45 is stated for the CPI; for industrial production it is inferred from
  the series' next release. US times are converted to CET (New York is CET-6 before 8 March, CET-5 after). INE,
  Destatis, ECB account and speeches: no time confirmed, so none shown.
- **Figures**: priors are the values published in the earlier release (`known_on`). Finals use the flash as
  prior. The only actual is Italy's flash HICP of 3 March (1.6%, prior 1.0%), which the panel hides until 11:00. The EA flash
  comes from `scenario.toml` (`print_id`). **No consensus**: none found in a public, reusable source (searched again for
  the IT flash on 2026-12-07, section "Macro prints").
- **Auctions**: lines and sizes only with the day they were published. Finanzagentur sizes are the outlook of 18 Dec 2025
  (reproduction permitted with source); the Spanish date of 5 March is in the Banco de España's
  calendar of 15 January; its lines are not shown (source withdrawn). US lines of 10-12 March were announced on 5 March, so their details
  stay hidden; the dates come from Treasury's auction records (`fiscaldata`), and that they were on the tentative schedule is inferred.
- **MEF**: `dt.mef.gov.it` answers 403 and was not retried. BOT 11 March and medium-long 12 March
  are read from MEF's own 2026 calendar, of which a bank serves a public copy.
- **AFT, BLS, BTP Valore**: left out. `aft.gouv.fr` and `bls.gov` refuse plain requests and were not opened; the BTP Valore dates were only seen in search results. To be entered by hand from the official pages.
- **ECB speeches**: dates from the ECB speech file. They fall inside the ECB's weekly schedule of 27 Feb, which was not
  found archived, so "known on 3 March" is inferred.

Gaps, left out because not confirmed: all French auctions (BTF, OAT); US employment and CPI; BTP Valore; PMIs and ISM (vendor or refused); US retail sales, trade,
housing and durable goods (rescheduled after the 2025-26 lapse in appropriations, announcement day not found); US
jobless claims; UK data and gilt auctions; Belgium, Finland, Portugal (an OT auction took place on 11 March, its notice
was not found) and EU-Bond auctions; DSTA bills; the German green 15y syndication priced on 3 March (mandate day not found);
other Fed and national central bank speeches; ECB quiet period; holidays. Not exhaustive. The MEF auction announcements (6 and 9 March) and
the linker sales later in March (AFT 19 March, MEF 24 March) are outside the window or not events.

Not modelled yet: national flashes released before the EA flash (France/Italy/Spain/Germany), ECB speakers, equity risk-off moves.

## Government bonds (`bonds.toml`, not traded)

Collected on 2026-11-25 by web search and plain requests to hosts whose robots.txt allows the
pages read. **Terms are real and public; every level is synthetic**: no price, yield, asset
swap or iota was taken from anywhere, not even from the public reference prices seen on the way.

| Item | Source | Status |
|---|---|---|
| Germany: ISIN, coupon, maturity, ACT/ACT ICMA (4 bonds) | Finanzagentur factsheets, one per ISIN | public, opened |
| Germany 0.10% Apr 2033: base index 104.47500, ratio 1.11937 on 6 Oct 2022 | Bundesbank tender notice of 4 Oct 2022 (search results); found again from Eurostat's indices | public |
| Germany 0.50% Apr 2030: base index | derived: 77.39993 on base 2025 (the 38 daily references and ratios of the factsheet leave 77.39991 to 77.39995), × 128.89/100.61 (HICPxT of December 2025 on both bases, Finanzagentur notice of the rebasing) | derived |
| Germany: reference index, rounding, floor, accrued | terms of issue of inflation-linked Federal securities, `Emissionsbedingungen_ILB_2013_en.pdf`, §§ 2-4 | public, opened |
| Spain 1.15% Nov 2036 | BOE-A-2026-4949 (2 March 2026): terms, ratio 1.03725 at the settlement of the auction of 5 March; ISIN in the Banco de España result (BON10032026.pdf) | public, opened |
| Spain 0.85% Jul 2037 | Banco de España, Comu2554 (2025) | public, opened |
| Spain: reference index, rounding, floor | Orden ETD/1132/2023, art. 3 (BOE-A-2023-21523) for the same family of bonds | public, opened |
| Italy 0.10% May 2033 | Banca d'Italia coupon notice of 16 Nov 2026: ISIN, dates, half-year coupon on a ratio of five decimals; base index in the Treasury's published example for 15 May 2022 (press) | public, opened / press |
| Italy 4.40% May 2033 | exchange sheet and press on the issue of 28 Oct 2022 (search results); the decree was not found | public, not opened |
| France: ISIN, coupon, maturity (7 bonds), formula, floor | AFT pages named per bond in `bonds.toml`, **read in search results only**: aft.gouv.fr refuses plain requests (403) | public, not opened |
| France: base indices | derived by the AFT's rule (daily reference of the coupon date before the first issue) from the committed fixings | derived |

Every ISIN passes its check digit (test). **To confirm by hand**: the French base indices, from
the AFT's file of indexation coefficients (2029, 2036 and 2047 are from a HICPxT series revised
since: the official Spanish coefficients of a 2017 bond are 0.15% away from what it gives); the
rounding rule on the AFT's and the MEF's pages; the Italian floor (dt.mef.gov.it refuses requests).

On 3 March 2026 the issuers had just moved to the 2025=100 references (Finanzagentur and AFT, 2
March 2026, index ratios unchanged); the sim keeps 2015=100 like its swaps. HICPxT fixings are
today's vintage (December 2025 is 128.91 here, 128.89 as first published), hence ratios about
0.02% above the official ones. FRCPIxT: `data/fixings/SOURCES.md`.

**Platforms** (`platforms.toml`): synthetic. Times, names, brokers and tenors of the auction platforms are placeholders written for the simulator; no broker's calendar, screen or report was used.

## News wire (`news.toml`, display only)

Collected on 2026-11-25 by web search and plain requests. 49 real items (47 between 07:00 and 18:30,
from 40 pages) and 13 synthetic ones (`colour`, texts beginning with "Desk talk" or "Morning list").
Each real item carries its page, publisher and time status. Texts are ours: facts restated in a line,
no sentence copied, no price of a traded market kept (official auction results are).

- **Rules of the sources**: the robots.txt of every host cited was read on 2026-11-25, for any agent, for those
  naming the agents of the assistant that collected, and for wording on AI use; pages were also searched for
  machine-readable reservations (none), and the terms of the press sites, where linked, for AI or scraping.
- **Times stated**: Eurostat and Istat 11:00 (protocol, Eurostat's page metadata); ECB publications from the
  timestamps of its publication index (interview of the chief economist 06:00, working paper 12:30, weekly
  statement 15:00); Middle East Eye entries print their time (GMT); gCaptain, Container News, DutchNews, Daily
  Sabah, Hurriyet Daily News and the New York Fed's blog from page metadata.
- **Times inferred** (`~` in the panel): Finanzagentur Bobl result 11:37 (a few minutes after the close of
  bids); UK remit 14:08 and Fed speech 14:31 (Last-Modified of the files); EIA article 15:00 (its usual hour);
  New York Fed speech 15:56 (its blog summary); US bill result 17:32 (just after the close of bids).
- **Confirmed on the official document**: the UK remit (DMO PDF, 2.2, 2.3 and 2.12) and the Bobl result
  (Finanzagentur's list of 2026 results: 3,825.32 allotted, 1,174.68 kept, of 5,000).
- **Left out on purpose**: everything public after 18:30 CET, and the Eurostat corrigendum of 4 March on weights.

Gaps: national flashes of before the day, French, Spanish, Dutch and Italian debt offices, ECB and national
central bank speakers other than the ones above, US data. Politics and energy lean on one outlet.

### Removed on 2026-11-25

- Cyprus Mail, 17 items: its terms forbid scraping, keeping copies and derived works; its figure on Cyprus was also wrong.
  The country figures now come from Eurostat's own table.
- Splash247, 3 items: its robots.txt answered 403 when read again, so its rules are not known.
- gCaptain, 6 items: copies of agency or other outlets' articles, whose rules were not read. Its own 2 articles stay.
- Container News, 2 items: only the teaser of articles for members was read.
- Calendar, Spanish lines of 5 March: the official gazette's robots.txt disallows that day's folder. Date kept from the
  Banco de España's calendar (annex 3), lines dropped.
- Calendar, UK spring forecast: gov.uk's robots.txt carries an AI notice (about another crawler), so not sure. Source
  replaced by the DMO's minutes of 20 January, which give the date.
- Never used, though front, list or article pages were requested before their AI rules were checked: the Guardian, CNBC, BBC,
  France 24, DW, Euronews. Copies deleted.
- Not read, as refused or unreadable: the IEA, OPEC, the OBR, the Council, the IAEA, the ECB's data portal, TurkStat and others.

## Published history (`series.toml`, display only)

Read on 2026-11-25 on Eurostat's Euro indicators pages, each value with its page: HICP headline and core,
flash and final from September 2025 to the flash of February 2026, and what the release of 4 February 2026
restated for December 2025 (2.0% after 1.9%); the months before September as the flash of 1 October 2025
gives them. Unemployment, retail trade and GDP from the release before 3 March only. Eurostat answered 429
after some requests: no more were sent, so PPI and the older releases of these three are missing.

## Instrument sheets

Conventions are those documented in the code with their sources; fixings as in `data/fixings/SOURCES.md`. The links of the sheets (Eurostat's
HICP pages, the ECB's TARGET page) were opened on 2026-11-25.

## FRCPI market (`frcpi.toml`, M8, header flag `frcpi`)

| Figure | Source | Status |
|---|---|---|
| FRCPIxT fixings | `data/fixings/frcpixt_fr_i15.csv`, INSEE BDM series `001763852` (see `data/fixings/SOURCES.md`); months known from the 1st of M+2 | public |
| Lag and interpolation of FR swaps | 3 months, daily interpolated as the OATi (AFT, OATi overview; GlobalCapital, *The Inflation Derivative Toolbox – Part I*). PLAN.md Q7, (D) | public practice, to confirm |
| Opening FR–EA ZC spread by tenor | synthetic: the points of `frcpi_spread` in `bonds.toml` (made up, round numbers), so that the swaps and the OATi read one FR curve; checked against the committed fixings below | synthetic |
| Latent FR–EA spread: half-life 5 days, 1.5 bp/√day | placeholders | synthetic |
| Listed tenors 2y 5y 10y 15y 20y 30y | placeholder | synthetic |

Calibration of the FR–EA spread (Python on the two committed fixings files, annualised
FRCPIxT minus HICPxT inflation): 2025-01 to 2026-01 −137 bp; 2024-01 to 2026-01 −109 bp a year;
2015-12 to 2025-12 −76 bp a year; 2010-12 to 2025-12 −58 bp a year. FR inflation was held down
in 2025 by the cut in regulated electricity prices, which a one-year swap would not price in
full again. The front end of the shipped curve (−80 bp at 1y, −50 bp at 2y) sits inside the
realised gaps; its long end (−12 bp at 10y, −5 bp at 30y) is much tighter than the 15-year
realised gap of −58 bp a year, which would argue for −25 to −30 bp. It is kept equal to
`bonds.toml` so that one FR curve prices the swaps and the OATi; both are to be settled with the
desk at once (D). No FR swap quote was read. FR ZC levels are the EA curve of `scenario.toml`
plus this spread, e.g. 10y 2.09% − 0.12% = 1.97%.

## Macro prints (`macro.toml`, header flag `macro`)

Collected on 2026-12-07. One row per print; the EA flash headline and core stay in `scenario.toml`
(first table). **No macro print this day**: `macro.toml` is empty.

| Release (calendar) | Figures | Figure source | Consensus | Status |
|---|---|---|---|---|
| IT HICP flash y/y (Feb), 11:00 | actual 1.6%, prior 1.0% (calendar row, unchanged) | Istat, *Consumer prices, February 2026, provisional data*, 3 Mar 2026 (`istat.it/en/press-release/consumer-prices-february-2026/`) | **none citable**, so it is not a print | calendar row |

Why there is no consensus for the IT flash, by the rule of "Removed on 2026-11-25" (a figure is cited
only from a page whose robots.txt and terms allow AI agents; rules checked 2026-12-07):

- Pages that report one, all left out: investingLive and TradingView (Reuters copy) disallow AI
  crawlers; Reuters forbids automated collection; VT Markets answers with a bot challenge, so its rules
  are unknown; Econoday (CME Group) forbids automated access.
- MNI's *Eurozone Inflation Preview* of 26 Feb 2026 lists three named forecasts for Italy and no
  consensus; it is a PDF on `media.marketnews.com`, whose robots.txt is refused (rules unknown), and
  MNI's own robots.txt disallows PDFs. Not used, not even as the mean of the three.
- Italian press with permissive robots.txt (LaPresse, Agrapress) reports the figure without the
  expectation; Il Sole 24 Ore, Milano Finanza and ANSA disallow AI crawlers.

Other releases of the day are auctions and the OBR forecast, which no print kind covers. The national
flashes of DE, FR, ES fell on 27 February, before the session. The read-across coefficients for later
days come from `data/calibration/` (Eurostat), method in its `SOURCES.md`.
