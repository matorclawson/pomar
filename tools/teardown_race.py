"""Tries to land a cancel between a provider error and the turn's finalization.

    python3 -B tools/teardown_race.py KIT PROFILE VENUE OUT.json [--attempts N]

The provider is a synthetic offline shell script, so a PASS covers the daemon's
bound-failure and teardown path and says nothing about a real vendor failure.
VENUE must not exist; each attempt takes a new seat there. A cancel that misses
the window is recorded as a miss, and only a hit that reads the same after a
daemon restart passes.
"""
import argparse
import importlib.util
import io
import json
import os
import socket
import sys
import tarfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
PASS = "synthetic protocol peer teardown PASS (does NOT close live vendor failure)"
MISS = "synthetic protocol peer teardown MISS; gate open"
# Output before the error gives the daemon more journal to sync and read while it
# finalizes. It stays far below the 8 MiB turn limit.
FILLER_LINES = 400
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


def error_seen(journal, turn):
    """Whether the journal holds this turn's complete inbound error reply."""
    for line in journal.split(b"\n")[:-1]:
        row = json.loads(line)
        data = row.get("data")
        if (row.get("turn_id") == turn and row.get("direction") == "in"
                and isinstance(data, dict) and data.get("id") == 1 and "error" in data):
            return True
    return False


def judge(scope, status, incident):
    """"hit", or why this attempt cannot count."""
    if any(incident.get(k) != v for k, v in scope.items()) or status.get("turn_id") != scope["turn"]:
        return "miss: another turn"
    if status.get("status") == "cancelled":
        return "miss: cancel landed before the provider error"
    if status.get("status") != "failed" or status.get("reason") != "provider_error":
        return "miss: not a provider failure"
    if "teardown" not in status:
        return "miss: cancel landed after finalization"
    kinds = [e["kind"] for e in incident.get("events", []) if e["kind"] not in ("start", "frame")]
    if status["teardown"] != "stopped" or kinds != ["failed", "clean"]:
        return "miss: stop not confirmed clean for this turn"
    if incident.get("coverage") != "complete":
        return "miss: incomplete coverage"
    return "hit"


def send_cancel(root, turn):
    """Sends turn.cancel on an open socket; the reply comes once the turn has ended."""
    with socket.socket(socket.AF_UNIX) as peer:
        peer.settimeout(120)
        peer.connect(str(root / "pomar.sock"))
        peer.sendall(json.dumps({"method": "turn.cancel", "params": {"turn_id": turn}}).encode() + b"\n")
        reply = b""
        while b"\n" not in reply:
            part = peer.recv(65536)
            if not part:
                raise RuntimeError("cancel not answered")
            reply += part


def attempt(venue, venue_id, seat, prompt):
    started = venue.json("turn", "start", seat, "--input", str(prompt))
    turn, incarnation = started["turn_id"], started["incarnation"]
    journal = venue.root / "retained" / seat / incarnation / (turn + ".ndjson")
    until = time.monotonic() + 60
    seen = b""
    with open(journal, "rb") as source:
        while True:
            more = source.read()
            seen += more
            if more and error_seen(seen, turn):
                break
            if time.monotonic() >= until:
                raise RuntimeError("no provider error in the journal")
            time.sleep(0.0005)
    send_cancel(venue.root, turn)
    scope = {"venue": venue_id, "seat": seat, "incarnation": incarnation, "turn": turn}
    status = venue.json("turn", "status", turn)
    read = ("turn", "incident", turn, "--venue-id", venue_id,
            "--seat", seat, "--incarnation", incarnation)
    incident = venue.json(*read)
    return scope, judge(scope, status, incident), read, incident


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("kit", "profile", "venue", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--attempts", type=int, default=10)
    options = parser.parse_args()
    if not 1 <= options.attempts <= 50:
        parser.error("1 to 50 attempts")
    if options.venue.exists() or options.out.exists():
        parser.error("VENUE and OUT.json must not exist")
    spec = importlib.util.spec_from_file_location("bench_live", HERE / "bench-live.py")
    bench = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(bench)

    work = options.venue.parent
    prompt, agent, config, daemon_log = (
        work / f"{options.venue.name}.{suffix}"
        for suffix in ("prompt", "agent.tgz", "profile.json", "daemon.log"))
    os.umask(0o077)
    venue = bench.Venue(options.kit.resolve(), options.venue)
    attempts, names = [], []
    report = {"schema": "pomar.teardown-race/v1", "evidence": MISS, "attempts": attempts,
              "harness_sha256": bench.sha256(__file__), "restart_parity": False,
              "teardown_ok": False}
    hit = False
    try:
        with open(prompt, "x") as out:
            out.write(PROMPT)
        with tarfile.open(agent, "x:gz") as archive:
            entry = tarfile.TarInfo("bin/agy")
            entry.size, entry.mode = len(AGENT), 0o755
            archive.addfile(entry, io.BytesIO(AGENT))
        profile = json.loads(options.profile.read_text())
        if profile.get("allowedHosts"):
            raise ValueError("profile must be offline")
        profile.update(codexArchive=str(agent), codexArchiveSHA256=bench.sha256(agent))
        with open(config, "x") as out:
            json.dump(profile, out, sort_keys=True)
        report["kit_sha256"] = {n: bench.sha256(options.kit / n)
                                for n in ("pomar", "pomar-host", "guestd", "launch")}
        venue.run("venue", "init", "--rpc-only")
        with open(daemon_log, "x") as log:
            for index in range(options.attempts):
                seat = f"r{index}"
                venue.run("seat", "profile", seat, "--config", str(config), "--create-workspace")
                names.append(seat)
                if venue.daemon is None:
                    venue.serve(1, log)
                venue_id = venue.json("venue", "status")["venue_id"]
                venue.run("seat", "up", seat, "--mode", "rpc")
                scope, verdict, read, incident = attempt(venue, venue_id, seat, prompt)
                attempts.append(dict(scope, verdict=verdict))
                if verdict == "hit":
                    venue.kill()
                    venue.serve(1, log)
                    report["restart_parity"] = venue.json(*read) == incident
                    hit = True
                    break
                venue.run("seat", "stop", seat)
    except Exception as error:
        report["error"] = type(error).__name__
    finally:
        stopped, daemon_stopped, left, reserved = {}, False, None, {}
        try:
            if venue.daemon and venue.daemon.poll() is None:
                for name in names:
                    venue.run("seat", "stop", name)
                    stopped[name] = venue.json("seat", "status", name).get("phase")
                venue.run("daemon", "stop")
                daemon_stopped = venue.daemon.wait(timeout=60) == 0
            left = bench.processes_left(venue.binary)
            reserved = venue.json("venue", "status")["reserved"]
        except Exception as error:
            report["teardown_error"] = type(error).__name__
            if venue.daemon and venue.daemon.poll() is None:
                venue.kill()
        report["teardown_ok"] = (
            bool(names) and sorted(stopped) == sorted(names)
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
