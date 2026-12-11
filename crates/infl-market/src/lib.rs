//! Market engine: factor model, drivers, flow impact, latent fair-value curve,
//! `MarketDataSource` trait.

pub mod composite;
pub mod engine;
pub mod frcpi;
pub mod impact;
pub mod macro_jump;
pub mod params;
pub mod source;

pub use engine::MarketEngine;
pub use frcpi::FrSpreadFactor;
pub use impact::Impact;
pub use macro_jump::{AcrossDraw, Loading, MacroParams, ReadAcross, Shock, print_jump_bp};
pub use params::MarketParams;
pub use source::{MarketDataSource, MarketInput};
