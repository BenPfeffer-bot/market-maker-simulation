# market-maker-simulation

A game of market making in EUR inflation swaps. You are a trader on an inflation desk on one
real day, 3 March 2026, the day of the euro-area flash HICP for February: you quote clients who
ask for prices, trade with five other dealers through interdealer brokers, keep your risk inside
your limits, and see after the close where your PnL came from and who was behind each flow.

It is a simulation. The day's public facts (the flash print and its time, the oil move, the
calendar, the news, the terms of the bonds) are real and sourced; the curves, every price, every
other trader and every client are made up.

## What is in it

- HICPxT zero-coupon swaps from 1y to 30y, their spreads (2s5s, 5s10s…), implied forwards and
  flies; government linkers on a reading sheet.
- An interdealer screen with bids and offers, brokers who call prices aloud (French or English),
  check orders, run auctions and platforms; client RFQs with a deadline.
- Risk by bucket, limits, a head of desk who warns, a PnL at the mid and an exit PnL.
- A debrief: attribution of the PnL, markouts of every flow, which agents were informed, replay.
- A tutorial in French (`infl-cli guide`), and the same day in a terminal (`infl-cli play`).
- Deterministic: one seed and the same commands give the same day, and every session is journaled
  and can be replayed.

## Build and run

Rust stable (installed by `rustup`; `rust-toolchain.toml` names it). On Linux, the ALSA headers:
`sudo apt-get install libasound2-dev pkg-config`.

```sh
cargo run -p infl-app --release            # the desk
cargo run -p infl-cli --release -- play 2026-03-03    # in a terminal; `help` once started
cargo run -p infl-cli --release -- guide 2026-03-03   # with the tutor (French)
cargo run -p infl-cli --release -- run 2026-03-03 --every-min 30   # headless, the curve
./check.sh                                 # formatting, lints, tests
```

Journals go to `runs/` in the folder you start from; `infl-cli replay <journal>` checks one and
`infl-cli debrief <journal>` explains it.

### From a release package

Unpack it anywhere and start `infl-app` (or `infl-cli`) from it: the programs read the
scenarios, fixings and configuration next to themselves. The packages are **not signed**:

- **macOS** says that Apple could not verify that "infl-app" is free of malware, and does not
  open it. Open it once from **System Settings > Privacy & Security > Open Anyway**, or remove the
  quarantine of the unpacked folder: `xattr -dr com.apple.quarantine <folder>`.
- **Windows** SmartScreen says "Windows protected your PC": **More info > Run anyway**.
- **Linux** needs ALSA (`libasound2`), OpenGL and X11 or Wayland.

Check a download against `SHA256SUMS` of the release.

## Keyboard (desk)

Everything is typed in the command bar (`help` lists the commands); the keys below are the
defaults, changed in Settings.

| Key | |
|---|---|
| F8 | pause / resume |
| F7 / F10 | slower / faster (×1 to ×60; slowed down around prints) |
| F2 / F3 | to a broker: deal (or spin) / repeat (or private) |
| F4 (held) | speak to the brokers (a build with `--features listen` and its model, see the voice) |
| Cmd/Ctrl + , | settings |
| Cmd/Ctrl + 1, 2, 3 | workspaces |
| Cmd/Ctrl + N | new window |

A few commands: `q 12 244.875` (quote RFQ 12), `bid 10y 244.875 25`, `lift 10y 25`,
`hit 5s10s 25`, `int 10y buy 25` (auction), `show 10y 245 bid 25` (to a broker), `cxl all`.
Prices are in bp with decimals on the eighth; sizes in EUR mm; buy = buy inflation (pay fixed).

## Voice (optional)

Calls are shown as text without anything installed. To hear them, `tools/fetch_voices.sh speak`
fetches a local voice (Piper); ElevenLabs can be used with your own key, from the environment
only (`ELEVENLABS_API_KEY`, see `.env.example`). Details: [reference/voice.md](reference/voice.md).

## Data and what is fictional

| | Status |
|---|---|
| HICPxT fixings, flash HICP of 3 March 2026 and its history | public, Eurostat |
| French CPI ex-tobacco | public, INSEE |
| Brent settlements, calendar, news wire, bond terms | public, each with its source; news restated in our own words |
| Opening swap and €STR curves, intraday Brent path, all prices | synthetic |
| Dealers, clients, brokers, their behaviours, limits and flows | fictional |
| Bank names | six invented ones, and names of real banks taken from public lists of primary dealers, used as a setting only: nothing a bank does in the game is what it does |

Provenance of every number: `scenarios/SOURCES.md`, `scenarios/2026-03-03/SOURCES.md` and
`data/fixings/SOURCES.md`. Placeholder parameters: [reference/assumptions.md](reference/assumptions.md).
Licences of the data, the dependencies and the voices: [reference/third_party.md](reference/third_party.md).

## Disclaimer

This is a game and a teaching tool. Nothing in it is investment advice or a recommendation, and
its prices are not market prices. It is not affiliated with, endorsed by or connected to any bank,
broker, exchange, data vendor or other firm, whether named in it or not.

## Design

[PLAN.md](PLAN.md) (architecture and conventions), [CONTEXT.md](CONTEXT.md) (desk vocabulary),
[reference/](reference) (assumptions, voice, bonds, broker protocol).

## Licence

The code is under the [MIT licence](LICENSE). The data and the voice models keep their own terms, listed in [reference/third_party.md](reference/third_party.md).
