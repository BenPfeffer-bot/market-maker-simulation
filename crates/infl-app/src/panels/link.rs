//! A source opened in the player's browser, on a click and never otherwise.

use egui::{OpenUrl, RichText, Ui};
use infl_scenario::link::web_url;

use crate::menu::labelled_button;
use crate::prefs::palette;

/// The address in full, then the button that opens it. An address that is not a plain web one
/// is shown without a button.
pub(super) fn source_link(ui: &mut Ui, source: &str) {
    let pal = palette(ui);
    ui.label(RichText::new(source).color(pal.dim).size(pal.size(10.0)));
    if let Some(url) = web_url(source)
        && labelled_button(ui, "open in browser", "open the source in the browser")
    {
        ui.ctx().open_url(OpenUrl::new_tab(url));
    }
}
