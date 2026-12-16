//! Act 6, the release gate: routes that both builds serve, and the faults
//! that the `canary` feature seeds into them.
//!
//! The faults, each found by one Autumn command on the logs:
//!
//! - `POST /gauge/readings` loses 3 of each 8 stored readings with a 500,
//!   15 of 40 (`canary verdict --by-route --errors`, `slo check`,
//!   `slo replay`).
//! - `GET /trend/{window}` is slower under 150 ms and the same above, so
//!   the median moves and the p99 does not (`canary verdict --by-route`).
//! - `GET /gauge` writes a new warning family (`logs triage --baseline`).
//! - The form variant rotation gives `control` 3 of each 5 new observers,
//!   but the experiment declares 50/50 (`experiments srm`).
//!
//! The fourth fault of the act, `Level::stage_cm` not sent, is in
//! [`crate::api::Level`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use autumn_web::prelude::*;
use autumn_web::reexports::axum::response::Response;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The name of this build.
pub const RELEASE: &str = if cfg!(feature = "canary") {
    "canary"
} else {
    "stable"
};

/// The response header that names the observer's form variant.
pub const VARIANT_HEADER: &str = "x-watershed-variant";

/// The experiment that the gauge form runs.
pub const EXPERIMENT: &str = "gauge-form-layout";

/// The most characters in an observer id.
pub const OBSERVER_MAX_LEN: usize = 64;

/// The largest trend window, in readings.
pub const TREND_MAX_WINDOW: u32 = 1_000;

/// The highest stage that the form takes, in centimetres.
pub const STAGE_MAX_CM: u32 = 2_000;

/// The time that a trend query takes per reading, in microseconds.
const TREND_US_PER_READING: u64 = 200;

/// An observer id error.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ObserverError {
    /// The id is empty, too long, or has a character that is not allowed.
    #[error("an observer id has 1 to 64 lowercase letters, digits or '-'")]
    Invalid,
}

/// The id of one person who reads a gauge and sends readings.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObserverId(String);

impl ObserverId {
    /// Check `id` and wrap it.
    ///
    /// # Errors
    ///
    /// [`ObserverError::Invalid`] for a bad id.
    pub fn new(id: impl Into<String>) -> Result<Self, ObserverError> {
        let id = id.into();
        let valid = (1..=OBSERVER_MAX_LEN).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if valid {
            Ok(Self(id))
        } else {
            Err(ObserverError::Invalid)
        }
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A trend window error.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum WindowError {
    /// The window is zero or more than the maximum.
    #[error("a trend window has 1 to 1000 readings, not {0}")]
    OutOfRange(u32),
}

/// The number of recent readings that one trend query reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrendWindow(u32);

impl TrendWindow {
    /// Check `readings` and wrap it.
    ///
    /// # Errors
    ///
    /// [`WindowError::OutOfRange`] for 0 or more than the maximum.
    pub const fn new(readings: u32) -> Result<Self, WindowError> {
        if readings == 0 || readings > TREND_MAX_WINDOW {
            Err(WindowError::OutOfRange(readings))
        } else {
            Ok(Self(readings))
        }
    }

    /// The number of readings.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// The time that one trend query takes.
#[must_use]
pub const fn trend_delay(window: TrendWindow) -> Duration {
    // Widening cast: `u64::from` is not `const`.
    let us = window.0 as u64 * TREND_US_PER_READING;
    #[cfg(feature = "canary")]
    let us = faults::slow_trend_us(us);
    Duration::from_micros(us)
}

/// A gauge form variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// The current form.
    Control,
    /// The new, compact form.
    Compact,
}

impl Variant {
    /// The variant name, as the experiment declares it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Compact => "compact",
        }
    }
}

/// The order in which new observers get a variant. The experiment declares
/// 50/50, and this rotation gives it.
#[cfg(not(feature = "canary"))]
const ROTATION: &[Variant] = &[Variant::Control, Variant::Compact];

#[cfg(feature = "canary")]
const ROTATION: &[Variant] = faults::ROTATION;

/// The number of one stored reading, in arrival order, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmissionNo(u64);

impl SubmissionNo {
    /// The number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// What the station did with one manual reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// The reading is stored.
    Stored(SubmissionNo),
    /// The store lost the reading.
    Lost(SubmissionNo),
}

#[derive(Debug, Default)]
struct Assignments {
    next: usize,
    sticky: HashMap<ObserverId, Variant>,
}

/// The release gate state of one station process.
#[derive(Debug, Default)]
pub struct Gate {
    assignments: Mutex<Assignments>,
    submissions: AtomicU64,
}

impl Gate {
    /// The variant of `observer`. A new observer gets the next slot of the
    /// rotation. A returning observer keeps its variant and takes no slot.
    pub fn assign(&self, observer: &ObserverId) -> Variant {
        // A panic while the lock is held cannot leave the map invalid: each
        // write is one insert.
        let mut assignments = self
            .assignments
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(variant) = assignments.sticky.get(observer) {
            return *variant;
        }
        let variant = ROTATION[assignments.next % ROTATION.len()];
        assignments.next = assignments.next.wrapping_add(1);
        assignments.sticky.insert(observer.clone(), variant);
        drop(assignments);
        variant
    }

    /// Store one valid manual reading.
    pub fn admit(&self) -> Admission {
        let no = SubmissionNo(self.submissions.fetch_add(1, Ordering::Relaxed));
        #[cfg(feature = "canary")]
        if faults::loses(no) {
            return Admission::Lost(no);
        }
        Admission::Stored(no)
    }
}

/// The seeded faults. Only the canary build has them.
#[cfg(feature = "canary")]
mod faults {
    use super::{SubmissionNo, Variant};

    /// Trends faster than this are slowed.
    const SLOW_BELOW_US: u64 = 150_000;

    /// Fault: a cache miss puts each fast trend at half its time plus 75 ms.
    pub(super) const fn slow_trend_us(us: u64) -> u64 {
        if us < SLOW_BELOW_US {
            SLOW_BELOW_US / 2 + us / 2
        } else {
            us
        }
    }

    /// Fault: control gets 3 of each 5 new observers.
    pub(super) const ROTATION: &[Variant] = &[
        Variant::Control,
        Variant::Compact,
        Variant::Control,
        Variant::Compact,
        Variant::Control,
    ];

    /// Fault: the store loses 3 of each 8 readings.
    pub(super) const fn loses(no: SubmissionNo) -> bool {
        no.get() % 8 < 3
    }
}

/// The query of the gauge form page.
#[derive(Debug, Deserialize)]
pub struct FormQuery {
    /// The observer who opens the form.
    pub observer: String,
}

/// One manual reading from the gauge form.
#[derive(Debug, Deserialize)]
pub struct ManualReading {
    /// The observer who read the gauge.
    pub observer: String,
    /// The stage on the gauge board, in centimetres.
    pub stage_cm: u32,
}

/// The answer to one trend query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrendReport {
    /// The number of readings read.
    pub window: u32,
    /// The build that answered.
    pub release: String,
}

fn gate(state: &AppState) -> AutumnResult<Arc<Gate>> {
    state
        .extension::<Gate>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the release gate is not installed"))
}

fn observer(id: String) -> AutumnResult<ObserverId> {
    ObserverId::new(id).map_err(|e| AutumnError::unprocessable_msg(e.to_string()))
}

/// The name of this build: `stable` or `canary`.
#[get("/release")]
#[public]
pub async fn release() -> &'static str {
    RELEASE
}

/// The gauge form. The observer's variant is in [`VARIANT_HEADER`].
///
/// # Errors
///
/// 422 for a bad observer id.
#[get("/gauge")]
#[public]
pub async fn gauge_form(
    State(state): State<AppState>,
    Query(query): Query<FormQuery>,
) -> AutumnResult<Response> {
    let observer = observer(query.observer)?;
    let variant = gate(&state)?.assign(&observer);
    #[cfg(feature = "canary")]
    tracing::warn!(
        variant = variant.as_str(),
        "gauge form: the layout template is missing; the station renders the fallback layout"
    );
    let page = html! {
        main.gauge-form data-variant=(variant.as_str()) {
            h1 { "Manual gauge reading" }
            form method="post" action="/gauge/readings" {
                input type="hidden" name="observer" value=(observer.as_str());
                label { "Stage (cm) " input type="number" name="stage_cm" min="0" max=(STAGE_MAX_CM); }
                button type="submit" { "Send" }
            }
        }
    };
    Ok(([(VARIANT_HEADER, variant.as_str())], page).into_response())
}

/// Take one manual reading from the gauge form.
///
/// # Errors
///
/// 422 for a bad observer id or a stage out of range. 500 if the store
/// loses the reading.
#[post("/gauge/readings")]
#[public]
pub async fn gauge_reading(
    State(state): State<AppState>,
    Form(reading): Form<ManualReading>,
) -> AutumnResult<(StatusCode, Markup)> {
    let observer = observer(reading.observer)?;
    if reading.stage_cm > STAGE_MAX_CM {
        return Err(AutumnError::unprocessable_msg(format!(
            "a stage is 0 to {STAGE_MAX_CM} cm"
        )));
    }
    match gate(&state)?.admit() {
        Admission::Stored(no) => Ok((
            StatusCode::CREATED,
            html! { p { "Reading " (no.get()) " from " (observer.as_str()) " is stored." } },
        )),
        Admission::Lost(no) => Err(AutumnError::internal_server_error_msg(format!(
            "the reading store lost reading {}",
            no.get()
        ))),
    }
}

/// The trend of the last `window` readings.
///
/// # Errors
///
/// 422 for a window out of range.
#[get("/trend/{window}")]
#[public]
pub async fn trend(Path(window): Path<u32>) -> AutumnResult<Json<TrendReport>> {
    let window = TrendWindow::new(window).map_err(|e| {
        tracing::warn!("trend: a window of {window} readings is out of range");
        AutumnError::unprocessable_msg(e.to_string())
    })?;
    tokio::time::sleep(trend_delay(window)).await;
    Ok(Json(TrendReport {
        window: window.get(),
        release: RELEASE.to_owned(),
    }))
}

/// The routes of the release gate.
#[must_use]
pub fn routes() -> Vec<autumn_web::Route> {
    routes![release, gauge_form, gauge_reading, trend]
}

/// Add the release gate routes and state to `app`.
#[must_use]
pub fn mount(app: autumn_web::app::AppBuilder) -> autumn_web::app::AppBuilder {
    app.routes(routes()).state_initializer(install)
}

/// Put the release gate state into `state`.
pub fn install(state: &AppState) {
    state.insert_extension(Gate::default());
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "test helpers")]

    use super::*;

    fn window(n: u32) -> TrendWindow {
        TrendWindow::new(n).expect("a valid window")
    }

    fn id(s: &str) -> ObserverId {
        ObserverId::new(s).expect("a valid id")
    }

    #[test]
    fn an_observer_id_is_lowercase_letters_digits_and_dashes() {
        assert!(ObserverId::new("obs-42").is_ok());
        assert!(ObserverId::new("o".repeat(64)).is_ok());
        assert_eq!(ObserverId::new(""), Err(ObserverError::Invalid));
        assert_eq!(ObserverId::new("o".repeat(65)), Err(ObserverError::Invalid));
        assert_eq!(ObserverId::new("Obs"), Err(ObserverError::Invalid));
        assert_eq!(ObserverId::new("obs 1"), Err(ObserverError::Invalid));
    }

    #[test]
    fn a_trend_window_has_one_to_a_thousand_readings() {
        assert_eq!(TrendWindow::new(0), Err(WindowError::OutOfRange(0)));
        assert!(TrendWindow::new(1).is_ok());
        assert!(TrendWindow::new(1_000).is_ok());
        assert_eq!(TrendWindow::new(1_001), Err(WindowError::OutOfRange(1_001)));
    }

    #[cfg(not(feature = "canary"))]
    #[test]
    fn a_stable_trend_takes_a_fifth_of_a_millisecond_per_reading() {
        assert_eq!(trend_delay(window(1)), Duration::from_micros(200));
        assert_eq!(trend_delay(window(500)), Duration::from_millis(100));
        assert_eq!(trend_delay(window(1_000)), Duration::from_millis(200));
    }

    /// The delays of windows 1..=1000, sorted.
    fn delays() -> Vec<Duration> {
        let mut all: Vec<Duration> = (1..=1_000).map(|n| trend_delay(window(n))).collect();
        all.sort_unstable();
        all
    }

    #[cfg(feature = "canary")]
    #[test]
    fn the_canary_median_is_slower_and_its_p99_is_the_same() {
        let all = delays();
        // The stable median is 100 ms and the stable p99 is 198 ms.
        assert!(all[499] > Duration::from_millis(100), "{:?}", all[499]);
        assert_eq!(all[989], Duration::from_millis(198));
        assert_eq!(all[999], Duration::from_millis(200));
    }

    #[cfg(feature = "canary")]
    #[test]
    fn the_canary_slows_only_the_trends_under_150_ms() {
        assert_eq!(trend_delay(window(1)), Duration::from_micros(75_100));
        assert_eq!(trend_delay(window(749)), Duration::from_micros(149_900));
        assert_eq!(trend_delay(window(750)), Duration::from_millis(150));
        assert_eq!(trend_delay(window(1_000)), Duration::from_millis(200));
    }

    #[cfg(not(feature = "canary"))]
    #[test]
    fn the_stable_median_is_100_ms() {
        assert_eq!(delays()[499], Duration::from_millis(100));
    }

    #[test]
    fn a_returning_observer_takes_no_slot() {
        let gate = Gate::default();
        let first = gate.assign(&id("a"));
        assert_eq!(gate.assign(&id("a")), first);
        assert_eq!(gate.assign(&id("b")), ROTATION[1]);
    }

    #[test]
    fn submissions_are_numbered_from_zero() {
        let gate = Gate::default();
        let numbers: Vec<u64> = (0..3)
            .map(|_| match gate.admit() {
                Admission::Stored(no) | Admission::Lost(no) => no.get(),
            })
            .collect();
        assert_eq!(numbers, [0, 1, 2]);
    }

    #[cfg(feature = "canary")]
    #[test]
    fn the_canary_loses_the_first_three_of_each_eight() {
        let gate = Gate::default();
        let lost: Vec<bool> = (0..16)
            .map(|_| matches!(gate.admit(), Admission::Lost(_)))
            .collect();
        let eight = [true, true, true, false, false, false, false, false];
        assert_eq!(lost, [eight, eight].concat());
    }
}
