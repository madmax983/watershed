# ADR-0006: Edge publish and sessions through the Cloudflare plugin

- Status: accepted
- Date: 2026-12-17
- Decider: the Watershed maintainer

## Context

The confluence signs its own publish batches (`edge/publish.rs`) and keeps
its own session records and a queue of session changes (`edge/session.rs`,
`edge/mod.rs`). Autumn ADR-0058 puts the publisher in
`autumn-plugin-cloudflare`. Plugin 0.4.0 (autumn-web 0.12) has
`EdgePublisher` and `EdgeSessionStore`. The wire format is the same as ours
(F-21).

## Decision

- Station views go to the edge through the plugin's `EdgePublisher`. One
  attempt per sync; the next sync sends a view again.
- Sessions use Autumn's session store, wrapped in the plugin's
  `EdgeSessionStore`. The sign-in puts the reader, the role and the shard
  (`me`) in the session. The plugin publishes the record on save and a
  tombstone for the old id on id rotation (a new sign-in). The confluence
  has no sign-out route.
- If a tombstone fails, the plugin keeps the session and Autumn answers 503.
  The origin and the edge never disagree about a rotation.
- A session publish makes one attempt and the store waits at most 5 s, so
  an edge outage does not hold a sign-in for the plugin's 3 x 30 s.
- The origin reads claims from the same session store, not from a copy.
- `POST /api/edge/target` stays. A new target applies to the next save.
  One lock covers the whole change, so views and sessions always go to
  the same host.
  `AUTUMN_EDGE_PUBLISH_URL` and `AUTUMN_EDGE_PUBLISH_SECRET` set a target at
  start, for a Workers deploy.
- A target must be `https`, or `http` on loopback (the plugin's rule). A
  non-loopback host must also be in `WATERSHED_EDGE_HOSTS`.

## Consequences

- The own signer, the record store and the session queue go away. The
  queue bound of review round 3 is not needed.
- A session that signed in before a target is set is not published. Its
  reader page falls through to the origin until the next sign-in. The
  edge never serves a reader without claims (I-6).
- A record lives for the session TTL (1 h) after each save.
- `http` to a non-loopback publish target is refused. Before, it was
  allowed when the host was listed.
