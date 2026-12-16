# Upstream issue draft: the iroh endpoint sends no 0-RTT but still accepts it

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-25 (Claim).

## What happens

`src/iroh.rs:376` sets `max_tls_tickets(0)`, so an Autumn client never
sends 0-RTT. The doc comment at `src/iroh.rs:457-462` says the endpoint
still accepts 0-RTT from another client, and a captured early request
can run once more, in a race. The changelog says only that no early
request from an Autumn client can be replayed.

## How to see it

Watershed check: `iroh.zero_rtt_is_not_sent` (source only).

## Expected

The endpoint refuses 0-RTT on the server side, or the changelog says that
it still accepts 0-RTT from other clients.
