import capsule from "./edge-capsule.wasm";
import {
  EDGE_PUBLISH_PATH,
  createEdgeGateway,
  durableObjectKv,
  durableObjectSessions,
  handlePublish,
  sessionIdentity,
} from "./autumn-edge-host.mjs";
import { permitsWrite, route } from "./routes.mjs";
import { stations } from "./stations.mjs";

export { AutumnEdgeStore } from "./worker.mjs";

function originFetch(base, secret) {
  return async (request) => {
    const incoming = new URL(request.url);
    const target = new URL(base);
    target.pathname = incoming.pathname;
    target.search = incoming.search;
    const headers = new Headers(request.headers);
    headers.delete("host");
    headers.set("x-watershed-edge-origin", secret);
    try {
      return await fetch(new Request(target, request), { headers, redirect: "manual" });
    } catch {
      return new Response("bad gateway\n", { status: 502 });
    }
  };
}

let gateway;

export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname;
    if (path === EDGE_PUBLISH_PATH) {
      return handlePublish(request, { secret: env.EDGE_PUBLISH_SECRET, namespace: env.EDGE_STORE });
    }
    if (request.method === "GET" && path === "/") {
      return new Response(null, { status: 302, headers: { location: "/me/stations" } });
    }
    if (!route(request.method, path, stations) || request.headers.has("upgrade")) {
      return new Response("not found\n", { status: 404 });
    }
    if (!permitsWrite(request)) {
      return new Response("write requires this origin\n", { status: 403 });
    }
    if (!env.ORIGIN_URL || !env.EDGE_ORIGIN_SECRET) {
      return new Response("origin configuration missing\n", { status: 503 });
    }
    const shardOf = (r) => route(r.method, new URL(r.url).pathname, stations)?.shard;
    gateway ??= createEdgeGateway({
      capsule,
      origin: originFetch(env.ORIGIN_URL, env.EDGE_ORIGIN_SECRET),
      kvFor(r) {
        const shard = shardOf(r);
        return shard ? durableObjectKv(env.EDGE_STORE, shard) : null;
      },
      identity: sessionIdentity({
        cookieName: "autumn.sid",
        sessionsFor(r) {
          return shardOf(r) === "me" ? durableObjectSessions(env.EDGE_STORE, "me") : null;
        },
      }),
      clientIp: (r) => r.headers.get("cf-connecting-ip"),
    });
    const { response, lane } = await gateway.handle(request);
    const headers = new Headers(response.headers);
    headers.set("x-watershed-lane", lane);
    return new Response(response.body, { status: response.status, statusText: response.statusText, headers });
  },
};
