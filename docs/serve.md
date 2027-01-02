# Local control and streaming turns

Use a dedicated private RPC venue. An RPC seat runs the harness in the guest.
The foreground service schedules turns and relays data on a local Unix socket.
Detached owners retain responsibility for VM boot, teardown and accounting.
The service has no TCP listener. The CLI, existing RPC tools and MCP remain
available independently.

## Start and observe

Use a short canonical path in a private directory, with an approved profile
and a new seat. Run the server in a terminal or foreground service manager.

```sh
export POMAR_VENUE="$HOME/pv"
pomar venue init --rpc-only
pomar seat profile demo --config "$PROFILE" --create-workspace
pomar serve --venue "$POMAR_VENUE" --idle-ttl 900 --max-active-seats 4 --max-turn-ms 1800000
```

In a second terminal, export the same venue. Use a matching credential binding
if required. Default control socket selection follows the venue.

```sh
export POMAR_VENUE="$HOME/pv"
pomar daemon status
pomar seat up demo --mode rpc
pomar seats
pomar venue status
pomar events --seat demo --since 0
```

Use `--socket /absolute/path.sock` or `POMAR_SOCKET` for a custom endpoint.
The parent must be canonical, owner-only 0700. Keep the full socket path under
104 bytes. The default is `$POMAR_VENUE/pomar.sock`. The server uses 0600,
checks the kernel peer UID, and holds a venue-specific exclusive lock. On
restart only a socket with matching recorded path, device and inode can be
replaced. Use one endpoint consistently, including for lifecycle commands.
A stale default socket after a crash requires restarting the service.

## Submit one turn

The input is a private file of complete newline-delimited JSON objects. Use
`--input -` or omit the flag to read stdin until EOF. Never include credentials.
The client can submit several frames together. The host adapter can also answer
a callback on the active stream using a separate control connection.

```sh
pomar turn start demo --input "$REQUESTS" --idempotency-key "$REQUEST_ID" \
    --timeout-ms 1200000 --until-field method=turn/completed
```

Record the returned `turn_id` as `TURN`. A start waits for admission and any
requested boot. Execution then continues if the submitting client goes away.
A second writer gets `ERR_SEAT_BUSY`. Retrying the same key for that seat
returns the original turn while retained, even after a daemon restart. Never
reuse a key for different input. There is no queue.

| Wire shape | Completion selector |
|---|---|
| JSON-RPC request with notifications | `--expect-id 7` or `--expect-id '"task-7"'` for a string |
| Request acknowledged before the task finishes | `--until-field method=turn/completed` |
| NDJSON text and tool events | `--until-field type=result` |

Explicit selectors are mutually exclusive. The default matches the last input
ID or, in its absence, `type=result`. ID matching distinguishes string and
numeric values. The field selector matches one top-level field. A matching
error response or error result fails the turn. The caller decides how to handle logins and tool permissions.

```sh
pomar turn list --seat demo --active
pomar turn status "$TURN"
pomar turn stream "$TURN" --from-seq 1
pomar turn wait "$TURN" --timeout-ms 1200000
```

Multiple readers can follow the same turn. Each stream replays complete
frames from the **inclusive** sequence number in order, then follows new
frames. Each delta has `direction` (`out` or `in`), `data`, `turn_id`, and
`seq`. The terminal summary closes the stream. A stream resumed past the
terminal sequence receives a `turn.consumed` protocol confirmation; the CLI hides it and exits successfully without output. A disconnect before a terminal event or confirmation is an error. The wait
command exits zero only for `completed`. A wait deadline ends the observation, leaving execution
unchanged. The execution deadline defaults to the server maximum (30 minutes,
configurable up to 24 hours) and starts after admission and boot.

## Reply to an active turn

Keep the subscriber running. For an inbound request at sequence 12, have the
trusted adapter decide whether and how to answer, then send its response
through a separate local control connection. This example returns a JSON-RPC
error to the caller. Use the response shape required by your protocol.

```sh
printf '%s\n' '{"jsonrpc":"2.0","id":"1","error":{"code":-32000,"message":"Declined"}}' |
  pomar turn reply "$TURN" --expect-seq 12 --input -
```

Equivalent daemon request

```json
{"method":"turn.reply","params":{"turn_id":"t-example","expect_seq":12,"payload":{"jsonrpc":"2.0","id":"1","error":{"code":-32000,"message":"Declined"}}}}
```

The control client sends 1–16 NDJSON objects, up to 262144 bytes per line
including newline and 1 MiB total. The daemon accepts an object or array.
Only the turn owner writes to the existing RPC socket. It checks the optional
positive sequence against the latest journal entry at batch admission. Use
this fence whenever multiple watchers can respond. Without it, repeated
requests may be delivered repeatedly. An intervening event makes an old
sequence stale. On stale sequence or a pending reply, inspect replay and
re-evaluate the outstanding callback before acting. Never blindly retry.

Success returns turn_id and the last outbound seq after the frames were
written and journaled. This does not confirm acceptance by the remote agent.
Batches are ordered but a disconnect can leave a partial batch delivered.
All subscribers see outbound deltas. Do not include secrets. Replies share
the original 8 MiB journal budget and deadline. Completion still requires
the selected inbound terminal response. A callback with a method and ID
cannot complete the turn. The server makes no approval decisions.

## Stop, recover and resume

```sh
pomar turn cancel "$TURN"
pomar seat status demo
pomar seat wake demo
pomar seat diff demo > candidate.patch
pomar seat park demo
pomar daemon stop --grace-ms 10000
```

Cancellation and execution timeout close the RPC connection and request a
graceful stop of the pinned incarnation. The daemon holds the seat busy until
the stop attempt finishes. Check the terminal record for `teardown: stopped`
or `teardown: uncertain`. The latter requires investigation. The turn duration
excludes the stop wait (up to 90 seconds). A short client wait timeout only
ends that subscription. Verify the seat and worker evidence separately. After an ambiguous disconnect,
overflow, or interrupted daemon, the affected incarnation is fenced from new
managed turns. Stop it, inspect its state, and wake a fresh incarnation.
If uncertain, use the existing audited `seat recover NAME --incarnation INC`
procedure after confirming host inactivity. Never infer teardown from a turn.

Parking and hibernating both end the VM and retain the workspace disk.
RAM, process state and in-memory conversations end. Use `--auto-wake` on
start for a stopped seat, or pin an existing incarnation with `--incarnation`.
Idle parking is disabled by default. With a positive TTL the daemon considers
running venue seats, including seats it found on restart. Idle time measures
managed activity. Use a dedicated venue, away from interactive workloads.
Running legacy RPC writers hold an incarnation lock that blocks auto-parking.
The active-seat limit includes starting and uncertain reservations. It limits
daemon admissions. The existing venue capacity policy still applies.

Daemon stop waits up to the supplied grace interval for busy operations,
then refuses if still busy. It leaves detached owners running. A daemon
restart reloads the ledger and marks interrupted turns failed. It never
resubmits their input.

A turn whose terminal frame does not say it finished is stored as `failed` with
reason `unfinished_turn`, not as completed. That covers a Codex turn that ends
interrupted or without a status, and a `session/prompt` answer whose
`stopReason` is `cancelled`, missing or unknown.

If the turn index cannot be written when a turn ends, however it ended, the
daemon publishes no ending for it and stops: waiting and streaming readers get
an error. After a restart the turn reads as whatever reached the disk, that
ending or `daemon_restart`, and the daemon starts only once that is written and
synced.

A turn carries at most one `turn/start` or `review/start`, under an id no other
request in the turn uses. Anything else is refused before it is sent, in the
input or in a reply. Once one is sent, the turn
ends only on that turn's `turn/completed` or an error answering the start,
whatever the selector. Neither the answer accepting the start nor another
request's error ends it. A refused start is `failed` with reason
`start_refused`, not `provider_error`: no turn ran. A Codex `turn/completed` ends a turn only when it names the thread and the turn
id of a `turn/start` or `review/start` sent in that turn. Another thread's or
turn's is journaled and ignored. An answer that carries an error or names a
different `reviewThreadId`, a request id used twice, or two answers that
differ bind nothing. When the request started no turn, the
completion is `unfinished_turn`. Only reason `provider_error` is the provider's own
failure.

## Refresh a seat to a landed base

A retained seat stays on the source it was created with. After its patch has
been applied and committed, move it forward while it is running and idle:

```sh
pomar seat diff demo | shasum -a 256
pomar seat refresh demo --config new-profile.json --landed PATCH_SHA256
```

The new profile differs from the bound one only in `sourceBundle` and
`sourceSHA`, and `--mode` and `--cred` are not accepted. The command refuses,
changing nothing, unless the current diff has that hash. It then stops the seat
and boots it once. Before any agent process starts, the guest checks again that
HEAD is the old source and the diff has that hash, so a late write or a commit
made in the guest stops the refresh. Only then is the checkout reset to the new
commit and the untracked files of the diff removed, as the unprivileged guest
user. Files the old checkout ignored stay, even if the new source no longer
ignores them; the check refuses a source that would overwrite one. If the check refuses, the seat returns to its previous profile. Any
other boot failure holds the request with the new profile, and `pomar seat up`
retries it, finishing a reset that was cut short. To give it up, run `pomar seat
refresh NAME --abandon` on the stopped seat; the checkout may then be partly
reset, so inspect it. A seat managed by a manifest must have its
source updated there too.

## Local wire and retention

One NDJSON request per connection, with a method and params object. For example

```json
{"method":"turn.start","params":{"seat":"demo","payload":{"id":7,"method":"ask"},"expect_id":7,"idempotency_key":"task-7"}}
{"method":"turn.subscribe","params":{"turn_id":"t-example","from_seq":1}}
{"method":"events.subscribe","params":{"seat":"demo","since":0}}
```

Use separate connections for the three examples. Methods include
`daemon.status`, `daemon.stop`, `venue.status`, `seat.list`, `seat.status`,
`seat.up`, `seat.wake`, `seat.stop`, `seat.park`, `seat.hibernate`, `seat.recover`,
`seat.diff`, `turn.start`, `turn.reply`, `turn.list`, `turn.status`, `turn.wait`, `turn.cancel`,
`turn.incident`, `turn.incidents`, `turn.subscribe`, `events.subscribe`,
`events.snapshot` and, when enabled, [`orchard.control`](#orchard-controls). Seat methods take `name`. Turn methods
use `seat` or `turn_id`. Option keys use underscores. The raw diff response
uses `patch_hex`. The CLI writes the original bytes. Errors use an `error` field.

The event cursor is **exclusive**. Zero reads the available backlog.
An event is sent only after the index holding it has been written and synced.
An operation that reports an index error may still have taken effect, and its
event may be sent after a later write succeeds.
Managed lifecycle changes emit seat.up, seat.parked, seat.stopped,
seat.recovered, seat.uncertain and turn.started, turn.completed, turn.failed, turn.cancelled
or turn.timed_out. Events carry metadata only.

The daemon also looks at every seat once a second. A machine found uncertain
while no turn or call holds the seat emits `seat.uncertain` with a null
`turn_id`, once per incarnation for each run of the daemon, so it may repeat
after a restart.

Each event has `schema` (`pomar.events/v1`), `venue`, `generation`, `seq` and
`at_ms`. `seq` orders events within one generation and is contiguous there: a
subscription with no `seat` filter that names `venue` and `generation` gets
`since`+1 next, then each number in turn, or `event history expired`. `at_ms` is wall clock, is
absent on events recorded by an earlier version, and orders nothing. To resume,
pass `venue` and `generation` with `since`: unless both match, the call answers
`event history expired`. A call with neither is accepted as before, and cannot
tell that the sequence numbers started again.

`harness.busy` follows an admitted turn. `harness.idle` follows a turn that
completed, or that the provider itself ended in failure, on a machine left
running. `harness.state_unknown` follows any other ending that leaves the
machine up, including an unfinished or refused turn, a lost connection and a
daemon restart, and claims neither. A confirmed stop is reported by `seat.stopped`
alone. `daemon.restarted` names no seat and reaches every reader. Pomar does
not see timers or scheduled work queued inside a harness, so their silence is
not reported.

`egress.refused` follows a destination that a running seat's egress proxy
refused. `host` is `name:port`, and `turn_id` is null. The guest chooses the
name, so treat it as untrusted and never allow it automatically. The daemon
looks once a second and reports each destination once per incarnation, up to
16. A stopped seat is looked at once more, so the event can follow
`seat.stopped`. It may repeat after a daemon restart. One can still be missed if
the seat stops across a restart, starts and stops between two looks, or is
started again or removed before the next look. `seat.status` has the recorded list in `denied_hosts`.

There are no heartbeat or stall events. `turn.status` on a running turn has
`last_output_age_ms`: the time since the peer last completed a frame, or since
the turn began. The reader applies its own threshold.

A request from the harness during a turn is `harness.prompt_waiting`, with
`frame`, its number in the turn's journal; the request's method and id are
never in an event. `harness.prompt_reply_written` follows a reply that was
written to the harness and journaled, which is not proof the provider accepted
it. A turn that ends with a request open emits `harness.prompt_closed`, with
`unknown` true where a reply may have been written. Each snapshot turn lists
its open `prompts` (`frame`, `writing`). At most 32 open requests are tracked
per turn; after one more, the turn reports no further reply as written, and
what is open closes with the turn. A
reply to an id that several open requests share reports none of them answered:
they close with `unknown` true.

After a cursor expires, call `events.snapshot`, then subscribe with its `seq`
as `since`, with its `venue` and `generation`. It holds `seats` (`seat`,
`incarnation`, `phase`, `busy`, `harness`, `requires_restart`, `idle_sec`) and the
running `turns` (`turn_id`, `seat`, `incarnation`, `last_output_age_ms`).
`harness` is `busy`, `idle`, `state_unknown`, or null where nothing has been
observed on that machine. No event is published between `seq` and the reading
of the rows. `busy`, `idle_sec` and `last_output_age_ms` are not tied to
`seq`: they change without events and are true when read. `busy` says a turn or a call was in
progress when the row was read, and its end may send no event, so take a new
snapshot to see it clear. While it is true the row can also show what a
following event reports: apply events by incarnation, and let the later one
stand. It answers `unavailable`
while the daemon holds state it has not written, or if events keep arriving
while it reads. Out-of-band operations need a fresh status
read.

The private .control index retains 256 lifecycle events and 128 recent turns
including active turns. Completed entries and their journal files age out on
new admissions. A key has no deduplication guarantee after eviction. Turn
journals under retained/NAME/INC/t-*.ndjson contain raw private input and
output. They use mode 0600, with an 8 MiB limit per turn. A full journal fails
the turn. Do not upload journals or stream transcripts as receipts. Input
is bounded at 1 MiB, 256 frames and 262144 bytes per line including newline.
Removing a seat removes its runtime and replay data.

## Orchard controls

`orchard.control` is one socket method through which a local client manages
retained seats and their turns. It has no CLI command. It is off unless the
daemon's environment has `POMAR_ORCHARD=1`, and it is refused unless the daemon
serves an RPC-only venue. It does not authenticate an application: any process
of the same user that can use the socket can use it.

Every request has `schema` (`pomar.orchard/v1`) and `op`. Start with `list`:

```json
{"method":"orchard.control","params":{"schema":"pomar.orchard/v1","op":"list"}}
```

A success is `{"schema","venue","generation","op","data"}` and a failure is
`{"error":"..."}`. Every other operation sends back that `venue` and
`generation`. The generation changes when the daemon restarts, and a mismatch
answers `refresh required`.

`list` answers `data.seats` and `data.turns`. A seat has `name`, `session`,
`agent`, `phase`, `incarnation`, `clean`, `recovered`, `busy`, `restart`,
`memory` and `cpus`. `restart` means the machine had an interrupted turn and
takes no new one. A turn has `turn`, `name`, `incarnation`, `status`, `seq`,
`teardown` and `readable`, which is true only while its seat still has the
incarnation the turn ran on. Listing also finishes any interrupted seat
removal. A removal that cannot be finished leaves its seat out of the list.

`create` takes `name` (lowercase, at most 32 bytes), `profile` (a seat profile
object, not a path, at most 64 KiB) and `confirm`, which repeats the profile's
`agent`. Every operation after `create` takes `name` together with `session`,
`agent`, `phase` and `incarnation` exactly as the seat listed them, including a
null `incarnation`. If any differs the answer is `stale seat`, so list again.

| `op` | Seat phase | Further parameters | `data` |
|---|---|---|---|
| `wake` | `stopped` | optional `credential` ID | seat |
| `switch` | `stopped` | `profile`, `confirm`, optional `credential` | seat |
| `park` | `running` | | seat |
| `recover` | `uncertain` | | seat |
| `diff` | `running` | | `patch_hex` |
| `start` | `running` | `payload`, `key`, optional `until` | turn |
| `frames` | any | `turn`, `offset` | `frames`, `offset`, `turn` |
| `reply` | any, turn active | `turn`, `seq`, `payload` | `seq` |
| `cancel` | any, turn active | `turn` | `requested` |
| `retire` | `stopped` | `confirm`, which repeats `name` | `removed` |

`switch` keeps the workspace and starts the seat under the new profile, which
must keep the base, source, images and capability envelope. Without
`credential` the seat is left with no credential binding.
A `diff` whose `patch_hex` would exceed 512 KiB is refused: use
`pomar seat diff`.

`start` follows [Submit one turn](#submit-one-turn). `payload` is one frame
object or an array of them, `key` is the idempotency key (1 to 128 letters,
digits, `-` or `_`, starting with a letter or digit) and `until` is a
`KEY=VALUE` selector. It does not wake a stopped seat, and the execution
deadline is the server maximum.

`turn`, `name` and `incarnation` must match the turn, or the answer is
`stale turn`. `frames` reads one page of the journal from the byte `offset`,
0 at first: at most 64 frames and 512 KiB, each with `seq` and `body`. `body`
is the inbound frame, and null for a frame sent to the harness. Pass the
returned `offset` for the next page. It is not a sequence number. A page with
no frames means nothing further is saved yet. `reply` takes 1 to 16 frames and
a `seq` fence, which is the `seq` of the latest journal entry: read `frames`
until a page is empty and pass the last `seq` seen. This is not necessarily the
`seq` of the request being answered. Name that request by its ID inside
`payload`. The fence works like `expect_seq` in
[`turn.reply`](#reply-to-an-active-turn). The answer is the sequence number
of the written reply. `reply unknown` means no confirmation
came within 10 seconds, so the reply may have been written: read the frames
before sending it again. `cancel` only requests the stop. Check the turn's
`status` and `teardown` in a later `list`.

`retire` permanently deletes the seat and its workspace. It is refused for a
seat that did not stop cleanly or has a refresh or recovery pending. If it was
interrupted, repeat it with `venue`, `generation`, `name` and `confirm`, or
list the seats.

## Offline checks

Use a validated short private TMPDIR and POMAR_TEST_TMP_ROOT. Run the Rust
CLI tests and then the filesystem-socket gate against the built CLI.

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p pomar-cli
python3 -B tools/check-serve.py "$KIT/pomar"
```

The second gate uses a synthetic seat and local RPC listener. It requires a
host that permits Unix socket creation. It never starts a VM.

## Incident history of a turn

The daemon method `turn.incident` returns a read-only `pomar.incident/v2`
snapshot built from the persisted turn record. Its parameters are exactly
`schema`, `venue`, `seat`, `incarnation` and `turn`, and all must match:

```json
{"method":"turn.incident","params":{"schema":"pomar.incident/v2","venue":"v-0123456789abcdef","seat":"demo","incarnation":"i-example","turn":"t-example"}}
```

From the command line, every part of the scope is given explicitly. An
unavailable incident exits nonzero.

```sh
pomar turn incident t-example --venue-id v-0123456789abcdef --seat demo --incarnation i-example
```

`turn.incidents` lists the turns whose incidents are retained, including those
no longer in `turn.list`. Its parameters are `schema`, `venue`, `limit` (1 to
256) and, after the first page, `after`:

```json
{"method":"turn.incidents","params":{"schema":"pomar.incident/v2","venue":"v-0123456789abcdef","limit":100}}
```

The answer holds `incidents`, oldest first, each with the `turn`, `seat` and
`incarnation` that `turn.incident` takes; `coverage`, `complete` or
`incomplete` as in `daemon.status`; and `next` when more remain. Send `next`
back as `after` and treat it as opaque; it is at most 128 bytes. A reply line
is at most 128 KiB. Pages do not repeat a turn, and turns that end while paging
appear on later pages. A record can expire or be dropped between calls: if the
`after` record is gone the answer is `{"error":"unavailable"}`, so start again
from the first page. Pages are not a snapshot: records not yet listed can also
expire, or be dropped to make room while the `after` record stays, and the next
page then succeeds without them. Read `coverage` on every page: `incomplete`
means a record retention should still hold may be missing.

From the command line, `--limit` defaults to 100. The MCP tool
`pomar_turn_incidents` takes `venue_id` and optionally `limit` and `after`.

The list is not limited to one seat: it names the turn, seat and incarnation of
every retained record in the venue, and `pomar mcp` offers the tool in RPC-only
venues too. `venue_id` says which venue is meant and authorizes nothing, so give
MCP access only to a client that may learn those names for every seat.

```sh
pomar turn incidents --venue-id v-0123456789abcdef
```

The MCP tool `pomar_turn_incident` takes `turn`, `venue_id`, `seat` and
`incarnation` and reads the same daemon through `POMAR_VENUE`.

This first version reports the start, a terminal outcome when the provider
(`completed`, `failed`) or the engine (`cancelled`, `timed_out`) established one.
A cancel that arrives after the provider
finished stops the seat but does not replace the provider's outcome, here or in
`turn status`. The provider's word is a bound Codex `turn/completed`, the answer to an ACP
`session/prompt`, or Claude's `result` for a single user message; another reply
the selector matches is not. It also reports
and `unconfirmed` for a stop the daemon could not confirm, or for a machine
found uncertain while the turn that lost its connection still held the seat.
That says the two coincided, not that one caused the other; such a turn takes up
to five seconds more to finish. A machine found uncertain
only after that is not added to the turn's incident, and coverage does not say
so; the daemon's once-a-second look still emits `seat.uncertain` for it. The
daemon looks
at the machine about every 100 ms. If another command holds the venue so that
no look succeeds, or every look fails for one second or more up to the end,
nothing is recorded for it and `incident_coverage` becomes `incomplete` and
stays so. That second is counted from the first failed look, so a hold of about
a second at the very end can go uncounted. A machine that dies in an uncounted
hold can go unreported, like one that dies just after the five seconds. Saved inbound frames are compacted to
the newest, under its own frame number, and are read when the turn ends. A
running turn, or one a daemon restart interrupted, is `unavailable`. A `clean` stop is reported when a turn's own teardown asked for the stop and the
host's receipt names that request, which needs a host built from this source. It
reports no `dirty` stop, because nothing shows that a failed stop was the turn's
doing, and no times. The answer is `unavailable` for a venue without an identifier, for turns
recorded by an older daemon, when the provider's ending was seen but could not
be saved, and once its record is no longer retained.

Records of ended turns are retained apart from the turn history: at most 1024
of them and 1 MiB, for 30 days. The oldest goes first. A record with an
`unconfirmed` stop is never removed, by count, size or age; if such records
leave no room for another, `turn.start` answers `incident retention limit`.
When count or size removes a record before its 30 days, `daemon.status` reports
`incident_coverage` as `incomplete` until that record would have expired.
A turn that a daemon restart interrupts has no record, and how its stop went is
unknown: coverage then stays `incomplete`, and nothing clears it yet.
A control index written before these records existed does not say when its
turns ended. Only its `unconfirmed` stops are carried over, and coverage reads
`incomplete` for the first 30 days. If its turn history was full, it may have
dropped an unconfirmed stop: coverage then stays `incomplete`, and nothing clears
it yet.

A seat name and session may hold unconfirmed stops for at most four
incarnations. With four, `turn.start` and `seat wake` answer
`ERR_SEAT_UNRESOLVED_LIMIT`. An incarnation stops counting once the daemon reads
its seat as stopped, after `seat recover` or a stop confirmed later; its record
still reads `unconfirmed`. The daemon reads the current incarnation only, so a
seat stopped and booted again outside it, between two of its looks or while it
is down, leaves the earlier one counted. A replacement seat has a new session
and starts from zero. Records from before sessions were stored count against
every session of their seat name.
