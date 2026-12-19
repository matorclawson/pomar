#!/bin/bash
# Invoke under the operator's existing dt host lock. This script never acquires or replaces that lock.
set -euo pipefail
umask 077
[[ $(uname -sm) == "Darwin arm64" && $# == 4 && $1 == /* && $2 == /* ]] || exit 2
[[ ${POMAR_TEST_TMP_ROOT:?} == /Users/Shared/zeo/tmp ]] || exit 2
kit=$1
profile=$2
kit_pin=$3
profile_pin=$4
cd "$(dirname "$0")/.."
verify_inputs(){
    [[ $(shasum -a 256 "$kit/trial.sha256" | awk '{print $1}') == "$kit_pin" ]] || return 1
    [[ $(shasum -a 256 "$profile" | awk '{print $1}') == "$profile_pin" ]] || return 1
    (cd "$kit" && shasum -a 256 -c trial.sha256 >/dev/null) || return 1
    cmp artifacts/pomar-guestd-aarch64 "$kit/guestd" || return 1
    codesign --verify --strict "$kit/pomar" || return 1
    codesign --verify --strict "$kit/pomar-host" || return 1
}
verify_inputs
p="$kit/pomar"
source tools/gate-root.sh
t=$(gate_root "$p")
export TMPDIR="$t" TMP="$t" TEMP="$t"
printf 'Private evidence directory %s\n' "$t" >&2
gate(){
    local name=$1 code=0
    shift
    verify_inputs
    "$@" >"$t/$name.private" 2>&1 || code=$?
    printf '{"gate":"%s","exit":%d}\n' "$name" "$code"
    return "$code"
}
gate layout bash tools/check-host-layout.sh "$p"
gate custody python3 -B tools/check-vault.py "$p"
gate mcp python3 -B tools/check-mcp.py "$p"
gate ci env POMAR_AUDIT_RECEIPT="$t/ci.json" bash tools/check-ci.sh "$p" "$profile"
gate headless env POMAR_AUDIT_RECEIPT="$t/headless.json" bash tools/check-headless.sh "$p" "$profile"
verify_inputs
python3 -B tools/gate_audit.py summary "$p" "$t" "$kit_pin" "$profile_pin"
