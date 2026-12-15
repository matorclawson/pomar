#!/bin/bash
# Private-manager VM demo; this is not the README signed-result sequence.
# Inside the configured DT host lock. Stops at or above the 85% fill guard.
set -euo pipefail
umask 077
[ "$#" -eq 6 ] || { echo 'usage: host.sh STAGE JOB HOST_ID HEAD SOURCE_REF GO_DIR' >&2; exit 2; }
stage=$1; job=$2; host_id=$3; head=$4; source_ref=$5; go_dir=$6
: "${ZEO_ROOT:?set ZEO_ROOT to the approved root}"
case "$ZEO_ROOT:$stage:$job:$go_dir" in /*:/*:/*:/*) ;; *) echo 'paths must be absolute' >&2; exit 2 ;; esac
for path in "$ZEO_ROOT" "$stage" "$job" "$go_dir"; do case "$path" in *:*) echo 'colon in path is not supported' >&2; exit 2 ;; esac; done
[ "$(cd "$ZEO_ROOT" && pwd -P)" = "$ZEO_ROOT" ] && [ "$(cd "$stage" && pwd -P)" = "$stage" ] && [ "$(cd "$job" && pwd -P)" = "$job" ] || { echo 'paths must be physical canonical directories' >&2; exit 2; }
case "$stage/" in "$ZEO_ROOT/tmp/"*) ;; *) echo 'stage must be under the root tmp directory' >&2; exit 2 ;; esac
case "$job/" in "$ZEO_ROOT/jobs/"*) ;; *) echo 'job must be under the root jobs directory' >&2; exit 2 ;; esac
case "$head" in *[!0-9a-f]*|'') echo 'head must be a full commit' >&2; exit 2 ;; esac
[ "${#head}" -eq 40 ] || { echo 'head must be a full commit' >&2; exit 2; }
case "$source_ref" in refs/heads/*) ;; *) echo 'source ref must be a branch' >&2; exit 2 ;; esac
git check-ref-format "$source_ref" >/dev/null || { echo 'invalid source ref' >&2; exit 2; }
cd "$stage"; p="$stage/packet"
mkdir "$p" tmp go-cache go-mod swift-cache swift-config swift-security module-cache xdg-cache bin data
finish() {
    local result=$?; trap - EXIT
    printf '%s\n' "$result" > "$p/CAPTURE-BEFORE-CLEANUP.exit"
    local monitor_done=1 n
    if [ -n "${mon:-}" ]; then
        kill -TERM "$mon" 2>/dev/null || true
        monitor_done=0
        for n in $(seq 1 75); do
            if ! kill -0 "$mon" 2>/dev/null; then
                local monitor_rc=0
                wait "$mon" 2>/dev/null || monitor_rc=$?
                printf '%s\n' "$monitor_rc" > "$p/MONITOR-EXIT.txt"
                [ "$monitor_rc" -eq 0 ] || result=3
                monitor_done=1; break
            fi
            sleep 1
        done
    fi
    if [ "$monitor_done" -eq 1 ] && [ -d "$stage/observations" ]; then
        tar -czf "$p/OBSERVATIONS.tar.gz" -C "$stage" observations || result=3
    elif [ "$monitor_done" -ne 1 ]; then
        echo 'monitor still active; observations not archived, stage retained' > "$p/MONITOR-HOLD.txt"
        result=3
    fi
    # The reconcile endpoint is a startup snapshot, not a current process
    # scan. Keep attempts and state until an independent teardown procedure
    # verifies identities and VM departure; do not report cleanup success.
    if [ -n "${mgr:-}" ]; then
        for id in warmup hello-1; do
            local stop_rc=0 wait_rc=0 get_rc=0
            pomar attempt stop -id "$id" > "$p/CLEANUP-$id-stop.json" 2> "$p/CLEANUP-$id-stop.err" || stop_rc=$?
            printf '%s\n' "$stop_rc" > "$p/CLEANUP-$id-stop.exit"
            # A wait is a read of the original ID, never another admission.
            pomar attempt wait -id "$id" -timeout 2m > "$p/CLEANUP-$id-wait.json" 2> "$p/CLEANUP-$id-wait.err" || wait_rc=$?
            printf '%s\n' "$wait_rc" > "$p/CLEANUP-$id-wait.exit"
            pomar attempt get -id "$id" > "$p/CLEANUP-$id.json" 2> "$p/CLEANUP-$id.err" || get_rc=$?
            printf '%s\n' "$get_rc" > "$p/CLEANUP-$id.exit"
        done
        local list_rc=0
        pomar attempt list > "$p/CLEANUP-attempts.json" 2> "$p/CLEANUP-attempts.err" || list_rc=$?
        printf '%s\n' "$list_rc" > "$p/CLEANUP-attempts.exit"
        local before_rc=0
        ps -axww -o pid=,uid=,lstart=,time=,command= > "$p/PROCESSES-BEFORE-EXIT.txt" 2> "$p/PROCESSES-BEFORE-EXIT.err" || before_rc=$?
        printf '%s\n' "$before_rc" > "$p/PROCESSES-BEFORE-EXIT.code"
        printf '%s\n' "$mgr" > "$p/CLEANUP-manager.pid"
        kill -TERM "$mgr" 2>/dev/null || true
        local manager_done=0 scanrc=0
        for n in $(seq 1 30); do
            if ! kill -0 "$mgr" 2>/dev/null; then manager_done=1; break; fi
            sleep 1
        done
        if [ "$manager_done" -eq 1 ]; then
            local manager_rc=0
            wait "$mgr" 2>/dev/null || manager_rc=$?
            printf '%s\n' "$manager_rc" > "$p/MANAGER-EXIT.txt"
        else
            echo 'manager still alive after 30s; state retained' > "$p/MANAGER-STILL-ALIVE.txt"
        fi
        ps -axww -o pid=,uid=,lstart=,time=,command= > "$p/PROCESSES-AFTER-EXIT.txt" 2> "$p/PROCESSES-AFTER-EXIT.err" || scanrc=$?
        printf '%s\n' "$scanrc" > "$p/PROCESSES-AFTER-EXIT.code"
        # Keep scan output outside the stage and leave the stage cwd before
        # scanning so our own output and cwd do not manufacture a match.
        local scanbase="$job/LSOF"
        cd "$ZEO_ROOT/tmp" || result=3
        scanrc=0
        /usr/bin/perl -e 'alarm 30; exec @ARGV or die $!' /usr/sbin/lsof -nP +D "$stage" > "$scanbase.out" 2> "$scanbase.err" || scanrc=$?
        printf '%s\n' "$scanrc" > "$scanbase.code"
        cp "$scanbase.out" "$scanbase.err" "$scanbase.code" "$p/" || result=3
        echo 'UNCONFIRMED: state retained; independently reconcile helpers and VM before flush.' > "$p/CLEANUP-HOLD.txt"
        result=3
    fi
    du -sk "$stage/data" > "$p/DATA-ROOT-KB-AT-END.txt" 2>&1 || true
    df -k "$stage" > "$p/DF-END.txt" 2>&1 || true
    printf '%s\n' "$result" > "$p/EXIT.txt"; date -u +%FT%TZ > "$p/END.txt"
    (cd "$p" && find . -type f ! -name SHA256SUMS -print | LC_ALL=C sort | xargs shasum -a 256 > SHA256SUMS) || result=1
    exit "$result"
}
trap finish EXIT
test "$(hostname -s):$(uname -m)" = "$host_id"
date -u +%FT%TZ > "$p/START.txt"
df -k "$stage" > "$p/DF-START.txt"
fill=$(df -k "$stage" | awk 'NR==2{gsub("%","",$5); print $5}')
case "$fill" in ''|*[!0-9]*) echo 'unreadable fill level' > "$p/STOPPED.txt"; exit 4 ;; esac
if [ "$fill" -gt 100 ]; then echo 'invalid fill level' > "$p/STOPPED.txt"; exit 4; fi
if [ "$fill" -ge 85 ]; then echo "volume at ${fill}%, at or over the 85% guard; nothing run" > "$p/STOPPED.txt"; exit 4; fi
export PATH="$stage/bin:$go_dir:/usr/bin:/bin:/usr/sbin:/sbin"
export TMPDIR="$stage/tmp" GOCACHE="$stage/go-cache" GOMODCACHE="$stage/go-mod"
export CLANG_MODULE_CACHE_PATH="$stage/module-cache" SWIFT_MODULECACHE_OVERRIDE="$stage/module-cache" XDG_CACHE_HOME="$stage/xdg-cache"
export GOTOOLCHAIN=local GOFLAGS=-mod=readonly GOMAXPROCS=2 GOENV=off GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
{ hostname -s; uname -sm; sw_vers; go version; swift --version; sysctl -n hw.model hw.memsize hw.ncpu; } > "$p/TOOLS.txt" 2>&1
sw=(--cache-path "$stage/swift-cache" --config-path "$stage/swift-config" --security-path "$stage/swift-security")
git init -q --template= source
git -C source fetch -q "$stage/source.bundle" "$source_ref:refs/heads/exact"
git -C source checkout -q --detach exact
git -C source rev-parse HEAD > "$p/SOURCE.txt"; test "$(cat "$p/SOURCE.txt")" = "$head"
( cd source && swift build --package-path host --jobs 2 --force-resolved-versions "${sw[@]}" ) > "$p/SWIFT-BUILD.log" 2>&1
host_bin=$(cd source && swift build --package-path host --jobs 2 "${sw[@]}" --show-bin-path)/pomar-host
VERSION=$(git -C source rev-parse --short=12 HEAD)
( cd source && go build -p 2 -ldflags "-X main.version=0.0.0-dev+$VERSION" -o "$stage/bin/pomar" ./cmd/pomar ) > "$p/GO-BUILD.log" 2>&1
cp "$host_bin" "$stage/bin/pomar-host"
codesign --force --sign - --identifier io.github.rodriveracom.pomar.pomar-host --entitlements source/host/pomar-host.entitlements "$stage/bin/pomar-host"
( cd source && CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go build -p 2 -trimpath -ldflags=-s -o "$stage/bin/pomar-shim-linux-arm64" ./cmd/pomar-shim ) >> "$p/GO-BUILD.log" 2>&1
unset POMAR_SOCKET
export POMAR_DATA_ROOT="$stage/data"
pomar server prepare -root "$stage/data" > "$p/SERVER-PREPARE.log" 2>&1 || { echo "server prepare failed" > "$p/STOPPED.txt"; exit 3; }
pomar server kernel -root "$stage/data" > "$p/SERVER-KERNEL.log" 2>&1 || { echo "server kernel failed" > "$p/STOPPED.txt"; exit 3; }
ksum=$(grep -Eo '[0-9a-f]{64}' "$p/SERVER-KERNEL.log" | tail -1); test -n "$ksum"
pomar server start -root "$stage/data" -kernel-sha256 "$ksum" -class-name ci -class-concurrency 1 -class-job-user > "$p/SERVER.log" 2>&1 &
mgr=$!
ps -p "$mgr" -o pid=,uid=,lstart=,command= > "$p/MANAGER-IDENTITY.txt"
ready=0
for i in $(seq 1 60); do if pomar status > "$p/STATUS.json" 2>"$p/STATUS.err"; then ready=1; break; fi; sleep 2; done
if [ "$ready" -ne 1 ]; then echo "manager did not become ready" > "$p/STOPPED.txt"; exit 3; fi
# Sample attempt identities and the OS process table during the admission
# window. These observations support, but do not establish, teardown: any
# sampling error, missed link or ambiguous VM is a mandatory manual hold.
mkdir "$stage/observations"
monitor() {
    trap 'return 0' TERM INT
    for n in $(seq 1 900); do
        date -u +%FT%TZ > "$stage/observations/$n.time"
        if ! pomar attempt list > "$stage/observations/$n.attempts.json" 2> "$stage/observations/$n.attempts.err"; then
            printf 'failed\n' > "$stage/observations/$n.attempts-failed"; return 1
        fi
        if ! ps -axww -o pid=,uid=,lstart=,time=,command= > "$stage/observations/$n.ps" 2> "$stage/observations/$n.ps.err"; then
            printf 'failed\n' > "$stage/observations/$n.ps-failed"; return 1
        fi
        if [ "$n" -eq 1 ]; then date -u +%FT%TZ > "$stage/observations/READY"; fi
        sleep 2
    done
    printf 'sample window exhausted\n' > "$stage/observations/EXHAUSTED"
    return 1
}
monitor & mon=$!
monitor_ready=0
for n in $(seq 1 20); do
    if [ -f "$stage/observations/READY" ] && kill -0 "$mon" 2>/dev/null; then monitor_ready=1; break; fi
    if ! kill -0 "$mon" 2>/dev/null; then break; fi
    sleep 1
done
if [ "$monitor_ready" -ne 1 ]; then echo 'monitor did not produce a successful initial sample' > "$p/STOPPED.txt"; exit 3; fi
cp "$stage/observations/READY" "$p/MONITOR-READY.txt"
# Warm-up: builds the class's base once. Not captured; its time is recorded.
t0=$(python3 -c 'import time;print(time.time())')
kill -0 "$mon" 2>/dev/null || { echo 'monitor exited before warmup' > "$p/STOPPED.txt"; exit 3; }
date -u +%FT%TZ > "$p/WARMUP-INTENT.txt"
pomar run -wait -id warmup -class ci -- /bin/true > "$p/WARMUP.out" 2>&1 || { echo "warm-up failed" > "$p/STOPPED.txt"; exit 3; }
python3 -c "import time;print('warmup_seconds=%.1f' % (time.time()-$t0))" > "$p/WARMUP.time"
# The capture: each command exactly as typed, its output, exit code and wall time.
cap() {
    local t0 rc=0 out
    t0=$(python3 -c 'import time;print(time.time())')
    out=$(bash -o pipefail -c "$1" 2>&1) || rc=$?
    printf '$ %s\n%s\n' "$1" "$out" >> "$p/TRANSCRIPT.txt"
    local secs; secs=$(python3 -c "import time;print('%.2f' % (time.time()-$t0))")
    printf '%s\texit=%s\tseconds=%s\n' "$1" "$rc" "$secs" >> "$p/TIMINGS.tsv"
    return $rc
}
: > "$p/TRANSCRIPT.txt"
kill -0 "$mon" 2>/dev/null || { echo 'monitor exited before capture admission' > "$p/STOPPED.txt"; exit 3; }
date -u +%FT%TZ > "$p/CAPTURE-INTENT.txt"
cap "pomar run -wait -id hello-1 -class ci -- sh -c 'uname -sm; grep PRETTY_NAME /etc/os-release; echo \"cpus \$(nproc), user \$(id -u)\"'"
cap "pomar logs -id hello-1"
cap "pomar attempt get -id hello-1 | python3 -c 'import json,sys; a=json.load(sys.stdin); print(a[\"state\"], a[\"exit_code\"], a[\"pins\"][\"image_digest\"][:19], a[\"pins\"][\"kernel_sha256\"][:12])'"
pomar attempt get -id hello-1 > "$p/ATTEMPT.json" 2>&1
grep -q '^Linux aarch64' "$p/TRANSCRIPT.txt"
