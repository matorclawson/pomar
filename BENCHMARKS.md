# Pomar benchmarks

Measured on 2026-12-28 with a real daemon and Apple Virtualization guests. The kit
was built from commit `973062bc4238300888855b7c41a6d31f25a2db69`; a kit does not record its commit, so that is
declared, not checked. The agent is a shell script that answers at once, so no
model, provider or network time is in these numbers.

Host: Mac16,11, 12 cores, 64 GiB, macOS 27.2.1, shared with other work
while measuring (load averages are listed). Guest: 2 CPUs, 4 GiB.

## Waking a seat

![Time to wake a parked seat](docs/benchmarks/wake.svg)

| Measure | n | Median | Min | Max | Load average |
|---|---|---|---|---|---|
| Wake, sealed profile | 20 | 1.09 s | 888 ms | 1.20 s | 3.8 to 6.0 |
| Wake, base rehashed | 20 | 17.08 s | 16.96 s | 21.69 s | 5.1 to 12.7 |
| 4 seats at once, sealed | 5 | 1.89 s | 1.85 s | 1.90 s | 5.2 to 5.3 |
| 4 seats at once, rehashed | 5 | 19.24 s | 18.70 s | 20.78 s | 8.2 to 10.6 |

A plain profile rehashes the base image on every boot. A sealed profile
(`pomar seat seal`) checks a seal instead, which assumes no one else can write the
base or the profile. See [ARCHITECT.md](ARCHITECT.md). These are times of the CLI
command, not of ARCHITECT.md's 200 ms target, which runs from request acceptance
to a successful guest probe and has not been measured.

| Host phase (median) | Sealed | Base rehashed |
|---|---|---|
| `seed_check` | under 1 ms | 16.04 s |
| `vz_create_start` | 345 ms | 348 ms |
| `guest_setup` | 66 ms | 70 ms |
| `guestd_ready` | 202 ms | 124 ms |
| `total_boot_to_ready` | 962 ms | 16.99 s |

Phase times are the host's own, from each boot's `boot.json`; wall-clock times
above also include the CLI and daemon.

## Turns, incident reads and daemon restart

![Turns, incident reads and daemon restart](docs/benchmarks/control.svg)

| Measure | n | Median | Min | Max | Load average |
|---|---|---|---|---|---|
| Turn round trip | 20 | 51 ms | 34 ms | 93 ms | 5.5 to 5.7 |
| Incident read | 20 | 19 ms | 15 ms | 22 ms | 5.5 to 5.5 |
| Daemon restart | 20 | 34 ms | 30 ms | 41 ms | 5.5 to 5.5 |
| Turns on 4 seats at once | 5 | 287 ms | 250 ms | 306 ms | 5.2 to 5.2 |

A turn round trip is `pomar turn start` then `pomar turn wait`, and an incident
read is one `pomar turn incident`, each as the CLI process. A daemon restart is
timed from starting the new process, after the old one was killed, until it
answers `daemon status`; one seat's machine was running. Killing the old daemon
is not timed. All four rows are from the sealed run.

## Incident record after a killed daemon

The daemon was killed and restarted 40 times, each time after a new turn had
finished. That turn's `turn.incident` answer was unchanged 40 of 40 times.
This does not cover a daemon killed while a turn is running, or host power loss.

Every seat ended the runs in phase: stopped.

## Not measured

- More than 4 seats at once, or a sustained load.
- Real agents and providers.
- A first boot's distribution: each run has one sample (1.10 s sealed,
  22.85 s rehashed).

## Reproduce

Needs an Apple Silicon Mac, a kit built by `tools/build-release.sh`, and an
offline profile from `tools/prepare-offline-profile.sh`, which needs a seed and
pinned inputs that you approve yourself.

```sh
python3 -B tools/bench-live.py KIT PROFILE NEW_VENUE sealed.json --source-commit SHA --seal
python3 -B tools/bench-live.py KIT PROFILE NEW_VENUE_2 full.json --source-commit SHA
python3 -B tools/bench-report.py sealed.json full.json
```

Raw samples: [sealed.json](docs/benchmarks/sealed.json), [full.json](docs/benchmarks/full.json).
Summary for other sites: [bench.json](docs/benchmarks/bench.json).
