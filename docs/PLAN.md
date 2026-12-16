# Watershed build plan

This plan records how the build was planned. Sources: the BRD, the PRD and
the technical design (16 December 2026), the Autumn 0.12.0 changelog, and
the 0.12.0 crate sources.

## 1. Facts found at M0

| Question | Answer | Source |
|---|---|---|
| Is Autumn 0.12.0 published? | Yes. `autumn-web`, `-ui`, `-sketch`, `-edge`, `-devtools-core`, `-cli` are on crates.io. | crates.io index |
| How many changelog entries? | 62 in the `### Added` section. The other sections have 112 more. | `CHANGELOG.md` |
| Does a stub compile? | Yes. `iroh`, `cluster`, `sqlite` features build in 3.5 minutes cold. | `cargo build` |
| Does the cluster on iroh need `[cluster] secret`? | Yes. Frames stay HMAC-signed. | `config/realtime.rs` |
| Does `wire_client!` work on `iroh://`? | Yes, from source. The wire client's base URL does not allow the peer. The caller must list the peer in `[iroh] allowed_peers`. No framework test covers it. | `http_client/client.rs` |
| Can a station have no TCP listener? | Not exactly. `[server] unix_socket` replaces the TCP bind. | `http_server.rs` |
| Is a refused stranger counted? | No. With `allowed_peers` set, it is one DEBUG line. The warn line (first and every 100th) runs only on the known-peer path. See FINDINGS F-2. | `iroh.rs`, `iroh_transport.rs` |
| Is `Observation` in the schema.org set? | No. `Place` is. | `schema_org/vocab.rs` |

## 2. Brainstorming

Goal: list ways to make each act visible, then pick.

- Stations as separate processes, started by the confluence supervisor.
- One supervisor that writes every key file and every peer list.
- A fixed SVG map with six positions. Colour and text show state.
- The drill drives the console over HTTP. It uses the same controls as a
  viewer.
- One `Level` endpoint as the contract that the canary breaks.
- The edge lane as an in-process comparison first, then the edge node.
- A Unix socket as the station's only HTTP listener.
- A journal of every state change, readable at `/api/events`. Not built.
- Coverage matrix in `PITCH.md`, parsed by a test in `basin`.

Picked: all of them except the journal. Each one serves an act or a
requirement.

## 3. Reverse brainstorming

Question: how can this build fail in the worst way? Each answer gives a
guard.

| How to make it fail | Guard |
|---|---|
| Tests sleep for a fixed time and flake. | Poll for a state with a deadline. Never sleep a fixed time. |
| Two stations share one identity. | One key file path per station. The supervisor writes it. |
| A default run contacts a relay or DNS. | Relay `disabled`, lookup `static`. The drill checks the config and the connections. |
| Mocks hide real behaviour. | Real-process tests start real binaries. |
| The model and the code drift. | Property tests run the same claim on the code. |
| The demo claims a check that never ran. | The matrix test fails on a check name that has no result. |
| A failed claim is hidden. | Each failed claim gets a `FINDINGS.md` entry. |
| Build artefacts fill the disk. | Planned: `verify.sh` prints the target size. Not built. Check `df -h` by hand. |
| Proofs cannot run on this machine. | CI runs Verus. The gap is written down. |
| More than eight cluster members. | `River` refuses more than six stations. |

## 4. Six thinking hats

- **White (facts).** See section 1. Verus is not installed here. CI installs
  a pinned release. Four CPUs. A cold build takes minutes.
- **Red (feelings).** The scope is large. A viewer must see a failure and a
  recovery in each act, or the demo is a checklist.
- **Black (risks).** No framework test covers `wire_client!` over iroh.
  The cluster is "a deliberate two-node slice". Refusals have no metric.
  The edge capsule needs `wasm32-wasip1`. Body acts need `autumn-cli`.
- **Yellow (benefits).** Most spine APIs exist as the design assumed.
  `#[contract_checked]` fails the build on `skip_serializing`, which is the
  exact break of Act 6.
- **Green (ideas).** Count refusals from the iroh debug log in the drill
  (F-2). Use the Unix socket as the stand-in for "no listener". Put the
  console, the supervisor and the origin in one binary.
- **Blue (process).** Build order: M0, M1, M2, M3, M4, gate, M5, M6, M7.
  Each invariant: spec, proof, failing test, code, refactor. A milestone is
  done when `verify.sh` passes.

## 5. Decisions

1. Follow the design's milestone order. Cut body acts from the end if time
   runs out: MCP, sketches, fleets.
2. A changelog entry with no runnable check on one Linux machine gets a
   written waiver in `PITCH.md`. A waiver is not a pass.
3. Every difference between the changelog and observed behaviour gets a
   `FINDINGS.md` entry.
