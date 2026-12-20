# Run the Nonlinear squad demonstration

The driver leases a fresh synthetic worker, checks its one-file patch, removes the seat, runs disposable CI on the candidate commit and only then leases the sparring reviewer. The test harnesses are local shell fixtures packaged in the Codex archive layout. No real model, Git hosting account, external inbox or push credential is used. A failed CI attempt prevents the review and remains available for inspection.

## Patch scope

`seat_diff` includes new non-ignored files, binary files, executable bits, symlinks, edits and deletions against HEAD. The fixture still requires its exact expected one-file change. For live tasks pause writes, review every path and apply the patch with `git apply --index` in a fresh checkout of the reviewed HEAD. Commit and bundle that candidate before CI. A signed pass on the original bundle does not test the patch. Verify the candidate commit and bundle pins.

The launcher temporarily stores an index and new Git objects under a private directory in /tmp. Allow space for changed content even when its final compressed patch is small. The patch limit is 8 MiB. On Linux as UID and GID 1000, run the regression from the repository root.

```bash
(
  set -eu
  d=$(mktemp -d)
  trap 'rm -rf "$d"' EXIT
  rustc +1.91.1 --edition=2021 --test tools/rust-seat-launch.rs -o "$d/test"
  "$d/test" readonly_repo_roundtrip_and_limits
)
```

## Native trial

From the extracted source, use the standard host lock and private ROOT from README.md. Use a newly built Slice 19 KIT and a reviewed offline PROFILE with empty allowedHosts. Use a fresh directory for each run. The driver requires an otherwise empty RPC-only venue and no competing clients.

```bash
set -eu
umask 077
export POMAR_VENUE="$ROOT/q"
"$KIT/pomar" venue init --rpc-only
"$KIT/pomar" venue status
"$KIT/pomar" attempt signing-key > "$ROOT/squad.pub"
shasum -a 256 "$ROOT/squad.pub"
```

For the local fixture, record the public key hash before execution. For cross-host acceptance, compare against a separately enrolled public key and use that read-only file as --key. The venue cannot independently establish its own identity.

```bash
python3 -B examples/nonlinear_squad_demo.py --pomar "$KIT/pomar" \
  --profile "$PROFILE" --key "$ROOT/squad.pub" --output "$ROOT/proof"
"$KIT/pomar" result verify "$ROOT/proof/ci.json" --key "$ROOT/squad.pub"
shasum -a 256 "$ROOT/proof/"{ci.json,worker.patch}
"$KIT/pomar" venue status
```

Check verdict.json against the printed zeo.sparring_verdict/v1 block. Require different incarnations, matching hashes, a signed passing CI body for sourceSHA and ciAttemptID, and zero reserved CPU, memory, disk, promised bytes and unaccounted entries. The private patch, receipt and verdict remain on disk. Zero reservations only describes the venue ledger. The signed CI body authenticates execution. The verdict itself is unsigned and needs its own provenance check before any automated action. No messages or external updates are sent.

On interruption inspect seat status and jobs. Preserve uncertain state. Use a new output path after reconciliation. A timeout can occur after delivery, so never automatically resend a write.

## Programmatic calls

An RPC-only venue uses metadata version 2 so older CLIs reject it. Ordinary version 1 venues retain the PTY default. Select the venue with POMAR_VENUE for the CLI and MCP. The flag applies to this venue. Same-owner programs can select another venue, so restrict the coordinator to approved venues. The policy is independent of network permissions. Use an offline profile or an approved exact egress allowlist.

Seat up, rotate-cred and switch use RPC by default and reject explicit PTY mode. Interactive trials, attach, session state, send, paste, screen and scrollback are unavailable. Use seat status for lifecycle and session rpc for a persistent protocol stream. MCP advertises 16 tools here and 18 in an ordinary venue. The wire name is pomar_rpc_call.

For a running JSON-RPC harness use a fresh request ID and the current incarnation. Replace the example method with a supported operation.

```bash
printf '%s\n' '{"jsonrpc":"2.0","id":"task-7","method":"example","params":{}}' |
  "$KIT/pomar" session rpc-call "$SEAT" --incarnation "$INC" --timeout-ms 15000
```

```python
from pomar import MCP, Pomar
p = Pomar(binary, venue)
with MCP(p) as m:
    reply = m.call("rpc_call", name=seat, incarnation=inc,
                   request={"jsonrpc": "2.0", "id": "task-8", "method": "example"},
                   timeout_ms=15000)
    if "error" in reply:
        raise RuntimeError("harness returned an error")
```

The SDK also exposes p.rpc_call(seat, inc, request, timeout_ms=15000). Use one caller per incarnation. The helper reads one JSON-RPC 2.0 request and matches the response by exact string or integer ID. Errors are returned as protocol messages. It skips notifications, reverse requests and unrelated IDs without replay. It accepts up to 256 KiB per line, 1,024 response lines and 4 MiB of input from the harness per turn. The CLI deadline includes stdin, venue lookup, connect, write and read. It defaults to 30 seconds and accepts 1–120000 ms. MCP request queue time and subprocess startup precede that deadline.

Protocol initialization, streaming notifications and bidirectional approvals remain harness-specific. For Codex or ACP sessions that require them, maintain the SDK p.rpc(seat, inc) stream and implement the vendor handshake. Claude stream-json events without matching JSON-RPC IDs require that streaming interface or a vendor adapter. No live vendor protocol qualification is claimed.
