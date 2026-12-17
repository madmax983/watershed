//! Iroh and cluster checks for the station: config forms, key files, the
//! gateway and known-peer admission.
//!
//! One test binary: each test binary that links Autumn is large.

#![allow(dead_code, clippy::expect_used, clippy::panic, reason = "tests")]

mod admission;
mod config;
mod gateway;
mod key;
mod rewire;
mod support;
