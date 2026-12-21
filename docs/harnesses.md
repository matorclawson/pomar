# Linux ARM64 harness acquisition

Build the patched Rust CLI with `cargo build --locked --manifest-path rust/Cargo.toml -p pomar-cli` and use the resulting pomar executable. Keep harness storage separate from venues and disposable scratch. Use absolute canonical paths on a private local volume.

## Wave 3

Use the pinned Google archive even when a newer build is available.

```sh
set -eu
store="$HOME/pomar-harnesses"
install -d -m 700 "$store"
pomar harness fetch agy --version 1.6.0 --store "$store" \
  --source-sha256 b638ca47e4d6accf481455061cd8108daea8b89ac92f76594aa06ded6a3b4ae8
lock="$store/agy-1.6.0-linux-arm64/harness.lock.json"
pomar harness verify --lock "$lock"
pomar harness profile --lock "$lock" --template "${AGY_PROFILE:?set approved profile path}" \
  --out "$store/wave3-agy.json"
```

For offline import instead of fetch, start with an empty private store. Set DROP to the extracted review kit and DOWNLOADS to the directory containing the separate archive. Check the archive against the pin above and authenticate the review kit independently.

```sh
d="$store/agy-1.6.0-linux-arm64"
mkdir -m 700 "$d"
install -m 400 "$DOWNLOADS/agy-1.6.0-linux-arm64.tar.gz" "$d/agy_cli_linux_arm64.tar.gz"
install -m 400 "$DROP/receipts/agy-1.6.0-linux-arm64/harness.lock.json" "$d/harness.lock.json"
pomar harness verify --lock "$d/harness.lock.json"
```

Use the same profile command after import. Existing kits can also reference the original archive directly in codexArchive with the pin in codexArchiveSHA256, agent agy and agentVersion 1.6.0. The guest setup maps the root executable antigravity to agy. Never stage the macOS installation.

Review allowedHosts before using the new profile. Changing vendor clears the list. Reusing a vendor keeps the template list. Keep authentication in the separate credential workflow. Follow [squad qualification](squad.md) with a disposable RPC-only seat, check one real agy ACP turn and confirm teardown. Acquisition alone proves neither authentication nor runtime compatibility.

## Refresh and promote separately

```sh
pomar harness resolve claude
pomar harness resolve codex
pomar harness resolve agy
pomar harness sync --store "$store"
```

Sync resolves all three concurrently and emits a JSON object keyed by agent. A failed peer makes sync fail. Successful downloads remain cached. For a single vendor use `pomar harness fetch codex --store "$store"`. For a fixed release supply --version X.Y.Z before --store and optionally --source-sha256 HEX afterwards. Fetch and sync always consult live metadata. Use verify and profile offline.

* Claude uses the Anthropic native releases latest pointer and version manifest. Pomar packages the verified binary as bin/claude.
* Codex uses the stable openai/codex GitHub release and aarch64 Linux musl archive. Pomar repacks the executable as codex-path/codex.
* agy uses Google's ARM64 updater manifest for latest and google-antigravity/antigravity-cli GitHub releases for explicit pins. Pomar preserves the archive. If channels disagree on provenance for a version, use separate stores and review.

Rust invokes host /usr/bin/curl and /usr/bin/gzip. No vendor installer or downloaded agent runs during acquisition. Downloads use HTTPS and vendor SHA-256 or SHA-512. Metadata is limited to 4 MiB and payloads to 512 MiB. Unexpected layouts and non-AArch64 executables fail closed. The lock records the source, packaged archive and executable hashes. These local records are not vendor signatures. Protect locks with the same custody as approved profiles. For repacked archives use the locally generated hash since gzip output can vary.

Use the returned lock path with profile to create a new private file. Existing output files are refused. The shared archive fields retain their historical codex names for all vendors. Codex omits agentVersion per the host schema. Promote only after qualification. No existing seat changes on sync. Retain the previous profile and its archive for rollback. Never resolve latest on VM boot.
