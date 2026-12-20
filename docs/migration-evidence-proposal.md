# Consumer migration evidence proposal

Slice 19 changes the interfaces and custody model used by existing Pomar
callers. The proposed migration review starts from the legacy baseline
`ad2edfbb25f0cf220573c33149d04e0fc18c2552` and Slice 19 merge
`a4659fba5ceafefb2c962292954dc239ab6ec12f`. `CUTOVER.md` maps intended
replacements and retirements. A merged source tree or passing general gate does
not establish that a particular consumer has migrated successfully.

Keep each existing consumer on its accepted baseline until its owner reviews
its migration evidence. Use a new private venue and reviewed inputs for the new
kit. Preserve the old service and retained data for an owner-approved rollback.
The proposal does not authorize migration, service shutdown or reuse of a
legacy root.

## Evidence for each consumer

Record the consumer and owner, legacy and candidate commits and kit digests,
its entry points, required behavior, test commands and outcomes, and the
owner's disposition. Record unresolved differences and the location and digest
of sanitized evidence. Use synthetic data and keep keys and private output out
of the record. Review the following areas wherever the consumer uses them.

| Boundary | Evidence to collect |
| --- | --- |
| Discovery and invocation | Compare the commands, flags, JSON fields and exit handling the consumer actually uses with `help -json` and the Slice 19 usage. Exercise successful and rejected inputs. |
| Admission and recovery | Exercise concurrent admission, owner loss, cancellation and an uncertain start or stop. Preserve the original attempt identity and determine how the caller reconciles uncertainty. |
| Receipts and outputs | Verify the signed result offline with an independently supplied key. Compare the attempt, command, pinned inputs and outcome. Reject modified receipt and output bytes. |
| Retained seats and sessions | Demonstrate retained workspace, incarnation fencing, stale input refusal, controller handoff and bounded output using the consumer's actual entry points. Record any retired logs or adapter behavior the consumer needs. |
| RPC and SDK | Where used, exercise the CLI and SDK, partial or closed connections, queue limits and late responses. Confirm the caller handles an unknown write outcome without automatically repeating it. |
| Storage and operations | Confirm a fresh venue, capacity and retention behavior, recovery ownership and the operational replacements for retired manager actions. Test rollback with an independently retained kit and the consumer's existing data. |

For every difference, identify whether the consumer changes, a compatibility
layer is proposed, or an owner accepts a retirement. Attach evidence to the
specific consumer and candidate commit. A general test receipt supports the
review but does not replace the consumer's own disposition.

## Review and qualification

Review the migration mapping with the consumer and maintainers before
implementation changes. Qualify any candidate on the committed tree with the
repository gate, then run the applicable consumer exercises on an authorized
disposable venue. Re-run affected evidence when the candidate or consumer
changes. Record the approved migration and rollback plan before changing a
running installation. See `CUTOVER.md` and `docs/integrations.md` for the
current intended interfaces and qualification examples.
