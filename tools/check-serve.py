"""Native smoke gate for filesystem socket custody, CLI routing and replay. No VM."""
import json
import os
from pathlib import Path
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time

from gate_parent import validate

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sdk/python"))
from pomar import MCP, Pomar


def require(ok):
    if not ok:
        raise RuntimeError("serve gate failed")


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
                   environment="seat-demo", session="s-demo", agent="codex", mode="rpc",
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
                require(stat.S_IMODE(sock.stat().st_mode) == 0o600)
                require(call("venue", "status")[0]["unaccounted"] == 0)
                require(call("venue", "status", "-root", str(root))[0]["unaccounted"] == 0)
                env["POMAR_SOCKET"] = str(sock)
                require(call("venue", "status", "-root", str(root))[0]["unaccounted"] == 0)
                require(call("venue", "status", "--root", str(root))[0]["unaccounted"] == 0)
                env.pop("POMAR_SOCKET")
                require(call("seats")[0][0]["phase"] == "running")
                args = ("turn", "start", name, "--idempotency-key", "demo", "--until-field", "type=result")
                t = call(*args, data=b'{"id":1}\n')[0]["turn_id"]
                with server.accept()[0] as peer:
                    peer.settimeout(5)
                    require(json.loads(peer.makefile("rb").readline()) == {"id": 1})
                    call("turn", "start", name, data=b'{}\n', fail=True)
                    peer.sendall(b'{"type":"text"}\n{"type":"result"}\n')
                    require(call("turn", "wait", t, "--timeout-ms", "4000")[0]["status"] == "completed")
                # An inbound request can reuse the original id. Only the
                # terminal inbound response completes the turn.
                turn = call("turn", "start", name, data=b'{"id":"1","method":"ask"}\n')[0]["turn_id"]
                with server.accept()[0] as peer:
                    peer.settimeout(5)
                    incoming = peer.makefile("rb")
                    require(json.loads(incoming.readline())["method"] == "ask")
                    peer.sendall(b'{"jsonrpc":"2.0","method":"session/request_permission","id":"1"}\n')
                    with subprocess.Popen([binary, "turn", "stream", turn, "--from-seq", "2"],
                                          env=env, stdout=subprocess.PIPE, bufsize=0) as watcher:
                        try:
                            import select
                            require(select.select([watcher.stdout], [], [], 5)[0])
                            frame = json.loads(watcher.stdout.readline())
                            require(frame["seq"] == 2 and frame["data"]["method"] == "session/request_permission")
                            reply = ("turn", "reply", turn, "--expect-seq", str(frame["seq"]))
                            answer = b'{"jsonrpc":"2.0","id":"1","result":{"decision":"decline"}}\n'
                            require(call(*reply, data=answer)[0]["seq"] == 3)
                            require(json.loads(incoming.readline()) == json.loads(answer))
                            call(*reply, data=answer, fail=True)
                            peer.sendall(b'{"id":"1","result":"done"}\n')
                            rest = [json.loads(line) for line in watcher.communicate(timeout=5)[0].splitlines()]
                            require(watcher.returncode == 0 and [x["seq"] for x in rest] == [3, 4, 5])
                            require(rest[0]["direction"] == "out" and rest[0]["data"] == json.loads(answer))
                            require(rest[-1]["event"] == "turn.completed")
                        finally:
                            if watcher.poll() is None:
                                watcher.kill()
                    call("turn", "reply", turn, data=answer, fail=True)
                    incoming.close()
                print("PASS same-stream callback, stale reply rejection, ordered replay and terminal fencing")
                proc.kill()
                proc.wait(timeout=5)
                proc = launch()
                require(call(*args, data=b'{"id":1}\n')[0]["turn_id"] == t)
                replay = call("turn", "stream", t, "--from-seq", "2")
                require([x["seq"] for x in replay] == [2, 3, 4])
                require(call("turn", "stream", t, "--from-seq", "4")[0]["seq"] == 4)
                require(call("turn", "stream", t, "--from-seq", "5") == [])
                timed = call("turn", "start", name, "--timeout-ms", "300",
                             data=b'{"id":88,"method":"quiet"}\n')[0]["turn_id"]
                with server.accept()[0] as peer:
                    peer.settimeout(4)
                    require(peer.recv(4096))
                    for _ in range(200):
                        if (runtime / "stop").exists():
                            break
                        time.sleep(.02)
                    require((runtime / "stop").exists())
                    require(call("turn", "status", timed)[0]["status"] == "running")
                    require(call("seat", "status", name)[0]["active_turn_id"] == timed)
                    call("turn", "start", name, data=b'{}\n', fail=True)
                    pending = root / "ledger/pending"
                    pending.write_text(json.dumps(dict(row, phase="stopped", clean=True)))
                    pending.replace(root / "ledger/seat-demo")
                    waited = subprocess.run([binary, "turn", "wait", timed, "--timeout-ms", "4000"],
                                            capture_output=True, env=env, timeout=6)
                    require(waited.returncode != 0)
                    result = json.loads(waited.stdout)
                    require(result["status"] == "timed_out" and result["teardown"] == "stopped")
                    require(call("seat", "status", name)[0]["phase"] == "stopped")
                    print("PASS deadline held seat busy until owner acknowledged stop")
                # The turns above, listed by a live daemon to both clients.
                venue = call("venue", "status")[0]["venue_id"]
                listed = call("turn", "incidents", "--venue-id", venue)[0]
                require({t, turn, timed} <= {r["turn"] for r in listed["incidents"]})
                first = call("turn", "incidents", "--venue-id", venue, "--limit", "1")[0]
                rest = call("turn", "incidents", "--venue-id", venue, "--after", first["next"])[0]
                require(first["incidents"] + rest["incidents"] == listed["incidents"])
                client = Pomar(str(binary), tmp)
                client.env = env
                with MCP(client) as mcp:
                    require(mcp.call("turn_incidents", venue_id=venue) == listed)
                print("PASS incident listing through CLI and MCP", flush=True)
                call("daemon", "stop", "--socket", str(sock))
                require(proc.wait(timeout=5) == 0 and not sock.exists())
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
        # A daemon may disappear at a frame boundary, before or after deltas.
        # Neither disconnect is a terminal confirmation.
        for frames in (b"", b'{"event":"turn.delta","seq":1}\n'):
            with socket.socket(socket.AF_UNIX) as fake:
                fake.bind(str(sock))
                sock.chmod(0o600)
                fake.listen()
                def disconnect():
                    with fake.accept()[0] as peer:
                        peer.recv(4096)
                        peer.sendall(frames)
                worker = threading.Thread(target=disconnect)
                worker.start()
                try:
                    call("turn", "stream", "t-test", fail=True)
                finally:
                    worker.join(timeout=5)
                    require(not worker.is_alive())
                sock.unlink()
        # The largest page the daemon can answer reaches both clients whole.
        rows = [{key: "%03d" % n + "x" * 125 for key in ("turn", "seat", "incarnation")}
                for n in range(256)]
        page = {"incidents": rows, "coverage": "incomplete", "next": rows[-1]["turn"]}
        with socket.socket(socket.AF_UNIX) as fake:
            fake.bind(str(sock))
            sock.chmod(0o600)
            fake.listen()
            fake.settimeout(10)
            def answer():
                for _ in range(2):
                    with fake.accept()[0] as peer:
                        peer.makefile("rb").readline()
                        peer.sendall(json.dumps(page).encode() + b"\n")
            worker = threading.Thread(target=answer)
            worker.start()
            try:
                args = ("turn", "incidents", "--venue-id", "v-1", "--limit", "256")
                require(call(*args)[0] == page)
                client = Pomar(str(binary), tmp)
                client.env = env
                with MCP(client) as mcp:
                    require(mcp.call("turn_incidents", venue_id="v-1", limit=256) == page)
            finally:
                worker.join(timeout=15)
                require(not worker.is_alive())
            sock.unlink()
        print("PASS maximum incident page through CLI and MCP")
    print("PASS private socket, CLI, writer exclusion, daemon restart, dedup, replay and shutdown")


if __name__ == "__main__":
    main()
