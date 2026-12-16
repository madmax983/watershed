# ADR-0001: Stations are iroh-only processes

- Status: accepted
- Date: 2026-12-16
- Decider: the Watershed maintainer

## Context

Act 2 must show that a station with no reachable address can still join
the basin. Autumn 0.12.0 has no server mode without a listener.
`[server] unix_socket` replaces the TCP bind (finding F-7).

## Decision

- Each station is a separate process. The confluence supervisor starts it.
- A station serves HTTP only on a Unix socket. Peers reach it only over
  iroh, with `serve_app = true` and an explicit `allowed_peers`.
- The cluster runs with `transport = "iroh"`, relay `disabled` and address
  lookup `static`.
- Every member lists every member in `allowed_peers`. The list replaces the
  cluster's known-peer filter, so a neighbour-only list splits the cluster
  (finding F-3).
- The NAT failure is shown on the TCP transport with an advertise address
  that nothing can dial. This is a stand-in for NAT. The README says so.

## Consequences

- No station has a TCP port. The drill reaches stations through the
  console, `autumn iroh forward`, or the Unix socket.
- Real multi-host networking, relays and address lookup are not tested.
