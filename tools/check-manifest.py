"""Offline manifest gate. Only inert synthetic inputs, never start a VM."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from gate_parent import validate


def main():
    parent = os.environ["POMAR_TEST_TMP_ROOT"]
    validate(parent)
    binary = Path(sys.argv[1]).resolve(strict=True)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir=parent) as d:
        tmp = Path(d)
        root = tmp / "v"
        seed = tmp / "seed"
        (seed / "store").mkdir(parents=True)
        digest = hashlib.sha256(b"fixture").hexdigest()
        for name, data in [("base.img", "fixture"), (".pomar-disposable-trial", digest)]:
            (seed / name).write_text(data)
            (seed / name).chmod(0o400)
        archive = tmp / "archive"
        archive.write_bytes(b"fixture")
        bundle = tmp / "source.bundle"
        sha = "a" * 40
        bundle.write_text(f"# v2 git bundle\n{sha} refs/heads/trial\n\n")
        manifest = tmp / "pomar.yaml"
        text = f"""schema: pomar.manifest/v1
venue:
  path: {root}
  idle_ttl: 600
  max_active_seats: 2
defaults:
  seed: {seed}
  kernel: {archive}
  source_bundle: {bundle}
  source_sha: "{sha}"
  init_ref: init
  init_digest: sha256:{digest}
  image_ref: image
  image_digest: sha256:{digest}
  cpus: 1
  memory_bytes: 1073741824
harnesses:
  agy:
    archive: {archive}
    sha256: {digest}
    version: 1.6.0
seats:
  demo:
    agent: agy
    network_tier: restricted
"""
        manifest.write_text(text)

        def invoke(op, fail=False):
            result = subprocess.run([binary, op, "-f", manifest, "--json"],
                                    capture_output=True, timeout=15)
            if (result.returncode != 0) != fail:
                raise RuntimeError(result.stderr.decode() or "unexpected success")
            if not fail:
                return json.loads(result.stdout)

        def snapshot():
            return [(p, p.stat().st_ino, p.stat().st_mtime_ns) for p in sorted(root.rglob("*"))]

        # A reviewer envelope plans with the vendor's hosts and nothing wider.
        sealed = text + "    envelope: reviewer\n"
        manifest.write_text(sealed)
        invoke("plan")
        for wider in ["    extra_hosts: [github.com]\n", "    mounts: [{}]\n"]:
            manifest.write_text(sealed + wider)
            invoke("plan", fail=True)
        manifest.write_text(sealed.replace("network_tier: restricted", "network_tier: balanced"))
        invoke("plan", fail=True)
        manifest.write_text(sealed.replace("  path:", "  rpc_only: false\n  path:"))
        invoke("plan", fail=True)
        manifest.write_text(text)
        assert not root.exists()
        before = invoke("plan")
        assert before == invoke("plan") and not root.exists()
        assert before["changes"] == invoke("apply")["changes"] == 2
        saved = snapshot()
        assert invoke("plan")["changes"] == invoke("apply")["changes"] == 0
        assert saved == snapshot()
        mirror = root / ".profiles/demo.json"
        assert mirror.stat().st_mode & 0o777 == 0o600
        profile = json.loads(mirror.read_bytes())
        assert len(profile["allowedHosts"]) == 4
        disk = root / "retained/demo/workspace.ext4"
        inode = disk.stat().st_ino
        ledger = root / "ledger/seat-demo"
        manifest.write_text(text + "    disk_sync: full\n")
        assert invoke("apply")["actions"][-1]["action"] == "seat.switch"
        assert json.loads(mirror.read_bytes())["diskSync"] == "full"
        saved = snapshot()
        result = subprocess.run([binary, "run", "--config", mirror, "--", "/bin/true"],
                                env=dict(os.environ, POMAR_VENUE=str(root)),
                                capture_output=True, timeout=5)
        assert result.returncode and b"CI rejects disk synchronization overrides" in result.stderr
        assert saved == snapshot()
        manifest.write_text(text)
        assert invoke("apply")["actions"][-1]["action"] == "seat.switch"
        assert disk.stat().st_ino == inode
        old = ledger.read_bytes()
        manifest.write_text(text.replace("restricted", "balanced"))
        ledger.write_text(json.dumps(dict(json.loads(old), phase="running")))
        saved = snapshot()
        assert invoke("plan")["blocked"]
        invoke("apply", fail=True)
        assert saved == snapshot()
        ledger.write_bytes(old)
        assert invoke("apply")["actions"][-1]["action"] == "seat.switch"
        assert invoke("plan")["changes"] == 0 and disk.stat().st_ino == inode
        assert len(json.loads(mirror.read_bytes())["allowedHosts"]) == 16
        manifest.write_text(text.rsplit("\nseats:", 1)[0]+"\nseats: {}\n")
        assert invoke("apply")["warnings"] and disk.exists()
        manifest.write_text(text.replace("restricted", "airgapped"))
        assert invoke("apply")["changes"] == 1
        assert json.loads(mirror.read_bytes())["allowedHosts"] == []
        alpha = text.replace("schema: pomar.manifest/v1",
                             "apiVersion: pomar.dev/v1alpha1\nkind: PomarConfig").replace(
                                 "agent: agy", "harness: antigravity").replace(
                                     "network_tier: restricted",
                                     "idleTtlSecs: 60\n    network:\n      tier: restricted")
        manifest.write_text(alpha)
        assert invoke("apply")["changes"] == 1
        assert json.loads(ledger.read_bytes())["idle_ttl"] == 60
        assert invoke("plan")["changes"] == 0
        with tempfile.TemporaryDirectory(prefix="pomar-share-", dir=Path.home().resolve()) as source:
            share = Path(source)
            share.chmod(0o700)
            mounted = text + f"""    mounts:
      - source: {share}
        target: /mnt/data
    cdp:
      endpoint: "ws://127.0.0.1:9222/path@ok"
      allowed_hosts: ["127.0.0.1"]
"""
            manifest.write_text(mounted)
            plan = invoke("plan")
            assert plan["actions"][-1]["mounts"][0]["readOnly"]
            assert invoke("apply")["changes"] == 1
            profile = json.loads(mirror.read_bytes())
            assert profile["cdp"]["endpoint"].endswith("/path@ok")
            assert "127.0.0.1" not in profile["allowedHosts"]
            assert invoke("plan")["changes"] == 0
            result = subprocess.run([binary, "run", "--config", mirror, "--", "/bin/true"],
                                    env=dict(os.environ, POMAR_VENUE=str(root)),
                                    capture_output=True, timeout=5)
            assert result.returncode and b"CI rejects directory shares" in result.stderr
            rw = mounted.replace("target: /mnt/data", "name: data\n        mode: rw")
            manifest.write_text(rw)
            assert invoke("plan")["actions"][-1]["action"] == "seat.switch"
            prior = ledger.read_bytes()
            ledger.write_text(json.dumps(dict(json.loads(prior), phase="running")))
            snap = snapshot()
            invoke("apply", fail=True)
            assert snapshot() == snap
            ledger.write_bytes(prior)
            assert invoke("apply")["changes"] == 1
            assert not json.loads(mirror.read_bytes())["mounts"][0]["readOnly"]
            assert invoke("apply")["changes"] == 0
            for bad in ["user@127.0.0.1", "127.0.0.1@evil.example", "other.example", "127%2e0.0.1"]:
                manifest.write_text(mounted.replace("//127.0.0.1", "//" + bad))
                invoke("plan", fail=True)
            manifest.write_text(alpha + f"    mounts:\n      - hostPath: {share}\n        name: data\n")
            assert invoke("apply")["changes"] == 1
            assert invoke("plan")["changes"] == 0
            (share / ".ssh").mkdir()
            invoke("apply", fail=True)
            manifest.write_text(alpha)
            assert invoke("apply")["changes"] == 1
            assert "mounts" not in json.loads(mirror.read_bytes())
            assert disk.stat().st_ino == inode
            print("PASS ACL, both schemas, mount add/change/remove, active fence, CDP and CI refusal")
        manifest.write_text(text)
        manifest.chmod(0o666)
        invoke("apply", fail=True)
        status = subprocess.check_output([binary, "venue", "status", "-root", root])
        assert json.loads(status)["unaccounted"] == 0
        print("PASS offline plan, no-op apply, busy refusal, tier switches, custody and accounting")


if __name__ == "__main__":
    main()
