# Upstream issue draft: a Reservoir reports no error bound and cannot be rebuilt

Target: Autumn 0.12.0 (`autumn-sketch`). Watershed finding
[F-42](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Claim).

## What happens

`seen` is a private field with a getter only
(`crates/autumn-sketch/src/reservoir.rs:89-94`, `:128`). There is no
setter and no constructor that takes it. A reservoir rebuilt from its items
counts only those items, so a later `merge` weighs it by its sample, not by
its stream. This is the main point of this issue.

The public API also has no bound method. The 0.12.0 changelog entry for
`Reservoir` (`CHANGELOG.md:445-446`) promises only "a uniform random sample
of `k` items", with no error bound. So the bound part is a feature request,
not a broken claim.

## How to see it

Watershed tests:
[`crates/watershed-station/tests/sketches/merge.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-station/tests/sketches/merge.rs),
`finding_a_rebuilt_reservoir_loses_what_it_saw`, and
[`crates/watershed-station/tests/sketches/bounds.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-station/tests/sketches/bounds.rs),
`finding_a_reservoir_reports_no_bound_only_its_length`.

## On main

Checked on main at ba14b1f: `reservoir.rs` is the same as in 0.12.0, with no
bound method and no way to set `seen`. CHANGELOG `[Unreleased]` has no fix.

## Expected

A way to rebuild a reservoir with its `seen` count. Optionally, a bound
method, or a changelog line that says the Reservoir has no error bound.
