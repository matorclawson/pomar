# Pomar changes

## Unreleased

### Changed
- `pomar seat rm` records a removal before deleting anything. An interrupted one no longer stops the venue from listing or serving its other seats, and is finished by the next listing or a repeated removal. A ledger write interrupted before it took effect is discarded, and no longer blocks later writes and admissions.
- A seat session with unconfirmed stops for four incarnations is refused new boots and turns until one is confirmed stopped; see `docs/serve.md`.

### Added
- `orchard.control` lets a local same-user client list, create, drive and remove retained seats. It is off unless the daemon runs with `POMAR_ORCHARD=1` on an RPC-only venue, it does not authenticate the client, and `retire` permanently deletes the seat.
- `docs/remote-pairing.md` proposes a wire contract for pairing remote clients. Nothing is implemented.
- `pomar turn incidents` and the MCP tool `pomar_turn_incidents` list the turns whose incident records are retained.
- `examples/envelope_review_gate.py` is a single SSH forced command that runs one review from a bundle and a task.
- `examples/envelope_review.py` runs one review in a fresh reviewer-envelope seat and writes its verdict.
- The daemon publishes `seat.uncertain` for a machine it finds uncertain while no turn or call holds the seat, including one that dies after a turn's loss watch has ended. The turn's incident record is unchanged.
- The daemon publishes `egress.refused` with the seat and `host` when a running seat's egress proxy refuses a destination.
- A retained seat can declare `envelope: reviewer`, in its profile or manifest. Pomar then refuses any egress beyond the model vendor's hosts, mounts, cdp, a non-strict module proxy and a terminal venue, and the seat keeps the envelope until it is removed. See `docs/capability-envelope.md`.
- `docs/maintaining.md` records the operating rules and open follow-ups for maintaining Pomar.

### Fixed
- `docs/serve.md` says that the incident list names every seat's retained turns, including to an MCP client of an RPC-only venue.
- A stopped seat is read once more for `egress.refused`, so fewer refusals just before a stop are missed; `docs/serve.md` lists the cases that remain.
- `docs/capability-envelope.md` says that a caller of the review gate can obtain the model credential through the reply.
- The control and ACP bridge tests no longer fail when the machine stalls for a few seconds: their hang guards are 60 seconds, not 4 to 5.
- `tools/gate_parent.py` refuses a scratch parent that is a Pomar venue or sits inside one.
- A turn that fails, is cancelled or times out is no longer reported as ended when the daemon cannot record it durably, as a completed turn already was not.

### Changed
- The proxy drain test no longer depends on no other process holding a copy of its socket.
- The guest PTY tests run as any unprivileged user; run as root they still drop to the seat user. A separate test checks that the production spawn drops to uid 1000 or refuses. The guest itself drops to uid 1000 as before, and the pinned guest binary is unchanged.

## v0.1.0-rc.3 · Source preview

Covers the merged PRs from #253 to #297 (#273 was closed without merging) and #299 and #301. Source preview only: signed macOS binaries are not published. A real provider failure racing a late cancel has not been exercised live.

### Fixed
- The help of `tools/teardown_race.py` names the venue and report paths its preflight requires.
- `tools/teardown_race.py` could not record a pass: it expected `coverage` in a `turn.incident` reply, which has no such field. It now reads `incident_coverage` from `daemon.status`, can also try the cancel-first order (`--order machine`), keeps 50 GiB of disk margin, takes at most two attempts and requires `--accept-unenforced-budget`.
- `tools/teardown_race.py` no longer needs Python 3.11.
- `tools/teardown_race.py` refuses a profile for another agent than `agy` before allocating, and `tools/bench_audit.py` refuses a report that pins a file twice.
- `events.subscribe` sends an event only once the index holding it is on disk, and expires a cursor the retained history no longer covers.
- `incident_coverage` reads `incomplete` when a turn lost its connection and the daemon could not look at its machine, at all or at the end of its watch, because the venue was held.
- A turn is no longer reported as completed when the daemon cannot record it durably.
- Directory shares and scratch paths now refuse Pomar's `ac.zeo` config, state and log directories, as they already refused the legacy ones.
- `pomar acp-bridge` no longer reports success for a turn the daemon recorded as failed.
- The formula written by `tools/package-macos.sh --homebrew` runs `pomar` through an exec script, so the CLI finds `pomar-host`, `guestd` and `launch`. Its test checks the CLI version (#260).

### Added
- `tools/teardown_race.py` tries to cancel a turn as its synthetic provider fails, and labels the result as synthetic evidence. A test covers a cancel that arrives after a provider failure.
- `make check` tests the benchmark's capacity gate, build record and interrupted-turn probe.
- `tools/bench_audit.py` checks the three original files of a benchmark against the hashes in its report and the harness at their commit.
- `docs/acp-bridge.md` records one live Claude tool call with an allowed permission request.
- `pomar help -json` lists the seat agents `acp-bridge` serves, in `acp_bridge.agents`.
- `tools/bench-live.py` checks a pinned kit against its build commit with `--pinned-build`, and `--mid-turn` probes a daemon kill during a turn. `tools/bench_guard.py` refuses a benchmark that would not fit the disk.
- `boot.json` also times `archive_check`, `manager_init`, `image_lookup` and `launch_custody`, and `tools/bench-live.py` records them.
- Events `harness.prompt_waiting`, `harness.prompt_reply_written` and `harness.prompt_closed` follow a harness's requests during a turn.
- The daemon method `events.snapshot` returns seats, running turns and the cursor to resume `events.subscribe` from.
- `turn.status` reports `last_output_age_ms` for a running turn.
- `events.subscribe` events carry the `pomar.events/v1` envelope (`schema`, `venue`, `generation`, `at_ms`), and add `harness.busy`, `harness.idle`, `harness.state_unknown` and `daemon.restarted`. Every subscriber receives the new kinds, and the 256 retained events now cover about half as many turns.
- Measured real-VM benchmarks in BENCHMARKS.md, with the harness that produces them (`tools/bench-live.py`).
- The daemon method `turn.incidents` lists the turns whose incident records are retained, in pages.
- `pomar acp-bridge` translates ACP for Codex seats; one live turn whose prompt asked for no tools has passed, and tool calls are not yet qualified live.
- A turn that loses its connection while its machine becomes uncertain records an `unconfirmed` stop.
- MCP tool `pomar_turn_incident`.
- `turn.incident` reports a `clean` stop when the host's receipt names the turn's own stop request.
- The daemon method `turn.incident` returns the incident history of an ended turn. Records are retained for 30 days, at most 1024 of them and 1 MiB, apart from the 128-turn history; unconfirmed stops are kept. `daemon.status` reports `incident_coverage`.

### Removed
- The status window app (`tools/PomarApp.swift`) and the `--app` and `--dmg` packaging options. Pomar.app is built separately.
- `pomar mail-bridge`. The bridge is maintained in OpenAgentInbox and drives `pomar acp-bridge`. The new bridge does not read the built-in bridge's state file, so drain that file first. Before upgrading, with the old binary:
  1. Stop the running `pomar mail-bridge`.
  2. Release each held claim with `--reconcile MESSAGE_ID`.
  3. Run it once more with the same options, `--once` and `--since 18446744073709551615`, which starts no new task and sends the status replies still owed. Repeat until it exits 0: a held claim or an unsent reply makes it exit nonzero.

  Then follow [Moving from the built-in bridge](https://github.com/rodriveracom/openagentinbox/blob/main/connectors/pomar/README.md#moving-from-the-built-in-bridge).

### Changed
- Code signing identifiers are `ac.zeo.pomar` for the CLI and `ac.zeo.pomar.pomar-host` for the host (#258, #259). The Keychain probe uses the service `ac.zeo.pomar.key-probe`.

## v0.1.0-rc.2 · Source preview

Covers Slices 20 to 30 and PRs #233-#252 on top of the Slice 19 cutover. Source preview only: signed macOS binaries are not published, and native Claude and Codex seat qualification is pending.

### Added
- `pomar turn reply` answers an active agent turn (#237).
- `pomar.yaml` manifest with `plan` and `apply` for stopped seats, and network tiers (#238).
- Read-only and read-write directory mounts at `/mnt/<name>`, and a strict CDP URL guard (#239).
- `pomar acp-bridge` for ACP clients (#240), with a Claude stream-json adapter (#248).
- `pomar integrate` generators for NanoClaw, and release staging (#241).
- Opt-in `disk_sync: full` for retained seats (#243). Disposable CI refuses it (#244).
- `pomar mail-bridge`, one mailbox message per seat turn (#245), governed by a written permission policy (#250), with `--allow-dirty` to continue on unlanded changes (#251) (experimental; scheduled to move to openagentinbox before v0.1.0).
- `pomar seat refresh` moves a retained seat to a landed source. It discards uncommitted and untracked changes (#247).
- Retained seat recovery, persistent serving and turns, harness management and host verification (#235).

### Changed
- Guest health failures name the failed check (#246).
- RPC Claude seats start with `--permission-prompt-tool stdio`, so tool use asks the client first (#248).
- Directory shares refuse Hetzner and Cloudflare credential directories and `.wrangler` (#252).

### Fixed
- `seat_diff` includes new files (#233).
- Control replies larger than 8 KiB are no longer cut off (#242).
- `acp-bridge` keeps the turn when an update arrives during a pending permission reply (#249).

## Slice 19 · Cutover candidate

Restores attribution, governance, a Makefile and the pre-push hook. Source checks bind the dependency inventory to both lockfiles. The macOS package carries the attribution files. The guest and runtime behavior remain at Slice 18 apart from release identifiers. CUTOVER.md lists retired commands and required reviews. No merge or publication is implied.

## Slice 18 · RPC-only venues

Introduced restricted venues, bounded correlated JSON-RPC calls and a disposable worker, CI and sparring demonstration. ENG-UK qualified the five gates and a separate synthetic squad on Apple VZ. Real vendor protocol and account checks remain separate.
