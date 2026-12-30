#!/usr/bin/env python3
"""The one command a review caller may run as the reviewer user.

Lock an SSH key to it: restrict,command="python3 -I -B .../envelope_review_gate.py CONFIG"
with CONFIG and both scripts owned by root. Standard input is one JSON line
{"sourceSHA":..,"taskBytes":N,"bundleBytes":M}, then the task, then the Git
bundle. The caller names no path, profile, credential or option. Standard output
is the verdict and reply as one JSON object.
"""
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from envelope_review import Refused, require, run

MAX_HEADER, MAX_TASK, MAX_BUNDLE = 1024, 262144, 268435456


def read_exact(stream, size, sink):
    while size:
        chunk = stream.read(min(size, 1048576))
        require(chunk, "input ended early")
        sink.write(chunk)
        size -= len(chunk)


def request(stream):
    line = stream.readline(MAX_HEADER + 1)
    require(line.endswith(b"\n") and len(line) <= MAX_HEADER, "bad header")
    try:
        head = json.loads(line)
    except ValueError:
        raise Refused("bad header") from None
    require(isinstance(head, dict) and set(head) == {"sourceSHA", "taskBytes", "bundleBytes"}, "bad header")
    require(isinstance(head["sourceSHA"], str) and re.fullmatch("[0-9a-f]{40}", head["sourceSHA"]),
            "bad sourceSHA")
    for key, limit in (("taskBytes", MAX_TASK), ("bundleBytes", MAX_BUNDLE)):
        require(type(head[key]) is int and 0 < head[key] <= limit, "bad " + key)
    return head


def settings(path):
    """The reviewer user must not be able to rewrite what limits it."""
    require(not os.access(path, os.W_OK), "config is writable by this user")
    config = json.loads(Path(path).read_bytes())
    require(set(config) <= {"pomar", "venue", "work", "profile", "cred", "approveRequests", "timeout"}
            and {"pomar", "venue", "work", "profile"} <= set(config), "bad config")
    return config


def review(config_path, stream):
    os.umask(0o077)
    config = settings(config_path)
    head = request(stream)
    work = Path(tempfile.mkdtemp(prefix="review-", dir=config["work"]))
    with (work / "task").open("xb") as task:
        read_exact(stream, head["taskBytes"], task)
    with (work / "source.bundle").open("xb") as bundle:
        read_exact(stream, head["bundleBytes"], bundle)
    require(not stream.read(1), "input after the bundle")
    profile = dict(config["profile"], envelope="reviewer", strictModuleProxy=True,
                   sourceSHA=head["sourceSHA"], sourceBundle=str(work / "source.bundle"))
    (work / "profile.json").write_text(json.dumps(profile))
    result = run(config["pomar"], config["venue"], work / "profile.json", work / "task", work / "out",
                 config.get("cred"), config.get("approveRequests") is True, config.get("timeout", 1800))
    reply = (work / "out/reply.txt").read_text()
    # A failed review keeps its directory: a kept seat still refers to it.
    shutil.rmtree(work)
    return dict(verdict=result, reply=reply)


if __name__ == "__main__":
    try:
        require(len(sys.argv) == 2, "one config path")
        print(json.dumps(review(sys.argv[1], sys.stdin.buffer), sort_keys=True))
    except Refused as exc:
        sys.exit("Review refused: " + str(exc))
