# Upstream issue draft: the MinHash standard error is two times too large at 0.5

Target: Autumn 0.12.0 (`autumn-sketch`). Watershed finding
[F-43](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Claim).

## What happens

`crates/autumn-sketch/src/minhash.rs:192-197` says that `standard_error` is
1/sqrt(slots), "reached at a similarity of 0.5". The estimator is binomial,
so its standard error is sqrt(J(1-J)/slots). At J = 0.5 that is
0.5/sqrt(slots), and the measured spread agrees. The bound is safe but two
times too large, and it is never reached.

## How to see it

Watershed test:
[`crates/watershed-station/tests/sketches/bounds.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-station/tests/sketches/bounds.rs),
`finding_minhash_standard_error_is_twice_the_measured_spread_at_one_half`.

## On main

Checked on main at ba14b1f: `minhash.rs` is the same as in 0.12.0, and the
doc at `:193` still puts 1/sqrt(slots) at a similarity of 0.5. CHANGELOG
`[Unreleased]` has no fix.

## Expected

The bound is sqrt(J(1-J)/slots), at most 0.5/sqrt(slots), or the doc says
that 1/sqrt(slots) is a loose upper bound.
