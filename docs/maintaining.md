# Maintaining Pomar

Operating rules that are not obvious from the code. See CONTRIBUTING.md for the
checks themselves.

## Pull requests

- Add the `CHANGELOG.md` entry under Unreleased in the first commit, before
  asking for review, so the reviewed head does not move.
- Start the body with a `sow: <id>` line. Signing is refused without it.

## Gate scratch

- Keep `TMPDIR` short. Test venues nest deeply under it and Darwin limits a
  socket path to 104 bytes. Where there is no shared scratch parent,
  `d=$(mktemp -d /private/tmp/XXXX)` then
  `TMPDIR="$d" POMAR_TEST_TMP_ROOT="$d" make verify` works. Remove `$d` after a
  passing run.
- Never allocate scratch in a venue. `tools/gate_parent.py` refuses one.

## Benchmarks

- Measure Darwin performance on the dedicated benchmark host, not on a shared
  build machine.
- Take the fleet's host lock and confirm the command you call really locks: a
  wrapper of the same name may run the job unlocked.
- If a gate cannot run under the lock, say so in that pull request and get it
  accepted there. Acceptance does not carry to the next one.

## Paths and names

- One user-facing command, `pomar`. Add no other command to `PATH`.
- Add no new config, state or log path outside the `ac.zeo` names. Add a new
  state directory to the share and scratch refusal lists before writing to it.
- Name venues, folders and examples descriptively, for example `pomar-venue`.

## Open follow-ups

- The loss watch is sampled. A machine that dies after the watch window is
  announced as `seat.uncertain` but is missing from the turn's incident.
- `pomar.events/v1` has no events for usage limits, low context or expired
  logins. Each needs captured vendor frames first; no text matching.
- Remote clients are meant to pair with an Ed25519 device key over TLS, with
  observer and operator roles. Nothing is implemented; the wire contract in
  `docs/remote-pairing.md` is a proposal, not yet agreed.
