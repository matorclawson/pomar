#!/usr/bin/env python3
"""The one command a review caller may run as the reviewer user.

Lock an SSH key to it: restrict,command="python3 -I -B .../envelope_review_gate.py CONFIG"
with CONFIG and both scripts owned by root. Standard input is one JSON line
{"sourceSHA":..,"taskBytes":N,"bundleBytes":M}, then the task, then the Git
bundle. The caller names no path, profile, credential or option. Standard output
is the verdict and reply as one JSON object.
"""
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import signal
import stat
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from envelope_review import MAX_PROMPT_FRAME, Refused, require, run

# A task over the frame cannot be sent; the driver measures the encoded size.
MAX_HEADER, MAX_TASK, MAX_BUNDLE = 1024, MAX_PROMPT_FRAME, 268435456
INPUT_SECONDS = 300
OWNERS = {0}  # Who may own the config and every directory above it.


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


def trusted(st):
    """Owned by root, and writable by nobody else. A sticky directory is safe
    to pass through: only an entry's owner can rename it."""
    shared = stat.S_ISDIR(st.st_mode) and st.st_mode & stat.S_ISVTX
    return st.st_uid in OWNERS and (shared or not st.st_mode & 0o022)


def settings(path):
    """The reviewer user must not be able to rewrite or replace what limits it."""
    require(os.path.isabs(path) and os.path.realpath(path) == path, "config path is not canonical")
    for folder in Path(path).parents:
        st = folder.lstat()
        require(trusted(st), "config directory is not trusted")
        # An ACL can grant what the mode bits do not show.
        require(st.st_uid == os.getuid() or st.st_mode & stat.S_ISVTX or not os.access(folder, os.W_OK),
                "config directory is writable by this user")
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW), "rb") as f:
        st = os.fstat(f.fileno())
        require(stat.S_ISREG(st.st_mode) and trusted(st) and not os.access(path, os.W_OK),
                "config is not trusted or is writable")
        try:
            config = json.loads(f.read(65536))
        except ValueError:
            raise Refused("bad config") from None
    require(isinstance(config, dict) and set(config) <= {"pomar", "venue", "work", "profile", "cred", "approveRequests", "timeout",
                            "maxConcurrent", "maxKept"}
            and {"pomar", "venue", "work", "profile"} <= set(config)
            and all(isinstance(config[key], str) for key in ("pomar", "venue", "work"))
            and isinstance(config["profile"], dict)
            and all(type(config.get(key, 1)) is int and config.get(key, 1) > 0
                    for key in ("timeout", "maxConcurrent", "maxKept")), "bad config")
    return config


def room(work, limit):
    """Reviews kept for inspection must not fill the disk."""
    kept = sum(name.startswith("review-") for name in os.listdir(work))
    require(kept < limit, "too many reviews kept, the owner must inspect and clear them")


def reserve(work, limit):
    """Count and allocate under one lock, so callers cannot both take the last place."""
    with open(os.path.join(work, "room.lock"), "ab") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        room(work, limit)
        return Path(tempfile.mkdtemp(prefix="review-", dir=work))


def slot(work, count):
    """Held until exit, so callers cannot pile up uploads or reviews."""
    for n in range(count):
        held = open(os.path.join(work, "slot-" + str(n)), "ab")
        try:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return held
        except BlockingIOError:
            held.close()
    raise Refused("too many reviews at once")


def late(*_):
    raise Refused("input took too long")


def receive(stream, work):
    previous = signal.signal(signal.SIGALRM, late)
    signal.alarm(INPUT_SECONDS)
    try:
        head = request(stream)
        with (work / "task").open("xb") as task:
            read_exact(stream, head["taskBytes"], task)
        with (work / "source.bundle").open("xb") as bundle:
            read_exact(stream, head["bundleBytes"], bundle)
        require(not stream.read(1), "input after the bundle")
        # Refused here, before a seat exists, rather than when the driver reads it.
        try:
            (work / "task").read_bytes().decode()
        except UnicodeDecodeError:
            raise Refused("task is not UTF-8") from None
        return head
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous)


def review(config_path, stream):
    os.umask(0o077)
    config = settings(config_path)
    with slot(config["work"], config.get("maxConcurrent", 2)):
        work = reserve(config["work"], config.get("maxKept", 8))
        keep = False
        try:
            head = receive(stream, work)
            profile = dict(config["profile"], envelope="reviewer", strictModuleProxy=True,
                           sourceSHA=head["sourceSHA"], sourceBundle=str(work / "source.bundle"))
            (work / "profile.json").write_text(json.dumps(profile))
            result = run(config["pomar"], config["venue"], work / "profile.json", work / "task",
                         work / "out", config.get("cred"), config.get("approveRequests") is True,
                         config.get("timeout", 1800))
            return dict(verdict=result, reply=(work / "out/reply.txt").read_text())
        except Refused as why:
            # A seat left behind still refers to these files.
            keep = why.seat is not None
            raise
        finally:
            if not keep:
                shutil.rmtree(work)


if __name__ == "__main__":
    try:
        require(len(sys.argv) == 2, "one config path")
        print(json.dumps(review(sys.argv[1], sys.stdin.buffer), sort_keys=True))
    except Refused as exc:
        sys.exit("Review refused: " + str(exc))
