//! A station process that exits on its own does not stay `starting`.
//!
//! The confluence runs `/bin/false` as the station binary: each station
//! exits at once with status 1. The confluence and `/bin/false` are real
//! processes. Dropping the basin stops the confluence.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::path::Path;
use std::time::Duration;

const STATIONS: [&str; 6] = ["alder", "birch", "cedar", "dunlin", "elm", "fen"];

#[test]
fn a_station_that_exits_during_start_goes_dry_and_the_log_has_its_status() {
    // Regression: in CI the stations could not bind their sockets and
    // exited. The console showed them starting for ever.
    let basin = common::Basin::start_with(Path::new("/bin/false"));
    basin.wait_for("every station to go dry", Duration::from_secs(30), |b| {
        let report = b.report();
        STATIONS
            .iter()
            .all(|s| report["stations"][s]["state"] == "dry")
    });
    common::eventually(
        "the exit status in the confluence log",
        Duration::from_secs(10),
        || {
            let log = basin.log();
            STATIONS.iter().all(|s| {
                log.lines().any(|l| {
                    l.contains("supervisor: the process exited")
                        && l.contains(s)
                        && l.contains("exit status: 1")
                })
            })
        },
    );
}
