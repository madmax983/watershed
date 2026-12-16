//! Watershed pure logic. This crate has no Autumn dependency.
//!
//! The executable models here mirror the Verus models in `verus/src/`.
//! Property tests in `tests/` bind each model to its code.

// No panic in production code: a fault is a typed error.
#![warn(clippy::unreachable, clippy::panic)]

pub mod admission;
pub mod coverage;
pub mod flow;
pub mod ids;
pub mod lifecycle;
pub mod matrix;
pub mod river;
pub mod total;
