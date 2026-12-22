#!/bin/bash
# Sourced by package-macos.sh. The caller has set -euo pipefail and umask 077.
check_attribution() {
    local file
    for file in LICENSE NOTICE; do
        [[ -s $1/$file && -f $1/$file && ! -L $1/$file ]] || return 1
        cmp "$file" "$1/$file" || return 1
    done
}
check_stage() {
    python3 -B - "$1" "$2" "$3" <<'PY'
import os, sys
from pathlib import Path
raw, out, kit = sys.argv[1:]
p = Path(raw)
if (not p.is_absolute() or p.name in ("", ".", "..") or os.path.lexists(raw)
        or not p.parent.is_dir() or str(p.parent.resolve(strict=True) / p.name) != raw
        or any(ord(c) < 32 for c in raw)):
    raise SystemExit("expected a new absolute stage directory under a canonical parent")
for root in (Path(out).resolve(), Path(kit).resolve()):
    a, b = str(p).casefold(), str(root).casefold()
    if os.path.commonpath([a, b]) in (a, b):
        raise SystemExit("release paths overlap")
PY
}
stage_release() {
    local item
    check_stage "$stage" "$out" "$kit"
    mkdir -m 700 "$stage"
    # Publish release.json only after verification. Never remove uncertain state.
    for item in "$out"/*; do
        [[ $item != "$out/release.json" ]] || continue
        ditto "$item" "$stage/${item##*/}"
    done
    check_attribution "$stage/$name"
    (cd "$stage/$name" && shasum -a 256 -c SHA256SUMS >/dev/null)
    if ((app)); then
        check_attribution "$stage/Pomar.app/Contents/Resources/kit"
        codesign --verify --deep --strict "$stage/Pomar.app"
    fi
    for item in "$out"/*; do
        if [[ -f $item && $item != "$out/release.json" ]]; then
            cmp "$item" "$stage/${item##*/}"
        fi
    done
    cp "$out/release.json" "$stage/release.json"
}
