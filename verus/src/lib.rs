//! Watershed formal models. Each model states one claim of the demo.
//!
//! - V-1 `coverage`: a Covered commit survives a restore.
//! - V-2 `total`: the basin total converges and never decreases.
//! - V-3 `admission`: an unlisted peer never has a frame read.
pub mod admission;
pub mod coverage;
pub mod total;
