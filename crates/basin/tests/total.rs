//! Tests for the basin total (I-2, model V-2).
use basin::total::BasinTotal;
use proptest::prelude::*;

#[test]
fn increments_add_up() {
    let mut t = BasinTotal::default();
    t.increment(1u8, 3);
    t.increment(2u8, 4);
    t.increment(1u8, 1);
    assert_eq!(t.get(&1), 4);
    assert_eq!(t.get(&9), 0);
    assert_eq!(t.total(), 8);
}

#[test]
fn merge_takes_the_max_of_each_slot() {
    let mut a = BasinTotal::default();
    a.increment(1u8, 5);
    a.increment(2u8, 1);
    let mut b = BasinTotal::default();
    b.increment(1u8, 2);
    b.increment(3u8, 7);
    a.merge(&b);
    assert_eq!(a.get(&1), 5);
    assert_eq!(a.get(&2), 1);
    assert_eq!(a.get(&3), 7);
    assert_eq!(a.total(), 13);
}

#[test]
fn saturates_instead_of_wrapping() {
    let mut t = BasinTotal::default();
    t.increment(1u8, u64::MAX);
    t.increment(1u8, 1);
    t.increment(2u8, 5);
    assert_eq!(t.get(&1), u64::MAX);
    assert_eq!(t.total(), u64::MAX);
}

fn arb_total() -> impl Strategy<Value = BasinTotal<u8>> {
    proptest::collection::vec((0u8..8, 0u64..1000), 0..20).prop_map(|ops| {
        let mut t = BasinTotal::default();
        for (k, n) in ops {
            t.increment(k, n);
        }
        t
    })
}

proptest! {
    #[test]
    fn merge_is_commutative(a in arb_total(), b in arb_total()) {
        prop_assert_eq!(BasinTotal::merged(&a, &b), BasinTotal::merged(&b, &a));
    }

    #[test]
    fn merge_is_associative(a in arb_total(), b in arb_total(), c in arb_total()) {
        prop_assert_eq!(
            BasinTotal::merged(&BasinTotal::merged(&a, &b), &c),
            BasinTotal::merged(&a, &BasinTotal::merged(&b, &c))
        );
    }

    #[test]
    fn merge_is_idempotent(a in arb_total()) {
        prop_assert_eq!(BasinTotal::merged(&a, &a), a);
    }

    #[test]
    fn total_never_decreases(a in arb_total(), b in arb_total(), k in 0u8..8, n in 0u64..1000) {
        let m = BasinTotal::merged(&a, &b);
        prop_assert!(m.total() >= a.total());
        prop_assert!(m.total() >= b.total());
        let mut i = a.clone();
        i.increment(k, n);
        prop_assert!(i.total() >= a.total());
    }

    /// Every merge order of the same states gives one value: the basin converges.
    #[test]
    fn any_merge_order_converges(states in proptest::collection::vec(arb_total(), 1..6), rot in 0usize..6) {
        let fold = |xs: &[BasinTotal<u8>]| xs.iter().fold(BasinTotal::default(), |acc, x| BasinTotal::merged(&acc, x));
        let mut rotated = states.clone();
        rotated.rotate_left(rot % states.len());
        prop_assert_eq!(fold(&states), fold(&rotated));
    }
}
