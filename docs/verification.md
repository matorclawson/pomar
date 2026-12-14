# Pomar verification and status

## Project status

| Area | Status as of 10 December 2026 |
| --- | --- |
| Latest release | [No binary release published](https://github.com/rodriveracom/pomar/releases). Build from source to try Pomar. |
| On `main` | Batch jobs with signed results, retained developer environments, terminal sessions, and opt-in notification integration. The macOS service migration and rollback ([#192](https://github.com/rodriveracom/pomar/pull/192)) and MIT licensing ([#193](https://github.com/rodriveracom/pomar/pull/193)) are merged. |
| Source workflow | [#215](https://github.com/rodriveracom/pomar/pull/215) documents and guards the source workflow (`make help`, `make doctor`). |

## Measured results

| Scope and exact tested commit | Command | Host | Result | Receipt SHA-256 |
| --- | --- | --- | --- | --- |
| License and binary-notice changes, `8f4f6ca62072307b221ded352cdc6ec23f7a5ac7` ([#193](https://github.com/rodriveracom/pomar/pull/193)) | `make verify` | Apple silicon Mac | Exit 0 in 136 s | `3f191cddd59f76ad8b7723c05a10028f415c8c1faee1203285861d76aeb438e3` |
| Service migration and rollback source, `877390636d60a643d52ffd11050d6c039da6502f` ([#192](https://github.com/rodriveracom/pomar/pull/192)) | `make verify` | Apple silicon Mac | Exit 0 in 133 s | `a8edbb98e2d06eb9e144ab76ad6e7e4aa691c5a65ab17ca7721a6f654ff97070` |
| Bare VM boot, `9a16219b2ab0a8d0fd89ae2f94276504a7cf4da3` | `pomar smoke boot`, 20 cold runs, one at a time | Apple silicon Mac (Mac16,5, 48 GB), macOS 27.2.1 (26B131), shared with other work (1-minute load 2.3 to 10.5) | All 20 exited 0. Start call to first guest output: median 327 ms, 95th percentile 356 ms, range 297 to 389 ms | `511434a36fd90c2be0a89f7d63ca77eeb20af82125488e737e5ea580b64b96c3` |
| Workload benchmarks on current `main` | Pending | Pending | A full job's time to ready, job throughput, memory per VM, and capacity for concurrent development environments are unmeasured. | Pending |

The gate durations are for the build and test gate. The boot figure is a floor:
`smoke boot` starts a VM with no network and runs one command, without Pomar's
own guest processes, and its root filesystem build (about 136 s per run) is
not part of the figure. The receipt digest is of the run's `SHA256SUMS` file,
which lists every raw row and log. Live installed migration and rollback
qualification is pending.

## Quick-start capture

The [terminal capture](images/pomar-quickstart.svg) shows the CLI commands
from the README run on an Apple silicon Mac at source commit
[`4b42373f47731536808d8468104ffe352a577fd4`](https://github.com/rodriveracom/pomar/commit/4b42373f47731536808d8468104ffe352a577fd4).
Both commands exited successfully. The original transcript SHA-256 is
`cc11b3a4b59f9bc85ea5b634427057ba024bb9e1ba51824e389e0b522cb4a011`.
