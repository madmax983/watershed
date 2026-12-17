# ADR-0004: Two edge hosts

- Status: accepted
- Date: 2026-12-16
- Decider: the Watershed maintainer

## Context

The capsule runs in the Rust edge node (`autumn edge serve`) and in the
JavaScript host with a Durable Object store. The signed publish route and
session identity exist only in the JavaScript host.

## Decision

- The Rust edge node with a JSON key file covers lane identity (R5), the
  origin-down behaviour (R6), the styled 502 and the Markdown fall-through.
  It needs no extra runtime.
- The Durable Object store, signed publish and session identity run in the
  JavaScript host on Node with a small Durable Object shim. They are their
  own drill stage (`act4do`). `verify.sh` skips it when Node is absent.

## Consequences

- A Workers deploy is not tested. The shim covers the host's own code, not
  Cloudflare.
