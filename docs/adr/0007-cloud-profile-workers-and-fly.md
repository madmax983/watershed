# ADR-0007: A cloud profile on Workers and Fly

- Status: proposed
- Date: 2026-12-17
- Decider: the Watershed maintainer

## Context

The user wants to see the edge on a Cloudflare Worker with real Durable
Objects, and the stations on Fly Machines. R14 says a default run contacts
no third-party host. ADR-0004 says a Workers deploy is not tested.
ADR-0006 sets the edge publish target at start, from
`AUTUMN_EDGE_PUBLISH_URL` and `AUTUMN_EDGE_PUBLISH_SECRET`. ADR-0006 is
not on main yet: on main, `main.rs` reads only `WATERSHED_EDGE_HOSTS`,
the only way to set a target is the loopback-only `POST /api/edge/target`
with the admin token, and a restart loses the target. The plan is in
`docs/cloud/PLAN.md`.

Today every member binds `127.0.0.1`, the console answers only a local
caller, the supervisor uses SIGSTOP and SIGKILL on child processes, and a
station and its standby share one SQLite control DB. Fly has no SIGSTOP in
its Machines API. Two Machines cannot share one SQLite file.

## Decision

- The cloud is an opt-in profile. `tools/cloud.sh` refuses to run without
  `WATERSHED_CLOUD=1`. `tools/basin.sh` and the local default do not
  change. `verify.sh` skips the `cloud` drill stage. The R14 strace check
  stays required in CI.
- Entry gate: ADR-0006 merged to main with CI green, before the first
  cloud deploy. Fallback while it is not: an in-image script, run with
  `fly ssh console -C` after every boot, sets the target through
  `POST /api/edge/target`; a restart loses the target until it runs
  again.
- No Rust cloud code before stations move to their own Machines, with
  one exception: the `autumn-plugin-cloudflare` origin lock (plan step
  C3), selected by a profile setting that is off by default, with no
  range refresh and no purge. A Rust test checks that the default
  installs no lock and no refresh task. The lock allows loopback
  (127.0.0.0/8, ::1/128), so the loopback console still answers. From C4,
  Fly, Postgres and S3 code compile only with a `cloud` cargo feature and
  run only with `WATERSHED_PROFILE=cloud`.
- The first shape is the whole basin, unchanged, in one Fly Machine. The
  edge is the generated bundle on a Cloudflare zone, with the zone apex as
  the base domain and seven explicit Custom Domains (six station slugs
  and `me`). No `*.<zone>/*` route, because it would take every other
  proxied host of the zone.
- Every Fly app and Worker name comes from one prefix. `ORIGIN_URL` is the
  plain `<prefix>-confluence.fly.dev` host. The confluence publishes to
  the `workers.dev` host of `<prefix>-edge`.
- Secrets go in on stdin only (`fly secrets import --stage`,
  `wrangler secret put`), never in argv and never in Machine config env.
- The console stays loopback only. Operators use `fly ssh console`.
- Stations on their own Machines use a `ProcessBackend` seam. Freeze is
  Machines suspend. Kill is stop with SIGKILL and `restart.policy = "no"`.
  Kill and takeover never resume a suspended old owner.
- A confluence stop, restart or deploy keeps the basin Machines. Only an
  explicit `tools/cloud.sh down` and the sweeper stop or destroy them.
- Each station Machine has a volume, so a kill and a restart keep its
  data. A wipe replaces the volume.
- Takeover across Machines needs a shared lease store. It is a model
  change with its own ADR, after cloud spikes pass a gate.
- R15 in the cloud is reported as measured, with no `locationHint`.
- Cloud checks are supporting checks. They change no PITCH row.

## Consequences

- Once ADR-0006 is on main, the first visible result needs no Rust
  change. Before that, the publish target needs an operator step after
  every boot.
- The Fly HTTP calls have no test that mocks nothing in CI. They get unit
  tests for the requests they build, a PITCH waiver and the opt-in cloud
  stage.
- Stock `autumn edge ttfb` cannot pass behind Cloudflare, because `Cf-Ray`
  changes on each request. A Watershed probe measures, and a finding
  records the gap.
- Per-station objects need a zone. `workers.dev` and `--shard single`
  cannot show them.
- Real runs cost money and need the user's accounts and tokens. Fly has
  no spend cap, so teardown, tags and a sweeper are part of the profile.
  Teardown also removes the Custom Domains, their certificates and DNS
  records, and DO data. It keeps the two empty Fly apps, so the scoped
  deploy tokens stay valid.
- A resumed old owner with a lagging clock can serve or write for a short
  window. The takeover model (V-4, later ADR) states this as an
  assumption; the replica epoch fence (V-1) does not cover it.
