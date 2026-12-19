"""Offline custody checks with a fresh venue and inert values. No guest required."""
from pathlib import Path
import json
import os
import subprocess
import sys
import tempfile

binary = str(Path(sys.argv[1]).resolve(strict=True))
parent = os.environ.get("POMAR_TEST_TMP_ROOT")
if sys.platform == "darwin" and not parent:
    raise SystemExit("set POMAR_TEST_TMP_ROOT")
if parent:
    from gate_parent import validate
    validate(parent)
with tempfile.TemporaryDirectory(dir=parent) as tmp:
    root = Path(tmp).resolve()
    venue = root / "v"
    env = dict(os.environ, POMAR_VENUE=str(venue), GEMINI_API_KEY="synthetic-field")
    def run(*args, ok=True):
        p = subprocess.run([binary, *args], env=env, capture_output=True, timeout=15)
        if bool(p.returncode) == ok or b"synthetic-field" in p.stdout + p.stderr:
            raise RuntimeError("unexpected command result or exposed field")
        return p.stdout

    run("venue", "init", "-disk-percent", "99")
    auth = root / "auth"
    auth.mkdir(mode=0o700)
    inner = auth / "private"
    inner.mkdir(mode=0o700)
    f = inner / "state"
    f.write_text("synthetic-field")
    f.chmod(0o600)
    def put(ok):
        run("cred", "put", "fixture", "--agent", "agy", "--dir", str(auth),
            "--env", "GEMINI_API_KEY", ok=ok)

    (auth / "link").symlink_to(f)
    put(False)
    (auth / "link").unlink()
    os.link(f, auth / "extra")
    put(False)
    (auth / "extra").unlink()
    f.chmod(0o644)
    put(False)
    f.chmod(0o600)
    inner.chmod(0o755)
    put(False)
    inner.chmod(0o700)
    f.write_bytes(b"Z" * (4 << 20))
    put(False)
    f.write_text("synthetic-field")
    run("cred", "put", "bad", "--agent", "codex", "--env", "GEMINI_API_KEY", ok=False)
    put(True)
    put(False)
    d = venue / "credentials"
    if (d.stat().st_mode & 0o777, (d / "fixture").stat().st_mode & 0o777) != (0o700, 0o600):
        raise RuntimeError("incorrect permissions")
    row, = json.loads(run("cred", "ls"))
    if set(row) != {"id", "agent", "bytes", "digest"} or row["id"] != "fixture":
        raise RuntimeError("unexpected listing")
    run("status")
    run("cred", "rm", "fixture")
    if json.loads(run("cred", "ls")):
        raise RuntimeError("record retained")
    print("PASS private import, metadata only, permissions, removal and venue accounting")
    print("PASS symlink, hardlink, broad mode, oversize, wrong vendor and overwrite refused")
