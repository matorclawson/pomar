#!/usr/bin/env python3
"""Synthetic, offline, one worker and one independent reviewer in a fresh RPC-only venue."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
from headless_policy_demo import MCP, Pomar, fixture, denied, require
from kenn_verify_commit import bundle, validate
from verified_review import digest, review

WORKER = b"""#!/bin/sh
set -eu
test "$1" = app-server
test ! -t 0
IFS= read -r q
case "$q" in *'"method":"work"'*) ;; *) exit 2 ;; esac
test "$(cat answer)" = pending
echo 42 > answer
echo '{"jsonrpc":"2.0","method":"progress"}'
echo '{"jsonrpc":"2.0","id":"old","result":false}'
echo '{"jsonrpc":"2.0","id":1,"result":"changed"}'
exec cat
"""
REVIEWER = b"""#!/bin/sh
set -eu
test "$1" = app-server
test ! -t 0
IFS= read -r q
sha=$(git rev-parse HEAD)
case "$q" in *'"method":"review"'*"$sha"*) ;; *) exit 2 ;; esac
test "$(git diff --name-only HEAD^ HEAD)" = answer
test "$(git show HEAD^:answer)" = pending
test "$(cat answer)" = 42
git diff --exit-code HEAD >/dev/null
echo '{"jsonrpc":"2.0","id":2,"result":"SPARRING_PASS"}'
exec cat
"""


def git(repo, *args, data=None):
    env = {k:v for k,v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
    return subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Pomar",
                           "-c", "user.email=fixture@example.invalid", *args],
                          cwd=repo, input=data, check=True, capture_output=True, env=env).stdout


def profile(work, repo, approved, body):
    work.mkdir()
    path, sha = bundle(repo, "HEAD", work)
    cfg = dict(approved, sourceBundle=str(path), sourceSHA=sha, allowedHosts=[])
    cfg.pop("baseSealSHA256", None)
    return fixture(work, cfg, "codex", "codex-path/codex", body), sha


def empty(m):
    state = m.call("venue_status")
    require(state["rpc_only"] is True and state["objects"] == {} and state["unaccounted"] == 0)
    require(state["reserved"] == dict(cpus=0, memory=0, disk=0) and state["disk_promised_bytes"] == 0)


def lease(m, cfg, role, sha):
    seat = role + "-" + secrets.token_hex(4)
    m.call("seat_create", name=seat, config=cfg)
    row = None
    try:
        denied(lambda: m.call("seat_up", name=seat, mode="pty"))
        row = m.call("seat_up", name=seat)
        require(row["mode"] == "rpc")
        inc = row["incarnation"]
        denied(lambda: m.call("session_send", name=seat, incarnation=inc,
                              expect_epoch=0, expect_seq=0, data="x"))
        denied(lambda: m.call("session_state", name=seat, incarnation=inc))
        worker = role == "worker"
        request = dict(jsonrpc="2.0", id=1 if worker else 2, method="work" if worker else "review",
                       params=dict(sourceSHA=sha))
        denied(lambda: m.call("rpc_call", name=seat, incarnation="i-stale", request=request))
        reply = m.call("rpc_call", name=seat, incarnation=inc, request=request, timeout_ms=15000)
        require(reply == dict(jsonrpc="2.0", id=request["id"], result="changed" if worker else "SPARRING_PASS"))
        diff = m.call("seat_diff", name=seat, incarnation=inc)
        require(diff["encoding"] == "base64")
        patch = base64.b64decode(diff["patch"], validate=True)
        require(bool(patch) == worker)
        return inc, patch
    finally:
        state = m.call("seat_status", name=seat)
        if state["phase"] == "running":
            if row is not None:
                require(row["incarnation"] == state["incarnation"])
            state = m.call("seat_stop", name=seat, incarnation=state["incarnation"])
        require(state["phase"] == "stopped")
        if state.get("incarnation"):
            require(state["clean"] is True)
        m.call("seat_rm", name=seat)
        empty(m)


def run(binary, config, key, out):
    os.umask(0o077)
    parent = os.environ["POMAR_TEST_TMP_ROOT"]
    validate(parent)
    p = Pomar(binary, os.environ["POMAR_VENUE"])
    approved = json.loads(Path(config).read_bytes())
    require(approved["allowedHosts"] == [])
    fingerprint = digest(key)
    require(hashlib.sha256(p._run("attempt", "signing-key")).hexdigest() == fingerprint)
    out.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(dir=parent, prefix="sq.") as tmp, MCP(p) as m:
        empty(m)
        names = {t["name"] for t in m.request("tools/list", {})["tools"]}
        require("pomar_rpc_call" in names and not names.intersection({"pomar_session_state","pomar_session_send"}))
        root = Path(tmp)
        repo = root / "review"
        repo.mkdir()
        git(repo, "init", "-q", "-b", "main")
        (repo / "answer").write_text("pending\n")
        git(repo, "add", "answer")
        git(repo, "commit", "-qm", "base")
        cfg, base = profile(root/"worker", repo, approved, WORKER)
        worker, patch = lease(m, cfg, "worker", base)
        # Only accept the exact one-file change from this fixture.
        (repo/"answer").write_text("42\n")
        expected = git(repo, "diff", "--no-ext-diff", "--no-textconv", "--binary", "HEAD", "--")
        require(expected == patch)
        git(repo, "restore", "answer")
        git(repo, "apply", "--index", "-", data=patch)
        git(repo, "commit", "-qm", "candidate")
        cfg, sha = profile(root/"reviewer", repo, approved, REVIEWER)
        receipt = out/"ci.json"
        body = review(binary, cfg, key, receipt, sha,
                      ["/bin/sh","-ec",'test "$(id -u)" = 1000 && test "$(cat answer)" = 42'])
        require(digest(key) == fingerprint)
        p.call("attempt", "rm", body["id"])
        empty(m)
        reviewer, _ = lease(m, cfg, "sparring", sha)
        require(worker != reviewer)
        require(p.call("result", "verify", str(receipt), "--key", str(key))["verified"] is True)
        verdict = dict(schema="zeo.sparring_verdict/v1", verdict="SPARRING_PASS", sourceSHA=sha,
                       patchSHA256=hashlib.sha256(patch).hexdigest(), ciAttemptID=body["id"],
                       ciReceiptSHA256=digest(receipt), signerKeySHA256=fingerprint,
                       workerIncarnation=worker, sparringIncarnation=reviewer)
        (out/"worker.patch").write_bytes(patch)
        (out/"verdict.json").write_text(json.dumps(verdict, sort_keys=True)+"\n")
        return verdict


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    for arg in ("pomar","profile","key","output"):
        ap.add_argument("--"+arg, required=True, type=Path)
    a = ap.parse_args()
    try:
        print(json.dumps(run(str(a.pomar), a.profile, a.key, a.output), sort_keys=True))
    except Exception as exc:
        sys.exit("Squad refused ("+type(exc).__name__+"). Inspect the private venue and stop evidence.")
