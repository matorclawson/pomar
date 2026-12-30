"""Offline script tests with explicit CLI doubles. No VM or vendor contact."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import gate_audit as audit
import gate_parent

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "examples"))
from kenn_verify_commit import bundle


class Audit(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.clean = dict(objects={}, unaccounted=0, reserved=dict(cpus=0, disk=0, memory=0))
        with subprocess.Popen(["true"]) as child:
            child.wait()
            self.pid = child.pid
        self.cli = self.root / "pomar"
        self.cli.write_text('#!/bin/sh\n[ "$*" = "venue status" ] || exit 2\ncat "$POMAR_VENUE/state"\n')
        self.cli.chmod(0o700)
        for kind, phases in audit.PHASES.items():
            venue = self.root / kind / "v"
            venue.mkdir(parents=True)
            path = self.root / (kind + ".json")
            audit.write(venue / "state", self.clean)
            if kind == "ci":
                ids = []
                for i, (name, phase) in enumerate(zip(("stop","done","failure","rejected"), phases)):
                    ident = "ci-%024x" % i
                    ids.append(ident)
                    d = venue / "attempts" / ident
                    d.mkdir(parents=True)
                    state = dict(id=ident, phase=phase, vm_stopped=True,
                                 host_phase="failed-stopped" if phase == "error" else "stopped")
                    if name != "rejected":
                        state["remaining"] = 0
                    audit.write(venue.parent / name, state)
                    audit.write(d / "teardown.json", dict(id=ident, host_phase=state["host_phase"],
                                host_pid=self.pid, vm_stopped=True, remaining=0))
                audit.ci(path, venue, ids)
            else:
                rows = [dict(incarnation="i-%016x"%i, host_pid=self.pid, host_phase=phase,
                             phase=phase, remaining=0, vm_stopped=True) for i, phase in enumerate(phases)]
                audit.capture(path, venue, kind, rows)
            audit.seal(path, self.clean)

    def summary(self):
        return audit.aggregate(str(self.cli), self.root, "kit", "profile")

    def test_complete(self):
        r = self.summary()
        self.assertEqual((r["attempts_verified"], r["incarnations_verified"]), (4,3))
        self.assertTrue(r["clean"] and r["host_pids_Exited"])

    def test_live_pid(self):
        self.assertFalse(audit.exited(os.getpid()))
        with patch.object(audit, "exited", return_value=False), patch.object(
                audit.time, "monotonic", side_effect=[0,6]), self.assertRaises(ValueError):
            self.summary()

    def test_bad_records(self):
        for kind in audit.PHASES:
            rows = audit.load(self.root / (kind + ".json"))["records"]
            for change in (dict(remaining=1), dict(remaining=False), dict(vm_stopped=False),
                           dict(host_pid=0), dict(phase="uncertain"), dict(extra="private")):
                with self.assertRaises(ValueError):
                    audit.validate(kind, [dict(rows[0], **change)] + rows[1:])
            with self.assertRaises(ValueError):
                audit.validate(kind, rows[:-1])
            with self.assertRaises(ValueError):
                audit.validate(kind, rows[:1]+rows[:-1])

    def test_late_drift(self):
        for changed in (dict(objects={"held":{}}), dict(unaccounted=1),
                        dict(reserved=dict(cpus=1, disk=0, memory=0))):
            (self.root/"headless/v/state").write_text(json.dumps(dict(self.clean, **changed)))
            with self.assertRaises(ValueError):
                self.summary()

    def test_tamper(self):
        (self.root / "ci.json").write_text("{}")
        with self.assertRaises(ValueError):
            self.summary()


class Git(unittest.TestCase):
    def test_detached_bundle(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            repo = root / "repo"
            def git(*args):
                return subprocess.check_output(["git","-C",repo,*args]).decode().strip()
            subprocess.check_call(["git","init","-q","-b","main",repo])
            for data in ("first","second"):
                (repo/"f").write_text(data)
                git("add","f")
                git("-c","user.name=Test","-c","user.email=t@example.invalid","commit","-qm",data)
            (repo/"f").write_text("dirty")
            before = git("show-ref"), git("status","--porcelain")
            for index, ref in enumerate(("main", git("rev-parse","HEAD~1"))):
                work = root / str(index)
                work.mkdir()
                path, sha = bundle(repo, ref, work)
                self.assertEqual(git("bundle","list-heads",str(path)),sha+" refs/heads/pomar-review")
                self.assertEqual(sha, git("rev-parse",ref))
                self.assertEqual(before,(git("show-ref"),git("status","--porcelain")))


class Inventory(unittest.TestCase):
    def test_source(self):
        import attribution
        attribution.check(ROOT)

    def test_drift(self):
        import attribution
        import shutil
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            for rel in ["DEPS.md", "NOTICE", "THIRD-PARTY.md", "CARGO-LICENSES.tsv",
                        "SWIFTPM-LICENSES.tsv", "host/Package.resolved", "rust/Cargo.lock"]:
                (base/rel).parent.mkdir(exist_ok=True, parents=True)
                shutil.copyfile(ROOT/rel, base/rel)
            for manifest in (ROOT/"rust").glob("pomar-*/Cargo.toml"):
                dest = base/manifest.relative_to(ROOT)
                dest.parent.mkdir()
                shutil.copyfile(manifest,dest)
            attribution.check(base)
            for rel in ["CARGO-LICENSES.tsv","SWIFTPM-LICENSES.tsv","DEPS.md"]:
                path = base/rel
                rows = path.read_bytes().splitlines(keepends=True)
                for change in [rows[:-1], rows+[rows[-1]]]:
                    with self.subTest(rel=rel, count=len(change)):
                        path.write_bytes(b"".join(change))
                        with self.assertRaises(ValueError):
                            attribution.check(base)
                path.write_bytes(b"".join(rows))
            for rel,old,new in [("rust/Cargo.lock","0.17.14","0.17.15"),
                                ("host/Package.resolved","0.45.0","0.45.1")]:
                path = base/rel
                data = path.read_text()
                self.assertIn(old,data)
                path.write_text(data.replace(old,new))
                with self.assertRaises(ValueError):
                    attribution.render(base)
                path.write_text(data)


class Bench(unittest.TestCase):
    def test_a_rejected_pinned_kit_leaves_a_receipt(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            kit = root / "kit"
            kit.mkdir()
            ran = root / "ran"
            (kit / "pomar").write_text(f"#!/bin/sh\ntouch '{ran}'\n")
            (kit / "pomar").chmod(0o700)
            profile, out = root / "profile.json", root / "out.json"
            profile.write_text("{}")
            done = subprocess.run(
                [sys.executable, "-B", str(ROOT / "tools/bench-live.py"), str(kit), str(profile),
                 str(root / "venue"), str(out), "--pinned-build", "--source-commit", "0" * 40],
                capture_output=True, text=True, timeout=120)
            self.assertEqual(done.returncode, 1, done.stderr)
            report = json.loads(out.read_text())
            self.assertEqual((report["measured"], report["teardown_ok"], report["error"]),
                             (False, False, "ValueError"))
            self.assertNotIn("build_record", report)
            self.assertFalse(ran.exists(), "a rejected kit was run")
            self.assertEqual(sorted(p.name for p in root.iterdir()), ["kit", "out.json", "profile.json"])


class GateParent(unittest.TestCase):
    def test_a_venue_is_not_scratch(self):
        # /tmp keeps the path short enough for the socket limit.
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            parent = Path(tmp).resolve()
            gate_parent.validate(str(parent))
            child = parent / "c"
            child.mkdir(mode=0o700)
            (parent / "venue.json").write_text("{}")
            for scratch in (parent, child):
                with self.assertRaisesRegex(SystemExit, "protected Pomar state"):
                    gate_parent.validate(str(scratch))


if __name__ == "__main__":
    unittest.main(verbosity=2)
