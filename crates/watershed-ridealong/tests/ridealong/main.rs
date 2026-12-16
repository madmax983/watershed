//! The ride-along tests, in one test binary: one link, less disk.
//!
//! Each module checks one changelog entry: `devtools` (38), `ledger_eqp`
//! (10), `http3` (26), `pq_tls` (55), `sns_skip` (61) and `tenant_id`
//! (62). `zero_routes` checks a "Changed" item. `house` checks the start
//! helper itself.

#![allow(clippy::expect_used, clippy::panic, reason = "test helpers")]

mod common;
mod devtools;
mod house;
mod http3;
mod ledger_eqp;
mod pq_tls;
mod sns_skip;
mod tenant_id;
mod zero_routes;
