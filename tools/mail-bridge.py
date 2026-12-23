#!/usr/bin/env python3
"""Deliver OpenAgentInbox messages to a Pomar seat as agent turns.

Run on the host, one bridge per seat. Each accepted message is one ACP turn
through `pomar acp-bridge`; the workspace change leaves the guest only as
`pomar seat diff`. The bridge never applies, commits or pushes anything.

A message is claimed in the state file before its turn is submitted and is
never submitted again, so a crash loses a turn instead of repeating it.
"""
import argparse
import hashlib
import json
import os
import queue
import subprocess
import sys
import threading
import time
from pathlib import Path


class TurnError(Exception):
    pass


def run(argv, env=None, timeout=300):
    done = subprocess.run(argv, env=env, capture_output=True, timeout=timeout)
    if done.returncode != 0:
        raise TurnError(f"{Path(argv[0]).name} {argv[1]} exited {done.returncode}")
    return done.stdout


def oai(args, *words):
    return run([args.oai, "--seat", args.mailbox, *words])


def pending(args, done):
    """Allowlisted unclaimed messages, oldest first. Only the newest page is read."""
    rows = json.loads(oai(args, "inbox"))["rows"]
    wanted = [r for r in rows
              if r["src"] in args.allow_sender and r["id"] not in done
              and r["subject"].startswith(args.subject_prefix)]
    return sorted(wanted, key=lambda r: r["seq"])


def load_state(path):
    try:
        return json.loads(path.read_text())
    except FileNotFoundError:
        return {}


def save_state(path, state):
    tmp = path.with_name(path.name + ".new")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as out:
        json.dump(state, out, indent=1, sort_keys=True)
        out.flush()
        os.fsync(out.fileno())
    os.replace(tmp, path)


def choose(options, allow):
    """A one-time option only: the bridge never grants a standing permission."""
    kind = "allow_once" if allow else "reject_once"
    for option in options:
        if option.get("kind") == kind:
            return {"outcome": "selected", "optionId": option["optionId"]}
    return {"outcome": "cancelled"}


def turn(args, env, text):
    """Run one turn. Returns (stopReason, allowed, denied)."""
    argv = [args.pomar, "acp-bridge", "--seat", args.seat, "--venue", args.venue,
            "--auto-wake", "--turn-timeout-ms", str(args.turn_timeout * 1000)]
    if args.cred:
        argv += ["--cred", args.cred]
    child = subprocess.Popen(argv, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.DEVNULL, text=True, bufsize=1)
    lines = queue.Queue()

    def read():
        for line in child.stdout:
            lines.put(line)
        lines.put(None)

    threading.Thread(target=read, daemon=True).start()
    counts = {True: 0, False: 0}

    def send(frame):
        child.stdin.write(json.dumps(frame) + "\n")
        child.stdin.flush()

    def call(number, method, params, limit):
        send({"jsonrpc": "2.0", "id": number, "method": method, "params": params})
        end = time.monotonic() + limit
        while True:
            try:
                line = lines.get(timeout=max(0.0, end - time.monotonic()))
            except queue.Empty:
                raise TurnError(f"{method} timed out") from None
            if line is None:
                raise TurnError(f"bridge closed during {method}")
            frame = json.loads(line)
            if "method" in frame and "id" in frame:
                if frame["method"] == "session/request_permission":
                    outcome = choose(frame["params"].get("options", []), args.auto_approve)
                    counts[args.auto_approve and outcome["outcome"] == "selected"] += 1
                else:
                    outcome = {"outcome": "cancelled"}
                send({"jsonrpc": "2.0", "id": frame["id"], "result": {"outcome": outcome}})
            elif frame.get("id") == number:
                if "error" in frame:
                    raise TurnError(f"{method} refused: {frame['error'].get('message', '')[:160]}")
                return frame["result"]

    try:
        call(0, "initialize", {"protocolVersion": 1, "clientCapabilities": {}}, 400)
        session = call(1, "session/new", {"cwd": "/work", "mcpServers": []}, 120)["sessionId"]
        result = call(2, "session/prompt",
                      {"sessionId": session, "prompt": [{"type": "text", "text": text}]},
                      args.turn_timeout + 30)
        return result.get("stopReason", "unknown"), counts[True], counts[False]
    finally:
        # EOF lets the bridge close its turn; kill only our own child if it stays.
        try:
            child.stdin.close()
            child.wait(timeout=200)
        except (OSError, subprocess.TimeoutExpired):
            child.kill()


def handle(args, row, state):
    env = dict(os.environ, POMAR_VENUE=args.venue)
    ident = row["id"]
    body = json.loads(oai(args, "read", ident))["body"]
    record = {"src": row["src"], "status": "claimed",
              "body_sha256": hashlib.sha256(body.encode()).hexdigest()}
    state[ident] = record
    save_state(args.state, state)
    try:
        record["stop_reason"], record["allowed"], record["denied"] = turn(args, env, body)
        record["status"] = "done"
    except (TurnError, OSError, ValueError, KeyError) as error:
        record["status"], record["error"] = "failed", str(error)[:200]
    # Export and park even after a failed turn: the workspace may have changed.
    try:
        patch = run([args.pomar, "seat", "diff", args.seat], env=env)
        out = args.out / f"{ident}.patch"
        fd = os.open(out, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "wb") as sink:
            sink.write(patch)
        record["patch"], record["patch_sha256"] = str(out), hashlib.sha256(patch).hexdigest()
    except (TurnError, OSError, subprocess.TimeoutExpired) as error:
        record["diff_error"] = str(error)[:200]
    try:
        run([args.pomar, "seat", "park", args.seat], env=env)
        record["parked"] = True
    except (TurnError, OSError, subprocess.TimeoutExpired) as error:
        record["parked"], record["park_error"] = False, str(error)[:200]
    save_state(args.state, state)
    return record


def report(args, row, record):
    keys = ("status", "stop_reason", "allowed", "denied", "patch_sha256", "parked",
            "error", "diff_error", "park_error")
    text = "\n".join(f"{k}: {record[k]}" for k in keys if k in record)
    oai(args, "reply", row["id"], row["src"], f"Re: {row['subject']}"[:200],
        f"Pomar seat {args.seat}\n{text}")


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--mailbox", required=True, help="the mailbox assigned to this seat")
    p.add_argument("--seat", required=True)
    p.add_argument("--venue", required=True)
    p.add_argument("--cred")
    p.add_argument("--pomar", default="pomar")
    p.add_argument("--oai", default="oai")
    p.add_argument("--allow-sender", action="append", required=True)
    p.add_argument("--subject-prefix", default="")
    p.add_argument("--state", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True, help="private directory for patches")
    p.add_argument("--turn-timeout", type=int, default=1800, help="seconds")
    p.add_argument("--auto-approve", action="store_true",
                   help="allow guest tool calls once each; the gate is then the patch review")
    p.add_argument("--interval", type=int, default=30)
    p.add_argument("--once", action="store_true", help="handle what is pending, then exit")
    args = p.parse_args(argv)
    args.out.mkdir(mode=0o700, exist_ok=True)
    while True:
        state = load_state(args.state)
        for row in pending(args, state):
            record = handle(args, row, state)
            report(args, row, record)
            print(json.dumps({"id": row["id"], **record}), flush=True)
            if not record["parked"]:
                # A seat in an unknown state must not receive more input.
                return 1
        if args.once:
            return 0
        time.sleep(args.interval)


if __name__ == "__main__":
    sys.exit(main())
