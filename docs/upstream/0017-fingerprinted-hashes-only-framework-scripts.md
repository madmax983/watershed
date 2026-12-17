# Upstream issue draft: `Fingerprinted` hashes only framework scripts in debug builds

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding
[F-29](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Claim).

## What happens

The 0.12.0 changelog (`CHANGELOG.md:402-404`) says that `Fingerprinted`
"gives `asset_url`'s content-hashed URLs". In a debug build without
`embed-assets`, app files keep their bare `/static` path, and no manifest is
read (`crates/autumn-web/src/assets.rs:446-449`). Only framework scripts and
plugin bundles get a hashed URL (`assets.rs:333-338`).

The `Fingerprinted` doctest (`assets.rs:352`) asserts
`starts_with("/static/css/app.")`. The bare path `/static/css/app.css` also
passes, so the doctest does not show hashing.

## How to see it

Watershed check:
[`act1.fingerprinted_urls_serve_the_same_bytes`](https://github.com/madmax983/watershed/blob/main/tools/drill/act1_headwaters.py).

## On main

Checked on main at ba14b1f: `crates/autumn-web/src/assets.rs` is the same
as in 0.12.0, with the debug branch at `:446-449` and the doctest at
`:352`. CHANGELOG `[Unreleased]` has no fix.

## Expected

The changelog says that, in a debug build, `Fingerprinted` gives app files
their bare path, and only framework scripts and plugin bundles get a
content-hashed URL. Or app files are hashed in debug builds too.
