# Pomar Slice 19 cutover review

The Slice 18 audit staged 483 deletions on the pinned base. Slice 19 restores NOTICE, THIRD-PARTY.md, SWIFTPM-LICENSES.tsv, DEPS.md, AGENTS.md, CONTRIBUTING.md, CHANGELOG.md, Makefile and .githooks/pre-push. Recompute the staged diff. Verify each path is present and the hook has Git mode 100755. Review every other deletion before any cutover.

Use the ad2edfbb25f0cf220573c33149d04e0fc18c2552 dispatch inventory in ARCHITECT.md as the baseline. The local review checkout lacks this commit and origin/main. This map records intended workflow replacements and explicit retirements. Legacy flag, transport, output, exit-code and on-disk compatibility are retired unless explicitly preserved below. Never reuse a legacy root. No migration, merge or service shutdown is authorized by this document.

| Legacy commands | Slice 19 decision and caller action | Acceptance evidence to collect |
|---|---|---|
| manager, server prepare/kernel/start | Retire daemon, server socket and manager API. Use private POMAR_VENUE, venue init, per-attempt and per-seat owners. Stage trusted kernels separately. MCP runs over owner-local stdio. | Gate layout and MCP. Test owner loss, restart and uncertain stop. A venue limits its own jobs. Retain external coordination across venues. |
| venue init/status/classify, volume create/rm, status, attempt capacity, doctor, health | Keep local commands. Pass -root DIR or export POMAR_VENUE. Use JSON. venue status exits 3 on unaccounted entries. Inspect healthy separately. | check-owner.sh and check-host-layout.sh. Validate free-space floor, permissions and private disk accounting. |
| attempt drain/reconcile/vm-orphans/caches/evict | Retire legacy manager operations. Pause new launches externally, inspect jobs and individual attempts, preserve uncertain reservations. No automatic orphan cleanup. | Require an operator recovery exercise before removing a service that relies on these operations. |
| image check/load, base build | Keep pinned local OCI layouts. Use help for layout, digest, files, image and size flags. | check-owner.sh and check-apfs.sh. Reject wrong digests and observe independent guest writes. |
| mirror sync/resolve, registry pull workflows | Retire registry service and pull path. Supply reviewed OCI layouts via image load. | Verify offline import on the target Mac. |
| seats, seat profile/up/status/attach/stop | Keep retained workflow. Create with seat profile NAME --config FILE --create-workspace. Attach with -view for read-only. Use incarnation fences. The disposable -actor rust-seat interface is separate. | check-retained.sh and headless gate. Verify retained disk and stopped resources. |
| actor-switch and -status | Replace with seat switch NAME --config FILE and seat status NAME. Same-vendor changes use seat rotate-cred. MCP seat_switch and seat_rotate_cred restart the VM. | Demonstrate unchanged checkout, new incarnation and credential separation. No promise of restoring a stopped PTY or vendor context. |
| session serve/new/input/logs | Retire native PTY daemon and raw logs. Create a seat and run seat up. Use session send or paste with reviewed epoch and sequence. Use scrollback for bounded active output. | Require stale-input refusal. Keep sensitive terminal contents private. |
| session ls/show/screen/scrollback/health/send/paste/stop/attach | Keep guest-owned session commands. Use --incarnation for a particular run, --expect-epoch and --expect-seq for reviewed input. MCP exposes session_state and session_send. | Inspect help -json, PTY attach, exclusive controller and reconnect. |
| run, jobs, wait, logs | Keep aliases for attempt start/list/wait/log. Supply --config FILE -- PROGRAM ARG... to run. Start returns an ID. Wait emits JSON and returns nonzero for a non-passing result. Logs contain bounded events. | CI gate including cancellation, exit 7, admission denial and output refusal. |
| attempt get/progress/stop/rm/pins/artifact-set/output/result/signing-key, result verify | Keep local operations. Verify canonical receipt against independently pinned --key FILE and optionally --artifacts DIR. Check phase, exact inputs and job ID separately. MCP ci_run/ci_wait/ci_result surface jobs. | Verify signatures offline after removal and reject changed bytes. Keep venue signing material private. |
| install, upgrade stage/check/apply/rollback | Retire self-updater. Distribute the reviewed Developer ID ZIP from package-macos.sh. Pomar.app and any DMG are built and distributed separately. Review generated Homebrew formula and pinned ZIP digest before publishing. Roll back by selecting a separately retained signed kit. | Independently verify signatures, notarization, entitlements, manifest and rollback. A generated formula alone is not a published tap. |
| smoke fetch-kernel/boot/boundaries | Retire CLI smoke suite. Supply pinned inputs and run stock qualification plus a disposable boot. | Inspect build, five gate exits, summary and individual records. |
| help, --help, -h, help topics and JSON aliases, version, --version | Keep help, --help, help -json, version and --version. Retire -h, legacy topics and other JSON aliases. Use kit manifests for provenance. | Check slice19, discovery JSON and MCP tools/list. |

## Branch decision

Run tools/stage-branch.sh from the complete source tree only. Its dry run requires the exact pinned origin/main. Stop on drift. Stage only in a new sibling review worktree and inspect all additions and deletions, especially workflows, notices and distribution tooling. Do not replace running installations. Restore required repository governance files before a merge. Keep outstanding consumers on their frozen baseline until their migration tests pass.

The included LICENSE remains MIT. An open-core business model is a proposal. No new proprietary boundary or license change is introduced. Review third-party notices, bundled assets and any future commercial components independently before distribution.

## Uncertain recovery gate

Run `python3 -B tools/check-mcp.py "$KIT/pomar"` with a validated private
`POMAR_TEST_TMP_ROOT`. This includes `tools/check-recovery.py` with disposable
ledger fixtures. Set `POMAR_TEST_OTHER_VOLUME` to a writable test directory
on another device to exercise the volume refusal where /dev/shm is unavailable.
Before migration, resolve `venue path too long for Unix domain sockets` by
choosing a shorter canonical venue. Resolve `seed and venue must share an APFS volume`
by staging the approved CI seed with the venue or disposable scratch.

For each uncertain record, pause scheduling, inspect `pomar seat status NAME`
or `pomar attempt get ID`, retain classified diagnostics and verify host
inactivity independently. Use `pomar seat recover NAME --incarnation INC`
or `pomar attempt recover ID` only for that record. Preserve the per-object
`recovered.json`, verify released reservations with `pomar status` and review
the unclean retained disk or unsigned CI error before retrying work.
If recovery refuses, keep capacity reserved. Never delete a lock, ledger
row or VM directory by hand to clear a queue.
