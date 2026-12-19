# Session attach with an expected session ID

`session/attach-identity.json` states what the session service does with
`POST /v1/sessions/NAME/attach?...&session=ID`. The ID is the session the
caller read earlier. A name can be stopped and taken by another session in
between, so the service compares the ID in the same step as it finds the name,
and refuses a mismatch before anything is attached.

- `capabilities`: `GET /v1/capabilities` answers `want.status` with `want.body`.
  A client that names an ID asks this first, on the same connection, and treats
  a service without the answer as unable to enforce it.
- `groups`: each starts a service and creates the sessions its `setup` names.
  `one`: a running session; `{current}` is its ID. `replaced`: a session that
  was stopped, then a newer one under the same name; `{earlier}` is the first
  one's ID and `{current}` the newer's.
- `cases`: the attach request for session name `path`, with the raw `query`
  (`{current}` and `{earlier}` replaced). `want.status` is the answer, and
  `want.kind` the closed error code when it is a refusal:

| status | kind | meaning |
|---|---|---|
| 400 | `usage` | `session` is given more than once, or isn't 32 lower-case hex digits (an empty one included). Refused before any session is looked up |
| 404 | `not_found` | no session holds the name |
| 409 | `stale` | the name's session has another ID |
| 101 | | attached: the stream upgrades |

Every refusal leaves the session as it was: no viewer, no controller, the same
control epoch. A request with no `session` is a plain attach. Cases that
attach (101) come last in their group; the check after a refusal reads the
session, which an attached viewer would change. That read shows the final state, not that nothing happened in between.

## The client: `session/attach-client.json`

What an attach client does when it names the session ID it expects. A service that predates the check would ignore the ID and attach anyway, so the client asks first whether the service enforces it (`GET /v1/capabilities`) and sends the attach (`POST /v1/sessions/NAME/attach`) on the SAME connection: the service that said yes is the one that handles the attach.

Each case scripts the service: `capabilities` is `yes`, `no` (it answers that it can't), `garbled` (an answer that isn't JSON), `closes` (it ends the connection after answering), `absent` (it has no such route) or `slow_yes` (it answers yes after three quarters of the bound) or `stalled` (it never answers); `attach` is `upgrade`, `slow_upgrade` (it upgrades after three quarters of the bound), `upgrade_then_late` (it sends `late` three bounds after the upgrade), `stale` (the refusal of the server cases) or `stalled`. `want`:

- `result`: `attached`, `stale` and `unsupported` (the closed kinds of the server cases), or `unreachable` for any other failure: a capability question that is never answered, or whose answer can't be read, is `unreachable`. An answer that is received and is not a clear yes (a missing route, `no`, garbled, or a connection ended after it) is `unsupported`, and no attach is sent.
- `capability_requests`, `attach_requests` and `connections`: exactly what the service saw. With no expected ID the client asks nothing and is a plain attach.
- `attach_query`: the query sent, parameters in alphabetical order (`session`, `take`, `view`).
- `reads_after_the_bound`: the bytes the attached stream still delivers after the handshake's bound has passed.

The handshake, both answers together, shares ONE bound of `bound_ms`, counted from the start: two slow answers that fit separately but not together fail. The attached stream is not bounded. A refused fence (an empty `-session` given to the command) is a usage error before any connection, in the command's contract.
