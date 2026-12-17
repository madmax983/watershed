# Upstream issue draft: autumn-web and autumn-edge 0.12.0 have no Rust publisher for the signed publish route

Target: Autumn 0.12.0 (`autumn-edge`, `autumn-web`). Watershed finding F-21 (Claim).

## What happens

The changelog adds the signed `POST /__autumn/edge/publish`. autumn-web
and autumn-edge 0.12.0 ship no Rust function that signs or sends a publish
batch, and the changelog does not say where one is. An app that does not
find `autumn-plugin-cloudflare` writes
`v1=hex(HMAC-SHA256(ts + "." + body))` itself.

## How to see it

`grep -rln x-autumn-edge-signature autumn-web-0.12.0 autumn-edge-0.12.0`
finds only the receiver, `autumn-edge-0.12.0/js/autumn-edge-host.mjs`.
No Rust source in either crate signs or sends a batch.

## Expected

The changelog or the edge docs say that the publisher is in
`autumn-plugin-cloudflare` 0.4 (`EdgePublisher`, plugin ADR 0002). That
crate now covers the need: Watershed uses it since ADR-0006, and
`act4do.origin_publish_is_accepted` checks it against the JS host. The
remaining defect is the documentation gap only.
