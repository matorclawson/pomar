#!/usr/bin/env python3
"""Drive native session-log contracts through the Go session service."""

import argparse
import base64
from contextlib import contextmanager
import http.client
import json
from pathlib import Path
import re
import socket
import subprocess
import sys
import time
from urllib.parse import quote, urlencode


class SessionConnection(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__("sessions", timeout=1)
        self.path = str(path)

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.path)


def request(path, method, route, payload=None):
    connection = SessionConnection(path)
    try:
        body = None if payload is None else json.dumps(payload).encode()
        headers = {} if body is None else {"Content-Type": "application/json"}
        connection.request(method, route, body, headers)
        response = connection.getresponse()
        return response.status, response.headers, response.read()
    finally:
        connection.close()


@contextmanager
def service(binary, root):
    proc = subprocess.Popen(
        [binary, "session", "serve", "-root", str(root)],
        stdin=subprocess.DEVNULL, stdout=sys.stderr,
    )
    path = root / "sessions.sock"
    try:
        end = time.monotonic() + 8
        while proc.poll() is None and time.monotonic() < end:
            try:
                status, _, _ = request(path, "GET", "/v1/sessions")
            except (OSError, http.client.HTTPException):
                time.sleep(0.02)
            else:
                if status == 200:
                    break
        else:
            raise RuntimeError("session fixture did not become ready")
        yield path
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=8)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
                raise RuntimeError("session fixture did not shut down cleanly")
        if proc.returncode != 0:
            raise RuntimeError(f"session fixture exited {proc.returncode}")


def ok(data):
    return {"status": "ok", "data": data}


def record_bytes(path, labels, label_file, fields):
    label = fields["label"]
    if label in labels or re.fullmatch(r"[a-z]+", label) is None:
        raise ValueError("invalid or repeated fixture label")
    data = base64.b64decode(fields["output_base64"], validate=True)
    octal = "".join(f"\\{byte:03o}" for byte in data)
    status, _, body = request(path, "POST", "/v1/sessions", {
        "operation": f"logs-contract-{label}",
        "name": fields["name"],
        "path": "/bin/sh",
        "args": ["-c", 'printf "%b" "$1"; exec /bin/sleep 15', "fixture", octal],
        "env": ["PATH=/usr/bin:/bin", "TERM=xterm"],
        "cols": 60,
        "rows": 8,
    })
    if status != 200 and status != 201:
        raise RuntimeError(f"fixture session create returned HTTP {status}")
    session_id = json.loads(body)["id"]
    if re.fullmatch(r"[0-9a-f]{32}", session_id) is None or session_id in (
        "0" * 32, *labels.values()
    ):
        raise RuntimeError("fixture session ID is invalid or reused")
    route = f"/v1/sessions/by-id/{session_id}/logs"
    end = time.monotonic() + 5
    while time.monotonic() < end:
        status, _, body = request(path, "GET", route)
        if status == 200 and body == data:
            labels[label] = session_id
            label_file.write_text(json.dumps(labels) + "\n", encoding="utf-8")
            return ok({"recorded": True})
        time.sleep(0.02)
    raise RuntimeError("durable log did not acquire exact fixture bytes")


def log_page(path, labels, fields):
    by, target = fields["by"], fields["target"]
    if by == "name":
        route = f"/v1/sessions/{quote(target, safe='')}/logs"
    elif by in ("label", "literal_id"):
        session_id = labels[target] if by == "label" else target
        route = f"/v1/sessions/by-id/{quote(session_id, safe='')}/logs"
    else:
        raise ValueError("unknown fixture selector")
    if fields["query"]:
        route += "?" + urlencode(fields["query"])
    status, headers, body = request(path, "GET", route)
    if status == 200:
        if headers["Content-Type"] != "application/octet-stream":
            raise RuntimeError("log response did not carry raw bytes")
        truncated = headers["X-Pomar-Log-Truncated"]
        if truncated not in ("true", "false"):
            raise RuntimeError("invalid log truncation header")
        return ok({
            "output_base64": base64.b64encode(body).decode("ascii"),
            "from": int(headers["X-Pomar-Log-From"]),
            "size": int(headers["X-Pomar-Log-Size"]),
            "truncated": truncated == "true",
        })
    code = {
        (400, "usage"): "invalid_request",
        (404, "not_found"): "not_found",
    }.get((status, json.loads(body).get("kind")))
    if code is None:
        raise RuntimeError(f"unexpected log response HTTP {status}")
    return {"status": "error", "code": code}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--pomar", required=True, type=lambda val: str(Path(val).resolve()))
    args = parser.parse_args()
    raw = sys.stdin.buffer.read((1 << 20) + 1)
    if not raw or len(raw) > 1 << 20:
        raise ValueError("fixture request size is invalid")
    rows = [json.loads(line) for line in raw.splitlines()]
    workspace = Path(rows[0]["workspace"]).resolve(strict=True)
    if workspace.stat().st_mode & 0o077:
        raise ValueError("fixture workspace must be private")
    label_file = workspace / "log-labels.json"
    labels = json.loads(label_file.read_text()) if label_file.exists() else {}
    with service(args.pomar, workspace / "s") as path:
        for row in rows:
            if (row["schema"], row["fixture"], Path(row["workspace"]).resolve()) != (
                "pomar.operator-contract/v1", "session-log-pages-v1", workspace
            ):
                raise ValueError("mismatched fixture request")
            if row["operation"] == "session.record_bytes":
                result = record_bytes(path, labels, label_file, row["input"])
            elif row["operation"] == "session.log_page":
                result = log_page(path, labels, row["input"])
            else:
                raise ValueError("unknown fixture operation")
            print(json.dumps(result), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
