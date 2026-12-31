#!/usr/bin/env python3
"""Times a real daemon and Apple VZ guests with a synthetic offline agent.

No provider, credential or guest network is used. The venue it creates is kept:
nothing here deletes VM state.

    python3 -B tools/bench-live.py KIT PROFILE VENUE OUT.json --source-commit SHA

KIT is a verified local kit directory, PROFILE an offline profile written by
tools/prepare-offline-profile.sh, VENUE a new short absolute path and OUT.json a
new file. Use --pinned-build with a POMAR_BENCH_BUILD=1 kit to check the source and binaries. Otherwise SHA is
recorded as declared and not checked. Run on an otherwise idle machine where
possible; the load average is recorded with every sample either way. Once the
arguments are accepted, a failed run writes OUT.json too, unless writing it or
killing a daemon that would not stop fails.

teardown_ok means every seat stopped, the daemon stopped when asked, no process
of the kit was left and the venue held no CPU or memory reservation (stopped
seats keep their disk).
Apple's virtualization helper processes are not checked. Run one at a time per
kit: another run's processes would count as left over.
"""
import argparse
import hashlib
import io
import json
import os
import platform
import re
import subprocess
import sys
import tarfile
import threading
import time
from pathlib import Path

# Answers each prompt at once, so a turn's time is Pomar's and the guest's.
AGENT = b"""#!/bin/sh
while IFS= read -r line; do
  case $line in
    *session/prompt*) printf '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}\\n' ;;
  esac
done
"""
PROMPT = '{"jsonrpc":"2.0","id":1,"method":"session/prompt","params":{}}\n'


def command(*args):
    return subprocess.run(args, capture_output=True, text=True, check=True).stdout.strip()


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as source:
        for chunk in iter(lambda: source.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


class Venue:
    def __init__(self, kit, root):
        self.binary = str(kit / "pomar")
        self.root = root
        self.env = dict(os.environ, POMAR_VENUE=str(root))
        self.daemon = None

    def run(self, *args):
        done = subprocess.run([self.binary, *args], env=self.env, capture_output=True,
                              text=True, timeout=600)
        if done.returncode:
            raise RuntimeError(f"pomar {' '.join(args)}: {done.stderr.strip() or done.stdout.strip()}")
        return done.stdout

    def json(self, *args):
        return json.loads(self.run(*args).splitlines()[-1])

    def serve(self, seats, log):
        self.daemon = subprocess.Popen(
            [self.binary, "serve", "--venue", str(self.root), "--idle-ttl", "3600",
             "--max-active-seats", str(seats)],
            env=self.env, stdout=log, stderr=log)
        until = time.monotonic() + 60
        while time.monotonic() < until:
            if self.daemon.poll() is not None:
                raise RuntimeError("daemon exited")
            try:
                return self.json("daemon", "status")
            except RuntimeError:
                time.sleep(0.02)
        raise RuntimeError("daemon did not answer")

    def kill(self):
        self.daemon.kill()
        self.daemon.wait()


def timed(samples, name, action):
    load = os.getloadavg()[0]
    start = time.monotonic()
    result = action()
    ms = round((time.monotonic() - start) * 1000, 1)
    samples.setdefault(name, []).append({"ms": ms, "load1": round(load, 2)})
    return result


def boot_record(venue, seat):
    """The host's own phase times, in ms, for the seat's newest boot."""
    newest = max((venue.root / "retained" / seat).glob("i-*/boot.json"),
                 key=lambda p: p.stat().st_mtime_ns)
    record = json.loads(newest.read_text())
    mode = {0: "base", 1: "sealed", 2: "full"}[record["mode"]]
    phases = ("seed_check", "store_clone", "rootfs_clone", "vz_create_start",
              "guest_setup", "guestd_ready", "total_boot_to_ready")
    # Newer hosts also time the steps between those phases.
    spans = ("archive_check", "manager_init", "image_lookup", "launch_custody")
    return {"verification": mode, **{k: round(record[k] / 1e6, 1)
                                     for k in phases + tuple(k for k in spans if k in record)}}


def processes_left(binary):
    """Processes still running from the kit, after giving them time to exit."""
    kit = os.path.dirname(binary) + os.sep
    until = time.monotonic() + 30
    while True:
        running = sum(line.startswith(kit) for line in command("ps", "-axo", "command=").splitlines())
        if not running or time.monotonic() >= until:
            return running
        time.sleep(0.5)


def together(actions):
    errors = []

    def guard(action):
        try:
            action()
        except Exception as error:  # reported after every thread has ended
            errors.append(error)

    threads = [threading.Thread(target=guard, args=(a,)) for a in actions]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    if errors:
        raise errors[0]


def turn(venue, seat, prompt):
    started = venue.json("turn", "start", seat, "--input", prompt)
    done = venue.json("turn", "wait", started["turn_id"])
    if done["status"] != "completed":
        raise RuntimeError(f"turn ended {done}")
    return done


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("kit", type=Path)
    parser.add_argument("profile", type=Path)
    parser.add_argument("venue", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--samples", type=int, default=20)
    parser.add_argument("--seats", type=int, default=4)
    parser.add_argument("--seal", action="store_true",
                        help="seal the base once, so boots check the seal instead of rehashing it")
    parser.add_argument("--source-commit", required=True)
    parser.add_argument("--mid-turn", action="store_true", help="separate recovery run on a fresh venue")
    parser.add_argument("--pinned-build", action="store_true")
    options = parser.parse_args()
    if options.samples < 1 or options.seats < 1:
        parser.error("positive samples and seats required")
    if options.mid_turn and not options.pinned_build:
        parser.error("--mid-turn requires --pinned-build")
    agent_bytes = AGENT
    if options.mid_turn:
        agent_bytes = AGENT.replace(b"    *session/prompt*", b"""    *holdProbe*) echo '{"jsonrpc":"2.0","method":"probe/holding","params":{}}' ;;
    *session/prompt*""")
    if options.venue.exists() or options.out.exists():
        parser.error("VENUE and OUT.json must not exist")
    if not re.fullmatch("[0-9a-f]{40}", options.source_commit):
        parser.error("--source-commit takes a full commit id")

    work = options.venue.parent
    prompt, agent, config, daemon_log = (
        work / f"{options.venue.name}.{suffix}"
        for suffix in ("prompt", "agent.tgz", "profile.json", "daemon.log"))
    for path in (prompt, agent, config, daemon_log):
        if os.path.lexists(path):
            parser.error(f"{path} exists; give a VENUE name that has not been used")
    os.umask(0o077)
    os.environ.pop("POMAR_SOCKET", None)
    venue = Venue(options.kit.resolve(), options.venue)
    names = [f"b{i}" for i in range(options.seats)]
    samples, checks = {}, {}
    report = {
        "schema": "pomar.bench/v2",
        "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "source_commit_declared": options.source_commit,
        "sealed_profile": options.seal,
        "samples": samples,
        "checks": checks,
        "measured": False,
        "teardown_ok": False,
    }
    if options.pinned_build:
        from bench_guard import verify
        try:
            report["build_record"] = verify(options.kit, options.source_commit)
        except Exception as error:
            # A rejected kit leaves its receipt and is never run, teardown included.
            report["error"] = type(error).__name__
            with open(options.out, "x") as out:
                json.dump(report, out, indent=1)
                out.write("\n")
            print(json.dumps({k: report[k] for k in ("measured", "teardown_ok", "error")}))
            return 1
    log = None
    try:
        with open(prompt, "x") as out:
            out.write(PROMPT)
        with tarfile.open(agent, "x:gz") as archive:
            entry = tarfile.TarInfo("bin/agy")
            entry.size, entry.mode = len(agent_bytes), 0o755
            archive.addfile(entry, io.BytesIO(agent_bytes))
        profile = json.loads(options.profile.read_text())
        profile.update(codexArchive=str(agent), codexArchiveSHA256=sha256(agent))
        with open(config, "x") as out:
            json.dump(profile, out, sort_keys=True)

        log = open(daemon_log, "x")
        report.update(
            version=command(venue.binary, "version"),
            harness_sha256=sha256(__file__),
            kit_sha256={n: sha256(options.kit / n) for n in ("pomar", "pomar-host", "guestd", "launch")},
            host={"model": command("sysctl", "-n", "hw.model"),
                  "cpus": os.cpu_count(),
                  "memory_bytes": int(command("sysctl", "-n", "hw.memsize")),
                  "macos": platform.mac_ver()[0]},
            guest={"cpus": profile["cpus"], "memory_bytes": profile["memoryBytes"]},
            # What both runs must share. Paths are left out: they are private.
            inputs={"base_sha256": profile["baseSHA256"], "kernel_sha256": sha256(profile["kernel"]),
                    "image_digest": profile["imageDigest"], "init_digest": profile["initDigest"],
                    "source_bundle_commit": profile["sourceSHA"], "agent_sha256": hashlib.sha256(agent_bytes).hexdigest()},
            agent="synthetic offline shell script; no provider, credential or guest network",
            seats=options.seats)
        if options.seal:
            profile["baseSealSHA256"] = command(venue.binary, "seat", "seal", "-actor", "rust-seat",
                                                "--config", str(config))
            config.write_text(json.dumps(profile, sort_keys=True))
        venue.run("venue", "init", "--rpc-only")
        for name in names:
            venue.run("seat", "profile", name, "--config", str(config), "--create-workspace")
        venue.serve(options.seats, log)
        venue_id = venue.json("venue", "status")["venue_id"]
        first = names[0]
        timed(samples, "first_boot", lambda: venue.run("seat", "up", first, "--mode", "rpc"))
        samples["first_boot"][-1]["host"] = boot_record(venue, first)
        for _ in range(options.samples):
            venue.run("seat", "park", first)
            timed(samples, "wake", lambda: venue.run("seat", "wake", first))
            samples["wake"][-1]["host"] = boot_record(venue, first)
        last = None
        for _ in range(options.samples):
            last = timed(samples, "turn", lambda: turn(venue, first, str(prompt)))
        scope = ("turn", "incident", last["turn_id"], "--venue-id", venue_id,
                 "--seat", first, "--incarnation", last["incarnation"])
        from bench_socket import paired
        paired(venue,scope,samples,options.samples,timed)
        survived, turns = 0, set()
        for _ in range(options.samples):
            ended = turn(venue, first, str(prompt))
            turns.add(ended["turn_id"])
            fresh = ("turn", "incident", ended["turn_id"], "--venue-id", venue_id,
                     "--seat", first, "--incarnation", ended["incarnation"])
            before = venue.run(*fresh)
            venue.kill()
            timed(samples, "daemon_restart", lambda: venue.serve(options.seats, log))
            survived += venue.run(*fresh) == before
        checks["incident_unchanged_after_daemon_kill"] = [survived, len(turns)]
        for name in names[1:]:
            venue.run("seat", "up", name, "--mode", "rpc")
        for _ in range(5):
            for name in names:
                venue.run("seat", "park", name)
            timed(samples, "wake_all_seats", lambda: together(
                [lambda n=n: venue.run("seat", "wake", n) for n in names]))
            timed(samples, "turn_all_seats", lambda: together(
                [lambda n=n: turn(venue, n, str(prompt)) for n in names]))
        if survived != options.samples or len(turns) != options.samples:
            raise RuntimeError("post-turn parity failed")
        if options.mid_turn:
            from bench_interrupt import interrupted
            baseline = venue.json(*fresh)
            checks["interrupt"] = interrupted(venue, first, work / (options.venue.name+".hold"),
                                               options.seats, log, baseline)
        report["measured"] = True
    except Exception as error:
        report["error"] = type(error).__name__
    finally:
        stopped, daemon_stopped = {}, False
        if venue.daemon and venue.daemon.poll() is None:
            for name in names:
                try:
                    venue.run("seat", "stop", name)
                    stopped[name] = venue.json("seat", "status", name).get("phase")
                except Exception as error:
                    stopped[name] = type(error).__name__
            try:
                venue.run("daemon", "stop")
                daemon_stopped = venue.daemon.wait(timeout=60) == 0
            except Exception:
                venue.kill()
        checks["final_seat_phase"] = stopped
        checks["daemon_stopped_when_asked"] = daemon_stopped
        try:
            checks["kit_processes_left"] = processes_left(venue.binary)
            checks["venue_reserved"] = venue.json("venue", "status")["reserved"]
        except Exception as error:
            checks["teardown_check_error"] = type(error).__name__
        report["teardown_ok"] = (
            sorted(stopped) == sorted(names) and set(stopped.values()) == {"stopped"}
            and daemon_stopped and checks.get("kit_processes_left") == 0
            # A stopped retained seat keeps its disk reserved, by design.
            and all(checks.get("venue_reserved", {}).get(k) == 0 for k in ("cpus", "memory")))
        report["ended_utc"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        with open(options.out, "x") as out:
            json.dump(report, out, indent=1)
            out.write("\n")
    print(json.dumps({"measured": report["measured"], "teardown_ok": report["teardown_ok"],
                      "error": report.get("error"), "checks": checks,
                      "counts": {k: len(v) for k, v in samples.items()}}))
    return 0 if report["measured"] and report["teardown_ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
