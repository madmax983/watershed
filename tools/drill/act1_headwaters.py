"""Act 1, headwaters: the UI crate, the preview, the story gallery and schema.org.

Each check names the 0.12.0 changelog entries it covers.
"""

from __future__ import annotations

import json
import re
import signal
import tempfile
from pathlib import Path

from .core import (ROOT, SKIP, TARGET, autumn, cargo, check, clean_env, free_port, http,
                   port_is_free, run, spawn, stop, wait_for)

REGISTRY = Path.home() / ".cargo" / "registry" / "src" / "index.crates.io-1949cf8c6b5b557f"
AUTUMN_UI_SRC = REGISTRY / "autumn-ui-0.12.0"
HEADWATERS = ROOT / "crates" / "watershed-headwaters"
FIXTURES = ["gauge-card", "station-page", "station-page-empty", "river-map", "console-shell"]
DEV_UI_ADDR = "127.0.0.1:7879"  # [dev] ui_addr in crates/watershed-headwaters/autumn.toml


def _build(ctx) -> str | None:
    """Build the Act 1 binaries once. None on success, else the error tail."""
    if "act1_built" not in ctx.notes:
        out = cargo(["build", "-q", "-p", "watershed-headwaters", "-p", "watershed-ui"])
        ctx.notes["act1_built"] = None if out.returncode == 0 else out.stderr[-1500:]
    return ctx.notes["act1_built"]


class _App:
    """The headwaters binary on a free port, stopped on exit."""

    def __init__(self, ctx, stories: bool = True):
        self.addr = f"127.0.0.1:{free_port()}"
        env = clean_env("AUTUMN_")
        env.update({
            "AUTUMN_MANIFEST_DIR": str(HEADWATERS),
            "AUTUMN_SERVER__HOST": "127.0.0.1",
            "AUTUMN_SERVER__PORT": self.addr.rsplit(":", 1)[1],
            "AUTUMN_STORIES__ENABLED": str(stories).lower(),
        })
        log = Path(tempfile.mkstemp(prefix="headwaters-", suffix=".log", dir=ctx.work)[1])
        self.proc = spawn([str(TARGET / "debug" / "watershed-headwaters")], log, env)
        self.up = wait_for("headwaters", lambda: http("GET", self.addr, "/")[0] == 200, 60)

    def get(self, path: str, **kw):
        return http("GET", self.addr, path, **kw)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        stop(self.proc)


class _Preview:
    """The watershed-ui preview binary on a free port, stopped on exit."""

    def __init__(self, ctx, static_dir: Path | None):
        self.addr = f"127.0.0.1:{free_port()}"
        env = clean_env("AUTUMN_UI_", "AUTUMN_DEV_")
        env["AUTUMN_UI_ADDR"] = self.addr
        if static_dir is not None:
            env["AUTUMN_UI_STATIC_DIR"] = str(static_dir)
        log = Path(tempfile.mkstemp(prefix="preview-", suffix=".log", dir=ctx.work)[1])
        self.proc = spawn([str(TARGET / "debug" / "watershed-ui-preview")], log, env)
        self.up = wait_for("preview", lambda: http("GET", self.addr, "/")[0] == 200, 30)

    def get(self, path: str, **kw):
        return http("GET", self.addr, path, **kw)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        stop(self.proc)


def _demo(ctx) -> Path | None:
    """`autumn new demo --ui` in a temp dir, made once per drill."""
    if "act1_demo" not in ctx.notes:
        base = Path(tempfile.mkdtemp(prefix="act1-new-", dir=ctx.work))
        out = run([autumn(), "new", "demo", "--ui"], cwd=base, timeout=120)
        ctx.notes["act1_demo"] = (base / "demo", out)
    return ctx.notes["act1_demo"]


def _test(package: str, target: str, *filters: str):
    args = ["test", "-q", "-p", package, "--test", target]
    if filters:
        args += ["--", *filters]
    out = cargo(args)
    passed = re.findall(r"test result: ok\. (\d+) passed", out.stdout)
    # cargo exits 0 when a name filter matches no test, so count the tests.
    ran = sum(int(n) for n in passed)
    return out.returncode == 0 and ran > 0, (
        f"exit={out.returncode} passed={passed} {out.stderr[-600:] if out.returncode else ''}")


@check("act1", "ui_crate_has_no_autumn_web")
def ui_has_no_autumn_web(ctx):
    """Entry 43: watershed-ui depends on autumn-ui and maud, never on autumn-web.

    Boundary: for wasm32 (the edge capsule) autumn-ui has no preview feature.
    """
    native = cargo(["tree", "-p", "watershed-ui", "-e", "normal", "--prefix", "none"])
    wasm = cargo(["tree", "-p", "watershed-ui", "-e", "normal", "--prefix", "none",
                  "--target", "wasm32-wasip1", "-f", "{p} [{f}]"])
    names = {line.split(" ")[0] for line in native.stdout.splitlines() if line}
    ui_line = next((l for l in wasm.stdout.splitlines() if l.startswith("autumn-ui ")), "")
    ok = (native.returncode == 0 and "autumn-ui" in names and "autumn-web" not in names
          and wasm.returncode == 0 and ui_line and "preview" not in ui_line)
    return bool(ok), f"autumn-web in tree={'autumn-web' in names}; wasm32: {ui_line!r}"


@check("act1", "tokens_have_aa_contrast")
def token_contrast(ctx):
    """Entry 43: tokens::inspect reads the design tokens; Watershed text colours pass AA."""
    return _test("watershed-ui", "tokens")


@check("act1", "catalogue_check_passes_and_sees_the_seeded_fault")
def catalogue_check(ctx):
    """Entries 49, 46: check::catalogue passes the real catalogue and reports each seeded fault.

    The Act 1 failure: `gauge-undrawn` uses a class with no rule in a linked
    stylesheet, and the check reports exactly that one problem.
    """
    return _test("watershed-ui", "catalogue")


@check("act1", "preview_serves_fixtures_mocks_and_policy")
def preview_tests(ctx):
    """Entry 50: Preview serves the index, fixtures, static files, mocks, the CSP, live reload."""
    return _test("watershed-ui", "preview")


@check("act1", "preview_binary_reads_its_env")
def preview_binary(ctx):
    """Entry 54: the one-line binary (preview::run, Preview::from_env) serves on AUTUMN_UI_ADDR.

    Boundary: without AUTUMN_UI_STATIC_DIR the app's own sheets are 404.
    """
    if err := _build(ctx):
        return False, err
    source = (ROOT / "crates" / "watershed-ui" / "src" / "bin" / "preview.rs").read_text()
    body_lines = [l for l in source.splitlines() if "preview::run(" in l]
    with _Preview(ctx, ROOT / "crates" / "watershed-ui" / "static") as p:
        index = p.get("/")
        listed = [f for f in FIXTURES if f"/_autumn/ui/fixtures/{f}".encode() in index[2]]
        page = p.get("/_autumn/ui/fixtures/station-page")
        tokens = p.get("/static/css/autumn-tokens.css")
        mock = p.get("/console/map")
        with_dir = (p.up, index[0], page[0], tokens[0], mock[0])
    with _Preview(ctx, None) as bare:
        without_dir = (bare.up, bare.get("/static/css/autumn-tokens.css")[0])
    ok = (with_dir == (True, 200, 200, 200, 200) and listed == FIXTURES
          and without_dir == (True, 404) and len(body_lines) == 1)
    return ok, f"with dir={with_dir} listed={len(listed)}/{len(FIXTURES)} without dir={without_dir}"


@check("act1", "story_gallery_lists_every_fixture")
def story_gallery(ctx):
    """Entry 44: StoryGallery::catalogue adds each fixture as ui-<id>; pages link the shell CSS.

    Boundary: with [stories] enabled = false, /_stories is 404.
    """
    if err := _build(ctx):
        return False, err
    with _App(ctx, stories=True) as app:
        status, _, index = app.get("/_stories")
        missing = [f for f in FIXTURES if f"/_stories/ui-{f}".encode() not in index]
        pages = {f: app.get(f"/_stories/ui-{f}/page") for f in FIXTURES}
        bad = [f for f, (s, _, b) in pages.items() if s != 200 or b"/static/css/watershed.css" not in b]
        up = app.up
    with _App(ctx, stories=False) as off:
        off_status = off.get("/_stories")[0]
    ok = up and status == 200 and not missing and not bad and off_status == 404
    return ok, f"index={status} missing={missing} bad pages={bad} stories off={off_status}"


@check("act1", "schema_org_audit_passes_on_the_pages")
def schema_org_audit(ctx):
    """Entries 5, 7: autumn schema-org audit passes the live station (Place) and reading (Dataset) pages.

    --strict fails on the missing-recommended warnings, which the plain run lists.
    """
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    if err := _build(ctx):
        return False, err
    with _App(ctx) as app:
        urls = [f"http://{app.addr}/s/cedar", f"http://{app.addr}/s/cedar/readings/0"]
        plain = run([autumn(), "schema-org", "audit", "--format", "json", *urls], timeout=120)
        strict = run([autumn(), "schema-org", "audit", "--strict", *urls], timeout=120)
    try:
        report = json.loads(plain.stdout)
    except json.JSONDecodeError:
        return False, f"exit={plain.returncode} {plain.stdout[:300]} {plain.stderr[:300]}"
    types = sorted(set(re.findall(r'"(Place|Dataset)"', plain.stdout)))
    errors = len(re.findall(r'"severity":\s*"error"', plain.stdout))
    ok = plain.returncode == 0 and types == ["Dataset", "Place"] and errors == 0 \
        and strict.returncode == 1
    return ok, (f"audit exit={plain.returncode} types={types} errors={errors} "
                f"strict exit={strict.returncode} keys={list(report)[:4] if isinstance(report, dict) else type(report).__name__}")


@check("act1", "json_ld_pages_and_escaping")
def json_ld(ctx):
    """Entry 5: JsonLd builds the Place and Dataset nodes; a hostile name stays escaped.

    The UI crate's serde_json node equals the JsonLd node (the capsule uses it).
    """
    return _test("watershed-headwaters", "act1", "pages::")


@check("act1", "schema_org_cli_vocabulary")
def schema_org_cli(ctx):
    """Entry 7: list, show and audit, with each exit code.

    Finding F-8: `Observation` is not in the vocabulary. Audit gives only an
    unknown-type notice for it, so the node is not checked.
    """
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    work = Path(tempfile.mkdtemp(prefix="act1-audit-", dir=ctx.work))

    def page(name: str, node: dict) -> str:
        path = work / f"{name}.html"
        path.write_text('<html><head><script type="application/ld+json">'
                        f"{json.dumps(node)}</script></head><body></body></html>")
        return str(path)

    ctxless = page("no-context", {"@type": "Place", "name": "Cedar"})
    warn = page("warning", {"@context": "https://schema.org", "@type": "Place", "name": "Cedar"})
    obs = page("observation", {"@context": "https://schema.org", "@type": "Observation",
                               "name": "Cedar 84 cm"})
    results = {
        "list": run([autumn(), "schema-org", "list"]),
        "show Place": run([autumn(), "schema-org", "show", "Place"]),
        "show Nope": run([autumn(), "schema-org", "show", "Nope"]),
        "audit no @context": run([autumn(), "schema-org", "audit", ctxless]),
        "audit warning": run([autumn(), "schema-org", "audit", warn]),
        "audit --strict warning": run([autumn(), "schema-org", "audit", "--strict", warn]),
        "audit Observation": run([autumn(), "schema-org", "audit", "--strict", obs]),
    }
    want = {"list": 0, "show Place": 0, "show Nope": 1, "audit no @context": 1,
            "audit warning": 0, "audit --strict warning": 1, "audit Observation": 0}
    got = {k: v.returncode for k, v in results.items()}
    listed = "Place" in results["list"].stdout and "Observation" not in results["list"].stdout
    notice = "unknown-type" in results["audit Observation"].stdout
    ok = got == want and listed and notice
    return ok, f"exits={got} Place listed, Observation not={listed} unknown-type notice={notice}"


@check("act1", "scaffold_schema_org_place_and_observation")
def scaffold_schema_org(ctx):
    """Entry 6: generate scaffold --schema-org Place works; Observation fails with a hint.

    Finding F-8: the Observation error has no "did you mean"; the hint is to run
    `autumn schema-org list`. A near miss (`Plac`) gets "Did you mean `Place`?".
    """
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    demo, made = _demo(ctx)
    if made.returncode != 0:
        return False, f"autumn new failed: {made.stderr[-400:]}"
    base = [autumn(), "generate", "scaffold"]
    place = run([*base, "Station", "name:String", "latitude:f64", "longitude:f64",
                 "--schema-org", "Place", "--dry-run"], cwd=demo)
    obs = run([*base, "Reading", "stage_cm:i32", "--schema-org", "Observation", "--dry-run"],
              cwd=demo)
    near = run([*base, "Reading", "stage_cm:i32", "--schema-org", "Plac", "--dry-run"], cwd=demo)
    obs_text = obs.stdout + obs.stderr
    ok = (place.returncode == 0 and "Would create" in place.stdout
          and obs.returncode == 1 and "schema-org list" in obs_text
          and near.returncode == 1 and "Did you mean `Place`" in near.stdout + near.stderr)
    return ok, (f"Place={place.returncode} Observation={obs.returncode} "
                f"hint={obs_text.strip()[:160]!r} Plac={near.returncode}")


@check("act1", "fingerprinted_urls_serve_the_same_bytes")
def fingerprinted(ctx):
    """Entry 45: Fingerprinted gives hashed /static URLs; the hashed URL serves the file.

    Boundary: a path outside /static is not hashed; in a debug build an app
    file keeps its bare path (finding: hashes need a release manifest).
    """
    if err := _build(ctx):
        return False, err
    with _App(ctx) as app:
        _, _, page = app.get("/")
        hashed = re.search(rb'src="(/static/js/htmx\.min\.[0-9a-f]{8}\.js)"', page)
        plain_css = b'href="/static/css/watershed.css"' in page
        if not hashed:
            return False, f"no hashed htmx URL in the index page: {page[:300]!r}"
        status, headers, body = app.get(hashed.group(1).decode())
    vendor = (AUTUMN_UI_SRC / "vendor" / "htmx.min.js").read_bytes()
    unit_ok, unit = _test("watershed-headwaters", "act1", "assets::")
    ok = status == 200 and body == vendor and "immutable" in headers.get("cache-control", "") \
        and plain_css and unit_ok
    return ok, f"{hashed.group(1).decode()} -> {status} same bytes={body == vendor} css bare={plain_css}; {unit}"


@check("act1", "document_and_shell_stylesheets")
def stylesheets(ctx):
    """Entry 46: Document::stylesheets and Catalogue::shell_stylesheets list the shell sheets."""
    return _test("watershed-ui", "catalogue", "stylesheets")


@check("act1", "scripts_equal_the_served_bytes")
def scripts_equal(ctx):
    """Entry 51: the app and the preview serve the autumn-ui script bytes, and the default CSP."""
    if err := _build(ctx):
        return False, err
    scripts = {
        "/static/js/htmx.min.js": "htmx.min.js",
        "/static/js/sse.js": "sse.js",
        "/static/js/idiomorph.min.js": "idiomorph.min.js",
        "/static/js/autumn-htmx-csrf.js": None,
        "/static/js/autumn-theme.js": "autumn-theme.js",
        "/static/js/autumn-csrf.js": "autumn-csrf.js",
    }
    differ = []
    with _App(ctx) as app, _Preview(ctx, None) as preview:
        for path, name in scripts.items():
            a, p = app.get(path), preview.get(path)
            # htmx-csrf is built in autumn-ui's source, not vendored: compare app to preview.
            vendor = (AUTUMN_UI_SRC / "vendor" / name).read_bytes() if name else a[2]
            if not (a[0] == p[0] == 200 and a[2] == p[2] == vendor and vendor):
                differ.append((path, a[0], p[0]))
        app_csp = app.get("/s/cedar")[1].get("content-security-policy")
        preview_csp = preview.get("/")[1].get("content-security-policy")
    ok = not differ and app_csp is not None and app_csp == preview_csp
    return ok, f"differ={differ} same CSP={app_csp == preview_csp}"


@check("act1", "new_ui_registers_the_gallery")
def new_ui(ctx):
    """Entry 47: autumn new --ui adds <name>-ui, registers its catalogue, turns on /_stories in dev."""
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    demo, made = _demo(ctx)
    if made.returncode != 0:
        return False, made.stderr[-400:]
    main = (demo / "src" / "main.rs").read_text()
    toml = (demo / "autumn.toml").read_text()
    cargo_toml = (demo / "Cargo.toml").read_text()
    registers = "StoryGallery::builtin().catalogue(demo_ui::catalogue())" in main
    stories = re.search(r"\[profile\.dev\.stories\]\s*\nenabled = true", toml) is not None
    member = 'members = ["demo-ui"]' in cargo_toml and (demo / "demo-ui" / "src" / "main.rs").exists()
    return registers and stories and member, f"registers={registers} dev stories={stories} member={member}"


@check("act1", "generate_and_destroy_ui")
def generate_destroy(ctx):
    """Entry 48: generate ui adds a component that builds and passes its check; destroy ui removes it.

    Boundary: --dry-run writes nothing.
    """
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    demo, made = _demo(ctx)
    if made.returncode != 0:
        return False, made.stderr[-400:]
    comp = demo / "demo-ui" / "src" / "components"
    before = (comp / "mod.rs").read_text()
    dry = run([autumn(), "generate", "ui", "gauge", "--dry-run"], cwd=demo)
    dry_clean = not (comp / "gauge.rs").exists()
    gen = run([autumn(), "generate", "ui", "gauge"], cwd=demo)
    made_file = (comp / "gauge.rs").exists()
    build = run(["cargo", "test", "-q", "-p", "demo-ui"], cwd=demo,
                env={"CARGO_TARGET_DIR": str(TARGET)}, timeout=1800)
    gone = run([autumn(), "destroy", "ui", "gauge"], cwd=demo)
    restored = not (comp / "gauge.rs").exists() and (comp / "mod.rs").read_text() == before
    ok = (dry.returncode == 0 and dry_clean and gen.returncode == 0 and made_file
          and build.returncode == 0 and gone.returncode == 0 and restored)
    return ok, (f"dry={dry.returncode}/{dry_clean} generate={gen.returncode}/{made_file} "
                f"cargo test demo-ui={build.returncode} destroy={gone.returncode}/{restored} "
                f"{build.stderr[-300:] if build.returncode else ''}")


@check("act1", "dev_ui_serves_the_preview")
def dev_ui(ctx):
    """Entry 53: autumn dev --ui builds watershed-ui and serves the preview with its mocks.

    It reads [dev] ui_package and ui_addr from crates/watershed-headwaters/autumn.toml.
    """
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    port = int(DEV_UI_ADDR.rsplit(":", 1)[1])
    if not port_is_free(port):
        return SKIP, f"{DEV_UI_ADDR} (the [dev] ui_addr) is in use by another process"
    log = Path(tempfile.mkstemp(prefix="dev-ui-", suffix=".log", dir=ctx.work)[1])
    env = clean_env("AUTUMN_")
    env["CARGO_TARGET_DIR"] = str(TARGET)
    proc = spawn([autumn(), "dev", "--ui", "-p", "watershed-headwaters"], log, env, cwd=ROOT)
    try:
        up = wait_for("dev --ui", lambda: http("GET", DEV_UI_ADDR, "/")[0] == 200, 900, 1.0)
        index = http("GET", DEV_UI_ADDR, "/")
        fixture = http("GET", DEV_UI_ADDR, "/_autumn/ui/fixtures/gauge-card")[0]
        mock = http("GET", DEV_UI_ADDR, "/console/map")[0]
        sheet = http("GET", DEV_UI_ADDR, "/static/css/watershed.css")[0]
    finally:
        stop(proc, signal.SIGINT, timeout=30)
    gone = wait_for("the preview to stop", lambda: http("GET", DEV_UI_ADDR, "/")[0] == 0, 30)
    listed = all(f"/_autumn/ui/fixtures/{f}".encode() in index[2] for f in FIXTURES)
    ok = up and listed and (fixture, mock, sheet) == (200, 200, 200) and gone
    return ok, (f"up={up} listed={listed} fixture={fixture} mock={mock} sheet={sheet} "
                f"stopped={gone} log={log.read_text()[-300:]!r}")
