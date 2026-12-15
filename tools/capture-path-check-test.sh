#!/bin/sh
# Exercise the path guard on isolated fixture trees.
set -eu
case "${TMPDIR:-}" in /*) ;; *) echo 'set absolute TMPDIR' >&2; exit 2 ;; esac
scratch=$(mktemp -d "$TMPDIR/pomar-capture-path.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT HUP INT TERM
mkdir "$scratch/tool"
printf '%s\n' 'root is provided by the caller' > "$scratch/tool/sample"
sh tools/capture-path-check.sh "$scratch/tool" >/dev/null
for segment in Users Volumes srv; do
    printf '/%s/%s\n' "$segment" private > "$scratch/tool/sample"
    if sh tools/capture-path-check.sh "$scratch/tool" >/dev/null 2>&1; then echo 'capture path check accepted a host path' >&2; exit 1; fi
done
printf '%s\n' safe > "$scratch/tool/sample"
ln -s sample "$scratch/tool/link"
if sh tools/capture-path-check.sh "$scratch/tool" >/dev/null 2>&1; then echo 'capture path check accepted a link' >&2; exit 1; fi
echo 'PASS capture path guard fixtures'
