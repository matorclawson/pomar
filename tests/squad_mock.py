"""Exercise the driver with real Git, both synthetic shell scripts and a signed CI double."""
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
import nonlinear_squad_demo as demo
import verified_review
from pomar import PomarError


def encode(x):
    return json.dumps(x, separators=(",", ":"), sort_keys=True).encode()


class Double:
    def __init__(self, root, fail):
        self.root, self.fail = root, fail
        self.seat = None
        self.turns = []
        self.key = Ed25519PrivateKey.generate()
        self.pub = self.key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
        self.binary = "fake"
        self.env = os.environ

    def __enter__(self):
        return self

    def __exit__(self, *args):
        pass

    def _run(self, *args):
        assert args == ("attempt", "signing-key")
        return self.pub

    def request(self, *args):
        return {"tools":[{"name":"pomar_rpc_call"}]}

    def call(self, op, *args, **a):
        if op == "venue_status":
            assert self.seat is None
            return dict(objects={}, reserved=dict(cpus=0,memory=0,disk=0),
                        disk_promised_bytes=0, unaccounted=0, rpc_only=True)
        if op == "seat_create":
            assert self.seat is None
            self.seat = a["name"]
            cfg = json.loads(Path(a["config"]).read_bytes())
            self.repo = self.root / self.seat
            demo.git(self.root, "init", "-q", self.seat)
            demo.git(self.repo, "fetch", "-q", cfg["sourceBundle"], "refs/heads/pomar-review")
            demo.git(self.repo, "checkout", "-q", "--detach", cfg["sourceSHA"])
            self.inc = "i-" + self.seat
            return {}
        if op == "seat_up":
            if a.get("mode") == "pty":
                raise PomarError("pty")
            return dict(mode="rpc",incarnation=self.inc)
        if op in ("session_send","session_state"):
            raise PomarError("pty")
        if op == "rpc_call":
            if self.inc != a["incarnation"]:
                raise PomarError("stale")
            method = a["request"]["method"]
            self.turns.append(method)
            body = demo.WORKER if method == "work" else demo.REVIEWER
            raw = subprocess.check_output(["/bin/sh","-c",body.decode(),"codex","app-server"],
                                          cwd=self.repo, input=encode(a["request"])+b"\n")
            return json.loads(raw.splitlines()[-1])
        if op == "seat_diff":
            data = demo.git(self.repo, "diff", "--binary","HEAD","--")
            return dict(encoding="base64",patch=base64.b64encode(data).decode())
        if op == "seat_status":
            return dict(phase="running",incarnation=self.inc)
        if op == "seat_stop":
            return dict(phase="stopped",clean=True,incarnation=self.inc)
        if op == "seat_rm":
            self.seat = None
            return {}
        if op == "ci_run":
            assert self.seat is None
            self.turns.append("ci")
            cfg = json.loads(Path(a["config"]).read_bytes())
            pins = dict(bundleSHA256=demo.digest(cfg["sourceBundle"]),sourceSHA=cfg["sourceSHA"],
                        specSHA256=demo.hashlib.sha256(encode(dict(argv=a["argv"],outputs=[],seconds=a["timeout"]))).hexdigest())
            body = dict(id="ci-test",pins=pins,exit=0,phase="passed",remaining=0,vm_stopped=True)
            self.doc = dict(body=body,signature=self.key.sign(encode(body)).hex())
            return body
        if op == "ci_wait":
            return dict(phase="failed" if self.fail else "passed")
        if op == "ci_result":
            (self.root/"doc").write_bytes(encode(self.doc))
            return self.doc
        if op == "attempt" and args == ("rm","ci-test"):
            return None
        if op == "result":
            doc = json.loads(Path(args[1]).read_bytes())
            self.key.public_key().verify(bytes.fromhex(doc["signature"]),encode(doc["body"]))
            return dict(id="ci-test",verified=True,phase="passed")
        raise AssertionError(op)


class Squad(unittest.TestCase):
    def exercise(self, fail):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td).resolve()
            d = Double(root, fail)
            (root/"cfg").write_text('{"allowedHosts":[]}')
            (root/"pub").write_bytes(d.pub)
            binary = root/"pomar"
            binary.write_text('#!/bin/sh\ncat "$POMAR_VENUE/doc"\n')
            binary.chmod(0o700)
            def client(*args):
                d.binary = str(binary)
                return d
            with patch.dict(os.environ,POMAR_TEST_TMP_ROOT=str(root),POMAR_VENUE=str(root)), patch.object(
                demo,"Pomar",client), patch.object(demo,"MCP",lambda p:p), patch.object(
                verified_review,"Pomar",client), patch.object(verified_review,"MCP",lambda p:p):
                args = (str(binary),root/"cfg",root/"pub",root/"result")
                if fail:
                    with self.assertRaisesRegex(RuntimeError,"job did not pass"):
                        demo.run(*args)
                    self.assertFalse((root/"result/verdict.json").exists())
                    self.assertEqual(d.turns,["work","ci"])
                else:
                    verdict=demo.run(*args)
                    self.assertEqual(d.turns,["work","ci","review"])
                    self.assertEqual(verdict["verdict"],"SPARRING_PASS")
                    self.assertEqual(verdict["patchSHA256"],demo.digest(root/"result/worker.patch"))
                self.assertIsNone(d.seat)

    def test_pass(self):
        self.exercise(False)

    def test_fail(self):
        self.exercise(True)


if __name__ == "__main__":
    unittest.main(verbosity=2)
