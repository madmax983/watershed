# Watershed

Watershed is a demo of Autumn 0.12.0. It runs one river basin on one Linux
machine: six gauging stations, a standby and a confluence. Seven acts show
each `### Added` entry of the 0.12.0 changelog, with one failure each and the
check that sees it. [`PITCH.md`](PITCH.md) gives each of the 62 entries a
drill check. 60 rows check the Autumn feature. Rows 10 and 18 are
substitutes: count them as waivers. Some rows have parts with no check (see
"Partial checks" in `PITCH.md`).
[`FINDINGS.md`](FINDINGS.md) lists where Autumn differs from its changelog.

## Start the basin

```bash
tools/basin.sh
```

The script builds the station and the confluence, then starts the
confluence. The confluence alone does not build the station binary. The
drill starts its basin with this command (R1). Open
<http://localhost:3000/console>. The confluence starts every station,
the standby and (on request) a stranger. The console controls are rain, kill,
freeze, thaw, restart, flood, takeover, giveback and the stranger.

A takeover works for any station. The supervisor points each upstream
station at the standby, and back to the station after the giveback. While
the standby serves a station, the other takeover buttons are disabled and the
console says which station the standby serves.

## Run the basin on Fly.io

`watershed-demo` runs the confluence, six stations and a standby on one
Fly Machine. The `basin_data` volume holds the station data and the edge seed.
The shared CPU setting uses three-second cluster pushes and gauge polls.
It reads coverage every six seconds. The console shows the result of each action.
To fit the 1 GB volume, SQLite point-in-time recovery on Fly keeps a one-hour
window and starts a new replica generation every five minutes.

Run this command to deploy an update to the existing app.

```bash
fly deploy --ha=false --no-public-ips --volume-initial-size 1
```

Add `--local-only` to build the image with Docker on your computer.

The console listens on loopback inside the Machine. Use your Fly login to
open an SSH tunnel from your computer.

```bash
cargo xtask fly-console
```

Open <http://127.0.0.1:3300/console>. Keep the tunnel running while you use
the console. Press Ctrl+C to close the tunnel.

### Attach the Cloudflare Worker

The `workers.dev` deployment selects one Durable Object per station path
and one for `/me/*`. Build it with Autumn CLI 0.12.0 and the Rust
`wasm32-wasip1` target installed.

```bash
cargo xtask edge-bundle
npx wrangler --cwd target/cloudflare-edge deploy --secrets-file /path/to/worker-secrets.json
```

Use two distinct random secrets. Match `EDGE_PUBLISH_SECRET` on the
Worker to `AUTUMN_EDGE_PUBLISH_SECRET` on Fly. Match `EDGE_ORIGIN_SECRET`
on the Worker to `WATERSHED_EDGE_ORIGIN_SECRET` on Fly. Stage the Fly
secrets with `fly secrets import --stage`, including
`AUTUMN_EDGE_PUBLISH_URL` and `WATERSHED_EDGE_HOSTS` for the deployed
Worker. Apply them with `fly deploy --config fly.edge.toml --ha=false`.
Use the same config on later Fly redeploys for the connected origin.
Keep the temporary Wrangler secrets file private and remove it after use.
The Fly ingress accepts only the Worker's reader traffic. The SSH console
still serves controls on direct loopback.

## Access

- The console, `/api/*` and the supervisor routes answer only a direct
  loopback caller. A request that comes through an edge node (it has a
  proxy header such as `x-forwarded-host`) gets 403. A remote edge must
  forward only `/s/*`, `/me/*`, `/static/*` and `/_autumn/csrf` to the
  confluence.
- The console controls (kill, freeze, thaw, restart, rain, stranger,
  flood, takeover, giveback), `POST /api/dial` and
  `POST /api/sketches/readings` answer 403 to a browser request from another
  origin.
- Edge sign-in needs the seeded reader. The reader name, its password and
  the admin token are in `<run dir>/edge-seed.json` (default
  `.watershed/edge-seed.json` in the working directory, mode 0600). The
  first start makes the file.
  Do not print or paste the values.
- `POST /api/edge/target` needs the header `x-watershed-admin-token` with
  the admin token. A publish target must use `https`, or `http` on
  loopback. A host that is not loopback must be in `WATERSHED_EDGE_HOSTS`
  (comma separated). `AUTUMN_EDGE_PUBLISH_URL` and
  `AUTUMN_EDGE_PUBLISH_SECRET` set a target at start, with the same rules.
- Sessions go through `autumn-plugin-cloudflare` (ADR-0006). A sign-in
  saves the session, and the session store publishes its record to the
  edge in the same request. If that publish fails, the sign-in still
  works and the edge sends the reader to the origin. A new sign-in with a
  session cookie gives a new id and first publishes a tombstone for the
  old record. If the edge refuses the tombstone, the origin keeps the old
  session and answers 503. There is no tombstone when the current target
  cannot hold a live record: the old record expired, or it went to no
  target or to an earlier target. Each publish makes one attempt and
  waits at most 5 s, so a sign-in that gives a new id waits at most 10 s
  for the edge host. The confluence has no sign-out route: a record lives
  until its 1 h expiry or the next sign-in. A session that signed in
  before the target was set is not published; its reader page goes to
  the origin.
- The gauge reader needs `WATERSHED_GAUGE_CALLERS='name=token,...'` (MCP
  bearer tokens, 16 or more characters) and
  `WATERSHED_GAUGE_HYDROLOGISTS='name=key,...'` (desk keys for the sign-off
  page, also 16 or more characters). The two lists must not share a
  secret. With neither set, the process starts but refuses every tool call
  and every sign-off. The sign-off page shows the offset and the corrected
  stage. After the sign-off, the desk refuses other values.

## How it fits

```mermaid
flowchart LR
  subgraph basin["Basin: iroh cluster, relay disabled"]
    alder --> cedar
    birch --> cedar
    cedar --> elm
    dunlin --> elm
    elm --> fen
    standby
  end
  stranger -. refused .-> basin
  confluence["confluence: console, supervisor, origin"] -- checked wire client over iroh --> basin
  confluence -- signed publish --> edge["edge host: capsule"]
  reader --> edge
  edge -- fall-through --> confluence
```

- A station has no TCP port. It serves HTTP on a Unix socket and to peers
  over iroh (ADR-0001).
- The confluence is the only caller with `#[contract_checked]` reads
  (ADR-0002).
- Readings live in two fleets: SQLite, and a log-mode `hydro` fleet
  (ADR-0005).
- The station page runs at the edge and at the origin from one source
  (ADR-0004).

The NAT failure in Act 2 is a stand-in. It uses the TCP transport with an
advertise address that nothing can dial. Real NAT, relays and address lookup
are not tested.

The opt-in Cloudflare Worker uses the single-Machine Fly basin as its
origin. The separate-Machine plan is in `docs/cloud/PLAN.md` (ADR-0007).

## Crates

| Crate | Role |
|---|---|
| `basin` | Pure models: river, flow, total, admission, coverage, PITCH parser. |
| `watershed-ui` | Markup, view models and fixtures. No `autumn-web` dependency. |
| `watershed-station` | One station: iroh, cluster, fleets, sketches, canary faults. |
| `watershed-confluence` | Console, supervisor, origin, edge KV, coverage, sketch merge. |
| `watershed-estuary` | The edge pages and the capsule binary. |
| `watershed-headwaters` | Act 1: schema.org pages and the story gallery. |
| `watershed-gauge-reader` | Act 7: the `calibrate_gauge` MCP tool. |
| `watershed-ridealong` | Devtools, Ledger EQP, HTTP/3, PQ TLS, SNS, `TenantId`. |
| `verus/` | Verus models V-1 to V-3 (CI runs them). |

## Verify

```bash
./verify.sh
```

```bash
./verify.sh --quick
```

`verify.sh` runs eight steps: lints and the tool self-tests, tests and
coverage, the Ledger lane, the capsule build and lane test, the contract
sweep, the drill, the Durable Object stage and the PITCH matrix over both
drill runs, then the routes audit and Verus. `--quick` skips the drill, the
Durable Object stage and the matrix. A skipped step prints `SKIP` and its
reason. A drill step where some checks skipped prints `PART` and names them.
In CI, a skip of the R14 check is a failure.

The drill alone:

```bash
python3 -m tools.drill
```

```bash
python3 -m tools.drill --stage act2
```

It writes `target/drill/results.json` (or the file that `--out` names). Its
last check fails if a check that `PITCH.md` names is not registered, or did
not pass. It reports the substitute rows (10 and 18) as waived, not as
checked. `python3 -m tools.drill --merge A.json B.json` judges the matrix
over two partial runs. `verify.sh` writes `target/drill/results-main.json`
(step 6) and `target/drill/results-act4do.json` (step 7), then merges them
into `target/drill/results.json` and judges the full matrix (step 7, R11).

The tool self-tests:

```bash
python3 -m unittest discover -s tools/tests -t .
```

## What it needs

- Rust 1.97 with the `wasm32-wasip1` target.
- The `autumn` CLI 0.12.0 with the `iroh` feature.
- Node 22 for the Durable Object stage.
- PostgreSQL 16 server binaries for `experiments srm`.
- `openssl` for the TLS tests.

Nothing in a default run contacts a third-party host (R14).
