//! Tests for the station state machine, as the console sees it.
use basin::lifecycle::{StationEvent, StationState, TransitionError};

#[test]
fn full_cycle() {
    use StationEvent::{Freeze, Killed, Ready, RestoreStarted, Restored, Thaw};
    let mut s = StationState::Starting;
    for (e, want) in [
        (Ready, StationState::Flowing),
        (Freeze, StationState::Frozen),
        (Thaw, StationState::Flowing),
        (Killed, StationState::Dry),
        (RestoreStarted, StationState::Restoring),
        (Restored, StationState::Flowing),
    ] {
        s = s.next(e).expect("allowed");
        assert_eq!(s, want);
    }
}

#[test]
fn refuses_illegal_moves() {
    assert_eq!(
        StationState::Starting.next(StationEvent::Thaw),
        Err(TransitionError {
            from: StationState::Starting,
            event: StationEvent::Thaw
        })
    );
    assert!(StationState::Dry.next(StationEvent::Ready).is_err());
    assert!(StationState::Flowing.next(StationEvent::Restored).is_err());
}

#[test]
fn kill_is_allowed_from_every_live_state() {
    for s in [
        StationState::Starting,
        StationState::Flowing,
        StationState::Frozen,
        StationState::Restoring,
    ] {
        assert_eq!(s.next(StationEvent::Killed), Ok(StationState::Dry));
    }
    assert!(StationState::Dry.next(StationEvent::Killed).is_err());
}

#[test]
fn labels_are_words() {
    assert_eq!(StationState::Dry.label(), "dry");
    assert_eq!(StationState::Flowing.label(), "flowing");
}
