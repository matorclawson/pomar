"""Offline, with synthetic pins. No socket, VM, account or network needed."""
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile

from gate_parent import validate


def main():
    if not __debug__:
        raise SystemExit("checks require Python assertions")
    parent = os.environ["POMAR_TEST_TMP_ROOT"]
    validate(parent)
    binary = Path(sys.argv[1]).resolve(strict=True)
    os.umask(0o077)
    env = dict(os.environ)
    for k in ("POMAR_SOCKET", "POMAR_VENUE"):
        env.pop(k, None)

    def run(*args, fail=False):
        p = subprocess.run([binary, *args], env=env, capture_output=True, timeout=10)
        if (p.returncode != 0) != fail:
            raise RuntimeError(p.stderr.decode() or "unexpected success")
        if fail:
            assert not p.stdout
        return p.stdout.decode()

    skill = Path(__file__).resolve().parents[1] / "integrations/nanoclaw/add-pomar"
    text = (skill / "SKILL.md").read_text()
    for term in ("name: add-pomar", "pomar.yaml.in", "pomar integrate nanoclaw", "pomar apply",
                 "pomar serve", "--rpc-only", "pomar cred put", "pomar acp-bridge", "pomar seat diff",
                 "pomar seat status", "pomar seat park", "restricted", "/mnt/state", ".env", ".ssh",
                 "pomar turn start", "pomar turn stream", "pomar turn reply", "pomar turn wait"):
        assert term in text, term
    assert (skill / "pomar.yaml.in").is_file()
    assert json.loads(run("help", "-json"))["integrate"]["targets"] == ["openclaw", "hermes", "nanoclaw"]
    with tempfile.TemporaryDirectory(dir=parent) as d, tempfile.TemporaryDirectory(
            prefix='group # "pilot" ', dir=Path.home().resolve()) as group:
        tmp = Path(d)
        root, state = tmp / "v", Path(group)
        run("venue", "init", "--rpc-only", "-root", root)
        common = ["--seat", "demo", "--venue", root]
        args = ["acp-bridge", "--seat", "demo", "--venue", str(root),
                "--auto-wake", "--cred", "pilot", "--park-on-exit"]
        override = '/opt/Pomar "test" $()/pomar'
        raw = run("integrate", "openclaw", *common, "--cred", "pilot", "--pomar-bin", override)
        assert json.loads(raw) == {"agents": {"pomar": {"argv": [override, *args]}}}
        out = tmp / "client.json"
        assert not run("integrate", "hermes", *common, "--cred", "pilot", "--out", out)
        assert stat.S_IMODE(out.stat().st_mode) == 0o600
        assert json.loads(out.read_bytes()) == dict(acp_command=str(binary), acp_args=args, select_model=False)
        old = out.read_bytes()
        link = tmp / "alias"
        link.symlink_to(out)
        for dest in (out, link):
            run("integrate", "openclaw", *common, "--out", dest, fail=True)
        assert out.read_bytes() == old
        broad = tmp / "broad"
        broad.mkdir()
        broad.chmod(0o755)
        for tail in (["--out", broad / "bad"], ["--cred", "a/b"], ["--seat", "two"],
                     ["--pomar-bin", "relative"], ["--agent", "agy"]):
            run("integrate", "hermes", *common, *tail, fail=True)
        long = tmp / ("a" * 100)
        long.mkdir()
        for path in (long, "relative", str(root) + "/."):
            run("integrate", "openclaw", "--seat", "demo", "--venue", path, fail=True)
        print("PASS client arguments, discovery, private atomic output and invalid paths")
        nano = ["integrate", "nanoclaw", *common, "--state-dir"]
        ssh = tmp / ".ssh"
        ssh.mkdir()
        for path in (root, tmp, ssh, broad):
            run(*nano, path, fail=True)
        (state / ".env").touch()
        run(*nano, state, fail=True)
        (state / ".env").unlink()
        run(*nano, state, "--out", state / "bad", fail=True)
        for agent in ("agy", "claude", "codex"):
            y = run(*nano, state, "--agent", agent, "--cred", "pilot")
            assert f"agent: {agent}" in y and 'credential: "pilot"' in y
        y = run(*nano, state)
        assert "credential:" not in y and "rpc_only: true" in y and "network_tier: restricted" in y
        seed = tmp / "seed"
        (seed / "store").mkdir(parents=True)
        digest = hashlib.sha256(b"fixture").hexdigest()
        for name, data in [("base.img", "fixture"), (".pomar-disposable-trial", digest)]:
            (seed / name).write_text(data)
            (seed / name).chmod(0o400)
        archive = tmp / "archive"
        archive.write_bytes(b"fixture")
        sha = "a" * 40
        (tmp / "source.bundle").write_text(f"# v2 git bundle\n{sha} refs/heads/trial\n\n")
        pin = json.dumps(dict(archive=str(archive), sha256=digest, version="1.6.0"))
        y = y.replace("/REPLACE/harness.lock.json", pin).replace("/REPLACE/kernel.arm64", str(archive))
        y = y.replace("/REPLACE/", str(tmp) + "/").replace("REPLACE_SOURCE_COMMIT", sha)
        for kind in ("INIT", "IMAGE"):
            y = y.replace(f"REPLACE_{kind}_REF", kind.lower()).replace(f"REPLACE_{kind}_DIGEST", digest)
        path = tmp / "pomar.yaml"
        path.write_text(y)
        plan = json.loads(run("plan", "-f", path, "--json"))
        mount = plan["actions"][-1]["mounts"][0]
        assert mount["source"] == str(state) and mount["destination"] == "/mnt/state" and not mount["readOnly"]
        assert not (root / "ledger/seat-demo").exists()
        print("PASS all three harnesses, protected state, generated YAML through real plan with inert pins")


if __name__ == "__main__":
    main()
