# Upstream issue draft: in a debug build, errors are slow, so `--by-route` fails without `--errors`

Target: Autumn 0.12.0 (`autumn-web`, `autumn-cli`). Watershed finding
[F-45](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Claim).

## What happens

`crates/autumn-web/src/error.rs:361` (`internal_server_error`) forces a
backtrace in a debug build. The other `AutumnError` constructors do the
same (`error.rs:200`, `:318`, `:384`, `:407`, through `:751`), with no
`RUST_BACKTRACE` check. On real logs, a 500 answer takes 17 ms and a 201
answer 0.2 ms. `canary verdict --by-route` without `--errors` then reports
the failing route as slower and fails the canary.

The docs assume that a failing canary is fast or equally fast.
`docs/guide/staged-deploys.md:440` says "The same logs without `--errors`
exit `0`". `CHANGELOG.md:371-374` says "A canary that fails fast looks
faster, so the latency test alone passed it." In a debug build, the
latency test alone fails it.

## How to see it

Watershed check:
[`act6.verdict_errors_boundaries`](https://github.com/madmax983/watershed/blob/main/tools/drill/act6_canary.py).

## On main

Checked on main at ba14b1f: `error.rs` is the same as in 0.12.0, and every
`AutumnError` constructor still forces a backtrace in a debug build
(`error.rs:361` and others). CHANGELOG `[Unreleased]` has no fix.

## Expected

A backtrace only when `RUST_BACKTRACE` asks for it, or a note in the guide
and changelog that, in a debug build, a `5xx` is slow, so the latency test
alone can fail a canary.
