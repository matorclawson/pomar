# Proposal: fence session attach by identity

Status: proposed for maintainer review. This document changes no interface or
runtime behavior. Agreement on the contract and compatibility plan precedes
implementation.

## Problem and scope

A caller can read a session's ID, then attach by name after that name has been
reused. The current attach selects by name and has no expected-ID check. A
caller that requires the earlier session cannot rely on a prior read to fence
the later attach. This proposal adds an optional identity fence; it does not
change the existing unfenced attach or add an epoch fence.

## Proposed interface

- `pomar session attach -session ID NAME` asks for the session previously read
  by the caller. An explicitly empty ID is a usage error and attaches nothing.
  Without the flag, attach retains its current behavior.
- A fenced client sends one `session` query value, a 32-character lower-case
  hexadecimal session ID. The service validates it before looking up the name;
  empty, malformed or repeated values receive a usage refusal. An absent name
  receives not-found. A different current ID receives stale. A refusal occurs
  before registering a viewer or controller or upgrading the connection.
- Name lookup and ID comparison must be atomic with respect to name replacement;
  the object selected by that check is the only object to which the request may
  attach. The implementation must also specify and test its behavior if that
  object stops between the check and registration. The fence identifies a
  session; it does not guarantee that the program is still running.
- A capability response advertises enforcement. A client requiring a fence
  must receive an affirmative response and issue its attach over the same
  connection. Missing, ambiguous or unsupported capability responses never
  fall back to an unfenced attach. Socket custody and peer checks remain in
  force. A capability is not an authorization grant.
- Bound the complete capability-and-upgrade handshake with one 30-second
  deadline, including stalled peers and partial responses. Clear the deadline
  after successful upgrade so it does not terminate the terminal stream. The
  error mapping and the treatment of a connection closing during negotiation
  need maintainer agreement and explicit tests.

## Compatibility and rollout

| Client | Service | Expected behavior |
| --- | --- | --- |
| Existing | New | Existing unfenced attach remains available with its existing semantics. |
| New, no fence | Existing or new | Existing unfenced attach behavior. |
| New, fenced | Existing | Refuse without attaching when enforcement cannot be established. |
| New, fenced | New | Attach only to the named ID or return a closed refusal. |

Deploy a service supporting the capability before relying on fenced clients.
Rolling back the service leaves unfenced clients usable, while fenced clients
must fail closed. Do not reinterpret an old service's acceptance of an unknown
query as proof of enforcement. Document the mixed-version behavior and the
existing CLI exit-code mapping before release. No stored session format or
session ID generation change is proposed.

## Verification and review

A separate implementation must test current, missing, stale, malformed, empty
and repeated IDs; stop/recreate and lookup/registration races; unchanged
viewer, controller and epoch state on refusal; and plain attach compatibility.
Script old, unsupported, malformed, disconnected, slow and stalled peers;
verify that capability and upgrade use the same connection, that the two steps
share one bound, and that output remains readable after the bound once upgraded.
Test CLI usage and exit codes, mixed-version rollout and rollback, and relevant
Go race tests. Run `make verify` on the exact committed implementation tree and
retain the receipt. Cross-language fixtures can be adopted only after their
semantics agree with the approved contract and each implementation is tested.

Maintainers should review the response schema, refusal and exit-code mapping,
30-second bound, critical-section and stopped-session semantics, and whether an
additional epoch fence belongs in a later proposal. Existing operator behavior,
credentials, result verification and service custody remain in scope for the
compatibility review. A reviewed proposal does not authorize deployment.
