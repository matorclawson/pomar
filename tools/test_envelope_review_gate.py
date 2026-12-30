"""The review gate's input and config limits, with the driver replaced."""
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
import envelope_review_gate as gate


def message(task=b"Review HEAD.", bundle=b"bundle", **head):
    head = dict(dict(sourceSHA="a" * 40, taskBytes=len(task), bundleBytes=len(bundle)), **head)
    return io.BytesIO(json.dumps(head).encode() + b"\n" + task + bundle)


class Gate(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        (self.root / "work").mkdir()
        self.config = self.root / "config.json"
        self.settings(profile=dict(agent="claude", envelope="other", sourceBundle="/elsewhere"))
        self.seen = []

    def settings(self, **extra):
        if self.config.exists():
            self.config.chmod(0o600)
        self.config.write_text(json.dumps(dict(pomar="/kit/pomar", venue="/venue",
                                               work=str(self.root / "work"), **extra)))
        self.config.chmod(0o400)

    def driver(self, binary, venue, profile, prompt, output, cred, approve, timeout):
        self.seen.append((json.loads(Path(profile).read_text()), Path(prompt).read_bytes(), approve))
        Path(output).mkdir()
        (Path(output) / "reply.txt").write_text("fine")
        return dict(verdict="APPROVE")

    def review(self, stream):
        with mock.patch.object(gate, "run", self.driver):
            return gate.review(str(self.config), stream)

    def test_the_gate_builds_the_profile(self):
        self.assertEqual(self.review(message()), dict(verdict=dict(verdict="APPROVE"), reply="fine"))
        profile, task, approve = self.seen[0]
        self.assertEqual((profile["envelope"], profile["sourceSHA"], profile["strictModuleProxy"]),
                         ("reviewer", "a" * 40, True))
        self.assertTrue(profile["sourceBundle"].startswith(str(self.root / "work")))
        self.assertEqual((task, approve), (b"Review HEAD.", False))
        self.assertEqual(list((self.root / "work").iterdir()), [])

    def test_bad_input_starts_nothing(self):
        short = message(bundleBytes=100)
        long = io.BytesIO(message().getvalue() + b"x")
        for stream in (short, long, message(config="/x"), message(sourceSHA="HEAD"),
                       message(taskBytes=gate.MAX_TASK + 1), message(bundleBytes=True),
                       io.BytesIO(b"not json\n"), io.BytesIO(b"x" * 4096)):
            with self.assertRaises(gate.Refused):
                self.review(stream)
        self.assertEqual(self.seen, [])

    def test_config_the_user_can_write_is_refused(self):
        self.config.chmod(0o600)
        with self.assertRaisesRegex(gate.Refused, "writable"):
            self.review(message())


if __name__ == "__main__":
    unittest.main()
