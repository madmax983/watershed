/** Return the published shard for a supported reader request. */
export function route(method, path, stations) {
  const read = method === "GET" || method === "HEAD";
  if ((read && path === "/me/stations") || (method === "POST" && path === "/me/session")) {
    return { shard: "me" };
  }
  if (read && (path.startsWith("/static/") || path === "/_autumn/csrf")) {
    return { shard: null };
  }
  const station = /^\/s\/([a-z0-9-]+)(\/notes)?$/.exec(path);
  if (station && stations.has(station[1]) && (station[2] ? method === "POST" : read)) {
    return { shard: station[1] };
  }
  return null;
}

/** Reader writes must carry the browser origin of the Worker. */
export function permitsWrite(request) {
  return request.method !== "POST" || request.headers.get("origin") === new URL(request.url).origin;
}
