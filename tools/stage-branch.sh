#!/bin/bash
# Intentionally replace the complete tracked tree in a new review worktree.
set -euo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR
cd "$(dirname "$0")/.."
repo=$(cd "${1:?absolute original repository}" && pwd -P)
rev=$(git -C "$repo" rev-parse --verify 'refs/remotes/origin/main^{commit}')
test "$rev" = ad2edfbb25f0cf220573c33149d04e0fc18c2552 || { echo 'Upstream drift. Review before replacing the tree.';exit 1; }
bash tools/check-tree.sh
shasum -a 256 -c SHA256SUMS >/dev/null
if [[ ${2:-} == --dry-run && $# == 2 ]]; then echo 'PASS. Full tree replacement will be staged in a new sibling only.';exit;fi
[[ $# == 4 && $2 == --apply && $3 == review/* && $4 == /* && ! -e $4 && ! -L $4 ]] || exit 2
parent=$(cd "$(dirname "$4")" && pwd -P)
test "$parent" = "$(dirname "$repo")"
git check-ref-format "refs/heads/$3"
git -C "$repo" worktree add --no-checkout -b "$3" "$4" "$rev"
git -C "$4" read-tree --empty
while IFS= read -r line; do
    f=${line#*  }
    case "$f" in /*|../*|*/../*|.git/*) exit 2;;esac
    mkdir -p "$4/$(dirname "$f")"
    cp "$f" "$4/$f"
done <SHA256SUMS
cp SHA256SUMS "$4/"
(cd "$4"; shasum -a 256 -c SHA256SUMS >/dev/null; bash tools/check-tree.sh; git add -f .; git diff --cached --shortstat)
echo 'Inspect all staged deletions and additions before any commit. No push or merge performed.'
