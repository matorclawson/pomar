# Pomar Slice 19 — cutover review candidate

Source preview version of this tree: v0.1.0-rc.3. Changes are listed in the [changelog](CHANGELOG.md).

See [NanoClaw runner skill and offline configuration generation](docs/nanoclaw.md) for `pomar integrate openclaw|hermes|nanoclaw` and optional release staging.

See [reviewed native checks and egress diagnostics](docs/host-verify.md).

See [Linux ARM64 harness acquisition](docs/harnesses.md) for explicit host-side updates and pinned offline profiles.

See [Local control and streaming turns](docs/serve.md) for private socket setup, replay, cancellation, and idle parking.

Run `make check` before native review. See [contributing](CONTRIBUTING.md), [attribution](THIRD-PARTY.md) and [the dependency inventory](DEPS.md).

See [the squad walkthrough](docs/squad.md) for the --rpc-only venue, bounded session rpc-call, Python SDK and MCP tool. Run the normal five-gate qualification first, then exercise the separate squad venue. Keep the approved seed and previous evidence untouched. The guest binary is unchanged.

Start with [the Kenn command](docs/integrations.md#one-command-kenn-review) and [the legacy cutover decisions](CUTOVER.md). This is a fresh source candidate. Use a fresh Slice 19 kit.

Run python3 -B tools/test_slice19.py for offline script checks. Run the combined gate from this extraction using a freshly built Slice 19 kit. The private evidence directory contains ci.json and headless.json captured before removal, the corresponding .closed records with SHA-256 and post-removal accounting, and summary.json after successful verification. Standalone CI and headless gates accept an optional POMAR_AUDIT_RECEIPT pointing to a new file in a private directory. Use different paths for each gate.

The final line requires four CI outcomes and three stopped incarnations. It rechecks both live venues, verifies that recorded host PIDs are absent with signal zero and sums remaining workers and resource reservations. Missing evidence, PID reuse while checking or an inaccessible process prevents success. The checks cover Pomar host processes only. They cannot attribute an Apple XPC helper. Evidence hashes detect accidental drift and are separate from signed CI results.

This is a standalone Apple Silicon review candidate for disposable CI, concurrent retained seats and sequential agent trials. Rust owns the CLI, local listeners, guest supervisor, PTY and trial lifecycle. Swift owns the Apple VM, APFS clone, virtio-vsock setup and artifact transport. The kit has one user CLI, pomar. Inside each guest, a small Rust launch helper owns fd 3 setup and teardown accounting for guestd. No tmux or Go toolchain is needed to build or operate the trial. The go.sock name identifies a module protocol.

## Measured performance

Median of 20 real-VM samples on one shared Mac (12 cores, 64 GiB), with a synthetic agent that answers at once, so no model or network time is included.

| Measure | Median |
|---|---|
| Wake a parked seat, sealed profile | 1.05 s |
| Wake a parked seat, base image rehashed | 16.97 s |
| Turn round trip | 47 ms |
| Daemon restart | 32 ms |

The daemon was killed 40 times, each time after a new turn finished, and that turn's incident record read back unchanged every time. Ranges, limits, raw samples and how to reproduce: [BENCHMARKS.md](BENCHMARKS.md).

## ENG-UK qualification

Use a fresh extraction and a new kit. Verify that pomar version ends in slice19. Use the unchanged Slice 13 guest for guarded PTY input, private credential injection and RPC. Rebuild the launcher, host and CLI. Do not mix binaries across kits. The release script checks the pinned guest. To rebuild it independently after fetching locked dependencies, run bash tools/build-guest.sh with the ARM64 musl target installed. Compare its printed hash with the artifact before changing any pins.

Use the existing branch-advertised bundle, approved inputs and allowlists. Keep the guest relay at /run/pomar-agent.sock outside the private tmpfs. Test one rejoin at unchanged geometry with the harness idle and another after changing window size. Check a known synthetic line before and after rejoin, cursor position, fresh output and wrapping. Record observations without capturing terminal contents. A successful automated resize transaction does not prove a vendor redrew its screen.

## ENG-UK build

Use macOS 26 on Apple Silicon with Xcode and Swift 6.2, rustup, git and access to the locked dependencies. From the extracted source directory, run the following in a private shell. Use absolute physical paths throughout. Use the stock dt lock on ENG-UK. Check the exact trusted parent before creating private scratch.

```sh
set -eu
umask 077
shasum -a 256 -c SHA256SUMS
export POMAR_TEST_TMP_ROOT=/Users/Shared/zeo/tmp
test "$(cd "$POMAR_TEST_TMP_ROOT" && pwd -P)" = "$POMAR_TEST_TMP_ROOT"
python3 -B tools/gate_parent.py
ROOT=$(mktemp -d "$POMAR_TEST_TMP_ROOT/p19.XXXXXX")
export TMPDIR="$ROOT" TMP="$ROOT" TEMP="$ROOT"
rustup toolchain install 1.91.1 --profile minimal
rustup target add --toolchain 1.91.1 aarch64-unknown-linux-musl
KIT="$ROOT/kit"
SCRATCH="$ROOT/run"
mkdir -m 700 "$SCRATCH"
bash tools/build-release.sh "$KIT"
"$KIT/pomar" seat check-root -actor rust-seat --scratch-root "$SCRATCH"
```

The script runs Rust and Swift tests, verifies the guest hash, builds the Rust CLI and Linux launcher, signs the two Mac executables locally, checks the virtualization entitlement and generates trial.sha256. This kit is for local review only. It does not start a VM or install a service. If a build fails, use a new output path.

## Slice 19 host layout and combined qualification

Slice 14 stopped at preflight on the shared parent mode. No native failure or successful VM trial is implied. On ENG-UK use the stock dt host lock for this whole operation. Keep jobs under /Users/Shared/zeo/jobs and worktrees under /Users/Shared/zeo/work/<seat>. Run from the reviewed extraction. Only the exact canonical directory /Users/Shared/zeo/tmp may be same-UID 0755 or 0700. Its zeo ancestor must be root-owned or owned by the operator and must exclude group and other writes. Every managed directory below tmp must be canonical, same-UID and 0700. The parent itself cannot be used as a venue, seed or scratch directory. The gates require POMAR_TEST_TMP_ROOT. They have no fallback. Stop at preflight if custody is wrong. Never chmod a shared parent, bypass the owner guard or reuse a live seed.

Use the verified build below. Use an independently approved profile, or prepare one from the approved offline inputs below. Record and independently review the SHA-256 values of the kit's trial.sha256 and profile.json. With the reviewed hex digests in KIT_PIN and PROFILE_PIN run the combined gate once under the lock.

```sh
bash tools/qualify-eng-uk.sh "$KIT" "$PROFILE" "$KIT_PIN" "$PROFILE_PIN"
```

The runner rechecks both pins and verifies the kit before each gate. It runs layout, credential custody, MCP, concurrent CI and the headless fixture in order. It stops at the first error. Share only the JSON lines on stdout. Local stderr points to the private records. Keep failures for inspection, especially stop uncertainty. The script assumes the host lock is held externally. Local ad-hoc signatures alone cannot establish provenance.

### Prepare a fresh offline fixture

If the original approved profile is missing, use a separately approved offline seed satisfying the three-entry layout below and a private JSON file containing exactly the following fields. The supplied hashes must come from the maintainer's reviewed build inputs. This example is a template.

```json
{
  "baseSHA256": "<64 hex>",
  "kernel": "<absolute canonical kernel path>",
  "kernelSHA256": "<64 hex>",
  "initRef": "<offline init reference>",
  "initDigest": "sha256:<64 hex>",
  "imageRef": "<offline image reference>",
  "imageDigest": "sha256:<64 hex>",
  "cpus": 2,
  "memoryBytes": 2147483648
}
```

```sh
PROFILE=$(bash tools/prepare-offline-profile.sh "$KIT/pomar" "$SEED" "$APPROVED_INPUTS")
shasum -a 256 "$KIT/trial.sha256" "$PROFILE"
```

The helper verifies the kernel digest, seed marker and base hash. It generates a clean Git fixture, advertises refs/heads/fixture, builds a synthetic agy archive and writes a private offline profile with an empty allowlist. The native host resolves the image and init pins before VM creation. The helper never approves or downloads a base, kernel or image. If these inputs have no provenance, submit fresh offline inputs for review first. The ZIP contains no real provider profiles.

When using an existing branch bundle already staged in an approved private job, append its absolute canonical path, independently reviewed SHA-256 and expected commit to the helper command. It verifies the copied bytes and complete history in an empty repository and requires the commit under refs/heads/*. Get the new profile reviewed before executing it.

```sh
PROFILE=$(bash tools/prepare-offline-profile.sh "$KIT/pomar" "$SEED" "$APPROVED_INPUTS" "$STAGED_BUNDLE" "$BUNDLE_SHA256" "$COMMIT")
```

## Apple release and lifecycle contracts

Run `pomar help -json` for the slice19 distribution contract and lifecycle flags. The contract advertises packaging capabilities. Inspect release.json for actual signing_mode, team_id, notarized, the kit manifest hash and distribution file hashes. Only a successfully completed packaging command writes release.json. Pin that record independently before trusting its hashes.

The default build remains an ad-hoc signed local kit. Run the following from a verified source tree with a fresh absolute output path. The packaging command works on copies, preserves the guest pin and writes a versioned kit directory, SHA256SUMS, trial.sha256, kit.json and a ZIP. The unsigned mode strips ad-hoc signatures for inspection only. It does not produce a virtualization-capable host.

```sh
bash tools/package-macos.sh "$KIT" "$ROOT/local-release" local
```

For a certificate release, use a configured Developer ID Application identity in the macOS keychain. Use CODESIGN_TEAM_ID to pin the expected team. Set POMAR_RELEASE_URL to the HTTPS directory that will contain the generated ZIP if requesting a formula. No signing keys or Apple passwords belong in Pomar. The following builds the signed kit and a Homebrew formula locally. It does not upload or publish them.

```sh
export CODESIGN_IDENTITY CODESIGN_TEAM_ID POMAR_RELEASE_URL
bash tools/package-macos.sh "$KIT" "$ROOT/signed-release" developer-id --homebrew
```

The signing script checks the identifier, certificate authority, hardened runtime, timestamp, team, strict verification and the host's Boolean com.apple.security.virtualization entitlement. This repository does not build a macOS app. Pomar.app is built and distributed separately. The Homebrew formula installs the same signed kit under libexec and links the CLI. Test it against the final archive URL before publishing. Neither a tap nor an installer is published automatically.

Only with explicit distribution approval, set NOTARY_PROFILE to an existing notarytool keychain profile and add `--notarize` to the developer-id invocation, using another empty output location. This submits the ZIP to Apple. The submission must return Accepted. A ZIP has no stapled ticket. Keep failed output private. Rebuild from the reviewed inputs rather than shipping partial results. Verify Gatekeeper on a clean Mac before promotion. See [Apple's notarization guide](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution).

The venue and MCP venue_status fields physical_disk_bytes, logical_disk_bytes and headroom_bytes cover retained seats and CI. The logical value tracks pinned image lengths, including the source size for completed attempts. Physical measures reported file allocation and headroom is the outstanding growth reserve. APFS may report shared blocks on multiple files.

The snapshot contract is reserved. A live detached session runs in its VM. Stop ends the VM and preserves the retained workspace. No save, restore or prewarming implementation is enabled. Future VZVirtualMachine pause, saveMachineStateToURL and restoreMachineStateFromURL support must bind snapshots to the guest, kernel, hardware configuration, workspace generation and actor identity. Guest memory may contain credentials. Never save a bound credential VM or distribute an authenticated snapshot. Only a clean pre-authentication base is eligible for future prewarming. Cold launch and restore have separate targets below 200 ms, measured from request acceptance to a successful guest probe. Report sample counts, p50, p95, failures and host configuration separately. No such benchmark was performed here.

## Resource accounting

Use pomar status for live accounting. Each seat object retains logical_disk for length and inode checks. allocated_disk measures st_blocks × 512 on the workspace. CI sums allocated regular files under the attempt, including outputs and metadata. disk equals allocated_disk plus disk_headroom. Active seats reserve 256 MiB and active CI attempts reserve 272 MiB including 16 MiB for export. Uncertain owners retain their reservations. A confirmed stop releases headroom. Creation on a filesystem that needs a full seat copy checks available space before copying.

Filesystem free space already reflects existing allocations. The reported disk_promised_bytes includes future headroom and legacy commitments. Admission applies that value and the configured free-space floor against available filesystem bytes. Summing reported file blocks can count shared APFS extents more than once. It cannot measure exclusive dirty bytes, and a fresh clone can report substantial blocks. Measure both on ENG-UK. Headroom is an admission estimate, not a hard VM write limit. Standalone trial and volume policies retain their prior accounting.

## Native MCP server

Start `pomar mcp` with a private POMAR_VENUE. Use trusted, same-owner clients only. Treat configuration paths, guest programs and destructive operations as operator-authorized inputs. There is no separate MCP authorization service. The server processes one newline-delimited JSON-RPC request at a time over stdin/stdout. Send initialize, notifications/initialized, tools/list and tools/call. Requests are capped at 1 MiB. A wait blocks that connection. Use another process for concurrent work. Results use text content containing JSON. A refused operation sets isError. CI wait returns the terminal record, including failed jobs. Check phase before accepting a result.

| Tool group | Names after the pomar_ prefix |
| --- | --- |
| Venue | venue_status |
| Credentials | cred_put, cred_ls, cred_rm |
| Seats | seat_create, seat_up, seat_status, seat_stop, seat_rm, seat_rotate_cred, seat_switch, seat_diff |
| Sessions | session_state, session_send, rpc_call |
| CI | ci_run, ci_wait, ci_result |
| Turns | turn_incident, turn_incidents |

The server reuses the Rust CLI command boundary through local subprocesses. No Python runtime is required for the server. The SDK supplies an optional MCP client. Use tools/list for typed schemas. session_send requires name, data, incarnation, expect_epoch and expect_seq, with optional paste. seat_diff returns a base64 patch. Direct vendor streams still use session rpc. Never expose snapshots or patches publicly. Credential imports default to disabled in MCP. To authorize a specific environment field, set POMAR_MCP_AUTH_KEYS to a comma-separated list of vendor-approved names and pass one name in env. For a private directory, set POMAR_MCP_AUTH_DIR to the exact canonical import directory and supply it in dir. Never send secret values in tool arguments.

```python
from pomar import MCP, Pomar

with MCP(Pomar(binary, venue)) as m:
    budget = m.call("venue_status")
    job = m.call("ci_run", config=profile, argv=["/bin/true"])
    outcome = m.call("ci_wait", id=job["id"])
    if outcome["phase"] == "passed":
        signed = m.call("ci_result", id=job["id"])
```

## Individual gates for diagnosis

Use one pristine Slice 19 kit for both gates. Supply an approved offline seat profile with the existing seed, kernel and branch-advertised source bundle. Keep the venue and inputs on private storage. Run from the extracted root with Python 3.9 or newer. Use a non-production fixture checkout that has no .pomar-fixture-13 file.

```sh
bash tools/check-host-layout.sh "$KIT/pomar"
python3 -B tools/check-mcp.py "$KIT/pomar"
python3 -B tools/check-vault.py "$KIT/pomar"
bash tools/check-ci.sh "$KIT/pomar" "$PROFILE"
bash tools/check-headless.sh "$KIT/pomar" "$PROFILE"
```

The headless gate creates an independent venue. It generates small shell fixtures in the two expected archive layouts, disables vendor egress and uses two dummy records. It never invokes attach, tmux, vendor logins or real quota checks. The only affirmative answer is scoped to the exact fixture prompt. It checks running-seat deletion refusal, credential custody, stale input, a simulated limit, rotation, a new vendor on the retained checkout, a JSON-line exchange, a patch and zero reservations. On failure inspect the private venue and stop any remaining seat before removing evidence. Return only counts, gate exits, hashes and teardown outcomes.

## Headless API

Use a new private venue and the same approved profile inputs described under retained seats. Credentials are optional. Import only owner-authorized records. Prefer a named environment variable over putting values in process arguments. The directory form expects the contents of the vendor configuration directory. All subdirectories must be 0700 and files private, regular, singly linked and owner-held. The import allows 256 entries and 4 MiB including framing. No symlinks or duplicate IDs. The host stores a plaintext, length-prefixed record under credentials/ at 0600, in a 0700 directory. Use encrypted host storage. A digest and byte count are visible in metadata.

```sh
p="$KIT/pomar"
"$p" seat profile editor --config "$AGY_PROFILE" --create-workspace
"$p" cred put first --agent agy --env GEMINI_API_KEY
"$p" cred ls
"$p" seat up editor --mode pty --cred first
"$p" session state editor
# Use the incarnation, epoch and output_seq from the reviewed snapshot.
printf '%s' "$ANSWER" | "$p" session send editor --incarnation "$INC" --expect-epoch "$EPOCH" --expect-seq "$SEQ"
"$p" cred put second --agent agy --dir "$APPROVED_STATE_DIR"
"$p" seat rotate-cred editor --cred second
"$p" seat switch editor --config "$CODEX_PROFILE" --mode rpc
"$p" session rpc editor --incarnation "$NEW_INC"
"$p" seat diff editor --incarnation "$NEW_INC" >"$PRIVATE_PATCH"
"$p" seat stop editor
# Only after checking the stop receipt and saving everything needed
"$p" seat rm editor
"$p" cred rm first
"$p" cred rm second
```

Capture NEW_INC from the switch result. Use the SDK for a persistent RPC stream. Import Pomar from sdk/python/pomar.py and construct Pomar(binary, venue). Its send(state, data, paste=False) applies all three fences. See examples/headless_policy_demo.py for the complete flow. A failed send can have an uncertain outcome. Read a fresh state and never retry blindly. Treat all screen text as untrusted and sensitive. Prompt hints use an idle threshold of 250 ms and recent non-empty lines. They cannot authorize real actions. Output sequence counts PTY chunks within one incarnation. State reconstructs the live guest snapshot on a fresh relay connection using the default 80×24 grid. After an interactive resize the reconstructed layout may differ. The long-running observer supplies screen and scrollback separately.

RPC seats use a dedicated host rpc.sock and guest /run/pomar-rpc.sock, one connected client and no PTY. The guest starts agy acp, codex app-server or Claude print mode with stream-json input and output. Use UTF-8 newline-terminated messages of at most 1 MiB. The SDK reads JSON objects. Clients handle vendor initialization, authentication, IDs and reconnection. Closing the client leaves the guest process running. There is no durable reply journal or exactly-once delivery. RPC state reports identity, mode and listener availability only. Network access remains subject to the exact per-profile allowlist.

The Swift host checks the selected record digest and sends the bytes over a guest exec stdin stream to a private 8 MiB tmpfs. The guest stages a UID 1000 home there and supplies approved environment variables directly at exec. No record bytes are placed in the VM configuration or in the workspace by the provisioning path. Stop discards the tmpfs, including refreshed auth state. No writeback occurs. Any code running as the job can read its environment and write to the retained disk or outbound services. Use trusted code and separate workspaces across trust boundaries. An unbound launch uses the usual persistent home, including any existing logins there.

Rotation and switch restart the VM. The same session ID and disk survive. Active PTYs, in-memory context and RPC streams end. A switch clears the prior binding unless a new matching credential is explicitly supplied. It requires identical base, source, store, kernel and image inputs. Each vendor has a separate installation marker keyed by archive digest. A failed new boot may leave the new binding stopped. Check seat status before recovery. An uncertain stop holds resources. The ledger points to an immutable profile version and commits its digest with the binding. profile.json is a compatibility copy after a switch, so use the ledger for recovery.

Diff is available on a running seat and returns a raw binary-capable Git patch against HEAD. It captures the current working tree, including tracked edits, deletions and new non-ignored files. No staging is needed. Working edits supersede staged versions. Review new files for secrets before sharing. Stop writers first for a consistent result. The 8 MiB maximum applies to the whole patch. Protect stdout and any patch files. Seat removal permanently deletes the stopped workspace and all its runtime directories. Imported records have independent lifetimes.

## Disposable CI

Use a private venue and the same approved offline seed and branch-advertised Git bundle as the retained gate. The CLI reads base, baseSHA256, store, kernel, initRef, initDigest, imageRef, imageDigest, sourceBundle, sourceSHA, cpus and memoryBytes from the profile below. Both image pins use sha256: followed by 64 hex digits. Harness fields are ignored. The command is passed as an argument vector. There is no vendor login, shared workspace, guest network interface or module proxy. Install test dependencies in the approved base or include them in your checkout.

**Native qualification.** With a new signed kit and an absolute profile path, run the following on Apple Silicon.

```sh
bash tools/check-ci.sh "$KIT/pomar" "$PROFILE"
```

The gate creates a new private venue sized for two jobs. It requires two profiles' worth of CPU, memory and active headroom plus the free-space floor. The default cap is 85%. Only if authorized for the test venue, set POMAR_TEST_DISK_PERCENT=95 for this invocation. No live venue is modified. The gate exercises two simultaneous VMs, a refused third job, cancellation, output isolation, signed success and exit 7, a symlink refusal, tampering, cleanup and verification after removal. The test directory remains private and includes a signing key. Do not return its contents.

**First job.** Use fresh paths outside the venue for the public key and exported result. Pin the key independently before accepting results.

```sh
umask 077
p="$KIT/pomar"
export POMAR_VENUE="$ROOT/ci"
"$p" venue init
"$p" attempt signing-key > "$ROOT/ci.pub"
id=$("$p" run --config "$PROFILE" --timeout 90 --output summary.txt -- /bin/sh -ec '
    echo POMAR_CI test
    test "$(id -u)" = 1000
    test -d .git
    git rev-parse HEAD > "$POMAR_OUTPUTS/summary.txt"
')
"$p" jobs
"$p" attempt progress "$id"
"$p" wait "$id"
"$p" logs "$id"
"$p" attempt pins "$id"
"$p" attempt artifact-set "$id"
mkdir "$ROOT/files"
"$p" attempt output "$id" summary.txt > "$ROOT/files/summary.txt"
"$p" attempt result "$id" > "$ROOT/result.json"
"$p" result verify "$ROOT/result.json" --key "$ROOT/ci.pub" --artifacts "$ROOT/files"
"$p" attempt rm "$id"
```

The run, jobs, wait and logs aliases correspond to attempt start, list, wait and log. Use attempt get ID for the current record and attempt stop ID to request cancellation and wait for closure. A command finishing ahead of cancellation can still pass. Timeouts apply to the command, excluding boot and export, and default to 600 seconds with a range of 1 to 3600. Wait returns zero only for passed. Inspect the JSON exit and phase for failed, timeout or cancelled. These can have valid signed results. An infrastructure error or uncertain stop has no accepted result. With an uncertain stop, the owner preserves runtime state and quota and refuses removal. A dead owner needs manual investigation. Never infer VM closure from a missing process.

Each accepted start reserves its compute, full base length and 16 MiB output allowance against the same venue as seats. The APFS fork and private store copy are per attempt. Closed jobs release compute, discard runtime state and charge the actual exported bytes until removal. An interrupted cleanup may require manual reconciliation. The ledger does not predict every APFS metadata allocation. Avoid running at the filesystem limit.

**Output and logs.** Declare up to 15 distinct, flat ASCII filenames with repeated --output flags. Each file is limited to 8 MiB and the set to 16 MiB. The guest must create single-link UID 1000 regular files under the directory in POMAR_OUTPUTS. Only exit-zero jobs publish the requested outputs. Missing or unsafe outputs fail the set. Output reads verify the saved signature and requested bytes before writing to stdout. Treat artifacts as untrusted and potentially sensitive.

Logs expose lifecycle state, byte counts, elapsed time, exit and up to 32 recognized events on each stream after completion. Emit an exact newline-terminated line such as POMAR_CI test. Allowed words are build, test, lint, package, warning and error. Free text is discarded. For more detail, declare an explicit report artifact. Never pass secrets in argv. The owner keeps a private request while the attempt runs and may leave it after a crash.

**Offline verification.** The only required files are the exact JSON result and a trusted public key. An optional artifacts directory must contain precisely the signed files. No venue, VM, network, private key or host helper is needed. Preserve the result bytes without pretty-printing. Ed25519 covers the compact, sorted JSON body including attempt ID, schema, pins, command specification hash, budgets, timings, exit, worker count, positive stop and artifact hashes. The public key is 32 bytes encoded in hex and the signature is 64 bytes encoded in hex. Verification authenticates the owner's statement. Check phase and expected pins separately. A valid signature can describe a failed job. The venue owner is trusted. This is local signing, without hardware attestation, key rotation or a remote trust service.


### Diagnose and recover an uncertain owner

Use a short, private, canonical venue path. Pomar checks the fixed CI path at venue initialization and the generated
socket names before reserving capacity or launching an owner. Darwin allows 103 UTF-8 bytes
plus a terminating NUL. For `venue path too long for Unix domain sockets`, shorten
the venue or seat name. Count the entire path, including
`retained/NAME/i-0123456789abcdef/history.sock` or
`attempts/ci-0123456789abcdef01234567/vm/egress.sock`. A symlink is not a shortcut.
For `seed and venue must share an APFS volume`, stage an approved seed on the
same volume as the CI venue or disposable scratch. Matching device IDs are a
prerequisite for cloning and do not guarantee APFS support. Retained workspace
creation still supports its capacity-checked copy fallback.

Pause new work on the affected target. Check the venue and inspect the exact
object. Run only the commands for the object you intend to reconcile.

```sh
pomar status
pomar seat status "$NAME"
pomar attempt get "$ID"
```

Look for `host_phase` and `diagnostic` with classified `stage`, `reason`, `exit`
and `detail`. A missing diagnostic can mean failure before guest setup.
Confirm locally that no VM remains. Only for an **uncertain** target, use the
incarnation from that status or the exact attempt ID.

```sh
pomar seat recover "$NAME" --incarnation "$INC"
# For an independent CI attempt
pomar attempt recover "$ID"
pomar status
```

MCP exposes `pomar_seat_recover` with required `name` and `incarnation`, and
`pomar_ci_recover` with required `id`, including in RPC-only venues. There is
no force option. A lease timeout alone cannot establish that a VM exited.

Recovery takes exclusive owner and disk locks, checks the pinned workspace
identity and requires ESRCH for any recorded host PID. A live or inaccessible
PID, inconsistent status or busy disk blocks release. New owners record the host PID before sending boot configuration, so recovery checks it even if Swift has yet to publish status. Inspect the host before
retrying. If no status exists, the locks still apply and the receipt records
null for unavailable evidence. This is an operator reconciliation, never a
clean VM stop or proof of guest teardown.

Pomar publishes a read-only, create-once `recovered.json` in the seat
incarnation or attempt directory and releases CPU, memory and active disk
headroom. The stopped seat retains its disk with `clean: false` and
`recovered: true`. Inspect the workspace before resuming. A recovered CI
attempt loses its VM directory and ends in unsigned `error`. Archive the
receipt before `pomar attempt rm "$ID"` or seat removal.


## Retained seats on Apple Silicon

The single Rust CLI starts one detached owner per active seat. Each owns a Swift VM helper, local proxies and either a terminal observer or an RPC listener. There is no host PTY or global launch service. Quitting the client leaves the owner running. A stopped seat consumes its disk reservation alone.

**First qualification on ENG-UK.** Build the kit above. Pass a previously approved agy profile. This gate makes a private profile copy with an offline test program and an empty host allowlist. It explicitly creates one retained workspace in a fresh venue, checks duplicate refusal, stops and reboots, verifies both a home marker and a work marker, rejects a stale stop, and checks reservation totals. It leaves the private directory for review. Keep the default disk cap unless a different test-only cap is approved. The gate reads POMAR_TEST_DISK_PERCENT for this one private venue.

```sh
bash tools/check-retained.sh "$KIT/pomar" "$AGY_PROFILE" --create-workspace
```

**Running real seats.** Choose an owner-private venue on a filesystem with space for both disks. Use canonical paths, an approved offline seed and a separate profile for each harness as described below. Keep the original seed, bundle, kernel and archive available across starts. Seat names start with a lowercase ASCII letter or digit and use up to 32 lowercase letters, digits, hyphens or underscores. Keep the full socket path under 104 bytes.

```sh
export POMAR_VENUE="$ROOT/team"
p="$KIT/pomar"
"$p" venue init
"$p" seat profile editor --config "$CLAUDE_PROFILE" --create-workspace
"$p" seat profile reviewer --config "$CODEX_PROFILE" --create-workspace
"$p" seat profile editor
"$p" seat up editor
"$p" seat up reviewer
"$p" seats
"$p" seat status editor
"$p" session ls
"$p" session show reviewer
"$p" session health editor
"$p" seat attach editor -view
"$p" session attach editor
"$p" session screen editor
"$p" session scrollback editor
"$p" session stop reviewer
"$p" seat stop editor
"$p" status
```

Creation is explicit at profile registration. It records the logical size of the base, clones or copies and verifies the bytes once, and pins the private mode-0600 disk by device, inode and length. Up never replaces a missing disk. Switch selects a new profile version. Only explicit rm deletes a stopped seat. The original profile file may be removed after registration, but the referenced inputs are still required. The venue holds private data including agent state and potentially vendor login state. Protect it like the user's home. No credentials belong in profiles or receipts.

Each start uses a fresh incarnation under retained/NAME/ and the same workspace.ext4 and session ID. Running seat status is resolved from the matching VM receipt. Generic venue status shows reservation intent. Use the returned incarnation with session commands or seat attach/stop, for example `pomar session stop editor --incarnation ID`. A stale ID fails. Commands without an ID select the current incarnation. Stop is idempotent for stopped seats. Check the clean flag separately from the stopped phase. Missing or mismatched stop evidence retains compute capacity. After owner loss, use seat status or session show to reconcile a matching positive receipt. If the VM remains, request seat stop. No live replacement of the failed proxy owner is attempted. If no receipt arrives, preserve the venue for inspection.

Both attach forms accept -view last. Ctrl-] disconnects locally. Interactive control can hand off with a new guest epoch. One-shot send and paste refuse when a controller is present. They read 1–4096 bytes on stdin, never command arguments. Send preserves input bytes including the absence of a newline. Paste uses bracketed-paste delimiters and refuses escape introducers. A successful transition confirms protocol handling, not application acceptance. Never blindly retry uncertain input.

```sh
printf 'example text' | "$p" session paste editor
printf '\r' | "$p" session send editor
```

Screen and scrollback are sensitive JSON line arrays. The observer keeps up to 512 primary history rows in memory and mirrors controller geometry. Relay loss resets its view. A reconnect to the running guest restores a terminal snapshot. Stop ends the PTY. The next boot preserves files and vendor-managed history, without automatically resuming a conversation or replaying keystrokes. There is no persistent terminal log. Never include screen or scrollback in qualification evidence.


## Local host commands

Use a fresh owner-private directory on the scratch filesystem. Keep it separate from the kit, seed and scratch. Every invocation that must share admission must use the same venue. The venue is a local ledger with a filesystem lock. No daemon is needed. `venue init` gives it a `venue_id` (`v-` and 16 lowercase hex digits), which `venue status` reports. `venue status` reports `migration_required` for a venue made before that. `venue identify` migrates it and never changes an existing identifier. Stop the daemon and every machine first: it refuses otherwise, and also while anything is unaccounted or uncertain. It keeps the previous policy in `.control/venue.json.pre-identity`. A copied venue directory carries the same identifier. This release does not coordinate distinct venues or hosts.

```sh
export POMAR_VENUE="$ROOT/venue"
"$KIT/pomar" venue init -root "$POMAR_VENUE"
"$KIT/pomar" doctor -json
"$KIT/pomar" health
"$KIT/pomar" status
"$KIT/pomar" attempt capacity
"$KIT/pomar" venue status
```

At initialization, optionally supply both `-cpus N -memory-mib N` to cap the venue after subtracting the system reserve of two CPUs and 8 GiB. The default filesystem limit is 85 percent. Set `-disk-percent N` at creation to choose 1–99. Hardware capacity is sampled again on each report. These are admission budgets. The Swift host configures actual VM CPU and memory. Physical observations do not detect all parent cgroup limits. Status reports managed commitments rather than total machine utilization.

Setting POMAR_VENUE enrolls seat live and seat trial. Unset preserves standalone trial behavior. For other owner commands `-root DIR` overrides the variable for that invocation. Before preparing a managed trial, Rust reserves its declared CPUs and memory plus the logical size of base.img. The estimate excludes other scratch overhead. A reservation survives owner failure and an unconfirmed stop. Investigate the original owner, guest, private status receipt and storage before recovery. There is no automatic expiry or force-release command in this candidate. Never reinitialize a live root to bypass a reservation.

Venue status returns exit 3 for unaccounted entries. An interrupted creation can leave an intent that blocks admission for inspection. Classification changes the retention label on an existing object only. Use the id returned in its JSON receipt. No automatic eviction occurs.

```sh
"$KIT/pomar" volume create -id trial01 -size-mib 256
"$KIT/pomar" venue classify -kind volume -id trial01 -class attempt
"$KIT/pomar" venue status
```

On a disposable Apple Silicon test machine, run `bash tools/check-apfs.sh "$KIT/pomar"` to test creation, classification and removal of a new empty test volume under its own fresh private root. The script retains the venue for inspection and leaves failed operations in place.

Volumes use macOS hdiutil and an APFS sparse image. Removing a volume destroys its contents. For the empty disposable example only, after confirming no user or process still needs it, run `"$KIT/pomar" volume rm -id trial01`. Detach is never forced. On Linux the commands refuse APFS operations. Capacity accounting conservatively reserves the entire volume alongside current physical usage.

## Pinned local images

Use an approved absolute OCI layout path, the linux/arm64 manifest digest including the sha256 prefix, and a fresh repository tag. Optional `-files FILE` checks a sha256sum list with absolute in-image paths. Both image commands check the layout. Load stages a private copy and rechecks it before calling the sibling Swift helper. Use `-host-bin` only for an explicitly trusted, owner-controlled executable.

```sh
"$KIT/pomar" image check -layout "$LAYOUT" -digest "$MANIFEST"
"$KIT/pomar" image load -layout "$LAYOUT" -digest "$MANIFEST" -name "$REF"
"$KIT/pomar" base build -image "$REF" -size-mib 4096
```

The Swift loader returns a store index pin distinct from the selected manifest pin. Build uses that index and verifies the returned manifest. The result includes the private mode-0400 base path and SHA-256. The image and base remain managed objects. Creating an approved three-entry disposable trial seed remains a separate provisioning decision. The base does not automatically contain the pinned VM init or harness prerequisites.

Supported input is a single manifest or one nested single-platform index, linux/arm64 with no variant or v8, raw or gzip layers and conventional tar regular files, directories and links. Metadata is bounded to 8 MiB per file and graph and expanded layer bytes to 16 GiB each. Extended tar formats, multi-architecture collections, attestations, zstd and remote pulls are outside this first implementation. Use trusted inputs. Named credential checks and digest verification cannot establish provenance or guarantee that an image is secret-free.

Run `bash tools/check-owner.sh "$KIT/pomar"` to exercise a generated gzip layout and a local stand-in for the helper. This check uses a temporary venue and no network. A separate native test with an approved real layout is required.

## Prepare isolated inputs

Use an authorized disposable test host and non-production accounts. Keep the kit, profiles, approved offline seed and empty scratch directory separate. Require space for an independent copy of the offline store plus guest changes. Use canonical paths, under the approved scratch tree, under an owner-private parent. Keep the seed and scratch on the same APFS volume. Avoid a path long enough to exceed the Darwin Unix socket limit.

The offline seed is a private 0700 directory with exactly three entries.

| Entry | Requirement |
| --- | --- |
| base.img | Fresh owner-owned regular rootfs, single link, nonempty, mode 0400, no active advisory writer. Never a retained disk. |
| .pomar-disposable-trial | Owner-created regular file mode 0400, single link, containing only the independently approved lowercase SHA-256 of base.img and optional newline. |
| store | Private 0700 dedicated offline image store containing the pinned image and init. No live metadata, links, sockets, device files or group/other writable entries. |

The approval file records the maintainer's provenance decision. A hash cannot establish how an image was created. Verify the original build record before approving it. Never repurpose or change permissions on a production store. Profiles can reference one approved seed if appropriate. Keep the kernel, vendor archives, source bundle and profile files outside the three-entry seed.

Supply one JSON profile per vendor with these required fields and no tokens, login state, mail routes, retained seat or arbitrary command. Use real owner-approved values in place of the examples. For Codex set agent to codex and omit agentVersion. The profile uses codexArchive for all vendors.

```json
{
  "store": "/private/trials/seed/store",
  "base": "/private/trials/seed/base.img",
  "baseSHA256": "<approved 64 hex characters>",
  "kernel": "/private/trials/inputs/kernel",
  "initRef": "<init reference>",
  "initDigest": "<init digest>",
  "imageRef": "<image reference>",
  "imageDigest": "<image digest>",
  "codexArchive": "/private/trials/inputs/claude.tar.gz",
  "codexArchiveSHA256": "<approved archive SHA-256>",
  "sourceBundle": "/private/trials/inputs/test.bundle",
  "sourceSHA": "<40 hex characters>",
  "cpus": 2,
  "memoryBytes": 2147483648,
  "agent": "claude",
  "agentVersion": "<pinned dotted version>",
  "allowedHosts": []
}
```

An empty allowlist denies provider connections. Supply the approved exact lower-case hostnames required by each test provider. The Rust module proxy policy is separate. Guest setup still installs the pinned vendor archive. Use a fresh synthetic project and a private interactive terminal with recording disabled.

## Source and live trial

The sourceBundle must advertise the sourceSHA as a branch tip under refs/heads/*. A HEAD-only or tag-only bundle is rejected before VM boot. The guest fetches the branch namespace. Use a complete bundle with no prerequisite commits. Run these commands after setting SRC to a synthetic repository with a main branch and BUNDLE to a new absolute file outside the seed and scratch.

```sh
git -C "$SRC" bundle create "$BUNDLE" refs/heads/main
git -C "$SRC" bundle verify "$BUNDLE"
git bundle list-heads "$BUNDLE"
git -C "$SRC" rev-parse refs/heads/main
```

## Antigravity on ENG-UK

To run Google Antigravity alone, copy the profile template to a private file and set agent to `agy` and agentVersion to the approved dotted numeric version, for example `1.5.32`. Use codexArchive for the Linux ARM64 tar.gz and codexArchiveSHA256 for its independently approved digest. The archive must contain exactly one executable named `agy` or `antigravity` at its root or under `bin/`. A leading `./` is accepted. Pin the digest of the actual archive being used. Only that executable is installed. Keep allowedHosts limited to the exact names approved for this trial. No Google endpoints are enabled automatically.

```sh
(cd "$KIT" && shasum -a 256 -c trial.sha256)
"$KIT/pomar" seat live -actor rust-seat --scratch-root "$SCRATCH" --agy "$AGY_PROFILE"
```

In view-only mode press an ordinary key twice. Expect a title reminder and one bell on a supporting terminal. No key should reach the application. Ctrl-] leaves the viewer. The live runner then opens a separate controller attachment. Only sign in from the controller, using a non-production account. Keep codes, sign-in URLs, prompts and terminal captures private. Test same-size rejoin and resized rejoin in separate fresh trials when necessary. Verify both inline and alternate screen behavior where available.

A successful standalone trial produces STATUS.json containing only agy alongside schema and passed, Pomar-Delta-v2-agy.csv and a single data row in Pomar-Delta-v3-Boot.csv. Confirm the positive stop and zero remaining workers. The command accepts any nonempty subset of --agy, --claude and --codex, once each, in the order provided. Each new invocation requires a fresh scratch directory.

### Offline synthetic exercise

Run `bash tools/build-agy-fixture.sh "$ROOT/fixture"` to package the exact shell stand-in used in the ARM64 lifecycle test. In a separate synthetic profile set agent to agy, agentVersion to 0.0.0, allowedHosts to an empty array, and use the printed archive path and digest. Keep this run separate from vendor evidence. The alternate screen should show SYNTHETIC_SCREEN. Check for no echo while viewing, detach, type a harmless line and Enter as controller, detach again, check the line after rejoin, then press Ctrl-D on an empty line. The fixture only echoes text and performs no login. Do not attest a vendor login for a synthetic exercise.

## Claude and Codex example

Set CLAUDE_PROFILE and CODEX_PROFILE to the two owner-owned JSON files. Make sure both use the verified bundle path and printed commit. Run in an unrecorded interactive terminal. Do not pipe the terminal to a file.

```sh
(cd "$KIT" && shasum -a 256 -c trial.sha256)
"$KIT/pomar" seat live -actor rust-seat --scratch-root "$SCRATCH" \
  --claude "$CLAUDE_PROFILE" --codex "$CODEX_PROFILE"
```

Claude runs first. The probe checks controller ownership, resize and a five-second reconnect. Inspect the read-only screen and detach with Ctrl-]. In controller mode, use the vendor's normal interactive sign-in and complete a harmless synthetic task. For full manual coverage, detach with Ctrl-] while the harness runs. On rejoin, check continuity, resize and either detach again or exit the harness normally. An earlier clean exit at the controller is also accepted. In that case the automated rejoin probe is the only rejoin check and STATUS.json reports manual_rejoin false. Ctrl-D is interpreted by the harness and may not cause it to exit. A disconnected relay by itself is insufficient for a clean exit. Wait for the owner to verify the guest report. Answer yes only if all checks passed. Codex follows a successful Claude teardown. A smaller terminal can move earlier output into scrollback. Verify a fresh line at the current size.

For this two-vendor example success requires two rows in Pomar-Delta-v3-Boot.csv, STATUS.json with passed true, both Pomar-Delta-v2-claude.csv and Pomar-Delta-v2-codex.csv, a confirmed VM stop and no remaining UID 1000 workers. Timings are in milliseconds and peak supervisor RSS in KiB. Proxy timing uses a local module endpoint. On a natural exit, teardown measures time from observing child termination through the readiness and worker checks. Requested teardown starts before signalling. Compare these modes separately. Peak RSS is sampled every 250 ms and can miss a final increase. The v2 CSV schema stays unchanged. The private metrics/trial.json records natural as a boolean. Login and task completion are operator attestations. Share only the CSVs, STATUS.json and, if needed, the classified diagnostic.json from the affected vendor directory. Treat all other VM state as private.

On failure, check STATUS.json, the vendor's diagnostic.json and its private vm-status file. The diagnostic has bounded stage, reason, numeric exit and detail fields. A missing diagnostic can indicate a failure before guest command execution. A stop-uncertain or absent stop receipt requires checking VM state on the host before any cleanup. Never reuse a scratch root. Do not upload private scratch or credentials.

## Compare boot paths

Each live run requires a new empty scratch root. Start with a full verification control by appending `--verify-full-digest` to the live command. This hashes both the base and the work image even if a seal is present. The ordinary command with the original profiles hashes only the pinned base. For the fast path, create a seal once per approved base under continuous private owner custody.

```sh
# Run only for the selected profiles.
"$KIT/pomar" seat seal -actor rust-seat --config "$AGY_PROFILE"
"$KIT/pomar" seat seal -actor rust-seat --config "$CLAUDE_PROFILE"
"$KIT/pomar" seat seal -actor rust-seat --config "$CODEX_PROFILE"
```

Each command fully verifies the base and prints a single 64-character value. In a private copy of each corresponding JSON profile add the optional string field `baseSealSHA256` containing that value. Keep the original baseSHA256 and approval file. Do not put a fourth file in the seed. Run the normal live command with those profiles and a new scratch directory. A stale seal fails closed in the fast path. After any change to the seed, verify provenance again before issuing a new seal. Never accept a seal supplied by a guest. This optimization assumes trusted profile storage and no other writers. Use full verification whenever those assumptions are uncertain.

In Pomar-Delta-v3-Boot.csv expect verification values full, base or sealed. Check that store_cloned_files is positive for a populated APFS store and store_copied_files is zero. Compare total_boot_to_ready_ms separately for each vendor and mode. Keep cache conditions explicit. A new VM can still use warm filesystem caches. See ARCHITECT.md for timing boundaries, the 200 ms target and the remaining command inventory. A standalone seat trial writes boot.json under its scratch directory. The combined CSV is produced by seat live.

## Review staging

Run from the pristine extracted directory. Set REPO to the absolute repository directory with origin/main at ad2edfbb25f0cf220573c33149d04e0fc18c2552 and SIBLING to a nonexistent absolute sibling path.

```sh
bash tools/stage-branch.sh "$REPO" --dry-run
bash tools/stage-branch.sh "$REPO" --apply review/pomar-slice19 "$SIBLING"
git -C "$SIBLING" diff --cached --stat
```

This is a **complete tree replacement**. It stages deletion of every prior tracked path absent here, including old workflows, documentation and unsupported features. Review those deletions individually. The script creates a local branch and worktree only. It does not commit, push or merge. See ARCHITECT.md before deciding whether to adopt it.
