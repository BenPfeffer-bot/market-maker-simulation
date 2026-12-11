# PLAN — EUR Inflation Market-Making Simulator

Working title: **Breakeven**. Status: design reference.

Conventions in this document: "BE" = breakeven (ZC swap rate unless stated), "bp8" = one eighth of a basis point (the tick), "IDB" = interdealer broker screen, "HoD" = head of desk. Each design choice lists the rejected alternative as `✗`.

---

## 0. Changes to the first design

| # | Change | Why |
|---|---|---|
| C1 | Crates prefixed `infl-` (`infl-core`, …) | A crate named `core` shadows Rust's `core` and breaks macros/derives. |
| C2 | Add `infl-sim` (orchestrator: clock, scheduler, wiring) and `infl-cli` (headless binary) | `app`, `cli` and `bot-api` must drive the exact same engine; it can't live in `app`. |
| C3 | `MarketDataSource` trait lives in `infl-market`; impls in `infl-data` | Market engine consumes the trait; network/file code stays out of the deterministic core. |
| C4 | Time acceleration is a **profile**, not a constant: auto-slowdown around scheduled prints, player-overridable | A 10h day in 30–40 min needs ~15–20×; at 20× the flash is unplayable. |
| C5 | Risk adds a **fixing exposure** view (EUR sensitivity per HICPxT reference month) on top of DV01 buckets | On a flash day the front-end risk that matters is per-fixing, not per-bucket. |
| C6 | IOTA in v1 = cash BE − ZC swap BE at linker maturity (the first definition); asset-swap-based IOTA as an M9 option | That definition is what the desk quotes; the ASW version is more rigorous but heavier. |

---

## 1. Architecture

### 1.1 Crates

| Crate | Responsibility | Depends on |
|---|---|---|
| `infl-core` | IDs, `SimTime`, `Bp8` tick type + parsing/formatting, money, tenors, calendars (TARGET), day counts, instrument definitions, `Event` enum, `Command` enum | — |
| `infl-curves` | CPI fixing history, seasonality, inflation index curve (monthly forward index), €STR discount curve, nominal govie curves; calibration | core |
| `infl-pricing` | ZCIS, spreads, flies, linkers (index ratio, real yield), nominals, cash BE, IOTA, PV01, carry & roll | core, curves |
| `infl-market` | Factor model, drivers, impact model, latent fair-value curve; `MarketDataSource` trait | core, curves, pricing |
| `infl-agents` | Archetypes, mandates, decision rules, intent log | core, pricing, market (read-only views) |
| `infl-venue` | Client RFQ engine, IDB limit order book, matching sessions, (later) auctions | core |
| `infl-risk` | Positions, DV01 buckets, fixing exposure, limits, PnL + attribution, markouts, HoD rules | core, pricing, curves |
| `infl-scenario` | Scenario schema, loader, validator, provenance | core |
| `infl-data` | `ReplaySource`, later `LiveHybridSource` (a pure queue) | core, market, scenario |
| `infl-fetch` | Public-data fetch, cache and append-only vintages (Eurostat HICPxT; later ECB, INSEE, EIA). Offline tooling: only `infl-cli` may depend on it (pinned by a test) | core |
| `infl-journal` | Append-only event store, replay reader, Parquet export | core |
| `infl-sim` | Event clock, scheduler, pacer, pause; owns world state; applies commands; emits events | all of the above except voice/app |
| `infl-voice` | `VoiceEngine` trait, phrase grammar FR/EN/mix, ElevenLabs, Piper, cache, audio output | core |
| `infl-bot-api` | `Player` trait (in-process) + JSON-over-WebSocket server for Python | core, sim |
| `infl-book` | The player's positions, average prices, PnL by line and origin, exposure, what-if, carry, from public marks | core, curves, pricing, risk |
| `infl-guide` | Tutorial lessons, tips and goals of the day, from what the player may see, and the maths lessons with engine figures; changes no event stream | core, curves, pricing, scenario, risk, implied |
| `infl-stats` | Correlation and beta with their errors, for the matrix; pure | — |
| `infl-implied` | Implied prices: forwards, spreads, flies, chains, mids, legging; pure arithmetic | core, curves |
| `infl-cli` | Headless run, CLI play (M3), determinism checks, scenario tooling (`xtask`-style subcommands) | sim, data, journal, fetch, guide |
| `infl-app` | egui + egui_dock UI | sim, voice, data, journal, guide, book |

### 1.2 Dependency graph

```
                    infl-core
       ┌──────────┬────┴─────┬───────────┬──────────┐
  infl-curves  infl-venue  infl-scenario  infl-journal  infl-voice
       │  └─ infl-implied (leaf; infl-guide and infl-app use it)
       │                       │
  infl-pricing                 │
       │                       │
  infl-market ─────────────────┤
    │      │                   │
infl-agents infl-risk      infl-data
    └──────┴──────┬────────────┘
               infl-sim
          ┌───────┼────────┐
   infl-bot-api infl-cli infl-app (+voice)
                   │
              infl-fetch (leaf, + core only)
```

Rule: nothing below `infl-sim` touches wall-clock, threads, network, or audio. `infl-fetch` is the one crate that fetches data; it hangs off `infl-cli` and neither `infl-sim` nor `infl-app` reaches it. ✗ One big crate — slower compiles, no enforced boundaries.

### 1.3 Event model

Single enum, journaled verbatim. Every event carries `seq: u64` (total order) and `t: SimTime` (ns since scenario epoch, i64).

```rust
enum Event {
    // time & macro
    SessionStart { scenario_id, seed, version },
    MarketPhase { phase },                        // pre-open, open, close, overnight
    DriverTick { driver: DriverId, value: f64 },  // Brent, Bund 10y, €STR exp., risk-off index
    MacroRelease { id, actual, consensus, prior },
    Headline { source, text, tags },
    // market state (sampled, not every internal step)
    FairCurveSnapshot { curve_id, pillars: Vec<(Tenor, f64)> },
    // venue
    RfqIn { rfq_id, client: AgentId, instr, side, size, deadline },
    RfqQuote { rfq_id, by: Party, px: Bp8 },
    RfqDone { rfq_id, winner: Party, px: Bp8, cover: Option<Bp8> },
    RfqLost { rfq_id, reason },
    IdbOrder { order_id, by: Party, instr, side, px: Bp8, size },
    IdbCancel { order_id },
    IdbTrade { trade_id, aggressor: Party, passive: Party, instr, px: Bp8, size },
    MatchSessionOpen { sess_id, instr, mid: Bp8, closes_at },
    MatchInterest { sess_id, by: Party, side, size },
    MatchResult { sess_id, fills: Vec<Fill> },
    // player & desk
    PlayerCommand { cmd: Command },               // exact input, timestamped in sim time
    CommandRejected { cmd, reason },
    LimitStatus { limit_id, usage, state },       // ok / warn / breach
    HoDMessage { text, trigger },
    // debrief-only (written to journal, hidden from UI until debrief)
    AgentIntent { agent, intent: Intent },        // view, reason, informed?, hedging?
    ImpactAttribution { trade_id, temp_bp, perm_bp },
}
```

✗ Separate streams per subsystem — total order is what makes exact replay trivial.

### 1.4 Threading

| Thread | Owns | Talks via |
|---|---|---|
| Sim (1 thread) | World state, scheduler, all RNG | `crossbeam` channel in (commands), out (events + snapshots) |
| UI (main, egui) | View models, command bar | receives `Arc<Snapshot>` via `arc-swap` + event channel; sends `Command` |
| Journal writer | File handle | event channel (bounded, sim blocks if full — never drop) |
| Audio | `cpal`/`rodio` output | queue of audio buffers |
| Voice/network | `tokio` runtime: ElevenLabs websocket, Piper subprocess | phrase requests in, PCM out |

**M4 decision:** the sim runs inside the egui frame loop (one thread): the pure pacer turns each frame's wall dt into a sim-time target and the session calls `run_until`. At ×60 that is ~60 one-second steps per wall second, negligible. Move to a dedicated thread if a later milestone needs it; `infl-app::session::Session` is the seam.

The sim never waits on UI/audio/network. ✗ async everywhere — determinism and debugging are easier with one plain sim thread.

### 1.5 Clock, pacing, pause

- Discrete-event scheduler: `BinaryHeap<(SimTime, seq, ScheduledEvent)>`; market engine also schedules its own diffusion steps (e.g. every 250 ms sim time).
- **Pacer** (in `infl-sim`, the only component reading wall time) releases sim time at `accel × wall_dt`. Acceleration = `min(player_choice, profile(t))`; the profile slows to 1–2× from T−5 min to T+10 min around each scheduled print.
- **Pause**: pacer stops releasing time; UI stays live for inspection; command bar disabled (commands rejected with `Paused`).
- Player commands are stamped with the sim time at which the sim thread dequeues them, then journaled ⇒ replay reproduces them exactly.
- Headless/bot mode: pacer replaced by "run as fast as possible" or lockstep (advance to next decision point).

---

## 2. Domain model

### 2.1 Numeric types

- `Bp8(i64)`: a rate in eighths of a bp. 2.44875% = 244.875 bp = **1959 bp8**. Exact; all quotes, orders, fills use it. Conversion to `f64` only in pricing.
- Notional: `i64` EUR. Display in mm.
- Pricing math in `f64`; comparisons always with tolerance.
- Outright prices are shown and typed in bp (decision of 2026-11-24): shown with three decimals (`244.875`); parsing accepts decimals only (decision of 2026-11-25); a short form (`244+7`, `244 7/8`) is refused with the decimals to write (**Q3**, answered). A percent typed by habit (`2.45`) is off the grid and refused. HICP prints stay in percent. ✗ `Decimal` crate for quotes: slower, and the tick grid is already integer.

### 2.2 Indices

| Index | Source | Lag / interp. (swaps) | Lag / interp. (bonds) | Notes |
|---|---|---|---|---|
| HICPxT (EA, ex-tobacco, NSA) | Eurostat `prc_hicp_midx`, all-items excl. tobacco | 3 months, **monthly, no interpolation** | 3 months, daily interpolated | Eurostat rebased the index (2025=100) in 2026 — handle rebasing via ratio-preserving chaining; verify at M1. |
| FRCPI ex-tobacco (NSA) | INSEE (series id to confirm at M8) | 3 months, interpolation **— Q7** | 3 months, daily interpolated (OATi) | |

Flash HICP (Eurostat) publishes only annual rates for headline/aggregates, not the HICPxT index; the sim converts a flash surprise into a shift of the **expected** fixing for month M; the actual index arrives with the final release (~mid-month after).

### 2.3 Instruments

| Instrument | Conventions (v1 assumptions; each to be sourced in code docs) |
|---|---|
| EUR HICPxT ZCIS | Effective T+2 TARGET; maturity = effective + N years, unadjusted; payment Mod. Following. Inflation leg `N·(I(m_end−3)/I(m_start−3) − 1)`; fixed leg `N·((1+K)^N − 1)`; single exchange at maturity; quoted K in %, bp8 tick. |
| ZC spread `AyBy` | Quoted in bp (B − A), both legs DV01-weighted by default (**Q5**: DV01-neutral vs equal notional). |
| ZC fly `AyByCy` | `2·B − A − C` in bp, DV01-weighted wings (M7). |
| FRCPI ZCIS | As HICPxT, FRCPI ex-tobacco index (M8). |
| FRCPI/HICPx spread | FR ZC − EA ZC, same tenor, bp (M8). |
| Nominal govie (OAT, Bund, BTP) | Fixed coupon ACT/ACT ICMA, annual (OAT/Bund) or semi-annual (BTP); yield-to-maturity; clean/dirty (M9). |
| Linkers OAT€i / OATi / Bund€i / BTP€i | Real coupon on indexed principal; reference index = daily interpolated (`I(m−3) + (d−1)/D·(I(m−2) − I(m−3))`), index ratio rounded per issuer rules; principal floor at par for OAT€i/OATi/BTP€i/Bund€i; coupon frequency per issuer (BTP€i semi-annual). Quoted in real yield or real clean price (M9). |
| Cash BE | Nominal yield (same issuer, maturity-matched by interpolation on the issuer's govie curve) − linker real yield, bp. Simple difference, as screens quote it; the Fisher-exact `(1+y_nom)/(1+y_real) − 1` is shown beside it on the bonds sheet (`infl_pricing::breakeven::fisher_breakeven`). |
| IOTA | Cash BE − ZCIS BE at the linker's maturity (interpolated on the swap curve), bp. Positive IOTA = linker breakeven above swaps. |

### 2.4 Trades, positions, book

```rust
struct Trade { id, t: SimTime, instr: InstrumentId, side: Side /* pay/receive inflation */,
               notional: i64, px: Bp8, counterparty: Party, venue: Venue, origin: Origin /* RFQ, IDB, session */ }
struct Position { instr, net_notional, avg_px, trades: Vec<TradeId> }  // per instrument, per strike vintage
struct Book { positions, cash_pnl, realized, limits_state }
```

Side vocabulary: **"pay" = pay fixed / receive inflation = long inflation**, as on the desk (**Q6** to confirm your desk's usage of "buy/sell inflation").

---

## 3. Market engine

### 3.1 Latent fair-value curve

The engine keeps a latent "true" HICPxT BE curve on pillars 1–30y. Observed IDB mids emerge from dealer agents quoting around it (with noise and inventory skew), so the screen ≠ the truth.

```
dBE(τ) = β_L(τ)·dL + β_S(τ)·dS + β_C(τ)·dC + Σ_d γ_d(τ)·dDriver_d + impact(τ) + ε(τ)
```

| Component | Design | ✗ Rejected |
|---|---|---|
| Factors L/S/C | Nelson–Siegel-shaped loadings, OU mean-reversion with calibrated vols (bp/day by tenor) | Full PCA on historical swap data — data is paywalled. |
| FR–EA spread factor | Separate OU factor on FRCPI curve (M8) | |
| IOTA factor | Per-issuer OU factor + supply shocks (auctions, M10) | |
| Brent beta | `γ_Brent(τ) = b0·exp(−τ/τ0) + b∞`, in bp per 1% Brent; front end high, decaying (**Q10** to calibrate magnitudes) | Constant beta — misses the curve flattening on oil shocks. |
| Flash surprise | Jump at release time: front-end fixing shift = surprise × pass-through; curve jump `κ(τ)·(actual − consensus)`, core surprise with longer-lived loading | Gradual drift — real reaction is a jump within seconds. |
| ECB expectations | Driver (€STR forwards); small negative long-end beta on hawkish shocks | |
| Risk-off | Driver; lowers BE across the curve, widens IOTA | |
| Flow impact | Propagator model, linear in DV01, spread to the other tenors by a Gaussian kernel of ln(years), split permanent/temporary with exponential decay; each client or player transfer counts once; tracked separately for attribution | Square root of the size — splitting an order multiplies it and round trips are farmable. |

### 3.2 Front end via fixings

The index curve is monthly: known fixings, then expected fixings for the next ~12 months (seasonality + driver-adjusted base-effect model), then pillars. ZC pillars give `I(m)` at pillar months; between pillars, log-index linear interpolation plus zero-sum monthly seasonal adjustment (estimated from HICPxT NSA history, 10y window, robust to 2022 outliers — choose window at M1).

### 3.3 Injecting a historical day

`ReplaySource` streams the day's **real drivers** (Brent path, prints with actual/consensus, scripted headlines with timestamps) into the engine. The inflation curve itself is **simulated** conditional on those drivers, starting from a calibrated opening curve. Same seed ⇒ same curve path; different seed ⇒ same macro day, different microstructure.

Brent intraday: only daily closes are freely public (EIA). The scenario stores public daily closes/known highs, and an intraday path built by a seeded Brownian bridge pinned to scripted anchor points at headline times. Documented as synthetic. ✗ Paid tick data — violates the public-data constraint.

---

## 4. Agents

### 4.1 Archetypes (vertical slice: first 5 + dealers)

| Archetype | Mandate | Typical instruments | Natural side | Behaviour |
|---|---|---|---|---|
| LDI pension fund | Hedge liability inflation | 15–30y ZC, later linkers | Pay (buy inflation) | Scheduled + level-triggered (buys dips in BE), large sizes, low urgency, price-sensitive, splits orders |
| Insurer ALM | Match inflation-linked liabilities | 10–30y ZC | Pay | Month/quarter-end rebalancing, medium size |
| Macro HF | Directional view on flash/oil/ECB | 2–5y ZC, 5y5y | Either | Trades ahead of/after prints; some agents are **informed** (view correlated with the actual surprise) |
| RV HF | Curve/fly/IOTA mean reversion | Spreads, flies, IOTA (later) | Either | Trades when z-score of a spread exceeds threshold; fast, price-sensitive |
| Corporate / utility | Hedge inflation-linked revenue | 5–15y ZC | Receive (sell inflation) | Rare, chunky, low price sensitivity, deadline-driven |
| Competing dealers (3–5) | Make markets, stay within own limits | All | Both | Quote IDB around own fair value with inventory skew (Avellaneda–Stoikov-style), hedge their client flow, compete with you on RFQs |
| Debt agency (M9–M10) | Issue linkers | Linkers | Supply | Auctions/syndications; moves IOTA |

### 4.2 Decision pipeline (every agent)

`mandate → view (from drivers + private signal) → instrument choice → size (risk budget) → urgency (deadline, aggressiveness) → channel (RFQ to you/competitors, IDB order, matching session)`

- Each agent has its own RNG stream (master seed + agent id) so adding an agent doesn't perturb others.
- RFQs go to N dealers (you + k competitors); client picks best price; you see "done away" with the cover level (**Q12** on what's realistically revealed).
- Matching sessions: agents submit interest if mid is within their tolerance and they have residual need.
- Logged for debrief (`AgentIntent`): view, informed or not, reason (hedge/speculate/rebalance), urgency, the RFQs/orders it generated.

✗ RL-trained agents — non-interpretable, can't explain the reveal; rules first, bots later (M12).

---

## 5. Broker voice

### 5.1 Pipeline

`Event → Phrase (deterministic text, journaled in squawk) → VoiceEngine → audio queue → speaker`.
The squawk box text is shown immediately; audio is best-effort.

### 5.2 Grammar

Phrase = template + slots, per broker persona (language: `fr`, `en`, `mix`; verbosity; habits like dropping the big figure).

| Price | EN | FR |
|---|---|---|
| 244 | "two forty-four" / "forty-four" | "deux quarante-quatre" / "quarante-quatre" |
| 244 1/8 | "forty-four and an eighth" | "quarante-quatre un huitième" |
| 1/4 | "and a quarter" | "un quart" |
| 3/8 | "and three-eighths" | "trois huitièmes" |
| 1/2 | "and a half" | "et demi" |
| 5/8 | "and five-eighths" | "cinq huitièmes" |
| 3/4 | "and three-quarters" | "trois quarts" |
| 7/8 | "and seven-eighths" | "sept huitièmes" |

Example mix: "le dix ans euro, quarante-quatre sept huitièmes, quarante-cinq et un quart, vingt-cinq par vingt-cinq". Exact habits to validate with you (**Q13–Q15**).

### 5.3 Engines, latency, cost

| Item | Decision | ✗ Rejected |
|---|---|---|
| Primary | ElevenLabs streaming, low-latency model (`eleven_flash_v2_5`), multilingual voice for mix. **M5: HTTP streaming** (`POST …/stream`, PCM 24 kHz, keep-alive) instead of WebSocket: phrases are short and complete, so WebSocket's incremental input buys nothing; measured 136–228 ms to first audio. | REST non-streaming — +300–800 ms. |
| Fallback | Piper local (FR + EN voices); mix phrases split by language segment | OS TTS — inconsistent across platforms. |
| Latency budget | Event → first audio ≤ 400 ms (ElevenLabs), ≤ 250 ms (cache hit/Piper). Measured and logged. | |
| Cache | On-disk, key = hash(engine, voice, model, text); full-phrase cache (prices repeat); pre-warm common fixed phrases ("le dix ans euro", "mine", "yours", tenors, numbers) at startup | Concatenated word fragments — choppy prosody; used only by Piper. |
| Fallback trigger | No key, network error, first-chunk timeout > 600 ms, quota reached | |
| Cost control | Token-bucket on characters/min, per-session char budget (config), dedupe, **staleness drop** (a price superseded before playback is dropped) | |
| Secrets | `ELEVENLABS_API_KEY` env var only | |

---

## 6. UI

egui + egui_dock, dark theme, monospace numerics, red/green ticks, flash on change.

| Panel | Content |
|---|---|
| Runs / curve | HICPxT ZC 1–30y: IDB bid/offer/size, your fair, change vs open; spreads row |
| IDB screen | Depth per instrument, last trades, your orders |
| RFQ blotter | Incoming RFQs with countdown, your quote, result, cover |
| Positions & risk | DV01 per bucket (2/5/10/15/20/30y) + total, limit bars, fixing exposure by month |
| PnL live | Total, realized/unrealized, attribution preview |
| Squawk | Broker text log (mirrors voice) |
| HoD chat | Head-of-desk messages, acknowledgements |
| Macro | Calendar, prints (actual vs consensus), headlines |
| Brent ticker | Spot + sparkline |
| Matching session (popup) | Mid, countdown, enter interest (M7) |
| Command bar | Always focused, history, autocomplete |

Default layout:

```
┌──────────────────────────────────────┬───────────────────────┬─────────────┐
│ RUNS / CURVE  HICPxT ZC               │ IDB 10y  depth/trades │ MACRO       │
│ 2y  231.250 / 232.000  25x25  ▲0.5    │ 244.875 25│245.250 25 │ 11:00 Flash │
│ 5y  ...                               │ 244.750 50│245.375 10 │  1.9 v 1.7  │
│ 10y ...                               │ last 245.000 mine 25  │ headlines…  │
│ spreads 2s5s 5s10s 10s30s             ├───────────────────────┼─────────────┤
│                                       │ RFQ BLOTTER           │ BRENT 77.7  │
├───────────────────┬──────────────────┤ LDI  pay 30y 50 0:12   │ ▁▂▅▇▆      │
│ RISK by bucket    │ PnL              │ RVHF 5s10s 25  done    ├─────────────┤
│ 2y  +12k ███░     │ +184k  edge 210k │                        │ HoD CHAT    │
│ 10y -40k ██████!  │ hedge -31k mkt.. │                        │ "cut your   │
│ fixings Mar Apr…  │                  │                        │  front end" │
├───────────────────┴──────────────────┴────────────────────────┴─────────────┤
│ SQUAWK  le dix ans euro, quarante-quatre sept huitièmes, quarante-cinq…      │
├──────────────────────────────────────────────────────────────────────────────┤
│ > 10y 244.875/245.25 25_                       [10:58:12  ×2  ▶]            │
└──────────────────────────────────────────────────────────────────────────────┘
```

Command bar grammar (initial, to refine with **Q3–Q4**): `10y 245/247 25` (post run), `q <rfq> 244.875` (answer RFQ), `hit 5s10s 10` / `lift 10y 25`, `mine` / `yours` (on last called price), `pause`, `x5` (acceleration), `risk`, `cxl all`.

Performance: repaint only on new snapshot or input (cap 60 fps), virtualized tables (`egui_extras::TableBuilder`), snapshots precomputed on sim thread. ✗ Retained-mode UI (iced/Slint) — egui is the choice made and fast enough with these precautions.

---

## 7. Scenarios

### 7.1 Format

One directory per day, TOML + CSV, schema-versioned:

```
scenarios/2026-03-03/
  scenario.toml     # meta, session times, opening curves, prints (actual/consensus/prior), headlines
                    # timeline, previous settlements, optional Brent bridge volatility, seed
  drivers.csv       # t, driver, value  (Brent anchors, risk-off z-score; a log bridge for Brent, an
                    # arithmetic one for a driver that can be zero or negative; anchors must be finite)
  calendar.toml     # optional macro calendar, display only
  provenance.toml   # one [[item]] per number or group: status (public/press/derived/synthetic), source,
                    # publication time (no look-ahead), retrieval, vintage, raw hash, method
  SOURCES.md        # the human story and the calibration choices
```

`infl-cli scenario validate <id|--all>` checks the files and that every number has its item. A day may vendor rows of the curves repository's snapshots under `snapshots/` (`infl-cli scenario import`, which refuses a file whose SHA-256 is not the one of the repository's `SOURCES.toml` and keeps only rows available at the open); `[[snapshot]]` entries of `provenance.toml` pin each file (repo, commit, path, SHA-256) and validate re-hashes the rows (first: `scenarios/2026-12-10`). Fixings are one shared file, `data/fixings/hicpxt_ea_i15.csv`, cut at what was known on the scenario date by the table of release dates; `infl-cli fetch hicpxt` writes dated vintages under `data/vintages/hicpxt_ea/`, which nothing reads yet. Not built: `curves_open.toml`, a per-scenario `fixings.csv`.

The journal header pins the inputs: the SHA-256 of `scenario.toml`, `drivers.csv` and the fixings visible at the scenario date. It is not in the event stream; when a re-run diverges it says whether the inputs or the engine changed, and equal streams always win. A played scenario is immutable: better data is a new id (`2026-03-03b`).

✗ RON/YAML — TOML is the Rust-native editable format; CSV for anything tabular.

### 7.2 Add-a-day pipeline (M11 tool, manual before)

1. `infl-cli scenario new 2026-03-31` → skeleton.
2. `fetch`: Eurostat HICPxT vintage, ECB €STR and AAA yield curve, EIA Brent daily, AFT/Finanzagentur linker data → cached under `data/cache/` (git-ignored), derived tables committed with provenance.
3. Human fills consensus, headlines with times, agent mix.
4. `calibrate`: opening ZC curve from public anchors (cash BE from public linker/nominal yields − assumed IOTA; ECB-published market-based measures for 5y5y), documented in `SOURCES.md`.
5. `validate` + headless smoke run.

### 7.3 Candidate days

**Decision (2026-11-22): first scenario = Tue 3 Mar 2026.** The other two stay as the next library entries.

| Day | Flash | Brent | Why it's a good first day | Risk |
|---|---|---|---|---|
| **Tue 3 Mar 2026** (recommended) | Feb HICP flash 1.9% vs ~1.7% expected (upside), core 2.4% | Day after Mon 2 Mar: +6.7% close (intraday +13%) on US/Israel strikes on Iran; ~$78–80 | Clean consensus surprise + regime break in oil; front end reprices hard; one print, readable | Intraday Brent of Mar 3 itself less documented |
| Tue 31 Mar 2026 | Mar flash 2.5% vs 2.6% expected (miss), core 2.3% | ~$110+, record monthly gain >50% | Conflict: headline miss vs oil up; quarter-end LDI/insurer flows | Very high level makes calibration harder |
| Thu 30 Apr 2026 | Apr flash 3.0% in line, core 2.2% below | Intraday >$126, post-war high | Extreme oil day + soft core + weak Q1 GDP same day | Too many events for a first scenario; maybe ECB-meeting overlap to check |

Public sources: Eurostat euro indicators releases (flash 2-03032026, 2-31032026, 2-30042026 and finals), Eurostat `prc_hicp_midx`, ECB Data Portal (€STR, AAA yield curves), EIA Brent daily spot, INSEE CPI releases, AFT and Finanzagentur linker pages, press reports for consensus (Bloomberg/Reuters polls as reported by public news). Consensus figures above come from public press and must be double-checked when building the scenario.

---

## 8. Milestones

| M | Scope | Acceptance (what you can do) |
|---|---|---|
| **M0** | Workspace, all crates as stubs, `cargo test/clippy -D warnings/fmt` script + GitHub-Actions-ready config, `.gitignore` (`.env`, `data/cache`, `target`) | `./check.sh` green; `cargo run -p infl-cli -- --version`. |
| **M1** | `Bp8` + parsing; TARGET calendar; HICPxT fixings loader; seasonality; €STR curve; ZCIS pricer, PV01, carry; golden tests | `infl-cli price zcis 10y 244.875 25mm` prints PV, PV01, carry; ≥ 30 golden tests vs hand-computed cases. |
| **M2** | Factor model, drivers, impact, `ReplaySource`, scenario v1, headless log | `infl-cli run 2026-03-03 --seed 42` prints curve at each minute; flash jump visible at 11:00; same seed ⇒ identical output hash. |
| **M3** | RFQ engine, IDB book, dealers + 5 client archetypes, player book/risk/limits, journal, CLI play | Play a full day in the terminal: answer RFQs, hit/lift IDB, see risk & PnL; journal replays to identical state. |
| **M4** | egui app, docked panels, command bar, pause/accel profile, HoD scripted messages | Play the day on screen at ×1–×60, pause to inspect, layout persisted. |
| **M5** | Voice: grammar FR/EN/mix, ElevenLabs streaming, cache, Piper fallback, cost limits | Hear prices in your chosen persona; unplug network → Piper takes over without stalling the sim. |
| **M6** | Debrief: PnL attribution, accelerated replay with book overlay, agent reveal, markouts | After close: attribution table sums to total PnL (± rounding), replay at ×100, "who was informed" view, markout chart per flow. **End of vertical slice.** |
| M7 | Flies, matching sessions popups | Join a session, enter interest, see fills at session end. |
| M8 | FRCPI curve, FR/EA spread | Quote FR ZC and FR–EA spread, risk per index. |
| M9 | Nominals, linkers, cash BE, IOTA, repo | Price OAT€i/Bund€i/BTP€i; IOTA panel; hedge swaps with linkers. |
| M10 | Linker auctions (AFT, Finanzagentur), price auctions | Auction day: supply cheapens linkers, IOTA reacts; bid in auction. |
| M11 | Scenario tooling + `LiveHybridSource` | Add a new day in < 1h following the pipeline; live Brent drives a simulated curve. |
| M12 | Bot API, Parquet export, example rule-based MM bot | Bot plays the day headless; Python reads Parquet; bot PnL comparable in debrief. |

---

## 9. Risks & open questions

### 9.1 Questions open to desk knowledge

1. Typical IDB bid/offer per tenor (2/5/10/15/20/30y) in HICPxT ZC, calm vs volatile day?
2. Typical sizes per tenor (IDB clips, client RFQs), and "25 par 25" meaning in EUR mm?
3. How do traders type/say eighths in practice? Typed: decimals only, `244.875` (decision of 2026-11-25).
4. Which commands/words do you use daily (`mine`, `yours`, `given`, `taken`, `off`, `refer`…)?
5. Spreads/flies: DV01-neutral or same notional? Quoted in bp with eighths?
6. Desk vocabulary: "buy/sell inflation" vs "pay/receive"?
7. FRCPI swaps: interpolated or not in the interbank market?
8. Do brokers quote spreads at a fixed level (e.g. "5s10s at 12") and how are legs priced?
9. Which matching sessions exist (instruments, frequency, duration), and how is the mid set?
10. Order of magnitude of 2y and 10y BE move for a 10% Brent move, and for a 0.1pp flash surprise?
11. Typical limits for a junior/senior EUR inflation trader (DV01 per bucket, stop-loss)?
12. On RFQs, what does the dealer learn when losing (cover? "done away" only)?
13. Broker voice habits: big figure dropped? "par" vs "by"? Order: bid first?
14. How much FR/EN mixing is realistic, per broker?
15. Which events drive HoD interventions in real life (pre-flash, limit usage, P&L drawdown)?

### 9.2 Technical risks

| Risk | Mitigation |
|---|---|
| egui slowness with many large tables | Virtualized tables, repaint on change, snapshot diffing; profile in M4 |
| Audio latency / stalls | Squawk text first; staleness drop; separate audio thread; Piper fallback |
| TTS cost | Char budget + cache + Piper; mute modes |
| Cross-platform float determinism (libm differences) | Determinism guaranteed per platform+build; use `libm` crate for `exp/ln/pow` in sim if cross-platform replay is needed |
| Calibration without paid data looks unrealistic | Anchor on public cash BEs and ECB-published measures; desk review of levels (Q1, Q10) |
| Scope creep | Each milestone playable; vertical slice frozen at M6 |
| HICP rebasing / vintages | Store fixings with vintage date; tests on rebased series |

---

## 10. Testing strategy

| Type | What | Where |
|---|---|---|
| Golden pricing | Hand-computed ZCIS PV/PV01, index ratios, linker yields, cash BE, IOTA; each case documents its derivation and source | `infl-pricing/tests/golden/*.toml` |
| Property tests | `Bp8` parse/format round-trip, bp8 arithmetic, calendar rolls | `proptest` |
| Determinism | Run scenario twice with same seed and scripted commands ⇒ identical journal hash; replay journal ⇒ identical final book | `infl-sim/tests/determinism.rs`, CI |
| Agent sanity | LDI never sells inflation (the model has no rebalancing, the one case where it would); informed macro HF flow marks out better than uninformed over held-out seeds (30 min, fill price against the latent fair); dealer inventory bounded | LDI: `infl-agents/tests/sanity.rs`; the other two need a session: `infl-sim/tests/agent_sanity.rs` |
| Market sanity | Flash surprise sign ⇒ front-end move sign; Brent beta decays with tenor; no NaN over 1000 seeded days (20 in `check.sh`, 1000 `#[ignore]`) | `infl-market/tests/sanity.rs`, engine alone with made-up inputs; the session without a player: `infl-sim/tests/market_sanity.rs` |
| Attribution | Components sum to total PnL within tolerance | `infl-risk/tests` |
| UI smoke | App starts headless (egui test harness / `egui_kittest`), loads scenario, processes 1 min of sim, renders every panel | `infl-app/tests` |
| Voice | Verbalisation table tests FR/EN/mix; fallback triggered on simulated timeout | `infl-voice/tests` |

---

Open: the questions of §9.1. Scenario day decided (§7.3).
