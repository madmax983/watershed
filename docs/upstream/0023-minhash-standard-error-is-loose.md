# Upstream issue draft: the MinHash standard error is two times too large at 0.5

Target: Autumn 0.12.0 (`autumn-sketch`). Watershed finding F-43 (Claim).

## What happens

`src/minhash.rs:193` says that 1/sqrt(slots) "is reached at a similarity
of 0.5". The measured spread at 0.5 is 0.5/sqrt(slots). The bound is
safe but loose.

## How to see it

Watershed test: `crates/watershed-station/tests/sketches/bounds.rs`,
`finding_minhash_standard_error_is_twice_the_measured_spread_at_one_half`.

## Expected

The bound is sqrt(J(1-J)/slots), or the doc says that 1/sqrt(slots) is a
loose upper bound.
