"""Act 4, the estuary: R5, R6, I-5 and I-6 on a real edge node and on Node.

Stage `act4` runs the Rust edge node (`autumn edge serve`) twice: node A in
front of the running confluence, node B in front of a closed port. The
basin keeps running, because later stages share it.

Stage `act4do` runs the Durable Object bundle (`autumn edge bundle --store
durable-object --identity session`) on Node 22. A small shim stands in for
`cloudflare:workers` and the Durable Object namespace over `node:sqlite`.
The worker's origin is a closed port, so a 200 can only come from the edge.
"""

from __future__ import annotations

import atexit
import os
import hashlib
import hmac
import json
import re
import shutil
import time
import urllib.parse
from pathlib import Path

from .core import (ROOT, SKIP, TARGET, access_log, autumn, check, free_port, http, run, spawn,
                   stop, wait_for)

ESTUARY = ROOT / "crates" / "watershed-estuary"
BASE_DOMAIN = "watershed.test"
SECRET = "drill-edge-secret"
# The confluence sends no CORS header (it turns CORS off in each profile), so
# the node needs no `--response-header` for it (F-22).
ADMIN_HEADER = "x-watershed-admin-token"
PLAIN_502 = b"Bad Gateway: the origin did not answer\n"
FORM = {"Content-Type": "application/x-www-form-urlencoded"}

_STARTED: list = []


def _stop_all() -> None:
    """Stop each process that this module started."""
    for proc in _STARTED:
        stop(proc)


atexit.register(_stop_all)


def _start(cmd: list[str], log: Path, env: dict | None = None, cwd: Path | None = None):
    proc = spawn(cmd, log, env={**os.environ, **(env or {})}, cwd=cwd)
    _STARTED.append(proc)
    return proc


# ── shared set-up ────────────────────────────────────────────────────


def _capsule(ctx) -> Path:
    """Build the capsule with `autumn build` once, and copy it to the work dir."""
    if "capsule" in ctx.notes:
        return ctx.notes["capsule"]
    if autumn() is None:
        raise RuntimeError("the autumn CLI is not on PATH")
    out = run([autumn(), "build", "--debug", "--edge"], cwd=ESTUARY,
              env={"CARGO_TARGET_DIR": str(TARGET)}, timeout=3600)
    built = TARGET / "wasm32-wasip1" / "release" / "edge-capsule.wasm"
    if out.returncode != 0 or not built.exists():
        raise RuntimeError(f"autumn build failed ({out.returncode}): {out.stderr[-1500:]}")
    capsule = ctx.work / "edge-capsule.wasm"
    shutil.copyfile(built, capsule)
    ctx.notes["capsule"] = capsule
    ctx.notes["build_output"] = out.stdout + out.stderr
    return capsule


def _kv(basin) -> dict[str, str]:
    """The origin KV: one station view per key."""
    status, _, body = basin.get("/api/edge/kv")
    if status != 200:
        raise RuntimeError(f"/api/edge/kv answered {status}; the confluence has no edge module")
    return json.loads(body)


def _seed(basin) -> dict[str, str]:
    """The edge seed of the basin: the reader, the password and the admin token."""
    return json.loads((basin.run_dir / "edge-seed.json").read_text())


def _views(basin) -> dict[str, str]:
    """The origin KV once every station has a latest reading."""
    wait_for("station views", lambda: all('"latest":{' in v for v in _kv(basin).values())
             and len(_kv(basin)) >= 6, 120)
    return _kv(basin)


class Node:
    """One `autumn edge serve` process this module started."""

    def __init__(self, ctx, name: str, origin: str, kv: dict[str, str], probe: bool):
        self.kv_file = ctx.work / f"{name}-kv.json"
        self.kv_file.write_text(json.dumps(kv))
        self.kv = kv
        self.log = ctx.work / f"{name}.log"
        self.addr = f"127.0.0.1:{free_port()}"
        cmd = [autumn(), "edge", "serve", "--origin", origin, "--capsule", str(_capsule(ctx)),
               "--listen", self.addr, "--kv", str(self.kv_file)]
        if not probe:
            cmd.append("--no-probe")
        self.proc = _start(cmd, self.log)
        if not wait_for(f"edge node {name}", lambda: self.get("/s/alder")[0] != 0, 60):
            raise RuntimeError(f"edge node {name} did not start: {self.log.read_text()[-800:]}")

    def get(self, path: str, **kw):
        return http("GET", self.addr, path, **kw)

    def post(self, path: str, body: str, headers: dict):
        return http("POST", self.addr, path, body, headers=headers)

    def lane(self, method: str, path: str) -> str | None:
        """The lane of the last logged request for `method path`."""
        found = None

        def logged():
            nonlocal found
            hits = [e for e in access_log(self.log) if e[0] == method and e[1] == path]
            found = hits[-1][3] if hits else None
            return found is not None

        wait_for("the access log line", logged, 10, 0.1)
        return found

    def stop(self) -> None:
        stop(self.proc)


def _node_a(ctx) -> Node:
    """Node A: in front of the running confluence, with its KV snapshot."""
    if "node_a" not in ctx.notes:
        basin = ctx.need_basin()
        ctx.notes["node_a"] = Node(ctx, "node-a", f"http://{basin.addr}", _views(basin), True)
    return ctx.notes["node_a"]


def _node_b(ctx) -> Node:
    """Node B: the same capsule and KV, in front of a closed port."""
    if "node_b" not in ctx.notes:
        closed = f"http://127.0.0.1:{free_port()}"
        ctx.notes["node_b"] = Node(ctx, "node-b", closed, _node_a(ctx).kv, False)
    return ctx.notes["node_b"]


def _scripts(page: bytes) -> list[str]:
    """The framework script URLs in a page."""
    return sorted(set(re.findall(rb'src="(/[^"]*autumn-(?:theme|csrf)[^"]*\.js)"', page)))


# ── act4: the Rust edge node ─────────────────────────────────────────


@check("act4", "capsule_builds_with_hashed_framework_scripts", needs_basin=True)
def capsule_builds(ctx):
    """Entries 32, 35: `autumn build` writes the capsule and bakes the asset map."""
    capsule = _capsule(ctx)
    asset_map = (TARGET / "autumn" / "edge-asset-map.txt").read_text()
    names = sorted(set(re.findall(r"autumn-(?:theme|csrf)\.[0-9a-f]+\.js", asset_map)))
    routes = re.search(r"Edge capsule: (\d+) route\(s\) \(([^)]*)\)", ctx.notes["build_output"])
    ok = capsule.stat().st_size > 0 and len(names) == 2 and routes is not None \
        and routes.group(1) == "2"
    return ok, f"capsule={capsule.stat().st_size}B routes={routes and routes.group(2)} {names}"


@check("act4", "ttfb_divergence_only_passes_with_origin_up", needs_basin=True)
def ttfb_no_divergence(ctx):
    """R5, I-5: `autumn edge ttfb --divergence-only` exits 0 on every edge path."""
    basin = ctx.need_basin()
    node = _node_a(ctx)
    paths = [f"/s/{slug}" for slug in sorted(node.kv)] + ["/s/nowhere", "/s/Not_A_Slug",
                                                           "/me/stations"]
    args = [autumn(), "edge", "ttfb", "--edge", f"http://{node.addr}", "--origin",
            f"http://{basin.addr}", "--rounds", "5", "--divergence-only"]
    for path in paths:
        args += ["--path", path]
    out = run(args, timeout=300)
    for _ in range(3):
        # A view that changes between the snapshot and the run is not a
        # divergence of the lanes: take a new snapshot and run again.
        if out.returncode != 1 or _kv(basin) == node.kv:
            break
        node.stop()
        ctx.notes.pop("node_a")
        node = _node_a(ctx)
        args[4] = f"http://{node.addr}"
        out = run(args, timeout=300)
    tail = "\n".join(out.stdout.strip().splitlines()[-4:])
    return out.returncode == 0, f"exit={out.returncode} paths={len(paths)}\n{tail}{out.stderr[-600:]}"


@check("act4", "station_page_comes_from_the_edge", needs_basin=True)
def station_page_from_edge(ctx):
    """Entries 32, 35, 36, 5; I-6: the edge serves the page with origin asset URLs."""
    node = _node_a(ctx)
    status, headers, page = node.get("/s/alder")
    lane = node.lane("GET", "/s/alder")
    scripts = _scripts(page)
    served = {s.decode(): node.get(s.decode())[0] for s in scripts}
    ok = (status == 200 and lane == "edge" and "set-cookie" not in headers
          and headers.get("vary") == "Accept" and b'"@type":"Place"' in page
          and len(scripts) == 2 and all(re.search(rb"\.[0-9a-f]{8}\.js$", s) for s in scripts)
          and all(code == 200 for code in served.values()))
    return ok, f"status={status} lane={lane} vary={headers.get('vary')} scripts={served}"


@check("act4", "markdown_falls_through_to_the_origin", needs_basin=True)
def markdown_falls_through(ctx):
    """Entry 36: `Accept: text/markdown` falls through; the origin answers it."""
    node = _node_a(ctx)
    status, headers, body = node.get("/s/alder", headers={"Accept": "text/markdown"})
    lane = node.lane("GET", "/s/alder")
    ok = (status == 200 and headers.get("content-type", "").startswith("text/markdown")
          and lane is not None and lane.startswith("origin") and body.startswith(b"---"))
    return ok, f"status={status} type={headers.get('content-type')} lane={lane}"


@check("act4", "public_page_outlives_the_origin", needs_basin=True)
def page_outlives_origin(ctx):
    """R6: with no origin, the station page is still 200, byte for byte."""
    up = _node_a(ctx).get("/s/cedar")
    node = _node_b(ctx)
    status, headers, page = node.get("/s/cedar")
    lane = node.lane("GET", "/s/cedar")
    ok = status == 200 and lane == "edge" and page == up[2] and "set-cookie" not in headers
    return ok, f"status={status} lane={lane} same_bytes={page == up[2]} len={len(page)}"


@check("act4", "write_gets_the_styled_502", needs_basin=True)
def write_gets_styled_502(ctx):
    """Entry 37, R6, I-6: a write falls through; with no origin, the node's 502."""
    node = _node_b(ctx)
    html = node.post("/s/alder/notes", "note=high", {**FORM, "Accept": "text/html"})
    lane = node.lane("POST", "/s/alder/notes")
    plain = node.post("/s/alder/notes", "note=high", FORM)
    ok = (html[0] == 502 and b"<h1>Bad Gateway</h1>" in html[2]
          and html[1].get("content-type", "").startswith("text/html")
          and plain[0] == 502 and plain[2] == PLAIN_502
          and lane == "origin (method_not_edge_eligible)"
          and "set-cookie" not in html[1] and "set-cookie" not in plain[1])
    return ok, f"html={html[0]} plain={plain[0]} {plain[2]!r} lane={lane}"


@check("act4", "reader_page_falls_through_without_a_live_session", needs_basin=True)
def reader_falls_through(ctx):
    """Entry 33, I-6: the Rust node has no identity, so `/me/stations` goes to the origin."""
    up = _node_a(ctx).get("/me/stations")
    up_lane = _node_a(ctx).lane("GET", "/me/stations")
    node = _node_b(ctx)
    down = node.get("/me/stations", headers={"Cookie": "autumn.sid=forged"})
    down_lane = node.lane("GET", "/me/stations")
    ok = (up[0] == 401 and up_lane == "origin (missing_capability)"
          and down[0] == 502 and down_lane == "origin (missing_capability)"
          and b"Signed in" not in down[2] and "set-cookie" not in down[1])
    return ok, f"up={up[0]} {up_lane}; down={down[0]} {down_lane}"


@check("act4", "control_routes_refuse_the_edge", needs_basin=True)
def control_routes_refuse_edge(ctx):
    """I-6: a control route that falls through a node is a 403; the edge routes are not."""
    basin = ctx.need_basin()
    node = _node_a(ctx)
    target = json.dumps({"url": "http://127.0.0.1:9", "secret": SECRET})
    token = {ADMIN_HEADER: _seed(basin)["admin_token"]}
    via_target = node.post("/api/edge/target", target, token)
    target_lane = node.lane("POST", "/api/edge/target")
    via_api = node.get("/api/basin")
    api_lane = node.lane("GET", "/api/basin")
    via_kill = node.post("/console/stations/nowhere/kill", "", FORM)
    kill_lane = node.lane("POST", "/console/stations/nowhere/kill")
    direct = basin.get("/api/basin")
    page = node.get("/s/alder")
    ok = (via_target[0] == 403 and via_api[0] == 403 and via_kill[0] == 403
          and target_lane is not None and target_lane.startswith("origin")
          and api_lane is not None and api_lane.startswith("origin")
          and kill_lane is not None and kill_lane.startswith("origin")
          and direct[0] == 200 and page[0] == 200)
    return ok, (f"target={via_target[0]} {target_lane} api={via_api[0]} {api_lane} "
                f"kill={via_kill[0]} {kill_lane} direct={direct[0]} page={page[0]}")


@check("act4", "edge_nodes_stop", needs_basin=True)
def nodes_stop(ctx):
    """Stop both edge nodes. The basin keeps running."""
    for key in ("node_a", "node_b"):
        if key in ctx.notes:
            ctx.notes.pop(key).stop()
    return ctx.need_basin().get("/api/basin")[0] == 200, "nodes stopped; basin up"


# ── act4do: the Durable Object bundle on Node ────────────────────────

HOOKS = r"""
// Loader hooks: `cloudflare:workers` and a `.wasm` import, as workerd gives them.
const SHIM = "data:text/javascript," + encodeURIComponent(
  "export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }");
export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: SHIM, shortCircuit: true };
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (url.endsWith(".wasm")) {
    const source = `import { readFileSync } from "node:fs";
export default new WebAssembly.Module(readFileSync(new URL(${JSON.stringify(url)})));`;
    return { format: "module", source, shortCircuit: true };
  }
  return next(url, context);
}
"""

HOST = r"""
// Runs the bundle's worker.mjs on Node. One SQLite object per shard name,
// as the Durable Object namespace gives one object per `idFromName`.
import { register } from "node:module";
import { createServer } from "node:http";
import { DatabaseSync } from "node:sqlite";
import { pathToFileURL } from "node:url";

register(new URL("./hooks.mjs", import.meta.url));
const [bundle, port] = process.argv.slice(2);
const worker = await import(pathToFileURL(`${bundle}/worker.mjs`).href);

function sqliteStorage(db) {
  const bind = (v) => (v instanceof ArrayBuffer ? new Uint8Array(v) : v);
  return {
    sql: {
      exec(query, ...bindings) {
        const statement = db.prepare(query);
        const args = bindings.map(bind);
        if (/^\s*select/i.test(query)) {
          const rows = statement.all(...args);
          return { toArray: () => rows, rowsWritten: 0 };
        }
        const { changes } = statement.run(...args);
        return { toArray: () => [], rowsWritten: Number(changes) };
      },
    },
    transactionSync(callback) {
      db.exec("BEGIN");
      try { const out = callback(); db.exec("COMMIT"); return out; }
      catch (err) { db.exec("ROLLBACK"); throw err; }
    },
  };
}

const objects = new Map();
const env = { EDGE_PUBLISH_SECRET: process.env.EDGE_PUBLISH_SECRET, ORIGIN_URL: process.env.ORIGIN_URL };
env.EDGE_STORE = {
  idFromName: (name) => ({ name }),
  get({ name }) {
    if (!objects.has(name)) {
      const db = new DatabaseSync(":memory:");
      objects.set(name, { db, object: new worker.AutumnEdgeStore({ storage: sqliteStorage(db) }, env) });
    }
    const { object } = objects.get(name);
    return { read: async (key) => object.read(key), publish: async (batch) => object.publish(batch) };
  },
};

const SKIP = new Set(["host", "connection", "content-length", "transfer-encoding"]);
createServer(async (req, res) => {
  try {
    const url = new URL(req.url, `http://${req.headers.host}`);
    if (url.pathname === "/__drill/objects") {
      const out = {};
      for (const [name, { db }] of objects) {
        out[name] = db.prepare("SELECT key FROM edge_kv ORDER BY key").all().map((r) => r.key);
      }
      res.writeHead(200, { "content-type": "application/json" });
      return res.end(JSON.stringify(out));
    }
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const headers = new Headers();
    for (const [name, value] of Object.entries(req.headers)) {
      if (!SKIP.has(name)) headers.set(name, Array.isArray(value) ? value.join(", ") : value);
    }
    const body = ["GET", "HEAD"].includes(req.method) ? undefined : Buffer.concat(chunks);
    const response = await worker.default.fetch(new Request(url, { method: req.method, headers, body }), env);
    const out = {};
    response.headers.forEach((value, name) => { if (name !== "set-cookie") out[name] = value; });
    const cookies = response.headers.getSetCookie();
    if (cookies.length) out["set-cookie"] = cookies;
    res.writeHead(response.status, out);
    res.end(Buffer.from(await response.arrayBuffer()));
  } catch (err) {
    console.error(err);
    res.writeHead(500, { "content-type": "text/plain" });
    res.end(`drill host error: ${err}\n`);
  }
}).listen(Number(port), "127.0.0.1", () => console.log(`drill host on ${port}`));
"""


def _node_js() -> str | None:
    """Node 22 or later, or None."""
    node = shutil.which("node")
    if node is None:
        return None
    out = run([node, "--version"])
    major = re.match(r"v(\d+)", out.stdout.strip())
    return node if major and int(major.group(1)) >= 22 else None


class Worker:
    """The bundle's worker on Node, with its origin on a closed port."""

    def __init__(self, ctx, bundle: Path):
        (bundle / "hooks.mjs").write_text(HOOKS)
        (bundle / "drill-host.mjs").write_text(HOST)
        self.port = free_port()
        self.addr = f"127.0.0.1:{self.port}"
        self.log = ctx.work / "do-worker.log"
        env = {"EDGE_PUBLISH_SECRET": SECRET, "ORIGIN_URL": f"http://127.0.0.1:{free_port()}"}
        self.proc = _start([_node_js(), "--no-warnings", str(bundle / "drill-host.mjs"),
                            str(bundle), str(self.port)], self.log, env=env)
        if not wait_for("the Node worker", lambda: self.objects() is not None, 60):
            raise RuntimeError(f"the Node worker did not start: {self.log.read_text()[-1500:]}")

    def objects(self) -> dict[str, list[str]] | None:
        status, _, body = http("GET", self.addr, "/__drill/objects")
        return json.loads(body) if status == 200 else None

    def get(self, host: str, path: str, headers: dict | None = None):
        return http("GET", self.addr, path, headers={"Host": host, **(headers or {})})

    def publish(self, body: bytes, secret: str = SECRET, timestamp: int | None = None):
        ts = int(time.time()) if timestamp is None else timestamp
        mac = hmac.new(secret.encode(), f"{ts}.".encode() + body, hashlib.sha256).hexdigest()
        return http("POST", self.addr, "/__autumn/edge/publish", body, headers={
            "x-autumn-edge-timestamp": str(ts), "x-autumn-edge-signature": f"v1={mac}"})


def _bundle(ctx) -> Path:
    """`autumn edge bundle --store durable-object --identity session`, once."""
    if "bundle" in ctx.notes:
        return ctx.notes["bundle"]
    out_dir = ctx.work / "edge-bundle"
    out = run([autumn(), "edge", "bundle", "--capsule", str(_capsule(ctx)), "--out", str(out_dir),
               "--origin", "http://127.0.0.1:9", "--store", "durable-object", "--identity",
               "session", "--shard", "subdomain", "--base-domain", BASE_DOMAIN, "--no-probe"],
              timeout=300)
    if out.returncode != 0:
        raise RuntimeError(f"autumn edge bundle failed: {out.stderr[-1500:]}")
    ctx.notes["bundle"] = out_dir
    return out_dir


def _worker(ctx) -> Worker:
    if "worker" not in ctx.notes:
        ctx.notes["worker"] = Worker(ctx, _bundle(ctx))
    return ctx.notes["worker"]


def _no_node():
    return SKIP, "Node 22 or later is not on PATH; the Durable Object stage needs it"


@check("act4do", "bundle_writes_the_durable_object_worker", needs_basin=True)
def bundle_writes_worker(ctx):
    """Entries 33, 34: the bundle has the store class, the publish route and session claims."""
    if _node_js() is None:
        return _no_node()
    bundle = _bundle(ctx)
    worker = (bundle / "worker.mjs").read_text()
    host = (bundle / "autumn-edge-host.mjs").read_text()
    wants = ["class AutumnEdgeStore extends DurableObject", "EDGE_PUBLISH_PATH",
             "sessionIdentity", f'BASE_DOMAIN = "{BASE_DOMAIN}"']
    missing = [w for w in wants if w not in worker]
    ok = not missing and '"session:"' in host and (bundle / "edge-capsule.wasm").exists()
    return ok, f"missing={missing} files={sorted(p.name for p in bundle.iterdir())}"


def publish_verdict(statuses: tuple[int, int, int], stations, objects) -> tuple[bool, str]:
    """Judge entry 34 by the worker's store, not by the target answer.

    `statuses` are the answers to the target POST with no token, a wrong
    token and the admin token. `objects` maps each worker object to its keys.
    The confluence also syncs in the background, so the answer can omit a
    station that the background sync sent first.
    """
    anonymous, wrong, status = statuses
    held = objects or {}
    missing = sorted(s for s in stations if s not in held.get(s, []))
    ok = (anonymous == 401 and wrong == 401 and status == 200 and objects is not None
          and len(stations) >= 6 and not missing)
    return ok, (f"no_token={anonymous} wrong_token={wrong} status={status} "
                f"stations={len(stations)} missing_from_worker={missing}")


@check("act4do", "origin_publish_is_accepted", needs_basin=True)
def origin_publish_accepted(ctx):
    """Entry 34: the plugin publisher signs each station view; the worker takes each one."""
    if _node_js() is None:
        return _no_node()
    basin = ctx.need_basin()
    worker = _worker(ctx)
    target = json.dumps({"url": f"http://{worker.addr}", "secret": SECRET})
    anonymous = basin.post("/api/edge/target", target)[0]
    wrong = basin.post("/api/edge/target", target, headers={ADMIN_HEADER: "wrong"})[0]
    status, _, body = basin.post("/api/edge/target", target,
                                 headers={ADMIN_HEADER: _seed(basin)["admin_token"]})
    stations = sorted(basin.report()["stations"])
    statuses = (anonymous, wrong, status)
    wait_for("every station view in the worker",
             lambda: publish_verdict(statuses, stations, worker.objects())[0], 30)
    ok, detail = publish_verdict(statuses, stations, worker.objects())
    return ok, f"{detail} answer={body[:300]!r}"


@check("act4do", "publish_is_refused_with_a_wrong_hmac_or_a_stale_timestamp", needs_basin=True)
def publish_refused(ctx):
    """Entry 34: a wrong secret or an old timestamp is a 401, and writes nothing."""
    if _node_js() is None:
        return _no_node()
    worker = _worker(ctx)

    def batch(key: str) -> bytes:
        return json.dumps({"shard": "drill", "version": 1,
                           "entries": [{"key": key, "value_b64": "eA=="}]}).encode()

    good = worker.publish(batch("good"))
    wrong = worker.publish(batch("wrong"), secret="not-the-secret")
    stale = worker.publish(batch("stale"), timestamp=int(time.time()) - 3600)
    keys = (worker.objects() or {}).get("drill", [])
    ok = (good[0] == 200 and wrong[0] == 401 and wrong[2] == b"bad signature\n"
          and stale[0] == 401 and b"stale" in stale[2] and keys == ["good"])
    return ok, f"good={good[0]} wrong={wrong[0]} {wrong[2]!r} stale={stale[0]} {stale[2]!r} keys={keys}"


@check("act4do", "one_object_per_station_by_subdomain", needs_basin=True)
def one_object_per_station(ctx):
    """Entry 34, R6: `<slug>.watershed.test` reads its own object; the origin is down."""
    if _node_js() is None:
        return _no_node()
    worker = _worker(ctx)
    objects = worker.objects() or {}
    stations = sorted(k for k in objects if k not in ("drill", "me"))
    own = all(objects[s] == [s] for s in stations)
    page = worker.get(f"alder.{BASE_DOMAIN}", "/s/alder")
    other = worker.get(f"alder.{BASE_DOMAIN}", "/s/birch")
    bare = worker.get(BASE_DOMAIN, "/s/alder")
    write = http("POST", worker.addr, "/s/alder/notes", "note=x",
                 headers={"Host": f"alder.{BASE_DOMAIN}", **FORM, "Accept": "text/html"})
    ok = (len(stations) >= 6 and own and page[0] == 200 and b"Alder" in page[2]
          and b'"@type":"Place"' in page[2] and page[1].get("vary") == "Accept"
          and other[0] == 200 and b"Birch" not in other[2]
          and bare[0] == 502 and write[0] == 502
          and not any("set-cookie" in r[1] for r in (page, other, bare, write)))
    return ok, (f"objects={objects} page={page[0]} other={other[0]} bare={bare[0]} "
                f"write={write[0]} {write[2][:40]!r}")


@check("act4do", "reader_page_reads_the_published_session", needs_basin=True)
def reader_reads_session(ctx):
    """Entry 33, I-6: a sign-in at the origin publishes the record; the edge serves the reader."""
    if _node_js() is None:
        return _no_node()
    basin = ctx.need_basin()
    worker = _worker(ctx)
    seed = _seed(basin)
    reader = seed["reader"]
    form = urllib.parse.urlencode({"user": reader, "password": seed["password"]})
    refused = http("POST", basin.addr, "/me/session",
                   urllib.parse.urlencode({"user": reader, "password": "wrong"}), headers=FORM)
    status, headers, _ = http("POST", basin.addr, "/me/session", form, headers=FORM)
    cookie = headers.get("set-cookie", "").split(";", 1)[0]
    published = wait_for("the session record", lambda: any(
        k.startswith("session:") for k in (worker.objects() or {}).get("me", [])), 30)
    host = f"me.{BASE_DOMAIN}"
    signed = worker.get(host, "/me/stations", {"Cookie": cookie})
    none = worker.get(host, "/me/stations")
    forged = worker.get(host, "/me/stations", {"Cookie": "autumn.sid=0000-forged"})
    elsewhere = worker.get(f"alder.{BASE_DOMAIN}", "/me/stations", {"Cookie": cookie})
    ok = (refused[0] == 401 and "set-cookie" not in refused[1]
          and status == 303 and cookie.startswith("autumn.sid=") and published
          and signed[0] == 200 and f"Signed in as <strong>{reader}</strong>".encode() in signed[2]
          and "set-cookie" not in signed[1]
          and none[0] == 502 and forged[0] == 502 and elsewhere[0] == 502)
    return ok, (f"wrong_password={refused[0]} login={status} published={published} signed={signed[0]} none={none[0]} "
                f"forged={forged[0]} other_shard={elsewhere[0]}")


@check("act4do", "worker_stops", needs_basin=True)
def worker_stops(ctx):
    """Stop the Node worker. The basin keeps running."""
    if "worker" in ctx.notes:
        stop(ctx.notes.pop("worker").proc)
    return ctx.need_basin().get("/api/basin")[0] == 200, "worker stopped; basin up"
