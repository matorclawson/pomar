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
echo "Private CI gate at $t"
get(){ /usr/bin/plutil -extract "$1" raw -o - "$2"; }
cpu=$(get cpus "$cfg")
memory=$(get memoryBytes "$cfg")
"$p" venue init -cpus "$((2*cpu))" -memory-mib "$(((2*memory+1048575)/1048576))" -disk-percent "${POMAR_TEST_DISK_PERCENT:-85}" >/dev/null
"$p" attempt signing-key >"$t/key"
ids=()
cleanup(){
    for id in "${ids[@]}";do
        "$p" attempt stop "$id" >/dev/null || echo "Inspect attempt $id before cleanup" >&2
    done
}
start(){
    id=$("$p" run --config "$cfg" "$@")
    ids+=("$id")
}
start --timeout 360 -- /bin/sh -ec 'echo private > /work/.fork12; sleep 300'
a=$id
trap cleanup EXIT
running(){
    for i in {1..600};do
        "$p" attempt progress "$1" >"$t/state"
        case $(get phase "$t/state") in
            running) return 0 ;;
            starting|preparing|booting) sleep .25 ;;
            *) return 1 ;;
        esac
    done
    return 1
}
running "$a"
start --output check.txt -- /bin/sh -ec 'test "$(id -u)" = 1000; test ! -e /work/.fork12; test -d /work/.git; echo NO_RAW_OUTPUT_12; echo POMAR_CI test; echo verified > "$POMAR_OUTPUTS/check.txt"; sleep 45'
b=$id
running "$b"
# Active CI attempts reserve 256 MiB of growth and 16 MiB of export each.
"$p" jobs >"$t/jobs"
"$p" status >"$t/status"
[[ $(get disk_promised_bytes "$t/status") == "$((2*272*1024*1024))" ]]
[[ $(get reserved.cpus "$t/status") == "$((cpu*2))" ]]
if "$p" attempt start --config "$cfg" -- /bin/true >"$t/contender" 2>"$t/denial";then
    ids+=("$(cat "$t/contender")")
    exit 1
fi
grep -q 'insufficient capacity' "$t/denial"
"$p" attempt stop "$a" >"$t/stop"
[[ $(get phase "$t/stop") == cancelled && $(get vm_stopped "$t/stop") == true && $(get remaining "$t/stop") == 0 ]]
echo 'PASS parallel CPU admission, refusal, cancellation and zero workers'
"$p" wait "$b" >"$t/done"
[[ $(get phase "$t/done") == passed && $(get remaining "$t/done") == 0 && $(get vm_stopped "$t/done") == true ]]
"$p" logs "$b" >"$t/log"
if grep -q NO_RAW_OUTPUT_12 "$t/log"; then exit 1; fi
grep -Fq '"stdout_events":["test"]' "$t/log"
"$p" attempt pins "$b" >"$t/pins"
"$p" attempt artifact-set "$b" >"$t/artifacts"
"$p" attempt output "$b" check.txt >"$t/check"
[[ $(cat "$t/check") == verified ]]
"$p" attempt result "$b" >"$t/result"
mkdir "$t/files"
cp "$t/check" "$t/files/check.txt"
verify(){ env -u POMAR_VENUE "$p" result verify "$1" --key "$t/key" --artifacts "$t/files"; }
verify "$t/result"
sed 's/"passed"/"failed"/' "$t/result" >"$t/changed"
if verify "$t/changed" >/dev/null 2>&1;then exit 1;fi
echo altered >"$t/files/check.txt"
if verify "$t/result" >/dev/null 2>&1;then exit 1;fi
cp "$t/check" "$t/files/check.txt"
echo 'PASS successful command, guest export, bounded log, offline result and artifact tamper checks'
start -- /bin/sh -c 'exit 7'
if "$p" attempt wait "$id" >"$t/failure" 2>/dev/null;then exit 1;fi
[[ $(get vm_stopped "$t/failure") == true && $(get exit "$t/failure") == 7 && $(get remaining "$t/failure") == 0 && $(get phase "$t/failure") == failed ]]
"$p" attempt result "$id" >"$t/failed-result"
"$p" result verify "$t/failed-result" --key "$t/key"
start --output unsafe -- /bin/sh -ec 'ln -s /etc/passwd "$POMAR_OUTPUTS/unsafe"'
if "$p" wait "$id" >"$t/rejected" 2>/dev/null;then exit 1;fi
[[ $(get phase "$t/rejected") == error && $(get vm_stopped "$t/rejected") == true ]]
if "$p" attempt result "$id" >/dev/null 2>&1;then exit 1;fi
audit=$(dirname "$0")/gate_audit.py
if [[ -n ${POMAR_AUDIT_RECEIPT:-} ]]; then
    python3 -B "$audit" ci "$POMAR_AUDIT_RECEIPT" "${ids[@]}"
fi
trap - EXIT
for id in "${ids[@]}";do
    [[ ! -e "$POMAR_VENUE/attempts/$id/vm" ]]
    "$p" attempt rm "$id"
    [[ ! -e "$POMAR_VENUE/attempts/$id" ]]
done
"$p" status >"$t/closed"
for k in reserved.cpus reserved.memory reserved.disk unaccounted;do [[ $(get "$k" "$t/closed") == 0 ]];done
if [[ -n ${POMAR_AUDIT_RECEIPT:-} ]]; then
    python3 -B "$audit" close "$POMAR_AUDIT_RECEIPT" "$p"
fi
verify "$t/result"
echo 'PASS signed failure, rejected symlink, closed forks, zero reservations and portable result after removal'
