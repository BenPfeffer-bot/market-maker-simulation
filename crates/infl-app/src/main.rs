//! `infl-app`: the egui desk. Run from the repository root:
//! `cargo run -p infl-app --release -- 2026-03-03`.

use std::path::{Path, PathBuf};

use clap::Parser;
use infl_app::app::DeskApp;
use infl_app::debrief::{DebriefApp, DebriefView};
use infl_app::game::{GameApp, Opener};
use infl_app::session::{JournalTo, Session};
use infl_app::start::DayPlan;
use infl_app::store::Saved;
use infl_app::voice::VoiceSetup;
use infl_scenario::shipped::shipped;
use infl_voice::{Lang, Persona, VoiceConfig};

const VOICE_CONFIG: &str = "config/voice.toml";

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum VoiceArg {
    Fr,
    En,
    /// Calls in the squawk text only.
    Off,
}

#[derive(Parser)]
#[command(version, about = "EUR inflation market-making desk (egui)")]
struct Args {
    /// Scenario id (directory under --scenarios-dir).
    #[arg(default_value = "2026-03-03")]
    scenario: String,
    /// Master seed (default: the scenario's).
    #[arg(long)]
    seed: Option<u64>,
    #[arg(long, default_value_os_t = shipped("scenarios"))]
    scenarios_dir: PathBuf,
    #[arg(long, default_value_os_t = shipped("data/fixings/hicpxt_ea_i15.csv"))]
    fixings: PathBuf,
    /// FRCPIxT fixings of the FR swaps and French linkers, and of a journal debriefed with
    /// `--debrief`, as `infl-cli play --fr-fixings`.
    #[arg(long, default_value_os_t = shipped("data/fixings/frcpixt_fr_i15.csv"))]
    fr_fixings: PathBuf,
    /// Journal path (default: runs/<scenario>_seed<seed>_<unix secs>_ui.jsonl).
    #[arg(long)]
    journal: Option<PathBuf>,
    /// Straight to the desk, with the choices of the last game (the whole day at ×1 if there was
    /// none), without the start screen. So does --journal.
    #[arg(long)]
    quick: bool,
    /// Open the debrief of a saved journal instead of a session.
    #[arg(long, value_name = "JOURNAL", conflicts_with_all = ["scenario", "seed", "journal", "no_brokers", "no_platforms", "quick"])]
    debrief: Option<PathBuf>,
    /// Ignore the saved layout and start from the default one.
    #[arg(long)]
    reset_layout: bool,
    /// Without prices given to brokers (show, check, repeat, spin), whatever the settings.
    #[arg(long)]
    no_brokers: bool,
    /// With the four old auctions instead of the platforms and the board of axes, whatever the
    /// settings.
    #[arg(long)]
    no_platforms: bool,
    /// Broker voice language (`off`: squawk text only).
    #[arg(long, value_enum, default_value = "fr")]
    voice: VoiceArg,
    /// Persona id from the voice config (default: the config's, or the first in --voice).
    #[arg(long)]
    persona: Option<String>,
    #[arg(long, default_value_os_t = shipped(VOICE_CONFIG))]
    voice_config: PathBuf,
    /// Behave as if ElevenLabs were unreachable (to check the Piper fallback).
    #[arg(long)]
    simulate_offline: bool,
}

fn main() -> Result<(), String> {
    let args = Args::parse();
    if let Some(path) = &args.debrief {
        let view =
            DebriefView::of_journal(path, &args.scenarios_dir, &args.fixings, &args.fr_fixings)?;
        return show_debrief(view);
    }
    let quick = args.quick || args.journal.is_some();
    let mut journal = args.journal.map_or(JournalTo::Runs, JournalTo::At);
    // Without the default config (a run from elsewhere), the one it was built with. Without a
    // config, calls stay text-only.
    let config = match VoiceConfig::load(&args.voice_config) {
        Ok(c) => Some(c),
        Err(_) if !args.voice_config.exists() && args.voice_config == Path::new(VOICE_CONFIG) => {
            Some(VoiceConfig::builtin())
        }
        Err(e) if args.persona.is_none() => {
            eprintln!("voice off: {e}");
            None
        }
        Err(e) => return Err(e),
    };
    let lang = match args.voice {
        VoiceArg::En => Lang::En,
        VoiceArg::Fr | VoiceArg::Off => Lang::Fr,
    };
    let persona = match (&args.persona, &config) {
        (Some(id), Some(c)) => c
            .persona(id)
            .cloned()
            .ok_or_else(|| format!("unknown persona `{id}` in {}", args.voice_config.display()))?,
        (_, Some(c)) => c
            .persona(&c.default_persona)
            .filter(|p| p.lang == lang)
            .or_else(|| c.persona_for(lang))
            .cloned()
            .unwrap_or_else(|| Persona::plain(lang)),
        (_, None) => Persona::plain(lang),
    };
    let options = window(format!("infl desk — {}", args.scenario));
    eframe::run_native(
        "infl-app",
        options,
        Box::new(move |cc| {
            DeskApp::setup_style(&cc.egui_ctx);
            let mut saved = cc.storage.map(Saved::load).unwrap_or_default();
            if args.reset_layout {
                saved.reset_layout();
            }
            let day = DayPlan::load(
                &args.scenarios_dir,
                &args.scenario,
                &args.fixings,
                args.seed,
            )?;
            let voice = saved.voice.clone();
            let opener: Opener = Box::new(move |seed, mut setup| {
                setup.prefs.brokers &= !args.no_brokers;
                setup.prefs.platforms &= !args.no_platforms;
                setup.fr_fixings = args.fr_fixings.clone();
                let mut session = Session::open_game(
                    &args.scenarios_dir,
                    &args.scenario,
                    &args.fixings,
                    Some(seed),
                    // The game after the one whose path was given has its own.
                    std::mem::replace(&mut journal, JournalTo::Runs),
                    persona.clone(),
                    setup,
                )?;
                if let Some(config) = config.clone().filter(|_| args.voice != VoiceArg::Off) {
                    // The voice log sits next to the session journal (none without a journal).
                    let log = session
                        .journal_path()
                        .map(|j| j.with_extension("voice.log"));
                    let setup = VoiceSetup {
                        offline: args.simulate_offline,
                        log,
                        ..VoiceSetup::new(config, &voice)
                    };
                    session.attach_voice(setup, voice.key());
                }
                Ok(session)
            });
            let app = if quick {
                GameApp::quick(opener, day, saved)?
            } else {
                GameApp::new(opener, day, saved, &cc.egui_ctx)
            };
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| e.to_string())
}

fn window(title: String) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([1600.0, 950.0]),
        ..Default::default()
    }
}

fn show_debrief(view: DebriefView) -> Result<(), String> {
    let options = window(format!("infl debrief — {}", view.title));
    // Its own id, so that it leaves the desk's saved layout alone.
    eframe::run_native(
        "infl-app-debrief",
        options,
        Box::new(move |cc| {
            DeskApp::setup_style(&cc.egui_ctx);
            Ok(Box::new(DebriefApp::new(view)))
        }),
    )
    .map_err(|e| e.to_string())
}
