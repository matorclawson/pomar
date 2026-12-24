# Run an ACP agent through Pomar

Use one trusted local ACP client per dedicated seat. The client starts a Rust
stdio process. Only the local daemon owns the guest RPC stream. **agy acp**
speaks ACP natively, and the bridge translates for Claude seats (see below).
Codex app-server still needs an adapter.

## Claude seats

The bridge answers `initialize` and `session/new` itself and sends each
`session/prompt` to the seat's `claude` process as stream-json. Text, thinking,
tool calls and permission requests come back as ACP updates. Permission options
are allow once or reject once. One bridge offers one session; `session/load`
and other methods are refused. A turn that hits Claude's turn limit is an
error, not a stop reason. An answer to a permission request that arrives after
its turn ended is ignored. A new bridge on a running seat continues the
same guest conversation. Prompts accept text and resource links. The frame
shapes come from a host build of claude 2.1.357; a live guest turn with this
adapter has not been qualified.

## Prepare a fresh pilot

Use a short, private, canonical venue path. Set PROFILE to an approved Linux
ARM64 agy profile with the intended source pin and egress policy. See
[harnesses](harnesses.md), [manifest](manifest.md) and [serve](serve.md).
Keep credentials in the vault, with only a binding ID in deployment config.
For a profile that needs a credential directory, set AGY_PRIVATE_DIR to the
approved private directory and use the following once.

```sh
unset POMAR_SOCKET
export POMAR_VENUE="$HOME/pv"
pomar venue init --rpc-only
pomar cred put pilot --agent agy --dir "$AGY_PRIVATE_DIR"
pomar seat profile demo --config "$PROFILE" --create-workspace
pomar serve --venue "$POMAR_VENUE" --idle-ttl 900 --max-turn-ms 600000
```

In another shell under the same account, check the daemon. In the examples
replace the absolute paths with the output of these commands.

```sh
export POMAR_VENUE="$HOME/pv"
command -v pomar
echo "$POMAR_VENUE"
pomar daemon status
pomar seat status demo
```

## OpenClaw and acpx

Merge this entry into the **gateway user's** private `~/.acpx/config.json`
when using an acpx version with [custom argv agents](https://github.com/openclaw/acpx/blob/main/docs/custom-agents.md).
Use a trusted absolute executable path. Keep the gateway's permission policy
and agent allowlist restrictive.

```json
{
  "agents": {
    "pomar": {
      "argv": ["/opt/pomar/bin/pomar", "acp-bridge", "--seat", "demo",
               "--venue", "/Users/operator/pv", "--auto-wake", "--cred", "pilot",
               "--park-on-exit"]
    }
  }
}
```

Test the command directly from the gateway account first.

```sh
acpx pomar exec 'Report the current guest directory without editing files.'
```

For an existing OpenClaw [ACP backend](https://docs.openclaw.ai/tools/acp-agents)
that resolves these custom agents, authorize the name `pomar` and run
`/acp spawn pomar --mode oneshot`. Check agent resolution in the installed
plugin before routing production traffic. If its registry is restricted to
built-ins, use the direct acpx command for the pilot. The bridge speaks ACP.
An MCP client must use the separate `pomar mcp` entry point.

## Hermes

Use the outbound [ACPClient](https://github.com/NousResearch/hermes-agent/blob/main/agent/acp_client.py)
in the Hermes Python environment. The inbound `acp_adapter` serves Hermes
to other clients and has the opposite role. Supply the command and argv
directly to the client. Run this separately from the acpx pilot.

```python
from agent.acp_client import ACPClient

client = ACPClient(
    acp_command="/opt/pomar/bin/pomar",
    acp_args=["acp-bridge", "--venue", "/Users/operator/pv", "--seat", "demo",
              "--auto-wake", "--cred", "pilot", "--park-on-exit"],
    select_model=False,
)
try:
    reply = client.chat.completions.create(
        messages=[{"role": "user", "content": "Report the guest cwd without editing files."}],
        timeout=180,
    )
    print("response received", bool(reply.choices))
finally:
    client.close()
```

## Contract and custody

- Socket precedence is explicit `--socket`, explicit `--venue DIR` plus
  `pomar.sock`, POMAR_SOCKET, then POMAR_VENUE plus `pomar.sock`.
  Use a private same-UID socket. Anyone with this access can control the venue.
- `--auto-wake` starts a stopped seat once in RPC mode. `--cred ID` selects
  a vault binding on wake and must match a running seat. Restart-required,
  changed or non-RPC incarnations fail closed. Start a fresh client after recovery.
- Default `--work-policy verify-clean` checks a pinned diff before the first
  request and at initialize and session creation/load/resume/fork. If dirty,
  inspect `pomar seat diff demo` locally or recreate the seat. Reserve
  `--work-policy allow-dirty` for deliberate continuation. A diff is a
  point-in-time check. Use separate seats for unrelated tasks.
- Session paths map to /work. The bridge strips advertised client filesystem
  and terminal capabilities, refuses those reverse calls and rejects nonempty
  session MCP server lists. Keep approval prompts interactive and deny unknown
  requests. Never put tokens in arguments, ACP parameters, authentication
  payloads or prompts. The daemon journals both directions locally, including
  tool results. Protect the venue and exclude journals from receipts.
- Use one newline-delimited JSON-RPC 2.0 object per frame (262144 bytes
  including LF). Wait for each request to finish before sending another.
  Controls have a 60 second ceiling capped by the daemon. Prompts inherit its
  limit unless `--turn-timeout-ms MS` sets a shorter one. Use integer or
  string IDs. Notifications from the guest stream in order. Client notifications
  other than cancellation are ignored.
- Reply immediately to permission requests. Replies use the exact request
  sequence on the same turn. If the guest advances the journal while awaiting
  a reply, the daemon rejects the stale sequence and the bridge cancels.
  Concurrent callback pipelines are unsupported.
- Matching `session/cancel` or `$/cancelRequest`, EOF or INT/TERM during a
  turn request cancellation and end the bridge. A successful cancellation
  requires a stopped incarnation. Idle EOF with `--park-on-exit` parks only
  the pinned seat. Parking stops the guest and preserves its workspace.
  A client that force-kills its child may exit before confirmation. Check
  `pomar seat status demo` independently and require a stopped phase and
  clean teardown. Treat uncertain teardown as a failed pilot.

## Checks

Run on the native builder with the repository's private test roots.

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p pomar-cli control::acp
python3 -B tools/check-serve.py "$KIT/pomar"
python3 -B tools/check-acp-bridge.py "$KIT/pomar"
```

The Rust test simulates wake and diff and uses the daemon's actual turn
manager over connected sockets. The process test starts real CLI and daemon
processes with a synthetic running seat and simulated guest, diff and stop
acknowledgements. Neither qualifies a VM or vendor login. Follow with separate
one-shot acpx and Hermes turns on a disposable VM and verify teardown after each.

## Deliver mail as turns

`pomar mail-bridge` runs on the host, one instance per seat. It reads the
seat's own OpenAgentInbox mailbox, sends each message from an allowed sender
as one turn, exports `pomar seat diff` to a private directory, parks the seat
and replies with the status. It does not apply, commit or push anything.

```sh
pomar mail-bridge --mailbox NAME --seat SEAT --venue "$POMAR_VENUE" \
  --cred CRED_ID --allow-sender architect --subject-prefix 'TASK:' \
  --since LAST_SEQ --state ~/bridge/SEAT.json \
  --out ~/bridge/SEAT --once
```

A message is a task only if its sender is allowed, its subject starts with
`--subject-prefix` and its mailbox sequence is greater than `--since`. Both are
required, so ordinary mail and mail already in the box are never run. Set
`--since` to the newest `seq` in `oai --seat NAME inbox` when you first start,
and keep it.

Permission requests are refused unless `--policy FILE` allows them. The file
lists the commands that may run, each written out in full:

```json
{"commands": ["make check", "python3 -B tools/check.py"]}
```

With a policy the bridge allows those exact command strings, once each. Adding
`"work_files": true` also allows reads, edits and searches whose paths are
spelled under `/work`. That is a check on names only: the host cannot see the
guest's symlinks, so a symlink in `/work` leads wherever it points. Only the
request shapes the bridge knows are allowed; an unknown field, a second
differing input or any other tool is refused.

The policy answers only what the agent asks about. In a live test, agy 1.6.0
read a file inside `/work` without asking, so the policy neither saw nor
counted that read; it did ask before reading a file outside `/work`. Do not
rely on the policy to keep anything in `/work` from the agent.

Each record keeps the policy's SHA-256. A listed command can do whatever the guest can, so use a contained
guest with restricted egress, no host secrets and no writable host share: patch
review cannot see writes to a share. A sender allowlist does not make message
text trustworthy. The bridge publishes nothing: publish a patch only after
reviewing `seat diff` on the host and running it through disposable offline CI.

A message is recorded before its turn starts and is never sent again, so an
interrupted turn needs a new message. A status reply that fails to send stays
owed in the state file and is retried on each pass; `--once` then exits nonzero.
Its text is fixed when recorded, and releasing a claim sends a second status. Only the newest inbox page is read. Run
one bridge for a mailbox and never beside another reader of the same seat. The
venue records each seat's state file under `.control`, locks it, and refuses any
other, since the holds live in that file. If the file goes missing, the bridge
stops until it is restored.

The bridge wakes the seat, then fences the turn, the diff and the park to that
incarnation on the venue's own socket. It takes more input only once the diff is
exported and the park reports the seat stopped and clean. After a crash, a failed
export or a failed or unclean stop, it refuses to run until you have inspected
the seat and released the claim with the same options plus
`--reconcile MESSAGE_ID`. Each record and status reply carries `stop`: `clean`,
`unclean` (stopped, but not cleanly) or `unconfirmed`; only `clean` counts as
parked. If the claim has no exported diff, that command first
wakes the seat, exports it and parks, and keeps the hold if any step fails. It
does so only while the seat's incarnation is the one recorded for the claim,
which the daemon checks as it wakes the seat. Do not run `seat switch`,
`rotate-cred` or other turns on the seat while a claim is held: the first two
bypass the daemon, and turns on the same boot are not detected.
If the seat has booted since, or none was recorded, the diff cannot be tied to
the message: inspect it yourself, then add `--without-diff`.

Check it offline against stand-in programs with
`python3 -B tools/check-mail-bridge.py "$KIT/pomar"`.

A turn that leaves changes in the workspace makes the next one fail under the
default work policy. `--allow-dirty` continues on those changes; each patch is
then cumulative against the seat's original base, so apply the newest one only.
It does not move the seat to a newer base.

A failed turn, or one with refused permissions, does not stop intake if its
diff is exported and the seat parks cleanly. Its partial changes stay in the
workspace and appear in later patches, including a successful task's. Such
records and status replies carry `cumulative_patch: true`. Review the whole
patch as the work of every turn since the base, not of the latest task alone.
