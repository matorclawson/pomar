#!/bin/bash
set -euo pipefail
umask 077
p=${1:?path to kit pomar}
[[ $("$p" version) == *' slice19' ]]
source "$(dirname "$0")/gate-root.sh"
t=$(gate_root "$p")
trap 'rm -f "$t/alias" "$t/seat.lock"; rmdir "$t/child" "$t" 2>/dev/null || true' EXIT
ok(){ "$p" seat check-root -actor rust-seat --scratch-root "$1" >/dev/null; }
deny(){ if ok "$1" 2>/dev/null; then echo 'unexpected admission' >&2; exit 1; fi; }
ok "$t"
for root in /Users/Shared /Users/Shared/zeo/tmp /Users/Shared/zeo/jobs /Users/Shared/zeo/state; do deny "$root"; done
mkdir "$t/child"
ok "$t/child"
ln -s "$t/child" "$t/alias"
deny "$t/alias"
deny "$t/child/../child"
POMAR_HOME="$t/alias" deny "$t/child"
POMAR_ROOT="$t" deny "$t/child"
POMAR_VENUE="$t/child" deny "$t/child"
chmod 755 "$t/child"
deny "$t/child"
chmod 700 "$t/child"
touch "$t/seat.lock"
deny "$t/child"
rm "$t/seat.lock" "$t/alias"
rmdir "$t/child"
long="$t/$(printf '%0104d' 0)"
mkdir "$long"
deny "$long"
rmdir "$long"
ok "$t"
rmdir "$t"
trap - EXIT
echo 'PASS scratch custody, aliases, markers, socket length, protected roots and cleanup'
