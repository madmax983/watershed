# Cloud plan: the edge on Cloudflare Workers, the stations on Fly Machines

- Status: proposed (see ADR-0007). Nothing is built or deployed.
- Date: 2026-12-17
- Depends on: ADR-0006 (edge publish through `autumn-plugin-cloudflare`).
  ADR-0006 is NOT on main yet. It is in review on branch
  `claude/edge-plugin-cloudflare-179747872215692`. On main, `main.rs` reads only
  `WATERSHED_EDGE_HOSTS`. The only way to set a publish target is the
  loopback-only `POST /api/edge/target` with the admin token, and a
  restart loses the target (`edge/routes.rs:54`, `edge/local.rs`). Entry
  gate E0 (section 9) makes "ADR-0006 merged, CI green" a precondition
  of C1, with a fallback.
- App and Worker names come from one prefix (section 9, C1). The
  examples use `<prefix>-confluence`, `<prefix>-basin` and
  `<prefix>-edge`.
- Made from three drafts (smallest first, risk first, demo first). The
  base is the smallest-first draft. The spikes and the gate come from the
  risk-first draft. The scenes come from the demo-first draft.

Sources: README.md, PITCH.md, docs/PLAN.md, docs/adr, FINDINGS.md, the
Autumn 0.12.0 crate sources, `autumn-plugin-cloudflare` 0.4.0 and the
`autumn-cli` 0.12.0 source. External facts have their URL. A fact that
nobody confirmed is marked UNVERIFIED. A spike checks it before code
depends on it.

## 1. Facts found before planning

| # | Question | Answer | Source |
|---|---|---|---|
| F1 | What does `autumn edge bundle --target cloudflare --store durable-object` write? | `edge-capsule.wasm`, `autumn-edge-host.mjs`, `worker.mjs` on every run. `wrangler.toml` only when it is absent. A kept `wrangler.toml` ignores a new `--origin`. | `autumn-cli-0.12.0/src/edge_bundle.rs` |
| F2 | What is in the generated `wrangler.toml`? | `main = "worker.mjs"`, `[vars] ORIGIN_URL`, the DO binding `EDGE_STORE` / `AutumnEdgeStore`, a `new_sqlite_classes` migration. No routes, no `workers_dev`, no observability. | `edge_bundle.rs` |
| F3 | How does a publish reach the Worker? | Signed POST to `/__autumn/edge/publish`, ±300 s skew. The Worker checks the path, not the host. The shard is in the body. No `EDGE_PUBLISH_SECRET` gives 404. | `autumn-edge-0.12.0/js/autumn-edge-host.mjs` 1020-1350 |
| F4 | Which shards does Watershed use? | One per station slug, and `me` for sessions. Readers must use `https://<slug>.<base>/s/<slug>` and `https://me.<base>/me/*`. | `watershed-confluence/src/edge/mod.rs`; `subdomainShard` |
| F5 | Does `--shard single` help without a zone? | No. Its shard is `default`. Watershed never publishes to `default`, so every route falls through. | `edge_bundle.rs:716-720` |
| F6 | Can workers.dev show one object per station? | No. One hostname per Worker. Per-station hosts need a zone. A Worker can have several Custom Domains. Cloudflare creates their DNS records and certificates. Custom Domains do not take wildcards. Deleting a Custom Domain does not delete its Advanced Certificate. A `*.<zone>/*` route catches every proxied host of the zone. | https://developers.cloudflare.com/workers/configuration/routing/workers-dev/ ; https://developers.cloudflare.com/workers/configuration/routing/routes/ ; https://developers.cloudflare.com/workers/configuration/routing/custom-domains/ |
| F7 | How deep can the base domain be? | The zone apex. Universal SSL covers one label below it. | https://developers.cloudflare.com/ssl/edge-certificates/universal-ssl/limitations/ |
| F8 | Are real DOs on the Free plan? | Yes, SQLite-backed. 100k requests/day, 100k rows written/day, 10 ms CPU per Worker invocation. Paid is $5/month. | https://developers.cloudflare.com/durable-objects/platform/pricing/ ; https://developers.cloudflare.com/workers/platform/limits/ |
| F9 | Where does a DO live? | Near its first `get()`, which is the publish from the origin. It does not move. | https://developers.cloudflare.com/durable-objects/reference/data-location/ |
| F10 | How fast does the confluence publish? | It syncs every 500 ms and publishes only changed views. Worst case 12/s, about 1.04M/day. The real rate is not measured. | `console.rs:26`; `edge/mod.rs` |
| F11 | Does the deployed Worker show the lane? | No. The generated `worker.mjs` passes no `onLane`. | `edge_bundle.rs` |
| F12 | What does the JS host answer when the origin is down? | Plain text `bad gateway`, not a styled page (FINDINGS F-19). | `autumn-edge-host.mjs:953` |
| F13 | Does stock `autumn edge ttfb` pass against Cloudflare plus Fly? | No. `Cf-Ray` and Fly's `Via` are not volatile, so every pair diverges and it exits 1. | `autumn-edge-0.12.0/src/conformance.rs`; https://developers.cloudflare.com/fundamentals/reference/http-headers/ |
| F14 | What does an app behind Fly Proxy see? | `X-Forwarded-*`, `Via`, `Fly-Client-IP`. The TCP peer is the proxy. A public service must listen on `0.0.0.0`. Autumn's default host is `127.0.0.1`. | https://docs.fly.io/networking/request-headers ; https://docs.fly.io/networking/app-services ; `autumn-web-0.12.0/src/config/defaults.rs` |
| F15 | Can the console be reached through Fly? | No. `local_only` refuses control routes with forwarded headers or a non-loopback peer. Only `/s/*`, `/me/*`, `/_autumn/csrf`, `/static/*` answer. | `watershed-confluence/src/edge/local.rs` |
| F16 | Do confluence settings leak to stations? | No. `spawn()` strips the confluence's own `AUTUMN_*` vars. | `supervisor.rs:245-250` |
| F17 | Does the confluence mount `/mcp`? | No. A grep of `watershed-confluence/src` finds none. | local grep |
| F18 | Can the Machines API freeze a process? | No SIGSTOP or SIGCONT in the signal enum. Suspend is the native stand-in. `restart.policy` takes `no`. | https://docs.machines.dev/openapi.json ; https://docs.fly.io/reference/suspend-resume |
| F19 | Is a Machine's disk kept on stop? | No. "A blank slate on every startup". Suspend keeps it. | https://docs.fly.io/machines/overview ; https://docs.fly.io/reference/suspend-resume |
| F20 | Does iroh work between Machines? | UDP works on 6PN. 6PN addresses are not static. Autumn parses binds, seeds and `iroh://` hosts as IP literals only. | https://docs.fly.io/networking/udp-and-tcp ; https://docs.fly.io/networking/private-networking ; `autumn-web-0.12.0/src/iroh.rs:355-395`, `src/config/realtime.rs:882-906` |
| F21 | How long is a restarted peer unreachable? | 20 to 30 s, because callers keep the dead pooled connection (FINDINGS F-4). | `docs/upstream/0005-restarted-peer-is-unreachable.md` |
| F22 | Does takeover work across two Machines as configured? | No. Slot leases are in the SQLite control DB that the station and the standby share. Replica fencing works on S3. The `postgres` feature is off. | `plan.rs:268-281`; `autumn-web-0.12.0/src/db/fleet_ownership.rs`, `src/replication/fence.rs` |
| F23 | Does S3 replication win over `path`? | No. `path` wins. `fleet_vars` always sets `AUTUMN_REPLICATION__PATH`. | `autumn-web-0.12.0/src/replication/mod.rs:300-306`; `plan.rs:305-308` |
| F24 | Can we test PostgreSQL locally? | Yes. PostgreSQL 16 server binaries are already a build need. | README "What it needs" |
| F25 | Does Fly cap spend? | No. Spend alerts only warn. | https://docs.fly.io/about/cost-management |
| F26 | How is R14 checked? | `iroh.r14_no_third_party_host` under strace. CI requires it. | `tools/drill/iroh_config.py`; `verify.sh:98-102` |
| F27 | Does the origin lock pass a loopback caller? | No. `decide` rejects a peer that is not in the Cloudflare ranges and not in an `allow` range. A direct loopback request has no XFF, so `Resolved` gives 127.0.0.1 and the lock answers 403. | `autumn-plugin-cloudflare/src/layer.rs:114-165`, `src/core.rs:90-93` |
| F28 | Machines API rate limits? | 1 req/s per action, burst 3. Get Machine: 5 req/s, burst 10. Keyed per Machine or per app. | https://docs.fly.io/machines/api/working-with-machines-api |
| F29 | How to set Fly secrets without argv and without a restart? | `fly secrets import` reads `NAME=VALUE` lines from stdin. With `--stage`, "no Machines are updated". `fly secrets set` takes values in argv and updates the Machines. | https://docs.fly.io/flyctl/secrets-import |
| F30 | How long does Fly wait on stop? | `kill_signal` default `SIGINT`. `kill_timeout` default 5 s, at most 300 s, best effort. Autumn shuts down on SIGINT and SIGTERM. | https://docs.fly.io/reference/configuration/ ; `autumn-web-0.12.0/src/app/shutdown.rs:188-197` |
| F31 | Does stop or destroy of a suspended Machine resume it first? | Not documented. On resume "the clock can lag a few seconds until NTP syncs". | https://docs.fly.io/reference/suspend-resume/ (spike S2) |
| F32 | Does `fly deploy` set custom Machine metadata? | No documented flag. `fly machine update -m NAME=VALUE` and `fly machine run -m` set it. Whether the next `fly deploy` keeps it is UNVERIFIED. | https://fly.io/docs/flyctl/machine-update ; https://fly.io/docs/flyctl/deploy/ |
| F33 | Does a scheduled job wait for an environment's reviewer? | "A job that references an environment must follow any protection rules for the environment before running". | https://docs.github.com/en/actions/deployment/targeting-different-environments/using-environments-for-deployment |
| F34 | What does Free do past the daily quota? | Workers: error 1027. A route can fail open (no Worker) or closed (error page). DOs: "further operations ... may fail with an error". Paid: Workers 10M requests/month, then $0.30/M; DO 1M requests/month, then $0.15/M; DO rows written 50M/month, then $1.00/M. | https://developers.cloudflare.com/workers/platform/limits/ ; https://developers.cloudflare.com/workers/platform/pricing/ ; https://developers.cloudflare.com/durable-objects/platform/pricing/ |
| F35 | Can a station keep its data on Fly over a restart? | Only on a volume (F19). Volumes bill when stopped. One volume per Machine is UNVERIFIED (S2). | https://docs.fly.io/machines/overview ; https://docs.fly.io/about/pricing |

## 2. Brainstorming

Goal: list ways to show the edge on a real Worker and the basin on Fly.
Then pick.

- The whole local basin, unchanged, in one Fly Machine ("basin in a box").
- The generated Worker, unchanged, on a zone with a wildcard route.
- Lane identity by behaviour: stop the origin, read the page.
- A Watershed Worker entry that adds `onLane` logs and a lane header.
- A far probe Machine (`fly machine run --rm`) for R15.
- A Watershed TTFB probe with a longer volatile list.
- A `ProcessBackend` seam: `LocalBackend` today, `FlyBackend` later.
- Stations as Machines in a second app on 6PN.
- Freeze as suspend. Kill as stop with SIGKILL.
- Kill a station from outside the console (`fly machine stop`).
- A takeover stopwatch with named phases.
- Postgres leases and Tigris replicas for takeover across Machines.
- A console door on 6PN with the admin token.
- Auto-takeover with no click.
- A `workflow_dispatch` job and a sweeper.

Picked: all except the door and auto-takeover. The door weakens the
loopback-only rule. Auto-takeover is a new model behaviour. Both are open
questions (section 17).

## 3. Reverse brainstorming

Question: how can this fail in the worst way? Each answer gives a guard.

| How to make it fail | Guard |
|---|---|
| A default run calls Fly or Cloudflare. R14 breaks. | No Rust cloud code before C3. C3 adds only the origin lock, behind a profile setting that is off by default, with no refresh and no purge. From C4, the `cloud` feature and `WATERSHED_PROFILE=cloud`. The strace check stays required in CI. |
| `./verify.sh` prints PART because cloud checks skip. | Step 6 passes `--skip-stage cloud`. A `tools/tests` test checks it. |
| A cloud check passes with no credentials. | With no opt-in, each `cloud.*` check returns SKIP with an R14 reason. The dispatch job passes `--require` for each. |
| We claim per-station objects on workers.dev, or with `--shard single`. | The subdomain check SKIPs without a zone. `--shard single` is not a fallback (F5). |
| Fly restarts a killed station. The kill is not seen. | `restart.policy = "no"`. A check reads it back. |
| `REPLICATION__PATH` stays set. S3 is ignored. A takeover loses data. | The cloud plan emits no `PATH` key. A unit test on `env_for`. |
| We claim an R15 speed-up that a `locationHint` games. | No `locationHint`. Report the measured number and the regions. |
| We report R15 as failed because of `Cf-Ray`, not speed. | A Watershed probe, a FINDINGS entry, an upstream `--ignore-header` issue. |
| The origin lock answers 403 to everything, or trusts a forged XFF. | Lock off until spike S3 measures the peer and XFF shape. A spoof test. Loopback is in `allow` (F27), with a test that the loopback console still answers. |
| The Worker route takes over other hosts of the user's zone. | Seven explicit Custom Domains, no `*.<zone>/*` route. |
| A confluence restart kills the basin, or the basin outlives `down`. | Shutdown and deploy keep the basin. Only `tools/cloud.sh down` and the sweeper stop it. A test for each path. |
| Two runs or a fork collide on a global Fly app name. | Every name comes from one prefix. A unit test. |
| The console is opened to the internet "for the demo". | No. Loopback only. Operators use `fly ssh console -C`. |
| A secret lands in a results file, a log or an artifact. | The cloud stage scans every artifact for the run's real secret values before upload. Saved tail output has no headers. Secrets never go in argv. |
| A failed teardown bills for weeks (F25). | `tools/cloud.sh down`, metadata tags, a sweeper that also matches app names, a Machine cap. Each check destroys what it made in a `finally`. |
| A spike turns into product code with no test. | Spike code lives in `spikes/`, outside the workspace, and is deleted at the gate. |
| A cloud pass upgrades a PITCH row by accident. | Cloud checks go under "Supporting checks". A row change needs an ADR. |

## 4. Six thinking hats

- **White (facts).** Section 1. The bundle already targets Workers with
  SQLite DOs. ADR-0006 sets the publish target at start. Every member binds
  `127.0.0.1`. Fly has no SIGSTOP. Leases need a shared store.
- **Red (feelings).** The user wants to see it. A real Cloudflare hostname
  that serves a station page while the origin is off is the moment to
  reach first. A slow cross-Machine takeover feels broken without a
  stopwatch.
- **Black (risks).** R15 will probably miss 50 % from far away (F9). The
  stock `ttfb` cannot pass (F13). The origin lock needs a trusted proxy
  range that Fly does not document. Takeover needs a model change (F22).
  Fly HTTP calls cannot get a "mock nothing" test in CI.
- **Yellow (benefits).** Once ADR-0006 is merged, C1 needs no Rust
  change, and the whole local
  console (kill, freeze, takeover) works inside the box. Rewire already
  runs over iroh. ShipFence works on S3. The plugin is quiet by default.
  PostgreSQL 16 is already a build need (F24).
- **Green (ideas).** Kill from outside. The DO placement is a finding in
  itself. Suspend is a freeze the Fly dashboard shows.
- **Blue (process).** C0, entry gate E0 (ADR-0006 on main, or the
  fallback), C1, C2, then cloud spikes and gate G1, then C3
  to C6. Each step: spec, proof (only when a model changes), failing test,
  code, refactor. A step is done when `./verify.sh` output does not change
  and its cloud checks pass in one opt-in run.

## 5. Decisions

1. The cloud is an opt-in profile (ADR-0007). `tools/basin.sh` and the
   local default do not change.
2. First shape: one Fly Machine runs the whole basin, unchanged.
3. The edge is the generated bundle on a Cloudflare zone, apex as
   `--base-domain`, with seven explicit Custom Domains (`alder.<zone>`
   ... `fen.<zone>`, `me.<zone>`). No `*.<zone>/*` route: it would take
   every other proxied host of the zone. A zone is a precondition for the
   per-station scenes.
4. `ORIGIN_URL` is `https://<prefix>-confluence.fly.dev`. The publish
   URL is the `workers.dev` host of `<prefix>-edge`. No proxied same-zone
   origin hostname.
5. The console stays loopback only.
6. R15 is reported as measured. A Watershed probe is supporting evidence.
7. Stations on their own Machines need the `ProcessBackend` seam and the
   `cloud` feature. Freeze is suspend. Kill is stop with SIGKILL.
8. Takeover across Machines is a model change with its own ADR. It comes
   last and only after the gate. Kill and takeover never resume a frozen
   (suspended) owner.
9. No fake Machines API server. Fly HTTP calls get pure unit tests for the
   requests they build, a PITCH waiver, and the opt-in cloud stage.
10. Cloud checks never run in `verify.sh` or on pull requests.
11. A confluence stop, restart or deploy keeps the basin Machines. Only
    `tools/cloud.sh down` and the sweeper stop or destroy them.
12. Each station Machine has a volume from C4 (section 12).
13. Every Fly app and Worker name comes from one prefix.

## 6. Goals and no-goals

Goals:

- G-1. `https://alder.<zone>/s/alder` serves the station page from a real
  Worker and a real SQLite DO.
- G-2. With the origin stopped, station pages still answer 200. Writes do
  not.
- G-3. A reader signs in on `https://me.<zone>/me/session`. Then
  `/me/stations` answers from the edge.
- G-4. The basin runs on Fly: first in one Machine (C1), then one Machine
  per member (C4).
- G-5. Kill, freeze, thaw and restart work on Machines. Takeover works if
  gate G1 passes (C5).
- G-6. R15 is measured over real distance and reported as it is.
- G-7. The local default contacts no third-party host (R14).
- G-8. One command up, one command down. Nothing bills after `down`.

No-goals:

- A public console, or any new remote control path in this plan.
- Multi-region basins or a real region outage.
- Relays or n0 DNS. Relay stays `disabled`, lookup stays `static`.
- PITCH row changes from a cloud run alone.
- Cloud checks on pull requests.
- Cache purge. Default caching does not cache HTML
  (https://developers.cloudflare.com/workers/reference/how-the-cache-works/).

## 7. The show

Each scene is a cloud drill check that runs the same code. The demo is
the test. `tools/cloud.sh show <scene>` runs one and prints the times.

| Scene | The viewer does | The viewer sees | Step | Check |
|---|---|---|---|---|
| Edge page | Opens `https://alder.<zone>/s/alder` | The station page from Cloudflare. Same body as `https://<prefix>-confluence.fly.dev/s/alder`. | C1 | `cloud.worker_serves_the_station_page` |
| Sign in | Signs in on `me.<zone>` | `/me/stations` from the edge. | C1 | `cloud.reader_page_reads_the_published_session` |
| Forged publish | Sends a wrong HMAC, then a stale stamp | 401 both times. Nothing changes. | C1 | `cloud.publish_is_refused_with_a_wrong_hmac_or_a_stale_timestamp` |
| Lights out | `fly machine stop` on the origin | Station pages stay 200. A note POST does not get 200. | C1 | `cloud.page_outlives_the_stopped_origin` |
| One object each | With the origin still stopped, opens `https://alder.<zone>/s/birch` | 200 with no Birch body: `birch` is not in the `alder` object, and no origin can fill it in. `https://alder.<zone>/s/alder` still shows Alder. | C1 | `cloud.one_object_per_station_by_subdomain` |
| Far race | `tools/cloud.sh race` | Median TTFB edge vs origin from a far region, zero divergences, the regions. | C2 | `cloud.ttfb_far_probe` |
| Eight Machines | `tools/cloud.sh up` | The Fly dashboard shows 6 stations, a standby, a confluence. | C4 | `cloud.every_member_sees_eight` |
| Pull the plug | `fly machine stop <alder> --signal SIGKILL` from a terminal | The console marks alder Dry. It did not cause the stop. | C4 | `cloud.kill_from_outside_marks_dry` |
| Freeze | Clicks freeze | Fly state `suspended`. Thaw resumes. | C4 | `cloud.freeze_suspends_and_thaw_resumes` |
| Stranger | Clicks stranger | Its dial fails. Members stay at eight. | C4 | `cloud.stranger_is_refused` |
| Takeover | Clicks takeover, then giveback | A stopwatch: lease expiry, standby update, restore from Tigris, join, rewire. No covered reading lost. | C5 | `cloud.takeover_keeps_every_covered_reading` |

In C1 to C3, the console scenes of the local acts (kill, freeze,
takeover) already work inside the box. The operator runs the drill's
console requests with `fly ssh console -C`. From C3 this needs loopback
in the lock's `allow` list (F27, C3).

"One object each" runs after "Lights out". While the origin is up, a
fall-through serves the same page as a hit, so the check cannot tell
them apart. It matches the local act4do check
(`act4_estuary.py:539-558`): `other` is 200 with no Birch body while the
origin is down, and `page` is 200 with the Alder body, `"@type":"Place"`
and `vary: Accept`. The local check also reads the store through the
Node-only `/__drill/objects` route. The real Worker has no such route, so
the cloud check judges by behaviour only. If the user accepts ADR-0008, a
token-guarded drill read route (removed at teardown) adds the store
read. The local `bare` case (`<base>/s/alder` gives 502) has no cloud
twin: the apex has no Custom Domain, so the Worker never sees it. If the
origin cannot be stopped in the run, the check SKIPs with that reason.

## 8. Architecture

### 8.1 C1 to C3: one Machine, one Worker

```mermaid
flowchart LR
  reader["reader"] -->|"https://alder.ZONE/s/alder"| worker
  subgraph cf["Cloudflare zone, 7 Custom Domains: alder..fen, me"]
    worker["generated worker.mjs + capsule"]
    dos[("DO per shard: alder..fen, me")]
    worker --> dos
  end
  subgraph fly["Fly app PREFIX-confluence, one Machine, volume /srv/watershed"]
    proxy["Fly Proxy :443"] --> confl["confluence 0.0.0.0:3000"]
    confl -->|"spawn, SIGSTOP, kill (unchanged)"| basin["6 stations + standby<br/>Unix sockets, iroh on 127.0.0.1"]
  end
  worker -->|"fall-through, ORIGIN_URL=https://PREFIX-confluence.fly.dev"| proxy
  confl -->|"signed publish to PREFIX-edge.ACCT.workers.dev"| worker
  operator["operator"] -.->|"fly ssh console -C curl 127.0.0.1"| confl
```

### 8.2 C4 to C5: one Machine per member

```mermaid
flowchart LR
  worker["Worker + DOs"] -->|fall-through| confl
  subgraph org["Fly org, one region, 6PN"]
    subgraph appc["app PREFIX-confluence"]
      confl["confluence + FlyBackend (feature cloud)"]
    end
    subgraph appb["app PREFIX-basin, no public IP"]
      st["6 station Machines, one volume each"]
      sb["standby Machine"]
    end
    api["Machines API _api.internal:4280"]
    pg[("C5: Postgres leases")]
    tg[("C5: Tigris replicas")]
    confl --> api --> appb
    confl <-->|"iroh over 6PN [fdaa::]:7947"| st
    st <--> sb
    st -.-> pg & tg
    sb -.-> pg & tg
  end
  confl -->|signed publish| worker
```

Two apps: the supervisor's deploy token is scoped to `<prefix>-basin`,
so it cannot destroy the confluence. `fly deploy` of the confluence does
not touch the unmanaged basin Machines. This layout is derived from the
docs, not tested (UNVERIFIED, spike S2).

## 9. Steps

"Local" means `./verify.sh` with no network. "Cloud" means one opt-in run
of `python3 -m tools.drill --stage cloud`.

### E0: entry gate (ADR-0006 on main)

C0 may start before E0. C0 cannot exit and C1 cannot start until one of
these is true:

- **Gate met.** ADR-0006 is merged to main and CI is green. The merged
  files to cite: `docs/adr/0006-edge-publish-through-the-cloudflare-plugin.md`,
  `crates/watershed-confluence/src/main.rs` (reads
  `AUTUMN_EDGE_PUBLISH_URL` and `AUTUMN_EDGE_PUBLISH_SECRET` through
  `EdgePublisher::from_env`, host checked against `WATERSHED_EDGE_HOSTS`),
  `src/edge/target.rs`, `src/edge/sessions.rs`, `tests/edge_start.rs`,
  and the removal of `src/edge/publish.rs` and `src/edge/session.rs`.
  Record the merge commit in `docs/cloud/spikes/E0.md`.
- **Fallback.** Main is as today. After every boot of the box,
  `tools/cloud.sh target` runs `fly ssh console -C
  /srv/watershed/bin/set-target`. That script is in the image. It reads
  the admin token from `edge-seed.json` and the secret from the Fly
  secret env var, and sends `POST http://127.0.0.1:3000/api/edge/target`
  with the body on stdin (`curl --data-binary @-`), so no secret is in
  the operator's argv. A restart of the box loses the target until the
  script runs again. A session made before the target is set is not
  published. Each cloud check records `target=fallback` in its detail.
  `cloud.target_survives_a_restart` SKIPs with this reason. From C3, the
  fallback needs the loopback `allow` (F27).

Test first (fallback only): a `tools/tests` test that `set-target` reads
its secret from the environment and puts no secret in an argument.

### C0: opt-in skeleton and local measurements

- ADR-0007.
- Measure locally: confluence and station RSS (sizes the box), and view
  changes per tick (F10; decides Free or Paid).
- `tools/drill/cloud.py`: no network at import (`__main__.py:26-40`),
  `needs_basin=False`, SKIP with an R14 reason without
  `WATERSHED_CLOUD=1`, as `iroh.n0_relay_and_dns` does.
- `verify.sh` step 6: `--skip-stage cloud`.
- An HTTPS helper for the drill (`core.http` is plain HTTP/1.1 only).

Failing tests first (`tools/tests`): verify.sh passes `--skip-stage
cloud`. Each cloud check SKIPs without opt-in. Importing `cloud.py` opens
no socket.

Exit: `./verify.sh` output is the same as before. The R14 check passes
with `--require`. E0 is met, or the fallback is chosen and written in
`docs/cloud/spikes/E0.md`.

### C1: basin in a box, generated Worker (the first visible result)

No Rust change once E0 is met. With the E0 fallback, also no Rust change,
but the target is set after each boot.

- Names: `tools/cloud.sh` reads one prefix from `deploy/cloud.env`
  (`WATERSHED_CLOUD_PREFIX`, no default that a fork shares). Fly app
  names are global, because they form `<app>.fly.dev`. From the prefix
  it derives the app names `<prefix>-confluence` and `<prefix>-basin`,
  the Worker name `<prefix>-edge`, and from those the three host
  variables: `WATERSHED_EDGE_HOSTS=<prefix>-edge.<acct>.workers.dev`,
  `AUTUMN_EDGE_PUBLISH_URL=https://<prefix>-edge.<acct>.workers.dev`
  and the Worker's `ORIGIN_URL=https://<prefix>-confluence.fly.dev`.
  `fly.toml` and `wrangler.toml` are rendered from templates; no name is
  written by hand.
- `deploy/fly/Dockerfile`: release build of station and confluence
  without `canary`, in its own target directory (CLAUDE.md trap). `curl`
  in the image. `WORKDIR /srv/watershed` on a 1 GB volume, so
  `.watershed/` and `edge-seed.json` survive restarts.
  `/srv/watershed/bin/set-target` for the E0 fallback.
- `deploy/fly/fly.toml.template`: `AUTUMN_SERVER__HOST=0.0.0.0` (F14),
  `AUTUMN_SERVER__PORT=3000`, `WATERSHED_STATION_BIN`, the two derived
  host variables above, `AUTUMN_LOG__FORMAT=Json` (F-9).
  `kill_signal = "SIGTERM"` and `kill_timeout = 30` (F30: the default is
  SIGINT and 5 s; the stations have `SHUTDOWN_TIMEOUT_SECS=10`,
  `plan.rs:34`, and the confluence stops them one after the other in
  `stop_all`). `[http_service]` with `auto_stop_machines = "off"`,
  `auto_start_machines = false` (lights out must stay out). A TCP check,
  not an HTTP check (F15). `fly deploy --ha=false`.
- Secrets before the first deploy: `tools/cloud.sh up` makes the publish
  secret with `openssl rand -hex 32` into a shell variable and sends it
  on stdin only: `fly secrets import --stage` (F29; no restart, no argv)
  and `wrangler secret put EDGE_PUBLISH_SECRET` (stdin). Never `fly
  secrets set`: it takes the value in argv and restarts the box. A later
  rotation also uses `--stage`, then a planned `fly deploy`.
- After `fly deploy`: `fly machine update <id> -m watershed_run=<run> -m
  watershed_expires_at=<time> --yes` tags the box (F32: `fly deploy`
  has no metadata flag). Whether a later deploy keeps the tags is
  UNVERIFIED (S2), so the sweeper also matches app names (C6).
- `deploy/cloudflare/wrangler.toml.template`: as generated (F2), plus
  `name = "<prefix>-edge"`, `workers_dev = true`, seven `[[routes]]`
  with `custom_domain = true`: `alder.<zone>`, `birch.<zone>`,
  `cedar.<zone>`, `dunlin.<zone>`, `elm.<zone>`, `fen.<zone>`,
  `me.<zone>` (the slugs come from `River::watershed()`; a unit test
  checks the list against it). No `*.<zone>/*` route: it would send every
  other proxied host of the zone (`www`, `api`, ...) to the Worker.
  Cloudflare creates the DNS records and certificates of a Custom Domain
  (https://developers.cloudflare.com/workers/configuration/routing/custom-domains/).
  `[vars] ORIGIN_URL` (derived), `[observability] enabled = true`.
  `tools/cloud.sh` writes it into the bundle directory before it bundles,
  so the bundle keeps it (F1).
- DNS: the user makes no record. The seven hostnames must have no record
  of their own before `up`; what Cloudflare does on a clash is UNVERIFIED,
  so `up` lists them first and stops on a clash. Deleting a Custom Domain
  keeps its Advanced Certificate (same URL), so `down` deletes it too
  (section 15).
- `tools/cloud.sh up|down|status|show|race|target`. It refuses to run
  without `WATERSHED_CLOUD=1`. `up`: secrets (above), `fly deploy`, tag,
  `autumn edge bundle --target cloudflare --store durable-object
  --identity session --shard subdomain --base-domain <zone>`, `wrangler
  deploy`. With the E0 fallback, `up` ends with `target`.
- README: "Cloud profile (opt-in)", with every host it contacts.

Drill inputs, never in argv and never in a check detail:

- The publish secret: the env var `WATERSHED_CLOUD_PUBLISH_SECRET`, set
  by `tools/cloud.sh` for the drill process, or a secret of the GitHub
  environment in C6. CI masks it with `::add-mask::` before any step logs.
  The drill needs it to sign the accepted ±290 s publishes.
- The reader password: read once from `edge-seed.json` over the stdout of
  `fly ssh console -C 'cat /srv/watershed/.watershed/edge-seed.json'`
  into the drill's memory. CI masks it the same way.
- The accepted boundary publishes (±290 s) and the good publish of the
  forged-publish scene write only to the scratch shard `drill`, as the
  local act4do check does (`act4_estuary.py:525-527`). No station or `me`
  key changes.

Exit (the user sees these): the first five scenes of section 7, plus
`fly ssh console -C 'curl -s http://127.0.0.1:3000/api/basin'` shows eight
members, and `https://<prefix>-confluence.fly.dev/api/basin` gets 403
(`cloud.control_routes_refuse_the_internet`). With E0 met,
`cloud.target_survives_a_restart`: after `fly machine restart`, a new
station view reaches the Worker with no operator step.

Notes:

- Lights out: Fly Proxy answers for a stopped Machine. The check asserts
  "not 200" on writes, not the JS host's plain 502 (F12). It records the
  real status.
- Skew: the forged-publish check also sends ±290 s (accepted, shard
  `drill`) and ±310 s (refused).
- Quota: at the worst case (F10), Free's 100k rows written/day last about
  2.3 hours. Past the quota, Free fails reads too, not only publishes
  (F34), so the edge pages go down. C0's measurement decides Free or Paid.
  Watch CPU time per request in Workers Logs; the 10 ms Free limit may
  trip (UNVERIFIED).
- Redeploy: `cloud.redeploy_loses_no_covered_reading`: note the covered
  readings, `fly deploy` the same image, then every covered reading is
  still there.

Unit tests first: `cloud.sh` refuses without opt-in. The README cloud
command is what the cloud stage runs (as `test_drill.py:564-576` does for
R1). No check detail holds a secret. One prefix feeds
`WATERSHED_EDGE_HOSTS`, `AUTUMN_EDGE_PUBLISH_URL` and `ORIGIN_URL` (render
the templates for two prefixes and compare). The commands `cloud.sh`
builds put no secret in argv. The seven Custom Domains match the river.

### C2: R15 over real distance, lane evidence

- C2 runs before C3, while the origin is not locked. A probe Machine in
  a far region (`fly machine run --rm --region syd`, origin in `iad`)
  runs both the stock `autumn edge ttfb` and a Watershed probe
  (`tools/cloud/probe.py`). `--rm` removes it only when it exits, so the
  check owns its cleanup: it gives the probe a deadline, and in a
  `finally` runs `fly machine destroy --force <id>` if the Machine still
  exists. A hung probe would bill and count against the 9-Machine cap. The probe pairs requests as the stock
  tool does. Its volatile list adds `cf-ray`, `cf-cache-status`,
  `server`, `via`, `fly-request-id`, `nel`, `report-to`, `alt-svc`. The
  list comes from a measured response, because the Fly response headers
  are UNVERIFIED.
- Turn off zone features that rewrite HTML (Email Obfuscation, Rocket
  Loader). UNVERIFIED which are on by default.
- FINDINGS entries: "`autumn edge ttfb` cannot pass behind Cloudflare"
  with captured headers, and the measured R15 number with the regions and
  the DO placement (F9). An upstream issue draft for `--ignore-header`.
- Lane evidence by behaviour: lights out. The generated Worker logs no
  lane (F11). A Watershed entry with `onLane` logs and a lane header is
  ADR-0008, only if the user accepts it (section 17, Q4). A drift test
  then compares it with each new `worker.mjs`.

Checks: `cloud.ttfb_stock_tool` records the exit and output.
`cloud.ttfb_far_probe` needs zero divergences and records the median
reduction. A miss of 50 % is a FINDINGS entry, not a hidden pass.

After C3: both TTFB checks SKIP, with the reason "origin locked", unless
S3 recorded a stable egress address for the probe Machine (a Fly static
egress address is UNVERIFIED). The C2 numbers stay the R15 record. The
probe gets no `allow` entry by guess: a shared Fly egress address could
also admit other Fly tenants.

Tests first: probe compare and volatile list against fixed header sets.
The cleanup path: a probe that passes its deadline is destroyed (unit
test with a fake clock and a recorded command list; no Fly call).

Exit: both probes ran from the far region. `cloud.ttfb_far_probe` has
zero divergences. The FINDINGS entries (stock tool, measured R15 number
with regions and DO placement) are written, whether or not 50 % is met.
No probe Machine is left (`fly machine list` shows none).

### G1: cloud spikes and the gate

Spike code lives in `spikes/<id>/`, outside the workspace. Results go to
`docs/cloud/spikes/<id>.md`. A difference from the docs or the changelog
gets a FINDINGS entry. Each spike has a timebox. No result at the timebox
counts as a fail. Each cloud spike needs the user's approval and ends
with a teardown.

| Spike | Question | Exit criteria | Timebox |
|---|---|---|---|
| S1 iroh on 6PN | Does an Autumn iroh cluster form and hold across two apps? | 4 of 4 members within 10 s. 100 of 100 wire calls. Stranger refused. No false suspicion in 30 min at `SUSPICION_TIMEOUT_MS=1500`. Recorded: `private_ip` present at `skip_launch`; rejoin time after a re-create with a new address (expect F21's 20-30 s); source address that `fly proxy` gives. | 1 day |
| S2 Machines API | Can each backend method run with a deploy token for one app? | Token can create, update, start, stop, suspend, delete in its app and nothing else. SIGKILL plus `restart.policy=no` stays stopped 60 s. Suspend/start p95 recorded. Disk blank after stop/start (F19). An update restarts with the new env. Ten fast clicks give 429; backoff recovers. Basin app can pull the confluence image, or not. Recorded: whether `POST /stop {signal: SIGKILL}` and `DELETE ?force=true` on a suspended Machine resume the guest first (a probe in the guest writes a mark on resume, F31); whether a volume survives stop/start and a Machine takes more than one volume (F35); whether `fly deploy` keeps custom metadata (F32); whether a deploy token can create an app (expect no); whether an empty app with no Machine, no volume and no dedicated IPv4 bills anything; that `kill_timeout = 30` gives SIGTERM 30 s. | 2 days |
| S3 origin peer | What do the TCP peer and XFF look like for a Worker request on Fly? | Peer and XFF recorded for direct, Worker, `fly proxy` and in-Machine loopback paths. 100 of 100 Worker requests resolve inside the Cloudflare ranges. A forged XFF from outside gets 403 with the lock on. A loopback request resolves to 127.0.0.1 or ::1, and no outside path resolves to loopback. Recorded: the egress address of a probe Machine over 10 runs. Recorded: whether a Transform Rule reaches a fetch to `*.fly.dev`; whether `Cf-Ray` matches. | 1 day |
| S4 leases, local | Does `PgSlotOwnership` give takeover with no shared disk? | Local PostgreSQL 16, two stations on separate disks. 10 of 10 takeovers lose no covered reading. Takeover within lease + lease/3 + restore. Recorded: which pool `state.pool()` holds in a dual-feature build. | 2 days |
| S5 Tigris | Does replication to Tigris work for the fence? | `force_path_style` needed or not. 100 of 100 `epochs/` LISTs see a marker just PUT. Recorded: PUT and LIST per ship, and whether idle ticks ship. | 0.5 day |

Gate:

| Result | Go | No-go |
|---|---|---|
| S1 | Cluster holds, stranger refused | Stop at C3. The basin stays in the box. FINDINGS. |
| S2 | All methods map | Waive what does not map. Freeze is suspend only. |
| S3 | Lock works, spoof refused | Secret header lock only (needs ADR-0008). FINDINGS. |
| S4 + S5 | Zero lost readings | No C5. Cloud takeover check SKIPs with the reason. |

### C3: lock the origin (after S3)

ADR-0007 allows this Rust change before C4, behind a profile setting.

- `CloudflarePlugin::new()` with `peer_source(Resolved)`,
  `[security.trusted_proxies]` set to the measured Fly range (the
  172.16.0.0/16 range is from a community post only, UNVERIFIED), and
  `lock_origin(true)`.
- `allow(127.0.0.0/8)` and `allow(::1/128)`. Without them the lock
  answers 403 to a direct loopback request (F27): the operator path
  (`fly ssh console -C curl 127.0.0.1:3000/api/...`), the drill's console
  requests in the Machine, the C1 exit check of `/api/basin` and the E0
  fallback would all break. `local_only` still guards the control routes
  behind the lock. S3 confirms that no outside path resolves to loopback.
- No `allow` entry for the R15 probe (C2 runs first).
- The plugin setup runs only with a profile setting (default off).
  `refresh_ranges` and purge stay off.
- A shared secret header needs the Watershed entry (ADR-0008): a
  Transform Rule probably does not reach a fetch to `*.fly.dev`
  (UNVERIFIED).

Checks: `cloud.direct_origin_is_refused`,
`cloud.spoofed_forwarded_for_is_refused`,
`cloud.worker_fallthrough_passes_the_lock`,
`cloud.loopback_console_passes_the_lock` (`fly ssh console -C 'curl -s -o
/dev/null -w %{http_code} http://127.0.0.1:3000/api/basin'` gives 200
with the lock on).

Rust tests first: the default profile installs no lock and no refresh
task. With the lock on, a request from 127.0.0.1 and from ::1 with no
forwarded header reaches `/api/basin` (200), and a request from a
non-Cloudflare, non-loopback peer gets 403.

Exit: the four checks above pass in one cloud run, and the C1 exit
checks still pass with the lock on.

### C4: one Machine per member (no takeover yet)

- Refactor first, no behaviour change: the `Child` table moves into
  `LocalBackend` behind `ProcessBackend` (section 10). `Member` gets
  `addr: SocketAddr` in place of `LOOPBACK` plus a port
  (`plan.rs:17,401-411`). All drill checks pass unchanged.
- `FlyBackend` behind cargo feature `cloud`, used only with
  `WATERSHED_PROFILE=cloud`. It calls `http://_api.internal:4280` with a
  deploy token for `<prefix>-basin`.
- Station entrypoint: `AUTUMN_IROH__BIND_ADDR=[${FLY_PRIVATE_IP}]:7947`
  and the same advertise address at each boot.
- One rule for the basin's life: a confluence SIGTERM, restart or deploy
  keeps the basin Machines. On shutdown, `FlyBackend` sends no stop
  (`stop_all` is local only, section 10). On start, the confluence adopts
  the started Machines of the run (by `watershed_run` metadata) and
  creates only the missing ones. Only `tools/cloud.sh down` (explicit)
  and the sweeper (after `watershed_expires_at`) stop or destroy basin
  Machines. `watershed_expires_at` is set at `up` to the job timeout plus
  a margin; `tools/cloud.sh extend` moves it for a long demo. No parent
  pid exists on Fly, so a crashed confluence leaves the basin running
  until `down` or the sweeper.
- Storage: each station Machine gets a 1 GB volume at
  `/srv/station` for its fleet data, hydro root and local replica path.
  A kill and a restart keep the data, so `RESTORE_MISSING` and R3 ("the
  total never decreases") hold as they do locally. The standby gets no
  volume in C4 (takeover is off). `wipe` destroys the station's volume,
  creates a new one, points the Machine at it and starts it. The local
  replica is on the same volume, so a wipe loses the replica too: the
  wipe-then-restore checks SKIP in C4 with that reason (R7 not claimed)
  and come back in C5 with Tigris. One volume per Machine is UNVERIFIED
  (S2). A volume pins the Machine to one host, so "start failed" (no host
  capacity) is more likely (model check below).
- Reap cadence: `console::poll_once` calls `reap_exited` every 500 ms
  (`console.rs:26,85`). `FlyBackend` lists Machines at most once every
  2 s and caches the list; `reap_exited` reads the cache. List and every
  other action stay at or under 1 req/s per action (F28). Address reads
  use Get Machine (5 req/s).
- Takeover and giveback refuse in the cloud profile with a clear message.
- `count_refusals` reads no log in the cloud. PITCH waiver for the cloud
  profile. The stranger check uses the failed dial.
- Console additions, each with a test: Machine badges (region, short id,
  state) and an event line for an exit the console did not cause.

Model check: a suspended Machine fits `Frozen` ("alive, does not
report"). A "start failed" outcome (no host capacity) is a new state. If
it is needed, spec it in `crates/basin/src/lifecycle.rs` and `verus/src/`
first.

Tests first: pure unit tests for the Machine config built from the plan
(`restart.policy=no`, no `WATERSHED_PARENT_PID`, key `files` mode 0o600,
a volume mount for each station and none for the standby), the state
mapping, and backoff to a deadline. Deadlines allow F21's 20-30 s rejoin.
More unit tests (no Fly call, a recorded request list and a fake clock):

- Shutdown of `FlyBackend` builds no stop or delete request.
- Adoption: given a list with four started Machines of the run, start
  creates only the missing three and updates none of the four.
- Rate: 60 s of 500 ms console polls give at most 30 list requests, and
  no action goes over 1 req/s.
- `wipe` builds destroy-volume, create-volume, update, start, in order.

Cloud checks for C4, beside the scenes of section 7:
`cloud.confluence_restart_keeps_the_basin` (restart the confluence
Machine; the seven basin Machines keep their ids and stay `started`;
members return to eight), `cloud.down_leaves_no_basin_machine`, and
`cloud.restart_keeps_the_station_total` (kill then restart alder; its
total does not decrease).

Exit: the C4 scenes of section 7 and the three checks above.

### C5: takeover across Machines (model change, after the gate)

- ADR-0009: shared lease store. Default: autumn-web `postgres` under the
  `cloud` feature, `PgSlotOwnership` installed through
  `AppBuilder::fleet_ownership_store` (a dual-feature build picks SQLite
  otherwise). Postgres: a 256 MB Machine in `<prefix>-basin` (teardown
  removes it) or MPG Developer at $4/month (https://docs.fly.io/mpg).
- Postgres credentials: today `fleet_vars` puts `AUTUMN_DATABASE__URL`
  in each member's env (`plan.rs:287`). In the cloud, env becomes Machine
  config, which any holder of a basin token can read. So the cloud plan
  puts only the host, port, user and database name in env. The password
  is a Fly app secret of `<prefix>-basin` (or a per-Machine `files`
  entry, mode 0o600), and the station entrypoint builds
  `AUTUMN_DATABASE__URL` at boot.
- Proof: Verus model V-4 in `verus/src/` and a mirror in `crates/basin`:
  one owner per slot while clock skew plus the longest request is under
  lease/3. V-4 states two assumptions. (a) Kill and takeover never resume
  a frozen (suspended) old owner (section 10, S2). (b) A resumed old
  owner whose clock lags (F31: "a few seconds until NTP syncs") can serve
  reads and accept writes under a lease it thinks it holds, for a bounded
  window of at most the lag. V-4 models that window; it does not claim
  one owner inside it. V-1 (`verus/src/coverage.rs`) models only the
  coverage of a commit by one replicator's epoch. It does not model slot
  ownership and does not cover this window. The replica fence blocks only
  the old owner's replica PUTs.
- Check `cloud.resumed_old_owner_fails_its_first_write` (only if S2 finds
  a path that resumes it): the old owner's first write after resume
  fails, and it serves no reading newer than the new owner's first.
- Real-process test with local PostgreSQL 16 (F24) first.
- Replicas: `[replication.s3]` on a single-region Tigris bucket, no
  `PATH` key (F23), RPO 30 s. Lease 15 s in the cloud, 3 s local.
- Takeover: kill the station without a resume (section 10), update the
  standby with `successor_env` (an update restarts it), start, rewire
  over iroh. The standby has no
  volume: a blank disk plus `RESTORE_MISSING=true` is the restore.
- Console: the takeover stopwatch with named phases.

Tests first: a unit test that the cloud `env_for` holds no credential
(no password, no `AUTUMN_DATABASE__URL` with a password, no S3 secret
key), for every member.

Exit: `cloud.takeover_keeps_every_covered_reading` (three runs) and
`cloud.giveback_restores` pass. V-4 passes in CI.

### C6: CI dispatch, sweeper, docs

- `.github/workflows/cloud.yml`: `workflow_dispatch` only, environment
  `cloud` with a required reviewer and deployments from main,
  `if: github.repository == 'madmax983/watershed'`,
  `permissions: contents: read`, a concurrency group, `timeout-minutes`.
  Never `pull_request_target`.
- `--require` for every cloud check. `if: always()` teardown that first
  saves `fly logs --no-tail --json` and the Workers log.
- Each check that creates a remote resource (a probe Machine, a scratch
  key) or a local process (`wrangler tail`, `fly proxy`) destroys or
  kills it in a `finally` or `atexit` handler, as CLAUDE.md asks of a
  process a test starts. `tools/cloud.sh down` and the `if: always()`
  step are the second line, not the first. A unit test runs the cleanup
  path with a check that raises.
- Secret scan, in the cloud stage, before upload: the stage scans every
  artifact (results JSON, `fly logs`, tail output) for the run's real
  secret values (publish secret, reader password, admin token, cluster
  secret, supervisor token, Tigris keys, Postgres password) and fails the
  run on a match. The saved tail output keeps only time, status, path,
  host and outcome; it drops request and response headers (whether
  `wrangler tail` redacts cookies or `x-autumn-edge-signature` is
  UNVERIFIED). A `tools/tests` unit test covers the scanner and the
  header drop with planted values; the real values exist only in the
  stage.
- Sweeper: `.github/workflows/cloud-sweep.yml`, scheduled. It uses its
  own environment `cloud-sweep` with no required reviewer (F33: a job
  that references a protected environment waits for approval, so a
  scheduled sweep would never run unattended). Its token can only list
  and destroy Machines and volumes in the two apps (UNVERIFIED which
  Fly token type is that narrow; S2). It destroys Machines and volumes
  whose `watershed_expires_at` has passed, and every Machine and volume
  in `<prefix>-confluence` and `<prefix>-basin` older than the sweeper
  age, tagged or not (F32: the box may lose its tags on deploy).
- PITCH: "Supporting checks" for rows 33 and 34. A new ADR may supersede
  ADR-0004's "A Workers deploy is not tested", if the user agrees.

`cloud.teardown_leaves_nothing` lists each resource and expects it gone:

- Fly: no Machine and no volume in `<prefix>-confluence` and
  `<prefix>-basin`; no probe Machine; no Postgres Machine (C5); no Tigris
  bucket of the run (C5); no dedicated IP. The two empty apps stay
  (section 15).
- Cloudflare: no Worker `<prefix>-edge`; no DO data (the DO class is
  removed by a deleting migration before `wrangler delete`); none of the
  seven Custom Domains; no Advanced Certificate for the seven hosts; no
  DNS record for the seven hosts; no Worker secret.
- Local: no `wrangler tail` or `fly proxy` process of the run.

Exit: one green dispatch run. `cloud.teardown_leaves_nothing` passes. One
unattended sweeper run passes.

## 10. The ProcessBackend seam (C4)

`Supervisor` keeps `ops`, `serving`, `successor_env` and rewire. Only
process control moves.

| Method | LocalBackend (today) | FlyBackend |
|---|---|---|
| `start(name, env)`, idempotent | spawn with log file, cwd, `WATERSHED_PARENT_PID`, `kill_on_drop` | Create once (`skip_launch`, `restart.policy=no`, metadata tags), or update the full config, then start. Wait `started`. |
| `kill` | `start_kill`, wait (no SIGCONT) | Never starts a suspended Machine. `POST /stop {signal: SIGKILL}`, or `DELETE ?force=true` if S2 finds that stop resumes a suspended guest first. Wait `stopped` or gone. If both resume it, a kill or takeover of a frozen station refuses in the cloud, with a FINDINGS entry. |
| `stop(deadline)` | SIGCONT, SIGTERM, wait, kill | Running: `POST /stop {signal: SIGTERM, timeout}`. Suspended: same as `kill`; never start it first. |
| `freeze` / `thaw` | SIGSTOP / SIGCONT, then rewire | `POST /suspend` / `POST /start`, then rewire |
| `is_running` | `try_wait == None` | state `started` or `suspended` |
| `reap_exited` | `try_wait` over the table | Read the cached list (refreshed at most every 2 s, F28). Report each `stopped` the supervisor did not cause, once. |
| `wipe` | `remove_dir_all` | Stop, destroy the volume, create a new one, update the mount, start (C4 storage) |
| `address` | `127.0.0.1:<port>` | `[private_ip]:7947` from `GET machine`, read before each env build and rewire |
| `describe` | `local`, pid | region, short id, state |
| `log` | the log file | None |
| `stop_all` (shutdown) | kill every child | Nothing: the basin outlives a confluence restart or deploy. `tools/cloud.sh down` and the sweeper stop it. |

`Exited { name, code: Option<i32>, reason }` replaces
`std::process::ExitStatus`. Every API call backs off to a deadline. Rate
limit: 1 request/s per action, burst 3; Get Machine 5 req/s, burst 10
(F28). The console polls every 500 ms, so the reap list is cached and
not fetched per poll.

## 11. Networking

- C1 to C3: inside the box, everything is local. Only the confluence port
  is public, on `0.0.0.0:3000`. Children do not get this bind (F16).
- Worker to origin: `https://<prefix>-confluence.fly.dev`. A same-zone
  origin is not used: same-zone subrequests take `CF-Connecting-IP`
  from `x-real-ip`, which the JS host drops
  (https://developers.cloudflare.com/fundamentals/reference/http-headers/).
- Origin to Worker: the `workers.dev` host (F3), listed in
  `WATERSHED_EDGE_HOSTS`.
- Readers: `<slug>.<zone>` and `me.<zone>`. Sign in on `me.<zone>` only,
  so the host-only `autumn.sid` cookie is where the edge reads it. A
  session made before the publish target is set is not published
  (ADR-0006).
- Console: `fly ssh console -C` to `127.0.0.1:3000`. From C3 this needs
  the loopback `allow` entries (F27). `fly proxy` probably gives a 6PN
  peer, so 403 (UNVERIFIED, S1).
- C4 onward: iroh on 6PN, port 7947, IP literals only (F20). Relay
  `disabled`, lookup `static`, `allowed_peers` lists every member (F-3).
  No public UDP, no dedicated IPv4. Stations keep their Unix socket inside
  the Machine. One region only.

## 12. Storage

| Step | Leases | Fleet data | Replica | Run dir and seed |
|---|---|---|---|---|
| C1-C3 | SQLite, unchanged | Machine disk | One local dir, unchanged | `/srv/watershed` volume |
| C4 | SQLite per Machine, takeover off | Station volume, 1 GB; kept on kill and restart; a wipe replaces it | Local path on the same station volume, R7 not claimed; lost on wipe | Confluence volume |
| C5 | Postgres | Station volume; standby blank disk, restored | Tigris, `[replication.s3]`, no `PATH` | Confluence volume |

DOs: one per station shard plus `me`, near the origin's PoP (F9).

## 13. Secrets

| Secret | Where | How |
|---|---|---|
| Edge publish secret | Worker secret `EDGE_PUBLISH_SECRET`, Fly secret `AUTUMN_EDGE_PUBLISH_SECRET`, drill env var `WATERSHED_CLOUD_PUBLISH_SECRET` | `openssl rand -hex 32` into a shell variable. On stdin only: `fly secrets import --stage` before the first deploy (no argv, no restart, F29) and `wrangler secret put`. Never `fly secrets set`. Masked in CI. Never echoed. |
| Reader password, admin token | `edge-seed.json` on the confluence volume | Made at first start. The drill reads it once over `fly ssh console -C` stdout, never argv. Masked in CI. Never in a check detail. |
| Cluster secret | Fly app secret in both apps | Not Machine config env, which a token holder can read. |
| iroh keys (C4) | Per-Machine `files` entry, mode 0o600 | Not app secrets, which reach every Machine. Fly's file mode is UNVERIFIED (S2). Do not set `allow_readable_secret_key`. |
| Supervisor token (C4) | Fly secret on `<prefix>-confluence` | `fly tokens create deploy -a <prefix>-basin --expiry <short>`. Its Machines API power is UNVERIFIED (S2). |
| Sweeper token (C6) | GitHub environment `cloud-sweep` | The narrowest token that can list and destroy Machines and volumes in the two apps (UNVERIFIED, S2). |
| Tigris keys (C5) | Fly secrets on `<prefix>-basin` | `fly storage create`. Shown once. Set with `fly secrets import --stage`. |
| Postgres password (C5) | Fly app secret on `<prefix>-basin` (or a per-Machine `files` entry, mode 0o600) | Not in Machine config env: the entrypoint builds `AUTUMN_DATABASE__URL` at boot from env parts plus the secret. Unit test: the cloud `env_for` holds no credential. |
| Operator and CI tokens | The user's shell (`fly auth login`, `wrangler login`), or the GitHub `cloud` environment | Never in chat. Never committed. |

## 14. R14: the local default stays third-party-free

- C0 to C2 add no Rust cloud code (E0 is ADR-0006's own change, not
  cloud code). The profile is `deploy/*` and `tools/cloud.sh`.
- C3 installs the lock only with a profile setting, default off (ADR-0007
  allows this before C4). Refresh and purge stay off; both call
  `api.cloudflare.com`. Rust test: the default installs no lock and no
  refresh task.
- From C4, Fly, Postgres and S3 code compile only with `cloud`, and run
  only with `WATERSHED_PROFILE=cloud`. A confluence with `FLY_API_TOKEN`
  but no profile stays local (unit test).
- The local plan emits no S3 keys, no publish URL, no non-loopback
  address (unit test on `env_for`).
- `verify.sh` skips the cloud stage. The strace check stays required.
- Hosts the profile contacts. Run time: `<prefix>-confluence.fly.dev`,
  the `workers.dev` host, the seven reader hosts (`alder.<zone>` ...
  `fen.<zone>`, `me.<zone>`), `_api.internal:4280`,
  `fly.storage.tigris.dev` / `t3.storage.dev`, Postgres on 6PN. Deploy
  time: `api.machines.dev`, `registry.fly.io`, `api.fly.io` (UNVERIFIED as
  the exact flyctl host), `api.cloudflare.com`.

## 15. Cost and teardown

| Item | Cost | Source |
|---|---|---|
| Box (C1-C3) | One Machine, size from C0. shared-cpu-1x 1 GB is $6.70/month always on; a larger size may be needed. | https://docs.fly.io/about/pricing |
| 8 Machines, shared-cpu-1x 512 MB (C4) | $29.52/month always on, about $0.041/hour | same |
| Volumes | $0.15/GB-month, billed when stopped. C1-C3: 1 GB. C4-C5: 7 GB (6 stations, confluence), about $1.05/month. | same |
| Postgres (C5) | 256 MB Machine about $2.19/month, or MPG $4/month | https://docs.fly.io/mpg |
| Tigris (C5) | Probably in the free tier at RPO 30 s (S5 decides) | https://www.tigrisdata.com/pricing/ |
| Workers + DOs | Free for a short demo; Paid $5/month for long runs. Worst case (F10, about 31M publishes/month, one Worker and one DO request each): Workers (31M - 10M) x $0.30/M = about $6.30, DO requests (31M - 1M) x $0.15/M = about $4.50, rows written inside the 50M included (if one row per publish, UNVERIFIED). So about $15.80/month on Paid at the worst case, before reader traffic. On Free, a run past the daily quota takes the edge pages down for readers too (F34). C0's measured view-change rate decides: Free only if a demo day stays well under 100k publishes and 100k rows; else Paid. | https://developers.cloudflare.com/workers/platform/pricing/ ; https://developers.cloudflare.com/durable-objects/platform/pricing/ |
| A three-hour demo | Cents on Fly, plus the Workers plan | derived |

Guards: `tools/cloud.sh` refuses more than 9 Machines. Smallest VM size.
`--ha=false`. Metadata `watershed_run` and `watershed_expires_at` on every
Machine (the box through `fly machine update -m` after deploy, F32). A
sweeper that also matches the two app names (C6). A Fly spend alert (it
only warns, F25).

`tools/cloud.sh down`, in this order, then list again and expect
nothing (the list of `cloud.teardown_leaves_nothing`, C6):

1. Save logs (tail output without headers, C6 scan).
2. Cloudflare: deploy a deleting migration for `AutumnEdgeStore` (removes
   the DO class and its data,
   https://developers.cloudflare.com/durable-objects/reference/durable-objects-migrations/),
   then `wrangler delete`. Delete the seven Custom Domains if any remain,
   then their Advanced Certificates (a deleted Custom Domain keeps its
   certificate,
   https://developers.cloudflare.com/workers/configuration/routing/custom-domains/),
   then any DNS record left for the seven hosts (whether deleting a Custom
   Domain deletes its record is UNVERIFIED).
3. Fly: destroy every Machine (`fly machine destroy --force`) and every
   volume (`fly volumes destroy`) in `<prefix>-confluence` and
   `<prefix>-basin`, the probe Machines, the Postgres Machine and the
   Tigris bucket (C5), and any dedicated IP.
4. Keep the two empty apps. The CI deploy tokens are scoped to them, and a
   deploy token cannot create an app again (UNVERIFIED, S2). An empty app
   with no Machine, volume or dedicated IPv4 should bill nothing
   (UNVERIFIED, S2). `tools/cloud.sh destroy-apps` (the user's login, not
   CI) removes the apps for good.

## 16. What the user must provide

1. A Cloudflare account and a zone; its apex is the base domain.
2. A Fly.io org with billing, and one region.
3. Tokens through a secure path only: `fly auth login`, `wrangler login`,
   a secure credential form in a cloud session, or GitHub environment
   secrets. Cloudflare: "Edit Cloudflare Workers" template plus zone
   Workers routes, DNS and SSL certificate permissions (teardown deletes
   the Custom Domain certificates; exact set UNVERIFIED). Fly: one deploy
   token per app with a short expiry; app creation once with the user's
   login.
4. A network allowlist for a sandboxed session: `api.machines.dev`,
   `api.fly.io`, `registry.fly.io`, `api.cloudflare.com`, the
   `workers.dev` host, `<prefix>-confluence.fly.dev`, each reader host
   (`alder.<zone>` ... `fen.<zone>`, `me.<zone>`), and in C5
   `fly.storage.tigris.dev`, `t3.storage.dev`. `fly ssh` and `fly proxy`
   may need WireGuard UDP or flyctl's WebSocket mode (UNVERIFIED).
5. A zone where the seven reader hosts (`alder` ... `fen`, `me`) have no
   DNS record of their own. Cloudflare creates the Custom Domain records.
   A dedicated zone is safest. No wildcard record and no wildcard route.
6. A name prefix (`WATERSHED_CLOUD_PREFIX`) for the Fly apps and the
   Worker. Fly app names are global.
7. Approval for each cloud spike and each run.

## 17. Risks and open questions

Risks:

| # | Risk | Mitigation |
|---|---|---|
| K1 | R15 misses 50 % from far away; DOs sit near the origin (F9). | Report it with a FINDINGS entry. A per-PoP cache over DO reads is a later, labelled experiment. |
| K2 | Stock `ttfb` exits 1 behind Cloudflare (F13). | Watershed probe, FINDINGS, upstream issue. |
| K3 | Origin lock answers 403 to all, or is spoofable. | S3 first. Spoof test. |
| K4 | Free quota or 10 ms CPU runs out. | C0 measures. Workers Paid, or a publish throttle (behaviour change with a test). |
| K5 | JS host memory budget (256 MiB) is above the 128 MB isolate limit. | Accept. FINDINGS if seen. |
| K6 | Suspend is not SIGSTOP: the Machine leaves 6PN, the clock lags on resume, it "thinks its connections are still live". | Label it in the console. Longer cloud lease. Deadlines allow F21. |
| K7 | 6PN address changes strand literal seeds. | Entrypoint sets addresses each boot. The supervisor reads `private_ip` before rewires. S1 measures rejoin. |
| K8 | Takeover is a model and feature change (pq-sys, a CI service). | Last, behind the gate, with ADR-0009 and V-4. |
| K9 | Fly HTTP calls cannot get a "mock nothing" test in CI. | Pure unit tests plus a PITCH waiver. A waiver is not a pass. |
| K10 | Secrets leak through details, logs, argv, artifacts or Machine config. | Secrets only in Fly or Worker secrets and `files`, set on stdin. The cloud stage scans every artifact for the run's real secret values before upload; tail output keeps no headers (C6). |
| K11 | Cost runs on after a failed teardown. | `down`, sweeper, cap, alert. |
| K12 | A default reads a cloud variable. | Feature and profile gates, unit tests, required strace check. |

Open questions for the user:

1. Do you have a Cloudflare zone? Without one, no per-station scenes.
2. Workers Paid ($5/month), or must a demo fit Free?
3. R15: is the honest number plus a Watershed probe acceptable? File the
   upstream `--ignore-header` issue?
4. Is a Watershed Worker entry (ADR-0008: `onLane` logs, lane header,
   origin secret header) acceptable, or must the Worker stay as
   generated?
5. Which Fly region for the basin, and which far region for the probe?
6. Freeze on Fly: suspend (visible) or `exec kill -STOP` (exact, needs a
   shell; UNVERIFIED under Fly's init)?
7. Leases: enable autumn-web `postgres`, or stop at C4 with no
   cross-Machine takeover?
8. Console: is `fly ssh console -C` enough, or do you want a browser
   console? That needs a door on 6PN, an ADR and a threat review.
9. Auto-takeover with no click in the cloud? That is a model change in
   `crates/basin`.
10. Do you want C6 (dispatch with stored tokens), or manual runs only?
11. Limits: maximum Machines (9), VM size, job timeout, sweeper age,
    spend alert.
