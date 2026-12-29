# Pomar benchmarks

Measured on 2026-12-29 with a real daemon and Apple Virtualization guests. The kit
was built from commit `973062bc4238300888855b7c41a6d31f25a2db69`; a kit does not record its commit, so that is
declared, not checked. The agent is a shell script that answers at once, so no
model, provider or network time is in these numbers.

Host: Mac16,11, 12 cores, 64 GiB, macOS 27.2.1, shared with other work
while measuring (load averages are listed). Guest: 2 CPUs, 4 GiB.

## Waking a seat

![Time to wake a parked seat](docs/benchmarks/wake.svg)

| Measure | n | Median | Min | Max | Load average |
|---|---|---|---|---|---|
| Wake, sealed profile | 20 | 1.05 s | 971 ms | 1.12 s | 4.0 to 4.4 |
| Wake, base rehashed | 20 | 16.97 s | 16.83 s | 18.62 s | 3.0 to 5.4 |
| 4 seats at once, sealed | 5 | 1.87 s | 1.85 s | 1.94 s | 4.4 to 4.5 |
| 4 seats at once, rehashed | 5 | 19.87 s | 19.17 s | 20.08 s | 5.1 to 8.7 |

A plain profile rehashes the base image on every boot. A sealed profile
(`pomar seat seal`) checks a seal instead, which assumes no one else can write the
base or the profile. See [ARCHITECT.md](ARCHITECT.md). These are times of the CLI
command, not of ARCHITECT.md's 200 ms target, which runs from request acceptance
to a successful guest probe and has not been measured.

| Host phase (median) | Sealed | Base rehashed |
|---|---|---|
| `seed_check` | under 1 ms | 15.90 s |
| `vz_create_start` | 338 ms | 343 ms |
| `guest_setup` | 73 ms | 65 ms |
| `guestd_ready` | 202 ms | 200 ms |
| `total_boot_to_ready` | 951 ms | 16.88 s |

Phase times are the host's own, from each boot's `boot.json`; wall-clock times
above also include the CLI and daemon.

## Turns, incident reads and daemon restart

![Turns, incident reads and daemon restart](docs/benchmarks/control.svg)

| Measure | n | Median | Min | Max | Load average |
|---|---|---|---|---|---|
| Turn round trip | 20 | 47 ms | 37 ms | 88 ms | 4.5 to 4.5 |
| Incident read | 20 | 21 ms | 16 ms | 22 ms | 4.5 to 4.5 |
| Daemon restart | 20 | 32 ms | 28 ms | 38 ms | 4.5 to 4.5 |
| Turns on 4 seats at once | 5 | 269 ms | 237 ms | 304 ms | 4.4 to 4.5 |

A turn round trip is `pomar turn start` then `pomar turn wait`, and an incident
read is one `pomar turn incident`, each as the CLI process. A daemon restart is
timed from starting the new process, after the old one was killed, until it
answers `daemon status`; one seat's machine was running. Killing the old daemon
is not timed. All four rows are from the sealed run.

## Incident record after a killed daemon

The daemon was killed and restarted 40 times, each time after a new turn had
finished. That turn's `turn.incident` answer was unchanged 40 of 40 times.
This does not cover a daemon killed while a turn is running, or host power loss.

Every seat ended the runs in phase: stopped. Each run's daemon stopped when asked, no
process of the kit was left and the venue held no CPU or memory reservation; stopped
seats keep their disk. Apple's virtualization helper processes were not checked.

## Not measured

- More than 4 seats at once, or a sustained load.
- Real agents and providers.
- A first boot's distribution: each run has one sample (1.22 s sealed,
  17.13 s rehashed).

## Reproduce

Needs an Apple Silicon Mac, a kit built by `tools/build-release.sh`, and an
offline profile from `tools/prepare-offline-profile.sh`, which needs a seed and
pinned inputs that you approve yourself.

```sh
python3 -B tools/bench-live.py KIT PROFILE NEW_VENUE sealed.json --source-commit SHA --seal
python3 -B tools/bench-live.py KIT PROFILE NEW_VENUE_2 rehashed.json --source-commit SHA
python3 -B tools/bench-report.py sealed.json rehashed.json
```

These runs used `tools/bench-live.py` as of commit 2072cf2. Since then only its
description of when a failed run leaves a receipt has changed.

Raw samples: [sealed.json](docs/benchmarks/sealed.json), [rehashed.json](docs/benchmarks/rehashed.json).
Summary for other sites: [bench.json](docs/benchmarks/bench.json).
