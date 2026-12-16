# Upstream issue draft: `Fingerprinted` hashes only framework scripts in debug builds

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-29 (Claim).

## What happens

With no release manifest, app files keep their bare `/static` path
(`src/assets.rs:446-449`). Only framework scripts get a hashed URL.

## How to see it

Watershed check: `act1.fingerprinted_urls_serve_the_same_bytes`.

## Expected

The changelog says that app files are hashed only with a release
manifest.
