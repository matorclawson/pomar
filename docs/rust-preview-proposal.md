# Rust preview compatibility proposal

Pomar's public interfaces include the manager control socket, the `pomar` CLI,
the session service and the signed result format. Existing callers use those
interfaces to submit jobs, recover from lost replies and verify results. The
Rust preview proposes a per-venue owner and a guest-owned session. Its local
CLI and receipts need distinct entry points and an explicit compatibility
decision before implementation lands.

## Proposed interface

Keep the Rust CLI behind an explicitly named preview binary during development.
Require explicit, fresh storage for the preview. The preview must reject an
existing manager or session root before writing any state. Give callers a
versioned discovery surface for the preview CLI, session and receipt formats.
Use synthetic fixtures for public contract tests. Build the guest executable
from pinned source and locked dependencies with a reviewed provenance record.

| Existing caller contract | Evidence needed before any replacement |
| --- | --- |
| Manager socket and job admission | Exercise concurrent admission and accounting across the proposed owners, including owner loss and recovery of an uncertain start under the original job ID. |
| CLI arguments, structured output and job exit codes | Compare current and proposed discovery, admission, wait, status and logs through the CLI. Include timeout, cancellation, guest exit and infrastructure failure. |
| Signed results and artifacts | Verify each format offline using an independently supplied public key. Cover changed inputs, receipt bytes and artifact bytes. |
| Retained sessions and actor switching | Preserve the checkout through a fenced change of incarnation. Check stale input refusal, interruption and credential separation. Bound output and expose the disposition of an uncertain operation. |
| RPC-only venues | Exercise both CLI and SDK entry points. Check a closed connection, partial reads and writes, a full queue, a late response and an additional client. A timeout must leave the operation's outcome explicit. |
| Installation and upgrade | Require an explicit operator decision on package identity, service upgrade, rollback and the retirement schedule for any existing command. |

## Review order

1. Agree on the preview interface, custody rules and compatibility scope.
2. Land portable contracts in independently testable changes. Reuse existing
   fixtures after reconciling their accepted behavior and overlaps.
3. Add the opt-in preview CLI and build gate. Keep native host, guest lifecycle
   and RPC changes in separately reviewed changes in dependency order.
4. Qualify the committed revision on Apple silicon with `make verify` and
   dedicated preview checks. Require locked Rust tests, formatting and Clippy
   with warnings denied for every supported target. Exercise native owner
   restart, cancellation, retained sessions and result verification with
   disposable inputs and separately recorded evidence.

Only a separately reviewed cutover can change the default `pomar` executable,
existing storage or the supported public interfaces.
