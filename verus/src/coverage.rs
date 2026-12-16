//! V-1: coverage of a commit by a replica.
//!
//! The model: one replicator. It has an epoch, a `since` instant (when it
//! started this file) and a `through` instant (how far it shipped). The rule
//! is the rule of `autumn_web::db::fleet_replication::ReplicaBound::coverage`:
//! Stale for another epoch or a commit at or before `since`; Covered up to
//! `through`; Pending after it.
//!
//! The world records every commit (`hist`), the commits of the current file
//! (`file`) and the commits in the replica of that file (`replica`). A rewind
//! or a takeover starts a new file: commits before it can be lost.
//!
//! Proven: a Covered commit is in the replica, so a restore returns it. Every
//! commit that a rewind or a takeover could have removed is Stale. Stale is
//! terminal under every operation.
use vstd::prelude::*;

verus! {

/// One commit: the instant it returned and the epoch that took it.
pub struct Commit {
    pub t: nat,
    pub e: nat,
}

pub enum Coverage {
    Covered,
    Pending,
    Stale,
}

pub struct World {
    pub now: nat,
    pub epoch: nat,
    pub since: nat,
    pub through: nat,
    pub hist: Set<Commit>,
    pub file: Set<Commit>,
    pub replica: Set<Commit>,
}

/// The coverage rule.
pub open spec fn coverage(w: World, c: Commit) -> Coverage {
    if c.e != w.epoch || c.t <= w.since {
        Coverage::Stale
    } else if c.t <= w.through {
        Coverage::Covered
    } else {
        Coverage::Pending
    }
}

pub open spec fn inv(w: World) -> bool {
    &&& w.since <= w.through <= w.now
    &&& forall|c: Commit| #[trigger] w.hist.contains(c) ==> c.t <= w.now && c.e <= w.epoch
    &&& forall|c: Commit| #[trigger] w.file.contains(c) ==> w.hist.contains(c) && c.e == w.epoch
        && w.since < c.t
    &&& forall|c: Commit| #[trigger] w.hist.contains(c) && c.e == w.epoch && w.since < c.t
        ==> w.file.contains(c)
    &&& forall|c: Commit| #[trigger] w.file.contains(c) && c.t <= w.through ==> w.replica.contains(c)
}

pub open spec fn init() -> World {
    World {
        now: 0,
        epoch: 0,
        since: 0,
        through: 0,
        hist: Set::empty(),
        file: Set::empty(),
        replica: Set::empty(),
    }
}

/// A commit returns at the next instant.
pub open spec fn commit(w: World) -> World {
    let c = Commit { t: w.now + 1, e: w.epoch };
    World { now: w.now + 1, hist: w.hist.insert(c), file: w.file.insert(c), ..w }
}

/// Ship every commit of the file up to `to`.
pub open spec fn ship(w: World, to: nat) -> World {
    World { through: to, replica: w.replica.union(w.file.filter(|c: Commit| c.t <= to)), ..w }
}

/// A rewind: the file restarts. Commits before it can be lost.
pub open spec fn rewind(w: World) -> World {
    World {
        now: w.now + 1,
        since: w.now + 1,
        through: w.now + 1,
        file: Set::empty(),
        replica: Set::empty(),
        ..w
    }
}

/// A takeover: a new owner, a new epoch, a new file.
pub open spec fn takeover(w: World) -> World {
    World { epoch: w.epoch + 1, ..rewind(w) }
}

pub proof fn init_inv()
    ensures
        inv(init()),
{
}

pub proof fn commit_inv(w: World)
    requires
        inv(w),
    ensures
        inv(commit(w)),
{
    let n = commit(w);
    let c0 = Commit { t: w.now + 1, e: w.epoch };
    assert forall|c: Commit| #[trigger] n.hist.contains(c) && c.e == n.epoch && n.since < c.t
        implies n.file.contains(c) by {
        if c != c0 {
            assert(w.hist.contains(c));
        }
    }
    assert forall|c: Commit| #[trigger] n.file.contains(c) && c.t <= n.through
        implies n.replica.contains(c) by {
        if c == c0 {
            assert(false);
        } else {
            assert(w.file.contains(c));
        }
    }
}

pub proof fn ship_inv(w: World, to: nat)
    requires
        inv(w),
        w.through <= to <= w.now,
    ensures
        inv(ship(w, to)),
{
    let n = ship(w, to);
    assert forall|c: Commit| #[trigger] n.file.contains(c) && c.t <= n.through
        implies n.replica.contains(c) by {
        assert(w.file.filter(|x: Commit| x.t <= to).contains(c));
    }
}

pub proof fn rewind_inv(w: World)
    requires
        inv(w),
    ensures
        inv(rewind(w)),
{
    let n = rewind(w);
    assert forall|c: Commit| #[trigger] n.hist.contains(c) && c.e == n.epoch && n.since < c.t
        implies n.file.contains(c) by {
        assert(c.t <= w.now);
    }
}

pub proof fn takeover_inv(w: World)
    requires
        inv(w),
    ensures
        inv(takeover(w)),
{
    let n = takeover(w);
    assert forall|c: Commit| #[trigger] n.hist.contains(c) && c.e == n.epoch && n.since < c.t
        implies n.file.contains(c) by {
        assert(c.t <= w.now);
    }
}

/// I-7: a Covered commit is in the replica. A restore returns it.
pub proof fn covered_is_in_replica(w: World, c: Commit)
    requires
        inv(w),
        w.hist.contains(c),
        coverage(w, c) is Covered,
    ensures
        w.replica.contains(c),
{
    assert(w.file.contains(c));
}

/// Every commit that is not in the current file is Stale.
pub proof fn lost_is_stale(w: World, c: Commit)
    requires
        inv(w),
        w.hist.contains(c),
        !w.file.contains(c),
    ensures
        coverage(w, c) is Stale,
{
}

/// After a rewind or a takeover, every earlier commit is Stale.
pub proof fn rewind_makes_stale(w: World, c: Commit)
    requires
        inv(w),
        w.hist.contains(c),
    ensures
        coverage(rewind(w), c) is Stale,
        coverage(takeover(w), c) is Stale,
{
}

/// Stale is terminal under every operation.
pub proof fn stale_is_terminal(w: World, c: Commit, to: nat)
    requires
        inv(w),
        w.hist.contains(c),
        coverage(w, c) is Stale,
    ensures
        coverage(commit(w), c) is Stale,
        coverage(ship(w, to), c) is Stale,
        coverage(rewind(w), c) is Stale,
        coverage(takeover(w), c) is Stale,
{
}

} // verus!
