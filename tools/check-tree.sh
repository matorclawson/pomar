#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
for p in cmd internal oracle go.mod go.sum tools/go-slice2.patch; do
    if [[ -e $p || -L $p ]];then echo "Unexpected legacy path $p" >&2; exit 1;fi
done
bad=$(find . \( -name .git -o -name target -o -name .build \) -prune -o \( -name '*.go' -o -name go.mod -o -name go.sum \) -print)
test -z "$bad"
test -s integrations/nanoclaw/add-pomar/SKILL.md
test -s integrations/nanoclaw/add-pomar/pomar.yaml.in
test -s LICENSE
test -s NOTICE
test -s rust/pomar-cli/src/owner.rs
test -s host/Sources/PomarHostCore/TrialDiagnostic.swift
echo 'a20935575ab352e12963c97ca6ee5bcf0940e28fd9fe8d26de8b71011d2af051  testdata/artifact-stream-v1.txt' | shasum -a 256 -c -
python3 -B tools/attribution.py
test -x .githooks/pre-push
for file in AGENTS.md CONTRIBUTING.md CHANGELOG.md Makefile; do test -s "$file"; done
# CAP_SYS_ADMIN is granted to the share-check exec only. Any other exec that sets
# capabilities would widen the guest, so there must be exactly one assignment,
# and it must be the scoped helper in RustTrial.swift.
test "$(grep -rn 'config\.capabilities' host/Sources | wc -l | tr -d ' ')" = 1
grep -q 'config\.capabilities = caps' host/Sources/PomarHostCore/RustTrial.swift
echo 'PASS standalone source tree'
