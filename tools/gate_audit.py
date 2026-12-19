"""Private qualification evidence. Only the aggregate goes to stdout."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

PHASES = {"ci": ["cancelled", "passed", "failed", "error"],
          "headless": ["stopped"] * 3}


def need(value):
    if not value:
        raise ValueError("incomplete or inconsistent qualification evidence")


def zero(value):
    return type(value) is int and value == 0


def load(path):
    return json.loads(Path(path).read_bytes())


def write(path, doc):
    with Path(path).open("x") as f:
        os.fchmod(f.fileno(), 0o600)
        json.dump(doc, f, sort_keys=True, separators=(",", ":"))
        f.flush()
        os.fsync(f.fileno())


def validate(kind, rows):
    key, pattern = ("id", r"ci-[a-f0-9]{24}") if kind == "ci" else ("incarnation", r"i-[a-f0-9]{16}")
    need([r["phase"] for r in rows] == PHASES[kind])
    need(len({r[key] for r in rows}) == len(rows))
    for r in rows:
        need(set(r) == {key, "host_pid", "phase", "vm_stopped", "remaining", "host_phase"})
        need(re.fullmatch(pattern, r[key]))
        need(type(r["host_pid"]) is int and 1 < r["host_pid"] < 2**31)
        need(r["host_phase"] == ("failed-stopped" if r["phase"] == "error" else "stopped"))
        need(r["vm_stopped"] is True and zero(r["remaining"]))


def capture(path, venue, kind, rows):
    validate(kind, rows)
    need(venue.resolve(strict=True) == venue)
    write(path, dict(kind=kind, venue=str(venue), records=rows))


def ci(path, venue, ids):
    rows = []
    need(len(ids) == 4)
    for ident, name in zip(ids, ("stop", "done", "failure", "rejected")):
        state = load(venue.parent / name)
        r = load(venue / "attempts" / ident / "teardown.json")
        need(r["id"] == state["id"] == ident and state["vm_stopped"] is True)
        need(state["host_phase"] == r["host_phase"])
        if name != "rejected":
            need(zero(state["remaining"]))
        r["phase"] = state["phase"]
        rows.append(r)
    capture(path, venue, "ci", rows)


def closed(status):
    reserved = status["reserved"]
    need(set(reserved) == {"cpus", "memory", "disk"} and all(map(zero, reserved.values())))
    need(zero(status["unaccounted"]) and status["objects"] == {})
    return {k: status[k] for k in ("objects", "reserved", "unaccounted")}


def live(binary, venue):
    raw = subprocess.check_output([binary, "venue", "status"], timeout=30,
                                  env=dict(os.environ, POMAR_VENUE=venue))
    return closed(json.loads(raw))


def seal(path, status):
    write(str(path) + ".closed", dict(sha256=hashlib.sha256(Path(path).read_bytes()).hexdigest(),
                                      status=closed(status)))


def exited(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return True
    return False


def aggregate(binary, root, kit, profile):
    counts, venues, rows, final = {}, set(), [], []
    for kind in PHASES:
        path = root / (kind + ".json")
        data = path.read_bytes()
        doc, closure = json.loads(data), load(str(path) + ".closed")
        need(closure["sha256"] == hashlib.sha256(data).hexdigest() and doc["kind"] == kind)
        venue = Path(doc["venue"])
        need(venue.resolve(strict=True) == venue and venue not in venues)
        venues.add(venue)
        validate(kind, doc["records"])
        counts[kind] = len(doc["records"])
        rows.extend(doc["records"])
        status = live(binary, str(venue))
        need(status == closed(closure["status"]))
        final.append(status)
    end = time.monotonic() + 5
    while True:
        gone = all(exited(r["host_pid"]) for r in rows)
        if gone or time.monotonic() >= end:
            break
        time.sleep(.1)
    remaining = sum(r["remaining"] for r in rows)
    reserved = sum(sum(s["reserved"].values()) for s in final)
    stopped = all(r["vm_stopped"] for r in rows)
    clean = gone and stopped and remaining == reserved == 0
    need(clean)
    return dict(kit_manifest=kit, profile=profile, clean=clean, vm_stopped=stopped,
                remaining=remaining, reserved=reserved, host_pids_Exited=gone,
                attempts_verified=counts["ci"], incarnations_verified=counts["headless"])


if __name__ == "__main__":
    action, *args = sys.argv[1:]
    if action == "ci":
        ci(args[0], Path(os.environ["POMAR_VENUE"]), args[1:])
    elif action == "close":
        seal(args[0], live(args[1], os.environ["POMAR_VENUE"]))
    elif action == "summary":
        result = aggregate(args[0], Path(args[1]), args[2], args[3])
        write(Path(args[1]) / "summary.json", result)
        print(json.dumps(result, separators=(",", ":")))
    else:
        raise SystemExit(2)
