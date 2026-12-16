"""Act 2, PITCH row 20: `[http.client.base_urls]` makes a named client call
over iroh."""

from __future__ import annotations

import json

from .core import cargo_test, check, wait_for

PKG = "watershed-confluence"
TEST = "named_client"
NAMED = ["a_named_client_reaches_a_listed_station_and_nothing_else"]
GATE = "is not a peer this app named"


def _whoami(basin, name: str) -> dict:
    status, _, body = basin.get(f"/api/whoami/{name}")
    if status != 200:
        return {"status": status}
    return json.loads(body)


@check("act2", "base_urls_client_over_iroh", needs_basin=True)
def base_urls_client_over_iroh(ctx):
    """Entry 20: the confluence's named client reaches a listed station by
    its `[http.client.base_urls]` alias, over iroh. A process in neither
    base_urls nor allowed_peers is refused by the iroh client gate."""
    basin = ctx.need_basin()
    confluence = basin.plan()["confluence"]["id"]
    seen: dict[str, dict] = {}

    def alder_answers() -> bool:
        seen["alder"] = _whoami(basin, "alder")
        return seen["alder"].get("ok") is True

    live = wait_for("alder to answer the named client", alder_answers, 90)
    alder = seen.get("alder", {})
    live = live and alder.get("via") == "base_urls" and alder.get("url") == "/whoami" \
        and alder.get("detail") == confluence
    stranger = _whoami(basin, "stranger")
    live = live and stranger.get("via") == "absolute" and stranger.get("ok") is False \
        and GATE in str(stranger.get("detail", ""))
    # The real-process test must run and pass; zero tests run is a failure.
    ok, detail = cargo_test(ctx, PKG, TEST).require(NAMED, "entry 20")
    return live and ok, f"live: alder={alder} stranger={stranger}; {detail}"
