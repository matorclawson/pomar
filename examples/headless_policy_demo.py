"""Offline qualification only. The generated binaries use dummy values, never vendor accounts."""
import os
import base64
import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile
import time
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sdk/python"))
from pomar import MCP, Pomar, PomarError

AGY = b"""#!/bin/sh
set -eu
test "$HOME" = /run/pomar-cred/home
test "$AGY_CLI_DISABLE_AUTO_UPDATE" = true
case "$GEMINI_API_KEY" in
fixture-a)
  printf 'Pomar fixture only [y/n]'
  read -r answer
  test "$answer" = y
  test ! -e .pomar-fixture-13
  echo before >.pomar-fixture-13
  git add -f .pomar-fixture-13
  echo after >.pomar-fixture-13
  echo SIMULATED_LIMIT ;;
fixture-b)
  test "$(cat .pomar-fixture-13)" = after
  echo ROTATED_FIXTURE ;;
*) exit 1 ;;
esac
exec cat
"""
CODEX = b"""#!/bin/sh
set -eu
test "$1" = app-server
test ! -t 0
test -z "${GEMINI_API_KEY:-}"
test "$(cat .pomar-fixture-13)" = after
read -r request
test "$request" = '{"jsonrpc":"2.0","id":1,"method":"fixture"}'
echo '{"jsonrpc":"2.0","id":1,"result":"after"}'
exec cat
"""


def fixture(root, profile, name, path, body):
    archive = root / (name + ".tgz")
    with tarfile.open(archive, "w:gz") as tar:
        item = tarfile.TarInfo(path)
        item.mode, item.size = 0o755, len(body)
        tar.addfile(item, io.BytesIO(body))
    config = dict(profile, agent=name, codexArchive=str(archive), allowedHosts=[],
                  codexArchiveSHA256=hashlib.sha256(archive.read_bytes()).hexdigest())
    config.pop("agentVersion", None)
    if name == "agy":
        config["agentVersion"] = "1.5.32"
    path = root / (name + ".json")
    path.write_text(json.dumps(config))
    return str(path)


def require(condition):
    if not condition:
        raise RuntimeError("fixture invariant failed")


def denied(fn):
    try:
        fn()
    except PomarError:
        return
    raise RuntimeError("expected refusal")


def workflow(p, m, agy, codex):
    tools = m.request("tools/list", {})["tools"]
    require(len({t["name"] for t in tools}) == 18)
    denied(lambda: m.call("cred_put", id="bad", agent="agy", env="GEMINI_API_KEY=fixture"))
    def send(state, data):
        m.call("session_send", name=seat, incarnation=state["incarnation"],
               expect_epoch=state["epoch"], expect_seq=state["output_seq"], data=data.decode())

    seat = "demo"
    for key in ("a", "b"):
        p.put("cred-" + key, "agy", {"GEMINI_API_KEY": "fixture-" + key})
    require("fixture-" not in json.dumps(m.call("cred_ls")))
    m.call("seat_create", name=seat, config=agy)
    try:
        first = m.call("seat_up", name=seat, cred="cred-a")
        require(m.call("seat_status", name=seat)["phase"] == "running")
        denied(lambda: m.call("seat_rm", name=seat))
        denied(lambda: p.call("cred", "rm", "cred-a"))

        def wait(row, text):
            end = time.monotonic() + 30
            while time.monotonic() < end:
                state = m.call("session_state", name=seat, incarnation=row["incarnation"])
                if state["idle_ms"] >= 250 and state["prompt_excerpt"][-1:] and state["prompt_excerpt"][-1].strip() == text:
                    return state
                time.sleep(.2)
            raise TimeoutError("fixture state")

        state = wait(first, "Pomar fixture only [y/n]")
        require(state["waiting_kind"] == "yes_no" and not state["controlled"])
        denied(lambda: send(dict(state, output_seq=state["output_seq"] + 1), b"x"))
        send(state, b"y\r")
        wait(first, "SIMULATED_LIMIT")
        denied(lambda: send(state, b"x"))
        print("PASS synthetic prompt and stale answer rejection", flush=True)
        second = m.call("seat_rotate_cred", name=seat, cred="cred-b")
        require(second["incarnation"] != first["incarnation"])
        wait(second, "ROTATED_FIXTURE")
        denied(lambda: p.state(seat, first["incarnation"]))
        print("PASS synthetic rotation with retained checkout", flush=True)
        third = m.call("seat_switch", name=seat, config=codex, mode="rpc")
        inc = third["incarnation"]
        require(inc != second["incarnation"] and third["credential"] is None)
        with p.rpc(seat, inc) as wire:
            wire.send({"jsonrpc": "2.0", "id": 1, "method": "fixture"})
            require(wire.receive() == {"jsonrpc": "2.0", "id": 1, "result": "after"})
        require(b"+after" in base64.b64decode(m.call("seat_diff", name=seat, incarnation=inc)["patch"], validate=True))
        print("PASS vendor switch, RPC and patch", flush=True)
    finally:
        stopped = m.call("seat_stop", name=seat)
        require(stopped["phase"] == "stopped" and stopped["clean"])
    venue = Path(p.env["POMAR_VENUE"])
    disk = venue / "retained" / seat / "workspace.ext4"
    report = m.call("venue_status")
    require(report["disk_promised_bytes"] == 0)
    require(report["reserved"]["disk"] == disk.stat().st_blocks * 512)
    audit = os.environ.get("POMAR_AUDIT_RECEIPT")
    rows = []
    for row in (first, second, third):
        ident = row["incarnation"]
        runtime = disk.parent / ident
        status = json.loads((runtime / ("vm-status-" + ident + ".json")).read_bytes())
        require(status["vm_stopped"] == "true" and status["incarnation"] == ident)
        remaining = json.loads((runtime / "metrics/trial.json").read_bytes())["remaining"]
        require(remaining == 0)
        require(status["session"] == row["session"] and status["environment"] == "seat-" + seat)
        rows.append(dict(incarnation=ident, phase=status["phase"], host_phase=status["phase"],
                         host_pid=int(status["pid"]), vm_stopped=status["vm_stopped"] == "true",
                         remaining=remaining))
        require(row["session"] == first["session"] and row["disk_inode"] == disk.stat().st_ino)
    print("PASS three matching stops, zero workers and stopped allocation", flush=True)
    if audit:
        sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
        import gate_audit
        gate_audit.capture(audit, venue, "headless", rows)
    m.call("seat_rm", name=seat)
    for key in ("cred-a", "cred-b"):
        m.call("cred_rm", id=key)
    final = m.call("venue_status")
    require(not any(final["reserved"].values()))
    if audit:
        gate_audit.seal(audit, final)
    print("PASS stdio MCP and zero reservations")


if __name__ == "__main__":
    binary, venue, source = sys.argv[1:]
    client = Pomar(binary, venue)
    root = Path(venue).parent
    base = json.loads(Path(source).read_bytes())
    with MCP(client) as mcp:
        workflow(client, mcp, fixture(root, base, "agy", "bin/agy", AGY),
             fixture(root, base, "codex", "codex-path/codex", CODEX))
