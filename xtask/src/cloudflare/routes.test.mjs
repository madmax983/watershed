import assert from "node:assert/strict";
import { test } from "node:test";
import { permitsWrite, route } from "./routes.mjs";

const stations = new Set(["alder", "birch"]);

test("station and reader paths select the same shards as the origin publisher", () => {
  assert.deepEqual(route("GET", "/s/alder", stations), { shard: "alder" });
  assert.deepEqual(route("HEAD", "/s/birch", stations), { shard: "birch" });
  assert.deepEqual(route("POST", "/s/alder/notes", stations), { shard: "alder" });
  assert.deepEqual(route("POST", "/me/session", stations), { shard: "me" });
  assert.deepEqual(route("GET", "/me/stations", stations), { shard: "me" });
  assert.deepEqual(route("GET", "/_autumn/csrf", stations), { shard: null });
});

test("reader writes require the browser origin while reads stay public", () => {
  const url = "https://watershed.example/me/session";
  assert.equal(permitsWrite(new Request(url)), true);
  assert.equal(permitsWrite(new Request(url, { method: "POST" })), false);
  assert.equal(permitsWrite(new Request(url, { method: "POST", headers: { origin: "https://cross.example" } })), false);
  assert.equal(permitsWrite(new Request(url, { method: "POST", headers: { origin: "https://watershed.example" } })), true);
});

test("the Worker drops paths outside the reader surface", () => {
  assert.equal(route("GET", "/console", stations), null);
  assert.equal(route("POST", "/api/edge/target", stations), null);
  assert.equal(route("GET", "/s/unknown", stations), null);
  assert.equal(route("GET", "/s/alder/notes", stations), null);
  assert.equal(route("POST", "/static/x", stations), null);
  assert.equal(route("POST", "/s/alder", stations), null);
});
