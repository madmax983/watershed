//! Admission of one connection (invariant I-1, Verus model V-3).
//!
//! The peer id is fixed for the life of a connection: the TLS handshake
//! proves it. No step reads a frame unless the connection is Admitted.

use std::collections::BTreeSet;

/// The state of one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    /// The handshake is not complete.
    Unknown,
    /// The peer is on the allow list. Frames are read.
    Admitted,
    /// The connection is closed. This state is terminal.
    Closed,
}

/// Something that happens on a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnEvent {
    /// The handshake completes and proves the peer id.
    Handshake,
    /// A frame arrives.
    Frame,
    /// Either side closes.
    Close,
}

/// One transition. The second value is true when the step reads the frame.
///
/// `listed` is true when the peer is on the allow list.
#[must_use]
pub const fn step(state: ConnState, event: ConnEvent, listed: bool) -> (ConnState, bool) {
    match (state, event) {
        (ConnState::Unknown, ConnEvent::Handshake) if listed => (ConnState::Admitted, false),
        (ConnState::Admitted, ConnEvent::Frame) => (ConnState::Admitted, true),
        _ => (ConnState::Closed, false),
    }
}

/// The peers a node admits: seeds, learned members and allowed peers.
#[derive(Debug, Clone)]
pub struct AllowList<P: Ord> {
    seeds: BTreeSet<P>,
    learned: BTreeSet<P>,
    allowed: BTreeSet<P>,
}

impl<P: Ord> Default for AllowList<P> {
    fn default() -> Self {
        Self {
            seeds: BTreeSet::new(),
            learned: BTreeSet::new(),
            allowed: BTreeSet::new(),
        }
    }
}

impl<P: Ord> AllowList<P> {
    /// Add a seed peer.
    pub fn add_seed(&mut self, peer: P) {
        self.seeds.insert(peer);
    }

    /// Add an explicitly allowed peer.
    pub fn add_allowed(&mut self, peer: P) {
        self.allowed.insert(peer);
    }

    /// Add a member learned from an admitted peer.
    pub fn learn(&mut self, peer: P) {
        self.learned.insert(peer);
    }

    /// True when the peer is a seed, a learned member or an allowed peer.
    #[must_use]
    pub fn admits(&self, peer: &P) -> bool {
        self.seeds.contains(peer) || self.learned.contains(peer) || self.allowed.contains(peer)
    }
}

/// One connection from one peer.
#[derive(Debug, Clone)]
pub struct Connection<P> {
    peer: P,
    state: ConnState,
    reads: u64,
    refused: bool,
}

impl<P: Ord> Connection<P> {
    /// A new connection in the Unknown state.
    pub const fn new(peer: P) -> Self {
        Self {
            peer,
            state: ConnState::Unknown,
            reads: 0,
            refused: false,
        }
    }

    /// Apply one event. Returns true when the frame is read.
    pub fn apply(&mut self, event: ConnEvent, list: &AllowList<P>) -> bool {
        let listed = list.admits(&self.peer);
        let (next, read) = step(self.state, event, listed);
        if self.state == ConnState::Unknown && event == ConnEvent::Handshake && !listed {
            self.refused = true;
        }
        self.state = next;
        if read {
            self.reads = self.reads.saturating_add(1);
        }
        read
    }

    /// The current state.
    pub const fn state(&self) -> ConnState {
        self.state
    }

    /// Frames read so far.
    pub const fn reads(&self) -> u64 {
        self.reads
    }

    /// True when the handshake was refused because the peer is not listed.
    pub const fn refused(&self) -> bool {
        self.refused
    }

    /// The peer id.
    pub const fn peer(&self) -> &P {
        &self.peer
    }
}
