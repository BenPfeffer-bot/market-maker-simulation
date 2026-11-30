//! What sets a named bank's trader's knobs: its fixed temperament ([`Rules`]) or a frozen,
//! offline-trained policy ([`Mlp`]).
//!
//! A policy reads [`Features`], what the trader can see and believe and nothing else (see
//! `seen.rs`), and returns [`Knobs`]: how far it leans, how hard it fades an expected hedge, how
//! readily it takes a stale price, how wide and how fast it quotes. The hard limits, the fair
//! and the impact stay rules. Inference is pure and deterministic: fixed-order `f64` sums, no
//! random draw, no state.
//!
//! Why no trained weights ship, with the numbers: the `infl-train` crate docs.

use crate::Temperament;
use crate::belief::BUCKETS;

/// Number of [`Features`].
pub const N_FEATURES: usize = 4 * BUCKETS + BUCKETS + 5;
/// Number of knobs a [`Mlp`] outputs: lean and fade by bucket, then take margin, width, requote.
pub const N_KNOBS: usize = 2 * BUCKETS + 3;
/// Largest hidden layer a weights file may declare: the trainer uses 8 to 16; a bound keeps a
/// corrupt file from asking for a huge allocation (review L2, 2026-11-30).
pub const MAX_HIDDEN: usize = 256;

/// Where each feature sits in [`Features`]. Every one is something the trader sees on the screen
/// of others, believes, or holds itself, scaled to about [-1, 1].
pub mod feature {
    use super::BUCKETS;

    /// By bucket: what it believes the market (the sum of the others) holds, over its own bucket
    /// limit, clamped to [-1, 1]. Negative: short.
    pub const MARKET_POS: usize = 0;
    /// By bucket: how sure it is of the market's side, `2 P(side of the mean) - 1`, in [0, 1].
    pub const MARKET_SURE: usize = MARKET_POS + BUCKETS;
    /// By bucket: what it believes the player holds, over its own bucket limit, in [-1, 1].
    pub const PLAYER_POS: usize = MARKET_SURE + BUCKETS;
    /// By bucket: how sure it is of the player's side, in [0, 1].
    pub const PLAYER_SURE: usize = PLAYER_POS + BUCKETS;
    /// By bucket: what it holds itself, over its bucket limit, in [-1, 1].
    pub const OWN_POS: usize = PLAYER_SURE + BUCKETS;
    /// What it holds in total, over its total limit, in [-1, 1].
    pub const OWN_TOTAL: usize = OWN_POS + BUCKETS;
    /// Realised move of the mid of the screen of others over the last window
    /// (`trader::MOVE_WINDOW_MS`), mean over the pillars that have one, in half-widths, through
    /// `tanh`: in [0, 1).
    pub const MOVE: usize = OWN_TOTAL + 1;
    /// Time to the next scheduled print, in hours, clamped to [0, 1]: 1 with none within the
    /// hour or none left. The calendar is public.
    pub const TO_PRINT: usize = MOVE + 1;
    /// The stalest price on the screen of others: the most any best bid or offer is better than
    /// the mid of the rest of the screen, in half-widths, clamped to [-1, 1]; -1 with no
    /// two-sided rest anywhere. Whose price it is stays unknown.
    pub const STALE: usize = TO_PRINT + 1;
    /// Width of the screen of others, mean over the two-sided pillars, in typical widths, minus
    /// one, clamped to [-1, 1]; 0 with none.
    pub const WIDTH: usize = STALE + 1;
}

/// Names of the features, in order, for the debrief and the weights files.
pub const FEATURE_NAMES: [&str; N_FEATURES] = [
    "market_pos_2y",
    "market_pos_5y",
    "market_pos_10y",
    "market_pos_15y",
    "market_pos_20y",
    "market_pos_30y",
    "market_sure_2y",
    "market_sure_5y",
    "market_sure_10y",
    "market_sure_15y",
    "market_sure_20y",
    "market_sure_30y",
    "player_pos_2y",
    "player_pos_5y",
    "player_pos_10y",
    "player_pos_15y",
    "player_pos_20y",
    "player_pos_30y",
    "player_sure_2y",
    "player_sure_5y",
    "player_sure_10y",
    "player_sure_15y",
    "player_sure_20y",
    "player_sure_30y",
    "own_pos_2y",
    "own_pos_5y",
    "own_pos_10y",
    "own_pos_15y",
    "own_pos_20y",
    "own_pos_30y",
    "own_total",
    "move",
    "to_print",
    "stale",
    "width",
];

/// What a policy reads, by the indices of [`feature`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Features(pub [f64; N_FEATURES]);

impl Default for Features {
    fn default() -> Self {
        Self([0.0; N_FEATURES])
    }
}

/// What a policy sets, at each decision.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knobs {
    /// By bucket, 0 to 1: how far it moves its prices on what it believes of the market's
    /// position (1: up to a half-width).
    pub lean: [f64; BUCKETS],
    /// By bucket, 0 to 1: how hard it shades the price a hedge it expects would hit (1: half a
    /// half-width).
    pub fade: [f64; BUCKETS],
    /// How stale a price must be for it to take it, in half-widths better than the rest's mid.
    pub take_margin: f64,
    /// Its width, as a multiple of the typical one.
    pub width: f64,
    /// Its requote period, as a multiple of an unseated dealer's ([`REQUOTE_UNIT_MS`]).
    pub requote: f64,
}

/// The requote period that [`Knobs::requote`] multiplies: an unseated dealer's, ms.
pub const REQUOTE_UNIT_MS: i64 = 10_000;

/// Ranges of the knobs a [`Mlp`] outputs (design doc).
pub const LEAN_RANGE: (f64, f64) = (0.0, 1.0);
pub const FADE_RANGE: (f64, f64) = (0.0, 1.0);
pub const TAKE_RANGE: (f64, f64) = (0.5, 1.5);
pub const WIDTH_RANGE: (f64, f64) = (0.8, 1.5);
pub const REQUOTE_RANGE: (f64, f64) = (0.5, 2.0);

impl Knobs {
    /// The requote period, ms: whole seconds, the nearest (half a second away from zero), one at
    /// least.
    pub fn requote_ms(&self) -> i64 {
        let s = (self.requote * REQUOTE_UNIT_MS as f64 / 1000.0).round() as i64;
        s.max(1) * 1000
    }
}

/// Sets a trader's knobs from what it sees and believes.
pub trait Policy: Send + Sync {
    fn knobs(&self, f: &Features) -> Knobs;
    fn name(&self) -> &str;
}

/// The temperament, whatever the features: today's behaviour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    knobs: Knobs,
}

impl Rules {
    pub fn new(t: &Temperament) -> Self {
        Self {
            knobs: Knobs {
                lean: [t.lean; BUCKETS],
                fade: [t.aggressiveness; BUCKETS],
                take_margin: 1.0 - 0.5 * t.aggressiveness,
                width: t.width,
                requote: t.requote_ms as f64 / REQUOTE_UNIT_MS as f64,
            },
        }
    }
}

impl Policy for Rules {
    fn knobs(&self, _: &Features) -> Knobs {
        self.knobs
    }

    fn name(&self) -> &str {
        "rules"
    }
}

/// A frozen multilayer perceptron: features, one `tanh` hidden layer, knobs.
///
/// `h_j = tanh(b1_j + Σ_i w1_ji f_i)`, `z_k = b2_k + Σ_j w2_kj h_j`, and knob `k` is
/// `lo + (hi - lo) (1 + tanh z_k) / 2` in its range. Outputs in order: lean by bucket, fade by
/// bucket, take margin, width, requote. Sums run in index order, from the bias.
///
/// Parameters, flat: `w1` (hidden × features, row by row), `b1` (hidden), `w2` (knobs × hidden,
/// row by row), `b2` (knobs).
#[derive(Clone, Debug, PartialEq)]
pub struct Mlp {
    name: String,
    hidden: usize,
    w1: Vec<f64>,
    b1: Vec<f64>,
    w2: Vec<f64>,
    b2: Vec<f64>,
}

impl Mlp {
    /// Number of parameters with that many hidden units.
    pub fn n_params(hidden: usize) -> usize {
        hidden * N_FEATURES + hidden + N_KNOBS * hidden + N_KNOBS
    }

    /// From flat parameters, in the order of [`Mlp::params`]. Panics if `p` is not
    /// [`Mlp::n_params`] long.
    pub fn from_params(hidden: usize, p: &[f64]) -> Self {
        assert_eq!(
            p.len(),
            Self::n_params(hidden),
            "parameters of a {hidden}-wide Mlp"
        );
        let (w1, rest) = p.split_at(hidden * N_FEATURES);
        let (b1, rest) = rest.split_at(hidden);
        let (w2, b2) = rest.split_at(N_KNOBS * hidden);
        Self {
            name: "mlp".into(),
            hidden,
            w1: w1.to_vec(),
            b1: b1.to_vec(),
            w2: w2.to_vec(),
            b2: b2.to_vec(),
        }
    }

    /// The same, under another name (the debrief shows it).
    pub fn named(self, name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..self
        }
    }

    pub fn hidden(&self) -> usize {
        self.hidden
    }

    pub fn params(&self) -> Vec<f64> {
        [&self.w1, &self.b1, &self.w2, &self.b2]
            .into_iter()
            .flat_map(|v| v.iter().copied())
            .collect()
    }

    /// The weights file: TOML, every number in the shortest decimal that reads back the same.
    pub fn to_toml(&self) -> String {
        let row = |v: &[f64]| {
            let xs: Vec<String> = v.iter().map(|x| format!("{x:?}")).collect();
            xs.join(", ")
        };
        let matrix = |v: &[f64], width: usize| {
            let rows: Vec<String> = v
                .chunks(width.max(1))
                .map(|r| format!("  {},\n", row(r)))
                .collect();
            format!("[\n{}]", rows.concat())
        };
        let mut s = String::new();
        s.push_str("# A trader policy (infl-agents/src/policy.rs): features, one tanh hidden\n");
        s.push_str("# layer, knobs. w1: hidden x features, w2: knobs x hidden, row by row.\n");
        s.push_str(&format!("name = {:?}\n", self.name));
        s.push_str(&format!("features = {N_FEATURES}\n"));
        s.push_str(&format!("knobs = {N_KNOBS}\n"));
        s.push_str(&format!("hidden = {}\n", self.hidden));
        s.push_str(&format!("w1 = {}\n", matrix(&self.w1, N_FEATURES)));
        s.push_str(&format!("b1 = [{}]\n", row(&self.b1)));
        s.push_str(&format!("w2 = {}\n", matrix(&self.w2, self.hidden)));
        s.push_str(&format!("b2 = [{}]\n", row(&self.b2)));
        s
    }

    /// Reads a weights file. Top-level keys only: `name` (optional), `features` and `knobs`
    /// (must match this build), `hidden`, `w1`, `b1`, `w2`, `b2`. Other top-level keys (a
    /// string, a number or an array) and any table after them, such as provenance, are skipped.
    pub fn from_toml(s: &str) -> Result<Self, String> {
        let pairs = toml_pairs(s)?;
        let get = |key: &str| {
            pairs
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        let need = |key: &str| get(key).ok_or_else(|| format!("policy: no `{key}`"));
        let count = |key: &str| -> Result<usize, String> {
            need(key)?
                .parse::<usize>()
                .map_err(|e| format!("policy: `{key}`: {e}"))
        };
        for (key, want) in [("features", N_FEATURES), ("knobs", N_KNOBS)] {
            let got = count(key)?;
            if got != want {
                return Err(format!(
                    "policy: {got} {key}, this build has {want}: trained for another one"
                ));
            }
        }
        let hidden = count("hidden")?;
        if !(1..=MAX_HIDDEN).contains(&hidden) {
            return Err(format!(
                "policy: `hidden` = {hidden}, not 1 to {MAX_HIDDEN}"
            ));
        }
        let mut p = Vec::with_capacity(Self::n_params(hidden));
        for (key, len) in [
            ("w1", hidden * N_FEATURES),
            ("b1", hidden),
            ("w2", N_KNOBS * hidden),
            ("b2", N_KNOBS),
        ] {
            let xs = floats(need(key)?).map_err(|e| format!("policy: `{key}`: {e}"))?;
            if xs.len() != len {
                return Err(format!("policy: `{key}` has {}, not {len}", xs.len()));
            }
            p.extend(xs);
        }
        let mlp = Self::from_params(hidden, &p);
        Ok(match get("name") {
            Some(name) => {
                // One word: the debrief reads "<bank> policy <name>: ..." (debrief/policies.rs).
                let name = unquote(name)?;
                if name.is_empty() || name.chars().any(char::is_whitespace) {
                    return Err(format!("policy: `name` {name:?} must be one word"));
                }
                mlp.named(name)
            }
            None => mlp,
        })
    }
}

impl Policy for Mlp {
    fn knobs(&self, f: &Features) -> Knobs {
        let h: Vec<f64> = (0..self.hidden)
            .map(|j| {
                let w = &self.w1[j * N_FEATURES..(j + 1) * N_FEATURES];
                let z = w
                    .iter()
                    .zip(&f.0)
                    .fold(self.b1[j], |acc, (w, x)| acc + w * x);
                z.tanh()
            })
            .collect();
        let out = |k: usize, (lo, hi): (f64, f64)| {
            let w = &self.w2[k * self.hidden..(k + 1) * self.hidden];
            let z = w.iter().zip(&h).fold(self.b2[k], |acc, (w, x)| acc + w * x);
            lo + (hi - lo) * (1.0 + z.tanh()) / 2.0
        };
        Knobs {
            lean: std::array::from_fn(|b| out(b, LEAN_RANGE)),
            fade: std::array::from_fn(|b| out(BUCKETS + b, FADE_RANGE)),
            take_margin: out(2 * BUCKETS, TAKE_RANGE),
            width: out(2 * BUCKETS + 1, WIDTH_RANGE),
            requote: out(2 * BUCKETS + 2, REQUOTE_RANGE),
        }
    }

    fn name(&self) -> &str {
        &self.name
    }
}

// ---------- the little TOML a weights file needs ----------

/// The top-level `key = value` pairs, values raw (comments out), up to the first table.
fn toml_pairs(s: &str) -> Result<Vec<(String, String)>, String> {
    let mut pairs = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        // Blank space and comments between pairs.
        match chars.peek() {
            None => break,
            Some(c) if c.is_whitespace() => {
                chars.next();
                continue;
            }
            Some('#') => {
                chars.by_ref().find(|c| *c == '\n');
                continue;
            }
            Some('[') => break, // a table: provenance and the like
            Some(_) => {}
        }
        let key: String = chars.by_ref().take_while(|c| *c != '=').collect();
        let key = key.trim().to_owned();
        if key.is_empty() || key.contains('\n') {
            return Err(format!("policy: a line that is not `key = value`: `{key}`"));
        }
        while chars.peek().is_some_and(|c| *c == ' ' || *c == '\t') {
            chars.next();
        }
        let mut value = String::new();
        let mut depth = 0usize;
        let mut quoted = false;
        while let Some(c) = chars.next() {
            if quoted {
                value.push(c);
                if c == '\\' {
                    value.extend(chars.next());
                } else if c == '"' {
                    quoted = false;
                }
                continue;
            }
            match c {
                '"' => {
                    quoted = true;
                    value.push(c);
                }
                '#' => {
                    chars.by_ref().find(|c| *c == '\n');
                    if depth == 0 {
                        break;
                    }
                    value.push('\n');
                }
                '[' => {
                    depth += 1;
                    value.push(c);
                }
                ']' => {
                    depth = depth.saturating_sub(1);
                    value.push(c);
                }
                '\n' if depth == 0 => break,
                c => value.push(c),
            }
        }
        if quoted || depth > 0 {
            return Err(format!("policy: `{key}` is not closed"));
        }
        pairs.push((key, value.trim().to_owned()));
    }
    Ok(pairs)
}

/// An array of numbers.
fn floats(v: &str) -> Result<Vec<f64>, String> {
    let inner = v
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .ok_or("not an array")?;
    inner
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(|x| {
            let x = x.replace('_', "");
            let y: f64 = x.parse().map_err(|e| format!("`{x}`: {e}"))?;
            if y.is_finite() {
                Ok(y)
            } else {
                Err(format!("`{x}` is not finite"))
            }
        })
        .collect()
}

fn unquote(v: &str) -> Result<String, String> {
    let inner = v
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .ok_or_else(|| format!("policy: `name` {v} is not a string"))?;
    Ok(inner.replace("\\\"", "\"").replace("\\\\", "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temperament() -> Temperament {
        Temperament {
            width: 1.3,
            requote_ms: 8_000,
            reaction_ms: 3_000,
            aggressiveness: 0.7,
            lean: 0.4,
        }
    }

    #[test]
    fn feature_indices_cover_the_vector_once() {
        assert_eq!(feature::WIDTH + 1, N_FEATURES);
        assert_eq!(N_FEATURES, 35);
        assert_eq!(FEATURE_NAMES[feature::PLAYER_POS + 2], "player_pos_10y");
        assert_eq!(FEATURE_NAMES[feature::OWN_TOTAL], "own_total");
        assert_eq!(FEATURE_NAMES[feature::STALE], "stale");
    }

    /// Whatever it sees, the temperament: lean 0.4 and fade 0.7 everywhere, a stale price is
    /// taken 1 - 0.5 × 0.7 = 0.65 half-width better than the rest, width 1.3, 8 s = 0.8 × 10 s.
    #[test]
    fn rules_are_the_temperament_whatever_the_features() {
        let rules = Rules::new(&temperament());
        for x in [-1.0, 0.0, 0.3, 1.0] {
            let k = rules.knobs(&Features([x; N_FEATURES]));
            assert_eq!(k.lean, [0.4; BUCKETS]);
            assert_eq!(k.fade, [0.7; BUCKETS]);
            assert_eq!(k.take_margin.to_bits(), (1.0f64 - 0.5 * 0.7).to_bits());
            assert_eq!(k.width.to_bits(), 1.3f64.to_bits());
            assert_eq!(k.requote_ms(), 8_000);
        }
        assert_eq!(rules.name(), "rules");
    }

    #[test]
    fn a_requote_period_is_whole_seconds_one_at_least() {
        let k = |requote| Knobs {
            requote,
            ..Rules::new(&temperament()).knobs(&Features::default())
        };
        assert_eq!(k(0.5).requote_ms(), 5_000);
        assert_eq!(k(1.26).requote_ms(), 13_000);
        assert_eq!(k(0.01).requote_ms(), 1_000);
        // Half a second is rounded away from zero: 2.5 s is 3 s.
        assert_eq!(k(0.25).requote_ms(), 3_000);
    }

    #[test]
    fn parameters_have_the_documented_count_and_order() {
        // 2 × 35 + 2 + 15 × 2 + 15.
        assert_eq!(Mlp::n_params(2), 117);
        let p: Vec<f64> = (0..117).map(f64::from).collect();
        let mlp = Mlp::from_params(2, &p);
        assert_eq!(mlp.params(), p);
    }

    /// Two units, two features that are not zero: f0 = 0.5, f1 = -1 (f5 = 0 whatever its weight).
    /// - h0 = tanh(0 + 1 × 0.5 + 0.5 × -1) = tanh 0 = 0;
    /// - h1 = tanh(0.25 + 2 × 0.5 + 7 × f5) = tanh 1.25 = 0.8482836399575129.
    ///
    /// Outputs (knob = lo + (hi - lo)(1 + tanh z)/2):
    /// - lean 2y: z = 1 × h1, tanh z = 0.6901717399538436, lean = 0.8450858699769218;
    /// - every other lean and every fade: z = 0, 0.5;
    /// - take margin: z = 0, 0.5 + 1 × 0.5 = 1;
    /// - width: z = -1 + 3 × h0 = -1, tanh = -0.7615941559557649,
    ///   0.8 + 0.7 × 0.11920292202211755 = 0.8834420454154823;
    /// - requote: z = -2 × h1 = -1.6965672799150258, tanh = -0.9349785660512725,
    ///   0.5 + 1.5 × 0.03251071697436375 = 0.5487660754615457.
    #[test]
    fn golden_forward_pass_of_a_two_unit_mlp() {
        let h = 2;
        let mut p = vec![0.0; Mlp::n_params(h)];
        let (w1, b1, w2, b2) = (
            0,
            h * N_FEATURES,
            h * N_FEATURES + h,
            h * N_FEATURES + h + N_KNOBS * h,
        );
        p[w1] = 1.0; // w1[0][0]
        p[w1 + 1] = 0.5; // w1[0][1]
        p[w1 + N_FEATURES] = 2.0; // w1[1][0]
        p[w1 + N_FEATURES + 5] = 7.0; // w1[1][5]
        p[b1 + 1] = 0.25;
        p[w2 + 1] = 1.0; // lean 2y from h1
        p[w2 + 13 * h] = 3.0; // width from h0
        p[w2 + 14 * h + 1] = -2.0; // requote from h1
        p[b2 + 13] = -1.0;
        let mlp = Mlp::from_params(h, &p);
        let mut f = [0.0; N_FEATURES];
        f[0] = 0.5;
        f[1] = -1.0;
        let k = mlp.knobs(&Features(f));
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-15, "{a} vs {b}");
        close(k.lean[0], 0.8450858699769218);
        for x in k.lean.iter().skip(1).chain(&k.fade) {
            close(*x, 0.5);
        }
        close(k.take_margin, 1.0);
        close(k.width, 0.8834420454154823);
        close(k.requote, 0.5487660754615457);
        assert_eq!(mlp.name(), "mlp");
    }

    #[test]
    fn outputs_stay_in_their_ranges() {
        let p: Vec<f64> = (0..Mlp::n_params(3))
            .map(|i| ((i * 37 % 101) as f64 - 50.0) * 0.4)
            .collect();
        let mlp = Mlp::from_params(3, &p);
        for x in [-1.0, 1.0] {
            let k = mlp.knobs(&Features([x; N_FEATURES]));
            let within = |v: f64, (lo, hi): (f64, f64)| assert!((lo..=hi).contains(&v), "{v}");
            k.lean.iter().for_each(|v| within(*v, LEAN_RANGE));
            k.fade.iter().for_each(|v| within(*v, FADE_RANGE));
            within(k.take_margin, TAKE_RANGE);
            within(k.width, WIDTH_RANGE);
            within(k.requote, REQUOTE_RANGE);
        }
    }

    /// Every number reads back to the same bits, awkward ones included.
    #[test]
    fn weights_round_trip_through_toml_exactly() {
        let awkward = [
            0.1,
            1.0 / 3.0,
            -2.5e-12,
            1e300,
            -0.0,
            5e-324,
            123456.789,
            -7.0,
        ];
        let p: Vec<f64> = (0..Mlp::n_params(4))
            .map(|i| awkward[i % awkward.len()] * (1.0 + i as f64 / 7.0))
            .collect();
        // Quotes and a backslash still round-trip; a name is one word (review M1).
        let mlp = Mlp::from_params(4, &p).named("KDM-\"es\"\\2026");
        let text = mlp.to_toml();
        let back = Mlp::from_toml(&text).unwrap();
        let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&back.params()), bits(&p));
        assert_eq!(back.name(), "KDM-\"es\"\\2026");
        assert_eq!(back.to_toml(), text);
    }

    #[test]
    fn a_weights_file_may_carry_provenance() {
        let mlp = Mlp::from_params(1, &vec![0.5; Mlp::n_params(1)]);
        let text = format!(
            "seed = 7  # trainer\ngens = 2\nfitness = [1.0, # first\n  2.5]\n{}\n[provenance]\nheld_out = \"ok\"\n",
            mlp.to_toml()
        );
        assert_eq!(Mlp::from_toml(&text).unwrap(), mlp);
    }

    #[test]
    fn a_weights_file_for_another_build_or_shape_is_refused() {
        let text = Mlp::from_params(2, &vec![0.0; Mlp::n_params(2)]).to_toml();
        let other = text.replace("features = 35", "features = 34");
        assert!(Mlp::from_toml(&other).unwrap_err().contains("another one"));
        let short = text.replace("hidden = 2", "hidden = 3");
        assert!(Mlp::from_toml(&short).unwrap_err().contains("`w1` has"));
        assert!(Mlp::from_toml("hidden = 2").is_err());
        let nan = text.replacen("0.0", "nan", 1);
        assert!(Mlp::from_toml(&nan).is_err());
    }

    #[test]
    fn an_absurd_hidden_size_is_refused_before_allocating() {
        // Review L2: `hidden = 10^18` used to panic with "capacity overflow".
        let text = Mlp::from_params(2, &vec![0.0; Mlp::n_params(2)]).to_toml();
        let huge = text.replace("hidden = 2", "hidden = 1000000000000000000");
        assert!(Mlp::from_toml(&huge).unwrap_err().contains("`hidden`"));
    }

    #[test]
    fn a_policy_name_must_be_one_word() {
        // Review M1: the debrief reads "<bank> policy <name>: ..." and drops names with spaces.
        let text = Mlp::from_params(1, &vec![0.0; Mlp::n_params(1)])
            .named("kdm-es-s1")
            .to_toml();
        assert!(Mlp::from_toml(&text).is_ok());
        let spaced = text.replace("kdm-es-s1", "kdm es");
        assert!(Mlp::from_toml(&spaced).unwrap_err().contains("`name`"));
        let empty = text.replace("kdm-es-s1", "");
        assert!(Mlp::from_toml(&empty).unwrap_err().contains("`name`"));
    }
}
