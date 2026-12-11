//! News wire: filters, search, alerts, and the card of an item.
//!
//! Reads [`NewsWire::seen`](infl_scenario::news::NewsWire::seen), the generated wire with `macro`
//! on ([`Session::wire_seen`]) and the headlines of the game so far. Display only. A source opens in the browser on a click, its address shown first.

use egui::{Id, Label, RichText, Role, ScrollArea, Sense, TextEdit, Ui, WidgetInfo};
use infl_core::{Instrument, SimTime};
use infl_scenario::calendar::Status;
use infl_scenario::news::{Category, NewsItem, TimeStatus};
use serde::{Deserialize, Serialize};

use super::link::source_link;
use super::{Viewer, held};
use crate::menu::{labelled_button, menu_check};
use crate::prefs::palette;
use crate::session::Session;

/// What a wire shows, and what it raises.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewsView {
    pub hidden: Vec<Category>,
    /// Least importance shown.
    pub importance: u8,
    pub search: String,
    /// An item that has one of these words raises an alert.
    pub words: String,
    /// So does any item of these.
    pub categories: Vec<Category>,
    /// Alerts up to then are read. Of this session, not of the layout.
    #[serde(skip)]
    pub read: Option<SimTime>,
    /// Text of the item whose card is open.
    #[serde(skip)]
    pub open: Option<String>,
}

impl Default for NewsView {
    fn default() -> Self {
        Self {
            hidden: Vec::new(),
            importance: 1,
            search: String::new(),
            words: String::new(),
            categories: Vec::new(),
            read: None,
            open: None,
        }
    }
}

impl NewsView {
    fn shows(&self, i: &NewsItem) -> bool {
        !self.hidden.contains(&i.category)
            && i.importance >= self.importance
            && i.matches(&self.search)
    }

    /// Whether `i` raises an alert, read or not.
    fn raises(&self, i: &NewsItem) -> bool {
        self.categories.contains(&i.category)
            || self.words.split([',', ' ']).any(|w| {
                let w = w.trim().to_lowercase();
                !w.is_empty() && i.text.to_lowercase().contains(&w)
            })
    }

    fn unread<'a>(&self, items: &'a [NewsItem], now: SimTime) -> Vec<&'a NewsItem> {
        // A session that starts again has read nothing.
        let read = self.read.filter(|r| *r <= now);
        items
            .iter()
            .filter(|i| read.is_none_or(|r| i.time > r) && self.raises(i))
            .collect()
    }

    pub fn title(&self, s: &Session) -> String {
        match self.unread(&items(s), s.sim().time()).len() {
            0 => "NEWS".into(),
            n => format!("NEWS ({n})"),
        }
    }
}

/// The wire so far, the generated wire and the game's own headlines in it as synthetic items,
/// oldest first.
fn items(s: &Session) -> Vec<NewsItem> {
    let now = s.sim().time();
    let mut all = s.reference().news.seen(now).to_vec();
    all.extend_from_slice(s.wire_seen(now));
    all.extend(s.view().headlines.iter().map(|(t, text)| NewsItem {
        time: *t,
        category: Category::Colour,
        importance: 2,
        text: text.clone(),
        status: Status::Synthetic,
        page: None,
        tenors: Vec::new(),
    }));
    all.sort_by_key(|i| i.time);
    all
}

fn status_text(i: &NewsItem) -> String {
    match &i.page {
        None => "synthetic, written for the game".into(),
        Some(p) => {
            let status = match i.status {
                Status::Public => "from the source itself",
                Status::Press => "press",
                Status::Synthetic => "synthetic",
            };
            let time = match p.time_status {
                TimeStatus::Stated => "time stated",
                TimeStatus::Inferred => "time inferred",
            };
            format!("{}, {status}, {time}", p.publisher)
        }
    }
}

/// `11:00`, with a mark if it is inferred.
fn clock(i: &NewsItem) -> String {
    let inferred = i
        .page
        .as_ref()
        .is_some_and(|p| p.time_status == TimeStatus::Inferred);
    let mark = if inferred { "~" } else { " " };
    format!("{}{mark}", &i.time.to_string()[..5])
}

/// The line of an item.
fn line(i: &NewsItem) -> String {
    let who = i
        .page
        .as_ref()
        .map_or("SYNTHETIC", |p| p.publisher.as_str());
    let stars = "*".repeat(usize::from(i.importance));
    format!("{} {stars:<3} {}  [{who}]", clock(i), i.text)
}

pub fn news(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut NewsView, pane: Id) {
    let pal = palette(ui);
    let now = v.session.sim().time();
    let items = items(v.session);
    ui.horizontal_wrapped(|ui| {
        for c in Category::ALL {
            let mut on = !view.hidden.contains(&c);
            if menu_check(ui, &mut on, c.name(), &format!("show {}", c.name())) {
                view.hidden.retain(|h| *h != c);
                if !on {
                    view.hidden.push(c);
                }
            }
        }
        for n in 1..=3_u8 {
            let text = "*".repeat(usize::from(n));
            let r = ui.selectable_label(view.importance == n, text);
            ui.ctx().accesskit_node_builder(r.id, |node| {
                node.set_label(format!("importance {n} and more"));
            });
            if r.clicked() {
                view.importance = n;
            }
        }
        for (text, name, hint) in [
            (&mut view.search, "search", "search"),
            (&mut view.words, "alert words", "alert: hormuz, hicp"),
        ] {
            let field = TextEdit::singleline(text)
                .id(pane.with(name))
                .hint_text(hint)
                .desired_width(130.0 * pal.scale);
            let r = ui.add(field);
            v.typing.track(&r);
            ui.ctx()
                .accesskit_node_builder(r.id, |node| node.set_label(name));
        }
        ui.menu_button("alert on", |ui| {
            for c in Category::ALL {
                let mut on = view.categories.contains(&c);
                if menu_check(ui, &mut on, c.name(), &format!("alert on {}", c.name())) {
                    view.categories.retain(|h| *h != c);
                    if on {
                        view.categories.push(c);
                    }
                }
            }
        });
    });
    let unread = view.unread(&items, now);
    if let Some(last) = unread.last() {
        let n = unread.len();
        let text = format!("ALERT ({n}) {}", line(last));
        let mut read = false;
        ui.horizontal_wrapped(|ui| {
            read = labelled_button(ui, "read", "mark the alerts read");
            ui.label(RichText::new(text).color(pal.alert).strong());
        });
        if read {
            view.read = Some(now);
        }
    }
    ui.separator();

    let card = view
        .open
        .as_ref()
        .and_then(|o| items.iter().find(|i| i.text == *o));
    if let Some(i) = card {
        let mut tenor = None;
        let mut close = false;
        ui.group(|ui| {
            ui.horizontal_wrapped(|ui| {
                close = labelled_button(ui, "x", "close the card");
                ui.label(RichText::new(line(i)).strong());
            });
            ui.label(RichText::new(status_text(i)).color(pal.dim));
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(i.category.name()).color(pal.dim));
                for t in &i.tenors {
                    if labelled_button(ui, &t.to_string(), &format!("IDB {t}")) {
                        tenor = Some(*t);
                    }
                }
            });
            if let Some(p) = &i.page {
                source_link(ui, &p.url);
            }
        });
        if let Some(t) = tenor {
            v.wanted.idb = v.session.sim().pillar_of(Instrument::HicpZc(t));
        }
        if close {
            view.open = None;
        }
    }

    let shown: Vec<&NewsItem> = items.iter().rev().filter(|i| view.shows(i)).collect();
    ScrollArea::vertical()
        .id_salt(pane.with("wire"))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = pal.gap;
            if shown.is_empty() {
                let text = if items.is_empty() {
                    "no news yet"
                } else {
                    "nothing matches"
                };
                ui.label(RichText::new(text).color(pal.dim));
            }
            for i in shown {
                let colour = match (i.page.is_none(), unread.contains(&i), i.importance) {
                    (_, true, _) => pal.alert,
                    (true, ..) => pal.dim,
                    (.., 3) => pal.strong,
                    _ => pal.text,
                };
                let text = line(i);
                let label = Label::new(RichText::new(&text).color(colour))
                    .selectable(false)
                    .sense(Sense::click());
                let r = held(ui, pane.with(("item", i.time, &i.text)), |ui| ui.add(label))
                    .on_hover_text("click: details, tenors, source");
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &text));
                if r.clicked() {
                    view.open = Some(i.text.clone());
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_scenario::news::Page;

    fn item(at: &str, category: Category, text: &str) -> NewsItem {
        NewsItem {
            time: at.parse().unwrap(),
            category,
            importance: 2,
            text: text.into(),
            status: Status::Press,
            page: Some(Page {
                publisher: "Paper".into(),
                url: "https://example.org/a".into(),
                time_status: TimeStatus::Inferred,
            }),
            tenors: Vec::new(),
        }
    }
    fn t(s: &str) -> SimTime {
        s.parse().unwrap()
    }

    #[test]
    fn alerts_by_word_or_category_until_read() {
        let items = [
            item("09:00", Category::Energy, "Hormuz shut"),
            item("10:00", Category::Politics, "Talks off"),
            item("11:00", Category::Inflation, "Flash out"),
        ];
        let mut v = NewsView::default();
        let texts = |v: &NewsView, now: &str| -> Vec<String> {
            v.unread(&items, t(now))
                .iter()
                .map(|i| i.text.clone())
                .collect()
        };
        assert!(texts(&v, "12:00").is_empty(), "none asked for");
        v.words = "hormuz, lng".into();
        assert_eq!(texts(&v, "12:00"), ["Hormuz shut"]);
        v.categories.push(Category::Inflation);
        assert_eq!(texts(&v, "12:00"), ["Hormuz shut", "Flash out"]);
        v.read = Some(t("10:30"));
        assert_eq!(texts(&v, "12:00"), ["Flash out"]);
        // Another session, earlier in its day: what was read is of the last one.
        assert_eq!(texts(&v, "08:00"), ["Hormuz shut", "Flash out"]);
        v.words = " ,, ".into();
        v.categories.clear();
        assert!(texts(&v, "12:00").is_empty(), "no word is not every word");
    }

    #[test]
    fn filters_and_the_marks_of_a_line() {
        let mut i = item("09:05", Category::Energy, "Hormuz shut");
        assert_eq!(line(&i), "09:05~ **  Hormuz shut  [Paper]");
        let mut v = NewsView::default();
        assert!(v.shows(&i));
        v.importance = 3;
        assert!(!v.shows(&i));
        v.importance = 1;
        v.search = "paper hormuz".into();
        assert!(v.shows(&i));
        v.hidden.push(Category::Energy);
        assert!(!v.shows(&i));
        i.page = None;
        assert_eq!(line(&i), "09:05  **  Hormuz shut  [SYNTHETIC]");
        assert!(status_text(&i).contains("synthetic"));
    }

    #[test]
    fn what_was_read_is_not_saved_with_the_layout() {
        let v = NewsView {
            words: "hicp".into(),
            read: Some(t("10:00")),
            open: Some("x".into()),
            ..NewsView::default()
        };
        let text = serde_json::to_string(&v).unwrap();
        let back: NewsView = serde_json::from_str(&text).unwrap();
        assert_eq!(
            (back.words.as_str(), back.read, back.open),
            ("hicp", None, None)
        );
        let old: NewsView = serde_json::from_str("{}").unwrap();
        assert_eq!(old, NewsView::default());
    }
}
