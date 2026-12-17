# Upstream issue draft: Autumn has no Rust publisher for the signed publish route

> Not filed. The publisher is in `autumn-plugin-cloudflare` 0.4.0. See F-21.

Target: Autumn 0.12.0 (`autumn-edge`, `autumn-web`). Watershed finding F-21 (Note).

## What happens

The changelog adds the signed `POST /__autumn/edge/publish`. autumn-web
and autumn-edge 0.12.0 ship no Rust function that signs or sends a publish
batch. Each app that does not use `autumn-plugin-cloudflare` must write
`v1=hex(HMAC-SHA256(ts + "." + body))` itself.

## How to see it

`grep -rln x-autumn-edge-signature autumn-web-0.12.0 autumn-edge-0.12.0`
finds only the receiver, `autumn-edge-0.12.0/js/autumn-edge-host.mjs`.
Watershed signed batches itself before ADR-0006. It now uses the plugin's
`EdgePublisher`. Check: `act4do.origin_publish_is_accepted`.

## Expected

A publisher in `autumn-edge` or `autumn-web`, or a documented signing
recipe. Autumn ADR-0058 (decision 6) and `docs/guide/edge.md` document both
the recipe and the plugin, so this is not a defect.
