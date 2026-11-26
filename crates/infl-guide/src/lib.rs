//! Tutorial and guided day: lessons, step conditions over what the player may see, goals of
//! the day, score, glossary. Pure: no UI, no wall clock, and it never writes an event, so a
//! guided session has the same stream as the same commands unguided.

pub mod content;
pub mod goals;
pub mod guide;
pub mod lessons;
pub mod maths;
pub mod step;
pub mod tips;
pub mod view;

pub use content::{Content, Vars};
pub use goals::{Review, Tracker};
pub use guide::{Guide, Lesson, Notice};
pub use lessons::{LESSONS, lesson_named};
pub use step::{Action, Blocked, Look, Step, Waits};
pub use tips::{Cue, SERIOUS, TIPS, Tip, Tips, tip_named};
pub use view::{Day, DeskView, PlatformPlan, Resting, Target, Ticket};

#[cfg(test)]
mod testkit;
