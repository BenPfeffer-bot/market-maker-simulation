//! Appearance: themes, colours, font size, row density.

mod common;

use common::ui::{Desk, app, app_to, click, desk, desk_of, painted, shows, type_line};
use common::{Store, open, root};
use egui::{Color32, Rect, Shape};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::prefs::{Density, FONT_SIZES, Palette, Prefs, Theme, UpDown, palette};
use infl_app::session::JournalTo;
use infl_app::store::{PREFS_KEY, Saved};

fn every() -> Vec<Prefs> {
    let mut out = Vec::new();
    for theme in Theme::ALL {
        for up_down in [
            UpDown::GreenRed,
            UpDown::BlueOrange,
            UpDown::Custom {
                up: [10, 200, 30],
                down: [200, 10, 30],
            },
        ] {
            for density in Density::ALL {
                out.push(Prefs {
                    theme,
                    up_down,
                    density,
                    font_size: 15.0,
                });
            }
        }
    }
    out
}

#[test]
fn they_round_trip_through_the_storage() {
    for prefs in every() {
        let mut a = DeskApp::new(open(11, JournalTo::Off), None);
        a.prefs = prefs.clone();
        let mut store = Store::default();
        a.store(&mut store);
        let saved = Saved::load(&store);
        assert_eq!(saved.notices, [""; 0]);
        let again = DeskApp::restored(open(11, JournalTo::Off), saved);
        assert_eq!(again.prefs, prefs);
    }
}

#[test]
fn values_out_of_range_are_clamped() {
    for (size, want) in [(3.0, 10.0), (10.0, 10.0), (22.0, 22.0), (90.0, 22.0)] {
        let mut store = Store::default();
        let text = format!(
            r#"{{"theme":"Light","up_down":"GreenRed","density":"Normal","font_size":{size}}}"#
        );
        store.0.insert(PREFS_KEY.into(), text);
        let saved = Saved::load(&store);
        assert!((saved.prefs.font_size - want).abs() < 1e-6, "{size}");
        assert_eq!(saved.prefs.theme, Theme::Light);
    }
    let nan = Prefs {
        font_size: f32::NAN,
        ..Prefs::default()
    };
    let size = nan.clamped().font_size;
    assert!((size - Prefs::default().font_size).abs() < 1e-6);
    assert_eq!(FONT_SIZES, 10.0..=22.0);
}

#[test]
fn preferences_that_cannot_be_read_are_the_default_ones() {
    for text in ["", "7", r#"{"theme":"Solarised"}"#] {
        let mut store = Store::default();
        store.0.insert(PREFS_KEY.into(), text.into());
        let saved = Saved::load(&store);
        assert_eq!(saved.prefs, Prefs::default());
        assert!(saved.notices.iter().any(|n| n.contains("appearance")));
    }
}

/// WCAG 2 contrast ratio.
fn contrast(a: Color32, b: Color32) -> f64 {
    let luminance = |c: Color32| {
        let lin = |x: u8| {
            let x = f64::from(x) / 255.0;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

// Every text colour is readable on the panels, 4.5 as WCAG AA asks for text.
#[test]
fn every_theme_is_readable() {
    for theme in Theme::ALL {
        for up_down in [UpDown::GreenRed, UpDown::BlueOrange] {
            let prefs = Prefs {
                theme,
                up_down,
                ..Prefs::default()
            };
            let p = prefs.palette();
            let back = prefs.visuals().panel_fill;
            for (name, c) in [
                ("up", p.up),
                ("down", p.down),
                ("bad", p.bad),
                ("alert", p.alert),
                ("dim", p.dim),
                ("mine", p.mine),
                ("text", p.text),
                ("strong", p.strong),
            ] {
                let ratio = contrast(c, back);
                assert!(ratio >= 4.5, "{theme:?} {up_down:?} {name}: {ratio:.2}");
            }
        }
    }
}

// The pair for the colour-blind: blue and orange stay apart when red and green are one
// (protanopia and deuteranopia: the blue channel is the one left to tell them).
#[test]
fn the_colour_blind_pair_differs_on_blue() {
    for theme in Theme::ALL {
        let prefs = Prefs {
            theme,
            up_down: UpDown::BlueOrange,
            ..Prefs::default()
        };
        let p = prefs.palette();
        let blue = |c: Color32| i32::from(c.b());
        assert!((blue(p.up) - blue(p.down)).abs() > 80, "{theme:?}");
        // What is the player's is not what goes up.
        assert_ne!(p.mine, p.up);
    }
}

#[test]
fn the_palette_of_the_preferences_is_the_one_the_panels_get() {
    let mut h = desk();
    assert_eq!(palette(&h.ctx), Prefs::default().palette());
    h.state_mut().prefs.theme = Theme::Light;
    h.state_mut().prefs.up_down = UpDown::BlueOrange;
    h.run_steps(2);
    let want = h.state().prefs.palette();
    assert_eq!(palette(&h.ctx), want);
    assert!(!h.ctx.global_style().visuals.dark_mode);
    let old: Vec<Color32> = {
        let d = Prefs::default().palette();
        vec![d.up, d.down, d.mine, d.text]
    };
    let colours = text_colours(&h);
    assert!(colours.contains(&want.text) || colours.contains(&want.strong));
    for c in old {
        assert!(
            !colours.contains(&c),
            "{c:?} of the dark theme is still painted"
        );
    }
}

fn text_colours(h: &Desk) -> Vec<Color32> {
    fn walk(s: &Shape, out: &mut Vec<Color32>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            Shape::Text(t) => {
                out.extend(t.galley.job.sections.iter().map(|s| s.format.color));
                out.push(t.fallback_color);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, &mut out);
    }
    out
}

fn text_heights(h: &Desk, text: &str) -> Vec<f32> {
    fn walk(s: &Shape, text: &str, out: &mut Vec<f32>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, out)),
            Shape::Text(t) if t.galley.job.text.trim() == text => out.push(t.galley.size().y),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, text, &mut out);
    }
    out
}

#[test]
fn the_font_size_is_the_players_and_charts_follow() {
    let mut h = desk();
    for text in ["MID", "open"] {
        let small = text_heights(&h, text)[0];
        h.state_mut().prefs.font_size = 22.0;
        h.run_steps(3);
        let big = text_heights(&h, text)[0];
        assert!(big > 1.4 * small, "{text}: {small} then {big}");
        h.state_mut().prefs.font_size = Prefs::default().font_size;
        h.run_steps(3);
    }
}

#[test]
fn rows_are_as_dense_as_asked() {
    let gap = |density| {
        let mut h = desk();
        h.state_mut().prefs.density = density;
        h.run_steps(3);
        let y = |t: &str| h.get_all_by_label(t).next().unwrap().rect().center().y;
        y("3y  ") - y("2y  ")
    };
    let (a, b, c) = (
        gap(Density::Compact),
        gap(Density::Normal),
        gap(Density::Roomy),
    );
    assert!(a < b && b < c, "{a} {b} {c}");
}

// Font 22 on a 1280 px window: the clock, the menus and the command bar are all there, and the
// panels keep most of the window.
#[test]
fn the_largest_font_fits_a_small_window() {
    let mut a = app();
    a.prefs.font_size = 22.0;
    a.prefs.density = Density::Roomy;
    let mut h = desk_of(a, [1280.0, 800.0]);
    h.run_steps(3);
    let window = Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(1280.0, 800.0));
    for label in ["LIVE", "Panels", "Settings", "×1"] {
        let r = h.get_by_label(label).rect();
        assert!(window.contains_rect(r), "{label} {r:?}");
    }
    type_line(&mut h, "lift 10y 25");
    h.get_by_label_contains("lift 10y 25: ok");
    // A long refusal stays in the window too.
    type_line(&mut h, "lift 99q 25");
    let error = h.state().bar.message.clone().unwrap().0;
    let r = h.get_by_label(&error).rect();
    assert!(window.contains_rect(r), "{r:?}");
    let bar = h.get_by_label("command bar").rect();
    assert!(window.contains_rect(bar) && bar.width() > 300.0, "{bar:?}");
    let tab = h.get_by_label_contains("IDB 10y").rect();
    assert!(tab.top() < 160.0, "{tab:?}");
    // The settings can be undone there.
    click(&mut h, "Settings");
    click(&mut h, "APPEARANCE");
    let r = h.get_by_label("Light").rect();
    assert!(window.contains_rect(r));
    click(&mut h, "Light");
    assert_eq!(h.state().prefs.theme, Theme::Light);
    click(&mut h, "default appearance");
    assert_eq!(h.state().prefs, Prefs::default());
}

#[test]
fn every_theme_draws_every_workspace() {
    for theme in Theme::ALL {
        let mut a = app();
        a.prefs.theme = theme;
        let mut h = desk_of(a, [1600.0, 950.0]);
        for name in ["Risk", "Broker", "Market making"] {
            h.state_mut().switch_workspace(name);
            h.run_steps(2);
            assert!(!painted(&h).is_empty() && shows(&h, "LIVE"));
        }
    }
}

// A colour written in a panel ignores the player's choice.
#[test]
fn no_colour_constant_is_left_in_the_panels() {
    let src = root().join("crates/infl-app/src");
    let mut files = vec![src.join("app.rs")];
    for dir in ["panels", "debrief", "."] {
        for f in std::fs::read_dir(src.join(dir)).unwrap() {
            let f = f.unwrap().path();
            if f.extension().is_some_and(|e| e == "rs") && !f.ends_with("prefs.rs") {
                files.push(f);
            }
        }
    }
    assert!(files.len() > 20);
    for f in files {
        for (n, line) in std::fs::read_to_string(&f).unwrap().lines().enumerate() {
            let line = line.replace("Color32::TRANSPARENT", "");
            for written in ["Color32::", "from_rgb", "from_gray", "Rgba::"] {
                assert!(!line.contains(written), "{}:{}: {line}", f.display(), n + 1);
            }
        }
    }
}

#[test]
fn the_debrief_follows_the_theme() {
    let mut a = app_to(JournalTo::Off);
    a.prefs.theme = Theme::Light;
    common::play_out(&mut a.session, false);
    let mut h = desk_of(a, [1600.0, 950.0]);
    click(&mut h, "debrief");
    let dark: Palette = Prefs::default().palette();
    let colours = text_colours(&h);
    for c in [dark.up, dark.dim, dark.text] {
        assert!(!colours.contains(&c), "{c:?}");
    }
}
