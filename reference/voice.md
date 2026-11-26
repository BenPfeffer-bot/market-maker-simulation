# Voice: the broker speaks, the player answers

The broker calls IDB prices and trades on the squawk, in figures, and aloud, in words. Both come from one call (`infl_voice::said::Said`), and a test reads them both back. Calls are derived from the market at every sim step, so the squawk is identical for a seed and a set of commands, whatever the speed. Audio is best-effort and never slows the sim. The player can speak to the brokers too: hold a key, speak, let go (below).

| Screen | Voice |
|---|---|
| `10y offer 210.25` | « dix ans, deux dix et quart offer » |
| `lifted 10y 211.125, 25 mio, seller has more?` | "ten year lifted, twenty-five million trades at eleven and an eighth, seller has more?" |

## Setup

Everything local is fetched once by a script, from the official public pages, with pinned checksums; nothing is fetched at run time, and nothing needs a key.

```sh
tools/fetch_voices.sh speak     # the broker speaks: Piper and its two voices (130 MB)
tools/fetch_voices.sh listen    # push to talk: Parakeet and sherpa-onnx (510 MB, 670 MB kept)
```

They go to `data/voices` (git-ignored). The app looks, one file at a time, in the folder of the settings (Settings > VOICE), in `INFL_VOICES_DIR`, then in `data/voices` above the current directory, above the executable, and above the sources it was built from: it can be started from anywhere.

The status line, and the top of the squawk, say who speaks: `voice: local`, `voice: ElevenLabs`, `voice: no model, see reference/voice.md`, or `voice: off` (`--voice off`).

### Sources and licences

| What | From | Licence |
|---|---|---|
| Piper voices fr_FR-siwis, en_GB-alan | huggingface.co/rhasspy/piper-voices | in each voice's `MODEL_CARD` |
| piper-tts 1.8.0 (a process of its own) | pypi.org/project/piper-tts | GPL-3.0 |
| Parakeet TDT 0.6b v3, int8 | github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models (model: huggingface.co/nvidia/parakeet-tdt-0.6b-v3) | CC-BY-4.0, NVIDIA |
| sherpa-onnx 2.0.3 | github.com/k2-fsa/sherpa-onnx | Apache-2.0 |

### ElevenLabs (optional, paid for)

Off, and its key not even read, unless **Settings > VOICE > ElevenLabs may speak** is ticked. Then `ELEVENLABS_API_KEY` is taken from the environment or from `.env` (git-ignored), and the voice id from `config/voice.toml`. It is abandoned for a call when it does not answer within 600 ms, for 30 s; the local voice takes over.

## Engines of the broker

| Order | Engine | When |
|---|---|---|
| 1 | Cache (`data/cache/voice/`, git-ignored) | the same call was synthesized before |
| 2 | ElevenLabs | turned on, a key and a voice id, no error in the last 30 s, budget left |
| 3 | Piper, kept loaded in its own process | the persona's model is found |
| 4 | Text only | nothing else |

A newer price replaces an older one that waits; a price is not said after 3 s, a trade after 8 s. Trades are said before prices, and cut one that is being said; an answer to the player cuts anything. Nothing is said while the player speaks.

## Push to talk: try it with your own voice

1. `tools/fetch_voices.sh` (both parts), then start the app with the feature: `cargo run -p infl-app --release --features listen`. The status of push to talk is in Settings > VOICE; the model takes a second or two to load.
2. **Permission**: macOS asks once whether the program that started the app (the terminal) may use the microphone. If it was refused, the microphone gives silence only: the app says so. System Settings > Privacy & Security > Microphone, allow the terminal, start it again.
3. **Hold F4** (another key: Settings > VOICE; on a Mac keyboard with media keys, Fn+F4), **wait for `● MICRO OUVERT`**, speak, let go. It works from the command bar, not while another field is typed in. The microphone is open only while the key is held (ten seconds at most), and nothing of it is written to the disk.
4. The broker **reads it back**, on the screen, on the squawk and aloud. Nothing has been sent. **Enter** (with nothing in the command bar), or F4 and "confirm" / « confirme » / « oui », sends it as if it had been typed; **Escape**, « non », or four seconds of silence, and nothing is sent. No letter answers: a command that starts with one (`yours`, `no`) is typed, and Enter within a second of a typed line ends that line, nothing more.
5. What is not certain is asked again, with what was heard. A price more than 5 bp from the mid is read back with `ATTENTION`; beyond 50 bp it is not taken. If the market moved against you in between, it is read back again.

### Phrases

French, English, or mixed. A tenor, a side, a price, and a size after "for" / « pour » (25 million if none is said).

| You say | It becomes |
|---|---|
| "ten year bid two ten and a quarter for twenty-five" | `show 10y 210.250 bid 25` (a price given to the first broker) |
| « je fais deux cent dix virgule vingt-cinq offert vingt-cinq sur le dix ans » | `show 10y 210.250 offer 25` |
| « dix ans acheteur à deux cent dix et quart, vingt-cinq millions » | `show 10y 210.250 bid 25` |
| "post ten year offer two eleven on the screen" | `offer 10y 211.000 25` (also when brokers are off, and for spreads) |
| "thirty year two forty bid, two forty-one offered, ten by ten" | `30y 240.000/241.000 10` |
| "fives tens four and a half bid for fifty" | `bid 5s10s 4.5 50` |
| "lift ten year twenty-five", "mine ten year", « je lève le dix ans », « à moi le dix ans » | `lift 10y 25` |
| "hit five year for fifty", « je tape le cinq ans pour cinquante », "yours…", « à toi… » | `hit 5y 50` |
| "deal", "take it"; "mine" / « à moi », "yours" / « à toi » alone | `deal 4`: the only open check (on that side) |
| "repeat" / « répète »; "spin"; "private" | `repeat 4`; `spin 4`; `private 4`: the only one that waits |
| "pull my ten year offer" | `cxl 12`: the only order of yours there |
| "cancel all" / « annule tout » | `cxl all` |

Prices: the figure then the eighth ("two ten and a quarter", "two oh five and three-eighths"), in decimals (« deux cent dix virgule vingt-cinq »), or without the big figure when there is a fraction ("ten and a quarter"). "two ten twenty-five" is asked again: 210 for 25, or 210.25?

### What it is worth

Measured on synthetic speech (2026-11-25): 60 phrases drawn from a seed after the grammar was frozen, by the two Piper voices, as spoken, 10% faster, and quieter with noise, so 180 recordings. How it does with a real voice is NOT known.

| | Right | Asked again | Wrong proposal |
|---|---|---|---|
| English (90) | 60 | 30 | 0 |
| French (90) | 58 | 32 | 0 |

A first drawn set gave 2 wrong proposals of 180, a second one 2 more (one with a warning): a size lost or misheard ("785 million", « 1 millions » for dix millions), and a price with its fraction run into it. Sizes outside 5 to 500 million, "million" without its number and such prices are asked again since. A wrong proposal is always possible: the read-back says exactly what would be sent (a test hears every read-back again), so it passes only if it is confirmed unheard. Wrong after a read-back that is listened to: 0 in every set. Before any of this, a spike had 27 phrases of 60 wrong and 4 to 6 silent wrong values.

Recognition of both takes: median 1.1 s on a Mac that was compiling (60 to 440 ms for one take when it was quiet).

The calls of the broker, ×1 from 08:30, 240 s, on the same busy Mac, from the call to its first audio, waiting included: median 2,035 ms with Piper run at each call, 111 ms kept loaded (95%: 4,849 and 2,198 ms).

What helps, in the measure: a size with its unit (« vingt-cinq millions »); « deux cent dix virgule vingt-cinq » rather than « deux dix et quart » in French; « le dix ans » clearly said, not « dix ans » stuck to a number.

## Use

- `cargo run -p infl-app --release` (French broker), `--voice en`, `--voice off` (no voice either way), `--persona <id>`, `--simulate-offline` (ElevenLabs behaves as unreachable).
- Command bar: `mute`, `unmute`, `voice fr`, `voice en`.
- Status line: who speaks, latency from the last call to its first audio (behind the call before it included). Hover for why an engine was skipped.
- Per-call log: next to the session journal, `runs/<journal>.voice.log` (none with journaling off) (sim time, engine, latency ms, note, text).

## Checks

- `cargo test -p infl-voice`, `cargo test -p infl-app --test voice_ui`: everything but the models and the devices. With the feature: `cargo clippy -p infl-app --all-targets --features listen -- -D warnings` (`check.sh` does not build it: it links a library that the script fetches).
- `cargo run --release -p infl-voice --features listen --example listen_measure -- --verbose`: recognition of 65 phrases by the Piper voices, three ways. Silent.
- `cargo run --release -p infl-app --example voice_demo -- --silent --seconds 120 --start 10:59 [--cold]`: latency of the calls at ×1, without playing them. Without `--silent`, they are played.
- `cargo test -p infl-voice -- --ignored live_piper`: Piper synthesis. `--ignored live_eleven`: ElevenLabs, paid for.
