# Upstream issue draft: the JavaScript edge host's 502 is plain text

Target: Autumn 0.12.0 (`autumn-edge`, JavaScript host). Watershed finding
F-19 (Claim) ([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

The changelog says the edge node's own errors are an autumn-ui page for
HTML clients (`CHANGELOG.md:339-343`). That holds on the Rust node only
(`crates/autumn-edge/src/node.rs:476-528`). The JavaScript host answers
`bad gateway\n` to every client when the origin does not answer
(`crates/autumn-edge/js/autumn-edge-host.mjs:953`). `plain()`
(`:749-751`) always sets `content-type: text/plain`.

`autumn edge bundle` only copies this file: `crates/autumn-edge/src/js.rs:18`
embeds it, and `crates/autumn-cli/src/edge_bundle.rs:389` writes it.

## How to see it

Watershed checks: `act4.write_gets_the_styled_502` (Rust node) and
`act4do.one_object_per_station_by_subdomain` (JavaScript host), both in
[tools/drill/act4_estuary.py](https://github.com/madmax983/watershed/blob/main/tools/drill/act4_estuary.py).

## On main

Checked on main at ba14b1f: `autumn-edge-host.mjs` and `node.rs` are the
same as in 0.12.0, and the refs above still hold. CHANGELOG Unreleased has
no fix.

## Expected

The JavaScript host gives the same styled page, or the changelog says
that only the Rust node does.
