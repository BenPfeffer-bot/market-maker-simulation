# Calibration sources

Public extracts read by `crates/infl-stats/examples/hicp_betas.rs`, which writes
`hicp_betas.txt`: the β_c of the national HICP flashes.
Files are the raw API answers, unmodified.

## `prc_hicp_manr.csv`

- **Series**: HICP all items (`coicop=CP00`), annual rate of change (`unit=RCH_A`), monthly, for the
  euro area changing composition (`EA`), DE, FR, IT, ES.
- **Source**: Eurostat, dataset `prc_hicp_manr` (ECOICOP ver.1; it stops at 2025-12, the 2026 rebasing
  moved HICP to `prc_hicp_minr`). Eurostat "last update": 2026-02-06.
- **API call**: `https://ec.europa.eu/eurostat/api/dissemination/sdmx/2.1/data/prc_hicp_manr/M.RCH_A.CP00.EA+DE+FR+IT+ES?format=SDMX-CSV&startPeriod=2014-12&endPeriod=2025-12`
- **Retrieved**: 2026-12-07.

## `prc_hicp_cow.csv`

- **Series**: country weights in the euro-area HICP (`statinfo=COWEA`), per mille, annual, DE, FR, IT, ES.
- **Source**: Eurostat, dataset `prc_hicp_cow`. Eurostat "last update": 2025-08-20.
- **API call**: `https://ec.europa.eu/eurostat/api/dissemination/sdmx/2.1/data/prc_hicp_cow/A.COWEA.DE+FR+IT+ES?format=SDMX-CSV&startPeriod=2015&endPeriod=2025`
- **Retrieved**: 2026-12-07.

## Method and reading

Two least squares fits of the monthly change of the EA rate, 2015-01 to 2025-12 (132 changes), and the
same without the twelve changes of 2022:

- **one country at a time** (`infl_stats::Fit`): DE 0.57, FR 0.81, IT 0.45, ES 0.37; sum 2.20;
- **the four together** with a constant (normal equations solved in the example): DE 0.37, FR 0.16,
  IT 0.23, ES 0.16, se 0.014-0.029; sum 0.92 (se 0.02). With the FR CPI instead of the FR HICP:
  0.37, 0.19, 0.23, 0.16, sum 0.95.

**Shipped: the joint fit.** Read-across adds β_c·s_c over every national flash out that day, so the
betas must add up: four surprises of +0.1 move the EA effective consensus by +0.09 with the joint
fit, by +0.22 with the univariate one, which counts the common shock once per country. The
univariate fit is the right answer for one print alone (it is E[ΔEA | Δcountry]), but it is biased
up by base effects (below) and a day of several prints would need a set per subset of countries.
The joint betas are therefore an understatement for a lone print and the consistent choice for any
day; (D).

- Each univariate β_c is 2 to 4 times the country's weight: national rates share energy and base effects, so a
  country's move says much about the others, as the spec's sanity check expects ("weight plus
  common shocks").
- The proxy overstates the response to a **surprise**: monthly changes hold base effects every
  forecaster saw coming, which are common to all countries. Surprises (actual − consensus) would be
  the right regressor, but no public history of national consensus exists. This inflates the
  univariate fit most; the joint fit, close to the weights (DE 0.37 vs 0.28, FR 0.16 vs 0.19,
  IT 0.23 vs 0.16, ES 0.16 vs 0.12), sums to 0.92 against the four countries' 0.75 of the basket
  because they also stand for the rest of the euro area.
- Leaving 2022 out: univariate, DE, FR and IT move by less than one se, ES rises by 1.5 (0.37 to 0.44); joint, every beta moves by less than 1.6 se and the sum by 0.001.
- FR CPI (the FR swaps' index, spec §2.2) uses the y/y of the FRCPIxT index of
  `data/fixings/frcpixt_fr_i15.csv`, unrounded: the published CPI includes tobacco, so this is a proxy.
