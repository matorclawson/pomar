#!/bin/bash
# Real Apple VZ, isolated venue and approved offline profile. No vendor or external network.
set -euo pipefail
umask 077
[[ $(uname -sm) == "Darwin arm64" && $# == 2 ]] || exit 2
p=$1
cfg=$2
[[ "$p" == /* && "$cfg" == /* && $("$p" version) == *" slice19" ]] || exit 2
source "$(dirname "$0")/gate-root.sh"
t=$(gate_root "$p")
export TMPDIR="$t" TMP="$t" TEMP="$t"
export POMAR_VENUE="$t/v"
echo "Private headless fixture gate at $t"
get(){ /usr/bin/plutil -extract "$1" raw -o - "$2"; }
cpu=$(get cpus "$cfg")
memory=$(get memoryBytes "$cfg")
"$p" venue init -cpus "$((2*cpu))" -memory-mib "$(((2*memory+1048575)/1048576))" -disk-percent "${POMAR_TEST_DISK_PERCENT:-85}" >/dev/null
python3 -B "$(dirname "$0")/../examples/headless_policy_demo.py" "$p" "$POMAR_VENUE" "$cfg"
