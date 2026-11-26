//! Who has the keyboard: the command bar, unless the player types elsewhere.

use egui::{Response, ViewportId};

/// Follows the text fields other than the command bar. The bar is drawn first and takes the
/// keyboard back every frame unless one of them had it: so only a click in a field gets there,
/// until Enter, Escape, a click elsewhere, or the field is gone.
#[derive(Debug, Default)]
pub struct Typing {
    now: bool,
    before: bool,
    /// The OS window whose fields are followed.
    window: ViewportId,
}

impl Typing {
    pub fn start_frame(&mut self, window: ViewportId) {
        self.window = window;
        self.before = std::mem::take(&mut self.now);
    }

    /// To call with every text field drawn.
    pub fn track(&mut self, field: &Response) {
        // A field of another OS window has the keyboard of that window only.
        if field.has_focus() && field.ctx.viewport_id() == self.window {
            self.now = true;
        }
    }

    /// A field had the keyboard.
    pub fn elsewhere(&self) -> bool {
        self.before
    }
}
