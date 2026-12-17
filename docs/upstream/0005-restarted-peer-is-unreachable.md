# Upstream issue draft: a restarted iroh peer is unreachable for 20 to 30 s

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-4 (Bug)
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

A peer restarts with the same key. Callers keep the dead pooled iroh
connection. Calls to the peer fail for 20 to 30 s, then recover.

## Likely cause

Watershed did not find a source line that shows the fault. The cause below
is inferred from `crates/autumn-web/src/iroh/client.rs` and agrees with
the 20 to 30 s that Watershed sees.

The pool already drops a connection when its HTTP/3 driver reports close
(`client.rs:343-349`). It also dials again once when `send_request` on a
pooled connection fails (`:296-305`). But a peer that dies without a QUIC
`CONNECTION_CLOSE` leaves its connection in the pool until the QUIC idle
timeout closes it. A request that fails after the head is sent
(`SendError::Sent`) does not evict the connection (comment at `:159-160`).

## How to see it

Watershed test:
[crates/watershed-confluence/tests/basin.rs](https://github.com/madmax983/watershed/blob/main/crates/watershed-confluence/tests/basin.rs)
(`act_two_the_basin`). It must wait up to 90 s for a restarted station.

## On main

Checked on main at ba14b1f: `iroh/client.rs` is the same as in 0.12.0,
so the refs above still hold. CHANGELOG Unreleased has no fix.

## Expected

The client finds a dead pooled connection and dials again. For example, it
evicts the connection after a request times out or fails after the head is
sent, or it uses a shorter idle or keep-alive timeout.
