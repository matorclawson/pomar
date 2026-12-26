# Pomar changes

## Unreleased

### Removed
- `pomar mail-bridge`. The bridge is maintained in OpenAgentInbox and drives `pomar acp-bridge`. Claims held by the built-in bridge are not read there: resolve them and stop it before upgrading.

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
