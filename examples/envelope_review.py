#!/usr/bin/env python3
"""Run one blind review in a fresh reviewer-envelope seat and write its verdict.

Start `pomar serve` on an RPC-only venue first. The guest gets the source bundle
of the profile and no GitHub or mailbox access; the prompt goes in and the
verdict comes out through this process.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import select
import subprocess
import sys
import time

MAX_REPLY = 1048576
# The bridge takes 262144 bytes per frame, LF included. The margin covers the
# session ID and the wrapping the bridge adds on the way to the harness.
MAX_PROMPT_FRAME = 262144 - 4096
FORMAT = ("\n\nEnd your reply with exactly one line, and write it nowhere else:\n"
          "VERDICT {nonce}: APPROVE|REJECT H=<high> M=<medium> L=<low>\n")


class Refused(Exception):
    seat = None  # Set when a seat by that name may be left behind.


def left(message, seat):
    why = Refused(message)
    why.seat = seat
    return why


def require(ok, why):
    if not ok:
        raise Refused(why)


def verdict(text, nonce):
    """The nonce is new each run, so a line quoted from the source cannot count."""
    lines = text.strip().splitlines()
    pattern = "VERDICT " + nonce + r": (APPROVE|REJECT) H=(\d+) M=(\d+) L=(\d+)"
    found = re.fullmatch(pattern, lines[-1].strip()) if lines else None
    require(found is not None and text.count("VERDICT " + nonce) == 1, "no single verdict line")
    word, high, medium, low = found[1], int(found[2]), int(found[3]), int(found[4])
    require(word == "REJECT" or high == medium == 0, "approval with open findings")
    return dict(verdict=word, high=high, medium=medium, low=low)


def encode(message):
    return json.dumps(dict(message, jsonrpc="2.0")).encode() + b"\n"


def prompt_request(session, text):
    return dict(id=3, method="session/prompt",
                params=dict(sessionId=session, prompt=[dict(type="text", text=text)]))


class Bridge:
    def __init__(self, argv, env, approve, deadline):
        self.approve, self.deadline, self.pending, self.text = approve, deadline, b"", ""
        self.child = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)

    def send(self, message):
        try:
            self.child.stdin.write(encode(message))
            self.child.stdin.flush()
        except BrokenPipeError:
            raise Refused("bridge closed") from None

    def receive(self):
        while b"\n" not in self.pending:
            left = self.deadline - time.monotonic()
            stream = self.child.stdout
            require(left > 0 and select.select([stream], [], [], left)[0], "review timed out")
            chunk = os.read(stream.fileno(), 65536)
            require(chunk and len(self.pending) + len(chunk) <= MAX_REPLY, "bridge closed or oversize")
            self.pending += chunk
        line, _, self.pending = self.pending.partition(b"\n")
        return json.loads(line)

    def request(self, key, method, params):
        self.send(dict(id=key, method=method, params=params))
        while True:
            got = self.receive()
            if got.get("method") == "session/request_permission":
                self.answer(got)
            elif got.get("method") == "session/update":
                update = got["params"]["update"]
                if update.get("sessionUpdate") == "agent_message_chunk":
                    self.text += update["content"].get("text", "")
                    require(len(self.text) <= MAX_REPLY, "oversize reply")
            elif "method" not in got and got.get("id") == key:
                require("error" not in got, method + " failed")
                return got["result"]

    def answer(self, asked):
        kind = "allow_once" if self.approve else "reject_once"
        option = next((o["optionId"] for o in asked["params"]["options"] if o["kind"] == kind), None)
        outcome = dict(outcome="cancelled") if option is None else dict(outcome="selected", optionId=option)
        self.send(dict(id=asked["id"], result=dict(outcome=outcome)))

    def close(self):
        try:
            self.child.stdin.close()
        except BrokenPipeError:
            pass
        try:
            self.child.wait(timeout=120)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
        self.child.stdout.close()


def run(binary, venue, profile, prompt, output, cred=None, approve=False, timeout=1800):
    os.umask(0o077)
    body = Path(profile).read_bytes()
    config = json.loads(body)
    require(config.get("envelope") == "reviewer", "profile lacks envelope reviewer")
    env = dict(os.environ, POMAR_VENUE=str(venue))
    env.pop("POMAR_SOCKET", None)

    def call(*args):
        try:
            done = subprocess.run([binary, *args], capture_output=True, env=env, timeout=600)
            said = done.stderr.decode(errors="replace").strip().splitlines()
            require(done.returncode == 0, " ".join(args[:2]) + " failed" + (": " + said[-1][:200] if said else ""))
            return json.loads(done.stdout) if done.stdout.strip() else None
        except (subprocess.TimeoutExpired, ValueError):
            raise Refused(" ".join(args[:2]) + " gave no readable answer") from None

    seat, nonce = "review-" + secrets.token_hex(4), secrets.token_hex(8)
    asked = Path(prompt).read_text() + FORMAT.format(nonce=nonce)
    # Escaping can grow a task several times, so measure what will be sent.
    require(len(encode(prompt_request("x" * 64, asked))) <= MAX_PROMPT_FRAME,
            "task does not fit in one prompt frame")
    output = Path(output)
    output.mkdir(mode=0o700)
    # Only a creation that succeeded proves the seat is ours to remove. After a
    # failed or unanswered one the name may hold another seat: leave it alone.
    try:
        call("seat", "profile", seat, "--config", str(profile), "--create-workspace")
    except Refused as why:
        # A venue that lists every seat and not this name holds nothing of it.
        # A half-made seat makes the listing fail, so doubt keeps the files.
        try:
            absent = all(row["id"] != seat for row in call("seats"))
        except Refused:
            absent = False
        if absent:
            raise
        raise left(str(why) + "; nothing was cleaned up, check seat " + seat, seat) from None
    bridge = failure = None
    try:
        argv = [binary, "acp-bridge", "--seat", seat, "--venue", str(venue),
                "--auto-wake", "--park-on-exit"] + (["--cred", cred] if cred else [])
        bridge = Bridge(argv, env, approve, time.monotonic() + timeout)
        bridge.request(1, "initialize", dict(protocolVersion=1, clientCapabilities={}))
        session = bridge.request(2, "session/new", dict(cwd="/work", mcpServers=[]))["sessionId"]
        sent = prompt_request(session, asked)
        stop = bridge.request(sent["id"], sent["method"], sent["params"])["stopReason"]
        require(stop == "end_turn", "turn did not finish")
        reply = bridge.text
        row = call("seat", "status", seat)
        incarnation = row["incarnation"]
    except Refused as why:
        failure = why
        raise
    finally:
        if bridge is not None:
            bridge.close()
        # Remove the seat only on a confirmed clean stop; otherwise keep the evidence.
        try:
            row = call("seat", "status", seat)
            if row["phase"] == "running":
                call("seat", "stop", seat)
                row = call("seat", "status", seat)
            require(row["phase"] == "stopped" and (not row.get("incarnation") or row.get("clean") is True),
                    "stop unconfirmed")
            call("seat", "rm", seat)
        except Refused as why:
            earlier = str(failure) + "; then " if failure else ""
            raise left(earlier + str(why) + "; check seat " + seat + ", which may still exist", seat) from None
    (output / "reply.txt").write_text(reply)
    result = dict(verdict(reply, nonce), schema="pomar.envelope_review/v1", sourceSHA=config["sourceSHA"],
                  profileSHA256=hashlib.sha256(body).hexdigest(), incarnation=incarnation,
                  replySHA256=hashlib.sha256(reply.encode()).hexdigest(), requestsApproved=approve)
    (output / "verdict.json").write_text(json.dumps(result, sort_keys=True) + "\n")
    return result


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    for name in ("pomar", "venue", "profile", "prompt", "output"):
        ap.add_argument("--" + name, required=True)
    ap.add_argument("--cred")
    ap.add_argument("--approve-requests", action="store_true",
                    help="allow each permission request once instead of rejecting it; "
                         "tools a harness runs without asking are never stopped")
    ap.add_argument("--timeout", type=int, default=1800)
    a = ap.parse_args()
    try:
        print(json.dumps(run(a.pomar, a.venue, a.profile, a.prompt, a.output, a.cred,
                             a.approve_requests, a.timeout), sort_keys=True))
    except Refused as exc:
        sys.exit("Review refused: " + str(exc))
