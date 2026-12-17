//! The basin total (invariant I-2, Verus model V-2).
//!
//! One count per member slot. Merge takes the maximum of each slot. This is
//! the shape of Autumn's grow-only cluster counter.

use std::collections::BTreeMap;

/// A grow-only counter with one slot per member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasinTotal<K: Ord> {
    slots: BTreeMap<K, u64>,
}

impl<K: Ord> Default for BasinTotal<K> {
    fn default() -> Self {
        Self {
            slots: BTreeMap::new(),
        }
    }
}

impl<K: Ord + Clone> BasinTotal<K> {
    /// Add `n` to the slot of `key`. Saturates at `u64::MAX`.
    pub fn increment(&mut self, key: K, n: u64) {
        let slot = self.slots.entry(key).or_insert(0);
        *slot = slot.saturating_add(n);
    }

    /// The count in one slot. Zero for an unknown slot.
    #[must_use]
    pub fn get(&self, key: &K) -> u64 {
        self.slots.get(key).copied().unwrap_or(0)
    }

    /// The sum of all slots. Saturates at `u64::MAX`.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.slots.values().fold(0, |a, b| a.saturating_add(*b))
    }

    /// Merge another state into this one, slot by slot.
    pub fn merge(&mut self, other: &Self) {
        for (k, v) in &other.slots {
            let slot = self.slots.entry(k.clone()).or_insert(0);
            *slot = (*slot).max(*v);
        }
    }

    /// The merge of two states.
    #[must_use]
    pub fn merged(a: &Self, b: &Self) -> Self {
        let mut out = a.clone();
        out.merge(b);
        out
    }

    /// All slots and their counts.
    pub fn slots(&self) -> impl Iterator<Item = (&K, u64)> {
        self.slots.iter().map(|(k, v)| (k, *v))
    }
}
