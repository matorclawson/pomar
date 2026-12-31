# Capability envelopes

A capability envelope is a named limit on what a retained seat may be given.
Pomar checks it wherever it reads the seat's profile and refuses anything wider.
There are no prompts: a refused setting fails before the VM starts.

The one envelope is `reviewer`, for a non-interactive blind review.

## Use it

In a [manifest](manifest.md) with an `rpc_only` venue:

```yaml
seats:
  reviewer-a:
    envelope: reviewer
    agent: claude
    credential: reviewer-a-model
```

A JSON profile for `seat profile` takes `"envelope": "reviewer"` and then also
needs `"strictModuleProxy": true`.

## Run one review

Start `pomar serve` on an RPC-only venue, then:

```sh
python3 -B examples/envelope_review.py --pomar "$KIT/pomar" --venue "$POMAR_VENUE" \
  --profile reviewer.json --prompt task.md --output review-out --cred reviewer-model
```

It creates a new seat, asks once through `pomar acp-bridge`, writes
`verdict.json` and `reply.txt`, and removes the seat after a clean stop. If it
cannot confirm the stop, it removes nothing and names the seat to check. It
does the same after a failed creation unless the venue's seat list shows no seat
by that name.

Each permission request the harness raises is rejected, or allowed once with
`--approve-requests`. That is not a no-tools boundary: a harness can run some
tools without asking, such as read-only tools in Codex, and those are not
stopped. The envelope and the VM are the limit. The verdict is unsigned,
and the reviewed source can try to steer the reviewer, so treat it as advice.
Tests use a stand-in. With the real CLI and no VM host, seat creation succeeded
and the failed boot left the seat in place and named. No review has run in a VM
or with a provider.

## Review from another account

`examples/envelope_review_gate.py CONFIG` is meant to be the only command a
caller can run as the reviewer user, as an SSH forced command. The caller sends
a bundle and a task; the root-owned `CONFIG` fixes the rest:

```json
{"pomar": "/opt/pomar/pomar", "venue": "/Users/reviewer/pv",
 "work": "/Users/reviewer/work", "cred": "reviewer-model",
 "profile": {"agent": "claude", "allowedHosts": ["api.anthropic.com"]}}
```

`profile` holds the rest of a seat profile (seed, kernel, images, harness and
limits). The gate adds the source, `envelope` and `strictModuleProxy`. `CONFIG`
must be a canonical path, and it and every directory above it owned by root and
not writable by others; keep the scripts the same way. The task must fit, once encoded, in one 256 KiB prompt
frame. At most `maxConcurrent`
(default 2) calls run at once, the upload must finish within five minutes, and
its files are removed unless a seat may be left behind. At `maxKept` (default 8)
kept reviews it takes no more until the owner clears them. It is
tested with the driver replaced, and has not run over SSH or with a VM.

**The gate does not keep the model credential from its caller.** The caller
writes the task and supplies the source, the credential is inside the guest, and
the model's reply is returned unfiltered. A task, or text in the source, can ask
for the credential in the reply, in any encoding. Refusing permission requests
and limiting egress do not stop that. Lock the gate only to a caller that may
hold the credential, or run it yourself with a credential made for that run and
revoke it afterwards. Treat `reply` as able to contain it.

Any account that can become root, including one with passwordless sudo, can
read the venue and act as its user whatever this gate does. The callers being
kept out must not have that.

## What it refuses

- Any `allowedHosts` entry that is not one of the agent's model hosts. The
  `restricted` and `airgapped` tiers fit; `balanced` and other `extra_hosts`
  do not.
- `mounts` and `cdp`.
- A module proxy that is not strict.
- A venue that is not RPC-only, so the seat cannot be attached or typed into.
- `seat switch`, `seat refresh` or `pomar apply` adding or removing the
  envelope. Remove the seat and create another.
- An envelope name it does not know. A release without this feature refuses
  such a profile as having an unexpected field.

## What it does not do

- **It does not isolate a reviewer from the venue's owner.** The VM keeps the
  seat away from the host. Any process of the owning macOS user can still read
  the venue, its disks, journals and stored credentials, and drive the seat.
  Blind review between agents that share a macOS user is policy only. For a
  mechanical boundary each venue needs its own non-admin macOS user, which the
  operator creates.
- The model credential is inside the guest, and code there can send it to the
  allowed hosts. Import only that: a configuration directory given to
  `pomar cred put` is not inspected.
- HTTPS is not inspected, so anything the agent can read can leave through the
  model API.
- The source bundle is whatever the owner supplies. Keep secrets out of it.
- It raises no approval. A refused destination gets a 403 from the egress
  proxy. Under `pomar serve` it is also published as
  [`egress.refused`](serve.md), sampled once a second and once more after the
  seat stops; `serve.md` lists what can still be missed.
- It limits retained seats. Disposable trials are run by the owner and can
  open a terminal.
- A retained workspace carries state from one turn to the next. Use a new seat
  for each blind review.

## Roles it does not fit

Guests run Linux and have no route to the host. Work that needs `launchctl`,
`tmux` or other host control cannot run inside an envelope.

## Not yet verified

The refusals are covered by offline tests. No envelope seat has been booted in a
VM with a provider.
