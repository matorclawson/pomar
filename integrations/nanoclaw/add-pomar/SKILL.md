---
name: add-pomar
description: Add a per-group Pomar microVM runner to a NanoClaw checkout on Apple Silicon. Use for a Docker-free pilot with a dedicated state share.
---

# Add Pomar to NanoClaw

Work in a review branch. Inspect this checkout's group registry, scheduler,
runner invocation, message conversion, cancellation and tests. Record the
existing execution contract. Implement an opt-in backend for one approved
group first. Do not delete the existing backend or fall back to it after a
Pomar error. Do not change unrelated groups or production routing.

## Prerequisites

Use Apple Silicon, macOS 26+, a signed or ad-hoc kit with pomar and
pomar-host together, and a pinned Linux ARM64 harness lock. Verify signatures
with codesign --verify --strict on each executable. Confirm the
com.apple.security.virtualization entitlement is true on pomar-host using
codesign -d --entitlements :- and verify the kit manifest independently.
Use a private short canonical venue, a pinned offline seed on its filesystem,
kernel, OCI pins and a source bundle advertising the commit on a branch.
Require operator approval before provisioning, login or a live task.

## Bind one group

Maintain a trusted host-side map from stable group ID to seat, state directory,
venue, agent and credential ID. Reject missing or duplicate assignments.
Use lowercase seat names of at most 32 ASCII characters beginning with a letter
or digit and continuing with letters, digits, underscores or hyphens.
Never derive a path or command from chat text. Give each group a fresh 0700
directory below the owner's home or a dedicated volume outside the checkout
and venue. Never share the group root, .env, ~/.ssh, Keychains, auth caches,
credential stores, a socket or the NanoClaw IPC directory. Keep configuration,
journals and credentials outside /mnt/state. Treat the guest's persistent
files as untrusted data. Never execute them on the host.

For a fresh pilot, use a private working directory and a trusted kit on PATH.
Set AUTH_DIR to the approved vendor credential directory outside the share.

```sh
set -eu
umask 077
unset POMAR_SOCKET
export POMAR_VENUE="$(cd "$HOME" && pwd -P)/pv"
GROUP=pilot
STATE="$(cd "$HOME" && pwd -P)/pilot-state"
mkdir -m 700 "$STATE"
pomar venue init --rpc-only
pomar cred put pilot-key --agent agy --dir "$AUTH_DIR"
pomar integrate nanoclaw --seat "$GROUP" --venue "$POMAR_VENUE" \
  --agent agy --cred pilot-key --state-dir "$STATE" --out pomar.yaml
```

For an existing venue, verify rpc_only with pomar venue status and skip
initialization. Use pomar cred put exclusively to stage model credentials.
The bundled pomar.yaml.in is the emitter template. Use the emitted YAML.
Replace every REPLACE field with reviewed inputs. Use the harness.lock.json
from pomar harness fetch, a 40-hex source commit and sha256-prefixed OCI
digests. Preserve network_tier: restricted and the sole rw mount at /mnt/state.
Do not add host allowlists to work around an authentication failure.

```sh
pomar plan -f pomar.yaml --json
# Inspect the actions and directory identities before proceeding.
pomar apply -f pomar.yaml --json
pomar plan -f pomar.yaml --json
pomar serve --venue "$POMAR_VENUE" --idle-ttl 900 --max-active-seats 1
```

Run one foreground daemon per venue. Require zero changes on the second plan.
In the runner's environment set the same POMAR_VENUE, unset POMAR_SOCKET,
and set GROUP to the trusted seat ID. Re-run state checks before each launch.
Reject directory replacement or a failed share-check. Do not relax mount flags.

## Implement the runner

Preserve the existing scheduler's one-writer rule. Spawn the absolute binary
with an argument vector, pipes, a minimal environment and no shell. Route only
the authorized group's input and output. Never copy process.env, user API
keys, chat history for another group or host commands into the request.

For agy ACP spawn this subprocess, keeping stdin open through the final reply.

```sh
pomar acp-bridge --seat "$GROUP" --venue "$POMAR_VENUE" --auto-wake --park-on-exit
```

Use an ACP client. Send initialize, session/new with cwd /work and empty
mcpServers, then session/prompt with the returned sessionId. Await each ID.
Relay session/update text for this group. Deny unapproved permissions.
Send session/cancel for cancellation. Close stdin when idle and await exit.
The bridge rejects a dirty checkout. For an intentional edit, inspect the
diff before closing stdin. Persist application state under /mnt/state only.
Do not promise that a stopped process or its in-memory context survives.

For Claude stream-json or Codex app-server, generate vendor-native NDJSON
in a private file REQUESTS. For Codex perform initialize and initialized and
establish a thread before turn/start. Use --expect-id for a single handshake
response. For Claude use a user input frame and wait for the result event.
Assign a fresh opaque KEY for each logical request and reuse it only for an
identical retry. Read INC from the wake result, then TURN from turn_id.

```sh
pomar seat wake "$GROUP" --mode rpc
# Claude
pomar turn start "$GROUP" --incarnation "$INC" --input "$REQUESTS" \
  --idempotency-key "$KEY" --until-field type=result --timeout-ms 600000
# Alternatively, for an initialized Codex thread
pomar turn start "$GROUP" --incarnation "$INC" --input "$REQUESTS" \
  --idempotency-key "$KEY" --until-field method=turn/completed --timeout-ms 600000
pomar turn stream "$TURN" --from-seq 1
# While subscribed, answer only a known inbound callback on this turn.
pomar turn reply "$TURN" --expect-seq "$SEQ" --input "$REPLY"
pomar turn wait "$TURN" --timeout-ms 600000
```

Handle callbacks concurrently while reading the stream. Use the inbound
journal seq and matching ID. Never echo outgoing requests or start a second
writer. Require a matching terminal record and successful wait. On an
unconfirmed start, inspect active turns before retrying. On cancellation
run pomar turn cancel "$TURN" and confirm stopped teardown. Never retry
uncertain work on another backend.

## Verify before enabling

While the seat is running and idle, inspect the fenced diff privately.
After ACP auto-park only the final status check is needed.

```sh
pomar seat diff "$GROUP" --incarnation "$INC" >"$PRIVATE_PATCH"
pomar seat park "$GROUP" --incarnation "$INC"
pomar seat status "$GROUP" --incarnation "$INC"
```

Require phase stopped, clean true and zero reserved seat CPU and memory.
Keep uncertain state for owner recovery. Test two isolated group bindings,
a state marker across park and wake, denial of a third group's request,
permission refusal, stale incarnation, timeout and cancellation. Assert
the selected backend invokes no Docker executable. Report only sanitized
results. Roll back by disabling the binding after confirmed stop.
