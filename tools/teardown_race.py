"""Tries to land a cancel between a provider error and the turn's finalization.

    bash tools/teardown-race.sh KIT PROFILE SCRATCH/v SCRATCH/race.json --source-commit COMMIT \\
        --build-record-sha256 HEX --accept-unenforced-budget [--order provider|machine] [--attempts 1|2]

Run procedure, on ENG-UK, after independent review of these files:
1. Build a clean COMMIT with POMAR_BENCH_BUILD=1 (tools/build-release.sh).
   For provider order also set POMAR_QUALIFICATION_BUILD=1, use a fresh KIT ending
   in -qualification and only --attempts 1. Never use this kit in production.
2. The reviewer, not the runner, supplies HEX: the SHA-256 of KIT/bench-build.json.
3. Make an empty 0700 directory SCRATCH under /Users/Shared/zeo/tmp. The venue must be SCRATCH/v
   and the report SCRATCH/race.json. Neither may exist yet.
4. PROFILE is an approved offline profile whose base and store are on this host.
   Run the wrapper with absolute paths.
Nothing is created unless the scratch, kit pin, profile and capacity checks all pass.
The host lock is taken by the wrapper; this script cannot verify it independently.
The disk budget is checked, not enforced: there is no quota, so another writer, or
growth between two checks, can still consume more than was budgeted.

The provider is a synthetic offline shell script, so a PASS covers the daemon's
bound-failure and teardown path and says nothing about a real vendor failure.
Each attempt takes a new seat in the venue. A cancel that misses
the window is recorded as a miss, and only a hit whose turn status and incident
read the same from a replaced daemon passes. This is not qualify.py evidence.
"""
import argparse
import hashlib
import importlib.util
import io
import json
import os
import socket
import subprocess
import sys
import tarfile
import time
from pathlib import Path

import bench_guard
import gate_parent

HERE = Path(__file__).resolve().parent
PASS = "synthetic protocol peer teardown PASS (does NOT close live vendor failure)"
MISS = "synthetic protocol peer teardown MISS; gate open"
# Output before the error gives the daemon more journal to sync and read while it
# finalizes. It stays far below the 8 MiB turn limit.
FILLER_LINES = 400
# Beside its disk and image store, for a seat's journals, boot records and logs.
OTHER_BYTES = 2 << 30
MARGIN_BYTES = 50 << 30
MAX_ATTEMPTS = 2
HOLD = b"""#!/bin/sh
while IFS= read -r line; do
  printf '%s\\n' '{"jsonrpc":"2.0","method":"session/update","params":{"holding":true}}'
done
"""

def helpers():
    # Dedicated test host. Do not attribute another user's helpers to this run.
    out = subprocess.check_output(['/bin/ps','-axo','comm='], text=True, timeout=10)
    return sum('com.apple.Virtualization.VirtualMachine' in name for name in out.splitlines())


def reserve(work, peak=0):
    disk = os.statvfs(work)
    value = bench_guard.space(disk.f_blocks * disk.f_frsize, disk.f_bavail * disk.f_frsize,
                              0, peak, MARGIN_BYTES)
    bench_guard.check(value['fits'], 'capacity floor breached')
    return value['available_bytes']


AGENT = b"""#!/bin/sh
pad=$(printf '%01000d' 0)
while IFS= read -r line; do
  case $line in
    *session/prompt*)
      n=0
      while [ $n -lt LINES ]; do
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"pad":"%s"}}\\n' "$pad"
        n=$((n+1))
      done
      printf '{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"synthetic"}}\\n' ;;
  esac
done
""".replace(b"LINES", str(FILLER_LINES).encode())
PROMPT = '{"jsonrpc":"2.0","id":1,"method":"session/prompt","params":{}}\n'


def error_seen(journal, turn, order="provider"):
    """Whether the journal holds this turn's complete inbound error reply."""
    for line in journal.split(b"\n")[:-1]:
        row = json.loads(line)
        data = row.get("data")
        if (row.get("turn_id") == turn and row.get("direction") == "in"
                and isinstance(data, dict)):
            if order == "machine":
                if data.get("method") == "session/update" and data.get("params") == {"holding":True}:
                    return True
            elif data.get("id") == 1 and "error" in data:
                return True
    return False


def judge(scope, status, incident, coverage, order="provider"):
    """Coverage belongs to daemon.status. Never add it to the incident."""
    if (set(incident) != {"schema","venue","seat","incarnation","turn","events","cursor"}
            or incident.get("schema") != "pomar.incident/v2"
            or any(incident.get(k) != v for k,v in scope.items())
            or any(status.get("turn_id" if k=="turn" else k) != scope[k]
                   for k in ("turn","seat","incarnation"))):
        return "miss: wrong scope or schema"
    if coverage != "complete":
        return "miss: incomplete coverage"
    if status.get("teardown") != "stopped":
        return "miss: teardown not confirmed"
    if order == "provider" and status.get("status") == "failed" and status.get("reason") == "provider_error":
        expected = ["failed","clean"]
    elif order == "machine" and status.get("status") == "cancelled":
        expected = ["clean","cancelled"]
    else:
        return "miss: different outcome"
    events = incident["events"]
    if not isinstance(events,list) or len(events) not in (3,4):
        return "miss: missing events"
    seq = 0
    for e in events:
        if not isinstance(e,dict) or e.get("at_ms") is not None:
            return "miss: malformed observation"
        frame = e.get("kind") == "frame"
        if set(e) != ({"seq","kind","at_ms","frame"} if frame else {"seq","kind","at_ms"}):
            return "miss: unexpected event fields"
        if (type(e.get("seq")) is not int or e["seq"] <= seq
                or (not frame and e["seq"] != seq+1)
                or (frame and (type(e.get("frame")) is not int or e["frame"] < 1))):
            return "miss: sequence"
        seq = e["seq"]
    kinds = [e["kind"] for e in events]
    if (type(incident["cursor"]) is not int or incident["cursor"] != seq
            or kinds not in (["start"]+expected, ["start","frame"]+expected)):
        return "miss: event order"
    return "hit"


def coverage_of(venue):
    daemon = venue.json("daemon","status")
    bench_guard.check(daemon["pid"] == venue.daemon.pid and venue.daemon.poll() is None
                      and daemon["active_turns"] == 0, "not this run's idle daemon")
    return daemon.get("incident_coverage")


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


def seat_bytes(profile):
    """The most one retained seat may hold, assuming no block is shared.

    Its workspace is a disk image of the base's length, so the guest cannot write
    past that; the image store is counted again in case it is copied per seat.
    """
    base, store = Path(profile["base"]), Path(profile["store"])
    bench_guard.check(base.is_file() and not base.is_symlink()
                      and store.is_dir() and not store.is_symlink(), "bad base or store")
    bench_guard.check(file_sha256(base) == profile["baseSHA256"], "base is not the pinned file")

    def unreadable(error):
        raise error

    stored = sum(os.lstat(os.path.join(folder, name)).st_size
                 for folder, _, names in os.walk(store, onerror=unreadable) for name in names)
    return base.stat().st_size + stored + OTHER_BYTES


def file_sha256(path):
    # hashlib.file_digest needs Python 3.11; ENG-UK has 3.9.
    digest = hashlib.sha256()
    with open(path, "rb") as source:
        for chunk in iter(lambda: source.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def room(work, profile, seats):
    """Refuses unless the disk, as it is now, holds this many more retained seats."""
    per_seat = seat_bytes(profile)
    disk = os.statvfs(work)
    capacity = bench_guard.space(disk.f_blocks * disk.f_frsize, disk.f_bavail * disk.f_frsize,
                                 0, seats * per_seat, MARGIN_BYTES)
    bench_guard.check(capacity["fits"], "not enough disk for every retained seat")
    return per_seat, capacity


def other_bytes(work):
    """What the scratch holds outside the workspace images."""
    return sum(os.lstat(os.path.join(folder, name)).st_blocks * 512
               for folder, _, names in os.walk(work) for name in names if name != "workspace.ext4")


def within_budget(work, profile, per_seat, seats):
    """Refuses once this many seats hold more outside their workspaces than was budgeted."""
    allowed = per_seat - Path(profile["base"]).stat().st_size
    bench_guard.check(other_bytes(work) <= seats * allowed,
                      "files outside the workspaces outgrew their budget")


def preflight(options, environ=os.environ):
    """Every gate that must pass before anything is created."""
    check = bench_guard.check
    check(environ.get("POMAR_RACE_HOST_LOCK") == "1", "run through tools/teardown-race.sh")
    check(1 <= options.attempts <= MAX_ATTEMPTS, "1 to 2 attempts")
    work = options.venue.parent
    gate_parent.validate(str(work))
    check(options.venue.is_absolute() and options.out.is_absolute()
          and options.out.parent == work and options.out.name == "race.json"
          and options.venue.name == "v", "use SCRATCH/v and SCRATCH/race.json")
    check(not any(work.iterdir()), "scratch must be empty")
    check(not os.path.lexists(options.venue) and not os.path.lexists(options.out),
          "VENUE and OUT.json must not exist")
    record = bench_guard.verify(options.kit, options.source_commit)
    pin = bench_guard.digest(options.kit / "bench-build.json")
    check(pin == options.build_record_sha256, "kit is not the reviewed build")
    profile = json.loads(options.profile.read_text())
    check(profile.get("allowedHosts") == [], "profile must be offline")
    # The synthetic provider is packaged as bin/agy, which no other agent would run.
    check(profile.get("agent") == "agy", "profile must be for agy")
    per_seat, capacity = room(work, profile, options.attempts)
    return profile, dict(build_record=record, build_record_sha256=pin,
                         seat_bytes=per_seat, capacity=capacity)


def restarted(venue, log, scope, read, order="provider", replay=None):
    """Reads the turn before and after replacing this run's own daemon."""
    def observe():
        status = venue.json("turn", "status", scope["turn"])
        incident = venue.json(*read)
        coverage = coverage_of(venue)
        return venue.daemon.pid, status, incident, coverage

    first = observe()
    venue.kill()
    venue.serve(1, log)
    second = observe()
    parity = (first[0] != second[0] and first[1:] == second[1:]
              and judge(scope, *first[1:], order) == judge(scope, *second[1:], order) == "hit")
    if parity and replay is not None:
        # Validated synthetic observations only. No prompt, raw frame or status.
        with replay.open("x") as handle:
            json.dump(dict(scope=scope, before=first[2], after=second[2]),handle,sort_keys=True)
    return parity, [dict(daemon_sha256=digest(pid), status_sha256=digest(status),
                         incident_sha256=digest(incident), coverage=coverage,
                         verdict=judge(scope, status, incident, coverage, order))
                    for pid, status, incident, coverage in (first, second)]


def call(root, method, params):
    """One request on the scratch venue's own socket; a cancel replies once its turn has ended."""
    with socket.socket(socket.AF_UNIX) as peer:
        peer.settimeout(120)
        peer.connect(str(root / "pomar.sock"))
        peer.sendall(json.dumps({"method": method, "params": params}).encode() + b"\n")
        reply = b""
        while b"\n" not in reply:
            part = peer.recv(65536)
            if not part:
                raise RuntimeError(f"{method} not answered")
            reply += part
    value = json.loads(reply.split(b"\n")[0])
    if isinstance(value, dict) and "error" in value:
        raise RuntimeError(f"{method} refused")
    return value


def owned(venue):
    """Refuses unless the daemon that answers is the one this run started."""
    bench_guard.check(venue.daemon.poll() is None
                      and venue.json("daemon", "status")["pid"] == venue.daemon.pid,
                      "not this run's daemon")


def shut_down(venue, names):
    """Settles and stops every seat, then the daemon; one failure does not skip the rest."""
    stopped, daemon_stopped = {}, False
    if not venue.daemon or venue.daemon.poll() is not None:
        return stopped, daemon_stopped
    try:
        owned(venue)
    except Exception:
        venue.kill()
        return stopped, daemon_stopped
    for name in names:
        outcome = []
        try:
            for turn in call(venue.root, "turn.list", {"seat": name, "active": True}):
                call(venue.root, "turn.cancel", {"turn_id": turn["turn_id"]})
        except Exception as error:
            outcome.append("cancel " + type(error).__name__)
        try:
            venue.run("seat", "stop", name)
            outcome.append(venue.json("seat", "status", name).get("phase"))
        except Exception as error:
            outcome.append("stop " + type(error).__name__)
        stopped[name] = outcome[0] if len(outcome) == 1 else "; ".join(map(str, outcome))
    try:
        venue.run("daemon", "stop")
        daemon_stopped = venue.daemon.wait(timeout=60) == 0
    except Exception:
        venue.kill()
    return stopped, daemon_stopped


def attempt(venue, venue_id, seat, prompt, order):
    started = venue.json("turn", "start", seat, "--input", str(prompt))
    turn, incarnation = started["turn_id"], started["incarnation"]
    if order == "provider":
        work = venue.root.parent
        bench_guard.check(turn.startswith("t-") and len(turn)==18 and
                          all(c in "0123456789abcdef" for c in turn[2:]), "bad turn")
        limit=time.monotonic()+8
        while not (work/("synced-"+turn)).is_dir():
            bench_guard.check(time.monotonic()<limit, "missing sync barrier")
            time.sleep(.005)
    journal = venue.root / "retained" / seat / incarnation / (turn + ".ndjson")
    until = time.monotonic() + 60
    seen = b""
    with open(journal, "rb") as source:
        while True:
            more = source.read(8388609-len(seen))
            bench_guard.check(len(seen)+len(more)<=8388608, "journal too large")
            seen += more
            if more and error_seen(seen, turn, order):
                break
            if time.monotonic() >= until:
                raise RuntimeError("no inbound race marker")
            time.sleep(0.0005)
    call(venue.root, "turn.cancel", {"turn_id": turn})
    if order == "provider":
        bench_guard.check((work/("observed-"+turn)).is_dir(), "barrier timed out")
    scope = {"venue": venue_id, "seat": seat, "incarnation": incarnation, "turn": turn}
    status = venue.json("turn", "status", turn)
    read = ("turn", "incident", turn, "--venue-id", venue_id,
            "--seat", seat, "--incarnation", incarnation)
    incident = venue.json(*read)
    return scope, judge(scope, status, incident, coverage_of(venue), order), read


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("kit", "profile", "venue", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--source-commit", required=True)
    parser.add_argument("--build-record-sha256", required=True)
    parser.add_argument("--attempts", type=int, default=1)
    parser.add_argument("--order", choices=("provider","machine"), default="provider")
    parser.add_argument("--accept-unenforced-budget", action="store_true")
    options = parser.parse_args()
    try:
        bench_guard.check(options.accept_unenforced_budget, "explicit operator acceptance required")
        if options.order=="provider":
            bench_guard.check(options.attempts==1 and options.kit.name.endswith("-qualification"),
                              "single qualification run required")
            os.environ["POMAR_QUALIFICATION_BUILD"]="1"
        else:
            os.environ.pop("POMAR_QUALIFICATION_BUILD",None)
        os.environ.pop("POMAR_QUALIFICATION_ROOT",None)
        profile, gates = preflight(options)
        bench_guard.check(helpers()==0, "other Virtualization helpers present")
    except (Exception, SystemExit) as error:
        sys.exit(f"refused before allocating: {error}")
    spec = importlib.util.spec_from_file_location("bench_live", HERE / "bench-live.py")
    bench = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(bench)

    work = options.venue.parent
    prompt, agent, config, daemon_log = (
        work / f"{options.venue.name}.{suffix}"
        for suffix in ("prompt", "agent.tgz", "profile.json", "daemon.log"))
    os.umask(0o077)
    # It would outrank POMAR_VENUE and send these commands to another daemon.
    os.environ.pop("POMAR_SOCKET", None)
    venue = bench.Venue(options.kit.resolve(), options.venue)
    if options.order=="provider":
        venue.env["POMAR_QUALIFICATION_ROOT"]=str(options.venue)
    attempts, names = [], []
    report = {"schema": "pomar.teardown-race/v1", "evidence": MISS, "attempts": attempts,
              "harness_sha256": bench.sha256(__file__), "restart_parity": False,
              "teardown_ok": False, **gates}
    report.update(order=options.order, quota_enforced=False, available_bytes=[], max_active=1)
    agent_bytes = HOLD if options.order == "machine" else AGENT
    hit = False
    try:
        with open(prompt, "x") as out:
            out.write(PROMPT)
        with tarfile.open(agent, "x:gz") as archive:
            entry = tarfile.TarInfo("bin/agy")
            entry.size, entry.mode = len(agent_bytes), 0o755
            archive.addfile(entry, io.BytesIO(agent_bytes))
        profile.update(codexArchive=str(agent), codexArchiveSHA256=bench.sha256(agent))
        with open(config, "x") as out:
            json.dump(profile, out, sort_keys=True)
        report["kit_sha256"] = {n: bench.sha256(options.kit / n)
                                for n in ("pomar", "pomar-host", "guestd", "launch")}
        venue.run("venue", "init", "--rpc-only")
        with open(daemon_log, "x") as log:
            for index in range(options.attempts):
                seat = f"r{index}"
                # Again each time: the store may have grown and other work may be writing.
                per_seat = room(work, profile, options.attempts - index)[0]
                report["available_bytes"].append(reserve(work, per_seat*(options.attempts-index)))
                names.append(seat)
                venue.run("seat", "profile", seat, "--config", str(config), "--create-workspace")
                if venue.daemon is None:
                    venue.serve(1, log)
                owned(venue)
                venue_id = venue.json("venue", "status")["venue_id"]
                report["available_bytes"].append(reserve(work))
                venue.run("seat", "up", seat, "--mode", "rpc")
                report["available_bytes"].append(reserve(work))
                scope, verdict, read = attempt(venue, venue_id, seat, prompt, options.order)
                report["available_bytes"].append(reserve(work))
                report["rendezvous_observed"]=options.order=="provider"
                attempts.append(dict(scope, verdict=verdict))
                if verdict == "hit":
                    report["restart_parity"], report["observations"] = restarted(
                        venue, log, scope, read, options.order, work/"replay.private.json")
                else:
                    venue.run("seat", "stop", seat)
                # A hit is checked too: PASS needs every attempt within budget.
                within_budget(work, profile, per_seat, index + 1)
                report["available_bytes"].append(reserve(work))
                if verdict == "hit":
                    hit = True
                    break
    except Exception as error:
        report["error"] = type(error).__name__
    finally:
        stopped, daemon_stopped, left, reserved = {}, False, None, {}
        try:
            stopped, daemon_stopped = shut_down(venue, names)
            left = bench.processes_left(venue.binary)
            reserved = venue.json("venue", "status")["reserved"]
        except Exception as error:
            report["teardown_error"] = type(error).__name__
        report.update(daemon_stopped=daemon_stopped, kit_processes_left=left,
                      reserved={k:reserved.get(k) for k in ("cpus","memory")})
        try:
            report["helpers_left"] = helpers()
            report["available_bytes"].append(reserve(work))
        except Exception as error:
            report["teardown_error"] = type(error).__name__
        report["final_seats"] = stopped
        report["teardown_ok"] = (
            "teardown_error" not in report and report["helpers_left"] == 0 and bool(names) and sorted(stopped) == sorted(names)
            and set(stopped.values()) == {"stopped"} and daemon_stopped and left == 0
            and all(reserved.get(k) == 0 for k in ("cpus", "memory")))
        passed = hit and report["restart_parity"] and report["teardown_ok"] and "error" not in report
        if passed:
            report["evidence"] = PASS
        with open(options.out, "x") as out:
            json.dump(report, out, indent=1)
            out.write("\n")
    print(json.dumps({k: report.get(k) for k in
                      ("evidence", "restart_parity", "teardown_ok", "error")}))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
