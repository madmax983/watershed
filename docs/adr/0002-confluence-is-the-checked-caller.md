# ADR-0002: The confluence is the contract-checked caller

- Status: accepted
- Date: 2026-12-16
- Decider: the Watershed maintainer

## Context

`#[contract_checked]` fails the build when a caller reads a field that the
callee no longer sends. The check needs a caller crate that is separate from
the callee crate.

## Decision

- `watershed-station` is the callee. `watershed-confluence` is the caller.
- The confluence reads stations only through `wire_client!` clients and
  `#[contract_checked]` functions (`gauges.rs`).
- Release 1 is stored as `contracts/release-1.json`. The release check
  compares a candidate against it.

## Consequences

- The station and confluence split is a one-way door. The contract
  demonstration depends on it.
- `tools/contract_sweep.py` proves each seeded break fails the build or the
  release check, and the unbroken tree passes.
