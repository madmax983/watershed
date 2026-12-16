# Upstream issue draft: no cluster counter shows a TCP push that no peer receives

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-5 (Claim).

## What happens

`send_signed` (`src/cluster/node.rs:539-551`) returns `true` when it builds
a frame. The transport send gives no result. The push loop (`:416-424`)
adds each such push to `pushes_sent`. `pushes_unsendable` grows only in
`note_unsendable` (`:520-531`, `:585`), for a frame that cannot be signed
or framed. So on the TCP transport, a push to an address that nothing can
dial goes into `autumn_cluster_pushes_sent_total`, and no counter moves.
The metric help says "handed to the cluster transport", so the counter
agrees with its help. The gap is that an operator cannot see the loss.

## How to see it

Source lines above. Watershed shows the one-member view on TCP
(`crates/watershed-confluence/tests/nat_standin.rs`). No Watershed check
reads the two counters yet.

## Expected

A counter shows pushes that the transport could not deliver, or the docs
say that `pushes_sent_total` counts frames queued, not frames sent.
