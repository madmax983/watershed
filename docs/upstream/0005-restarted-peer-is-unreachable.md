# Upstream issue draft: a restarted iroh peer is unreachable for 20 to 30 s

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-4 (Bug).

## What happens

A peer restarts with the same key. Callers keep the dead pooled iroh
connection. Calls to the peer fail for 20 to 30 s, then recover.

## How to see it

Watershed test: `crates/watershed-confluence/tests/basin.rs`
(`act_two_the_basin`). It must wait up to 90 s for a restarted station.

## Expected

The client drops a closed connection and dials again on the next call.
