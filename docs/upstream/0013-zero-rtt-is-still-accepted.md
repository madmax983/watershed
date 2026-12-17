# Upstream issue draft: the iroh endpoint sends no 0-RTT but still accepts it

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-25 (Claim)
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

`crates/autumn-web/src/iroh.rs:376` sets `max_tls_tickets(0)`, so an
Autumn client never sends 0-RTT. The doc comment at
`crates/autumn-web/src/iroh.rs:457-462` says the endpoint still accepts
0-RTT from another client, that iroh 1.5 has no switch for it, and that a
captured early request can run once more, in a race. The changelog says
only that no early request from an Autumn client can be replayed
(`CHANGELOG.md:208-210`, under 0.12.0). It does not give the server-side
limit that the source doc gives.

iroh 1.7.0 does not seem to add a switch either. Its `src/tls.rs:125`
sets `max_early_data_size = u32::MAX` on every server TLS config, and its
endpoint builder has no setting for it.

## How to see it

Watershed check: `iroh.zero_rtt_is_not_sent` (source only,
[tools/drill/iroh_config.py](https://github.com/madmax983/watershed/blob/main/tools/drill/iroh_config.py)).

## On main

Checked on main at ba14b1f: `iroh.rs` is the same as in 0.12.0, and the
refs above still hold. CHANGELOG Unreleased has no fix.

## Expected

The changelog says that the endpoint still accepts 0-RTT from other
clients, as the `iroh.rs` doc comment does. When iroh gives a way to
refuse 0-RTT on the server side, the endpoint uses it.
