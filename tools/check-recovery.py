"""Offline CLI and stdio MCP tests. Create synthetic ledger rows only in new venues."""
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from gate_parent import validate
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sdk/python"))
from pomar import MCP, Pomar, PomarError


def require(ok):
    if not ok:
        raise RuntimeError("recovery invariant failed")


def refuse(p, *args, reason=b""):
    r = subprocess.run([p.binary, *args], env=p.env, capture_output=True, timeout=5)
    require(r.returncode != 0 and reason in r.stderr)


def write(path, obj):
    path.write_text(json.dumps(obj))


def preflight(root):
    v = root / ("x" * 75)
    p = Pomar(sys.argv[1], root)
    p.env["POMAR_VENUE"] = str(v)
    reason = b"venue path too long for Unix domain sockets"
    refuse(p, "venue", "init", reason=reason)
    require(not v.exists())
    # Simulate an existing Slice 21 venue with a path too long to launch.
    short = root / "old"
    p.call("venue", "init", "--root", str(short))
    short.rename(v)
    require(p.call("status")["unaccounted"] == 0)
    refuse(p, "seat", "profile", "demo", "--config", "absent", "--create-workspace", reason=reason)
    refuse(p, "run", "--config", "absent", "--", "true", reason=reason)
    require(not any((v / "ledger").iterdir()) and not (v / "attempts").exists())
    print("PASS long retained and CI paths before profile access or intent")
    other = Path(os.getenv("POMAR_TEST_OTHER_VOLUME", "/dev/shm"))
    if not other.is_dir() or other.stat().st_dev == root.stat().st_dev:
        print("SKIP cross-device CLI test (set POMAR_TEST_OTHER_VOLUME)")
        return
    with tempfile.TemporaryDirectory(dir=other) as tmp:
        base = Path(tmp).resolve() / "base.img"
        base.write_bytes(b"offline")
        cfg = root / "cfg"
        write(cfg, {"base": str(base)})
        v = root / "v"
        p.env["POMAR_VENUE"] = str(v)
        p.call("venue", "init")
        refuse(p, "run", "--config", str(cfg), "--", "true",
               reason=b"seed and venue must share an APFS volume")
        scratch = root / "scratch"
        scratch.mkdir()
        p.env.pop("POMAR_VENUE")
        refuse(p, "seat", "trial", "-actor", "rust-seat", "--config", str(cfg),
               "--scratch-root", str(scratch), reason=b"seed and venue must share an APFS volume")
        require(not any(scratch.iterdir()))
        require(not any((v / "ledger").iterdir()))
        print("PASS distinct st_dev before CI and disposable admission")


def exercise(root, seat, dead):
    v = root / "v"
    p = Pomar(sys.argv[1], root)
    p.env["POMAR_VENUE"] = str(v)
    p.call("venue", "init", "--rpc-only")
    kind = "seat" if seat else "ci"
    name = "demo" if seat else "ci-" + "1" * 24
    inc = "i-0123456789abcdef" if seat else name
    obj = v / ("retained" if seat else "attempts") / name
    run = obj / (inc if seat else "vm")
    run.mkdir(parents=True)
    image = obj / "workspace.ext4" if seat else run / "work.img"
    image.write_bytes(b"preserve")
    row = {"id": name, "kind": kind, "state": "ready", "phase": "starting" if seat else "preparing",
           "class": "retained" if seat else "attempt", "cpus": 1, "memory": 1 << 29,
           "disk": 4096, "logical_disk": 8, "dev": obj.stat().st_dev, "ino": obj.stat().st_ino}
    host = dict(environment=name, session=name, incarnation=inc, phase="boot-uncertain",
                vm_stopped="false", pid=str(os.getpid()), error="PRIVATE")
    if seat:
        (obj / ("claimed-" + inc)).touch()
        host.update(environment="seat-demo", session="s-demo")
        row.update(environment=host["environment"], session=host["session"], incarnation=inc,
                   disk_inode=image.stat().st_ino, mode="rpc")
    ledger = v / "ledger" / (kind + "-" + name)
    write(ledger, row)
    path = run / ("vm-status-" + inc + ".json")
    write(path, host)
    diag = dict(stage="trial-prepare" if seat else "ci-setup", reason="mount", exit=32, detail="permission")
    write(run / "diagnostic.json", dict(diag, raw="PRIVATE"))
    audit = (run if seat else obj) / "recovered.json"
    get = ("seat", "status", name) if seat else ("attempt", "get", name)
    cmd = ("seat", "recover", name, "--incarnation", inc) if seat else ("attempt", "recover", name)
    out = p.call(*get)
    require(out["phase"] == "uncertain" and out["diagnostic"] == diag)
    require(out["host_phase"] == host["phase"] and "PRIVATE" not in json.dumps(out))
    refuse(p, *cmd, reason=b"host PID live")
    path.unlink()
    pin = obj / ("host-" + inc + ".json")
    write(pin, dict(incarnation=inc, pid=os.getpid()))
    refuse(p, *cmd, reason=b"host PID live")
    if seat:
        pin.unlink()  # old incarnation without a PID pin
    else:
        write(pin, dict(incarnation=inc, pid=dead))
    host["pid"] = str(dead)
    write(path, dict(host, incarnation="i-stale"))
    refuse(p, *cmd)
    path.write_text("{")
    refuse(p, *cmd)
    write(path, host)
    write(run / "diagnostic.json", dict(diag, stage="PRIVATE"))
    require("diagnostic" not in p.call(*get))
    write(run / "diagnostic.json", diag)
    if seat:
        refuse(p, *cmd[:-1], "i-stale")
        image.write_bytes(b"short")
        refuse(p, *cmd)
        image.write_bytes(b"preserve")
    for target, mode in [(obj, fcntl.LOCK_EX), (image, fcntl.LOCK_SH), (image, fcntl.LOCK_EX)]:
        fd = os.open(target, os.O_RDONLY)
        try:
            fcntl.flock(fd, mode | fcntl.LOCK_NB)
            refuse(p, *cmd, reason=b"locked")
        finally:
            os.close(fd)
    before = p.call("status")
    require(before["reserved"]["cpus"] == 1 and before["headroom_bytes"] > 0)
    require(not audit.exists() and json.loads(ledger.read_text()) == row)
    with MCP(p) as m:
        specs = {t["name"]: t["inputSchema"] for t in m.request("tools/list", {})["tools"]}
        tool = kind + "_recover"
        args = dict(name=name, incarnation=inc) if seat else dict(id=name)
        require(set(specs["pomar_" + tool]["required"]) == set(args))
        try:
            m.call(tool, **args, force=True)
        except PomarError:
            pass
        else:
            raise RuntimeError("unexpected force flag accepted")
        result = m.call(tool, **args)
    require(result["recovered"] is True and result["cpus"] == result["memory"] == 0)
    after = p.call("status")
    require(after["reserved"]["cpus"] == after["reserved"]["memory"] == after["headroom_bytes"] == 0)
    receipt = json.loads(audit.read_text())
    require(receipt["id"] == name and receipt["previous_host_phase"] == host["phase"])
    require(receipt["host_pid_checked"] == dead and receipt["recovered_at_ns"] > 0)
    require(audit.stat().st_mode & 0o777 == 0o400)
    refuse(p, *cmd)
    require(json.loads(audit.read_text()) == receipt)
    if seat:
        require(result["phase"] == "stopped" and result["clean"] is False)
        require(receipt["incarnation"] == inc and image.read_bytes() == b"preserve")
        require(image.stat().st_ino == row["disk_inode"])
    else:
        require(result["phase"] == "error" and not run.exists() and not (obj / "signed.json").exists())
        require(p.call(*get)["diagnostic"] == diag)
        refuse(p, "attempt", "result", name)
        p.call("attempt", "rm", name)
        require(not obj.exists())
    print("PASS", kind, "diagnostics, fencing, locks, PID, MCP recovery, accounting, audit and replay refusal")


validate(os.environ["POMAR_TEST_TMP_ROOT"])
os.umask(0o077)
child = subprocess.Popen([sys.executable, "-c", "pass"])
require(child.wait() == 0)
for case in (None, True, False):
    with tempfile.TemporaryDirectory(dir=os.environ["POMAR_TEST_TMP_ROOT"]) as td:
        if case is None:
            preflight(Path(td))
        else:
            exercise(Path(td), case, child.pid)
