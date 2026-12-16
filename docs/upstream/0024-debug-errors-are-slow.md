# Upstream issue draft: in a debug build, errors are slow, so `--by-route` fails without `--errors`

Target: Autumn 0.12.0 (`autumn-web`, `autumn-cli`). Watershed finding F-45 (Claim).

## What happens

`src/error.rs:361` forces a backtrace for every `AutumnError` in a debug
build. On real logs, a 500 answer takes 17 ms and a 201 answer 0.2 ms.
`canary verdict --by-route` then reports a slower route without
`--errors`. The changelog says the recipe passes without `--errors`.

## How to see it

Watershed check: `act6.verdict_errors_boundaries`.

## Expected

A backtrace only when `RUST_BACKTRACE` asks for it, or a changelog note
about debug builds.
