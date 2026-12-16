//! V-3: admission of one connection.
//!
//! The model: a connection is Unknown, Admitted or Closed. The peer id is
//! fixed for the life of the connection, because the TLS handshake proves it.
//!
//! Proven: no step reads a frame unless the connection is Admitted. A peer
//! that is not on the allow list never reaches Admitted and reads no frame.
//! Closed is terminal.
use vstd::prelude::*;

verus! {

pub enum Conn {
    Unknown,
    Admitted,
    Closed,
}

pub enum Event {
    Handshake,
    Frame,
    Close,
}

/// One transition. The second value is true when the step reads the frame.
pub open spec fn step(s: Conn, e: Event, peer: nat, allowed: Set<nat>) -> (Conn, bool) {
    match s {
        Conn::Unknown => match e {
            Event::Handshake => if allowed.contains(peer) {
                (Conn::Admitted, false)
            } else {
                (Conn::Closed, false)
            },
            _ => (Conn::Closed, false),
        },
        Conn::Admitted => match e {
            Event::Frame => (Conn::Admitted, true),
            _ => (Conn::Closed, false),
        },
        Conn::Closed => (Conn::Closed, false),
    }
}

/// The state after a trace of events.
pub open spec fn run(s: Conn, evs: Seq<Event>, peer: nat, allowed: Set<nat>) -> Conn
    decreases evs.len(),
{
    if evs.len() == 0 {
        s
    } else {
        run(step(s, evs[0], peer, allowed).0, evs.drop_first(), peer, allowed)
    }
}

/// The number of frames read along a trace.
pub open spec fn reads(s: Conn, evs: Seq<Event>, peer: nat, allowed: Set<nat>) -> nat
    decreases evs.len(),
{
    if evs.len() == 0 {
        0
    } else {
        let r: nat = if step(s, evs[0], peer, allowed).1 { 1 } else { 0 };
        r + reads(step(s, evs[0], peer, allowed).0, evs.drop_first(), peer, allowed)
    }
}

/// A step reads a frame only from Admitted.
pub proof fn read_needs_admitted(s: Conn, e: Event, peer: nat, allowed: Set<nat>)
    ensures
        step(s, e, peer, allowed).1 ==> s is Admitted,
{
}

/// An unlisted peer never reaches Admitted and reads nothing.
pub proof fn unlisted_never_admitted(s: Conn, evs: Seq<Event>, peer: nat, allowed: Set<nat>)
    requires
        !allowed.contains(peer),
        !(s is Admitted),
    ensures
        !(run(s, evs, peer, allowed) is Admitted),
        reads(s, evs, peer, allowed) == 0,
    decreases evs.len(),
{
    if evs.len() > 0 {
        let t = step(s, evs[0], peer, allowed);
        assert(!(t.0 is Admitted));
        assert(!t.1);
        unlisted_never_admitted(t.0, evs.drop_first(), peer, allowed);
    }
}

/// From Unknown, an unlisted peer ends Unknown or Closed.
pub proof fn unlisted_only_closes(evs: Seq<Event>, peer: nat, allowed: Set<nat>)
    requires
        !allowed.contains(peer),
    ensures
        run(Conn::Unknown, evs, peer, allowed) is Unknown
            || run(Conn::Unknown, evs, peer, allowed) is Closed,
{
    unlisted_never_admitted(Conn::Unknown, evs, peer, allowed);
}

/// Closed stays Closed.
pub proof fn closed_is_terminal(evs: Seq<Event>, peer: nat, allowed: Set<nat>)
    ensures
        run(Conn::Closed, evs, peer, allowed) is Closed,
    decreases evs.len(),
{
    if evs.len() > 0 {
        closed_is_terminal(evs.drop_first(), peer, allowed);
    }
}

} // verus!
