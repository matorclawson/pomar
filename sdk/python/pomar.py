"""Same-owner Pomar CLI client. Treat screens, RPC messages and patches as private."""
from __future__ import annotations
import json
import os
from pathlib import Path
import select
import subprocess
import time
from typing import Any, Optional, Mapping

Record = dict[str, Any]


class PomarError(RuntimeError):
    pass


class RPC:
    """Single reader/writer. Closing this stream leaves the seat running."""
    def __init__(self, child: subprocess.Popen):
        self.child = child
        self.pending = bytearray()

    def __enter__(self) -> RPC:
        return self

    def __exit__(self, *args: Any) -> None:
        self.child.terminate()
        try:
            self.child.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
        self.child.stdin.close()
        self.child.stdout.close()

    def send(self, obj: Record) -> None:
        data = json.dumps(obj, allow_nan=False, separators=(",", ":")).encode() + b"\n"
        if len(data) > 1048576:
            raise ValueError("oversize RPC message")
        self.child.stdin.write(data)
        self.child.stdin.flush()

    def receive(self, timeout: float = 15) -> Record:
        end = time.monotonic() + timeout
        while b"\n" not in self.pending:
            if len(self.pending) >= 1048576:
                raise PomarError("oversize RPC response")
            stream = self.child.stdout
            if not select.select([stream], [], [], max(0, end - time.monotonic()))[0]:
                raise TimeoutError("RPC response")
            chunk = os.read(stream.fileno(), min(65536, 1048576 - len(self.pending)))
            if not chunk:
                raise PomarError("RPC disconnected")
            self.pending.extend(chunk)
        line, _, self.pending = self.pending.partition(b"\n")
        obj = json.loads(line)
        if not isinstance(obj, dict):
            raise PomarError("expected RPC object")
        return obj


class Pomar:
    def __init__(self, binary: str, venue: str):
        self.binary = str(Path(binary).resolve(strict=True))
        self.env = dict(os.environ, POMAR_VENUE=str(Path(venue).resolve(strict=True)))

    def _run(self, *args: str, data: bytes = b"", extra: Optional[Mapping[str, str]] = None) -> bytes:
        p = subprocess.run([self.binary, *args], input=data, capture_output=True,
                           env={**self.env, **(extra or {})}, timeout=420)
        if p.returncode:
            raise PomarError(" ".join(args[:2]) + " failed")
        return p.stdout

    def call(self, *args: str) -> Any:
        data = self._run(*args)
        return json.loads(data) if data else None

    def put(self, key: str, agent: str, values: Optional[Mapping[str, str]] = None,
            directory: Optional[str] = None) -> Record:
        args = ["cred", "put", key, "--agent", agent]
        if directory:
            args.extend(["--dir", directory])
        allowed = {"agy": {"GEMINI_API_KEY", "GOOGLE_API_KEY", "AGY_ADC_AUTH"},
                   "codex": {"OPENAI_API_KEY"}, "claude": {"ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"}}
        for name in values or {}:
            if name not in allowed[agent]:
                raise ValueError("unexpected auth field")
            args.extend(["--env", name])
        return json.loads(self._run(*args, extra=values))

    def create(self, seat: str, profile: str) -> Record:
        return self.call("seat", "profile", seat, "--config", profile, "--create-workspace")

    def _change(self, seat: str, op: str, cred: Optional[str], mode: Optional[str], *args: str) -> Record:
        return self.call("seat", op, seat, *args, *(["--cred", cred] if cred else []),
                         *(["--mode", mode] if mode else []))

    def up(self, seat: str, cred: Optional[str] = None, mode: Optional[str] = None) -> Record:
        return self._change(seat, "up", cred, mode)

    def rotate_cred(self, seat: str, cred: str, mode: Optional[str] = None) -> Record:
        return self._change(seat, "rotate-cred", cred, mode)

    def switch(self, seat: str, profile: str, cred: Optional[str] = None, mode: Optional[str] = None) -> Record:
        return self._change(seat, "switch", cred, mode, "--config", profile)

    def state(self, seat: str, incarnation: str) -> Record:
        return self.call("session", "state", seat, "--incarnation", incarnation)

    def send(self, state: Record, data: bytes, paste: bool = False) -> None:
        self._run("session", "paste" if paste else "send", state["id"],
                  "--incarnation", state["incarnation"], "--expect-epoch", str(state["epoch"]),
                  "--expect-seq", str(state["output_seq"]), data=data)

    def rpc_call(self, seat: str, incarnation: str, request: Record, timeout_ms: int = 30000) -> Record:
        raw = json.dumps(request, allow_nan=False, separators=(",", ":")).encode() + b"\n"
        return json.loads(self._run("session", "rpc-call", seat, "--incarnation", incarnation,
                                    "--timeout-ms", str(timeout_ms), data=raw))

    def rpc(self, seat: str, incarnation: str) -> RPC:
        return RPC(subprocess.Popen([self.binary, "session", "rpc", seat, "--incarnation", incarnation],
                                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=self.env))

    def diff(self, seat: str, incarnation: str) -> bytes:
        return self._run("seat", "diff", seat, "--incarnation", incarnation)

    def stop(self, seat: str) -> Record:
        return self.call("seat", "stop", seat)

    def remove(self, seat: str) -> None:
        self.call("seat", "rm", seat)


class MCP:
    """Synchronous stdio MCP client. Keep raw results inside the trusted operator process."""
    def __init__(self, client: Pomar):
        self.client = client
        self.serial = 0

    def __enter__(self) -> MCP:
        self.child = subprocess.Popen([self.client.binary, "mcp"], stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, env=self.client.env)
        try:
            self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "pomar-sdk", "version": "19"}})
            self.write({"jsonrpc": "2.0", "method": "notifications/initialized"})
            return self
        except BaseException:
            self.__exit__()
            raise

    def __exit__(self, *args: Any) -> None:
        self.child.stdin.close()
        self.child.stdout.close()
        try:
            self.child.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()

    def write(self, msg: Record) -> None:
        raw = json.dumps(msg, allow_nan=False).encode() + b"\n"
        if len(raw) > 1048576:
            raise ValueError("oversize MCP request")
        self.child.stdin.write(raw)
        self.child.stdin.flush()

    def request(self, method: str, params: Record) -> Record:
        self.serial += 1
        self.write({"jsonrpc": "2.0", "id": self.serial, "method": method, "params": params})
        raw = self.child.stdout.readline(16 << 20)
        if not raw.endswith(b"\n"):
            raise PomarError("incomplete MCP response")
        reply = json.loads(raw)
        if reply.get("id") != self.serial or "error" in reply or reply.get("jsonrpc") != "2.0":
            raise PomarError("invalid or refused MCP request")
        return reply["result"]

    def call(self, tool: str, **arguments: Any) -> Any:
        result = self.request("tools/call", {"name": "pomar_" + tool, "arguments": arguments})
        if result.get("isError"):
            raise PomarError("MCP tool refused")
        return json.loads(result["content"][0]["text"])
