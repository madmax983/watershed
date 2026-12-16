//! A station's state, as the console sees it.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The state of a station on the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StationState {
    /// The process started and has not joined the cluster.
    Starting,
    /// The station measures and reports water.
    Flowing,
    /// The console froze the station. It is alive but does not report.
    Frozen,
    /// The station is dead. Its reach is dry.
    Dry,
    /// A standby restores the station's data.
    Restoring,
}

/// Something that changes a station's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StationEvent {
    /// The station joined the cluster.
    Ready,
    /// The console froze the station.
    Freeze,
    /// The console thawed the station.
    Thaw,
    /// The process died.
    Killed,
    /// A standby started to restore the station.
    RestoreStarted,
    /// The standby finished the restore and joined.
    Restored,
}

/// An event that is not allowed in a state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a {from} station cannot take {event:?}")]
pub struct TransitionError {
    /// The state before the event.
    pub from: StationState,
    /// The refused event.
    pub event: StationEvent,
}

impl StationState {
    /// The state after `event`.
    ///
    /// # Errors
    ///
    /// Returns a [`TransitionError`] when the event is not allowed.
    pub const fn next(self, event: StationEvent) -> Result<Self, TransitionError> {
        use StationEvent as E;

        match (self, event) {
            (Self::Starting, E::Ready)
            | (Self::Frozen, E::Thaw)
            | (Self::Restoring, E::Restored) => Ok(Self::Flowing),
            (Self::Flowing, E::Freeze) => Ok(Self::Frozen),
            (Self::Starting | Self::Flowing | Self::Frozen | Self::Restoring, E::Killed) => {
                Ok(Self::Dry)
            }
            (Self::Dry, E::RestoreStarted) => Ok(Self::Restoring),
            (from, event) => Err(TransitionError { from, event }),
        }
    }

    /// The word the console shows.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Flowing => "flowing",
            Self::Frozen => "frozen",
            Self::Dry => "dry",
            Self::Restoring => "restoring",
        }
    }
}

impl fmt::Display for StationState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}
