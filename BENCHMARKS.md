# Pomar benchmarks

Measured on 2026-12-28 with a real daemon and Apple Virtualization guests, from
source commit `973062bc4238300888855b7c41a6d31f25a2db69`. The agent is a shell script that answers at once, so no
model, provider or network time is in these numbers.

Host: Mac16,11, 12 cores, 64 GiB, macOS 27.2.1, shared with other work
while measuring (load averages are listed). Guest: 2 CPUs, 4 GiB.

## Waking a seat

![Time to wake a parked seat](docs/benchmarks/wake.svg)

| Measure | n | Median | Min | Max | Load average |
|---|---|---|---|---|---|
| Wake, sealed profile | 20 | 1.09 s | 882 ms | 1.12 s | 6.0 to 7.6 |
| Wake, base rehashed | 20 | 17.35 s | 16.97 s | 31.20 s | 6.9 to 14.5 |
| 4 seats at once, sealed | 5 | 1.86 s | 1.80 s | 1.89 s | 5.5 to 6.0 |
| 4 seats at once, rehashed | 5 | 18.93 s | 18.52 s | 19.89 s | 6.9 to 8.9 |

A plain profile rehashes the base image on every boot. A sealed profile
(`pomar seat seal`) checks a seal instead, which assumes no one else can write the
base or the profile. See [ARCHITECT.md](ARCHITECT.md). Neither meets its 200 ms target.

| Host phase (median) | Sealed | Base rehashed |
|---|---|---|
| `seed_check` | under 1 ms | 16.22 s |
| `vz_create_start` | 346 ms | 361 ms |
| `guest_setup` | 67 ms | 68 ms |
| `guestd_ready` | 198 ms | 207 ms |
| `total_boot_to_ready` | 971 ms | 17.22 s |

Phase times are the host's own, from each boot's `boot.json`; wall-clock times
above also include the CLI and daemon.

## Turns, incident reads and daemon restart

![Turns, incident reads and daemon restart](docs/benchmarks/control.svg)

| Measure | n | Median | Min | Max | Load average |
|---|---|---|---|---|---|
| Turn round trip | 20 | 52 ms | 33 ms | 76 ms | 5.8 to 5.8 |
| Incident read | 20 | 21 ms | 16 ms | 23 ms | 5.8 to 5.8 |
| Daemon restart | 20 | 30 ms | 28 ms | 33 ms | 5.8 to 5.8 |
| Turns on 4 seats at once | 5 | 229 ms | 174 ms | 246 ms | 5.5 to 6.0 |

A turn round trip is `pomar turn start` then `pomar turn wait`, and an incident
read is one `pomar turn incident`, each as the CLI process. A daemon restart is
timed from starting the new process, after the old one was killed, until it
answers `daemon status`; one seat's machine was running. All four rows are from
the sealed run.

## Incident record after a killed daemon

The daemon was killed and restarted 40 times. The turn's `turn.incident`
answer was unchanged 40 of 40 times. This reads one finished turn; it does
not cover a daemon killed while a turn is running, or host power loss.

Every seat ended the runs in phase: stopped.

## Not measured

- More than 4 seats at once, or a sustained load.
- Real agents and providers.
- A first boot's distribution: each run has one sample (1.33 s sealed,
  17.95 s rehashed).

## Reproduce

Needs an Apple Silicon Mac, a kit built by `tools/build-release.sh`, and an
offline profile from `tools/prepare-offline-profile.sh`, which needs a seed and
pinned inputs that you approve yourself.

```sh
python3 -B tools/bench-live.py KIT PROFILE NEW_VENUE sealed.json --seal
python3 -B tools/bench-live.py KIT PROFILE NEW_VENUE_2 full.json
python3 -B tools/bench-report.py sealed.json full.json "$(git rev-parse HEAD)"
```

Raw samples: [sealed.json](docs/benchmarks/sealed.json), [full.json](docs/benchmarks/full.json).
Summary for other sites: [bench.json](docs/benchmarks/bench.json).
