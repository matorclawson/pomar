#!/bin/bash
# Synthetic test payload for offline disposable guest tests only.
set -euo pipefail
umask 077
out=${1:?Pass a new absolute output directory}
[[ "$out" == /* ]] || exit 2
mkdir -m 700 "$out"
src=$(cd "$(dirname "$0")/.." && pwd -P)
mkdir -p "$out/tree/bin"
cp "$src/testdata/agy-fixture.sh" "$out/tree/bin/agy"
export COPYFILE_DISABLE=1
tar -C "$out/tree" -czf "$out/synthetic-agy.tar.gz" bin/agy
shasum -a 256 "$out/synthetic-agy.tar.gz"
