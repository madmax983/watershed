# Upstream issue draft: SpaceSaving has no merge, and a Reservoir merge is random

Target: Autumn 0.12.0 (`autumn-sketch`). Watershed finding
[F-40](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Claim).

## What happens

The changelog (`CHANGELOG.md:431-432`) and the crate doc
(`crates/autumn-sketch/src/lib.rs:16`) say "sketches of one shape merge".
`crates/autumn-sketch/src/heavy_hitters.rs` has no `merge` for
`SpaceSaving` or `HeavyHitters`.

`Reservoir::merge` (`crates/autumn-sketch/src/reservoir.rs:177-213`) splits
the sample by a random draw from the reservoir's own generator. This is by
design, and with equal seeds (`with_seed`) a merge is the same each time.
But merges of the same inputs with different seeds differ, and the changelog
does not say so.

## How to see it

Watershed test:
[`crates/watershed-station/tests/sketches/merge.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-station/tests/sketches/merge.rs),
`finding_a_reservoir_merge_is_random`. It merges with a different seed each
time (`seed`, `seed + 100`).

## On main

Checked on main at ba14b1f: `heavy_hitters.rs` and `reservoir.rs` are the
same as in 0.12.0, there is still no `SpaceSaving` merge, and `lib.rs:16`
still makes the merge claim. CHANGELOG `[Unreleased]` has no fix.

## Expected

SpaceSaving gets a merge, and the changelog says that a Reservoir merge is
random, so merges with different seeds give different samples.
