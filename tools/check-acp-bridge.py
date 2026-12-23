"""Exercise both CLI processes with a synthetic running guest. No VM or credentials."""
import json
import os
from pathlib import Path
import socket
import select
import subprocess
import sys
import tempfile
import time

from gate_parent import validate


def require(ok):
    if not ok:
        raise RuntimeError("ACP gate failed")


def main():
    validate(os.environ["POMAR_TEST_TMP_ROOT"])
    binary = Path(sys.argv[1]).resolve(strict=True)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir=os.environ["POMAR_TEST_TMP_ROOT"]) as tmp:
        root = Path(tmp) / "v"
        env = dict(os.environ, POMAR_VENUE=str(root))
        env.pop("POMAR_SOCKET", None)

        def call(*args, data=b"", fail=False):
            run = subprocess.run([binary, *args], input=data, capture_output=True, env=env, timeout=10)
            require((run.returncode != 0) == fail)
            if not fail:
                return [json.loads(line) for line in run.stdout.splitlines()]

        call("venue", "init", "--rpc-only")
        name = "demo"
        inc = "i-0123456789abcdef"
        folder = root / "retained" / name
        runtime = folder / inc
        runtime.mkdir(parents=True)
        row = dict(id=name, kind="seat", state="ready", phase="starting", incarnation=inc,
                   environment="seat-demo", session="s-demo", agent="agy", mode="rpc",
                   dev=folder.stat().st_dev, ino=folder.stat().st_ino, cpus=1, memory=1024,
                   disk=4096, logical_disk=8)
        row["class"] = "retained"
        (folder / "workspace.ext4").write_bytes(b"retained")
        row["disk_inode"] = (folder / "workspace.ext4").stat().st_ino
        (root / "ledger/seat-demo").write_text(json.dumps(row))
        (runtime / "rust-trial.json").write_text(json.dumps(row))
        (runtime / ("vm-status-" + inc + ".json")).write_text(
            json.dumps(dict(row, phase="running", vm_stopped="false")))
        sock = root / "pomar.sock"

        def launch():
            child = subprocess.Popen([binary, "serve", "--venue", root, "--max-active-seats", "1"],
                                     env=env, stdin=subprocess.DEVNULL)
            try:
                for _ in range(200):
                    require(child.poll() is None)
                    if sock.is_socket():
                        status = subprocess.run([binary, "daemon", "status"], env=env,
                                                capture_output=True, timeout=5)
                        if status.returncode == 0 and json.loads(status.stdout)["pid"] == child.pid:
                            return child
                    time.sleep(.025)
                raise RuntimeError("listener unavailable")
            except BaseException:
                child.kill()
                child.wait()
                raise

        require(call("venue", "status")[0]["unaccounted"] == 0)
        (runtime / "denied-hosts.json").write_text(json.dumps(["catalog.test:443", "invalid/path", "127.0.0.1:443"]))
        require(call("seat", "status", name)[0]["denied_hosts"] == ["catalog.test:443"])
        print("PASS workspace accounting and sanitized denied host status", flush=True)
        with socket.socket(socket.AF_UNIX) as server:
            server.bind(str(runtime / "rpc.sock"))
            (runtime / "rpc.sock").chmod(0o600)
            server.listen()
            server.settimeout(5)
            proc = launch()
            try:
                def wait(path):
                    for _ in range(300):
                        if path.exists():
                            return
                        time.sleep(.02)
                    raise RuntimeError("owner request missing")

                def diff(body):
                    req = runtime / "diff/request"
                    wait(req)
                    key = json.loads(req.read_bytes())
                    require(key.startswith("patch-") and key.isascii() and key.replace("-", "").isalnum())
                    req.unlink()
                    (req.parent / key).mkdir()
                    (req.parent / key / key).write_bytes(body)
                    (req.parent / ("done-" + key)).touch()

                def packet(**args):
                    return json.dumps(dict(jsonrpc="2.0", **args)).encode() + b"\n"

                for action in ("cancel", "park", "sigterm", "eof"):
                    stop = runtime / "stop"
                    stop.unlink(missing_ok=True)
                    pending = root / "ledger/pending"
                    pending.write_text(json.dumps(row))
                    pending.replace(root / "ledger/seat-demo")
                    child = subprocess.Popen(
                        [binary, "acp-bridge", "--seat", name, "--auto-wake", "--park-on-exit"],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                        env=env, bufsize=0)

                    def receive():
                        require(select.select([child.stdout], [], [], 6)[0])
                        return json.loads(child.stdout.readline())

                    try:
                        child.stdin.write(packet(id=0, method="initialize"))
                        diff(b"dirty")
                        require(receive()["error"]["message"].startswith("workspace has uncommitted"))
                        for i, method in enumerate(("initialize", "session/new", "session/set_mode",
                                                     "session/prompt", "session/prompt"), 1):
                            if i == 5 and action == "park":
                                child.stdin.close()
                                break
                            child.stdin.write(packet(id=i, method=method, params={"sessionId": "s"}))
                            if i <= 2:
                                diff(b"")
                            with server.accept()[0] as peer:
                                peer.settimeout(5)
                                with peer.makefile("rb") as reader:
                                    request = json.loads(reader.readline())
                                    require(request["method"] == method and request["id"] == i)
                                    if i == 2:
                                        require(request["params"]["cwd"] == "/work")
                                    if i == 4:
                                        for n in (1, 2):
                                            peer.sendall(packet(method="session/update", params={"index": n}))
                                            require(receive()["params"]["index"] == n)
                                        peer.sendall(packet(id="ask", method="session/request_permission"))
                                        require(receive()["id"] == "ask")
                                        # The journal moves on while the client decides.
                                        peer.sendall(packet(method="session/update", params={"index": 3}))
                                        require(receive()["params"]["index"] == 3)
                                        answer = packet(id="ask", result={"outcome": {"outcome": "cancelled"}})
                                        child.stdin.write(answer)
                                        require(json.loads(reader.readline()) == json.loads(answer))
                                    if i == 5:
                                        if action == "cancel":
                                            child.stdin.write(packet(method="session/cancel", params={"sessionId": "s"}))
                                        elif action == "sigterm":
                                            child.terminate()
                                        else:
                                            child.stdin.close()
                                        wait(stop)
                                        break
                                    done = packet(id=i, result={"sessionId": "s"})
                                    peer.sendall(done)
                                    require(receive() == json.loads(done))
                        wait(stop)
                        require(child.poll() is None)
                        pending.write_text(json.dumps(dict(row, phase="stopped", clean=True)))
                        pending.replace(root / "ledger/seat-demo")
                        if action == "cancel":
                            require(receive()["result"]["stopReason"] == "cancelled")
                        require(child.wait(timeout=6) == 0)
                        require(not child.stdout.read() and not child.stderr.read())
                        require(call("seat", "status", name)[0]["phase"] == "stopped")
                        print("PASS dirty refusal, handshake, stream, callback and", action)
                    finally:
                        if child.poll() is None:
                            child.kill()
                            child.wait()
                        child.stdin.close()
                        child.stdout.close()
                        child.stderr.close()
                call("daemon", "stop", "--socket", str(sock))
                require(proc.wait(timeout=5) == 0)
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()


if __name__ == "__main__":
    main()
