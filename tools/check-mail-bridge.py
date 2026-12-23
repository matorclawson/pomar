#!/usr/bin/env python3
"""Offline check of `pomar mail-bridge KIT/pomar` against stand-in oai and pomar programs."""
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

BRIDGE = str(Path(sys.argv[1]).resolve(strict=True))

OAI = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["FAKE"]
cmd = sys.argv[3]
if cmd == "inbox":
    print(json.dumps({"rows": [
        {"id": "m2", "seq": 2, "src": "boss", "subject": "task two"},
        {"id": "m1", "seq": 1, "src": "boss", "subject": "task one"},
        {"id": "x1", "seq": 3, "src": "stranger", "subject": "task evil"},
        {"id": "f1", "seq": 4, "src": "boss", "subject": "fyi"}]}))
elif cmd == "read":
    print(json.dumps({"body": "body of " + sys.argv[4]}))
elif cmd == "reply":
    open(d + "/replies", "a").write(json.dumps(sys.argv[4:]) + "\n")
'''

POMAR = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["FAKE"]
def log(x): open(d + "/calls", "a").write(x + "\n")
if sys.argv[1] == "acp-bridge":
    log("policy " + (sys.argv[sys.argv.index("--work-policy") + 1] if "--work-policy" in sys.argv else "default"))
    for line in sys.stdin:
        f = json.loads(line)
        if f.get("method") == "initialize":
            print(json.dumps({"id": 0, "result": {}}), flush=True)
        elif f.get("method") == "session/new":
            print(json.dumps({"id": 1, "result": {"sessionId": "s"}}), flush=True)
        elif f.get("method") == "session/prompt":
            log("prompt " + f["params"]["prompt"][0]["text"])
            print(json.dumps({"id": "p", "method": "session/request_permission", "params": {"options": [
                {"kind": "allow_always", "optionId": "always"},
                {"kind": "allow_once", "optionId": "once"},
                {"kind": "reject_once", "optionId": "no"}]}}), flush=True)
            answer = json.loads(sys.stdin.readline())
            log("permission " + answer["result"]["outcome"]["optionId"])
            print(json.dumps({"id": 2, "result": {"stopReason": "end_turn"}}), flush=True)
else:
    log(" ".join(sys.argv[1:]))
    if sys.argv[2] == "diff":
        print("patch")
    if sys.argv[2] == "park" and os.path.exists(d + "/park-fails"):
        sys.exit(1)
'''


def check(extra, park_fails=False):
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        for name, text in (("oai", OAI), ("pomar", POMAR)):
            (d / name).write_text(text)
            (d / name).chmod(0o700)
        if park_fails:
            (d / "park-fails").touch()
        argv = [BRIDGE, "mail-bridge", "--mailbox", "me", "--seat", "s",
                "--venue", str(d), "--oai", str(d / "oai"), "--pomar", str(d / "pomar"),
                "--allow-sender", "boss", "--subject-prefix", "task", "--state", str(d / "state.json"),
                "--out", str(d / "out"), "--once", *extra]
        env = dict(os.environ, FAKE=str(d))
        first = subprocess.run(argv, env=env, capture_output=True, timeout=120)
        state = json.loads((d / "state.json").read_text())
        calls = (d / "calls").read_text().splitlines()
        if not park_fails:
            subprocess.run(argv, env=env, check=True, capture_output=True, timeout=120)
            assert (d / "calls").read_text().splitlines() == calls, "a message ran twice"
        replies = (d / "replies").read_text().splitlines()
        assert (d / "state.json").stat().st_mode & 0o077 == 0
        return first.returncode, state, calls, replies


def main():
    code, state, calls, replies = check([])
    assert code == 0 and sorted(state) == ["m1", "m2"], state
    assert [c for c in calls if c.startswith("prompt")] == ["prompt body of m1", "prompt body of m2"]
    assert [c for c in calls if c.startswith("permission")] == ["permission no"] * 2
    assert state["m1"]["denied"] == 1 and state["m1"]["allowed"] == 0 and state["m1"]["parked"]
    assert len(replies) == 2

    code, state, calls, _ = check(["--auto-approve"])
    assert [c for c in calls if c.startswith("permission")] == ["permission once"] * 2
    assert state["m1"]["allowed"] == 1

    assert [c for c in calls if c.startswith("policy")] == ["policy default"] * 2

    _, _, calls, _ = check(["--allow-dirty"])
    assert [c for c in calls if c.startswith("policy")] == ["policy allow-dirty"] * 2

    code, state, calls, replies = check([], park_fails=True)
    assert code == 1 and list(state) == ["m1"] and not state["m1"]["parked"], state
    assert len(replies) == 1
    print("PASS mail bridge")


if __name__ == "__main__":
    main()
