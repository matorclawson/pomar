# Slice 19 architect acceptance

Base archive SHA-256 is 4e56d36c27d773f9928959f7f25b807a2cc620da039aec9d75f4a096612cec32. The supplied Slice 18 receipt and squad audit passed 35 and 34 checksum checks. Both Kenn A and squad CI signatures verify under the included keys. These keys still require independent enrollment. The 146 Rust and 112 Swift passes belong to Slice 18.

1. Verify SHA256SUMS on a clean extraction. Run make check. Inspect the 54 registry checksums, 11 local crates and 29 Swift revisions. Run make upstream with a full cache after the native build. Reconcile license declarations and collect upstream texts before external distribution.
2. Follow README.md for the locked native build and five gates under the existing host lock. Repeat docs/squad.md. Require the unchanged guest hash 9b9e92a4b187114e0e85fa5259ad00eac8c5ed3f553abf48c2f68e7e4ff538a7. Do not transfer previous test counts to this candidate.
3. Review the nine recovered paths in CUTOVER.md against the pinned main revision. Check both stage-branch modes on an isolated clone. Confirm no unauthorized changes to the source branch. The local-only bundle is separate archival material and requires commit 08d703c220b3246c5934262f5a905db5d777c960.
4. Local evidence covers offline checks and simulations. This Linux workspace lacks Cargo, Swift, Apple VZ, the full upstream caches and the pinned Git base. No native qualification or cutover was performed here.

## Continuing release checks

1. Compare gate_parent.py, owner.rs and RustTrial.swift. Accept only a canonical same-owner 0755 or 0700 shared tmp ancestor, private managed descendants, and a safe zeo ancestor. Confirm the Python preflight before building. Exercise marker, alias, socket length, ownership and traversal failures. Never chmod the shared ancestor.
2. The reported base and kernel matched their recorded hashes. This does not approve the store or the new profile. The old profiles reference incorrect inputs. Use the reviewed three-entry seed, approved image and init pins, and either a newly approved offline fixture or a staged, digest-pinned complete branch bundle. Never import the old profiles unchanged.
3. Audit distribution and contracts in help -json. Inspect each signing mode on macOS. Require a valid Developer ID team, virtualization entitlement and a matching immutable guest pin. Recheck the app's nested kit and generated formula against the final ZIP. A Linux mock tests control flow only. No Apple signatures, notarization, upload, live provider run or distribution publication occurred here.
4. Run the same approved kit and profile through tools/qualify-eng-uk.sh under the stock dt lock. Keep private logs local. Return only sanitized gate exits, hashes, native test counts, VM stop and worker results. Reject unresolved stops.
5. Compare status and MCP byte counters with the actual files on APFS. Track cold launch and resume independently. Hibernation and sub-200 ms performance remain unimplemented targets.

## Apple release and lifecycle contracts

Run `pomar help -json` for the slice19 distribution contract and lifecycle flags. The contract advertises packaging capabilities. Inspect release.json for actual signing_mode, team_id, notarized, app, dmg, the kit manifest hash and distribution file hashes. Only a successfully completed packaging command writes release.json. Pin that record independently before trusting its hashes.

The default build remains an ad-hoc signed local kit. Run the following from a verified source tree with a fresh absolute output path. The packaging command works on copies, preserves the guest pin and writes a versioned kit directory, SHA256SUMS, trial.sha256, kit.json and a ZIP. The unsigned mode strips ad-hoc signatures for inspection only. It does not produce a virtualization-capable host.

```sh
bash tools/package-macos.sh "$KIT" "$ROOT/local-release" local
```

For a certificate release, use a configured Developer ID Application identity in the macOS keychain. Use CODESIGN_TEAM_ID to pin the expected team. Set POMAR_RELEASE_URL to the HTTPS directory that will contain the generated ZIP if requesting a formula. No signing keys or Apple passwords belong in Pomar. The following builds an app, disk image and Homebrew formula locally. It does not upload or publish them.

```sh
export CODESIGN_IDENTITY CODESIGN_TEAM_ID POMAR_RELEASE_URL
bash tools/package-macos.sh "$KIT" "$ROOT/signed-release" developer-id --dmg --homebrew
```

The signing script checks the identifier, certificate authority, hardened runtime, timestamp, team, strict verification and the host's Boolean com.apple.security.virtualization entitlement. The app is a SwiftUI status viewer that invokes the packaged CLI on an operator-selected venue. It can copy the CLI path. It has no VM management privileges of its own. The Homebrew formula installs the same signed kit under libexec and links the CLI. Test it against the final archive URL before publishing. Neither a tap nor an installer is published automatically.

Only with explicit distribution approval, set NOTARY_PROFILE to an existing notarytool keychain profile and add `--notarize` to the developer-id invocation, using another empty output location. This submits the ZIP and any requested app and DMG to Apple. Every submission must return Accepted. The script staples and validates the app and DMG when present. The standalone ZIP has no stapled ticket. Keep failed output private. Rebuild from the reviewed inputs rather than shipping partial results. Verify Gatekeeper on a clean Mac before promotion. See [Apple's notarization guide](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution).

The venue and MCP venue_status fields physical_disk_bytes, logical_disk_bytes and headroom_bytes cover retained seats and CI. The logical value tracks pinned image lengths, including the source size for completed attempts. Physical measures reported file allocation and headroom is the outstanding growth reserve. APFS may report shared blocks on multiple files.

The snapshot contract is reserved. A live detached session runs in its VM. Stop ends the VM and preserves the retained workspace. No save, restore or prewarming implementation is enabled. Future VZVirtualMachine pause, saveMachineStateToURL and restoreMachineStateFromURL support must bind snapshots to the guest, kernel, hardware configuration, workspace generation and actor identity. Guest memory may contain credentials. Never save a bound credential VM or distribute an authenticated snapshot. Only a clean pre-authentication base is eligible for future prewarming. Cold launch and restore have separate targets below 200 ms, measured from request acceptance to a successful guest probe. Report sample counts, p50, p95, failures and host configuration separately. No such benchmark was performed here.

## Earlier Slice 14 scope

1. Review owner.rs and RustTrial.swift together. Check the exact shared scratch boundary, same-UID mode checks, canonical and protected paths, ancestor markers and UTF-8 socket lengths. Verify gate-root.sh and check-host-layout.sh before either real VM gate. A script-only exception is insufficient.
2. Inspect venue.rs, persistent.rs and ci.rs. Check sparse and fully allocated workspaces, logical truncation, replaced inode, stopped allocation, 256 MiB retained and 272 MiB CI headroom, and uncertain-owner commitments. Record APFS st_blocks, logical size and free space before and after writes. No claim about exclusive clone allocation is established here.
3. Inspect mcp.rs and the Python MCP client. Review each of the 17 schemas, error redaction, import scope and input fencing. Only a trusted local operator should decide which tools to expose to an agent. A client that can remove stopped seats has destructive authority.
4. Verify the fresh archive, new kit, entitlement and approved profile under the existing dt lock. Run tools/qualify-eng-uk.sh as documented. Return only sanitized receipts, native counts and hashes. No host-layout exceptions, provider credentials or interactive attachments are needed.
5. Linux ARM64 tests ran via QEMU. The SDK/CLI workflow used synthetic host forwarding, fixture vendors and a Git stand-in, with separate real Git checks. Native Swift compilation, APFS allocation and Apple VZ remain pending. The helper needs operator-approved offline image, init, kernel and base inputs. This package does not grant approval.

## Inherited Slice 13 review

1. Inspect pomar-session relay.rs and pomar-guest-pty lib.rs. A host snapshot alone leaves a race between the check and injection. The guest checks the sequence during controller acquisition and again on the DATA frame, including pending PTY output. This reduces races but cannot make application behavior transactional. The v2 STATE detail now carries idle milliseconds and zero-based cursor coordinates.
2. Inspect vault.rs, Headless.swift, tools/headless.rs and the guest exec setup. Confirm that only metadata crosses the owner configuration, credential bytes travel via stdin, and the private home is mounted in memory. Include a test with a disposable synthetic auth directory. Check the retained disk after stop using canaries only. A vendor or child can persist its own data.
3. Review the single-client RPC supervisor, backpressure, line boundaries and disconnects. Test each pinned vendor version independently with approved test accounts before claiming live protocol compatibility.
4. Review the immutable profile pointer, stop receipt, zero-worker fence and destructive removal checks in persistent.rs. Verify that changed base or source inputs fail before shutdown. Check the patch size cap and artifact frame validation.
5. Require a fresh Apple build, both signatures, entitlement, offline CI and headless gates. Include real Apple VZ restart and rollback tests. No repository or production state was changed here.

## Evidence boundaries

The ARM64 Linux QEMU admission run exercised the real SDK, CLI, launcher, tmpfs import, guest PTY and RPC, local proxies, artifact framing and cleanup. Python simulated the Swift owner and socket forwarding. The minimal guest used a Git stand-in for add and diff. A separate Linux test ran the extracted Rust patch helper with temporary path substitution against real Git, including staged binary content and oversize refusal. The Apple Rust target check is compilation-only. Swift source parsing and extracted shell checks do not establish native build success. No vendor credentials were used.

## CI review inherited from Slice 12

1. Review rust/pomar-cli/src/ci.rs and venue.rs. Check the detached owner claim, admission under the shared venue lock, immutable request hash, rechecked seed stamp, pinned bundle, kernel and guest inputs, protected attempt directory and explicit positive VM stop with child PID and all three IDs. Verify that no unauthenticated guest success or partial artifact set ever reaches the signing path.
2. Review RustTrial.swift, AgentEnvironment.swift and CIJob.swift. Confirm each attempt uses a new APFS work.img, with no seat sockets, shared home or network. Inspect the command vector, deadlines, cancellation marker, bounded export and both cleanup paths. The internal options reuse codexArchive and codexArchiveSHA256 for the source bundle and its digest in CI only. No harness archive is loaded.
3. Inspect tools/ci-guest.rs. Confirm UID 1000 execution, group cleanup, adopted child reaping, remaining-worker refusal, bounded event readback and private staging. Check shell characters remain literal when passed directly to programs. Ensure no user text enters the fixed host setup script.
4. Run tools/check-ci.sh with the approved profile. Verify two real Apple VZ forks, capacity denial, isolation, cancellation, signed success and failure, tamper refusal, strict export and cleanup. Recheck retained and disposable seat paths. Return sanitized test counts, hashes, phase flags, resource totals and worker counts only. Exclude credentials, signing material, private paths, raw logs, command contents, profiles and artifacts.

## Evidence limits

Linux ARM64 QEMU ran the Rust tests and guest harness checks. The separate admission suite uses a synthetic Swift host with a small stand-in disk. It holds one synthetic attempt open alongside an actual UID 1000 command. The latter exercises the compiled Rust launcher, guestd artifact frames and Rust signing. A separate OpenSSL check verifies a Rust signature after attempt removal. The Apple target Rust check and Swift syntax and extracted shell checks do not establish native Apple execution. Native Swift compilation, real concurrent CI forks and the native gate remain with ENG-UK.

Logs intentionally accept a small event vocabulary. There is no raw stdout replay. An owner crash can strand reservations and runtime data. Automatic reconciliation, remote trust, conversation transfer, service management, mirrors and distribution remain open. The historical command inventory below is a roadmap.

## Inherited 8A implementation


* The Rust trial owner uses descriptor-based fclonefileat on macOS for each regular blob. It falls back on EXDEV or unsupported clone errors only. Linux copies. Clone and fallback counters count regular files. The store walk still checks names and metadata, rejects links and special files, and requires a separate destination inode. Cold cost still includes one traversal per file.
* The owner hashes the approved base once by default. Optional offline sealing moves that pass before the trial. The seal hashes a version, canonical path, approved digest, device, inode, length, owner, mode, link count and nanosecond modification and change times. It can detect stale inputs under private owner custody. Anyone able to replace the trusted profile can recompute it. Use full verification for untrusted storage or after custody changes. An advisory lock does not block an uncooperative writer.
* Rust retains the shared lock until the host returns. Swift independently opens with O_SHLOCK and O_NOFOLLOW, checks the pinned identity, clones and checks both the descriptor and path again. It checks independent clone identity and size before making only the work image writable. A missing stamp or explicit full verification invokes the clone digest. The work disk requires a functioning APFS clone.
* The terminal probe uses the actual supported terminal size with an 80×24 fallback. An interactive stderr banner describes the requested role and local geometry. Only a granted controller can resize. After a transfer, the first identical window size requests SIGWINCH on the PTY foreground process group. Changed sizes use normal kernel notification. No artificial row loss, extra keystrokes, or protocol change. An application may ignore SIGWINCH. The existing snapshot can still be visible briefly before redraw.
* Guest SHA-256 is 9b9e92a4b187114e0e85fa5259ad00eac8c5ed3f553abf48c2f68e7e4ff538a7. The Rust owner, Swift host and release gate pin it. The host and guest socket paths and private tmpfs contract remain unchanged.

## Measurement boundaries

Both processes use CLOCK_MONOTONIC on the Mac. The CSV renders integer nanoseconds in milliseconds with six fractional digits. Total runs from entry into the Rust trial owner before configuration validation to successful guest supervisor readiness, before trial identity publication. It includes profile validation, vendor archive checks, proxy startup, host spawn, image lookup and other gaps between the six named stages. It excludes initial CLI process loading, offline sealing, operator interaction, controller grant and time to first vendor prompt.

| Column | Timed work |
| --- | --- |
| seed_check_ms | Layout, approval marker, lock, base verification and identity checks |
| store_clone_ms | Recursive store preparation, including any fallback copies |
| rootfs_clone_ms | Swift pin, clone, checks, optional clone digest and chmod |
| vz_create_start_ms | Manager create, container create and start |
| guest_setup_ms | Vendor archive and source transfer plus agent setup |
| guestd_ready_ms | Guest binary transfer, preparation, launcher and health wait |
| total_boot_to_ready_ms | Entire owner-to-ready interval described above |

Read a row as readiness evidence only. Require the separate v2 receipts and successful final status for acceptance. Keep the full verification control separate from sealed runs. Report cold versus warmed filesystem cache, volume, input sizes and per-harness distribution. Check for copy fallback before attributing time to APFS. A result below 200 ms requires the total column to meet the target. Archive verification, guest installation and readiness polling remain real costs.

## Historical inventory before Slices 9–13

These are the retired ad2edfbb25f0cf220573c33149d04e0fc18c2552 dispatch names, checked against cmd/pomar/main.go, session.go, seats.go, actor_switch.go, experience.go, agentx.go and catalogue.go. Prefix each command with pomar. Braces expand one alternative at a time. Existing trial-only attach and stop do not implement the retained forms.

1. **Owner, storage and admission.** Implement the Rust manager and plug pomar-capacity into actual reservation and release for retained actors and CI. Restore `manager`, `server {prepare,kernel,start}`, `venue {init,status,classify}`, `volume {create,rm}`, `status`, `attempt capacity`, `attempt {drain,reconcile,vm-orphans,caches,evict}`, `doctor` and `health`. Exercise simultaneous reservations, restart recovery, disk exhaustion, drain and stop-uncertain accounting. Preserve host-wide authorization.
2. **Images.** Wire pomar-image to `image {check,load}`, `base build` and `mirror {sync,resolve}`. Verify descriptor digests, platform selection, offline loading and layer application. Reject corrupted inputs before admission. Test separate cloned forks and parent immutability.
3. **Persistent seats.** Restore `seats`, `seat {profile,up,status,attach,stop}` and `actor-switch` including its `-status` readback. Route `session {serve,new,ls,show,screen,scrollback,health,logs,send,input,paste,stop,attach}` through pomar-session and guest-owned PTYs. Use a durable session ID, actor incarnation fencing, exclusive controller epochs and idempotent operation IDs. Verify owner restart, read-only viewers, same-vendor and cross-vendor history, credential separation, budget release and safe failure recovery. Distinguish a live reconnect from restoring history after guest termination.
4. **Disposable CI.** Restore `run` → `attempt start`, `jobs` → `attempt list`, `wait` → `attempt wait`, `logs` → `attempt log`, plus `attempt {get,progress,stop,rm,pins,artifact-set,output,result,signing-key}` and `result verify`. Cover parallel disposable forks, cancellation, artifact custody, signed result bytes, cleanup after failure and zero surviving workers.
5. **Distribution and discovery.** Restore `install`, `upgrade {stage,check,apply,rollback}`, `smoke {fetch-kernel,boot,boundaries}`. Complete `help` including `-h`, `--help`, topics `all/server/install/upgrade`, JSON aliases `-json/--json/json`, and `version` / `--version` source provenance. Exercise signed installs, upgrade rollback and discovery from an empty machine.

Before replacing main, map each command and its flags, authorization, output schema and exit codes to Rust contract tests or an explicit retirement decision. Preserve supported documentation, workflows, signing and recovery procedures. Review all staged deletions. Require native Mac and real guest evidence for both retained and disposable paths. Slice 12 alone is unsuitable for a whole-product merge.

