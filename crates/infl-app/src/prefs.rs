//! Appearance: theme, up and down colours, font size, row density.
//!
//! The only place where a colour is written: the panels take theirs from [`palette`].

use std::ops::RangeInclusive;

use egui::{Color32, Context, FontId, Id, Slider, Stroke, TextStyle, Ui, Visuals};
use serde::{Deserialize, Serialize};

/// Font sizes, points.
pub const FONT_SIZES: RangeInclusive<f32> = 10.0..=22.0;
/// egui's, which the painted charts are drawn for.
const FONT_SIZE: f32 = 13.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    HighContrast,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Dark, Theme::Light, Theme::HighContrast];

    fn name(self) -> &'static str {
        match self {
            Theme::Dark => "Dark",
            Theme::Light => "Light",
            Theme::HighContrast => "High contrast",
        }
    }
}

/// Colours of what rises and what falls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpDown {
    #[default]
    GreenRed,
    /// For the colour-blind.
    BlueOrange,
    Custom {
        up: [u8; 3],
        down: [u8; 3],
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Roomy,
}

impl Density {
    pub const ALL: [Density; 3] = [Density::Compact, Density::Normal, Density::Roomy];

    fn name(self) -> &'static str {
        match self {
            Density::Compact => "Compact",
            Density::Normal => "Normal",
            Density::Roomy => "Roomy",
        }
    }

    /// Between two rows, points.
    fn gap(self) -> f32 {
        match self {
            Density::Compact => 0.0,
            Density::Normal => 2.0,
            Density::Roomy => 7.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: Theme,
    pub up_down: UpDown,
    pub density: Density,
    /// Points.
    pub font_size: f32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            up_down: UpDown::default(),
            density: Density::default(),
            font_size: FONT_SIZE,
        }
    }
}

/// What the panels draw with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub up: Color32,
    pub down: Color32,
    /// An error, a breach, a deadline.
    pub bad: Color32,
    /// Asks for attention.
    pub alert: Color32,
    /// The player's own.
    pub mine: Color32,
    pub text: Color32,
    pub strong: Color32,
    /// Secondary text.
    pub dim: Color32,
    /// Marks that are off.
    pub faint: Color32,
    /// Lines of a chart.
    pub grid: Color32,
    /// Text on a filled tag.
    pub on_tag: Color32,
    /// Behind a text laid over a chart.
    pub veil: Color32,
    /// Font size over egui's.
    pub scale: f32,
    /// Between two rows of a table, points.
    pub gap: f32,
}

impl Palette {
    /// The font of a chart, `size` points at the normal font size.
    pub fn font(&self, size: f32) -> FontId {
        FontId::monospace(self.size(size))
    }

    /// A size in points at the normal font size, at the player's.
    pub fn size(&self, size: f32) -> f32 {
        size * self.scale
    }
}

fn palette_id() -> Id {
    Id::unique("desk palette")
}

/// The palette in force (the default one before [`Prefs::apply`]).
pub fn palette(ctx: &Context) -> Palette {
    ctx.data(|d| d.get_temp(palette_id()))
        .unwrap_or_else(|| Prefs::default().palette())
}

impl Prefs {
    /// Values in range.
    pub fn clamped(mut self) -> Self {
        self.font_size = if self.font_size.is_finite() {
            self.font_size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end())
        } else {
            FONT_SIZE
        };
        self
    }

    pub fn palette(&self) -> Palette {
        let rgb = Color32::from_rgb;
        let grey = Color32::from_gray;
        let base = match self.theme {
            Theme::Dark => Palette {
                up: rgb(80, 200, 120),
                down: rgb(235, 90, 80),
                bad: rgb(235, 90, 80),
                alert: rgb(240, 180, 60),
                mine: rgb(110, 170, 255),
                text: grey(211),
                strong: grey(255),
                dim: grey(140),
                faint: grey(75),
                grid: grey(45),
                on_tag: grey(0),
                veil: Color32::from_black_alpha(220),
                scale: 1.0,
                gap: 0.0,
            },
            Theme::Light => Palette {
                up: rgb(0, 115, 45),
                down: rgb(185, 30, 25),
                bad: rgb(185, 30, 25),
                alert: rgb(140, 85, 0),
                mine: rgb(20, 85, 190),
                text: grey(50),
                strong: grey(0),
                dim: grey(95),
                faint: grey(190),
                grid: grey(215),
                on_tag: grey(255),
                veil: Color32::from_white_alpha(225),
                scale: 1.0,
                gap: 0.0,
            },
            Theme::HighContrast => Palette {
                up: rgb(90, 255, 130),
                down: rgb(255, 120, 105),
                bad: rgb(255, 120, 105),
                alert: rgb(255, 210, 60),
                mine: rgb(130, 200, 255),
                text: grey(255),
                strong: grey(255),
                dim: grey(200),
                faint: grey(120),
                grid: grey(85),
                on_tag: grey(0),
                veil: Color32::from_black_alpha(250),
                scale: 1.0,
                gap: 0.0,
            },
        };
        // Blue is taken by what goes up: the player's own turns to violet.
        let (up, down, mine) = match (self.up_down, self.theme) {
            (UpDown::GreenRed, _) => (base.up, base.down, base.mine),
            (UpDown::BlueOrange, Theme::Light) => {
                (rgb(0, 95, 170), rgb(170, 75, 0), rgb(130, 35, 150))
            }
            (UpDown::BlueOrange, _) => (rgb(95, 180, 255), rgb(255, 160, 50), rgb(220, 160, 255)),
            (UpDown::Custom { up, down }, _) => {
                let of = |[r, g, b]: [u8; 3]| rgb(r, g, b);
                (of(up), of(down), base.mine)
            }
        };
        Palette {
            up,
            down,
            mine,
            scale: self.font_size / FONT_SIZE,
            gap: self.density.gap(),
            ..base
        }
    }

    pub fn visuals(&self) -> Visuals {
        let mut v = self.theme_visuals();
        // egui 0.38 pads and stripes every table by default: the desk's columns are sized to
        // their figures, and a padded cell cuts them.
        v.table.cell_margin = egui::Margin::ZERO;
        v.table.striped = false;
        v
    }

    fn theme_visuals(&self) -> Visuals {
        match self.theme {
            Theme::Dark => Visuals::dark(),
            Theme::Light => Visuals::light(),
            Theme::HighContrast => {
                let mut v = Visuals::dark();
                let white = Color32::WHITE;
                v.override_text_color = Some(white);
                v.panel_fill = Color32::BLACK;
                v.window_fill = Color32::BLACK;
                v.extreme_bg_color = Color32::BLACK;
                v.faint_bg_color = Color32::from_gray(26);
                v.window_stroke = Stroke::new(1.5, white);
                v.selection.bg_fill = Color32::from_rgb(0, 90, 190);
                for w in [
                    &mut v.widgets.noninteractive,
                    &mut v.widgets.inactive,
                    &mut v.widgets.hovered,
                    &mut v.widgets.active,
                    &mut v.widgets.open,
                ] {
                    w.bg_stroke = Stroke::new(1.0, Color32::from_gray(170));
                    w.fg_stroke.color = white;
                }
                v
            }
        }
    }

    /// Dresses every window. Monospace everywhere: numbers line up.
    pub fn apply(&self, ctx: &Context) {
        let theme = match self.theme {
            Theme::Light => egui::Theme::Light,
            Theme::Dark | Theme::HighContrast => egui::Theme::Dark,
        };
        ctx.set_theme(theme);
        ctx.set_visuals_of(theme, self.visuals());
        let gap = self.density.gap();
        let size = self.font_size;
        ctx.all_styles_mut(|s| {
            s.override_text_style = Some(TextStyle::Monospace);
            s.text_styles = egui::style::default_text_styles();
            for f in s.text_styles.values_mut() {
                f.size *= size / FONT_SIZE;
            }
            // egui's own, 3 points, when normal.
            s.spacing.item_spacing.y = gap + 1.0;
            // Seen without the pointer over it: what is out of a panel is not forgotten.
            s.spacing.scroll = egui::style::ScrollStyle::thin();
        });
        let palette = self.palette();
        ctx.data_mut(|d| d.insert_temp(palette_id(), palette));
    }

    /// The controls of the settings window.
    pub(crate) fn show(&mut self, ui: &mut Ui) {
        if ui.button("default appearance").clicked() {
            *self = Self::default();
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("theme");
            for t in Theme::ALL {
                ui.selectable_value(&mut self.theme, t, t.name());
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("up / down");
            ui.selectable_value(&mut self.up_down, UpDown::GreenRed, "green / red");
            ui.selectable_value(
                &mut self.up_down,
                UpDown::BlueOrange,
                "blue / orange (colour-blind safe)",
            );
            let custom = matches!(self.up_down, UpDown::Custom { .. });
            if ui.selectable_label(custom, "custom").clicked() && !custom {
                let p = self.palette();
                let of = |c: Color32| [c.r(), c.g(), c.b()];
                self.up_down = UpDown::Custom {
                    up: of(p.up),
                    down: of(p.down),
                };
            }
            if let UpDown::Custom { up, down } = &mut self.up_down {
                ui.color_edit_button_srgb(up);
                ui.color_edit_button_srgb(down);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("font size");
            ui.add(Slider::new(&mut self.font_size, FONT_SIZES).step_by(1.0));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("rows");
            for d in Density::ALL {
                ui.selectable_value(&mut self.density, d, d.name());
            }
        });
    }
}
