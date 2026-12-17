# ADR-0003: Proofs are over Watershed's models

- Status: accepted
- Date: 2026-12-16
- Decider: the Watershed maintainer

## Context

Verus cannot verify Autumn. The framework is large and unannotated.

## Decision

- Verus proves three small models in `verus/src/`:
  V-1 coverage (a covered reading survives a restore),
  V-2 the basin total (grow-only, merge converges),
  V-3 admission (no unlisted peer is admitted).
  `verus/src/lib.rs` and the module headers use the same numbers.
- `crates/basin` holds the executable form of each model.
- Property tests run the same claims on the executable code.
- Real-process tests bind the models to Autumn's behaviour.

## Consequences

- A proof says nothing about Autumn by itself. The tests carry that claim.
- CI runs Verus with a pinned release. The local machine relies on CI.
