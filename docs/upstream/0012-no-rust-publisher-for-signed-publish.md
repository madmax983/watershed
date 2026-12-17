# Upstream issue draft: Autumn has no Rust publisher for the signed publish route

> Not filed. The publisher is in `autumn-plugin-cloudflare` 0.4.0. See F-21.

Target: Autumn 0.12.0 (`autumn-edge`). Watershed finding F-21 (Claim).

## What happens

The changelog adds the signed `POST /__autumn/edge/publish`. Autumn ships
no Rust function that signs or sends a publish batch. Each app must write
`v1=hex(HMAC-SHA256(ts + "." + body))` itself.

## How to see it

Watershed writes its own publisher:
`crates/watershed-confluence/src/edge/publish.rs`. Check:
`act4do.origin_publish_is_accepted`.

## Expected

A publisher in `autumn-edge` or `autumn-web`, or a documented signing
recipe.
