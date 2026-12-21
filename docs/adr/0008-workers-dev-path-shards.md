# ADR-0008: Path shards on workers.dev

- Status: accepted
- Date: 2026-12-21

The first live Cloudflare deployment uses the existing Fly basin and one
`workers.dev` hostname. `/s/<station>` selects that station's Durable
Object, and `/me/*` uses the reader session shard. This preserves the keys
the confluence already publishes and requires no DNS zone.

The Worker only forwards named reader routes. Posts from a browser must
have the Worker's origin. The Worker attaches an origin credential over
HTTPS when contacting Fly. The Fly edge profile requires that credential
for proxied reader paths. A direct loopback request can still use the
console without it. No forwarded request can reach a control route.

The Worker uses the stock Autumn publish handler and SQLite store. It
sets `X-Watershed-Lane` from the gateway's routing result so the live
check can distinguish a capsule response from an origin response. The
publish secret and the origin credential are distinct. Both live in
provider secret stores.

The custom domains and per-Machine changes in ADR-0007 remain separate
work.
