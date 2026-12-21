# Reviewed native checks

Use this CLI only for a trusted revision that needs native host frameworks. Normal CI remains in the guest. There is no fallback to host execution and no host execution tool in MCP or the local service.

**Trust boundary.** This runs as the invoking account with host filesystem and network access. Use a dedicated low-privilege verification account and a separate venue with its own key. A same-user build can access that user's files, including the venue signing key. Do not share a CI trust key with this account. Review source, dependencies and build commands first. A fresh checkout, cleared environment and protected-file checks do not make hostile code safe. The signature records an owner-run check. Do not treat it as proof of isolation or of an uncompromised host.

## Operator procedure

Set POMAR_VENUE to an initialized dedicated venue. Set POMAR_TEST_TMP_ROOT or TMPDIR to an approved canonical private 0700 directory outside venue state. Use a separate absolute 0700 output directory. Follow local execution policy. A profile must be a canonical absolute path to a single-link file you own with mode 0600 or 0400. Write compact sorted JSON with at most one trailing newline. Example for a trusted Swift package with pre-staged dependencies on a Mac

```json
{"argv":["/usr/bin/swift","test","--package-path","host","--disable-automatic-resolution"],"env":["PATH","DEVELOPER_DIR"],"protected_globs":["host/Plugins/**"],"rosetta":false,"timeout_seconds":600}
```

Use only absolute trusted PATH entries and set every listed key. The supported environment names are PATH, DEVELOPER_DIR, SDKROOT, LANG, LC_ALL and MACOSX_DEPLOYMENT_TARGET. HOME and TMPDIR are fresh private directories. Never put secrets in argv, which is signed verbatim. The executable must be absolute. Rosetta requests prepend /usr/bin/arch -x86_64 on macOS only. Set the timeout from 1 to 3600 seconds. A CLI override can shorten it. The limit covers command execution, excluding Git preparation. The process group is killed on timeout and residual group members are checked before signing. A process that creates a separate session can escape that group. Avoid daemonizing tools.

```sh
pomar attempt signing-key > "$OUTPUT/host.pub"
pomar verify host --bundle "$BUNDLE" --commit "$SHA" --host-profile "$PROFILE" \
  --base-commit "$REVIEWED_BASE" --timeout 300 --out "$OUTPUT/result.json"
pomar result verify "$OUTPUT/result.json" --key "$TRUSTED_HOST_PUB" --domain host-allowlisted
```

Pin the venue public key independently before trusting receipts. Use a new output filename each time. Prepare a self-contained Git bundle with branch refs, for example git bundle create "$BUNDLE" --branches. The requested lowercase 40-character commit must be reachable from one of those branches. Hooks, system/global Git configuration and recursive submodule fetching are disabled during preparation. HEAD is checked before running the command. Supply a reviewed strict ancestor as base for multi-commit changes. Otherwise the first parent is used. A root commit requires --allow-root-commit after reviewing the whole tree.

Protected names include Makefile, GNUmakefile, tools/**, scripts/**, .githooks/**, .github/**, host/Package.swift, host/Package.resolved, rust/**/build.rs, Cargo.lock and rust/Cargo.lock. Extra protected_globs are additive. Patterns are relative with ASCII case folding, * and ? within path components and ** across directories. Renames check both paths. Only pass --ack-build-script-change "$SHA" after reviewing all protected changes. Other files may execute code too.

The command suppresses build output. Normal completion, failure and timeout produce a private signed receipt after checkout removal. A nonzero check returns CLI failure. Signature verification can succeed on a failed check. Inspect exit and timed_out and compare the expected profile and source pins. The default and --domain ci accept only pomar.ci/v1. The explicit host domain accepts only pomar.host-verify/v1 with execution_domain host-allowlisted. Run python3 -B tools/check-host-verify.py "$KIT/pomar" for the offline gate.

## Diagnosing a missing model catalog

Read denied_hosts with pomar seat status NAME or seat.status during the affected incarnation. The egress proxy records up to 16 distinct lowercase DNS name and port pairs from unapproved CONNECT or absolute HTTP targets. It stores no paths, request headers, IP addresses or bodies. The private incarnation file is denied-hosts.json. Hostnames themselves can contain sensitive labels. Treat them as untrusted data. Recording is best effort. Empty results do not exclude failed DNS, upstream errors, missing configuration or requests that never reached the proxy.

Do not automatically add these names to policy. Compare approved endpoints with the vendor's actual requirements and inspect account model availability without exporting credentials. After an authorized change repeat the same pinned trial. Require a real model response, a tracked edit, extracted diff, independent CI verification and clean stop. A protocol end_turn containing an executor error is a failure.
