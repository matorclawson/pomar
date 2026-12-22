#!/bin/bash
# Exercise stage validation and publication with inert files, without signing.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
python3 -B tools/gate_parent.py
source tools/stage-release.sh
tmp=$(mktemp -d "$POMAR_TEST_TMP_ROOT/stage.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
kit="$tmp/input"
out="$tmp/output"
name=distribution
stage="$tmp/release 1"
app=0
mkdir "$kit" "$out" "$out/$name"
cp LICENSE NOTICE "$out/$name/"
(cd "$out/$name" && shasum -a 256 LICENSE NOTICE >SHA256SUMS)
echo '{}' >"$out/release.json"
echo inert >"$out/fixture.zip"
ln -s "$kit" "$tmp/link"
for bad in relative "$tmp/link" "$out/nested" "$kit/nested" "$tmp/../bad" "$tmp/missing/bad"; do
    if check_stage "$bad" "$out" "$kit" 2>/dev/null; then exit 1; fi
done
if [[ $(uname -s) != Darwin ]]; then
    ditto() { cp -R "$1" "$2"; }
    echo 'Using cp for fixture copies outside macOS'
fi
stage_release
cmp "$out/release.json" "$stage/release.json"
if check_stage "$stage" "$out" "$kit" 2>/dev/null; then exit 1; fi
for f in LICENSE NOTICE; do
    : >"$stage/$name/$f"
    if check_attribution "$stage/$name"; then exit 1; fi
    cp "$f" "$stage/$name/"
done
echo 'PASS stage validation, attribution and inert release copy'
