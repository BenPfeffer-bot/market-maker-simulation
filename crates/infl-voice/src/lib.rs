//! Broker voice: calls (FR/EN), VoiceEngine, ElevenLabs, Piper, cache, speaker.
//!
//! The pure part (`words`, `persona`, `announcer`) turns market observations into
//! calls deterministically. The runtime part plays them; the sim never depends on this crate.

pub mod announcer;
pub mod eleven;
pub mod engine;
pub mod hear;
pub mod home;
pub mod listen;
#[cfg(feature = "listen")]
mod mic;
#[cfg(feature = "listen")]
pub mod parakeet;
pub mod persona;
pub mod piper;
pub mod queue;
pub mod said;
pub mod speaker;
pub mod words;

pub use announcer::{Announcer, Call, CallKey, Top};
pub use persona::{Persona, VoiceConfig};
pub use speaker::{VoiceHandle, VoiceStats};
pub use words::Lang;
