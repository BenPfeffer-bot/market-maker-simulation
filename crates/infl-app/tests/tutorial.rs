//! The tutorial: the start screen holds normal games behind it, and the whole course is played
//! as a player would, every option tried, at a normal and at a narrow size.

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{DAY, Store, assert_replays, fixings, fr_fixings, scenarios, tmp};
use egui::{Event, Key, LayerId, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::coach::{Shown, shown};
use infl_app::game::{GameApp, Screen};
use infl_app::layout::{Area, Layout};
use infl_app::marks;
use infl_app::panels::blotter::Tab;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session};
use infl_app::start::DayPlan;
use infl_app::store::Saved;
use infl_app::tutor::{Place, desk_view};
use infl_core::{Bp8, Instrument, Side, SimTime};
use infl_guide::{COURSE, Did, Spot, Tutorial, Waits};
use infl_voice::{Lang, Persona};

type Game = Harness<'static, GameApp>;

const NORMAL: [f32; 2] = [1600.0, 950.0];
const NARROW: [f32; 2] = [900.0, 600.0];

fn day() -> DayPlan {
    DayPlan::load(&scenarios(), DAY, &fixings(), Some(5)).unwrap()
}

/// The game, its first session journaled to `journal`. A frame is a quarter of a wall second.
fn game(saved: Saved, size: [f32; 2], journal: JournalTo) -> Game {
    let mut journal = Some(journal);
    let opener: infl_app::game::Opener = Box::new(move |seed, mut setup| {
        let to = journal.take().unwrap_or(JournalTo::Off);
        setup.fr_fixings = fr_fixings();
        Session::open_game(
            &scenarios(),
            DAY,
            &fixings(),
            Some(seed),
            to,
            Persona::plain(Lang::Fr),
            setup,
        )
    });
    let ctx = egui::Context::default();
    let g = GameApp::new(opener, day(), saved, &ctx);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, g: &mut GameApp| {
                g.show(ui);
            },
            g,
        );
    h.run_steps(2);
    h
}

fn desk(h: &Game) -> &DeskApp {
    match &h.state().screen {
        Screen::Desk(d) => d,
        Screen::Start(_) => panic!("on the start screen"),
    }
}

fn desk_mut(h: &mut Game) -> &mut DeskApp {
    match &mut h.state_mut().screen {
        Screen::Desk(d) => d,
        Screen::Start(_) => panic!("on the start screen"),
    }
}

fn on_start(h: &Game) -> bool {
    matches!(h.state().screen, Screen::Start(_))
}

fn has(h: &Game, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

/// Clicks a button and lets what it opens settle: a new screen lays its panels out over its
/// first frames.
#[track_caller]
fn press(h: &mut Game, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(8);
}

// ---------- the gate ----------

#[test]
fn fresh_the_start_screen_offers_the_tutorial_and_no_game() {
    let h = game(Saved::default(), NORMAL, JournalTo::Off);
    assert!(has(&h, "START THE TUTORIAL") && has(&h, "skip the tutorial"));
    assert!(!has(&h, "START") && h.query_by_label("player name").is_none());
}

#[test]
fn a_skip_is_confirmed_opens_games_and_is_remembered() {
    let mut h = game(Saved::default(), NORMAL, JournalTo::Off);
    press(&mut h, "skip the tutorial");
    assert!(!has(&h, "START"), "not before it is confirmed");
    press(&mut h, "no");
    assert!(has(&h, "START THE TUTORIAL"));
    press(&mut h, "skip the tutorial");
    press(&mut h, "yes, skip the tutorial");
    assert!(has(&h, "START") && has(&h, "replay the tutorial"));
    // A restart reads what was written.
    let mut store = Store::default();
    h.state().store(&mut store);
    let h = game(Saved::load(&store), NORMAL, JournalTo::Off);
    assert!(has(&h, "START") && !has(&h, "START THE TUTORIAL"));
    assert_eq!(Saved::load(&store).tutorial, Tutorial::Skipped);
}

#[test]
fn a_tutorial_left_resumes_at_its_chapter_and_skipped_on_the_desk_opens_games() {
    let mut h = game(Saved::default(), NORMAL, JournalTo::Off);
    press(&mut h, "START THE TUTORIAL");
    assert!(!on_start(&h));
    assert_eq!(desk(&h).session.seed(), infl_app::start::TUTORIAL_SEED);
    let rfq = COURSE.iter().position(|c| c.lesson.id == "rfq").unwrap();
    desk_mut(&mut h).start_course(rfq);
    h.run_steps(2);
    let mut store = Store::default();
    h.state().store(&mut store);
    let saved = Saved::load(&store);
    assert_eq!(
        saved.tutorial,
        Tutorial::Running {
            chapter: "rfq".into(),
            replay: false,
        }
    );
    let label = format!(
        "RESUME THE TUTORIAL (chapter {} of {})",
        rfq + 1,
        COURSE.len()
    );
    let mut h = game(saved, NORMAL, JournalTo::Off);
    assert!(has(&h, &label) && !has(&h, "START"));
    press(&mut h, &label);
    let place = desk(&h).session.tutor().course();
    assert_eq!(place, Some(Place::Playing(rfq)));
    // Skipped from the strip, with its confirmation.
    press(&mut h, "passer le tutoriel");
    assert!(desk(&h).session.tutor().course().is_some(), "not yet");
    press(&mut h, "oui, passer");
    assert_eq!(desk(&h).tutorial, Tutorial::Skipped);
    assert!(desk(&h).session.tutor().course().is_none());
    let mut store = Store::default();
    h.state().store(&mut store);
    assert_eq!(Saved::load(&store).tutorial, Tutorial::Skipped);
}

// ---------- the walk ----------

/// Clicks where a widget is, as a hand would.
fn click_at(h: &mut Game, r: Rect) {
    let pos: Pos2 = r.center();
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(2);
}

fn type_line(h: &mut Game, line: &str) {
    h.event(Event::Text(line.into()));
    h.step();
    h.key_press(Key::Enter);
    h.run_steps(2);
}

/// What a player types at a step that waits for the market; none: it waits.
fn answer(d: &DeskApp, w: Waits) -> Option<String> {
    let sim = d.session.sim();
    let ten = Instrument::HicpZc("10y".parse().unwrap());
    let touch = desk_view(sim).touch.get(&ten).copied();
    let platform = || {
        let all = sim.platforms();
        let p = all
            .iter()
            .find(|p| p.asks_player() || p.has_player())
            .cloned();
        p.map(|p| (p.id, p.lines[0]))
    };
    let flatten = || {
        let positions = sim.player_book().positions();
        let (instr, mm) = positions.into_iter().max_by_key(|(_, mm)| mm.abs())?;
        let verb = if mm > 0 { "hit" } else { "lift" };
        Some(format!("{verb} {instr} {}", mm.abs()))
    };
    // The bonds the linkers chapter bought, sold back once the swaps are flat.
    let bonds = || {
        let r = sim.player_bond_risk();
        let p = r.positions.into_iter().find(|p| p.face_mm > 0)?;
        Some(format!("hit {} {}", p.code, p.face_mm))
    };
    match w {
        Waits::Take(Side::Buy) => Some("mine 10y 10".into()),
        Waits::Take(Side::Sell) => Some("yours 10y 10".into()),
        // Whatever part of the ten millions is still missing.
        Waits::FirstTrade => {
            let held = sim.player_book().position(ten);
            (held < 10).then(|| format!("lift 10y {}", 10 - held))
        }
        Waits::AtRisk => Some("lift 10y 10".into()),
        Waits::Flat | Waits::FlatFront => flatten().or_else(bonds),
        Waits::Resting => touch.map(|(bid, _)| format!("bid 10y {} 25", Bp8(bid.0 - 8))),
        Waits::TwoWay => touch.map(|(b, o)| format!("10y {}/{} 10", Bp8(b.0 - 8), Bp8(o.0 + 8))),
        Waits::NoOrders => Some("cxl all".into()),
        Waits::Quoted => {
            let r = desk_view(sim).rfqs.into_iter().next()?;
            let (bid, offer) = desk_view(sim).touch.get(&r.instr).copied()?;
            let px = if r.side == Side::Buy { bid } else { offer };
            Some(format!("q {} {px}", r.id))
        }
        Waits::SpreadTrade => Some("lift 5s10s 10".into()),
        Waits::FlyTrade => Some("lift 5s10s30s 10".into()),
        Waits::FrTrade => Some("lift fr10y 10".into()),
        Waits::BondTrade => Some("lift DBRI33 10".into()),
        Waits::Joined => platform().map(|(id, _)| format!("join {id}")),
        Waits::Interest => platform().map(|(id, line)| format!("int #{id} {line} buy 10")),
        Waits::Axe => Some("axe 10y buy 25".into()),
        Waits::Shown => touch.map(|(bid, _)| format!("show 10y {} bid 25", Bp8(bid.0 + 1))),
        Waits::ShowOver => {
            let shows = sim.player_shows();
            let told = shows.iter().find(|s| s.told.is_some())?;
            Some(format!("spin {}", told.id))
        }
        Waits::Did(d) => Some(
            match d {
                Did::Accel => "x10",
                Did::Pause => "pause",
                Did::Resume => "go",
                Did::Ack => "ack",
                Did::Help => "help",
                Did::Voice => "voice en",
                Did::Mute => "mute",
                Did::Debrief => "debrief",
                Did::Desk => "desk",
                // A click on a card, in no chapter of the course.
                Did::NextCard => return None,
            }
            .into(),
        ),
        Waits::RfqOpen
        | Waits::Settled
        | Waits::Invited
        | Waits::AuctionOpen
        | Waits::AuctionClose
        | Waits::Print
        | Waits::Over
        | Waits::HedgedElsewhere
        | Waits::Read
        | Waits::Look(_) => None,
    }
}

/// Of a step that waits for the market to come to it: as fast as the market goes.
fn waits(w: Waits) -> bool {
    matches!(
        w,
        Waits::RfqOpen
            | Waits::Settled
            | Waits::Invited
            | Waits::AuctionOpen
            | Waits::AuctionClose
            | Waits::Print
            | Waits::Over
            | Waits::ShowOver
    )
}

/// Where the strip points, checked: in the window, not under the strip.
#[track_caller]
fn pointed(h: &Game, at: &str) -> Option<(Spot, Rect)> {
    let d = desk(h);
    let (spot, r) = d.coach.pointed?;
    let screen = h.ctx.content_rect();
    let strip = d.coach.strip.expect("a strip");
    assert!(
        screen.contains_rect(r),
        "{at}: {spot:?} at {r:?} out of {screen:?}"
    );
    if !matches!(spot, Spot::Action) {
        assert!(
            !r.intersects(strip),
            "{at}: {spot:?} at {r:?} under the strip {strip:?}"
        );
        // Nothing floats over it: no window or pop-up but the one it is in.
        let owner = d.coach.pointed_layer.expect("drawn in a layer");
        let layers: Vec<(LayerId, Rect)> = h.ctx.memory(|m| {
            let visible = m.areas().visible_layer_ids();
            let floating = m.layer_ids().filter(|l| visible.contains(l));
            let floating = floating
                .filter(|l| matches!(l.order, egui::Order::Middle | egui::Order::Foreground));
            floating
                .filter_map(|l| Some((l, m.area_rect(l.id)?)))
                .collect()
        });
        let over = covering(r, owner, &layers);
        assert!(
            over.is_empty(),
            "{at}: {spot:?} at {r:?} in {owner:?} under {over:?}"
        );
    }
    Some((spot, r))
}

/// Of the floating `layers`, back to front, those over `r` that are not `owner`, the one it is
/// drawn in.
fn covering(r: Rect, owner: LayerId, layers: &[(LayerId, Rect)]) -> Vec<LayerId> {
    // In front of it: after it; all of them over the dock, which is not floating.
    let front = layers
        .iter()
        .position(|(l, _)| *l == owner)
        .map_or(0, |n| n + 1);
    let over = layers[front..].iter().filter(|(_, a)| a.intersects(r));
    over.map(|(l, _)| *l).collect()
}

#[test]
fn a_window_over_the_whole_target_covers_it() {
    let target = Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(80.0, 16.0));
    let window = |n: &str, at: Rect| (LayerId::new(egui::Order::Middle, egui::Id::unique(n)), at);
    let (dock, auction) = (
        LayerId::background(),
        window("auction", target.expand(40.0)),
    );
    let popup = window("popup", target.expand(200.0));
    let aside = window("aside", target.translate(egui::vec2(500.0, 0.0)));
    // The target in the dock: a pop-up over the whole of it covers it.
    assert_eq!(covering(target, dock, &[aside, popup]), vec![popup.0]);
    // The target in the auction window: the window itself does not, one in front does.
    assert_eq!(covering(target, auction.0, &[auction]), vec![]);
    assert_eq!(
        covering(target, auction.0, &[auction, popup]),
        vec![popup.0]
    );
    assert_eq!(covering(target, auction.0, &[popup, auction]), vec![]);
}

/// Every price written in a command of the step's text is one of the screen, to an eighth.
#[track_caller]
fn prices_are_the_screens(d: &mut DeskApp, step: &infl_guide::Step, at: &str) {
    use infl_core::Command as C;
    let (text, screen) = d.session.with_tutor(|t, v| {
        let vars = t.vars(v);
        let text =
            t.content().step_text(step.text_key, &vars) + &t.content().hint(step.text_key, &vars);
        let near = |p: i64| [p - 1, p, p + 1];
        let mut screen: BTreeSet<i64> = v
            .touch
            .values()
            .flat_map(|(b, o)| near(b.0).into_iter().chain(near(o.0)))
            .collect();
        let at = |n| {
            v.touch
                .get(&Instrument::HicpZc(infl_core::Tenor::years(n).unwrap()))
        };
        // The broker's spreads.
        let spreads = v.spreads.values();
        screen.extend(spreads.flat_map(|(b, o)| near(b.0).into_iter().chain(near(o.0))));
        // A two-way a bp wider than the 10y.
        if let Some((b10, o10)) = at(10) {
            screen.extend(near(b10.0 - 8));
            screen.extend(near(o10.0 + 8));
        }
        // The broker's flies, the FR lines, the bond screens.
        let flies = v
            .flies
            .values()
            .chain(v.fr.values())
            .chain(v.bonds.values());
        screen.extend(flies.flat_map(|(b, o)| near(b.0).into_iter().chain(near(o.0))));
        (text, screen)
    });
    assert!(!text.contains("<prix>"), "{at}: {text}");
    for line in text.split('`').skip(1).step_by(2) {
        let Ok(cmd) = line.parse::<C>() else { continue };
        let prices: Vec<Bp8> = match &cmd {
            C::Post { px, .. }
            | C::QuoteRfq { px, .. }
            | C::AxeQuote { px, .. }
            | C::PostSpread { px, .. }
            | C::Show { px, .. }
            | C::PostFly { px, .. }
            | C::BondPost { px, .. } => vec![*px],
            C::TwoWay { bid, offer, .. }
            | C::TwoWaySpread { bid, offer, .. }
            | C::TwoWayFly { bid, offer, .. } => vec![*bid, *offer],
            C::Axe { px, .. } => px.iter().copied().collect(),
            _ => vec![],
        };
        for p in prices {
            assert!(
                screen.contains(&p.0),
                "{at}: `{line}` has {p}, not on the screen"
            );
        }
    }
}

/// Frames a step may last at most, a quarter of a wall second each.
const PATIENCE: usize = 4000;

/// Plays the whole course, every option tried. `picture`: called once per step, when it points.
fn walk(size: [f32; 2], name: &str, mut picture: impl FnMut(&mut Game, usize)) -> PathBuf {
    let journal = tmp(&format!("tutorial-{name}.jsonl"));
    let mut h = game(Saved::default(), size, JournalTo::At(journal.clone()));
    press(&mut h, "START THE TUTORIAL");
    assert!(!on_start(&h), "the tutorial's game is open");
    let mut steps = 0;
    let mut last = None;
    let mut frames = 0;
    let mut typed = BTreeSet::new();
    let mut pictured = false;
    let mut seen = BTreeSet::new();
    loop {
        let d = desk(&h);
        let Some(now) = shown(&d.session) else {
            assert_eq!(
                d.session.tutor().course(),
                Some(Place::Done),
                "{name}: nothing shown"
            );
            break;
        };
        let key = match now {
            Shown::Step(s) => s.id,
            Shown::Offer(i) => COURSE[i].lesson.id,
        };
        if last != Some(key) {
            // The bar's examples are the screen's prices.
            let ten = Instrument::HicpZc("10y".parse().unwrap());
            let touch = desk_view(d.session.sim()).touch.get(&ten).copied();
            if let Some((bid, offer)) = touch {
                let two_way = format!("10y {}/{} 25", Bp8(bid.0 - 1), Bp8(offer.0 + 1));
                let hint = desk_mut(&mut h).bar_hint();
                assert!(
                    hint.contains(&two_way),
                    "{name} {key}: {hint} is not {two_way}"
                );
            }
            if let Shown::Step(step) = now {
                prices_are_the_screens(desk_mut(&mut h), step, &format!("{name} {key}"));
            }
            seen.insert(key);
            last = Some(key);
            steps += 1;
            frames = 0;
            typed.clear();
            pictured = false;
        }
        let d = desk(&h);
        frames += 1;
        let t = d.session.sim().time();
        assert!(frames < PATIENCE, "{name}: stuck at {key} at {t}");
        let step = match now {
            Shown::Step(s) => Some(s),
            Shown::Offer(_) => None,
        };
        let spots = step.map_or(&[][..], |s| s.spots);
        let at = format!("{name} {key} at {t}");
        let found = pointed(&h, &at);
        if !spots.is_empty() && found.is_none() {
            // A frame for the layout to settle, then it must point.
            assert!(frames < 6, "{at}: points at nothing of {spots:?}");
            h.run_steps(1);
            continue;
        }
        // A row or a price the text reads is in sight, not only its panel: scrolled to if need
        // be; or the button that brings its panel.
        let row = |f: Option<(Spot, Rect)>| f.is_some_and(|(s, _)| s.is_row() || s == Spot::Action);
        if spots.first().is_some_and(|s| s.is_row()) && !row(found) {
            assert!(frames < 12, "{at}: {spots:?} out of sight, at {found:?}");
            // Read at a player's pace: an RFQ does not expire while its row comes in sight.
            let waiting = step.is_none_or(|s| waits(s.waits_for));
            if !waiting && desk(&h).session.pacer().accel() > 10 {
                type_line(&mut h, "x1");
            }
            h.run_steps(1);
            continue;
        }
        if !pictured {
            pictured = true;
            picture(&mut h, steps);
        }
        let w = step.map(|s| s.waits_for);
        let action = desk(&h).coach.pointed.filter(|(s, _)| *s == Spot::Action);
        match w {
            // A button of the strip: the view to put in front first, else the step's own.
            None | Some(Waits::Read | Waits::Look(_)) => {
                let marked = action.map(|(_, r)| r).or(desk(&h).coach.action);
                let r = marked.unwrap_or_else(|| panic!("{at}: no button to press"));
                click_at(&mut h, r);
            }
            Some(_) if action.is_some() => click_at(&mut h, action.unwrap().1),
            Some(w) => {
                let line = answer(desk(&h), w);
                let line = line.filter(|l| typed.insert(l.clone()) || frames % 40 == 0);
                match line {
                    Some(line) => {
                        // Answered at once: a quote is not left to expire at full speed.
                        if desk(&h).session.pacer().accel() > 10 && !waits(w) {
                            type_line(&mut h, "x1");
                        }
                        type_line(&mut h, &line);
                    }
                    None => {
                        if waits(w) && desk(&h).session.pacer().accel() < 60 {
                            type_line(&mut h, "x60");
                        }
                        h.run_steps(1);
                    }
                }
            }
        }
    }
    let d = desk(&h);
    assert_eq!(d.tutorial, Tutorial::Finished);
    for c in COURSE {
        let done = d.session.tutor().guide().is_done(c.lesson.id);
        assert!(done, "{name}: {} has a step skipped", c.lesson.id);
    }
    // Only what the market brought by itself may have passed between two looks of the driver.
    let all = COURSE.iter().flat_map(|c| c.lesson.steps.iter());
    for s in all.filter(|s| !seen.contains(s.id)) {
        let by_hand = matches!(s.waits_for, Waits::Read | Waits::Look(_) | Waits::Did(_));
        assert!(!by_hand, "{name}: {} was never shown", s.id);
    }
    assert!(steps > 80, "{steps}");
    // The fly, the FR line and the linker were traded, not skipped as off.
    let traded = ["flies.traiter", "flies.plat", "spreads.traiter"];
    for id in traded
        .into_iter()
        .chain(["linkers.fr_traiter", "linkers.obligations"])
    {
        assert!(seen.contains(id), "{name}: {id} was skipped");
    }
    assert!(!desk(&h).session.sim().flies().is_empty());
    // Flat at the end of the linkers chapter means the bonds too.
    let bonds = desk(&h).session.sim().player_bond_risk().positions;
    assert!(bonds.iter().all(|p| p.face_mm == 0), "{name}: {bonds:?}");
    // The game was journaled as any other: it replays to the same events.
    let (path, hash) = desk_mut(&mut h).session.finish().expect("journaled");
    let commands = assert_replays(&path, hash);
    assert!(commands > 15, "{commands}");
    path
}

#[test]
fn the_whole_course_is_played_at_a_normal_size() {
    walk(NORMAL, "normal", |_, _| {});
}

#[test]
fn the_whole_course_is_played_at_a_narrow_size() {
    walk(NARROW, "narrow", |_, _| {});
}

/// Writes `target/infl-app-tutorial-<nn>-<normal|narrow>.png`, one per step. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test tutorial -- --ignored`.
#[test]
#[ignore]
fn pictures() {
    for (size, name) in [(NORMAL, "normal"), (NARROW, "narrow")] {
        walk(size, name, |h, n| {
            let out = common::root().join(format!("target/infl-app-tutorial-{n:02}-{name}.png"));
            // The strip takes its height from the frame before: the settled one, the market
            // held meanwhile (not journaled, not a command).
            let running = !desk(h).session.pacer().paused();
            if running {
                desk_mut(h).session.toggle_pause();
            }
            h.run_steps(2);
            h.render().expect("wgpu render").save(&out).unwrap();
            if running {
                desk_mut(h).session.toggle_pause();
            }
        });
    }
}

#[test]
fn the_time_of_the_course_holds_what_it_waits_for() {
    let d = day();
    let (seed, setup) = infl_app::start::Choices::default()
        .tutorial_setup(&d)
        .unwrap();
    assert_eq!(seed, infl_app::start::TUTORIAL_SEED);
    let (from, to) = (setup.from.unwrap(), setup.to.unwrap());
    let print = *d.prints.iter().min().unwrap();
    assert!(from < print && print < to, "the flash");
    assert!(setup.prefs.brokers && setup.prefs.platforms && setup.auctions && setup.spreads);
    assert!(to < SimTime::from_hms(18, 0, 0));
}

// ---------- review of aa87c9f ----------

/// The step or the offer the strip shows.
fn now(h: &Game) -> &'static str {
    match shown(&desk(h).session) {
        Some(Shown::Step(s)) => s.id,
        Some(Shown::Offer(i)) => COURSE[i].lesson.id,
        None => "",
    }
}

/// The tutorial's game at `step`: its chapter begun, tried if it is an option, and the steps
/// before skipped with the strip.
fn course_at(h: &mut Game, step: &str) {
    let lesson = step.split('.').next().unwrap();
    let i = COURSE.iter().position(|c| c.lesson.id == lesson).unwrap();
    desk_mut(h).start_course(i);
    h.run_steps(4);
    if now(h) == lesson {
        press(h, "essayer");
    }
    for _ in 0..30 {
        if now(h) == step {
            return;
        }
        press(h, "passer");
    }
    panic!("never at {step}, at {}", now(h));
}

fn tutorial_game() -> Game {
    let mut h = game(Saved::default(), NORMAL, JournalTo::Off);
    press(&mut h, "START THE TUTORIAL");
    h
}

fn panels(d: &DeskApp) -> Vec<&'static str> {
    let (dock, _) = d.layout().build();
    dock.iter_all_tabs().map(|(_, p)| p.kind.name()).collect()
}

#[test]
fn a_replay_left_halfway_keeps_normal_games_open() {
    let mut saved = Saved::default();
    saved.tutorial = Tutorial::Finished;
    let mut h = game(saved, NORMAL, JournalTo::Off);
    press(&mut h, "replay the tutorial");
    assert!(!on_start(&h));
    let mut store = Store::default();
    h.state().store(&mut store);
    let h = game(Saved::load(&store), NORMAL, JournalTo::Off);
    assert!(has(&h, "START"), "the replay locked normal games again");
}

#[test]
fn no_free_lesson_starts_over_the_course() {
    let mut h = tutorial_game();
    press(&mut h, "essayer");
    let before = now(&h);
    let free = &infl_guide::LESSONS[0];
    desk_mut(&mut h).session.with_tutor(|t, v| t.begin(free, v));
    h.run_steps(2);
    assert_eq!(now(&h), before);
    assert_eq!(desk(&h).session.tutor().course(), Some(Place::Playing(0)));
}

#[test]
fn a_step_opens_its_maths_lesson_in_the_maths_panel() {
    use infl_guide::maths::{MathsText, Theme};
    let mut h = tutorial_game();
    course_at(&mut h, "risque.dv01");
    let text = MathsText::french();
    let lesson = text.lesson(Theme::Dv01);
    let maths = PaneKind::Maths.name();
    assert!(!panels(desk(&h)).contains(&maths));
    press(&mut h, &format!("leçon : {}", lesson.title));
    assert!(panels(desk(&h)).contains(&maths));
    // On that lesson, not on the first one: its words are shown.
    assert!(has(&h, &lesson.about), "{}", lesson.about);
    assert!(!has(&h, &text.lesson(Theme::Zc).about));
    // The step is still the one read.
    assert_eq!(now(&h), "risque.dv01");
}

#[test]
fn a_fresh_tutorial_offers_the_first_steps_and_lets_them_be_skipped() {
    let mut h = tutorial_game();
    assert_eq!(now(&h), "premiers");
    assert_eq!(desk(&h).session.tutor().course(), Some(Place::Offered(0)));
    press(&mut h, "passer ce chapitre");
    assert_eq!(now(&h), "bureau.bienvenue");
    assert_eq!(desk(&h).session.tutor().course(), Some(Place::Playing(1)));
}

#[test]
fn open_auctions_opens_auctions_not_a_screen_standing_in() {
    let mut h = tutorial_game();
    course_at(&mut h, "encheres.panneau");
    let auctions = PaneKind::Auctions.name();
    assert!(!panels(desk(&h)).contains(&auctions));
    press(&mut h, &format!("ouvrir {auctions}"));
    assert!(panels(desk(&h)).contains(&auctions));
    assert_eq!(now(&h), "encheres.simples");
}

#[test]
fn a_closed_panel_is_offered_back_though_the_bar_is_in_sight() {
    for (step, kind) in [
        ("flies.traiter", PaneKind::Spreads),
        ("rfq.coter", PaneKind::blotter()),
    ] {
        let mut h = tutorial_game();
        let runs = Layout::docked(Area::tabs(vec![Pane::new(PaneKind::Runs, 1)]));
        desk_mut(&mut h).arrange(runs);
        course_at(&mut h, step);
        h.run_steps(4);
        let open = format!("ouvrir {}", kind.name());
        assert!(h.query_by_label(&open).is_some(), "{step}: no `{open}`");
        let pointed = desk(&h).coach.pointed.map(|(spot, _)| spot);
        assert_eq!(pointed, Some(Spot::Action), "{step}");
    }
}

#[test]
fn open_blotter_opens_a_new_one_on_the_tab_asked() {
    let mut h = tutorial_game();
    let runs = Layout::docked(Area::tabs(vec![Pane::new(PaneKind::Runs, 1)]));
    desk_mut(&mut h).arrange(runs);
    course_at(&mut h, "ordres.voir");
    press(&mut h, &format!("ouvrir {}", PaneKind::blotter().name()));
    let (dock, _) = desk(&h).layout().build();
    let tab = dock.iter_all_tabs().find_map(|(_, p)| match &p.kind {
        PaneKind::Blotter(view) => Some(view.tab),
        _ => None,
    });
    assert_eq!(tab, Some(Tab::Orders));
}

#[test]
fn the_price_the_tutorial_says_to_click_prepares_a_line() {
    let mut h = tutorial_game();
    course_at(&mut h, "bureau.prix");
    h.run_steps(4);
    let (spot, r) = desk(&h).coach.pointed.expect("it points");
    let bid10 = Spot::Price {
        years: 10,
        side: Side::Buy,
    };
    assert_eq!(spot, bid10);
    click_at(&mut h, r);
    let line = &desk(&h).bar.input;
    assert!(line.starts_with("hit 10y "), "`{line}`");
}

#[test]
fn leaving_the_course_leaves_no_price_to_scroll_to() {
    let mut h = tutorial_game();
    course_at(&mut h, "bureau.prix");
    h.run_steps(2);
    let bid10 = Spot::Price {
        years: 10,
        side: Side::Buy,
    };
    assert!(marks::wanted(&h.ctx, bid10));
    press(&mut h, "passer le tutoriel");
    press(&mut h, "oui, passer");
    assert!(!marks::wanted(&h.ctx, bid10));
}

// ---------- the first trade's traps ----------

/// Runs the market until the strip shows the hint of `step`.
#[track_caller]
fn until_hinted(h: &mut Game, step: &str) {
    for _ in 0..PATIENCE {
        assert_eq!(now(h), step);
        if desk_mut(h).session.with_tutor(|t, _| t.hinted()) {
            h.run_steps(2);
            return;
        }
        if desk(h).session.pacer().accel() < 60 {
            type_line(h, "x60");
        }
        h.run_steps(1);
    }
    panic!("no hint at {step}");
}

/// Types `line` at a player's pace, the market running (a reading step pauses it), then lets
/// the course see what it did.
#[track_caller]
fn trade(h: &mut Game, line: &str) {
    if desk(h).session.pacer().paused() {
        type_line(h, "go");
    }
    if desk(h).session.pacer().accel() > 1 {
        type_line(h, "x1");
    }
    type_line(h, line);
    h.run_steps(4);
    let said = desk(h).bar.message.clone();
    assert!(
        said.as_ref().is_some_and(|(_, bad)| !bad),
        "{line}: {said:?}"
    );
}

/// The hint line of the strip, once shown.
fn hint_line(h: &Game) -> String {
    let word = desk(h).session.tutor().ui("lesson.hint");
    let line = h.query_all_by_label_contains(&word).next();
    line.and_then(|n| n.value()).unwrap_or_default()
}

/// A beginner's first trade gone wrong: fifteen millions of 10y bought instead of ten, then a
/// 5y bought on top. The strip's hint names the command out of each, and following it moves
/// the course on.
fn first_trade_traps(size: [f32; 2], mut picture: impl FnMut(&mut Game, &str)) {
    let mut h = game(Saved::default(), size, JournalTo::Off);
    press(&mut h, "START THE TUTORIAL");
    course_at(&mut h, "premiers.acheter");
    trade(&mut h, "lift 10y 15");
    until_hinted(&mut h, "premiers.acheter");
    let hint = hint_line(&h);
    assert!(
        hint.contains("`hit 10y 5`"),
        "too much 10y, sell five back: {hint}"
    );
    picture(&mut h, "acheter-trop");
    trade(&mut h, "hit 10y 5");
    assert_eq!(now(&h), "premiers.position");
    trade(&mut h, "lift 5y 10");
    press(&mut h, "suite");
    press(&mut h, "suite");
    assert_eq!(now(&h), "premiers.sortir");
    trade(&mut h, "hit 10y 10");
    until_hinted(&mut h, "premiers.sortir");
    let hint = hint_line(&h);
    assert!(hint.contains("`hit 5y 10`"), "the 5y still open: {hint}");
    assert!(!hint.contains("10y"), "the 10y is closed: {hint}");
    picture(&mut h, "sortir-5y");
    trade(&mut h, "hit 5y 10");
    assert_eq!(now(&h), "premiers.suite");
}

#[test]
fn a_wrong_first_trade_is_told_its_way_back() {
    first_trade_traps(NORMAL, |_, _| {});
}

/// Writes `target/infl-app-tutorial-trap-<acheter-trop|sortir-5y>-<normal|narrow>.png`, the
/// hints of the traps. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test tutorial trap_pictures -- --ignored`.
#[test]
#[ignore]
fn trap_pictures() {
    for (size, name) in [(NORMAL, "normal"), (NARROW, "narrow")] {
        first_trade_traps(size, |h, what| {
            let file = format!("target/infl-app-tutorial-trap-{what}-{name}.png");
            h.render()
                .expect("wgpu render")
                .save(common::root().join(file))
                .unwrap();
        });
    }
}
