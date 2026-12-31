# Remote pairing wire contract (proposal)

Status: proposed, not agreed. Nothing here is implemented. `pomar serve` has no
TCP listener today, and this document changes no behaviour.

## Goal and limits

Let a second machine watch, and where permitted drive, one venue's daemon. A
remote client holds an Ed25519 device key and has one of two roles, observer or
operator. The local Unix socket and its same-user check stay as they are.

Not covered: discovery, NAT traversal, relays, several users of one venue,
per-seat permissions, and remote device management.

## Listener

Off unless all three are given:

```sh
pomar serve --venue "$POMAR_VENUE" \
    --remote 192.0.2.10:7443 --remote-cert cert.der --remote-key key.der
```

- An explicit IP address and port. A wildcard address is refused.
- TLS 1.3 only, without early data or session resumption.
- The operator supplies the certificate and key. The key file must be owner-only.
  Pomar does not generate it, which avoids a new certificate dependency.
- The client trusts exactly one certificate, by the SHA-256 of its DER bytes,
  and still verifies the handshake signature. No certificate authority, name or
  expiry is consulted. Changing the certificate means pairing again.

## Pairing

There is no network pairing request. Both values travel out of band.

1. On the client, `pomar remote key` creates the device key if absent, mode 0600,
   and prints the 32-byte public key in hex.
2. On the daemon host:
   `pomar device add laptop --role observer --public-key HEX`.
   It prints the certificate fingerprint.
3. On the client:
   `pomar remote add home 192.0.2.10:7443 --fingerprint HEX`.

`pomar device list` and `pomar device remove NAME` complete the set. These are
local commands. Devices are stored in `.control/devices.json` in the venue, mode
0600, at most 16 entries, with unique names and keys. A role changes only by
removing and adding the device.

## Connection

One request per connection, NDJSON, as on the local socket.

1. After the handshake both ends compute 32 bytes of TLS exporter output with
   the label `EXPORTER-pomar-remote-v1` and an empty context.
2. The client sends one line of at most 512 bytes:

   ```json
   {"schema":"pomar.remote/v1","key":"<64 hex>","signature":"<128 hex>"}
   ```

   The signature is Ed25519 over the bytes `pomar.remote/v1`, a newline, then the
   32 exporter bytes.
3. The daemon answers with one line:

   ```json
   {"schema":"pomar.remote/v1","venue":"v-0123456789abcdef","role":"observer"}
   ```
4. The client sends the request line, `{"method":…,"params":…}`. Replies follow
   in the local socket's framing, with the field limits below.

The exporter value belongs to one connection, so a captured signature is useless
on another, and a server that the client wrongly trusts cannot replay it to the
real daemon.

A bad line, unknown key, wrong signature or removed device gets
`{"error":"unavailable"}` and a close. The daemon reads no request line before
authentication succeeds.

## Roles

Any method not listed is refused, including methods added later.

| Method | Observer | Operator |
|---|---|---|
| `daemon.status`, `venue.status` | yes | yes |
| `seat.list`, `seat.status` | yes | yes |
| `turn.list`, `turn.status`, `turn.wait` | yes | yes |
| `events.snapshot`, `events.subscribe` | yes | yes |
| `turn.incident`, `turn.incidents` | yes | yes |
| `turn.subscribe`, `seat.diff` | no | yes |
| `turn.start`, `turn.reply`, `turn.cancel` | no | yes |
| `seat.up`, `seat.wake`, `seat.park`, `seat.hibernate`, `seat.stop` | no | yes |
| `seat.recover`, `daemon.stop` | no | no |

`turn.subscribe` and `seat.diff` carry prompts, output and source, so observer
means metadata. `seat.recover` follows a check that the host is inactive, and
that check is made on the host.

An operator is trusted with the harness: it can send input and answer its
permission requests. That is close to the access of the local user inside a
seat.

### Extra rules for operators

A remote request is stricter than a local one, because a client that lost its
connection cannot inspect the host.

- `seat.*` changes require `incarnation`.
- `seat.up` and `seat.wake` refuse `cred`. Credential bindings are chosen on the
  host.
- `turn.start` requires `incarnation` and `idempotency_key`, and refuses
  `auto_wake`, which cannot be combined with a pinned incarnation. Wake first.
- `turn.reply` requires `expect_seq`.

## What a reply may carry

Local replies include rows from the venue's ledger. Remote replies are built
from a list of allowed fields, never by removing fields from a local reply, so a
new local field stays local until added here.

| Reply | Allowed fields |
|---|---|
| seat row | `id`, `incarnation`, `phase`, `mode`, `active_turn_id`, `requires_restart`, `idle_sec`, `denied_hosts` |
| turn summary | `turn_id`, `seat`, `incarnation`, `status`, `seq`, `reason`, `teardown`, `duration_ms`, `last_output_age_ms` |
| `venue.status` | `active_turns` and the CPU, memory and disk totals, with no per-object entries, names or paths |
| `daemon.status` | `active_turns`, `max_active_seats`, `idle_ttl`, `max_turn_ms`, `incident_coverage` |

Events, snapshots and incidents already hold metadata only and pass unchanged.
`denied_hosts` and the event field `host` are names chosen by the guest, so a
client treats them as untrusted. An error is passed on only if it is one of a
fixed list of daemon messages, and is otherwise `unavailable`, so that an
operating system error cannot name a host path.

## Revocation and limits

- The device list is read for each connection. A streaming connection checks it
  at least once a second and closes when its device is removed.
- Removing a device does not cancel turns it started.
- At most 16 remote connections, counted apart from the local 128, so remote
  clients cannot shut out local ones.
- The handshake and authentication line together have a total deadline of 10
  seconds, not one per read.
- At most 4 unauthenticated connections per source address.
- Each accepted change records the device name, method, seat and time in a
  bounded local log. Payloads are never logged.

## Threats and what remains

- Network observer or man in the middle: TLS with the pinned certificate.
- Stolen device key: everything its role allows until the device is removed. The
  key is a file, with no passphrase or hardware protection.
- Stolen server key: a client can be fooled about venue state, and its requests
  read. Its signature cannot be reused. Replace the certificate and pair again.
- A guest reaching the listener through its egress proxy: it has no device key.
  An implementation should still refuse the listener's address as an egress
  destination.
- Denial of service: the limits above bound memory and threads. A flood can
  still keep remote clients out. Bind to a private network.

## Implementation slices

Each is separately reviewable, and none starts until this contract is agreed.

1. Device list and `pomar device` commands. No listener.
2. Listener, authentication and the observer methods.
3. Client commands.
4. Operator methods and the change log.

Offline tests use loopback, a test certificate and no VM. They must cover each
refused method per role, a signature replayed on a second connection, early data,
removal during a stream, and that no reply holds a field outside its list.

## Open questions

1. Are two roles enough, or must `turn.reply`, which answers permission requests,
   be its own grant?
2. Should an observer see seat names and incidents for the whole venue, as local
   MCP clients do today?
3. Should operator be refused on a venue that is not `--rpc-only`?
4. Should lifecycle events name the device that caused them? That changes
   `pomar.events/v1`.
