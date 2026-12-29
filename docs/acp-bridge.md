# Run an ACP agent through Pomar

Use one trusted local ACP client per dedicated seat. The client starts a Rust
stdio process. Only the local daemon owns the guest RPC stream. **agy acp**
speaks ACP natively, and the bridge translates for Claude and Codex seats (see
below). `pomar help -json` lists the agents a build serves in `acp_bridge.agents`;
a build without that field may or may not include the translations.

## Codex seats

The bridge answers `initialize` itself. `session/new` initializes the guest's
`codex app-server` and starts one thread with approval policy `untrusted`; each
`session/prompt` is one `turn/start` on it. Message and reasoning deltas,
command and file-change items and their approval requests come back as ACP
updates. Permission options are allow once or reject once; other guest requests
are refused, as is any approval that does not name the turn in progress. One
bridge offers one session, and a new bridge starts a new thread,
so it does not continue an earlier conversation. Prompts accept text and
resource links. The frame shapes follow the schema of codex-cli 0.167.1. One live
guest turn, whose prompt asked for no tools, passed on 2026-12-29; tool calls
and approval requests have not been qualified live.

## Claude seats

The bridge answers `initialize` and `session/new` itself and sends each
`session/prompt` to the seat's `claude` process as stream-json. Text, thinking,
tool calls and permission requests come back as ACP updates. Permission options
are allow once or reject once. One bridge offers one session; `session/load`
and other methods are refused. A turn that hits Claude's turn limit is an
error, not a stop reason. An answer to a permission request that arrives after
its turn ended is ignored. A new bridge on a running seat continues the
same guest conversation. Prompts accept text and resource links. The frame
shapes come from a host build of claude 2.1.357. On 2026-12-29 one live guest turn
whose prompt asked for no tools passed, and so did one with a single tool call: a
fixed read-only command, whose one permission request was allowed once. A rejected
permission, other tools and repeated calls have not been qualified live.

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
- A guest's success answer is relayed only if the daemon did not then fail the
  turn for a reason of its own, such as an unsynced journal. Such a turn is an
  error; inspect the seat before going on.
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

Pomar does not read mailboxes. The bridge that delivers OpenAgentInbox messages
as seat turns is maintained in OpenAgentInbox and drives `pomar acp-bridge`.
