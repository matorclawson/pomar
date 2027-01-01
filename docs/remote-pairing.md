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

There is no network pairing request. Every value travels out of band, over a
channel the user trusts not to alter it.

1. On the client, `pomar remote key` creates the device key if absent, mode 0600,
   and prints the 32-byte public key in hex.
2. On the daemon host:
   `pomar device add laptop --role observer --public-key HEX`.
   It prints the certificate fingerprint and the venue ID.
3. On the client:
   `pomar remote add home 192.0.2.10:7443 --fingerprint HEX --venue-id v-0123456789abcdef`.

The saved remote holds the address, fingerprint and venue ID. All are required:
the client never learns a venue ID from a connection. `pomar serve` refuses
`--remote` on a venue that has no ID.

`pomar device list` and `pomar device remove NAME` complete the set. These are
local commands. Devices are stored in `.control/devices.json` in the venue, mode
0600, at most 16 entries, with unique names and keys. Each entry also has a
random enrollment identifier, new on every `device add` and never reused. An
entry's key and role never change: that takes a removal and a new enrollment.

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
4. The client compares `venue` with the ID in its saved remote. If they differ,
   it closes the connection and sends nothing more.
5. The client sends the request line, `{"method":…,"params":…}`. Replies follow
   in the local socket's framing, with the field limits below.

The certificate does not identify a venue: two venues may use the same one and
enroll the same device. The comparison keeps a request from reaching another
venue after an address is reassigned.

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
means metadata, and no text the guest chooses (see below). `seat.recover` follows a check that the host is inactive, and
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
| seat row | `id`, `incarnation`, `phase`, `mode`, `active_turn_id`, `requires_restart`, `idle_sec`; operator also `denied_hosts` |
| turn summary | `turn_id`, `seat`, `incarnation`, `status`, `seq`, `reason`, `teardown`, `duration_ms`, `last_output_age_ms` |
| `venue.status` | `active_turns`, `cpu_slots`, `memory_bytes`, `disk_free_bytes`, `disk_promised_bytes`, `physical_disk_bytes`, `logical_disk_bytes`, `headroom_bytes`, and `cpus`, `memory`, `disk` under `reserved` and `available` |
| `daemon.status` | `active_turns`, `max_active_seats`, `idle_ttl`, `max_turn_ms`, `incident_coverage` |

Events, snapshots and incidents are built from lists too:

| Reply | Allowed fields |
|---|---|
| event | `schema`, `venue`, `generation`, `seq`, `at_ms`, `event`, `seat`, `incarnation`, `turn_id`; also `frame` on `harness.prompt_*` and `unknown` on `harness.prompt_closed`; operator also `host` on `egress.refused` |
| snapshot | `schema`, `venue`, `generation`, `seq`, `seats`, `turns` |
| snapshot seat | `seat`, `incarnation`, `phase`, `busy`, `harness`, `requires_restart`, `idle_sec` |
| snapshot turn | `turn_id`, `seat`, `incarnation`, `last_output_age_ms`, `prompts` |
| snapshot prompt | `frame`, `writing` |
| `turn.incident` | `schema`, `venue`, `seat`, `incarnation`, `turn`, `cursor`, `events` |
| incident event | `seq`, `at_ms`, `kind`; also `frame` when `kind` is `frame` |
| `turn.incidents` | `incidents`, `coverage`, `next` |
| incident row | `turn`, `seat`, `incarnation` |

Each method answers with one of these shapes. A field a local reply does not
have is left out, not filled in.

| Method | Reply |
|---|---|
| `daemon.status` | one `daemon.status` object |
| `venue.status` | one `venue.status` object |
| `seat.status`, `seat.up`, `seat.wake`, `seat.park`, `seat.hibernate`, `seat.stop` | one seat row |
| `seat.list` | one array of seat rows |
| `turn.start`, `turn.status`, `turn.wait`, `turn.cancel` | one turn summary |
| `turn.list` | one array of turn summaries |
| `turn.reply` | one object: `turn_id`, `seq` |
| `events.snapshot` | one snapshot |
| `events.subscribe` | a stream of events, with no final record |
| `turn.incident` | one `turn.incident` object |
| `turn.incidents` | one `turn.incidents` object |
| `seat.diff`, operator only | one object: `patch_hex`, the patch in hex |
| `turn.subscribe`, operator only | a stream of the records below |

| `turn.subscribe` record | Allowed fields |
|---|---|
| delta, any number | `event` (`turn.delta`), `turn_id`, `seq`, `direction` (`in` or `out`), `data` |
| terminal | a turn summary and `event`: `turn.` followed by its `status` |
| consumed | `event` (`turn.consumed`), `turn_id`, `seq` |

A successful `turn.subscribe` ends with one terminal record, or with one
consumed record instead if the next `seq` the stream would send (`from_seq`, or
one past the last delta sent) is past the turn's last `seq`. The daemon then
closes. A stream may instead end with an error line. A close without any of
these says nothing about the turn: resume from the last `seq` plus one.

`data` is one harness frame and `patch_hex` is workspace source. Both are passed
whole, without filtering inside them, and only to an operator.

`denied_hosts` and the event field `host` are names chosen by the guest. An agent
can put prompt text, source or a credential into a DNS label, so an observer gets
neither: it receives `egress.refused` without `host`. An operator gets both and
treats them as untrusted. A field not listed is withheld. This keeps content out
of observer replies; it does not stop a guest from signalling through timing or
counts.

An error is passed on only if it is one of a
fixed list of daemon messages, and is otherwise `unavailable`, so that an
operating system error cannot name a host path.

## Revocation

- A connection is bound, at authentication, to one enrollment identifier and its
  role. It never takes the role of another entry.
- Before it acts on a request, and before each reply line, the daemon checks that
  the identifier is still enrolled. An idle stream checks at least once a second.
  Removing a device and adding the same name and key again therefore closes its
  old connections.
- Removing a device does not cancel turns it started.

## Limits

Remote connections are counted apart from the local 128, so remote clients cannot
shut out local ones.

| Bound | Value |
|---|---|
| connections not yet authenticated | 16, at most 4 per source address |
| handshake and authentication line, total | 10 seconds |
| authentication line | 512 bytes |
| authenticated connections | 16, at most 4 per enrollment |
| request line, observer | 4 KiB |
| request line, operator | the local bound, 1 MiB plus 4 KiB |
| whole request line, total | 30 seconds |
| each reply line, except `seat.diff` | 512 KiB, written within 30 seconds in total |
| `seat.diff` reply | 16 MiB plus 64 bytes (an 8 MiB patch in hex), written within 120 seconds, one at a time per daemon |
| life of a connection | 1 hour |

- The two pools are separate, so unauthenticated connections never take an
  authenticated slot or close an established stream.
- Deadlines are totals. A peer that reads or writes a byte at a time does not
  extend them.
- The daemon holds at most one request and one reply line per connection and
  queues nothing for a slow reader: it reads the next line from the journal or
  event history only after the last one is written. A reader that falls behind is
  closed, or gets `event history expired`.
- A closed stream is resumed with `from_seq` or `since`.
- `daemon stop` closes remote connections.
- Each accepted change records the device name, enrollment identifier, method,
  seat and time in a bounded local log. Payloads are never logged.

## Threats and what remains

- Network observer or man in the middle: TLS with the pinned certificate.
- Stolen device key: everything its role allows until the device is removed. The
  key is a file, with no passphrase or hardware protection.
- Stolen server key: a client can be fooled about venue state, and its requests
  read. Its signature cannot be reused. Replace the certificate and pair again.
- A guest reaching the listener through its egress proxy: it has no device key.
  An implementation should still refuse the listener's address as an egress
  destination.
- Denial of service: the limits above bound memory and threads. Slow handshakes
  from four or more addresses can fill the unauthenticated pool and keep new
  connections out, paired or not. Established streams and local clients are
  unaffected. Bind to a private network.

## Implementation slices

Each is separately reviewable, and none starts until this contract is agreed.

1. Device list and `pomar device` commands. No listener.
2. Listener, authentication and the observer methods.
3. Client commands.
4. Operator methods and the change log.

Offline tests use loopback, a test certificate and no VM. They must cover each
refused method per role, a signature replayed on a second connection, early data,
removal and re-enrollment during a stream, each limit, and that no reply holds a
field outside its list for that role. For each reply shape, including every
`turn.subscribe` record and `seat.diff`, an authorized client must receive the
listed fields when the local reply has them, while an added local field is
withheld. A server with the pinned certificate and a different venue ID must
receive no request line.

## Open questions

1. Are two roles enough, or must `turn.reply`, which answers permission requests,
   be its own grant?
2. Should an observer see seat names and incidents for the whole venue, as local
   MCP clients do today?
3. Should operator be refused on a venue that is not `--rpc-only`?
4. Should lifecycle events name the device that caused them? That changes
   `pomar.events/v1`.
