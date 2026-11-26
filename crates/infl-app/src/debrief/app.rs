//! Window showing the debrief of a saved journal (`infl-app --debrief`).

use egui::{Key, Modifiers, Ui};

use super::DebriefView;

pub struct DebriefApp {
    pub view: DebriefView,
    last_time: Option<f64>,
}

impl DebriefApp {
    pub fn new(view: DebriefView) -> Self {
        Self {
            view,
            last_time: None,
        }
    }

    /// One frame.
    pub fn show(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        let dt = self.last_time.map_or(0.0, |t| now - t);
        self.last_time = Some(now);
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)) {
            self.view.toggle();
        }
        egui::CentralPanel::default().show(ui, |ui| self.view.show(ui, dt));
    }
}

impl eframe::App for DebriefApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
