#!/bin/bash
# Opt-in Apple VZ gate. Synthetic harness only. Keep the private venue for inspection.
set -euo pipefail
umask 077
[[ $(uname -sm) == 'Darwin arm64' && $# == 3 && $3 == --create-workspace ]] || exit 2
p=$1
[[ $p == /* && $("$p" version) == *" slice19" && $2 == /* ]] || exit 2
source "$(dirname "$0")/gate-root.sh"
t=$(gate_root "$p")
export TMPDIR="$t" TMP="$t" TEMP="$t"
export POMAR_VENUE="$t/v"
echo "Private retained gate at $t"
get(){ /usr/bin/plutil -extract "$1" raw -o - "$2"; }
[[ $(get agent "$2") == agy ]]
cat >"$t/agy" <<'FIXTURE'
#!/bin/sh
set -eu
test "$(id -u)" = 1000
test "$PWD" = /work
test "$HOME" = /pomar/job
test "$AGY_CLI_DISABLE_AUTO_UPDATE" = true
if test -f "$HOME/.pomar11" && test -f /work/.pomar11; then
    test "$(cat "$HOME/.pomar11")" = HOME11
    test "$(cat /work/.pomar11)" = WORK11
    echo RETAINED11
else
    set -C
    echo HOME11 > "$HOME/.pomar11"
    echo WORK11 > /work/.pomar11
    echo FIRST11
fi
exec cat
FIXTURE
COPYFILE_DISABLE=1 tar --format=ustar -czf "$t/agent.tgz" -C "$t" agy
cp "$2" "$t/profile.json"
chmod 600 "$t/profile.json"
plutil -replace codexArchive -string "$t/agent.tgz" "$t/profile.json"
plutil -replace codexArchiveSHA256 -string "$(shasum -a 256 "$t/agent.tgz" | awk '{print $1}')" "$t/profile.json"
plutil -replace allowedHosts -json '[]' "$t/profile.json"
plutil -convert json "$t/profile.json"
"$p" venue init -disk-percent "${POMAR_TEST_DISK_PERCENT:-85}" >/dev/null
if "$p" seat profile demo --config "$t/profile.json" 2>/dev/null;then exit 1;fi
"$p" seat profile demo --config "$t/profile.json" --create-workspace >"$t/created"
"$p" seat profile demo >/dev/null
disk="$POMAR_VENUE/retained/demo/workspace.ext4"
inode=$(stat -f %i "$disk")
trap '"$p" seat stop demo >/dev/null || echo "STOP UNCONFIRMED" >&2' EXIT
for phase in FIRST11 RETAINED11;do
    "$p" seat up demo >"$t/$phase"
    "$p" session health demo >/dev/null
    if "$p" seat up demo >/dev/null 2>&1;then exit 1;fi
    if [[ $phase == RETAINED11 ]];then
        [[ $(get session "$t/FIRST11") == "$(get session "$t/RETAINED11")" ]]
        [[ $(get incarnation "$t/FIRST11") != "$(get incarnation "$t/RETAINED11")" ]]
        if "$p" session stop demo --incarnation "$(get incarnation "$t/FIRST11")" >/dev/null 2>&1;then exit 1;fi
    fi
    for i in {1..50};do
        if "$p" session screen demo | grep -q "$phase";then break;fi
        sleep .1
    done
    "$p" session screen demo | grep -q "$phase"
    printf 'SYNTHETIC11\r' | "$p" session send demo
    "$p" seat stop demo >"$t/stopped"
    [[ $(get clean "$t/stopped") == true && $(stat -f %i "$disk") == "$inode" ]]
    "$p" status >"$t/ledger"
    [[ $(get reserved.cpus "$t/ledger") == 0 && $(get reserved.memory "$t/ledger") == 0 ]]
    [[ $(get reserved.disk "$t/ledger") == "$(( $(stat -f %b "$disk") * 512 ))" ]]
    echo "PASS $phase, positive VM stop, compute released and disk retained"
done
trap - EXIT
