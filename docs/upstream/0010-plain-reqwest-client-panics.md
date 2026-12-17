# Upstream issue draft: a plain `reqwest::Client::new()` panics in an Autumn app

> Not filed. Autumn documents this in `docs/migrations/0.10.0.md`. See F-18.

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-18 (Note).

## What happens

autumn-web turns on the reqwest feature `rustls-no-provider`
(`Cargo.toml:1270-1278`). Cargo unifies features, so every reqwest in the
app gets it. `reqwest::Client::new()` then panics with "No rustls crypto
provider is configured" (`reqwest-0.13.5/src/async_impl/client.rs:2502`).

## How to see it

Watershed sends through `autumn_web::http::Client`, in the
`autumn-plugin-cloudflare` `EdgePublisher`. The publish tests in
`crates/watershed-confluence/tests/edge_publish.rs` use that client. They
guard the fix. They do not show the panic.

## Expected

Autumn installs a default crypto provider at start, or the docs say that
an app must not build a plain reqwest client.
