"""Act 5, what the river carried: R8 and entries 4, 40 and 52.

The `cargo test` checks run the named tests of both crates. The live
checks rain on the running basin, send logger batches through the console,
and read the merged sketches at `/api/sketches`. Each answer is checked
against the exact answer that this module computes from the station
records, which it reads over each station's Unix socket.

The live checks add readings to the stations. They stop no process, so the
basin stays as the other stages need it.
"""

from __future__ import annotations

import json
import math
import random
import time

from .core import cargo_test, check, unix_http, wait_for

STATION_PKG = "watershed-station"
STATION_TEST = "sketches"
CONFLUENCE_PKG = "watershed-confluence"
CONFLUENCE_TEST = "river_sketches"
STATIONS = ["alder", "birch", "cedar", "dunlin", "elm", "fen"]
BATCH = 300
STAGE_OFFSET_CM = 1_000
DD_ACCURACY = 0.01
SIGMAS = 3.0
NOTE = "the river rose two metres overnight at the gauge below the mill race"
NEAR = "the river rose two metres overnight at the old gauge below the mill race"
OTHER = "ice formed on the weir and the logger battery ran flat by noon"


def _station(ctx):
    return cargo_test(ctx, STATION_PKG, STATION_TEST)


def _confluence(ctx):
    return cargo_test(ctx, CONFLUENCE_PKG, CONFLUENCE_TEST)


@check("act5", "station_book_rules")
def book_rules(ctx):
    """Supporting: what a station accepts, refuses and flags."""
    return _station(ctx).require([
        "book::a_new_batch_is_accepted_and_recorded",
        "book::a_replayed_batch_is_flagged_and_not_recorded_twice",
        "book::a_duplicate_inside_one_batch_is_flagged",
        "book::a_stage_at_the_low_limit_is_kept_and_one_below_is_refused",
        "book::a_batch_past_the_batch_limit_is_refused",
        "book::the_record_refuses_a_batch_past_its_capacity",
        "book::reading_ids_follow_their_rules",
        "book::the_sample_holds_min_of_seen_and_capacity_and_only_offered_items",
    ], "Act 5 station book")


@check("act5", "each_sketch_within_its_bound")
def bounds(ctx):
    """R8 on fixed and generated streams (proptests)."""
    return _station(ctx).require([
        "bounds::every_sketch_is_within_its_bound_on_a_fixed_stream",
        "bounds::an_empty_stream_is_within_every_bound",
        "bounds::a_single_reading_is_within_every_bound",
        "bounds::every_sketch_is_within_its_bound",
        "bounds::minhash_is_within_three_standard_errors",
        "bounds::every_key_over_total_over_capacity_stays_in_the_hitter_table",
        "bounds::two_near_identical_field_notes_pair_and_unrelated_notes_do_not",
    ], "R8, entry 52")


@check("act5", "merged_equals_merged_stream")
def merge_equality(ctx):
    """Entry 52: merge equality for CMS, HLL, Bloom, MinHash and DdSketch."""
    return _station(ctx).require([
        "merge::six_stations_merge_to_the_sketch_of_the_whole_stream",
        "merge::a_merged_sketch_equals_the_sketch_of_the_merged_stream",
        "merge::a_merge_with_an_empty_station_changes_nothing",
        "merge::combined_hitters_bound_the_exact_total",
        "merge::sketches_of_another_shape_do_not_merge",
        "merge::a_tampered_sketch_is_refused",
    ], "entry 52")


@check("act5", "findings_evidence")
def findings(ctx):
    """The tests that give the evidence for the Act 5 findings."""
    return _station(ctx).require([
        "merge::finding_a_reservoir_merge_is_random",
        "merge::finding_a_rebuilt_reservoir_loses_what_it_saw",
        "bounds::finding_a_reservoir_reports_no_bound_only_its_length",
        "bounds::finding_ddsketch_drops_negative_values",
        "bounds::finding_minhash_standard_error_is_twice_the_measured_spread_at_one_half",
    ], "Act 5 findings")


@check("act5", "drift_ks_and_direction")
def drift(ctx):
    """Entries 4 and 40: x1.5 is a significant slowdown with speedup 0;
    reversed, it is significant but not a slowdown."""
    return _station(ctx).require([
        "drift::one_and_a_half_times_the_latency_is_a_significant_slowdown",
        "drift::the_reversed_comparison_is_significant_but_not_a_slowdown",
        "drift::the_same_stream_is_not_significant",
        "drift::a_small_shift_below_the_critical_distance_is_not_significant",
        "drift::a_slower_median_under_an_unchanged_p99_is_caught",
        "drift::an_empty_sketch_gives_no_drift",
        "drift::sketches_of_two_accuracies_are_refused",
        "drift::sketch_distances_are_never_larger_than_the_exact_ones",
        "drift::a_faster_candidate_never_fails",
    ], "entries 4, 40")


@check("act5", "station_http")
def station_http(ctx):
    """The station serves its sketches; rain feeds them; a replay is flagged."""
    return _station(ctx).require([
        "http::the_station_serves_its_sketches",
        "http::a_replayed_batch_is_flagged_over_http",
        "http::a_bad_reading_is_a_400_and_changes_nothing",
        "http::a_standby_has_no_sketches",
        "http::rain_feeds_the_sketches",
    ], "Act 5 station endpoints")


@check("act5", "confluence_report")
def confluence_report(ctx):
    """The merged report, pure and against a real basin of its own."""
    return _confluence(ctx).require([
        "six_stations_merge_within_every_bound",
        "an_empty_basin_is_within_every_bound",
        "near_identical_notes_at_two_stations_pair",
        "replays_show_per_station",
        "a_station_whose_stage_answers_differ_is_caught",
        "a_sample_item_that_was_never_offered_is_caught",
        "a_tampered_snapshot_is_an_error",
        "generated_streams_merge_within_every_bound",
        "act_five_on_the_running_basin",
    ], "R8, entry 52 at the confluence")


# --- Live checks on the shared basin -------------------------------------


def _report(basin) -> dict:
    status, _, body = basin.get("/api/sketches", timeout=60)
    if status != 200:
        raise RuntimeError(f"/api/sketches answered {status}: {body[:300]!r}")
    return json.loads(body)


def _quiet_report(basin) -> dict:
    """The report once the reading count holds still for two reads."""
    last: list[int] = []

    def still():
        last.append(_report(basin)["readings"])
        return len(last) >= 2 and last[-1] == last[-2]

    if not wait_for("the readings to settle", still, 60, every=0.5):
        raise RuntimeError(f"the readings did not settle: {last[-5:]}")
    return _report(basin)


def _tag(ctx) -> str:
    if "act5_tag" not in ctx.notes:
        ctx.notes["act5_tag"] = f"drill{int(time.time() * 1000) % 10_000_000}"
    return ctx.notes["act5_tag"]


def _batch(tag: str, station: str, n: int) -> list[dict]:
    rnd = random.Random(f"{tag}-{station}")
    out = []
    for i in range(n):
        stage = rnd.choice([rnd.randint(-1_000, 9_000), rnd.randint(100, 110)])
        discharge = rnd.choice([rnd.randint(0, 5_000), rnd.randint(40, 45)])
        out.append({"id": f"{tag}/{station}/{i}", "stage_cm": stage, "discharge_lps": discharge})
    note = {"alder": NOTE, "fen": NEAR, "cedar": OTHER}.get(station)
    if note and out:
        out[0]["note"] = note
    return out


def _send(basin, station: str, readings: list[dict]) -> tuple[int, dict]:
    body = json.dumps({"station": station, "readings": readings})
    status, _, data = basin.post("/api/sketches/readings", body, timeout=60)
    try:
        return status, json.loads(data)
    except ValueError:
        return status, {"raw": data[:300].decode(errors="replace")}


def _records(basin) -> dict[str, list[dict]]:
    """Each station's record, read over its own Unix socket."""
    out = {}
    for name, entry in basin.plan().items():
        if name in STATIONS and entry.get("socket"):
            status, _, body = unix_http(entry["socket"], "GET", "/sketches")
            if status == 200:
                out[name] = json.loads(body)["readings"]
    return out


def _exact_quantile(sorted_values: list[float], q: float) -> float:
    rank = math.floor(min(max(q, 0.0), 1.0) * (len(sorted_values) - 1))
    return sorted_values[rank]


@check("act5", "rain_reaches_the_sketches", needs_basin=True)
def rain_reaches(ctx):
    """Each committed level goes into the station's sketches."""
    basin = ctx.need_basin()
    before = _quiet_report(basin)["readings"]
    status, _, _ = basin.post("/console/rain")
    if status != 200:
        return False, f"/console/rain answered {status}"
    ok = wait_for("more readings", lambda: _report(basin)["readings"] > before, 60)
    return ok, f"readings before={before} after={_report(basin)['readings']}"


@check("act5", "merged_sketches_within_bounds", needs_basin=True)
def merged_within(ctx):
    """R8 and entry 52 live: logger batches at six stations; each merged
    answer within its bound; the exact answers match the station records."""
    basin = ctx.need_basin()
    tag = _tag(ctx)
    receipts = {}
    for station in STATIONS:
        status, receipt = _send(basin, station, _batch(tag, station, BATCH))
        receipts[station] = (status, receipt.get("accepted"), len(receipt.get("replayed", [])))
        if status != 200 or receipt.get("accepted") != BATCH:
            return False, f"batch to {station}: {status} {receipt}"
    report = _quiet_report(basin)
    records = _records(basin)
    problems = []
    if report["missing"] or len(records) != len(STATIONS):
        problems.append(f"missing={report['missing']} records={sorted(records)}")
    readings = [r for rs in records.values() for r in rs]
    if report["readings"] != len(readings):
        problems.append(f"readings {report['readings']} != records {len(readings)}")

    distinct = report["distinct"]
    exact_distinct = len({r["discharge_lps"] for r in readings})
    if distinct["exact"] != exact_distinct:
        problems.append(f"distinct exact {distinct['exact']} != {exact_distinct}")
    if abs(distinct["estimate"] - exact_distinct) > SIGMAS * distinct["standard_error"] * exact_distinct:
        problems.append(f"hll {distinct}")

    freq = report["frequency"]
    counts: dict[int, int] = {}
    for r in readings:
        counts[r["stage_cm"]] = counts.get(r["stage_cm"], 0) + 1
    for row in freq["rows"]:
        if row["exact"] != counts.get(row["stage_cm"]) or row["estimate"] < row["exact"]:
            problems.append(f"cms row {row} exact={counts.get(row['stage_cm'])}")
    if freq["keys"] != len(counts) or not freq["never_under"] or freq["over_bound"] > freq["allowed_over"]:
        problems.append(f"cms {({k: v for k, v in freq.items() if k != 'rows'})}")

    values = sorted(r["stage_cm"] + STAGE_OFFSET_CM for r in readings)
    for row in report["stage"]["rows"]:
        truth = _exact_quantile(values, row["q"])
        est = row["estimate_cm"] + STAGE_OFFSET_CM
        if abs(row["exact_cm"] + STAGE_OFFSET_CM - truth) > 1e-9 \
                or abs(est - truth) > DD_ACCURACY * truth + 1e-6:
            problems.append(f"stage row {row} exact={truth - STAGE_OFFSET_CM}")

    by_discharge: dict[int, int] = {}
    for r in readings:
        by_discharge[r["discharge_lps"]] = by_discharge.get(r["discharge_lps"], 0) + 1
    for row in report["hitters"]["rows"]:
        truth = by_discharge.get(row["discharge_lps"], 0)
        if not row["lower"] <= truth <= row["upper"]:
            problems.append(f"hitter {row} exact={truth}")

    member = report["membership"]
    if member["false_negatives"] != 0 or member["probe_hits"] > member["allowed_hits"]:
        problems.append(f"bloom {member}")
    for sketch in ("distinct", "frequency", "membership", "stage", "notes"):
        if report[sketch]["merged_equals_stream"] is not True:
            problems.append(f"{sketch}: merged != sketch of merged stream")
    if not report["samples"]["within"] or report["within"] is not True:
        problems.append(f"samples={report['samples']['within']} within={report['within']}")
    detail = (f"readings={report['readings']} hll={distinct['estimate']}/{exact_distinct} "
              f"cms_bound={freq['error_bound']} over={freq['over_bound']}/{freq['allowed_over']} "
              f"bloom_hits={member['probe_hits']}/{member['allowed_hits']} "
              f"stage={[(r['q'], round(r['estimate_cm'], 1), r['exact_cm']) for r in report['stage']['rows']]}")
    return not problems, detail + ("; " + "; ".join(problems) if problems else "")


@check("act5", "replayed_batch_is_flagged", needs_basin=True)
def replay_flagged(ctx):
    """The failure: a replayed batch. The Bloom filter flags each reading;
    the record does not grow."""
    basin = ctx.need_basin()
    tag = _tag(ctx)
    station = "birch"
    batch = _batch(tag, station, BATCH)
    before = {s["station"]: s for s in _quiet_report(basin)["stations"]}[station]
    status, receipt = _send(basin, station, batch)
    if status != 200:
        return False, f"replay answered {status}: {receipt}"
    if receipt.get("accepted") == BATCH:
        return False, "the batch was new: run merged_sketches_within_bounds first"
    after = {s["station"]: s for s in _report(basin)["stations"]}[station]
    ok = (receipt.get("accepted") == 0 and len(receipt.get("replayed", [])) == BATCH
          and after["replays"] == before["replays"] + BATCH
          and after["readings"] == before["readings"])
    return ok, (f"accepted={receipt.get('accepted')} replayed={len(receipt.get('replayed', []))} "
                f"replays {before['replays']}->{after['replays']} "
                f"readings {before['readings']}->{after['readings']}")


@check("act5", "near_duplicate_notes_pair", needs_basin=True)
def notes_pair(ctx):
    """The failure: two near-identical field notes at two stations pair."""
    basin = ctx.need_basin()
    tag = _tag(ctx)
    report = _report(basin)
    alder, fen, cedar = (f"{s}/{tag}/{s}/0" for s in ("alder", "fen", "cedar"))

    def find(a, b):
        for p in report["notes"]["pairs"]:
            if {p["a"], p["b"]} == {a, b}:
                return p
        return None

    near = find(alder, fen)
    other = find(alder, cedar)
    ok = (near is not None and near["near_duplicate"] and near["within"]
          and (other is None or not other["near_duplicate"]) and report["notes"]["within"])
    return ok, f"near={near} unrelated={other} notes={report['notes']['notes']}"


@check("act5", "console_panel", needs_basin=True)
def console_panel(ctx):
    """The console shows each answer beside the exact one."""
    basin = ctx.need_basin()
    status, _, page = basin.get("/console/sketches", timeout=60)
    text = page.decode(errors="replace")
    ok = status == 200 and "HyperLogLog" in text and "near duplicate" in text
    return ok, f"status={status} bytes={len(page)}"
