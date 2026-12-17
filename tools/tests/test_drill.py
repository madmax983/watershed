"""Unit tests for the drill runner and the verdicts of its checks.

Run: `python3 -m unittest discover -s tools/tests -t .`

These tests start no basin. A fake basin gives each check the answers that
a broken build would give, and the test asks: does the check see it?
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from tools.drill import __main__ as runner
from tools.drill import (act1_headwaters, act2_basin, act3_drought, act4_estuary, act6_canary,
                         act7_gauge_reader, core, ridealong)

STRANGER_ID = "a" * 64


def quick_wait(_what, ok, deadline=0.0, every=0.0):
    """`wait_for` without the wait: one poll."""
    try:
        return bool(ok())
    except Exception:  # noqa: BLE001 - as wait_for does
        return False


class FakeBasin:
    """The parts of `core.Basin` that the act2 and act3 checks call."""

    def __init__(self, report=None, plan=None, posts=None, gets=None):
        self._report = report or {}
        self._plan = plan or {}
        self.posts = posts or {}
        self.gets = gets or {}
        self.posted: list[str] = []

    def report(self):
        return self._report

    def plan(self):
        return self._plan

    def post(self, path, body=None, **_kw):
        self.posted.append(path)
        answer = self.posts.get((path, body), self.posts.get(path, (200, {}, b"")))
        return answer() if callable(answer) else answer

    def get(self, path, **_kw):
        answer = self.gets.get(path, (404, {}, b""))
        return answer() if callable(answer) else answer


def ctx_with(basin) -> core.Context:
    return core.Context(work=Path(tempfile.mkdtemp()), basin=basin)


def stranger_basin(refusals, confluence):
    report = {"stranger_running": True, "refusals": refusals, "stations": {},
              "members": confluence}
    return FakeBasin(report=report, plan={"stranger": {"id": STRANGER_ID}})


EIGHT = [f"m{i} alive" for i in range(7)] + ["confluence alive"]
STATION_NAMES = ("alder", "birch", "cedar", "dunlin", "elm", "fen")
SEVEN_REFUSALS = {f"m{i}": 2 for i in range(7)}


def seven_views(**changed):
    """The /basin views of the six stations and the standby, all with eight members."""
    views = {name: {"members": EIGHT} for name in STATION_NAMES + ("standby",)}
    views.update(changed)
    return {k: v for k, v in views.items() if v is not None}


class StrangerCheck(unittest.TestCase):
    """R2, I-1: act2.stranger_is_refused_and_counted."""

    def run_check(self, refusals, views, confluence=EIGHT):
        basin = stranger_basin(refusals, confluence)
        seen = {}

        def member_views(_b, standby=False):
            seen["standby"] = standby
            return views

        with mock.patch.object(act2_basin, "wait_for", quick_wait), \
                mock.patch.object(act2_basin, "_member_views", member_views):
            out = act2_basin.stranger_refused(ctx_with(basin))
        self.assertTrue(seen.get("standby"), "the check reads the standby's view")
        return out

    def test_a_stranger_in_a_member_list_fails(self):
        views = seven_views(alder={"members": EIGHT[:7] + ["stranger alive"]})
        ok, detail = self.run_check(SEVEN_REFUSALS, views)
        self.assertFalse(ok, detail)

    def test_one_refusal_of_seven_is_not_enough(self):
        refusals = {f"m{i}": 0 for i in range(7)} | {"m0": 1}
        ok, detail = self.run_check(refusals, seven_views())
        self.assertFalse(ok, detail)

    def test_a_ninth_member_fails(self):
        views = seven_views(alder={"members": EIGHT + ["other alive"]})
        ok, detail = self.run_check(SEVEN_REFUSALS, views)
        self.assertFalse(ok, detail)

    def test_a_stranger_in_the_confluence_view_fails(self):
        ok, detail = self.run_check(SEVEN_REFUSALS, seven_views(),
                                    confluence=EIGHT[:7] + ["stranger alive"])
        self.assertFalse(ok, detail)
        self.assertIn("confluence", detail)

    def test_a_confluence_view_with_seven_members_fails(self):
        ok, detail = self.run_check(SEVEN_REFUSALS, seven_views(), confluence=EIGHT[:7])
        self.assertFalse(ok, detail)

    def test_a_stranger_in_the_standby_view_fails(self):
        views = seven_views(standby={"members": EIGHT[:7] + ["stranger alive"]})
        ok, detail = self.run_check(SEVEN_REFUSALS, views)
        self.assertFalse(ok, detail)
        self.assertIn("standby", detail)

    def test_a_standby_that_does_not_answer_fails(self):
        ok, detail = self.run_check(SEVEN_REFUSALS, seven_views(standby=None))
        self.assertFalse(ok, detail)

    def test_a_station_that_does_not_answer_fails(self):
        ok, detail = self.run_check(SEVEN_REFUSALS, seven_views(fen=None))
        self.assertFalse(ok, detail)

    def test_seven_refusals_and_eight_members_everywhere_pass(self):
        ok, detail = self.run_check(SEVEN_REFUSALS, seven_views())
        self.assertTrue(ok, detail)


class UnlistedDialCheck(unittest.TestCase):
    """I-3: act2.call_to_unlisted_peer_fails."""

    def run_check(self, bad_answer):
        good = json.dumps({"ok": True, "detail": "200"}).encode()
        bad = json.dumps(bad_answer).encode()

        def dial(_path, body=None, **_kw):
            return (200, {}, bad if '"stranger"' in body else good)

        basin = FakeBasin(report={"stations": {"alder": {}, "birch": {}}})
        basin.post = dial
        return act2_basin.unlisted_dial(ctx_with(basin))

    def test_a_failure_at_the_callee_is_not_the_client_gate(self):
        ok, detail = self.run_check({"ok": False, "detail": "connection lost: no ALPN"})
        self.assertFalse(ok, detail)

    def test_the_client_gate_error_passes(self):
        answer = {"ok": False, "detail": f"iroh://{STRANGER_ID}: is not a peer this app named"}
        ok, detail = self.run_check(answer)
        self.assertTrue(ok, detail)


class Matrix(unittest.TestCase):
    """R11: the PITCH matrix gate."""

    def named(self, names):
        return mock.patch.object(runner, "pitch_checks", lambda: names)

    def test_a_named_check_that_is_not_registered_fails_in_a_partial_run(self):
        with self.named({"act9.renamed_away": [4]}):
            res = runner.matrix_result([], full=False)
        self.assertEqual(res.status, "fail", res.detail)
        self.assertIn("act9.renamed_away", res.detail)

    def test_a_selected_named_check_with_no_result_fails(self):
        registered = next(c.name for c in core.REGISTRY if c.stage == "act2")
        with self.named({registered: [17]}):
            res = runner.matrix_result([], full=False, selected={registered})
        self.assertEqual(res.status, "fail", res.detail)

    def test_an_unselected_registered_check_is_not_judged_in_a_partial_run(self):
        registered = next(c.name for c in core.REGISTRY if c.stage == "act2")
        with self.named({registered: [17]}):
            res = runner.matrix_result([], full=False, selected=set())
        self.assertEqual(res.status, "pass", res.detail)

    def test_merged_runs_are_judged_in_full(self):
        a, b = sorted({c.name for c in core.REGISTRY})[:2]
        with tempfile.TemporaryDirectory() as tmp:
            one, two = Path(tmp, "one.json"), Path(tmp, "two.json")
            one.write_text(json.dumps([{"name": a, "status": "pass", "detail": "", "seconds": 0},
                                       {"name": "matrix.pitch_checks_passed", "status": "pass",
                                        "detail": "", "seconds": 0}]))
            two.write_text(json.dumps([{"name": b, "status": "pass", "detail": "", "seconds": 0}]))
            merged = runner.merge_results([one, two])
        self.assertEqual(sorted(r.name for r in merged), sorted([a, b]))
        with self.named({a: [1], b: [2]}):
            self.assertEqual(runner.matrix_result(merged, full=True).status, "pass")
        with self.named({a: [1], b: [2], "act1.not_in_either_run": [3]}):
            self.assertEqual(runner.matrix_result(merged, full=True).status, "fail")


class MatrixWaivers(unittest.TestCase):
    """R11: a substitute row is a waiver, not a pass."""

    def test_pitch_names_rows_10_and_18_as_substitutes(self):
        self.assertEqual(runner.pitch_substitutes(), [10, 18])

    def test_the_parser_reads_only_the_substitutes_bullets(self):
        text = ("## Partial checks\n\n### Substitutes\n\nIntro.\n\n- 10: one\n  more 3\n"
                "- 18: two\n\n### Parts with no check\n\n- 1: three\n- 33, 34: four\n")
        self.assertEqual(runner.pitch_substitutes(text), [10, 18])

    def test_substitutes_are_reported_as_waived_and_the_matrix_passes(self):
        a, b = sorted({c.name for c in core.REGISTRY})[:2]
        results = [core.Result(a, "pass"), core.Result(b, "pass")]
        with mock.patch.object(runner, "pitch_checks", lambda: {a: [10], b: [11, 18]}), \
                mock.patch.object(runner, "pitch_substitutes", lambda: [10, 18]):
            res = runner.matrix_result(results, full=True)
        self.assertEqual(res.status, "pass", res.detail)
        self.assertIn("3 rows: 1 checked, 2 waived (10, 18)", res.detail)
        self.assertIn("2 of 2 named checks ran and passed", res.detail)

    def test_with_no_substitutes_every_row_is_checked(self):
        a = sorted({c.name for c in core.REGISTRY})[0]
        with mock.patch.object(runner, "pitch_checks", lambda: {a: [1, 2]}), \
                mock.patch.object(runner, "pitch_substitutes", lambda: []):
            res = runner.matrix_result([core.Result(a, "pass")], full=True)
        self.assertEqual(res.status, "pass", res.detail)
        self.assertIn("2 rows: 2 checked, 0 waived", res.detail)

    def test_the_partial_checks_intro_does_not_call_the_rows_passes(self):
        pitch = (core.ROOT / "PITCH.md").read_text()
        intro = pitch.split("## Partial checks", 1)[1].split("### Substitutes", 1)[0]
        self.assertNotIn("rows pass", intro)


class OriginPublishCheck(unittest.TestCase):
    """Entry 34: act4do.origin_publish_is_accepted reads the worker's store."""

    def run_check(self, reports, objects):
        token = "the-token"
        stations = {s: {"state": "flowing"} for s in STATION_NAMES}

        def target(_path, _body=None, headers=None, **_kw):
            if (headers or {}).get(act4_estuary.ADMIN_HEADER) != token:
                return (401, {}, b"")
            return (200, {}, json.dumps(reports).encode())

        basin = FakeBasin(report={"stations": stations})
        basin.post = target
        worker = mock.Mock(addr="127.0.0.1:9")
        worker.objects.return_value = objects
        with mock.patch.object(act4_estuary, "_node_js", lambda: "node"), \
                mock.patch.object(act4_estuary, "_worker", lambda _c: worker), \
                mock.patch.object(act4_estuary, "_seed", lambda _b: {"admin_token": token}), \
                mock.patch.object(act4_estuary, "wait_for", quick_wait):
            return act4_estuary.origin_publish_accepted(ctx_with(basin))

    @staticmethod
    def report(shard):
        return {"shard": shard, "result": {"Ok": {"written": 1}}}

    def test_a_short_answer_passes_when_the_worker_holds_every_station(self):
        # The background sync published two stations first (the race).
        reports = [self.report(s) for s in STATION_NAMES[2:]]
        objects = {s: [s] for s in STATION_NAMES}
        ok, detail = self.run_check(reports, objects)
        self.assertTrue(ok, detail)

    def test_a_station_missing_from_the_worker_fails(self):
        reports = [self.report(s) for s in STATION_NAMES]
        objects = {s: [s] for s in STATION_NAMES[:5]}
        ok, detail = self.run_check(reports, objects)
        self.assertFalse(ok, detail)
        self.assertIn("fen", detail)

    def test_a_station_key_in_the_wrong_object_fails(self):
        objects = {s: [s] for s in STATION_NAMES[:5]} | {"drill": ["fen"]}
        ok, detail = self.run_check([], objects)
        self.assertFalse(ok, detail)


class PublishVerdict(unittest.TestCase):
    """The judge of origin_publish_is_accepted, on its own."""

    def test_both_wrong_tokens_must_be_refused(self):
        objects = {s: [s] for s in STATION_NAMES}
        ok, _ = act4_estuary.publish_verdict((200, 401, 200), STATION_NAMES, objects)
        self.assertFalse(ok)
        ok, _ = act4_estuary.publish_verdict((401, 401, 200), STATION_NAMES, objects)
        self.assertTrue(ok)

    def test_fewer_than_six_stations_fail(self):
        objects = {s: [s] for s in STATION_NAMES}
        ok, _ = act4_estuary.publish_verdict((401, 401, 200), STATION_NAMES[:5], objects)
        self.assertFalse(ok)

    def test_a_worker_that_does_not_answer_fails(self):
        ok, _ = act4_estuary.publish_verdict((401, 401, 200), STATION_NAMES, None)
        self.assertFalse(ok)


class Skips(unittest.TestCase):
    """A skip is never shown as a pass."""

    def test_a_required_check_that_skips_fails(self):
        results = [core.Result("iroh.r14_no_third_party_host", "skip", "strace is not installed"),
                   core.Result("act1.other", "skip", "no CLI")]
        out = runner.require(results, ["iroh.r14_no_third_party_host"])
        self.assertEqual([r.status for r in out], ["fail", "skip"])
        self.assertIn("required", out[0].detail)

    def test_skipped_names_reads_a_results_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp, "r.json")
            path.write_text(json.dumps([{"name": "a.b", "status": "skip"},
                                        {"name": "c.d", "status": "pass"}]))
            self.assertEqual(runner.skipped_names(path), ["a.b"])


class FilteredCargoTests(unittest.TestCase):
    """A name filter that matches no test is not a pass."""

    def test_zero_tests_run_is_a_failure(self):
        empty = subprocess.CompletedProcess([], 0, "test result: ok. 0 passed; 0 failed;\n", "")
        with mock.patch.object(act1_headwaters, "cargo", lambda _args: empty):
            ok, detail = act1_headwaters._test("watershed-headwaters", "act1", "pages::")
        self.assertFalse(ok, detail)

    def test_some_tests_run_is_a_pass(self):
        some = subprocess.CompletedProcess([], 0, "test result: ok. 3 passed; 0 failed;\n", "")
        with mock.patch.object(act1_headwaters, "cargo", lambda _args: some):
            ok, detail = act1_headwaters._test("watershed-headwaters", "act1", "pages::")
        self.assertTrue(ok, detail)


def reading(rid, last, present=True):
    return {"id": rid, "last": last, "present": present, "ever_covered": last != "pending"}


class ConsoleColours(unittest.TestCase):
    """act3.console_colours_each_reading."""

    def run_check(self, ledger, panel_after_flood):
        state = {"flooded": False}

        def flood():
            state["flooded"] = True
            return (200, {}, b"")

        def panel():
            return (200, {}, panel_after_flood if state["flooded"] else b"reading-solid")

        basin = FakeBasin(posts={"/console/flood": flood},
                          gets={"/console": (200, {}, b'<div id="coverage">'),
                                "/console/coverage": panel,
                                "/api/coverage": (200, {}, json.dumps(
                                    {act3_drought.STATION: ledger}).encode())})
        with mock.patch.object(act3_drought, "wait_for", quick_wait):
            return act3_drought.console_colours(ctx_with(basin))

    def test_an_empty_ledger_fails(self):
        ok, detail = self.run_check({}, b"reading-solid reading-dashed")
        self.assertFalse(ok, detail)

    def test_a_panel_with_no_dashed_reading_after_a_flood_fails(self):
        ledger = {"readings": {"r1": reading("r1", "covered")}}
        ok, detail = self.run_check(ledger, b"reading-solid")
        self.assertFalse(ok, detail)

    def test_solid_and_dashed_pass(self):
        ledger = {"readings": {"r1": reading("r1", "covered")}}
        ok, detail = self.run_check(ledger, b"reading-solid reading-dashed")
        self.assertTrue(ok, detail)


class PostQuantumClients(unittest.TestCase):
    """ridealong.pq_tls_external_clients on a Python without ML-KEM."""

    def test_openssl_before_3_5_has_no_ml_kem(self):
        self.assertFalse(ridealong.has_ml_kem((3, 0, 13, 0, 0)))
        self.assertTrue(ridealong.has_ml_kem((3, 5, 0, 0, 0)))

    def test_without_ml_kem_the_check_skips_and_never_passes(self):
        legs = {"classical -> post_quantum_only": (False, "refused"),
                "classical -> hybrid": (True, "TLSv1.3")}
        verdict, detail = ridealong.pq_verdict(legs)
        self.assertEqual(verdict, core.SKIP, detail)
        self.assertIn("ML-KEM", detail)

    def test_without_ml_kem_a_wrong_classical_leg_still_fails(self):
        legs = {"classical -> post_quantum_only": (True, "accepted"),
                "classical -> hybrid": (True, "TLSv1.3")}
        self.assertIs(ridealong.pq_verdict(legs)[0], False)

    def test_all_three_legs_pass(self):
        legs = {"classical -> post_quantum_only": (False, "refused"),
                "classical -> hybrid": (True, "TLSv1.3"),
                "ML-KEM -> post_quantum_only": (True, "TLSv1.3")}
        self.assertIs(ridealong.pq_verdict(legs)[0], True)


class Act6Cleanup(unittest.TestCase):
    """A failed release run stops what it started and removes its binaries."""

    def test_a_canary_that_does_not_start_stops_the_stable_station(self):
        work = Path(tempfile.mkdtemp())
        stable = mock.Mock(name="stable")
        stopped = []

        def start(name, _binary, _work, _extra=None):
            if name == "canary":
                raise RuntimeError("canary did not listen")
            return mock.Mock(proc=stable)

        def binary(dest, _features):
            dest.write_bytes(b"x")
            return dest

        with mock.patch.object(act6_canary, "scratch", lambda: work), \
                mock.patch.object(act6_canary, "_binary", binary), \
                mock.patch.object(act6_canary, "_start", start), \
                mock.patch.object(act6_canary, "stop", stopped.append):
            with self.assertRaises(RuntimeError):
                act6_canary._release_run()
        self.assertEqual(stopped, [stable])
        self.assertFalse((work / "bin").exists())


class Act7Cleanup(unittest.TestCase):
    """A second reader that does not start stops the first (no leak)."""

    def test_a_failed_second_start_stops_the_first_reader(self):
        first = mock.Mock(name="reader a")
        made = []

        def reader(_binary, work, _callers, _hydrologists):
            if made:
                raise RuntimeError("the gauge reader did not start")
            made.append(work)
            return first

        with mock.patch.object(act7_gauge_reader, "cargo_bin", lambda *_a: Path("bin")), \
                mock.patch.object(act7_gauge_reader, "scratch", lambda: Path(tempfile.mkdtemp())), \
                mock.patch.object(act7_gauge_reader, "Reader", reader):
            with self.assertRaises(RuntimeError):
                act7_gauge_reader.drill_real_process(ctx_with(FakeBasin()))
        first.stop.assert_called_once_with()


SIX = {s: {"state": "flowing"} for s in ("alder", "birch", "cedar", "dunlin", "elm", "fen")}


def console_page(standby=b'<p id="standby" class="state-flowing">Standby: standing by; sees 8 members</p>',
                 restarts=6) -> bytes:
    stations = b"".join(b'<g class="station">' for _ in range(6))
    buttons = b"".join(b'<button hx-post="/console/stations/s/restart">' for _ in range(restarts))
    return stations + standby + buttons


class ConsoleShowsSix(unittest.TestCase):
    """R1: act2.console_shows_six_stations_and_standby reads the HTML."""

    def run_check(self, page):
        basin = FakeBasin(report={"stations": SIX, "standby": {"members": 8}},
                          gets={"/console": (200, {}, page)})
        with mock.patch.object(act2_basin, "wait_for", quick_wait):
            return act2_basin.console_shows(ctx_with(basin))

    def test_a_page_without_the_standby_fails(self):
        ok, detail = self.run_check(console_page(standby=b""))
        self.assertFalse(ok, detail)

    def test_a_standby_that_does_not_answer_fails(self):
        ok, detail = self.run_check(console_page(
            standby=b'<p id="standby" class="state-dry">Standby: not answering</p>'))
        self.assertFalse(ok, detail)

    def test_a_page_with_five_restart_controls_fails(self):
        ok, detail = self.run_check(console_page(restarts=5))
        self.assertFalse(ok, detail)

    def test_six_stations_the_standby_and_six_restarts_pass(self):
        ok, detail = self.run_check(console_page())
        self.assertTrue(ok, detail)


class GivebackTimeout(unittest.TestCase):
    """The giveback POST waits longer than the standby's graceful stop."""

    def graceful_stop_s(self) -> int:
        src = (core.ROOT / "crates" / "watershed-confluence" / "src" / "supervisor.rs").read_text()
        found = re.search(r"GRACEFUL_STOP: Duration = Duration::from_secs\((\d+)\)", src)
        self.assertIsNotNone(found)
        return int(found.group(1))

    def test_the_handover_timeout_is_above_the_graceful_stop(self):
        self.assertGreater(act3_drought.HANDOVER_TIMEOUT_S, self.graceful_stop_s())

    def test_the_giveback_post_uses_the_handover_timeout(self):
        seen = {}

        def post(path, body=None, **kw):
            seen[path] = kw.get("timeout", 10)
            return (200, {}, b"")

        basin = FakeBasin()
        basin.post = post
        act3_drought.give_back(basin)
        self.assertEqual(seen, {f"/console/stations/{act3_drought.STATION}/giveback":
                                act3_drought.HANDOVER_TIMEOUT_S})

    def test_a_timed_out_giveback_does_not_raise(self):
        basin = FakeBasin(posts={f"/console/stations/{act3_drought.STATION}/giveback":
                                 (0, {}, b"timed out")})
        status = act3_drought.give_back(basin)
        self.assertEqual(status, 0)


class Scratch(unittest.TestCase):
    """The drill removes its own work directories after a clean run."""

    def test_cleanup_removes_only_this_runs_directories(self):
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(core, "TARGET", Path(tmp)):
            other = Path(tmp, "drill", "work-other")
            other.mkdir(parents=True)
            mine = core.scratch()
            (mine / "log").write_text("x")
            core.remove_scratch()
            self.assertFalse(mine.exists())
            self.assertTrue(other.exists())


class StreamedTerminal(unittest.TestCase):
    """act2.monitor_over_iroh polls the TUI output with a deadline."""

    def test_it_returns_when_the_words_appear_and_stops_the_process(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp, "out.log")
            started = time.monotonic()
            seen, text, proc = core.watch_output(
                ["sh", "-c", "echo Overview; echo Uptime; exec sleep 60"], log,
                ["Overview", "Uptime"], deadline=30)
            self.assertTrue(seen, text)
            self.assertLess(time.monotonic() - started, 20)
            self.assertIsNotNone(proc.poll())

    def test_it_gives_up_at_the_deadline(self):
        with tempfile.TemporaryDirectory() as tmp:
            seen, _, proc = core.watch_output(["sleep", "60"], Path(tmp, "out.log"),
                                              ["Overview"], deadline=0.5)
            self.assertFalse(seen)
            self.assertIsNotNone(proc.poll())


class StartCommand(unittest.TestCase):
    """R1: the README start command is the command the drill runs."""

    def test_the_readme_command_is_the_drill_start(self):
        readme = (core.ROOT / "README.md").read_text()
        block = readme.split("## Start the basin", 1)[1].split("```bash\n", 1)[1]
        command = block.split("```", 1)[0].strip()
        self.assertEqual(command, core.START_COMMAND)

    def test_the_start_script_builds_the_station(self):
        script = core.ROOT / core.START_COMMAND
        self.assertTrue(os.access(script, os.X_OK))
        text = script.read_text()
        self.assertIn("-p watershed-station", text)
        self.assertIn("WATERSHED_STATION_BIN", text)


if __name__ == "__main__":
    unittest.main()


class GivebackVerdict(unittest.TestCase):
    """The giveback keeps what the standby held; a killed station's unshipped hydro rows may go."""

    READY = {"ready": True, "total": 26, "hydro_rows": 21}

    def test_rows_lost_at_the_kill_are_allowed(self):
        ok, _ = act3_drought.giveback_verdict(self.READY, {}, {"total": 26, "hydro_rows": 21})
        self.assertTrue(ok)

    def test_a_row_lost_in_the_giveback_fails(self):
        ok, why = act3_drought.giveback_verdict(self.READY, {}, {"total": 26, "hydro_rows": 22})
        self.assertFalse(ok, why)
        ok, why = act3_drought.giveback_verdict(self.READY, {}, {"total": 27, "hydro_rows": 21})
        self.assertFalse(ok, why)

    def test_unknown_counts_fail(self):
        ok, why = act3_drought.giveback_verdict(self.READY, {}, {})
        self.assertFalse(ok, why)

    def test_a_broken_reading_fails(self):
        ok, why = act3_drought.giveback_verdict(self.READY, {"broken": ["r1"]},
                                                {"total": 26, "hydro_rows": 21})
        self.assertFalse(ok, why)


class FarOrigin(unittest.TestCase):
    """The R15 stand-in: a far link adds its delay, and the verdict is the probe's exit code."""

    def test_the_link_adds_its_delay_and_keeps_the_bytes(self):
        import http.server
        import threading

        from tools.drill import act4_far_origin

        class Hello(http.server.BaseHTTPRequestHandler):
            def do_GET(self):  # noqa: N802 (http.server API)
                self.send_response(200)
                self.send_header("Content-Length", "5")
                self.end_headers()
                self.wfile.write(b"hello")

            def log_message(self, *args):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Hello)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        link = act4_far_origin.FarLink(("127.0.0.1", server.server_address[1]), 0.05)
        try:
            started = time.monotonic()
            status, _, body = core.http("GET", link.addr, "/")
            took = time.monotonic() - started
        finally:
            link.close()
            server.shutdown()
        self.assertEqual((status, body), (200, b"hello"))
        self.assertGreaterEqual(took, 0.1)

    def test_the_verdict_follows_the_exit_code(self):
        from tools.drill import act4_far_origin

        self.assertTrue(act4_far_origin.reduction_verdict(0, "median -80%")[0])
        self.assertFalse(act4_far_origin.reduction_verdict(1, "reduction 10% below 50%")[0])


class Waivers(unittest.TestCase):
    """A waiver is not a pass: the substitute rows show as waived."""

    def test_the_substitute_rows_are_waived(self):
        self.assertEqual(runner.waived_rows(), [10, 18])

    def test_verify_marks_the_matrix_part_when_rows_are_waived(self):
        text = (core.ROOT / "verify.sh").read_text()
        self.assertIn("python3 -m tools.drill --waived", text)
        self.assertIn("waived rows:", text)
