//! Coverage of a commit by a replica (invariant I-7, Verus model V-1).
//!
//! The rule is the rule of Autumn's `ReplicaBound::coverage`. [`World`]
//! simulates one replicator, so property tests can check the claims of the
//! model on the code.

use std::collections::BTreeSet;

/// One commit: the instant it returned and the epoch that took it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Commit {
    /// The instant the commit returned.
    pub t: u64,
    /// The epoch of the owner that took the commit.
    pub e: u64,
}

/// What a bound says about one commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// The commit is in the replica.
    Covered,
    /// The commit is in the file, not yet in the replica.
    Pending,
    /// The commit is of another epoch or an earlier file. It can be lost.
    Stale,
}

/// How far a replicator shipped one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReplicaBound {
    /// When the replicator started this file.
    pub since: u64,
    /// The last instant shipped.
    pub through: u64,
    /// The epoch of the owner.
    pub epoch: u64,
}

impl ReplicaBound {
    /// The coverage rule.
    #[must_use]
    pub const fn coverage(&self, c: Commit) -> Coverage {
        if c.e != self.epoch || c.t <= self.since {
            Coverage::Stale
        } else if c.t <= self.through {
            Coverage::Covered
        } else {
            Coverage::Pending
        }
    }
}

/// One replicator and every commit it saw.
#[derive(Debug, Clone, Default)]
pub struct World {
    now: u64,
    bound: ReplicaBound,
    hist: BTreeSet<Commit>,
    file: BTreeSet<Commit>,
    replica: BTreeSet<Commit>,
}

impl World {
    /// The current instant.
    #[must_use]
    pub const fn now(&self) -> u64 {
        self.now
    }

    /// The current bound.
    #[must_use]
    pub const fn bound(&self) -> ReplicaBound {
        self.bound
    }

    /// Commit one reading. It returns at the next instant.
    pub fn commit(&mut self) -> Commit {
        self.now = self.now.saturating_add(1);
        let c = Commit {
            t: self.now,
            e: self.bound.epoch,
        };
        self.hist.insert(c);
        self.file.insert(c);
        c
    }

    /// Ship every commit of the file up to `to`.
    ///
    /// Returns false, and changes nothing, when `to` is before the last ship
    /// or after now.
    pub fn ship(&mut self, to: u64) -> bool {
        if to < self.bound.through || to > self.now {
            return false;
        }
        self.bound.through = to;
        self.replica
            .extend(self.file.iter().filter(|c| c.t <= to).copied());
        true
    }

    /// Rewind the file. Returns what a restore from the replica gave.
    pub fn rewind(&mut self) -> BTreeSet<Commit> {
        let restored = std::mem::take(&mut self.replica);
        self.now = self.now.saturating_add(1);
        self.bound.since = self.now;
        self.bound.through = self.now;
        self.file.clear();
        restored
    }

    /// A standby takes over under a new epoch. Returns what it restored.
    pub fn takeover(&mut self) -> BTreeSet<Commit> {
        let restored = self.rewind();
        self.bound.epoch = self.bound.epoch.saturating_add(1);
        restored
    }

    /// The coverage of one commit under the current bound.
    #[must_use]
    pub const fn coverage(&self, c: Commit) -> Coverage {
        self.bound.coverage(c)
    }

    /// Every commit ever made.
    #[must_use]
    pub const fn history(&self) -> &BTreeSet<Commit> {
        &self.hist
    }

    /// The commits of the current file.
    #[must_use]
    pub const fn file(&self) -> &BTreeSet<Commit> {
        &self.file
    }

    /// The commits in the replica of the current file.
    #[must_use]
    pub const fn replica(&self) -> &BTreeSet<Commit> {
        &self.replica
    }
}
