#!/usr/bin/env python3
"""Writes BENCHMARKS.md, its charts and the site bundle from bench-live.py output.

    python3 -B tools/bench-report.py SEALED.json REHASHED.json

Every number comes from the two raw files, which are copied beside the charts.
"""
import json
import statistics
import sys
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "benchmarks"
INK, MUTED, BAR, SURFACE, GRID = "#0b0b0b", "#52514e", "#2a78d6", "#fcfcfb", "#d9d8d3"


# Runs made before a change that did not touch how anything is measured, by the
# harness hash they recorded.
EARLIER_HARNESS = {
    "d1dddef019266e86878d0c6be1510792788cb8d32b1c7cd14093913970243872": "These runs used `tools/bench-live.py` as of commit 2072cf2. Since then only its\n"
            "description of when a failed run leaves a receipt has changed.\n",
}


def summary(run, name):
    values = [s["ms"] for s in run["samples"][name]]
    loads = [s["load1"] for s in run["samples"][name]]
    return {"n": len(values), "median_ms": round(statistics.median(values), 1),
            "min_ms": min(values), "max_ms": max(values),
            "load1_min": min(loads), "load1_max": max(loads)}


def show(ms):
    if ms >= 1000:
        return f"{ms / 1000:.2f} s"
    return f"{ms:.0f} ms" if ms >= 1 else "under 1 ms"


def chart(path, title, note, rows):
    """Horizontal bars from a zero baseline: median, with a min to max line."""
    width, left, right, row = 720, 250, 90, 44
    height = 76 + row * len(rows)
    top = max(r[1]["max_ms"] for r in rows)
    scale = (width - left - right) / top
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
           f'viewBox="0 0 {width} {height}" font-family="system-ui,-apple-system,Segoe UI,sans-serif" '
           f'role="img" aria-label="{escape(title)}">',
           f'<rect width="{width}" height="{height}" fill="{SURFACE}"/>',
           f'<text x="16" y="28" font-size="16" font-weight="600" fill="{INK}">{escape(title)}</text>',
           f'<text x="16" y="48" font-size="12" fill="{MUTED}">{escape(note)}</text>',
           f'<line x1="{left}" y1="60" x2="{left}" y2="{height - 12}" stroke="{GRID}"/>']
    for i, (label, s) in enumerate(rows):
        y = 66 + row * i
        end = left + s["median_ms"] * scale
        r = min(4, (end - left) / 2)
        low, high = left + s["min_ms"] * scale, left + s["max_ms"] * scale
        out += [
            f'<text x="{left - 10}" y="{y + 17}" font-size="13" text-anchor="end" fill="{INK}">{escape(label)}</text>',
            f'<path d="M{left} {y + 4}H{end - r:.1f}Q{end:.1f} {y + 4} {end:.1f} {y + 4 + r:.1f}V{y + 22 - r:.1f}'
            f'Q{end:.1f} {y + 22} {end - r:.1f} {y + 22}H{left}Z" fill="{BAR}"/>',
            f'<line x1="{low:.1f}" y1="{y + 13}" x2="{high:.1f}" y2="{y + 13}" stroke="{INK}" stroke-width="2"/>',
            f'<text x="{max(end, high) + 8:.1f}" y="{y + 17}" font-size="13" fill="{INK}">{show(s["median_ms"])}</text>',
        ]
    out.append("</svg>\n")
    path.write_text("\n".join(out))


def table(rows):
    lines = ["| Measure | n | Median | Min | Max | Load average |", "|---|---|---|---|---|---|"]
    for label, s in rows:
        lines.append(f"| {label} | {s['n']} | {show(s['median_ms'])} | {show(s['min_ms'])} | "
                     f"{show(s['max_ms'])} | {s['load1_min']:.1f} to {s['load1_max']:.1f} |")
    return "\n".join(lines)


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    sealed_path, rehashed_path = Path(sys.argv[1]), Path(sys.argv[2])
    sealed, rehashed = json.loads(sealed_path.read_text()), json.loads(rehashed_path.read_text())
    # `base` hashes the base image at each boot. Pomar's `full`, which also hashes
    # the work image, is a third mode and is not measured here.
    for run, expected, mode in ((sealed, True, "sealed"), (rehashed, False, "base")):
        if not (run["measured"] and run["teardown_ok"]) or run["sealed_profile"] is not expected:
            sys.exit("both runs must have measured and torn down cleanly, sealed first")
        booted = {s["host"]["verification"] for k in ("first_boot", "wake") for s in run["samples"][k]}
        if booted != {mode}:
            sys.exit(f"expected every recorded boot to verify as {mode}, saw {sorted(booted)}")
        # Do not take the harness's word for it: every seat needs its own last look.
        expected_seats = {f"b{i}" for i in range(run["seats"])}
        final = run["checks"].get("final_seat_phase", {})
        if set(final) != expected_seats or set(final.values()) != {"stopped"}:
            sys.exit("a run does not show every seat stopped at the end")
        checks = run["checks"]
        if (checks.get("daemon_stopped_when_asked") is not True or checks.get("kit_processes_left") != 0
                or any(checks.get("venue_reserved", {}).get(k) != 0 for k in ("cpus", "memory"))):
            sys.exit("a run does not show a clean end: daemon, processes or reservations")
    for key in ("kit_sha256", "inputs", "host", "guest", "seats", "harness_sha256", "version",
                "source_commit_declared"):
        if sealed[key] != rehashed[key]:
            sys.exit(f"the runs differ in {key}")
    commit = sealed["source_commit_declared"]
    OUT.mkdir(parents=True, exist_ok=True)

    seats = sealed["seats"]
    runs = {"sealed": sealed, "rehashed": rehashed}
    names = sorted(sealed["samples"])
    stats = {mode: {n: summary(run, n) for n in names} for mode, run in runs.items()}
    boot = [("Wake, sealed profile", stats["sealed"]["wake"]),
            ("Wake, base rehashed", stats["rehashed"]["wake"]),
            (f"{seats} seats at once, sealed", stats["sealed"]["wake_all_seats"]),
            (f"{seats} seats at once, rehashed", stats["rehashed"]["wake_all_seats"])]
    control = [("Turn round trip", stats["sealed"]["turn"]),
               ("Incident read", stats["sealed"]["incident_read"]),
               ("Daemon restart", stats["sealed"]["daemon_restart"]),
               (f"Turns on {seats} seats at once", stats["sealed"]["turn_all_seats"])]
    host = sealed["host"]
    note = f"Median, line shows min to max. {host['model']}, synthetic agent, {sealed['started_utc'][:10]}."
    chart(OUT / "wake.svg", "Time to wake a parked seat", note, boot)
    chart(OUT / "control.svg", "Turns, incident reads and daemon restart", note, control)

    phases = ("seed_check", "vz_create_start", "guest_setup", "guestd_ready", "total_boot_to_ready")
    phase_rows = ["| Host phase (median) | Sealed | Base rehashed |", "|---|---|---|"]
    medians = {}
    for phase in phases:
        medians[phase] = {m: round(statistics.median(s["host"][phase] for s in r["samples"]["wake"]), 1)
                          for m, r in runs.items()}
        phase_rows.append(f"| `{phase}` | {show(medians[phase]['sealed'])} | {show(medians[phase]['rehashed'])} |")
    kills = {m: r["checks"]["incident_unchanged_after_daemon_kill"] for m, r in runs.items()}
    survived, tried = (sum(k[i] for k in kills.values()) for i in (0, 1))
    phases_final = sorted({p for r in runs.values() for p in r["checks"]["final_seat_phase"].values()})

    (OUT / "sealed.json").write_text(sealed_path.read_text())
    (OUT / "rehashed.json").write_text(rehashed_path.read_text())
    method = {
        "wake": "wall time of the `pomar seat wake` CLI process for a parked seat; the park is not timed",
        "wake_all_seats": "wall time until every concurrent `seat wake` returned",
        "turn": "`turn start` then `turn wait`, as two CLI processes",
        "turn_all_seats": "one such turn on every seat at once, until the last returned",
        "incident_read": "one `turn incident` CLI process; repeated reads of one finished turn",
        "daemon_restart": "from starting a new daemon until `daemon status` answers; killing and reaping the old one is not timed; one seat's machine is running",
        "first_boot": "`seat up` of a new seat; one sample per run",
        "incident_unchanged_after_daemon_kill": "for each kill a new finished turn's incident is read before and after",
        "end_of_run": "every seat stopped, the daemon stopped when asked, no kit process left, no CPU or memory reservation (stopped seats keep their disk); Apple's virtualization helpers are not checked",
    }
    limitations = [
        f"no more than {seats} seats at once, and no sustained load",
        "a synthetic agent: no real harness, model, provider or guest network",
        "no daemon killed during a running turn, no host crash or power loss",
        "one shared, loaded machine; percentiles beyond the median are not claimed",
        "the source commit is declared by whoever ran it; a kit does not record its commit",
        "not a measurement of ARCHITECT.md's 200 ms target, which runs from request acceptance to a successful guest probe",
    ]
    bundle = {"schema": "pomar.bench.site/v1", "source_commit": commit, "source_commit_is": "declared",
              "measured_utc": sealed["started_utc"], "method": method, "limitations": limitations,
              "runs": {m: {k: r[k] for k in ("started_utc", "ended_utc", "sealed_profile")} for m, r in runs.items()},
              "inputs": sealed["inputs"],
              "host": host, "guest": sealed["guest"], "agent": sealed["agent"], "seats": seats,
              "kit_sha256": sealed["kit_sha256"], "harness_sha256": sealed["harness_sha256"],
              "results": stats, "boot_phase_median_ms": medians,
              "incident_unchanged_after_daemon_kill": {"held": survived, "tried": tried},
              "charts": ["wake.svg", "control.svg"], "raw": ["sealed.json", "rehashed.json"]}
    (OUT / "bench.json").write_text(json.dumps(bundle, indent=1) + "\n")

    guest = sealed["guest"]
    (ROOT / "BENCHMARKS.md").write_text(f"""# Pomar benchmarks

Measured on {sealed['started_utc'][:10]} with a real daemon and Apple Virtualization guests. The kit
was built from commit `{commit}`; a kit does not record its commit, so that is
declared, not checked. The agent is a shell script that answers at once, so no
model, provider or network time is in these numbers.

Host: {host['model']}, {host['cpus']} cores, {host['memory_bytes'] >> 30} GiB, macOS {host['macos']}, shared with other work
while measuring (load averages are listed). Guest: {guest['cpus']} CPUs, {guest['memory_bytes'] >> 30} GiB.

## Waking a seat

![Time to wake a parked seat](docs/benchmarks/wake.svg)

{table(boot)}

A plain profile rehashes the base image on every boot. A sealed profile
(`pomar seat seal`) checks a seal instead, which assumes no one else can write the
base or the profile. See [ARCHITECT.md](ARCHITECT.md). These are times of the CLI
command, not of ARCHITECT.md's 200 ms target, which runs from request acceptance
to a successful guest probe and has not been measured.

{chr(10).join(phase_rows)}

Phase times are the host's own, from each boot's `boot.json`; wall-clock times
above also include the CLI and daemon.

## Turns, incident reads and daemon restart

![Turns, incident reads and daemon restart](docs/benchmarks/control.svg)

{table(control)}

A turn round trip is `pomar turn start` then `pomar turn wait`, and an incident
read is one `pomar turn incident`, each as the CLI process. A daemon restart is
timed from starting the new process, after the old one was killed, until it
answers `daemon status`; one seat's machine was running. Killing the old daemon
is not timed. All four rows are from the sealed run.

## Incident record after a killed daemon

The daemon was killed and restarted {tried} times, each time after a new turn had
finished. That turn's `turn.incident` answer was unchanged {survived} of {tried} times.
This does not cover a daemon killed while a turn is running, or host power loss.

Every seat ended the runs in phase: {', '.join(phases_final)}. Each run's daemon stopped when asked, no
process of the kit was left and the venue held no CPU or memory reservation; stopped
seats keep their disk. Apple's virtualization helper processes were not checked.

## Not measured

- More than {seats} seats at once, or a sustained load.
- Real agents and providers.
- A first boot's distribution: each run has one sample ({show(stats['sealed']['first_boot']['median_ms'])} sealed,
  {show(stats['rehashed']['first_boot']['median_ms'])} rehashed).

## Reproduce

Needs an Apple Silicon Mac, a kit built by `tools/build-release.sh`, and an
offline profile from `tools/prepare-offline-profile.sh`, which needs a seed and
pinned inputs that you approve yourself.

```sh
python3 -B tools/bench-live.py KIT PROFILE NEW_VENUE sealed.json --source-commit SHA --seal
python3 -B tools/bench-live.py KIT PROFILE NEW_VENUE_2 rehashed.json --source-commit SHA
python3 -B tools/bench-report.py sealed.json rehashed.json
```

{EARLIER_HARNESS.get(sealed["harness_sha256"], "")}
Raw samples: [sealed.json](docs/benchmarks/sealed.json), [rehashed.json](docs/benchmarks/rehashed.json).
Summary for other sites: [bench.json](docs/benchmarks/bench.json).
""")


if __name__ == "__main__":
    main()
