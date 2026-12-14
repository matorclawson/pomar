#!/bin/sh
# Run the README quick start exactly as written, in an empty directory with
# empty Go caches, as a first-time visitor would, and check that it finishes
# within five minutes and prints what the README says it prints.
#
#   tools/quickstart-check.sh [SOURCE]
#
# SOURCE replaces the README's clone URL, to test a branch or a local checkout
# before it is published. The commands come from the block between the
# quickstart markers in README.md, so the README and this check cannot drift.
# It needs the network (git clone, Go modules) and Go on PATH; it starts no VM.
set -eu

readme=${README:-README.md}
limit=${QUICKSTART_LIMIT_SECONDS:-300}
url=https://github.com/rodriveracom/pomar.git

block=$(awk '/<!-- quickstart:begin -->/ { on = 1; next } /<!-- quickstart:end -->/ { on = 0 } on' "$readme" |
    sed -n '/^```sh$/,/^```$/p' | sed '1d;$d')
[ -n "$block" ] || { echo "quickstart-check: no quick start block between the markers in $readme" >&2; exit 1; }
printf '%s\n' "$block" | grep -qF "git clone $url" ||
    { echo "quickstart-check: the quick start does not clone $url" >&2; exit 1; }
if [ $# -gt 0 ]; then
    # Keep SOURCE as a positional argument: it is data, never shell code or
    # a sed replacement, even when it contains spaces or metacharacters.
    block=$(printf '%s\n' "$block" | sed 's#git clone https://github[.]com/rodriveracom/pomar[.]git#git clone -- "$1" pomar#')
fi

case "${TMPDIR:-}" in
/*) ;;
*) echo "quickstart-check: set TMPDIR to an absolute scratch directory" >&2; exit 1 ;;
esac
scratch=$(mktemp -d "$TMPDIR/pomar-quickstart.XXXXXXXX")
trap 'chmod -R u+w "$scratch" 2>/dev/null; rm -rf "$scratch"' EXIT HUP INT TERM
mkdir "$scratch/work"

# A visitor's caches start empty; their Go and git do not read our settings.
transcript="$scratch/transcript"
start=$(date +%s)
rc=0
(
    cd "$scratch/work"
    GOPATH="$scratch/gopath" GOCACHE="$scratch/gocache" GOFLAGS= GOENV=off GOTOOLCHAIN=local GOTELEMETRY=off \
        GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null \
        sh -ec "$block" quickstart "${1:-}"
) > "$transcript" 2>&1 || rc=$?
seconds=$(( $(date +%s) - start ))

sed 's/^/  | /' "$transcript"
fail() { echo "quickstart-check: FAIL: $1 (${seconds}s)" >&2; exit 1; }
[ "$rc" = 0 ] || fail "a quick start command exited $rc"
[ "$seconds" -le "$limit" ] || fail "took longer than ${limit}s"
grep -Eq '^pomar [0-9]+\.[0-9]+\.[0-9]+' "$transcript" || fail "no 'pomar VERSION' line"
grep -q '"command_exit_codes"' "$transcript" || fail "no JSON command catalog preview"
echo "quickstart-check: PASS in ${seconds}s (limit ${limit}s)"
