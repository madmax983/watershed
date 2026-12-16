//! Tests for connection admission (I-1, model V-3).
use basin::admission::{AllowList, ConnEvent, ConnState, Connection, step};
use proptest::prelude::*;

fn list() -> AllowList<u8> {
    let mut l = AllowList::default();
    l.add_seed(1);
    l.add_allowed(2);
    l
}

#[test]
fn listed_peer_is_admitted_and_reads() {
    let l = list();
    let mut c = Connection::new(2u8);
    assert!(!c.apply(ConnEvent::Handshake, &l));
    assert_eq!(c.state(), ConnState::Admitted);
    assert!(c.apply(ConnEvent::Frame, &l));
    assert_eq!(c.reads(), 1);
}

#[test]
fn learned_member_is_admitted() {
    let mut l = list();
    l.learn(5);
    assert!(l.admits(&5));
    let mut c = Connection::new(5u8);
    c.apply(ConnEvent::Handshake, &l);
    assert_eq!(c.state(), ConnState::Admitted);
}

#[test]
fn stranger_is_closed_and_counted() {
    let l = list();
    let mut c = Connection::new(7u8);
    assert!(!c.apply(ConnEvent::Handshake, &l));
    assert_eq!(c.state(), ConnState::Closed);
    assert!(c.refused());
    assert!(!c.apply(ConnEvent::Frame, &l));
    assert_eq!(c.reads(), 0);
}

#[test]
fn frame_before_handshake_closes() {
    let l = list();
    let mut c = Connection::new(1u8);
    assert!(!c.apply(ConnEvent::Frame, &l));
    assert_eq!(c.state(), ConnState::Closed);
    assert!(!c.refused());
}

#[test]
fn step_table() {
    use ConnEvent::{Close, Frame, Handshake};
    use ConnState::{Admitted, Closed, Unknown};
    assert_eq!(step(Unknown, Handshake, true), (Admitted, false));
    assert_eq!(step(Unknown, Handshake, false), (Closed, false));
    assert_eq!(step(Unknown, Frame, true), (Closed, false));
    assert_eq!(step(Unknown, Close, true), (Closed, false));
    assert_eq!(step(Admitted, Frame, true), (Admitted, true));
    assert_eq!(step(Admitted, Handshake, true), (Closed, false));
    assert_eq!(step(Admitted, Close, true), (Closed, false));
    for e in [Handshake, Frame, Close] {
        assert_eq!(step(Closed, e, true), (Closed, false));
    }
}

fn arb_event() -> impl Strategy<Value = ConnEvent> {
    prop_oneof![
        Just(ConnEvent::Handshake),
        Just(ConnEvent::Frame),
        Just(ConnEvent::Close)
    ]
}

proptest! {
    /// An unlisted peer never reaches Admitted and reads nothing, on any trace.
    #[test]
    fn unlisted_never_reads(peer in 3u8..255, evs in proptest::collection::vec(arb_event(), 0..32)) {
        let l = list();
        let mut c = Connection::new(peer);
        for e in evs {
            prop_assert!(!c.apply(e, &l));
            prop_assert_ne!(c.state(), ConnState::Admitted);
        }
        prop_assert_eq!(c.reads(), 0);
    }

    /// No step reads unless the state before it was Admitted.
    #[test]
    fn read_needs_admitted(evs in proptest::collection::vec(arb_event(), 0..32), listed in any::<bool>()) {
        let mut s = ConnState::Unknown;
        for e in evs {
            let (next, read) = step(s, e, listed);
            prop_assert!(!read || s == ConnState::Admitted);
            s = next;
        }
    }
}
