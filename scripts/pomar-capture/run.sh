#!/bin/bash
set -u
umask 077
[ "$#" -eq 8 ] || { echo 'usage: run.sh ROOT STAGE JOB DT HOST_ID HEAD SOURCE_REF GO_DIR' >&2; exit 2; }
root=$1; stage=$2; job=$3; dt=$4; host_id=$5; head=$6; source_ref=$7; go_dir=$8
export ZEO_ROOT="$root"
case "$root:$stage:$job:$dt:$go_dir" in /*:/*:/*:/*:/*) ;; *) echo 'paths must be absolute' >&2; exit 2 ;; esac
for path in "$root" "$stage" "$job" "$dt" "$go_dir"; do case "$path" in *:*) echo 'colon in path is not supported' >&2; exit 2 ;; esac; done
[ "$(cd "$root" && pwd -P)" = "$root" ] && [ "$(cd "$stage" && pwd -P)" = "$stage" ] && [ "$(cd "$job" && pwd -P)" = "$job" ] || { echo 'paths must be physical canonical directories' >&2; exit 2; }
case "$stage/" in "$root/tmp/"*) ;; *) exit 2 ;; esac
case "$job/" in "$root/jobs/"*) ;; *) exit 2 ;; esac
job_id=${job##*/}
case "$job_id" in ''|*[!a-zA-Z0-9_.-]*) echo 'invalid job id' >&2; exit 2 ;; esac
case "$head" in *[!0-9a-f]*|'') echo 'head must be a full commit' >&2; exit 2 ;; esac
[ "${#head}" -eq 40 ] || { echo 'head must be a full commit' >&2; exit 2; }
case "$source_ref" in refs/heads/*) ;; *) echo 'source ref must be a branch' >&2; exit 2 ;; esac
git check-ref-format "$source_ref" >/dev/null || { echo 'invalid source ref' >&2; exit 2; }
[ -x "$dt" ] && [ -d "$go_dir" ] || { echo 'configured tool paths unavailable' >&2; exit 2; }
export TMPDIR=$root/tmp
rc=0
DT_HOST_LOCK_TIMEOUT_MIN=720 "$dt" --no-tips host-lock --job="$job_id" -- /bin/bash "$stage/host.sh" "$stage" "$job" "$host_id" "$head" "$source_ref" "$go_dir" > "$job/DT.log" 2>&1 || rc=$?
# Never delete on the worker; collect and verify the packet on the receiving host,
# then reconcile live helpers and remove the stage as a separate owner action.
if test -d "$stage/packet"; then
    if ! cp -R "$stage/packet" "$job/packet" || ! (cd "$job/packet" && shasum -a 256 -c SHA256SUMS); then
        echo 'packet copy or checksum failed' > "$job/PACKET-ERROR.txt"
        rc=3
    fi
else
    echo 'no packet' > "$job/PACKET-ERROR.txt"
    rc=3
fi
# Independent inventory after host runner and lock command have exited.  Keep
# outputs outside the stage and never interpret a failed scan as absence.
cd "$root/tmp" || rc=3
psrc=0
ps -axww -o pid=,uid=,lstart=,time=,command= > "$job/POST-PS.txt" 2> "$job/POST-PS.err" || psrc=$?
printf '%s\n' "$psrc" > "$job/POST-PS.exit"
if [ "$psrc" -ne 0 ]; then rc=3; fi
lsrc=0
/usr/bin/perl -e 'alarm 30; exec @ARGV or die $!' /usr/sbin/lsof -nP +D "$stage" > "$job/POST-LSOF.txt" 2> "$job/POST-LSOF.err" || lsrc=$?
printf '%s\n' "$lsrc" > "$job/POST-LSOF.exit"
if { [ "$lsrc" -ne 0 ] && [ "$lsrc" -ne 1 ]; } || [ -s "$job/POST-LSOF.err" ] || [ -s "$job/POST-LSOF.txt" ]; then rc=3; fi
# A status, even an empty result, is evidence for manual evaluation only.
(cd "$job" && shasum -a 256 POST-PS.txt POST-PS.err POST-PS.exit POST-LSOF.txt POST-LSOF.err POST-LSOF.exit > POST-SCAN.sha256) || rc=3
printf 'STAGE KEPT %s; reconcile before flush\n' "$stage" > "$job/STAGE.txt"
printf '%s\n' "$rc" > "$job/DT.exit"
exit "$rc"
