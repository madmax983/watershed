# Upstream issue draft: no cluster counter counts a TCP push dropped after a failed dial

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-5 (Claim)
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

`send_signed` (`crates/autumn-web/src/cluster/node.rs:539-551`) returns
`true` when it builds a frame. The transport send gives no result. The
push loop (`:416-424`) adds each such push to `pushes_sent`.
`pushes_unsendable` grows only in `note_unsendable` (`:585`, called at
`:527` and `:531`), for a frame that cannot be signed or framed. The
metric help says "handed to the cluster transport"
(`crates/autumn-web/src/cluster/mod.rs:557-558`), so that counter agrees
with its help.

On the TCP transport, the per-peer writer takes a frame off the queue and
dials. When the dial fails, it drops that frame and backs off
(`crates/autumn-web/src/cluster/transport.rs:1024-1033`). No counter
records this drop.

`autumn_cluster_frames_dropped_total` (`mod.rs:583-584`) grows only when
there is no writer or the 64-frame queue is full
(`transport.rs:652-667`, `:82`). The writer takes about one frame per
dial cycle (backoff capped at 2 s, `transport.rs:98`). The default push
interval is 500 ms. So for a peer that nothing can dial, the queue fills in
about a minute, and then `frames_dropped` grows. Before that, no counter
moves. After that, the counters undercount the loss, because the frame
dropped after each failed dial is never counted.

## How to see it

Source lines above. Watershed shows the one-member view on TCP:
[crates/watershed-confluence/tests/nat_standin.rs](https://github.com/madmax983/watershed/blob/main/crates/watershed-confluence/tests/nat_standin.rs),
`on_tcp_an_undialable_station_stays_alone`. Over a 3 s window it reads
`pushes_sent_total` (it grows) and `pushes_unsendable_total` (it stays
0). It does not read `frames_dropped_total`.

## On main

Checked on main at ba14b1f: `cluster/node.rs`, `cluster/transport.rs`
and `cluster/mod.rs` are the same as in 0.12.0, and all refs above still
hold. CHANGELOG Unreleased has no fix.

## Expected

A counter shows each frame that the transport could not deliver, including
the frame dropped after a failed dial. Or the docs say that
`pushes_sent_total` counts frames queued, not frames sent, and that
`frames_dropped_total` counts only queue overflow.
