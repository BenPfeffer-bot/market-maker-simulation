//! Market engine: factor model, drivers, flow impact, latent fair-value curve,
//! `MarketDataSource` trait.

pub mod composite;
pub mod engine;
pub mod impact;
pub mod params;
pub mod source;

pub use engine::MarketEngine;
pub use impact::Impact;
pub use params::MarketParams;
pub use source::{MarketDataSource, MarketInput};
