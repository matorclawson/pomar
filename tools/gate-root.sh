# Source from a gate with umask 077 and set -euo pipefail.
gate_root() {
    local p=$1 root=${POMAR_TEST_TMP_ROOT:?set an approved owner-private scratch parent} child
    python3 -B "$(dirname "${BASH_SOURCE[0]}")/gate_parent.py" || return 1
    child=$(mktemp -d "$root/p19.XXXXXX") || return 1
    if ! "$p" seat check-root -actor rust-seat --scratch-root "$child" >/dev/null; then
        rmdir "$child"
        return 1
    fi
    printf '%s\n' "$child"
}
