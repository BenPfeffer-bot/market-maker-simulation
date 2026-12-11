//! What a macro print does to the curves (phase 2). Every reader of
//! a print (the engine, the dealers' opinions, the bonds, the debrief, the panels) goes through
//! [`ReadAcross::take`] and [`print_jump_bp`], so they all show the move the engine applies.
//!
//! Two families. **CPI**: index arithmetic in pp, through `MarketParams::flash_jump_bp`; a national
//! flash moves the EA curve by β_c times its surprise, and the EA flash of the same month is then
//! judged against an *effective consensus* (consensus + Σ β_c·s_c of the national flashes already
//! out), so the news counts once. **Other kinds**: a loading per standard deviation,
//! z·(a·e^(−τ/τ_k) + b) bp, z = surprise / sd_k clipped to ±4. EIA crude stocks move Brent, not
//! the curve. Every number here is (D): placeholders awaiting the desk (reference/assumptions.md).

use infl_core::{MacroPrint, PrintKind};

use crate::MarketParams;

/// Loading of a non-CPI kind: L(τ) = a·e^(−τ/τ_k) + b, bp per sd (the shape of the Brent beta).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loading {
    pub a: f64,
    pub tau: f64,
    pub b: f64,
}

impl Loading {
    pub fn bp_per_sd(&self, tau: f64) -> f64 {
        self.a * (-tau / self.tau).exp() + self.b
    }
}

/// Parameters of the macro prints, all (D).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacroParams {
    /// EA response to each country's flash HICP surprise: DE, FR, IT, ES. (D) the joint OLS of the
    /// monthly EA y/y change on the four national changes together, Eurostat `prc_hicp_manr`
    /// 2015–2025 (`data/calibration/`, method in its `SOURCES.md`): sum 0.922. Fitted one at a
    /// time they sum to 2.2 and over-count once several flashes are out.
    pub beta_de: f64,
    pub beta_fr: f64,
    pub beta_it: f64,
    pub beta_es: f64,
    /// EA response to a French CPI surprise. (D) the same joint OLS with INSEE CPI for FR.
    /// shortcut: that fit also moves DE/IT/ES to 0.373/0.227/0.156 (≤ 0.008 off); the HICP set is
    /// kept for them on an FR CPI day, until a day's betas are chosen by the kinds it lists.
    pub beta_fr_cpi: f64,
    /// z is clipped to ±this.
    pub z_clip: f64,
    /// Brent jump of EIA crude stocks, percent per sd of surprise (a build lowers Brent). (D)
    pub eia_brent_pct_per_sd: f64,
}

impl Default for MacroParams {
    fn default() -> Self {
        Self {
            beta_de: 0.374,     // (D) joint OLS, Eurostat 2015–2025
            beta_fr: 0.155,     // (D) joint OLS
            beta_it: 0.229,     // (D) joint OLS
            beta_es: 0.164,     // (D) joint OLS
            beta_fr_cpi: 0.194, // (D) joint OLS, INSEE CPI in place of FR HICP
            z_clip: 4.0,
            eia_brent_pct_per_sd: -0.4, // (D) spec §2.2, EIA event study pending
        }
    }
}

impl MacroParams {
    /// Standard deviation of a kind's surprise (actual − consensus), in its unit. (D) placeholders
    /// until ≥ 24 public press-reported releases per kind (spec §3).
    pub fn sd(&self, kind: PrintKind) -> f64 {
        use PrintKind::*;
        match kind {
            HicpFlashHeadline | HicpFlashCore => 0.1, // (D) pp
            DeHicpFlash | FrHicpFlash | ItHicpFlash | EsHicpFlash | FrCpiFlash => 0.2, // (D) pp
            HicpFinal => 0.05,                        // (D) pp: most finals are unrevised
            DeHicpFinal | FrHicpFinal | ItHicpFinal | EsHicpFinal | FrCpiFinal => 0.1, // (D) pp
            EaPpi => 0.5,                             // (D) pp m/m
            NegotiatedWages => 0.3,                   // (D) pp y/y
            PmiCompositeFlash => 1.0,                 // (D) points
            EcbRate => 5.0,                           // (D) bp
            EcbSpeech => 1.0,                         // tone, by construction
            UsCpiCore => 0.1,                         // (D) pp m/m
            EiaCrudeStocks => 3.0,                    // (D) mb
        }
    }

    /// The loading of a non-CPI kind on the EA curve; none for CPI kinds and EIA crude stocks.
    pub fn loading(&self, kind: PrintKind) -> Option<Loading> {
        let l = |a, tau, b| Some(Loading { a, tau, b });
        match kind {
            PrintKind::EaPpi => l(0.4, 3.0, 0.0), // (D) up lifts the front
            PrintKind::NegotiatedWages => l(0.6, 8.0, 0.1), // (D) core-like, longer-lived
            PrintKind::PmiCompositeFlash => l(0.3, 5.0, 0.05), // (D) the smallest, below PPI
            PrintKind::EcbRate => l(-0.5, 5.0, -0.3), // (D) hawkish lowers BE, long end too
            PrintKind::EcbSpeech => l(-0.3, 3.0, 0.0), // (D) hawkish trims the front
            PrintKind::UsCpiCore => l(0.5, 5.0, 0.2), // (D) spillover
            _ => None,
        }
    }

    /// β_c of a national HICP print (flash or final); none for another kind.
    fn beta(&self, kind: PrintKind) -> Option<f64> {
        use PrintKind::*;
        match kind {
            DeHicpFlash | DeHicpFinal => Some(self.beta_de),
            FrHicpFlash | FrHicpFinal => Some(self.beta_fr),
            ItHicpFlash | ItHicpFinal => Some(self.beta_it),
            EsHicpFlash | EsHicpFinal => Some(self.beta_es),
            _ => None,
        }
    }

    /// β of a print that reads across into the EA flash: a national flash, the French CPI flash.
    fn across_beta(&self, kind: PrintKind) -> Option<f64> {
        match kind {
            PrintKind::FrCpiFlash => Some(self.beta_fr_cpi),
            k if k.is_national_flash() => self.beta(k),
            _ => None,
        }
    }

    /// Where the synthetic flashes that read across start, given the surprise `ea` of the day's
    /// EA flash headline and the kinds of those flashes. The model is the read-across's:
    /// `s_EA = Σ β_c·s_c + ε`, the `s_c` independent N(0, sd_c²), ε orthogonal to them with
    /// variance `sd_EA² − Σ β_c²·sd_c²` (zero if that is negative).
    pub fn across_draw(&self, ea: f64, kinds: impl IntoIterator<Item = PrintKind>) -> AcrossDraw {
        let explained: f64 = kinds
            .into_iter()
            .filter_map(|k| self.across_beta(k).map(|b| (b * self.sd(k)).powi(2)))
            .sum();
        let sd_ea = self.sd(PrintKind::HicpFlashHeadline);
        AcrossDraw {
            left: ea,
            var: explained.max(sd_ea * sd_ea),
        }
    }

    /// How a synthetic print of `kind` is drawn, as (mean shift off the consensus, sd). A flash
    /// that reads across, with `given` the EA flash's surprise still unexplained, is drawn from
    /// the model's joint law conditioned on it ([`MacroParams::across_draw`]), one flash after
    /// the other ([`AcrossDraw::took`]): with `L` that surprise and `V` its variance, `s_c` has
    /// mean `β_c·sd_c²/V·L` and sd `sd_c·√(1 − β_c²·sd_c²/V)`. Drawn alone, the read-across would
    /// move the curve on noise that the EA flash then takes back; drawn independently given the
    /// EA flash, two flashes would share it and the EA residual would be predictable from them.
    /// Any other kind, or without an EA flash: (0, sd).
    pub fn synthetic_draw(&self, kind: PrintKind, given: Option<&AcrossDraw>) -> (f64, f64) {
        let sd = self.sd(kind);
        let (Some(beta), Some(g)) = (self.across_beta(kind), given) else {
            return (0.0, sd);
        };
        let share = beta * sd * sd / g.var;
        (share * g.left, sd * (1.0 - beta * share).max(0.0).sqrt())
    }

    /// z of a surprise of `kind`, clipped.
    pub fn z(&self, kind: PrintKind, surprise: f64) -> f64 {
        (surprise / self.sd(kind)).clamp(-self.z_clip, self.z_clip)
    }
}

/// The EA flash surprise the flashes still to draw must explain, and its variance under the
/// model of [`MacroParams::across_draw`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AcrossDraw {
    left: f64,
    var: f64,
}

impl AcrossDraw {
    /// How a synthetic EA flash headline is drawn, as (mean shift off the consensus, sd), from
    /// [`MacroParams::across_draw`] of a zero surprise once the fixed flashes were taken: given
    /// them, `s_EA` has mean `Σ β_f·s_f` and variance `V − Σ β_f²·sd_f²`.
    pub fn ea_draw(&self) -> (f64, f64) {
        (-self.left, self.var.max(0.0).sqrt())
    }

    /// A flash of `kind` came out `s` above its consensus: the rest is conditioned on it.
    pub fn took(&mut self, params: &MacroParams, kind: PrintKind, s: f64) {
        if let Some(beta) = params.across_beta(kind) {
            self.left -= beta * s;
            self.var -= (beta * params.sd(kind)).powi(2);
        }
    }
}

/// What a print, once read, means for the curves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shock {
    /// News about the EA index: EA-equivalent headline and core surprises, pp.
    Ea { headline: f64, core: f64 },
    /// French CPI news `s`, pp: the FR curve takes `s`, the EA curve `ea` = β_FR^CPI·s.
    FrCpi { s: f64, ea: f64 },
    /// A loading kind at `z` sd.
    Loading { loading: Loading, z: f64 },
    /// Brent jumps by `pct` percent (EIA crude stocks); the curve moves through the Brent beta.
    Brent { pct: f64 },
}

impl Shock {
    /// The EA-equivalent headline surprise, pp, for a reader that thinks in flash terms (the
    /// informed client's signal): ŝ_h, or z·L(1y) / 70 for a loading kind (70 bp: the 1y move of a
    /// 1 pp headline surprise at persistence 0.7).
    pub fn ea_headline_pp(&self, params: &MarketParams) -> f64 {
        match *self {
            Shock::Ea { headline, .. } => headline,
            Shock::FrCpi { ea, .. } => ea,
            Shock::Loading { loading, z } => {
                z * loading.bp_per_sd(1.0) / (100.0 * params.flash_persistence)
            }
            Shock::Brent { .. } => 0.0,
        }
    }

    /// The Brent jump, percent; zero but for EIA crude stocks.
    pub fn brent_pct(&self) -> f64 {
        match *self {
            Shock::Brent { pct } => pct,
            _ => 0.0,
        }
    }

    /// Jump of the FR ZC curve at `tau` years, bp (with `frcpi` on): a French CPI print moves it by
    /// its own surprise, every other print as the EA curve.
    pub fn fr_jump_bp(&self, params: &MarketParams, tau: f64) -> f64 {
        match *self {
            Shock::FrCpi { s, .. } => params.flash_jump_bp(tau, s, 0.0),
            _ => print_jump_bp(params, self, tau),
        }
    }

    /// What the FR–EA spread at `tau` years takes, bp: the FR jump less the EA one; zero but for a
    /// French CPI print.
    pub fn fr_ea_jump_bp(&self, params: &MarketParams, tau: f64) -> f64 {
        match *self {
            Shock::FrCpi { .. } => self.fr_jump_bp(params, tau) - print_jump_bp(params, self, tau),
            _ => 0.0,
        }
    }
}

/// Jump of the EA ZC rate at `tau` years, bp, for a print read as `shock`.
pub fn print_jump_bp(params: &MarketParams, shock: &Shock, tau: f64) -> f64 {
    match *shock {
        Shock::Ea { headline, core } => params.flash_jump_bp(tau, headline, core),
        Shock::FrCpi { ea, .. } => params.flash_jump_bp(tau, ea, 0.0),
        Shock::Loading { loading, z } => z * loading.bp_per_sd(tau),
        Shock::Brent { .. } => 0.0,
    }
}

/// What the day's prints have told so far: the EA-equivalent headline surprise the national
/// flashes brought ahead of the EA flash of their month. Each reader keeps its own and feeds it
/// every print in order.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReadAcross {
    /// Σ β_c·s_c of the national flashes out since the last EA flash, pp.
    pub headline_pp: f64,
}

impl ReadAcross {
    /// The consensus the EA flash headline is judged against now.
    pub fn effective_consensus(&self, consensus: f64) -> f64 {
        consensus + self.headline_pp
    }

    /// Reads `p`: its shock against what is already known, then what is known after it.
    pub fn take(&mut self, params: &MarketParams, p: &MacroPrint) -> Shock {
        let m = &params.macro_prints;
        let s = p.surprise();
        use PrintKind::*;
        match p.kind {
            // `s - 0.0` is `s` to the bit: with no national flash, the jump of before.
            HicpFlashHeadline => {
                let headline = s - self.headline_pp;
                self.headline_pp = 0.0;
                Shock::Ea {
                    headline,
                    core: 0.0,
                }
            }
            HicpFlashCore => Shock::Ea {
                headline: 0.0,
                core: s,
            },
            HicpFinal => Shock::Ea {
                headline: s,
                core: 0.0,
            },
            FrCpiFlash | FrCpiFinal => {
                let ea = m.beta_fr_cpi * s;
                if p.kind == FrCpiFlash {
                    self.headline_pp += ea;
                }
                Shock::FrCpi { s, ea }
            }
            EiaCrudeStocks => Shock::Brent {
                pct: m.z(p.kind, s) * m.eia_brent_pct_per_sd,
            },
            kind => match (m.beta(kind), m.loading(kind)) {
                (Some(beta), _) => {
                    if kind.is_national_flash() {
                        self.headline_pp += beta * s;
                    }
                    Shock::Ea {
                        headline: beta * s,
                        core: 0.0,
                    }
                }
                (None, Some(loading)) => Shock::Loading {
                    loading,
                    z: m.z(kind, s),
                },
                (None, None) => unreachable!("{kind:?} has a β or a loading"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(kind: PrintKind, actual: f64, consensus: f64) -> MacroPrint {
        MacroPrint {
            id: "x".into(),
            kind,
            actual,
            consensus,
            prior: consensus,
        }
    }

    fn p() -> MarketParams {
        MarketParams::default()
    }

    /// Jumps at 1y and 10y of the prints read in order by one reader.
    fn jumps(prints: &[MacroPrint]) -> (f64, f64) {
        let mut r = ReadAcross::default();
        prints.iter().fold((0.0, 0.0), |(a, b), pr| {
            let shock = r.take(&p(), pr);
            (
                a + print_jump_bp(&p(), &shock, 1.0),
                b + print_jump_bp(&p(), &shock, 10.0),
            )
        })
    }

    #[test]
    fn golden_ea_flash_jump_is_unchanged() {
        // EA flash 1.9 vs 1.7, core 2.4 vs 2.2, as on 3 March, through the macro path: the
        // numbers of `golden_flash_jump`, to the bit. 1y: 100·0.7·0.2/1 = 14 bp headline, plus
        // 12·e^(−1/5)·0.2 = 1.964984 bp core.
        let mut r = ReadAcross::default();
        let h = r.take(&p(), &print(PrintKind::HicpFlashHeadline, 1.9, 1.7));
        let c = r.take(&p(), &print(PrintKind::HicpFlashCore, 2.4, 2.2));
        for tau in [1.0, 2.0, 10.0, 30.0] {
            let before = p().flash_jump_bp(tau, 1.9 - 1.7, 0.0);
            assert_eq!(print_jump_bp(&p(), &h, tau).to_bits(), before.to_bits());
            let core = p().flash_jump_bp(tau, 0.0, 2.4 - 2.2);
            assert_eq!(print_jump_bp(&p(), &c, tau).to_bits(), core.to_bits());
        }
        let one = print_jump_bp(&p(), &h, 1.0) + print_jump_bp(&p(), &c, 1.0);
        assert!((one - (14.0 + 12.0 * (-0.2_f64).exp() * 0.2)).abs() < 1e-9);
    }

    #[test]
    fn golden_national_flash_read_across() {
        // IT flash 1.6 vs 1.0 (s = 0.6 pp), β_IT = 0.229: EA-equivalent 0.1374 pp.
        // 1y: 100·0.7·0.1374/1 = 9.618 bp; 10y: 0.9618 bp. The effective consensus of an EA flash
        // expected at 1.7 is then 1.8374.
        let mut r = ReadAcross::default();
        let shock = r.take(&p(), &print(PrintKind::ItHicpFlash, 1.6, 1.0));
        assert!((print_jump_bp(&p(), &shock, 1.0) - 9.618).abs() < 1e-9);
        assert!((print_jump_bp(&p(), &shock, 10.0) - 0.9618).abs() < 1e-9);
        assert!((r.effective_consensus(1.7) - 1.8374).abs() < 1e-12);
        // An EA flash at 1.9: ŝ = 1.9 − 1.8374 = 0.0626 pp, 1y 4.382 bp; then the state is spent.
        let ea = r.take(&p(), &print(PrintKind::HicpFlashHeadline, 1.9, 1.7));
        assert!((print_jump_bp(&p(), &ea, 1.0) - 4.382).abs() < 1e-9);
        assert!(r.headline_pp.abs() < 1e-15);
        // A national final: β·(actual − flash). DE 2.1 vs flash 2.0: 0.374·0.1 = 0.0374 pp, 2.618 bp
        // at 1y; it does not touch the read-across.
        let mut r = ReadAcross::default();
        let fin = r.take(&p(), &print(PrintKind::DeHicpFinal, 2.1, 2.0));
        assert!((print_jump_bp(&p(), &fin, 1.0) - 2.618).abs() < 1e-9);
        assert!(r.headline_pp.abs() < 1e-15);
        // An unrevised EA final moves nothing.
        let flat = r.take(&p(), &print(PrintKind::HicpFinal, 1.9, 1.9));
        assert!(print_jump_bp(&p(), &flat, 1.0).abs() < 1e-12);
    }

    #[test]
    fn golden_read_across_counts_once() {
        // DE +0.3, FR −0.1, IT +0.6, ES +0.2 pp, then the EA flash 0.2 pp above its consensus:
        // the five sum to the move of the EA surprise alone, flash_jump_bp(τ, 0.2, 0) =
        // 14 bp at 1y, 1.4 bp at 10y, whatever the national surprises.
        let national = [
            print(PrintKind::DeHicpFlash, 2.3, 2.0),
            print(PrintKind::FrHicpFlash, 0.9, 1.0),
            print(PrintKind::ItHicpFlash, 1.6, 1.0),
            print(PrintKind::EsHicpFlash, 2.7, 2.5),
        ];
        let mut all = national.to_vec();
        all.push(print(PrintKind::HicpFlashHeadline, 1.9, 1.7));
        let (one, ten) = jumps(&all);
        assert!(
            (one - 14.0).abs() < 1e-9 && (ten - 1.4).abs() < 1e-9,
            "{one} {ten}"
        );
        // Without the EA flash, the national flashes alone: 0.374·0.3 − 0.155·0.1 + 0.229·0.6 +
        // 0.164·0.2 = 0.1122 − 0.0155 + 0.1374 + 0.0328 = 0.2669 pp, 18.683 bp at 1y.
        let (one, _) = jumps(&national);
        assert!((one - 18.683).abs() < 1e-9, "{one}");
    }

    #[test]
    fn golden_ppi_loading() {
        // EA PPI 0.8 vs 0.3 m/m: z = 0.5 / 0.5 = 1 sd. L(τ) = 0.4·e^(−τ/3): 1y 0.286613 bp,
        // 10y 0.4·e^(−10/3) = 0.014270 bp.
        let (one, ten) = jumps(&[print(PrintKind::EaPpi, 0.8, 0.3)]);
        assert!((one - 0.4 * (-1.0_f64 / 3.0).exp()).abs() < 1e-12);
        assert!((one - 0.286_613).abs() < 1e-6 && (ten - 0.014_270).abs() < 1e-6);
        // A wild print is clipped at 4 sd: 3.3 vs 0.3 is 6 sd, read as 4.
        let (wild, _) = jumps(&[print(PrintKind::EaPpi, 3.3, 0.3)]);
        assert!((wild - 4.0 * 0.286_613).abs() < 1e-5);
    }

    #[test]
    fn golden_ecb_hawkish_lowers_the_long_end() {
        // A 25 bp hike against 15 bp expected: z = 10 / 5 = 2 sd. L(τ) = −0.5·e^(−τ/5) − 0.3:
        // 1y 2·(−0.5·0.818731 − 0.3) = −1.418731 bp; 10y 2·(−0.5·0.135335 − 0.3) = −0.735335 bp;
        // 30y 2·(−0.5·0.002479 − 0.3) = −0.602479 bp: the long end lower too.
        let (one, ten) = jumps(&[print(PrintKind::EcbRate, 25.0, 15.0)]);
        assert!((one + 1.418_731).abs() < 1e-6 && (ten + 0.735_335).abs() < 1e-6);
        let mut r = ReadAcross::default();
        let shock = r.take(&p(), &print(PrintKind::EcbRate, 25.0, 15.0));
        assert!((print_jump_bp(&p(), &shock, 30.0) + 0.602_479).abs() < 1e-6);
        // A hawkish speech trims the front only: tone +1, 1y −0.3·e^(−1/3) = −0.214959 bp.
        let (speech, long) = jumps(&[print(PrintKind::EcbSpeech, 1.0, 0.0)]);
        assert!((speech + 0.214_959).abs() < 1e-6 && long.abs() < 0.02);
    }

    #[test]
    fn golden_fr_cpi_moves_the_fr_ea_spread() {
        // FR CPI flash 1.2 vs 1.0 (s = 0.2 pp), β_FR^CPI = 0.194. FR curve at 1y: 100·0.7·0.2 =
        // 14 bp; EA curve: 100·0.7·0.0388 = 2.716 bp; the FR–EA spread takes the rest, 11.284 bp.
        // At 10y: 1.4, 0.2716, 1.1284 bp.
        let mut r = ReadAcross::default();
        let shock = r.take(&p(), &print(PrintKind::FrCpiFlash, 1.2, 1.0));
        for (tau, fr, ea) in [(1.0, 14.0, 2.716), (10.0, 1.4, 0.2716)] {
            assert!((shock.fr_jump_bp(&p(), tau) - fr).abs() < 1e-9);
            assert!((print_jump_bp(&p(), &shock, tau) - ea).abs() < 1e-9);
        }
        // Its EA share reads across into the EA flash: 0.0388 pp.
        assert!((r.headline_pp - 0.0388).abs() < 1e-12);
        assert!((shock.fr_ea_jump_bp(&p(), 1.0) - 11.284).abs() < 1e-9);
        // Any other print moves FR as EA: the spread holds.
        let ppi = r.take(&p(), &print(PrintKind::EaPpi, 0.8, 0.3));
        assert!((ppi.fr_jump_bp(&p(), 2.0) - print_jump_bp(&p(), &ppi, 2.0)).abs() < 1e-15);
        assert!(ppi.fr_ea_jump_bp(&p(), 2.0).abs() < 1e-15);
    }

    #[test]
    fn eia_crude_stocks_move_brent_not_the_curve() {
        // A 6 mb build against none expected: 2 sd, Brent −0.8 %; the curve takes nothing direct.
        let mut r = ReadAcross::default();
        let shock = r.take(&p(), &print(PrintKind::EiaCrudeStocks, 6.0, 0.0));
        assert!((shock.brent_pct() + 0.8).abs() < 1e-12);
        assert!(print_jump_bp(&p(), &shock, 1.0).abs() < 1e-15);
    }

    #[test]
    fn every_kind_reads() {
        for kind in PrintKind::all() {
            let shock = ReadAcross::default().take(&p(), &print(kind, 1.0, 0.0));
            assert!(print_jump_bp(&p(), &shock, 5.0).is_finite(), "{kind:?}");
        }
    }

    #[test]
    fn golden_synthetic_national_flashes_are_drawn_jointly_given_the_ea_flash() {
        // Model: s_EA = β_DE·s_DE + β_IT·s_IT + ε, s_c ~ N(0, 0.2²) independent, ε ⟂ s_c with
        // Var ε = 0.1² − (0.374² + 0.229²)·0.04 = 0.01 − 0.0076928 = 0.0023072 ≥ 0, so V = 0.01.
        // Chain rule: s_DE | s_EA, then s_IT | s_EA, s_DE. Given s_DE, what is left of the EA
        // surprise, L = s_EA − β_DE·s_DE = β_IT·s_IT + ε, has variance V − β_DE²·0.04 and s_IT
        // is independent of s_DE: the same one-flash formula on (L, V'), so the pair has the
        // joint conditional law and ε stays orthogonal to both once s_EA is drawn.
        // EA 0.2 pp above. DE: share 0.374·0.04/0.01 = 1.496, mean 0.2992,
        // sd 0.2·√(1 − 0.374·1.496) = 0.2·√0.440496 = 0.132740.
        let m = MacroParams::default();
        let kinds = [PrintKind::DeHicpFlash, PrintKind::ItHicpFlash];
        let mut g = m.across_draw(0.2, kinds);
        let (mean, sd) = m.synthetic_draw(PrintKind::DeHicpFlash, Some(&g));
        assert!(
            (mean - 0.2992).abs() < 1e-12 && (sd - 0.132_740).abs() < 1e-6,
            "{mean} {sd}"
        );
        // DE comes out 0.3 above: L = 0.2 − 0.374·0.3 = 0.0878, V' = 0.01 − 0.00559504 =
        // 0.00440496. IT: share 0.229·0.04/0.00440496 = 2.079474, mean 2.079474·0.0878 =
        // 0.182578, sd 0.2·√(1 − 0.229·2.079474) = 0.2·√0.523800 = 0.144748.
        g.took(&m, PrintKind::DeHicpFlash, 0.3);
        let (mean, sd) = m.synthetic_draw(PrintKind::ItHicpFlash, Some(&g));
        assert!(
            (mean - 0.182_578).abs() < 1e-6 && (sd - 0.144_748).abs() < 1e-6,
            "{mean} {sd}"
        );
        // A kind that does not read across leaves the rest as it was.
        let before = g;
        g.took(&m, PrintKind::EaPpi, 1.0);
        assert_eq!(g, before);
    }

    #[test]
    fn golden_a_synthetic_national_flash_is_news_about_the_ea_flash() {
        // EA flash 0.2 pp above. IT: share = 0.229·0.2²/0.1² = 0.916, mean 0.916·0.2 = 0.1832 pp,
        // sd 0.2·√(1 − 0.229·0.916) = 0.2·√0.790236 = 0.177791 pp.
        let m = MacroParams::default();
        let alone = |k| m.across_draw(0.2, [k]);
        let (mean, sd) =
            m.synthetic_draw(PrintKind::ItHicpFlash, Some(&alone(PrintKind::ItHicpFlash)));
        assert!(
            (mean - 0.1832).abs() < 1e-12 && (sd - 0.177_791).abs() < 1e-6,
            "{mean} {sd}"
        );
        // Its read-across, 0.229·0.1832 = 0.041953 pp, is a share of the EA surprise, not noise.
        // FR CPI: 0.194·4 = 0.776, mean 0.1552.
        let (fr, _) = m.synthetic_draw(PrintKind::FrCpiFlash, Some(&alone(PrintKind::FrCpiFlash)));
        assert!((fr - 0.1552).abs() < 1e-12);
        // Without an EA flash that day, or another kind: around the consensus, at its sd.
        let ea = alone(PrintKind::ItHicpFlash);
        for (kind, ea, sd) in [
            (PrintKind::ItHicpFlash, None, 0.2),
            (PrintKind::EaPpi, Some(&ea), 0.5),
        ] {
            let (mean, got) = m.synthetic_draw(kind, ea);
            assert!(mean.abs() < 1e-15 && (got - sd).abs() < 1e-15, "{kind:?}");
        }
    }
}
