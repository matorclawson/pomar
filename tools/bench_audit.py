"""Read-only check of one sealed, rehashed and mid-turn run of tools/bench-live.py.

    python3 -B tools/bench_audit.py RUNS REPORT COMMIT

RUNS holds s.json, r.json and k.json. REPORT pins each file on its own line as
"<name>.json <sha256>". COMMIT is the full commit the runs declare. The harness is
read from that commit, not from the working tree, so later tool changes do not
change what an old run is checked against.
"""
import ast
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path
from statistics import median

SOURCES = {"harness": "bench-live.py", "guard": "bench_guard.py",
           "interrupt": "bench_interrupt.py"}
PHASES = ("seed_check", "store_clone", "rootfs_clone", "vz_create_start", "guest_setup",
          "guestd_ready", "archive_check", "manager_init", "image_lookup", "launch_custody")
INTERRUPTED = dict(marker=True, active_at_kill=True, reason="daemon_restart",
                   interrupted_incident="unavailable", coverage="incomplete",
                   prior_unchanged=True)


def need(condition, what):
    if not condition:
        raise ValueError(what)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def parse(raw):
    def unique(items):
        need(len(dict(items)) == len(items), "duplicate key")
        return dict(items)
    return json.loads(raw, object_pairs_hook=unique)


def agents(harness):
    """The synthetic agent of a plain run and of a --mid-turn run, as the harness builds them."""
    plain = holding = None
    for node in ast.walk(ast.parse(harness)):
        if not isinstance(node, ast.Assign):
            continue
        names = [t.id for t in node.targets if isinstance(t, ast.Name)]
        if "AGENT" in names:
            plain = ast.literal_eval(node.value)
        call = node.value
        if "agent_bytes" in names and isinstance(call, ast.Call):
            # Only a literal AGENT.replace(old, new) is understood; nothing is executed.
            need(ast.unparse(call.func) == "AGENT.replace" and len(call.args) == 2,
                 "unknown mid-turn agent")
            holding = [ast.literal_eval(a) for a in call.args]
    need(plain is not None and holding is not None, "harness agent not found")
    return plain, plain.replace(*holding)


def check(folder, report, commit, sources):
    lines = re.findall(r"^([srk]\.json) ([0-9a-f]{64})$", report, re.M)
    pins = dict(lines)
    need(len(lines) == len(pins) == 3, "report must pin s.json, r.json and k.json once each")
    ids = {name: digest(sources[name]) for name in SOURCES}
    plain, holding = agents(sources["harness"])
    baseline = None
    medians = {}
    for key in "srk":
        name = key + ".json"
        raw = (folder / name).read_bytes()
        need(digest(raw) == pins[name], f"{name}: not the reported file")
        run = parse(raw)
        need(run["measured"] is True and run["teardown_ok"] is True and not run.get("error"),
             f"{name}: run or teardown failed")
        checks = run["checks"]
        need(checks["daemon_stopped_when_asked"] is True and checks["kit_processes_left"] == 0,
             f"{name}: daemon or kit process left")
        need(all(checks["venue_reserved"][k] == 0 for k in ("cpus", "memory")),
             f"{name}: capacity still reserved")
        phases = checks["final_seat_phase"]
        need(len(phases) == run["seats"] and set(phases.values()) == {"stopped"},
             f"{name}: seat not stopped")
        record = run["build_record"]
        need(record["schema"] == "pomar.bench.build/v1" and record["binaries"] == run["kit_sha256"],
             f"{name}: kit does not match its build record")
        need(record["source"]["commit"] == run["source_commit_declared"] == commit,
             f"{name}: another commit")
        need(run["harness_sha256"] == ids["harness"]
             and all(record["source"][k] == v for k, v in ids.items()),
             f"{name}: other harness sources")
        need(run["inputs"]["agent_sha256"] == digest(holding if key == "k" else plain),
             f"{name}: other agent")
        # The agent differs by design in the mid-turn run; everything else must match.
        inputs = {k: v for k, v in run["inputs"].items() if k != "agent_sha256"}
        shared = [inputs, run["host"], run["guest"], record]
        baseline = baseline or shared
        need(shared == baseline, f"{name}: inputs, host, guest or build differ")
        need(run["sealed_profile"] is (key != "r"), f"{name}: wrong sealing")
        samples = 1 if key == "k" else 20
        need(checks["incident_unchanged_after_daemon_kill"] == [samples, samples],
             f"{name}: incident changed")
        if key == "k":
            need(checks["interrupt"] == INTERRUPTED, f"{name}: interrupted turn")
            continue
        hosts = [row["host"] for row in run["samples"]["wake"]]
        medians[key + "_manager_ms"] = median(h["manager_init"] for h in hosts)
        medians[key + "_residual_ms"] = round(median(
            h["total_boot_to_ready"] - sum(h[p] for p in PHASES) for h in hosts), 3)
        for metric, count in (("wake", 20), ("turn", 20), ("wake_all_seats", 5)):
            rows = run["samples"][metric]
            need(len(rows) == count, f"{name}: {metric} sample count")
            medians[f"{key}_{metric}_ms"] = median(row["ms"] for row in rows)
    return medians


def at_commit(commit):
    need(re.fullmatch("[0-9a-f]{40}", commit), "COMMIT must be a full commit id")
    root = Path(__file__).resolve().parent.parent
    return {name: subprocess.run(["git", "show", f"{commit}:tools/{path}"], cwd=root,
                                 capture_output=True, check=True).stdout
            for name, path in SOURCES.items()}


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    folder, report, commit = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
    try:
        print(json.dumps(check(folder, report.read_text(), commit, at_commit(commit))))
    except (ValueError, KeyError, TypeError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Unverified runs: {error}")
