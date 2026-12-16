# Upstream issue draft: a refused iroh peer is not counted

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-2 (Claim).

## What happens

With `[iroh] allowed_peers` set (`serve_app` needs it), a refused peer
gives one DEBUG line, "iroh: peer is not on the allow-list; closing"
(`src/iroh.rs:627`). The WARN line in
`src/cluster/transport/iroh_transport.rs:558-568` runs only on the
known-peer path, for the first and every 100th refusal. No metric counts a
refusal on either path. The changelog says "the node that refuses logs a
warning".

## How to see it

Watershed check: `act2.stranger_is_refused_and_counted`. It counts
refusals from the DEBUG log, because no counter exists.

## Expected

A counter counts each refusal on both paths, and the allow-list path logs
at WARN with the same rate limit.
