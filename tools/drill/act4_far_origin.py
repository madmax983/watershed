"""R15: the edge speed-up, measured with a far origin.

`autumn edge ttfb` without `--divergence-only` fails when the median TTFB
reduction is below 50 % or when a pair of answers differs. A real run puts
the edge and the origin in different regions. This drill has one host, so
a proxy adds a fixed delay to each chunk in each direction between the
probe and the origin. That is the stand-in for the distance. The edge node
serves the station pages from its own KV, so the delay is not on its lane.
"""

from __future__ import annotations

import socket
import threading
import time

from .act4_estuary import Node, _views
from .core import autumn, check, run

# One-way delay of the stand-in distance. 100 ms each way is a 200 ms round
# trip, near a link between two continents.
ONE_WAY_S = 0.1
ROUNDS = 20


class FarLink:
    """A TCP proxy to `upstream` that holds each chunk for `delay` seconds."""

    def __init__(self, upstream: tuple[str, int], delay: float):
        self.upstream = upstream
        self.delay = delay
        self.server = socket.create_server(("127.0.0.1", 0))
        self.addr = f"127.0.0.1:{self.server.getsockname()[1]}"
        self.closed = threading.Event()
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self) -> None:
        while not self.closed.is_set():
            try:
                near, _ = self.server.accept()
            except OSError:
                return
            try:
                far = socket.create_connection(self.upstream, timeout=10)
            except OSError:
                near.close()
                continue
            for src, dst in ((near, far), (far, near)):
                threading.Thread(target=self._pipe, args=(src, dst), daemon=True).start()

    def _pipe(self, src: socket.socket, dst: socket.socket) -> None:
        try:
            while chunk := src.recv(65536):
                # The stand-in for the distance, not a wait for a state.
                time.sleep(self.delay)
                dst.sendall(chunk)
        except OSError:
            pass
        finally:
            for s in (src, dst):
                try:
                    s.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass

    def close(self) -> None:
        self.closed.set()
        self.server.close()


def reduction_verdict(returncode: int, stdout: str) -> tuple[bool, str]:
    """Pass on exit 0, which needs a reduction of 50 % or more and no divergence."""
    tail = "\n".join(stdout.strip().splitlines()[-6:])
    return returncode == 0, f"exit={returncode}\n{tail}"


@check("act4", "ttfb_reduction_with_a_far_origin", needs_basin=True)
def far_origin(ctx):
    """R15: `autumn edge ttfb` reports the reduction and zero divergences."""
    basin = ctx.need_basin()
    host, port = basin.addr.rsplit(":", 1)
    link = FarLink((host, int(port)), ONE_WAY_S)
    node = None
    try:
        origin = f"http://{link.addr}"
        node = Node(ctx, "node-far", origin, _views(basin), True)
        args = [autumn(), "edge", "ttfb", "--edge", f"http://{node.addr}", "--origin", origin,
                "--rounds", str(ROUNDS)]
        for slug in sorted(node.kv):
            args += ["--path", f"/s/{slug}"]
        out = run(args, timeout=600)
        ok, detail = reduction_verdict(out.returncode, out.stdout)
        return ok, f"{detail}{out.stderr[-600:]} (one way {ONE_WAY_S * 1000:.0f} ms)"
    finally:
        if node is not None:
            node.stop()
        link.close()
