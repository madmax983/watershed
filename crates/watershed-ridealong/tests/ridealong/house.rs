//! The test helper itself: a gauge house that misses its start deadline
//! is stopped, also when the start assert panics.

use std::path::Path;
use std::time::Duration;

use crate::common::{House, poll};

/// The process ids whose environment holds `mark`.
fn marked(mark: &str) -> Vec<u32> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read(Path::new("/proc").join(pid.to_string()).join("environ"))
                .is_ok_and(|env| env.split(|b| *b == 0).any(|v| v == mark.as_bytes()))
        })
        .collect()
}

/// Kill each process that holds `mark`, so a failed run leaves none.
fn kill_marked(mark: &str) {
    for pid in marked(mark) {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .status();
    }
}

#[test]
fn a_house_that_misses_the_start_deadline_is_stopped() {
    let mark_value = format!("{}-{:?}", std::process::id(), std::time::Instant::now());
    let mark = format!("WATERSHED_TEST_MARK={mark_value}");
    let missed = std::panic::catch_unwind(|| {
        House::launch_within(
            Duration::ZERO,
            "",
            &[("WATERSHED_TEST_MARK", mark_value.as_str())],
            |_| {},
        )
    });
    assert!(missed.is_err(), "a zero deadline must fail the start");
    let gone = poll(Duration::from_secs(20), || marked(&mark).is_empty());
    let left = marked(&mark);
    kill_marked(&mark);
    assert!(
        gone,
        "the gauge house still runs after the failed start: {left:?}"
    );
}
