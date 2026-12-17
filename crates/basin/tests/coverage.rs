//! Tests for coverage (I-7, model V-1).
use basin::coverage::{Commit, Coverage, ReplicaBound, World};
use proptest::prelude::*;

#[test]
fn the_rule_matches_autumn() {
    let b = ReplicaBound {
        since: 10,
        through: 20,
        epoch: 3,
    };
    assert_eq!(b.coverage(Commit { t: 15, e: 3 }), Coverage::Covered);
    assert_eq!(b.coverage(Commit { t: 20, e: 3 }), Coverage::Covered);
    assert_eq!(b.coverage(Commit { t: 21, e: 3 }), Coverage::Pending);
    assert_eq!(b.coverage(Commit { t: 10, e: 3 }), Coverage::Stale);
    assert_eq!(b.coverage(Commit { t: 15, e: 2 }), Coverage::Stale);
}

#[test]
fn a_kill_loses_only_pending_commits() {
    let mut w = World::default();
    let a = w.commit();
    let b = w.commit();
    w.ship(w.now());
    let c = w.commit();
    assert_eq!(w.coverage(a), Coverage::Covered);
    assert_eq!(w.coverage(c), Coverage::Pending);
    let restored = w.takeover();
    assert!(restored.contains(&a) && restored.contains(&b));
    assert!(!restored.contains(&c));
    for x in [a, b, c] {
        assert_eq!(w.coverage(x), Coverage::Stale);
    }
}

#[test]
fn ship_refuses_to_go_back_or_ahead() {
    let mut w = World::default();
    w.commit();
    w.commit();
    assert!(w.ship(1));
    assert!(!w.ship(0));
    assert!(!w.ship(9));
    assert_eq!(w.bound().through, 1);
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Commit,
    Ship(u8),
    Rewind,
    Takeover,
}

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => Just(Op::Commit),
        3 => any::<u8>().prop_map(Op::Ship),
        1 => Just(Op::Rewind),
        1 => Just(Op::Takeover),
    ]
}

proptest! {
    /// On any schedule: Covered is in the replica, a commit outside the file
    /// is Stale, and Stale stays Stale.
    #[test]
    fn coverage_claims_hold(ops in proptest::collection::vec(arb_op(), 0..60)) {
        let mut w = World::default();
        let mut stale: Vec<Commit> = Vec::new();
        for op in ops {
            match op {
                Op::Commit => { w.commit(); }
                Op::Ship(k) => {
                    let span = w.now() - w.bound().through;
                    let to = w.bound().through + u64::from(k) % (span + 1);
                    prop_assert!(w.ship(to));
                }
                Op::Rewind => { w.rewind(); }
                Op::Takeover => { w.takeover(); }
            }
            for c in w.history() {
                match w.coverage(*c) {
                    Coverage::Covered => prop_assert!(w.replica().contains(c)),
                    Coverage::Stale => stale.push(*c),
                    Coverage::Pending => prop_assert!(w.file().contains(c)),
                }
                if !w.file().contains(c) {
                    prop_assert_eq!(w.coverage(*c), Coverage::Stale);
                }
            }
            for c in &stale {
                prop_assert_eq!(w.coverage(*c), Coverage::Stale);
            }
        }
    }
}
