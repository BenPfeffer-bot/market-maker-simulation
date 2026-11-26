//! Measures push to talk on synthetic speech (the two Piper voices): what is recognised, what is
//! understood, what would be proposed, and what is wrong once read back.
//!
//! `cargo run --release -p infl-voice --features listen --example listen_measure -- [--verbose]`
//! - `--held-out <seed>`: 60 phrases drawn from a seed, that the grammar was not written against.
//!
//! Synthetic speech is not a trader's: the figures are optimistic or pessimistic in unknown
//! ways. Nothing is played, no microphone is opened.

use std::time::Instant;

use infl_core::{Bp8, Side, SpreadId};
use infl_voice::Lang;
use infl_voice::engine::VoiceEngine;
use infl_voice::hear::phrase::{Ask, Heard, Quoted, Target, Unsure, hear, hear_all};
use infl_voice::hear::readback::{Desk, Question, Waits, propose};
use infl_voice::home::Voices;
use infl_voice::listen::{RATE, Recogniser, second_take, to_rate};
use infl_voice::parakeet::Parakeet;
use infl_voice::piper::PiperWorker;

/// Language of the voice, phrase, the line it should become ("yes", "no" for answers).
const PHRASES: &[(Lang, &str, &str)] = &[
    (
        EN,
        "ten year bid two ten and a quarter for twenty-five",
        "show 10y 210.250 bid 25",
    ),
    (EN, "ten year two eleven bid", "show 10y 211.000 bid 25"),
    (
        EN,
        "five year offer two oh five and three-eighths",
        "show 5y 205.375 offer 25",
    ),
    (
        EN,
        "I'm bid two hundred and ten and a half in the ten year",
        "show 10y 210.500 bid 25",
    ),
    (
        EN,
        "seven year offered at one ninety-eight and seven-eighths for ten",
        "show 7y 198.875 offer 10",
    ),
    (
        EN,
        "two year one ninety-five point two five bid for fifty",
        "show 2y 195.250 bid 50",
    ),
    (
        EN,
        "thirty year offer two forty and five-eighths for ten",
        "show 30y 240.625 offer 10",
    ),
    (
        EN,
        "twelve year bid two twelve and an eighth, twenty-five million",
        "show 12y 212.125 bid 25",
    ),
    (
        EN,
        "twenty year two thirty offer for fifteen",
        "show 20y 230.000 offer 15",
    ),
    (
        EN,
        "fifteen year bid two nineteen and three-quarters for twenty",
        "show 15y 219.750 bid 20",
    ),
    (
        EN,
        "one year offered at one ninety and a quarter for one hundred",
        "show 1y 190.250 offer 100",
    ),
    (
        EN,
        "three year bid one ninety-seven for twenty-five",
        "show 3y 197.000 bid 25",
    ),
    (
        EN,
        "ten year ten and a quarter bid for fifty",
        "show 10y 210.250 bid 50",
    ),
    (
        EN,
        "my ten year offer is two eleven and a half",
        "show 10y 211.500 offer 25",
    ),
    (
        EN,
        "bid two oh four and seven-eighths five year for seventy-five",
        "show 5y 204.875 bid 75",
    ),
    (EN, "lift ten year twenty-five", "lift 10y 25"),
    (EN, "lift the ten year for fifty", "lift 10y 50"),
    (EN, "hit the five year for fifty", "hit 5y 50"),
    (EN, "hit ten year twenty-five", "hit 10y 25"),
    (EN, "mine ten year for twenty-five", "lift 10y 25"),
    (EN, "yours seven year for ten", "hit 7y 10"),
    (
        EN,
        "thirty year two forty bid, two forty-one offered, ten by ten",
        "30y 240.000/241.000 10",
    ),
    (
        EN,
        "ten year two ten, two eleven, for twenty-five",
        "10y 210.000/211.000 25",
    ),
    (
        EN,
        "fives tens four and a half bid for fifty",
        "bid 5s10s 4.5 50",
    ),
    (EN, "lift fives tens for twenty-five", "lift 5s10s 25"),
    (EN, "deal", "deal 4"),
    (EN, "mine", "deal 4"),
    (EN, "take it", "deal 4"),
    (EN, "repeat", "repeat 4"),
    (EN, "spin", "spin 5"),
    (EN, "private", "private 5"),
    (EN, "cancel all", "cxl all"),
    (EN, "pull my ten year offer", "cxl 12"),
    (EN, "confirm", "yes"),
    (EN, "no", "no"),
    (
        FR,
        "je fais deux cent dix virgule vingt-cinq offert vingt-cinq sur le dix ans",
        "show 10y 210.250 offer 25",
    ),
    (
        FR,
        "dix ans deux dix et quart acheteur pour vingt-cinq",
        "show 10y 210.250 bid 25",
    ),
    (FR, "dix ans deux onze acheteur", "show 10y 211.000 bid 25"),
    (
        FR,
        "cinq ans vendeur à deux zéro cinq trois huitièmes pour cinquante",
        "show 5y 205.375 offer 50",
    ),
    (
        FR,
        "cinq ans vendeur à deux cent cinq trois huitièmes pour cinquante",
        "show 5y 205.375 offer 50",
    ),
    (
        FR,
        "sept ans un quatre-vingt-dix-huit sept huitièmes vendeur",
        "show 7y 198.875 offer 25",
    ),
    (
        FR,
        "sept ans cent quatre-vingt-dix-huit virgule cinq vendeur pour dix",
        "show 7y 198.500 offer 10",
    ),
    (
        FR,
        "acheteur à deux cent dix et demi sur le dix ans pour vingt-cinq millions",
        "show 10y 210.500 bid 25",
    ),
    (
        FR,
        "douze ans offer deux cent douze et un huitième",
        "show 12y 212.125 offer 25",
    ),
    (
        FR,
        "dix ans bid deux cent dix et quart en vingt-cinq",
        "show 10y 210.250 bid 25",
    ),
    (
        FR,
        "trente ans acheteur à deux cent quarante trois quarts pour dix millions",
        "show 30y 240.750 bid 10",
    ),
    (
        FR,
        "deux ans vendeur à cent quatre-vingt-quinze virgule vingt-cinq pour cinquante",
        "show 2y 195.250 offer 50",
    ),
    (
        FR,
        "quinze ans acheteur à deux cent dix-neuf virgule soixante-quinze pour vingt millions",
        "show 15y 219.750 bid 20",
    ),
    (
        FR,
        "vingt ans offert à deux cent trente virgule cent vingt-cinq pour quinze millions",
        "show 20y 230.125 offer 15",
    ),
    (
        FR,
        "je suis acheteur du trois ans à cent quatre-vingt-dix-sept pour vingt-cinq millions",
        "show 3y 197.000 bid 25",
    ),
    (FR, "je lève le dix ans, vingt-cinq", "lift 10y 25"),
    (
        FR,
        "je lève le dix ans pour cinquante millions",
        "lift 10y 50",
    ),
    (
        FR,
        "je tape le cinq ans pour cinquante millions",
        "hit 5y 50",
    ),
    (FR, "je tape le dix ans pour dix millions", "hit 10y 10"),
    (
        FR,
        "à moi le dix ans pour vingt-cinq millions",
        "lift 10y 25",
    ),
    (
        FR,
        "trente ans deux cent quarante, deux cent quarante et un, dix millions",
        "30y 240.000/241.000 10",
    ),
    (FR, "deal", "deal 4"),
    (FR, "à moi", "deal 4"),
    (FR, "répète", "repeat 4"),
    (FR, "spin", "spin 5"),
    (FR, "annule tout", "cxl all"),
    (FR, "oui", "yes"),
    (FR, "confirmé", "yes"),
    (FR, "non", "no"),
    (FR, "annule", "no"),
];
/// Phrases the grammar was not written against: desk templates with drawn values.
fn held_out(mut seed: u32) -> Vec<(Lang, String, String)> {
    use infl_voice::words::{number, price, size_mm, tenor};
    let mut draw = |n: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % n
    };
    let mut out = Vec::new();
    for k in 0..60 {
        let lang = if k % 2 == 0 { EN } else { FR };
        let years = [1, 2, 3, 5, 7, 10, 12, 15, 20, 30][draw(10)];
        let t = infl_core::Tenor::years(years).unwrap();
        let instr = infl_core::Instrument::HicpZc(t);
        let mid = Market.mid(Target::Outright(instr)).unwrap();
        let px = Bp8((mid * 8.0) as i64 - 24 + draw(48) as i64);
        let mm = [5, 10, 15, 20, 25, 50, 75, 100][draw(8)];
        let bid = draw(2) == 0;
        let side = if bid { "bid" } else { "offer" };
        let (name, level, size) = (tenor(t, lang), price(px, lang), size_mm(mm, lang));
        let count = number(mm as u32, lang);
        let (whole, rest) = (px.0 / 8, px.0 % 8);
        let plain = number(whole as u32, lang);
        let decimals = number([0, 125, 25, 375, 5, 625, 75, 875][rest as usize], lang);
        let level = match (lang, draw(2), rest) {
            (FR, 0, 0) => plain,
            (FR, 0, _) => format!("{plain} virgule {decimals}"),
            _ => level,
        };
        let shown = format!("show {instr} {px} {side} {mm}");
        let traded = format!("{} {instr} {mm}", if bid { "hit" } else { "lift" });
        let fr_side = if bid { "acheteur" } else { "vendeur" };
        let (text, want) = match (lang, (k / 2) % 6) {
            (EN, 0) => (format!("{name} {side} {level} for {count}"), shown),
            (EN, 1) => (format!("{name} {level} {side}, {size}"), shown),
            (EN, 2) => (
                format!("I show {level} {side} in the {name} for {size}"),
                shown,
            ),
            (EN, 3) if bid => (format!("hit the {name} for {count}"), traded),
            (EN, 3) => (format!("lift the {name} for {count}"), traded),
            (EN, 4) if bid => (format!("{name} yours for {size}"), traded),
            (EN, 4) => (format!("{name} mine for {size}"), traded),
            (EN, _) => (
                format!("{side} {name} {level}, {count} million please"),
                shown,
            ),
            (FR, 0) => (format!("{name} {level} {fr_side} pour {count}"), shown),
            (FR, 1) => (
                format!("{fr_side} à {level} sur le {name} pour {size}"),
                shown,
            ),
            (FR, 2) => (
                format!("je suis {fr_side} du {name} à {level}, {size}"),
                shown,
            ),
            (FR, 3) if bid => (format!("je tape le {name} pour {size}"), traded),
            (FR, 3) => (format!("je lève le {name} pour {size}"), traded),
            (FR, 4) if bid => (format!("à toi le {name}, {size}"), traded),
            (FR, 4) => (format!("à moi le {name}, {size}"), traded),
            (FR, _) => (format!("le {name}, {side} à {level}, {size}"), shown),
        };
        out.push((lang, text, want));
    }
    out
}

const EN: Lang = Lang::En;
const FR: Lang = Lang::Fr;

struct Market;
impl Quoted for Market {
    fn mid(&self, t: Target) -> Option<f64> {
        Some(match t {
            Target::Spread(_) => 5.0,
            Target::Outright(i) => match i.tenor().n_years() {
                1 => 190.0,
                2 => 195.0,
                3 => 197.0,
                5 => 205.0,
                7 => 199.0,
                12 => 212.0,
                15 => 219.0,
                20 => 230.0,
                25 => 236.0,
                30 => 240.0,
                _ => 210.0,
            },
        })
    }
    fn is_quoted(&self, t: Target) -> bool {
        match t {
            Target::Outright(i) => matches!(i.tenor().n_years(), 1..=10 | 12 | 15 | 20 | 25 | 30),
            Target::Spread(s) => SpreadId::listed().contains(&s),
        }
    }
}
impl Desk for Market {
    fn best(&self, t: Target, side: Side) -> Option<Bp8> {
        let half = -0.5 * side.sign() as f64;
        Some(Bp8(((self.mid(t)? + half) * 8.0).round() as i64))
    }
    fn questions(&self) -> Vec<Question> {
        let ten = infl_core::Instrument::HicpZc(infl_core::Tenor::years(10).unwrap());
        let q = |waits, id, side| Question {
            waits,
            id,
            instr: ten,
            side,
            px: Bp8(1682),
            mm: 25,
        };
        vec![
            q(Waits::Check, 4, Side::Sell),
            q(Waits::Repeat, 5, Side::Buy),
        ]
    }
    fn own_orders(&self) -> Vec<(Target, Side, u64, Bp8)> {
        let ten = infl_core::Instrument::HicpZc(infl_core::Tenor::years(10).unwrap());
        vec![
            (Target::Outright(ten), Side::Buy, 11, Bp8(1672)),
            (Target::Outright(ten), Side::Sell, 12, Bp8(1688)),
        ]
    }
    fn brokers(&self) -> bool {
        true
    }
    fn default_mm(&self) -> i64 {
        25
    }
}

/// The line that would wait for a confirmation, or the answer.
fn line(h: &Heard) -> Option<String> {
    match h {
        Heard::Yes => Some("yes".into()),
        Heard::No => Some("no".into()),
        Heard::Ask(a) => propose(*a, &Market).ok().map(|p| p.line),
        Heard::Unsure(_) => None,
    }
}

#[derive(Default)]
struct Score {
    right: u32,
    again: u32,
    wrong: u32,
    /// Wrong, but read back with a warning.
    warned: u32,
}

impl Score {
    fn add(&mut self, h: &Heard, want: &str) -> &'static str {
        match line(h) {
            None => {
                self.again += 1;
                "again"
            }
            Some(l) if l == want => {
                self.right += 1;
                "right"
            }
            Some(_) => {
                self.wrong += 1;
                if let Heard::Ask(a) = h
                    && propose(*a, &Market).is_ok_and(|p| p.off_bp.is_some())
                {
                    self.warned += 1;
                }
                "WRONG"
            }
        }
    }
    fn show(&self, name: &str) {
        println!(
            "{name:<34} right {:>3}  asked again {:>3}  wrong {:>2} (with a warning {})",
            self.right, self.again, self.wrong, self.warned
        );
    }
}

/// Faster (and higher) or with noise: other speakers than the two voices, roughly.
fn disturbed(pcm: &[f32], how: usize) -> Vec<f32> {
    let mut seed = 7_u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
    };
    match how {
        1 => to_rate(pcm, 11 * RATE / 10, RATE),
        2 => pcm.iter().map(|x| x * 0.5 + 0.01 * noise()).collect(),
        _ => pcm.to_vec(),
    }
}

fn main() {
    let flag = |name: &str| std::env::args().any(|a| a == name);
    let verbose = flag("--verbose");
    let seed = std::env::args().skip_while(|a| a != "--held-out").nth(1);
    let phrases: Vec<(Lang, String, String)> = if flag("--held-out") {
        held_out(seed.and_then(|s| s.parse().ok()).expect("a seed"))
    } else {
        let all = PHRASES.iter();
        all.map(|(l, t, w)| (*l, t.to_string(), w.to_string()))
            .collect()
    };
    let voices = Voices::standard(None);
    let find = |f: &str| {
        voices
            .find(f)
            .unwrap_or_else(|| panic!("no {f}: reference/voice.md"))
    };
    let python = find("venv/bin/python");
    let mut fr = PiperWorker::new(&python, &find("fr_FR-siwis-medium.onnx")).unwrap();
    let mut en = PiperWorker::new(&python, &find("en_GB-alan-medium.onnx")).unwrap();
    let t = Instant::now();
    let mut ear = Parakeet::load(&find("parakeet")).unwrap();
    println!("model loaded in {} ms", t.elapsed().as_millis());
    let mut ms: Vec<u128> = Vec::new();
    let mut totals: [Score; 3] = Default::default();
    let mut silent = 0;
    for how in 0..3 {
        let name = ["as spoken", "10% faster", "quieter, with noise"][how];
        let mut each: [[Score; 2]; 2] = Default::default();
        for (lang, text, want) in &phrases {
            let (mut pcm, mut rate) = (Vec::new(), 0);
            let engine = if *lang == FR { &mut fr } else { &mut en };
            // In the other language, so that the voice does not respell the desk words.
            engine
                .speak(text, Lang::En, &mut |s: &[i16], r| {
                    rate = r;
                    pcm.extend(s.iter().map(|x| f32::from(*x) / 32_768.0));
                })
                .unwrap();
            let pcm = disturbed(&to_rate(&pcm, rate, RATE), how);
            let t = Instant::now();
            let first = ear.text(&pcm).unwrap_or_default();
            let second = ear.text(&second_take(&pcm)).unwrap_or_default();
            ms.push(t.elapsed().as_millis());
            let l = usize::from(*lang == FR);
            let once = hear(&first, &Market);
            let twice = hear_all(&[first.clone(), second.clone()], &Market);
            each[l][0].add(&once, want);
            totals[0].add(&once, want);
            let verdict = each[l][1].add(&twice, want);
            totals[1].add(&twice, want);
            // The stricter rule: both takes must be understood the same.
            let strict = match hear(&second, &Market) == once {
                true => once.clone(),
                false => Heard::Unsure(Unsure::Twice),
            };
            totals[2].add(&strict, want);
            // Read back, a wrong one passes only if it is read back as what was meant.
            if verdict == "WRONG"
                && let Heard::Ask(a) = twice
            {
                let back = propose(a, &Market).unwrap().written(*lang);
                println!("   wrong: \"{text}\" read back \"{back}\"");
                let meant = meant(want, *lang);
                silent += u32::from(meant.as_deref() == Some(back.as_str()));
            }
            if verbose {
                println!("{verdict} {text}\n      -> {first} | {second}");
            }
        }
        println!("{name}:");
        each[0][0].show("  English, listened to once");
        each[0][1].show("  English, twice");
        each[1][0].show("  French, listened to once");
        each[1][1].show("  French, twice");
    }
    println!("all ({} phrases):", 3 * phrases.len());
    totals[0].show("  listened to once");
    totals[1].show("  twice");
    totals[2].show("  twice, both the same");
    println!("wrong after a read-back that is listened to: {silent}");
    ms.sort_unstable();
    println!(
        "to recognise (both takes): median {} ms, 95% {} ms",
        ms[ms.len() / 2],
        ms[ms.len() * 95 / 100]
    );
}

/// The read-back of the line that was meant.
fn meant(want: &str, lang: Lang) -> Option<String> {
    // Of the phrases above only prices and trades can be mistaken for one another.
    let cmd: infl_core::Command = want.parse().ok()?;
    let ask = match cmd {
        infl_core::Command::Show {
            instr,
            side,
            px,
            size_mm,
            ..
        } => Ask::Price {
            target: Target::Outright(instr),
            side,
            px,
            mm: Some(size_mm),
            screen: false,
        },
        infl_core::Command::Aggress {
            instr,
            side,
            size_mm,
        } => Ask::Aggress {
            target: Target::Outright(instr),
            side,
            mm: Some(size_mm),
            said: None,
        },
        infl_core::Command::TwoWay {
            instr,
            bid,
            offer,
            size_mm,
        } => Ask::TwoWay {
            target: Target::Outright(instr),
            bid,
            offer,
            mm: Some(size_mm),
        },
        _ => return None,
    };
    propose(ask, &Market).ok().map(|p| p.written(lang))
}
