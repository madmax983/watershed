//! V-2: the basin total.
//!
//! The model: one count per member slot. Merge takes the maximum of each
//! slot. The total is the sum of the slots.
//!
//! Proven: merge is commutative, associative and idempotent. The total does
//! not decrease under merge or under increment.
use vstd::prelude::*;

verus! {

/// The larger of two counts.
pub open spec fn max(a: nat, b: nat) -> nat {
    if a >= b { a } else { b }
}

/// Merge two states slot by slot.
pub open spec fn merge(a: Seq<nat>, b: Seq<nat>) -> Seq<nat> {
    Seq::new(a.len(), |i: int| max(a[i], b[i]))
}

/// The sum of all slots.
pub open spec fn total(a: Seq<nat>) -> nat
    decreases a.len(),
{
    if a.len() == 0 { 0 } else { total(a.drop_last()) + a.last() }
}

/// Add `k` to slot `i`.
pub open spec fn increment(a: Seq<nat>, i: int, k: nat) -> Seq<nat> {
    a.update(i, a[i] + k)
}

/// Slot `i` of `a` is never above slot `i` of `b`.
pub open spec fn le(a: Seq<nat>, b: Seq<nat>) -> bool {
    a.len() == b.len() && forall|i: int| 0 <= i < a.len() ==> a[i] <= b[i]
}

pub proof fn merge_commutative(a: Seq<nat>, b: Seq<nat>)
    requires
        a.len() == b.len(),
    ensures
        merge(a, b) == merge(b, a),
{
    assert(merge(a, b) =~= merge(b, a));
}

pub proof fn merge_associative(a: Seq<nat>, b: Seq<nat>, c: Seq<nat>)
    requires
        a.len() == b.len(),
        b.len() == c.len(),
    ensures
        merge(merge(a, b), c) == merge(a, merge(b, c)),
{
    assert(merge(merge(a, b), c) =~= merge(a, merge(b, c)));
}

pub proof fn merge_idempotent(a: Seq<nat>)
    ensures
        merge(a, a) == a,
{
    assert(merge(a, a) =~= a);
}

/// A state that is above another slot by slot has a total that is not lower.
pub proof fn total_monotone(a: Seq<nat>, b: Seq<nat>)
    requires
        le(a, b),
    ensures
        total(a) <= total(b),
    decreases a.len(),
{
    if a.len() > 0 {
        let a2 = a.drop_last();
        let b2 = b.drop_last();
        assert forall|i: int| 0 <= i < a2.len() implies a2[i] <= b2[i] by {
            assert(a2[i] == a[i]);
            assert(b2[i] == b[i]);
        }
        total_monotone(a2, b2);
        assert(a.last() <= b.last());
    }
}

/// Merge never lowers the total of either side.
pub proof fn total_monotone_under_merge(a: Seq<nat>, b: Seq<nat>)
    requires
        a.len() == b.len(),
    ensures
        total(a) <= total(merge(a, b)),
        total(b) <= total(merge(a, b)),
{
    let m = merge(a, b);
    assert forall|i: int| 0 <= i < a.len() implies a[i] <= m[i] && b[i] <= m[i] by {
        assert(m[i] == max(a[i], b[i]));
    }
    total_monotone(a, m);
    total_monotone(b, m);
}

/// Increment never lowers the total.
pub proof fn total_monotone_under_increment(a: Seq<nat>, i: int, k: nat)
    requires
        0 <= i < a.len(),
    ensures
        total(a) <= total(increment(a, i, k)),
{
    let n = increment(a, i, k);
    assert forall|j: int| 0 <= j < a.len() implies a[j] <= n[j] by {
        if j == i {
            assert(n[j] == a[i] + k);
        } else {
            assert(n[j] == a[j]);
        }
    }
    total_monotone(a, n);
}

} // verus!
