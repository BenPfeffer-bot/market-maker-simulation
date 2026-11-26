# Fixings sources

## `hicpxt_ea_i15.csv`

- **Series**: HICP all-items excluding tobacco (HICPxT), euro area changing composition (`EA`), not seasonally adjusted, index 2015=100. This is the reference index of EUR inflation swaps.
- **Source**: Eurostat, dataset `prc_hicp_minr` (HICP, ECOICOP ver.2, monthly), dimensions `unit=I15`, `coicop18=TOT_X_TBC`, `geo=EA`.
- **API call**: `https://ec.europa.eu/eurostat/api/dissemination/sdmx/2.1/data/prc_hicp_minr/M..TOT_X_TBC.EA?format=SDMX-CSV&startPeriod=1996-01`
- **Retrieved**: 2026-11-22. Eurostat "last update" of the dataset: 2026-11-18.
- **Raw download**: `data/cache/` (git-ignored). This file keeps only `month,index`.

### Caveats

- **Vintage**: these are today's published values, not the values as published on a given scenario day. HICP final indices are rarely revised, but scenarios should eventually record their own as-of vintage (see `FixingSeries::known_as_of` for the current approximation).
- **Rebasing**: in 2026 Eurostat moved HICP to ECOICOP ver.2 and a 2025=100 base (`unit=I25`, also in the dataset). The older dataset `prc_hicp_midx` stops at 2025-12. Swap index ratios are unchanged by rebasing apart from rounding; the 2015=100 series is kept for continuity with pre-2026 trades. The ISDA fallback for rebased indices still needs to be checked before relying on the 2025=100 series.

## `frcpixt_fr_i15.csv`

- **Series**: French consumer price index excluding tobacco, all households, France (FRCPIxT), not seasonally adjusted, index 2015=100. Reference index of the OATi. Never revised.
- **Source**: INSEE, BDM series `001763852` ("Indice des prix à la consommation - Base 2015 - Ensemble des ménages - France - Ensemble hors tabac", stopped series, last updated 2026-01-15), `https://bdm.insee.fr/series/sdmx/data/SERIES_BDM/001763852?startPeriod=2010-01`, retrieved 2026-11-25. Kept from 2010-01.
- **2026-01 is derived**: INSEE publishes it on base 2025 only, 99.57 (*Informations rapides* of 18 Feb 2026, `insee.fr/fr/statistiques/8740310`). December 2025 on that base is 99.95 (inflation reference of the OATi from 1 March 2026 in the AFT's monthly operations recap of March 2026, read in search results), so 99.57 × 119.76/99.95 = 119.30468. December on base 2015 over the average of 2025 gives the same 99.95.
- **Nothing after 2026-01**: what was known on 3 March 2026.
