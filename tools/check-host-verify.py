"""Offline trusted fixture. No VM, network or vendor account."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from gate_parent import validate

validate(os.environ["POMAR_TEST_TMP_ROOT"])
binary = Path(sys.argv[1]).resolve(strict=True)
os.umask(0o077)
with tempfile.TemporaryDirectory(dir=os.environ["POMAR_TEST_TMP_ROOT"]) as td:
    root = Path(td)
    repo = root / "repo"
    repo.mkdir()
    scratch = root / "scratch"
    scratch.mkdir()
    env = dict(os.environ, POMAR_TEST_TMP_ROOT=str(scratch), POMAR_VENUE=str(root / "v"), OPENAI_API_KEY="offline-test",
               GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
               PATH="/usr/bin:/bin", SSH_AUTH_SOCK="canary")

    def call(*args, fail=False):
        r = subprocess.run([binary, *args], env=env, timeout=20, capture_output=True)
        if (r.returncode != 0) != fail:
            raise RuntimeError((args, r.returncode, r.stderr))
        return r.stdout

    def git(*args):
        return subprocess.check_output(["/usr/bin/git", "-c", "user.name=test", "-c",
            "user.email=fixture@example.invalid", "-c", "core.hooksPath=/dev/null", *args],
            cwd=repo, env=env).decode().strip()

    def commit(name):
        (repo / name).write_text("fixture")
        git("add", ".")
        git("commit", "-qm", "fixture")
        return git("rev-parse", "HEAD")

    call("venue", "init")
    key = root / "pub"
    key.write_bytes(call("attempt", "signing-key"))
    git("init", "-q")
    initial = commit("Makefile")
    clean = commit("source")
    (repo / "tools").mkdir()
    protected = commit("tools/check")
    bundle = root / "source.bundle"
    git("bundle", "create", str(bundle), "--branches")
    policy = root / "profile"
    out = root / "result"

    def profile(script, keys=("PATH",)):
        policy.write_text(json.dumps(dict(argv=["/bin/sh", "-c", script], env=keys,
            timeout_seconds=5), sort_keys=True, separators=(",", ":")))

    def run(sha, *args, fail=False):
        call("verify", "host", "--bundle", bundle, "--commit", sha, "--host-profile",
             policy, "--out", out, *args, fail=fail)
        assert not list(scratch.iterdir())

    profile("exit 0", ["OPENAI_API_KEY"])
    run(clean, fail=True)
    policy.write_text(json.dumps(dict(argv=["/bin/true"], env=[], protected_globs=["sour*"], timeout_seconds=5), sort_keys=True, separators=(",", ":")))
    run(clean, fail=True)
    profile('test -f Makefile && test -d "$HOME" && test -d "$TMPDIR" && test -z "$OPENAI_API_KEY$SSH_AUTH_SOCK$POMAR_VENUE"')
    policy.chmod(0o644)
    run(clean, fail=True)
    policy.chmod(0o600)
    run(initial, fail=True)
    run(clean, "--base-commit", clean, fail=True)
    run(clean, "--base-commit", protected, fail=True)
    run("0" * 40, fail=True)
    run(clean, "--timeout", "6", fail=True)
    git("bundle", "create", str(root / "head.bundle"), "HEAD")
    call("verify", "host", "--bundle", root / "head.bundle", "--commit", protected,
         "--host-profile", policy, "--out", out, "--ack-build-script-change", protected, fail=True)
    run(protected, fail=True)
    run(protected, "--ack-build-script-change", clean, fail=True)
    assert not out.exists()
    run(clean)
    obj = json.loads(out.read_bytes())
    body = obj["body"]
    assert body["sourceSHA"] == clean and body["baseSHA"] == initial
    assert body["bundleSHA256"] == hashlib.sha256(bundle.read_bytes()).hexdigest()
    assert body["host_profile_sha256"] == hashlib.sha256(policy.read_bytes()).hexdigest()
    assert out.stat().st_mode & 0o777 == 0o600 and body["exit"] == 0
    print("PASS bundle, ancestry, profile custody, environment, protected paths and result hashes")
    verify = ["result", "verify", out, "--key", key]
    call(*verify, fail=True)
    call(*verify, "--domain", "ci", fail=True)
    verify += ["--domain", "host-allowlisted"]
    call(*verify)
    run(clean, fail=True)
    body["exit"] = 42
    out.write_text(json.dumps(obj, sort_keys=True, separators=(",", ":")))
    call(*verify, fail=True)
    out.unlink()
    print("PASS explicit host domain, default CI rejection, tampering and overwrite rejection")
    run(protected, "--ack-build-script-change", protected, "--base-commit", initial)
    out.unlink()
    run(initial, "--allow-root-commit")
    out.unlink()
    profile("exit 7")
    run(clean, fail=True)
    assert json.loads(call(*verify))["body"]["exit"] == 7
    out.unlink()
    profile("/bin/sleep 20 & wait")
    run(clean, "--timeout", "1", fail=True)
    body = json.loads(call(*verify))["body"]
    assert body["timed_out"] and body["exit"] == 124
    print("PASS acknowledgement, root opt-in, signed nonzero exit, group timeout and cleanup")
