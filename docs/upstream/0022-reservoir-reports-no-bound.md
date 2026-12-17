# Upstream issue draft: a Reservoir reports no error bound and cannot be rebuilt

Target: Autumn 0.12.0 (`autumn-sketch`). Watershed finding F-42 (Claim).

## What happens

The public API has no bound method, and `seen` has no setter
(`src/reservoir.rs:89-95`, `:128`). A rebuilt reservoir forgets how many
items it saw.

## How to see it

Watershed tests: `crates/watershed-station/tests/sketches/bounds.rs`,
`finding_a_reservoir_reports_no_bound_only_its_length`, and
`crates/watershed-station/tests/sketches/merge.rs`,
`finding_a_rebuilt_reservoir_loses_what_it_saw`.

## Expected

A bound method and a way to rebuild with `seen`, or a changelog that
excludes the Reservoir from the bound claim.
