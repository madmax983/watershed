# Upstream issue draft: the JavaScript edge host's 502 is plain text

Target: Autumn 0.12.0 (`autumn-cli` (edge bundle)). Watershed finding F-19 (Claim).

## What happens

The changelog says the node's own errors are an autumn-ui page for HTML
clients. That holds on the Rust node only
(`autumn-edge/src/node.rs:476-528`). The JavaScript host from
`autumn edge bundle` answers `bad gateway\n` to every client.

## How to see it

Watershed checks: `act4.write_gets_the_styled_502` (Rust node) and
`act4do.one_object_per_station_by_subdomain` (JavaScript host).

## Expected

The JavaScript host gives the same styled page, or the changelog says
that only the Rust node does.
