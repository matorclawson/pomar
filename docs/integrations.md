# Pomar with local agent workflows

For Nonlinear, follow [the RPC-only squad walkthrough](squad.md).

These are operator-run recipes for Apple Silicon. They use the local Pomar interface and require no integration plug-in. The external products do not automatically consume these receipts or inherit VM isolation. Only commands launched inside a Pomar guest run there.

## One private review venue

From the extracted tree, follow the README build steps under the host lock. Keep KIT, ROOT and POMAR_TEST_TMP_ROOT from that shell. Choose a new short venue for this demonstration. Set PROFILE to the approved absolute offline profile and REV to the independently reviewed full commit. Require a complete branch bundle, pinned image, init, kernel and seed, and an empty allowedHosts array. Use an owner-only shell with no inherited vendor secrets.

```bash
set -eu
umask 077
export KIT ROOT PROFILE REV
export POMAR_VENUE="$ROOT/v"
export PYTHONPATH="$PWD/sdk/python"
unset POMAR_MCP_AUTH_DIR POMAR_MCP_AUTH_KEYS
"$KIT/pomar" venue init
"$KIT/pomar" attempt signing-key > "$ROOT/ci.pub"
shasum -a 256 "$ROOT/ci.pub"
```

Record and approve that public key fingerprint independently before running jobs. Verification identifies the venue signer. It cannot prove the signer or host was trustworthy. Keep the pinned public key separate from returned results.

For a trusted local MCP client use the absolute path to KIT/pomar, argument mcp, transport stdio, and the same POMAR_VENUE. This discovery smoke test exits at EOF.

```bash
"$KIT/pomar" mcp <<'RPC'
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"review","version":"19"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}
RPC
```

Wire names have a pomar_ prefix. The Python SDK starts that same server and adds the prefix automatically. Each connection processes requests serially. The local server has owner privileges including deletion. Never connect it directly to an untrusted skill. Use a trusted driver that fixes the profile, permitted command, key and venue.

## One-command Kenn review

After the private venue setup above, set REPO to the local checkout, REV to the approved branch or commit, SEED to the approved offline seed directory and PINS to the approved input JSON described in the README. Use an independently approved public key at ROOT/ci.pub. Run from the source tree. Choose an unused receipt filename. The example runs a repository-owned test script already present in that commit.

```bash
python3 -B examples/kenn_verify_commit.py \
  --pomar "$KIT/pomar" --repo "$REPO" --rev "$REV" \
  --seed "$SEED" --pins "$PINS" --key "$ROOT/ci.pub" \
  --output "$ROOT/review.json" -- /bin/sh ./ci/offline-review.sh
```

The command resolves one SHA-1 commit, exports its history under refs/heads/pomar-review in a temporary bare repository and verifies the bundle in an empty repository. Your working tree and refs stay unchanged. Uncommitted edits, submodule contents and external LFS objects are outside the bundle. Keep dependencies in the reviewed base or repository. The private profile helper retains its staged input copy under POMAR_TEST_TMP_ROOT. The temporary Git repository is removed. Keep the host's free-space floor in mind for large histories.

The SDK runs ci_run, ci_wait and ci_result via pomar mcp with a 90-second job deadline. The command runs in the networkless guest. Only a verified pass produces a JSON block on stdout. Attach that block and the canonical receipt to a reviewed task manually. No task update, external service call or merge is performed. Failure can leave a private receipt file. Check exit status and inspect pomar jobs before retrying.

Independent reviewers should compare the signed body pins to the intended commit, command, bundle, guest and approved inputs. Verify against a key obtained separately.

```bash
"$KIT/pomar" result verify "$ROOT/review.json" --key "$ROOT/ci.pub"
```

A signature authenticates the venue's statement. The reviewer still decides whether the command tests the right behavior. For a demonstration, repeat with a failing test on a second commit and a new output filename. The second invocation must exit nonzero and emit no success block.

## Kenn first — verify a reviewed commit

Keep task scope and acceptance criteria in kata. Have a human or roborev review the exact commit. Use Ghosthub or kwt to organize local worktrees if desired. For the first offline walkthrough run the following checkout check.

```bash
python3 -B examples/verified_review.py "$KIT/pomar" "$PROFILE" "$ROOT/ci.pub" \
  "$ROOT/checkout.json" "$REV" /bin/sh -ec 'test "$(git rev-parse HEAD)" = "$1"' check "$REV"
"$KIT/pomar" result verify "$ROOT/checkout.json" --key "$ROOT/ci.pub"
```

This proves only a checkout check. For an actual review gate, include a reviewed, offline script in the approved commit and all required tools in the guest image. Replace the path below with that script's path. A local roborev installation is unavailable inside the VM unless separately provisioned there.

```bash
python3 -B examples/verified_review.py "$KIT/pomar" "$PROFILE" "$ROOT/ci.pub" \
  "$ROOT/tests.json" "$REV" /bin/sh ./ci/offline-review.sh
```

The driver runs ci_run, ci_wait and ci_result, saves the original canonical signed bytes and calls result verify. It requires a passing phase, matching attempt, revision, bundle and command pins, exit zero, a stopped VM and zero workers. Use a fresh result filename each time. A nonzero exit invalidates the gate even if a file exists. If a job is interrupted inspect pomar jobs and attempt progress before retrying. Record only the approved task ID, revision, attempt ID and verdict in Forge or AgentsView. Keep raw receipts, patches and transcripts private.

## T3 Code — two branches and one reviewed patch

For two independent tasks set LEFT_PROFILE and RIGHT_PROFILE to approved retained harness profiles with the corresponding branch commits. Use separate terminal threads and one venue so admission checks cover both. Check available resources first. Start the following in Bash.

```bash
"$KIT/pomar" status
start_seat() {
  python3 -B - "$1" "$2" <<'PY'
from pomar import MCP, Pomar
import os, sys
name, config = sys.argv[1:]
with MCP(Pomar(os.environ["KIT"] + "/pomar", os.environ["POMAR_VENUE"])) as m:
    m.call("seat_create", name=name, config=config)
    print(m.call("seat_up", name=name)["incarnation"])
PY
}
start_seat left "$LEFT_PROFILE" > "$ROOT/left.inc" & a=$!
start_seat right "$RIGHT_PROFILE" > "$ROOT/right.inc" & b=$!
ok=1
wait "$a" || ok=0
wait "$b" || ok=0
"$KIT/pomar" status
test "$ok" = 1
```

If one start fails, inspect both seats and stop any running peer using its current incarnation before retrying. In separate trusted terminals with the same venue run `"$KIT/pomar" session attach left` and `"$KIT/pomar" session attach right`. Review each task, stage new files in the guest, leave changes uncommitted and detach with Ctrl-]. Extract only while the seat is running.

```bash
python3 -B - <<'PY'
from pomar import MCP, Pomar
from pathlib import Path
import os, base64
root = Path(os.environ["ROOT"])
with MCP(Pomar(os.environ["KIT"] + "/pomar", os.environ["POMAR_VENUE"])) as m:
    for seat in ("left", "right"):
        inc = (root / (seat + ".inc")).read_text().strip()
        diff = m.call("seat_diff", name=seat, incarnation=inc)
        with (root / (seat + ".patch")).open("xb") as f:
            f.write(base64.b64decode(diff["patch"], validate=True))
        stop = m.call("seat_stop", name=seat, incarnation=inc)
        if stop["phase"] != "stopped" or not stop["clean"]:
            raise RuntimeError("inspect stop evidence before proceeding")
PY
```

On any interruption inspect both seats. A stopped workspace still uses disk. Save needed files before any removal. Diff captures the current working tree relative to HEAD, including deletions and new non-ignored files. Pause writers first. The launcher uses a temporary index and object store outside the checkout, so the agent can leave .git read-only. A patch above 8 MiB fails in full. Review the patch as untrusted data. CI uses a pinned bundle and cannot see the retained checkout. In a fresh disposable Git worktree at the reviewed left base, after manual review, create the new branch and bundle.

```bash
git -C "$REVIEW_TREE" switch -c pomar-reviewed-left
git -C "$REVIEW_TREE" apply --check "$ROOT/left.patch"
git -C "$REVIEW_TREE" apply --index "$ROOT/left.patch"
git -C "$REVIEW_TREE" diff --cached --check
git -C "$REVIEW_TREE" commit -m 'Review left experiment'
REV=$(git -C "$REVIEW_TREE" rev-parse HEAD)
git -C "$REVIEW_TREE" bundle create "$ROOT/left.bundle" refs/heads/pomar-reviewed-left
shasum -a 256 "$ROOT/left.bundle"
```

After review, set BUNDLE_SHA to the approved digest and SEED and PINS to the approved offline inputs described in the README. Inspect the new profile and approve it separately before running the next command block.

```bash
PROFILE=$(bash tools/prepare-offline-profile.sh "$KIT/pomar" "$SEED" "$PINS" \
  "$ROOT/left.bundle" "$BUNDLE_SHA" "$REV")
printf '%s\n' "$PROFILE"
```

```bash
python3 -B examples/verified_review.py "$KIT/pomar" "$PROFILE" "$ROOT/ci.pub" \
  "$ROOT/left-result.json" "$REV" /bin/sh ./ci/offline-review.sh
```

## OpenClaw and Hermes — isolate a skill

Have the trusted operator run a fixed skill entry point from the pinned bundle. Use the offline profile and no credentials for untrusted code. Do not pass agent-generated shell fragments to the driver.

```bash
python3 -B examples/verified_review.py "$KIT/pomar" "$PROFILE" "$ROOT/ci.pub" \
  "$ROOT/skill.json" "$REV" /bin/sh ./skills/check.sh
```

For a separate trusted online task, use a fresh venue and an approved agy profile with exact allowedHosts entries. Start with an empty list and add only reviewed destinations. This example uses an operator-provided GEMINI_API_KEY and a supported guest harness. OpenClaw or Hermes remains the outside coordinator. A credentialed seat retains disk between boots.

```bash
"$KIT/pomar" cred put skill-a --agent agy --env GEMINI_API_KEY
unset GEMINI_API_KEY
export AGY_PROFILE
python3 -B - <<'PY'
from pomar import MCP, Pomar
import os
with MCP(Pomar(os.environ["KIT"] + "/pomar", os.environ["POMAR_VENUE"])) as m:
    m.call("seat_create", name="skill", config=os.environ["AGY_PROFILE"])
    print(m.call("seat_up", name="skill", cred="skill-a")["incarnation"])
PY
"$KIT/pomar" session attach skill
```

Detach, run seat status and set INC to the reviewed incarnation before stopping.

```bash
"$KIT/pomar" seat status skill
"$KIT/pomar" seat stop skill --incarnation "$INC"
```

Require stopped and clean. After saving approved outputs and confirming deletion is appropriate, remove the stopped seat and then the unused credential with seat rm skill and cred rm skill-a. Guest credential staging uses tmpfs. Host records are private plaintext. Code running as the job can copy secrets to disk or send them to permitted hosts. Never treat credential rotation as a wipe. For a synthetic rotation and switch exercise see examples/headless_policy_demo.py and tools/check-headless.sh.
