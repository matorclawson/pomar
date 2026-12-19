#!/bin/bash
# Native gate. Only creates and removes its own empty, newly allocated test volume.
set -euo pipefail
[[ $(uname -sm) == 'Darwin arm64' ]] || { echo 'Requires Apple Silicon' >&2; exit 2; }
umask 077
p=${1:?absolute path to kit pomar}
[[ "$p" == /* && $("$p" version) == *" slice19" ]] || exit 2
source "$(dirname "$0")/gate-root.sh"
parent=$(gate_root "$p")
export TMPDIR="$parent" TMP="$parent" TEMP="$parent"
export POMAR_VENUE="$parent/venue"
echo "Private test directory $parent"
"$p" venue init >/dev/null
"$p" volume create -id apfscheck -size-mib 256 >/dev/null
mnt="$POMAR_VENUE/volumes/apfscheck/mnt"
[[ $(stat -f %d "$mnt") != "$(stat -f %d "$POMAR_VENUE")" ]]
if "$p" volume create -id apfscheck -size-mib 256 >/dev/null 2>&1;then exit 1;fi
"$p" venue classify -kind volume -id apfscheck -class cache >/dev/null
"$p" venue status >/dev/null
"$p" volume rm -id apfscheck >/dev/null
[[ ! -e "$mnt" && ! -e "$POMAR_VENUE/volumes/apfscheck" ]]
"$p" venue status >/dev/null
echo 'PASS private APFS mount, duplicate refusal, classification, detach and removal'
