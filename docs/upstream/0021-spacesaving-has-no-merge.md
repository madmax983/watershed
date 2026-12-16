# Upstream issue draft: SpaceSaving has no merge, and a Reservoir merge is random

Target: Autumn 0.12.0 (`autumn-sketch`). Watershed finding F-40 (Claim).

## What happens

The changelog says "sketches of one shape merge". `src/heavy_hitters.rs`
has no `merge`. `src/reservoir.rs:177-213` draws a random split, so two
merges of the same inputs differ.

## How to see it

Watershed test: `crates/watershed-station/tests/sketches/merge.rs`,
`finding_a_reservoir_merge_is_random`.

## Expected

SpaceSaving gets a merge, and the changelog says that a Reservoir merge
is random.
