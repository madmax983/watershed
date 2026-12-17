# Watershed: the pitch

Watershed is one river basin on one machine. Six stations, a standby and a
confluence show every `### Added` entry of the Autumn 0.12.0 changelog. Each
act shows one failure and the check that sees it.

| Act | What you see | Requirement |
|---|---|---|
| 1 Headwaters | The UI catalogue check finds an unstyled class. | none |
| 2 The basin | A stranger is refused; the total converges; TCP with no dialable address stays alone. | R1, R2, R3 |
| 3 Drought | A killed station's covered readings come back on the standby. | R7 |
| 4 The estuary | The station page stays up with the origin down. | R5, R6 |
| 5 Sketches | A replayed batch is flagged; near-duplicate notes pair. | R8 |
| 6 The canary | Each fault exits with its code; the build names `stage_cm`. | R4, R9 |
| 7 The gauge reader | An MCP tool asks first; a replay is refused. | R10 |

Run it: `./verify.sh` (all steps) or `python3 -m tools.drill` (the drill only).
Step 7 of `verify.sh` judges the table below over both drill runs (R11).
It reports the substitute rows as waived, not as checked.

## Coverage

Each row names one drill check (`stage.name`, see `python3 -m tools.drill
--list`). The drill fails if a named check is missing or did not pass. A
waiver is not a pass. `verify.sh` runs the drill two times: step 6 writes
`target/drill/results-main.json` and step 7 writes
`target/drill/results-act4do.json`. Step 7 then merges both into
`target/drill/results.json` and judges every row.

| # | Area | Entry | Act | Check |
|---|---|---|---|---|
| 1 | cli/slo | `slo replay` replays the burn-rate alerts over access-log timestamps | 6 | check: `act6.slo_replay` |
| 2 | cli/canary | `canary verdict --by-route --errors` runs a per-route 5xx test | 6 | check: `act6.verdict_errors_by_route_and_rollback` |
| 3 | cli/slo | `slo check` grades `[[slo]]` against the access log | 6 | check: `act6.slo_check` |
| 4 | sketch | `drift::compare` runs a two-sample KS test on DdSketches | 5 | check: `act5.drift_ks_and_direction` |
| 5 | json-ld | `JsonLd` builds and renders schema.org nodes, escaped | 1 | check: `act1.json_ld_pages_and_escaping` |
| 6 | cli/schema | `generate scaffold --schema-org <Type>` scaffolds a schema.org resource | 1 | check: `act1.scaffold_schema_org_place_and_observation` |
| 7 | cli/schema | `schema-org list/show/audit` with the vocabulary checks | 1 | check: `act1.schema_org_cli_vocabulary` |
| 8 | mcp | Multi round-trip `InputRequired`/`McpInput` with a sealed requestState | 7 | check: `act7.replay_refused` |
| 9 | cli/logs | `logs triage` groups warnings and errors into masked families | 6 | check: `act6.logs_triage` |
| 10 | perf | Ledger capture plans SQLite statements with EQP and reports full-scan, auto-index and sort findings | ride-along | check: `ridealong.ledger_eqp_gate` |
| 11 | iroh | `serve_app` serves the app to peers over h3, with `IrohPeer`/`OptionalIrohPeer` | 2 | check: `act2.iroh_forward_reaches_actuator` |
| 12 | iroh | `[iroh] relay` takes one URL, a CSV or a list | ride-along | check: `iroh.relay_and_lookup_config_forms` |
| 13 | iroh | An env relay mode other than custom clears the TOML relay URLs | ride-along | check: `iroh.relay_and_lookup_config_forms` |
| 14 | doctor | The iroh check fails on a relay that boot refuses and shows the modes | ride-along | check: `iroh.doctor_reports_iroh_and_cluster_risks` |
| 15 | iroh | One endpoint per process, dialed by key, key file 0600 | ride-along | check: `iroh.key_file_mode_and_identity` |
| 16 | cluster | `transport="iroh"`, the seed format, and `reason="sender"` drops | 2 | check: `act2.every_member_sees_eight` |
| 17 | cluster | Known-peer admission and the `accept_any_iroh_peer` opt-in | ride-along | check: `iroh.cluster_admission_and_shared_total` |
| 18 | iroh | No TLS session tickets, so the endpoint never sends 0-RTT | ride-along | check: `iroh.zero_rtt_is_not_sent` |
| 19 | doctor | The iroh check: `serve_app` with no peers fails, and the warnings are joined | ride-along | check: `iroh.doctor_reports_iroh_and_cluster_risks` |
| 20 | http-client | `iroh://` URLs, and `base_urls` makes a named client or wire_client call over iroh | 2 | check: `act2.base_urls_client_over_iroh` |
| 21 | iroh | `Gateway` is a local HTTP/1.1 port to one iroh peer | ride-along | check: `iroh.gateway_to_one_peer` |
| 22 | cli/iroh | `autumn iroh id` prints the CLI's own id | 2 | check: `act2.iroh_id_matches_plan` |
| 23 | cli/iroh | `autumn iroh forward <peer>` opens a loopback port to a serve_app peer | 2 | check: `act2.iroh_forward_reaches_actuator` |
| 24 | cli | `monitor` and `export` accept `iroh://` URLs | 2 | check: `act2.export_over_iroh` |
| 25 | cli/iroh | The flags `--iroh-relay`, `--iroh-n0-dns` and `--iroh-key`, and the `iroh` feature | ride-along | check: `iroh.cli_iroh_flags` |
| 26 | http3 | HTTP/3 beside TLS, Alt-Svc, and the doctor http3 check | ride-along | check: `ridealong.http3_tests` |
| 27 | fleet | `fleet::install_replication` connects a plugin fleet at boot | 3 | check: `act3.health_shows_both_fleets` |
| 28 | fleet | `replica_bound`, and `coverage` gives Covered, Pending or Stale | 3 | check: `act3.takeover_keeps_every_covered_reading` |
| 29 | fleet | `ShipMode::Log` gives continuous log shipping for plugin engines | 3 | check: `act3.framework_tests_hydro_engine` |
| 30 | fleet lake | `LakeFormat`, `LakeMember::format` (a field), and `check_identity` | 3 | check: `act3.framework_tests_hydro_engine` |
| 31 | cli/exp | `experiments srm` runs a chi-square sample ratio mismatch check | 6 | check: `act6.experiments_srm` |
| 32 | edge | Theme and CSRF at the edge through `theme_from_cookie`/`csrf_from_origin` | 4 | check: `act4.capsule_builds_with_hashed_framework_scripts` |
| 33 | edge | `bundle --store durable-object --identity session` gives session claims to `needs(identity)` routes | 4 | check: `act4do.reader_page_reads_the_published_session` |
| 34 | edge | Durable Object kv per tenant, and the signed `POST /__autumn/edge/publish` | 4 | check: `act4do.publish_is_refused_with_a_wrong_hmac_or_a_stale_timestamp` |
| 35 | edge | The `ui` feature re-exports autumn-ui, and `EdgeAssets` gives origin asset URLs | 4 | check: `act4.station_page_comes_from_the_edge` |
| 36 | edge | The capsule HTML carries `Vary: Accept`, and markdown falls through | 4 | check: `act4.markdown_falls_through_to_the_origin` |
| 37 | edge | The node's own errors (502/400/500/501) are an autumn-ui page for HTML clients | 4 | check: `act4.write_gets_the_styled_502` |
| 38 | devtools | The dev-only devtools protocol, discovery header and guard | ride-along | check: `ridealong.devtools_real_guard` |
| 39 | cli/canary | `canary verdict` runs a one-sided whole-distribution latency test | 6 | check: `act6.verdict_latency` |
| 40 | sketch | `Drift` directional API: `slowdown`/`speedup`/`is_significant_slowdown` | 5 | check: `act5.drift_ks_and_direction` |
| 41 | cli/canary | `--errors` adds a Fisher exact 5xx test, and `--rollback` names the cause | 6 | check: `act6.verdict_errors_by_route_and_rollback` |
| 42 | cli/canary | `--by-route` judges each route with Bonferroni correction | 6 | check: `act6.verdict_by_route_latency` |
| 43 | autumn-ui | The new design-layer crate: tokens, theme, Document, Catalogue and the rest | 1 | check: `act1.ui_crate_has_no_autumn_web` |
| 44 | stories | `StoryGallery::catalogue` adds each fixture as `ui-<id>` | 1 | check: `act1.story_gallery_lists_every_fixture` |
| 45 | assets | `Fingerprinted` implements `AssetUrls` with hashed `/static` URLs | 1 | check: `act1.fingerprinted_urls_serve_the_same_bytes` |
| 46 | autumn-ui | `Document::stylesheets` and `Catalogue::shell_stylesheets` | 1 | check: `act1.document_and_shell_stylesheets` |
| 47 | cli | `new --ui` registers the catalogue with the gallery and turns on `/_stories` in dev | 1 | check: `act1.new_ui_registers_the_gallery` |
| 48 | cli | `new <name> --ui` adds the `<name>-ui` member, and `generate ui` adds a component | 1 | check: `act1.generate_and_destroy_ui` |
| 49 | autumn-ui | `check::catalogue` checks inline style and script, unstyled classes, missing files and unanswered URLs | 1 | check: `act1.catalogue_check_passes_and_sees_the_seeded_fault` |
| 50 | autumn-ui | `Preview` serves fixtures, static files, htmx, mocks, the CSP and live reload | 1 | check: `act1.preview_serves_fixtures_mocks_and_policy` |
| 51 | autumn-ui | `scripts` holds htmx, SSE, idiomorph, CSRF, live reload and `DEFAULT_CSP`, the same bytes the app serves | 1 | check: `act1.scripts_equal_the_served_bytes` |
| 52 | sketch | The new autumn-sketch crate: seven merge-friendly sketches | 5 | check: `act5.merged_equals_merged_stream` |
| 53 | cli | `dev --ui` previews the UI only, and `--with-ui` runs both | 1 | check: `act1.dev_ui_serves_the_preview` |
| 54 | autumn-ui | `preview::run` and `Preview::from_env` make a one-line preview binary | 1 | check: `act1.preview_binary_reads_its_env` |
| 55 | tls | `key_exchange="post_quantum_only"` refuses a client without ML-KEM | ride-along | check: `ridealong.pq_tls_tests` |
| 56 | fleet | `[database.fleet] replica_key` sets the template | 3 | check: `act3.replica_keys_follow_the_template` |
| 57 | fleet | Several fleets in one app, with `named` and the `replication:fleet:<name>` indicator | 3 | check: `act3.health_shows_both_fleets` |
| 58 | fleet | `join_ownership` gives every fleet one owner and one epoch | 3 | check: `act3.takeover_keeps_every_covered_reading` |
| 59 | fleet | `insert_fleet`/`fleet_named`/`fleet_names`/`resolve_*_named` | 3 | check: `act3.framework_tests_fleet_registry_and_ownership` |
| 60 | fleet | `FleetRootShared` and the named `RootInUse` | 3 | check: `act3.second_fleet_on_one_root_is_refused` |
| 61 | inbound-mail | `dangerously_skip_sns_verification` on one router | ride-along | check: `ridealong.sns_skip` |
| 62 | tenancy | A `tenant_scoped` model takes `tenant_id: TenantId` | ride-along | check: `ridealong.tenant_id` |

## Partial checks

These rows have a drill check, but part of the entry has no runtime check
here. A substitute is not a pass: the drill reports it as waived.

### Substitutes

The check of these rows does not exercise the Autumn feature. Each row is
not a pass of the entry. Count it as a waiver. So 60 of the 62 rows check
the Autumn feature, and 2 are substitutes.

- 10: The check runs Watershed's own `EXPLAIN QUERY PLAN` gate. It calls no
  Autumn Ledger API. Autumn's Ledger capture writes no plan record for app
  statements (FINDINGS F-11), so `ridealong.ledger_capture_plan_record`
  skips.
- 18: No 0-RTT is a TLS setting. The check reads the setting in the source
  (`iroh.rs`). The wire cannot show it on one machine. The endpoint still
  accepts 0-RTT from other clients (F-25).

### Parts with no check

- 1: `slo replay` needs five minutes of timestamps. The drill moves real
  canary lines onto a 20-minute grid. The unmoved run exits 0, as documented.
- 11: Only `IrohPeer` has a check. No Watershed code uses
  `OptionalIrohPeer`.
- 16: `transport="iroh"` and the seed format run on the basin. No check
  forges a sender. `reason="sender"` is checked only as a metric that stays
  at 0 (`iroh.basin_sender_counter_and_members`).
- 25: The n0 relay and n0 DNS need third-party hosts. R14 forbids them in a
  default run, so `iroh.n0_relay_and_dns` skips.
- 33, 34: The Durable Object stage runs the generated bundle on Node with a
  small Workers shim, not in workerd (ADR-0004).
- 37: Only the 502 page is checked. No check makes the node answer 400, 500
  or 501.
- 53: Only `dev --ui` has a check. `--with-ui` has no check.
- 55: `ridealong.pq_tls_external_clients` connects with Python's `ssl`. It
  skips where Python's OpenSSL is older than 3.5, which has no ML-KEM (CI on
  ubuntu-24.04 has 3.0). The named check, `ridealong.pq_tls_tests`, runs
  the Rust tests: the ML-KEM-only (`post_quantum_only`) listener takes a
  hybrid client and refuses a classical client.

## Supporting checks

These checks are not named in the table. They add evidence to a row.

- 8: `act7.who_may_call_and_sign_off`: a caller needs a token, and only a
  hydrologist's desk key signs off.
- 14: `act2.doctor_passes_iroh_and_fails_without_allowed_peers` runs
  doctor on a basin station's config: it passes, and it fails with no
  `allowed_peers`.
- 17: The basin sets `allowed_peers`, and that replaces known-peer
  admission (F-3). `act2.stranger_is_refused_and_counted` tests the allow
  list on the running basin.
- 20: `act2.call_to_unlisted_peer_fails`: the `iroh://` client gate
  refuses a peer that the app does not list (F-6).
