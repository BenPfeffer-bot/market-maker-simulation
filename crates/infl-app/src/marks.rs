//! Where the widgets a lesson step may point at were drawn, this frame.
//!
//! A widget that can be a [`Spot`] says where it is right after it is drawn; the coach reads it
//! back at the end of the frame. A mark of an earlier frame, or one clipped away, is not in
//! sight: a panel behind another tab or closed never shows a stale rect.

use egui::{Context, Id, LayerId, Rect, Ui, ViewportId};
use infl_guide::Spot;

/// The first drawer of a spot, and the one used when the first is not in sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rank {
    First,
    Else,
}

fn key(spot: Spot, rank: Rank) -> Id {
    Id::unique(("coach spot", spot, rank))
}

fn wanted_key() -> Id {
    Id::unique("coach wanted")
}

/// `rect` shows `spot` this frame. Only in the main window: the coach paints there.
pub fn mark(ui: &Ui, spot: Spot, rank: Rank, rect: Rect) {
    if ui.ctx().viewport_id() != ViewportId::ROOT {
        return;
    }
    let rect = rect.intersect(ui.clip_rect());
    let frame = ui.ctx().cumulative_frame_nr();
    let mark = (frame, rect, ui.layer_id());
    ui.ctx().data_mut(|d| d.insert_temp(key(spot, rank), mark));
}

/// Marks `rect` and, when the step points at it and `whole` is clipped, scrolls `whole` into
/// view: `whole` holds what the spot needs to be read, a price with its tenor. Centred: at an
/// edge, a scroll bar that comes with the scroll would clip it again, and the next request,
/// made while the first one still moves, would overshoot.
pub fn reveal(ui: &Ui, spot: Spot, rank: Rank, rect: Rect, whole: Rect) {
    if wanted(ui.ctx(), spot) && !ui.clip_rect().contains_rect(whole) {
        ui.scroll_to_rect(whole, Some(egui::Align::Center));
    }
    mark(ui, spot, rank, rect);
}

/// Where `spot` is this frame, its first drawer first.
pub fn find(ctx: &Context, spot: Spot) -> Option<Rect> {
    found(ctx, spot).map(|(rect, _)| rect)
}

/// The layer `spot` is drawn in this frame, as [`find`] finds it.
pub fn layer(ctx: &Context, spot: Spot) -> Option<LayerId> {
    found(ctx, spot).map(|(_, layer)| layer)
}

fn found(ctx: &Context, spot: Spot) -> Option<(Rect, LayerId)> {
    let at = |rank| {
        let mark = ctx.data(|d| d.get_temp::<(u64, Rect, LayerId)>(key(spot, rank)));
        let (frame, rect, layer) = mark?;
        (frame == ctx.cumulative_frame_nr() && rect.is_positive()).then_some((rect, layer))
    };
    at(Rank::First).or_else(|| at(Rank::Else))
}

/// The spots of the step shown, for the widgets that scroll themselves into view.
pub fn want(ctx: &Context, spots: &'static [Spot]) {
    ctx.data_mut(|d| d.insert_temp(wanted_key(), spots));
}

pub fn wanted(ctx: &Context, spot: Spot) -> bool {
    let spots = ctx.data(|d| d.get_temp::<&'static [Spot]>(wanted_key()));
    spots.is_some_and(|s| s.contains(&spot))
}
