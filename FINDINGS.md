# Findings

Each finding is a place where Autumn 0.12.0 differs from its changelog, its
docs or the Watershed design. Each one has evidence: a source line, a test or
a drill check. Paths are relative to the crate source (`autumn-web-0.12.0/`,
`autumn-cli-0.12.0/`, and so on).

Kinds:

- **Bug**: Autumn does something unsafe or wrong.
- **Claim**: the changelog or a doc says more than the code does.
- **Design**: the Watershed design assumed something false. The design was
  changed.
- **Note**: a fact a user needs to know. It is not a defect.

Each Bug and Claim finding has an upstream issue draft in
[`docs/upstream/`](docs/upstream/). The index there maps each finding to its
draft and its issue. R12 asks for filed issues: 22 of the 24 drafts are filed
on the Autumn tracker (autumn-foundation/autumn#4064 to #4085). F-18 and F-21
became Notes, so their drafts are not filed.

## Summary

| # | Kind | Entry | Finding |
|---|---|---|---|
| F-1 | Claim | 49 | The catalogue check reports JSON-LD as an inline script. |
| F-2 | Claim | 17 | A refused iroh peer is not counted. |
| F-3 | Design | 16, 17 | `allowed_peers` replaces cluster admission. |
| F-4 | Bug | 20 | A restarted peer is unreachable for 20 to 30 s. |
| F-5 | Claim | 16 | TCP counts a push to an undialable address as sent. |
| F-6 | Design | 20 | A wire client base URL does not allow the peer. |
| F-7 | Design | 11 | No server mode without a listener. |
| F-8 | Design | 5, 6 | `Observation` is not in the schema.org vocabulary. |
| F-9 | Note | - | `AUTUMN_LOG__FORMAT` is case-sensitive. |
| F-10 | Note | 16 | The 0.11 NAT claim holds on TCP and is fixed on iroh. |
| F-11 | Claim | 10 | Ledger capture records no plan for app statements. |
| F-12 | Bug | 8 | MCP checks the sealed state only when the client sends one. |
| F-13 | Note | 8 | MCP state expiry can be tested only under `TestApp`. |
| F-14 | Bug | 55 | A misspelt `key_exchange` env value falls back to classical-capable TLS. |
| F-15 | Claim | 55 | `autumn doctor` does not check config values. |
| F-16 | Note | 62 | `#[model]` needs direct `diesel` and `diesel-async` dependencies. |
| F-17 | Note | 26 | Doctor warns about the UDP buffer for HTTP/3. |
| F-18 | Note | - | A `reqwest` client with no TLS feature panics in an Autumn app. |
| F-19 | Claim | 37 | The JavaScript host's 502 is plain text. |
| F-20 | Design | 33, 34 | The Rust edge node has no identity, publish or store. |
| F-21 | Note | 34 | The Rust publisher is in `autumn-plugin-cloudflare`, not in `autumn-web`. |
| F-22 | Note | 36 | `edge ttfb` diverges on CORS unless the node copies the header. |
| F-23 | Note | 35 | `autumn build` needs an origin binary in the edge crate. |
| F-24 | Note | 35 | `edge_routes!` needs module paths. |
| F-25 | Claim | 18 | No 0-RTT is sent, but 0-RTT is still accepted. |
| F-26 | Bug | 12, 13 | An invalid `AUTUMN_IROH__RELAY` is ignored with a stderr line only. |
| F-27 | Bug | 16 | An empty `AUTUMN_CLUSTER__SEED_PEERS` becomes one blank seed. |
| F-28 | Claim | 43 | Framework scripts need the `htmx` feature. |
| F-29 | Claim | 45 | `Fingerprinted` hashes only framework scripts in debug builds. |
| F-30 | Note | 44 | `TestApp` cannot mount the story gallery. |
| F-31 | Claim | 53 | `autumn dev --ui` builds the UI crate with no features. |
| F-32 | Note | 25 | iroh probes a route with a UDP connect that sends no data. |
| F-33 | Claim | 29 | Log and generation shipping ignore `tick_all`. |
| F-34 | Note | 29 | The dev shutdown budget skips `on_shutdown` hooks. |
| F-35 | Note | 28 | `ReplicaBound::new` and `AppState::clock_arc` are private. |
| F-36 | Note | 30 | The lake needs a tombstone source to load. |
| F-37 | Design | 56, 57 | No second fleet engine ships; `replica_key` has no env override. |
| F-38 | Bug | 58 | SQLite does not create the control database directory. |
| F-39 | Note | 58 | A takeover takes about 30 s with `lease_secs = 3`. |
| F-40 | Claim | 52 | SpaceSaving has no merge; a Reservoir merge is random. |
| F-41 | Design | 52 | Three of seven sketches cannot be serialized. |
| F-42 | Claim | 52 | A Reservoir reports no error bound and cannot be rebuilt. |
| F-43 | Claim | 52 | The MinHash standard error is two times too large at 0.5. |
| F-44 | Note | 52 | DdSketch drops negative values without a sign. |
| F-45 | Claim | 2 | In a debug build, errors are slow, so `--by-route` fails without `--errors`. |
| F-46 | Note | 2 | `canary verdict` writes its report to stderr. |
| F-47 | Bug | 41 | The rollback flag drains every replica in the directory. |
| F-48 | Note | 1, 3 | The access log target is `autumn::access`. |
| F-49 | Note | 1 | `slo replay` needs five minutes of timestamps. |
| F-50 | Design | 31 | `experiments srm` and `PgExperimentStore` need Postgres. |

## Details

### F-1. The catalogue check reports JSON-LD as an inline script
`check::catalogue` reports `<script type="application/ld+json">` as
`Problem::InlineScript`. JSON-LD is data, not script. Evidence: the pinned test
in `crates/watershed-ui/tests/catalogue.rs`. Watershed keeps JSON-LD out of the
catalogue fixtures and checks it on the pages.

### F-2. A refused iroh peer is not counted
With `[iroh] allowed_peers` set (`serve_app` needs it), a refusal is one
DEBUG line, "iroh: peer is not on the allow-list; closing" (`iroh.rs:627`).
The WARN line in `cluster/transport/iroh_transport.rs:564` runs only on the
derived filter path, and only for the first and every 100th refusal. There is
no metric. Watershed counts refusals from the logs (`act2.stranger_is_refused_and_counted`).

### F-3. `allowed_peers` replaces cluster admission
When `allowed_peers` is set, the cluster ALPN uses the allow list, not the
known-peer filter, and `note_refused` does not run
(`iroh_transport.rs:247-273`). A neighbour-only list, as the design had,
splits the cluster with no log. Every member lists every member (ADR-0001).
Tests: `iroh_cluster::admission::allowed_peers_replace_known_peer_admission`.

### F-4. A restarted peer is unreachable for 20 to 30 s
After a station restarts with the same key, callers keep a dead pooled iroh
connection. Calls fail for 20 to 30 s, then recover. `tests/basin.rs` waits
up to 90 s for a restarted station.

### F-5. TCP counts a push to an undialable address as sent
On the TCP transport, pushes to an advertise address that nothing can dial
go into `pushes_sent_total`. `pushes_unsendable_total` stays 0. Evidence is
in the source: `send_signed` returns true when it builds a frame
(`cluster/node.rs:539-551`), and the push loop counts each one as sent
(`:416-424`). `pushes_unsendable` grows only for a frame that cannot be
signed or framed (`:520-531`). The metric help says "handed to the cluster
transport", so no counter shows the loss. Check:
`crates/watershed-confluence/tests/nat_standin.rs`
`on_tcp_an_undialable_station_stays_alone` reads both counters on the TCP
stand-in: `pushes_sent_total` grows, `pushes_unsendable_total` stays 0, and
the hidden station still sees one member. F-10 shows the same view.

### F-6. A wire client base URL does not allow the peer
An `iroh://` base URL in `wire_client!` does not authorize the peer. The peer
must also be in `allowed_peers`. Check: `act2.call_to_unlisted_peer_fails`
(the `iroh://` client gate refuses a peer that the app does not list).

A named client is different: an `iroh://` URL in `[http.client.base_urls]`
names its peer, so the client gate lets the call through
(`http_client/client.rs` `names_iroh_peer`, `request.rs:703`). Check:
`crates/watershed-confluence/tests/named_client.rs`
`a_base_urls_alias_names_a_peer_that_allowed_peers_does_not_list`: the
alias reaches a peer that `allowed_peers` leaves out. The alias names the
peer by its endpoint id, so on that client an absolute `iroh://` URL to the
same id passes the gate too. A client with no alias and no `allowed_peers`
entry fails with "is not a peer this app named". In
the basin every member is also in `allowed_peers`, so
`act2.base_urls_client_over_iroh` (PITCH row 20) shows the named call over
iroh, not the gate effect.

### F-7. No server mode without a listener
Autumn always binds HTTP. `[server] unix_socket` replaces the TCP bind, so a
station's only HTTP listener is a Unix socket (ADR-0001).

### F-8. `Observation` is not in the schema.org vocabulary
`autumn generate scaffold ... --schema-org Observation` exits 1 with no "did
you mean" hint. `autumn schema-org audit --strict` passes an `Observation`
node with only a notice, so the node is never checked. Reading pages use
`Dataset`. Check: `act1.scaffold_schema_org_place_and_observation`.

### F-9. `AUTUMN_LOG__FORMAT` is case-sensitive
Only `Auto`, `Pretty` and `Json` are accepted. `json` is ignored.

### F-10. The 0.11 NAT claim holds on TCP and is fixed on iroh
On TCP, a station with an undialable advertise address stays at a
one-member view. On iroh, the same station joins. Test: `nat_standin.rs`.

### F-11. Ledger capture records no plan for app statements
`ledger_capture.rs:62` sets the workspace root to the cargo registry, so
`resolve_site` (`:406`) finds no app frame and `record()` returns early
(`:350`). The full-scan and sort findings are only in Autumn's own repo
scripts. Watershed runs `EXPLAIN QUERY PLAN` itself (`ridealong.ledger_eqp_gate`).

### F-12. MCP checks the sealed state only when the client sends one
`RetryInput::into_input` (`mcp.rs:2877-2891`) checks the seal only if
`requestState` is present. Input responses with no state go to the handler,
so a tool must require its sealed state. `calibrate_gauge` does. A URL
elicitation "accept" means only consent. The server checks the sign-off by a
hydrologist's desk key, which the MCP caller does not hold, and records who
signed off (`signed_off_by`). Tests:
`crates/watershed-gauge-reader/tests/gauge_reader/calibrate.rs`; check
`act7.who_may_call_and_sign_off`.

### F-13. MCP state expiry can be tested only under `TestApp`
Expiry uses `state.clock()` (`mcp.rs:2711`). `AppBuilder` has no clock hook,
so expiry is tested with `TestApp::with_clock`.

### F-14. A misspelt `key_exchange` env value falls back to classical-capable TLS
`AUTUMN_SERVER__TLS__KEY_EXCHANGE=post-quantum-only` (a hyphen, not an
underscore) prints "is not valid, ignoring" to stderr and keeps `hybrid`
(`config/env_overrides.rs:161-167`). The server then accepts classical
clients. The same typo in `autumn.toml` stops boot. Check:
`ridealong.finding_env_key_exchange_fails_open`.

### F-15. `autumn doctor` does not check config values
`doctor/local_checks.rs:40-92` checks TOML syntax and key names only. With
`key_exchange = "classical"`, doctor passes and the app exits 1. Check:
`ridealong.finding_doctor_passes_bad_key_exchange`.

### F-16. `#[model]` needs direct `diesel` and `diesel-async` dependencies
The macros expand to `::diesel` and `::diesel_async`. The app crate must
list both.

### F-17. Doctor warns about the UDP buffer for HTTP/3
HTTP/3 works. Alt-Svc is sent on TCP answers only. On this host, doctor
gives `http3 = warn` because `net.core.rmem_max` is 4194304, under 7500000.

### F-18. A `reqwest` client with no TLS feature panics in an Autumn app
autumn-web turns on reqwest `rustls-no-provider` (`Cargo.toml:1270-1278`).
A `reqwest` client of the app with no TLS feature then panics with "No
rustls crypto provider is configured"
(`reqwest-0.13.5/src/async_impl/client.rs:2500-2510`). A `reqwest` with its
default features does not panic. Autumn documents this
(`docs/migrations/0.10.0.md`, "An app that builds its own `reqwest` client
with no TLS feature"), so it is a Note, not a Bug, and gets no upstream
issue. Use `autumn_web::http::Client`. The plugin's `EdgePublisher` uses it,
and the publish tests in `crates/watershed-confluence/tests/edge_publish.rs`
and `edge_sync.rs` send through it.

### F-19. The JavaScript host's 502 is plain text
Entry 37 holds on the Rust node only (`autumn-edge/src/node.rs:476-528`). The
JavaScript host answers `bad gateway\n` for every client. Checks:
`act4.write_gets_the_styled_502`, `act4do.one_object_per_station_by_subdomain`.

### F-20. The Rust edge node has no identity, publish or store
`autumn edge serve` has no `--identity` option, no publish route and no
Durable Object store. Those exist only in the JavaScript host (ADR-0004).

### F-21. The Rust publisher is in `autumn-plugin-cloudflare`, not in `autumn-web`
Autumn ADR-0058 (decision 6) puts the publisher in `autumn-plugin-cloudflare`.
The guide (`docs/guide/edge.md`, the publish route) gives the signing recipe:
`v1=hex(HMAC-SHA256(ts + "." + body))`. In `autumn-web-0.12.0/` and
`autumn-edge-0.12.0/`, `x-autumn-edge-signature` occurs only in the
receiver, `autumn-edge-0.12.0/js/autumn-edge-host.mjs:1025` and `:1237`.
The plugin's `EdgePublisher` and `EdgeSessionStore` came for autumn-web 0.12
in plugin 0.4.0 (crates.io, 2026-12-17;
`autumn-plugin-cloudflare-0.4.0/src/publish.rs:174`). Watershed signed the
batch itself before ADR-0006 and uses the plugin now.
`crates/watershed-confluence/tests/edge_publish.rs` shows that the plugin's
wire format matches the JS host's recipe. This was a Claim; it is a Note
now, with no upstream issue.

### F-22. `edge ttfb` diverges on CORS unless the node copies the header
The node's start-up probe copies security and CSP headers, not CORS.
`autumn edge ttfb --divergence-only` exits 1 until the node gets
`--response-header 'access-control-allow-origin: *'`.

The drill no longer shows this. The confluence turns CORS off in every
profile, so act4 starts the node with no `--response-header`. To reproduce:
start an Autumn origin with `AUTUMN_CORS__ALLOWED_ORIGINS='*'`, start
`autumn edge serve` against it with no `--response-header`, and run
`autumn edge ttfb --divergence-only`: it exits 1. Start the node again with
`--response-header 'access-control-allow-origin: *'`: it exits 0.

### F-23. `autumn build` needs an origin binary in the edge crate
`build.rs` (`find_binary`) runs the package's origin binary with
`AUTUMN_DUMP_ASSET_MAP`. `watershed-estuary` has an `estuary-origin` binary
for this.

### F-24. `edge_routes!` needs module paths
`edge_routes![station_page]` with an imported name fails to resolve
`__autumn_edge_route_station_page`. `edge_routes![pages::station_page]` works.

### F-25. No 0-RTT is sent, but 0-RTT is still accepted
`iroh.rs:376` sets `max_tls_tickets(0)`, so the endpoint never sends 0-RTT.
The comment at `iroh.rs:457-462` says it still accepts 0-RTT from other
clients. Check: `iroh.zero_rtt_is_not_sent` (source only).

### F-26. An invalid `AUTUMN_IROH__RELAY` is ignored with a stderr line only
`AUTUMN_IROH__RELAY='n0,https://x.example'` is refused with a stderr line,
and the app boots on the TOML relay (`config/load.rs:1541-1552`). Doctor
passes. Test: `iroh_cluster::config::an_invalid_env_relay_is_ignored`.

### F-27. An empty `AUTUMN_CLUSTER__SEED_PEERS` becomes one blank seed
`parse_env_csv` turns `""` into `[""]` (`load.rs:1503`,
`env_overrides.rs:258`). Boot on iroh then fails with
`cluster.seed_peers[0] is ""`. `ALLOWED_PEERS` uses the non-empty parser.

### F-28. Framework scripts need the `htmx` feature
Without autumn-web's `htmx` feature, `/static/js/htmx.min.js` is 404
(`framework_scripts.rs:14-27`). The changelog does not say so. The
workspace turns on `htmx`.

### F-29. `Fingerprinted` hashes only framework scripts in debug builds
App files stay at their bare path without a release manifest
(`assets.rs:446-449`). Check: `act1.fingerprinted_urls_serve_the_same_bytes`.

### F-30. `TestApp` cannot mount the story gallery
`StoryGallery::into_registry` is `pub(crate)` (`stories/mod.rs:546`). Gallery
tests boot the real binary.

### F-31. `autumn dev --ui` builds the UI crate with no features
`dev.rs:1356-1366` runs `cargo build -p <ui_package>` with no features. A
preview binary behind a feature cannot run. `watershed-ui` uses a
native-only dependency instead.

### F-32. iroh probes a route with a UDP connect that sends no data
`strace` shows `connect(UDP, 10.254.254.254:1)` with no send. All data stays
on the host. Check: `iroh.r14_no_third_party_host`.

### F-33. Log and generation shipping ignore `tick_all`
`ShipMode::Log` and `Generations` ship on a per-database timer with a random
first phase (`db/fleet/generations.rs:1819-1837`). `tick_all` does not ship
them. Tests call `ship_now`.

### F-34. The dev shutdown budget skips `on_shutdown` hooks
With `shutdown_timeout_secs = 1`, Autumn logs "total hook budget exhausted;
skipping remaining hooks". The final hydro ship did not run. The plan sets
`AUTUMN_SERVER__SHUTDOWN_TIMEOUT_SECS=10`.

### F-35. `ReplicaBound::new` and `AppState::clock_arc` are private
A model can bind to coverage only through real fleets. A plugin engine uses
its own clock.

### F-36. The lake needs a tombstone source to load
`LakeError::NoTombstoneSource` until `.with_tombstones(...)`. The default
`check_identity` returns `Err(LakeError::Ingest)`.

### F-37. No second fleet engine ships; `replica_key` has no env override
Only `SqliteEngine` ships. Watershed writes `HydroEngine` in log mode
(ADR-0005). The hydro replica key template is set in code.

### F-38. SQLite does not create the control database directory
Boot fails with "unable to open database file" when the directory is
missing. `Plan::create` makes it. Regression test: `tests/plan.rs`.

### F-39. A takeover takes about 30 s with `lease_secs = 3`
Kill, lease lapse, standby boot, restore of both fleets, ready: about 5 s
alone, 30 s in the drill.

Most of the 30 s is not the fleet. A restarted process keeps its endpoint id
and port. The confluence's iroh client keeps the QUIC connection to the dead
process until the 30 s idle timeout ends. Observed: the new process answered
on its Unix socket at once, but the confluence heard nothing over iroh for
about 30 s. A restart has the same delay. So `gauges::BOOT_DEADLINE` is 90 s;
with 30 s, `act2.kill_marks_dry_and_restart_flows` failed. See also F-4.

### F-40. SpaceSaving has no merge; a Reservoir merge is random
The changelog says "sketches of one shape merge". `heavy_hitters.rs` has no
`merge`. `reservoir.rs:177-213` draws a random split. Watershed adds per-key
bounds across tables. Tests: `merge::finding_a_reservoir_merge_is_random`.

### F-41. Three of seven sketches cannot be serialized
DdSketch, SpaceSaving and Reservoir have no `to_bytes` and no serde
(`quantiles.rs:104`, `buckets()` is `pub(crate)`). Stations serve the record,
`top(capacity)` and `as_slice()` instead.

### F-42. A Reservoir reports no error bound and cannot be rebuilt
The public API has no bound method, and `seen` has no setter
(`reservoir.rs:89-95`, `:128`). R8 checks only `len == min(seen, capacity)`.

### F-43. The MinHash standard error is two times too large at 0.5
`minhash.rs:193` says 1/sqrt(slots) "is reached at a similarity of 0.5". The
measured spread there is 0.5/sqrt(slots). The bound is safe but loose. Test:
`bounds::finding_minhash_standard_error_is_twice_the_measured_spread_at_one_half`.

### F-44. DdSketch drops negative values without a sign
`quantiles.rs:203-206` returns early on a negative, NaN or infinite value.
Stages are offset by 1000 cm before they are observed.

### F-45. In a debug build, errors are slow, so `--by-route` fails without `--errors`
`error.rs:361` forces a backtrace for every `AutumnError` in debug builds. On
real logs, 500 answers take 17 ms against 0.2 ms for 201 answers. The
changelog says the recipe passes without `--errors`. That holds only when
error and success latencies are equal.

### F-46. `canary verdict` writes its report to stderr
`canary_verdict.rs:470` uses `eprint!`. `slo check` and `logs triage` print
to stdout. A script that reads stdout sees nothing.

### F-47. The rollback flag drains every replica in the directory
`app/shutdown.rs:229-236` arms the rollback signal on every replica, and
`run.rs:805` shuts down at start if the flag exists. Neither checks
`CanaryState::is_canary()`. The path is relative. Check:
`act6.rollback_flag_drains_any_replica_in_its_directory`. Run each cohort in
its own directory.

### F-48. The access log target is `autumn::access`
Docs and fixtures say `autumn_web::access`. The CLI parsers do not check the
target, so both parse.

### F-49. `slo replay` needs five minutes of timestamps
A real drill run lasts seconds, so `slo replay` exits 0. The drill puts real
lines on a 20-minute grid to fire the page alert. This matches the changelog.

### F-50. `experiments srm` and `PgExperimentStore` need Postgres
`PgExperimentStore` is behind the `postgres` feature (`experiments.rs:1686`),
which builds libpq. The station assigns variants itself, and the drill writes
those real assignments to a local Postgres 16.
