"""The review gate's input and config limits, with the driver replaced."""
import io
import json
import os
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
        self.root = Path(tmp.name).resolve()
        owners = mock.patch.object(gate, "OWNERS", {0, os.getuid()})
        owners.start()
        self.addCleanup(owners.stop)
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
        self.assertEqual(self.left(), [])

    def left(self):
        return [p for p in (self.root / "work").iterdir() if p.is_dir()]

    def test_bad_input_starts_nothing(self):
        short = message(bundleBytes=100)
        long = io.BytesIO(message().getvalue() + b"x")
        for stream in (short, long, message(config="/x"), message(sourceSHA="HEAD"),
                       message(task=b"\xff"), message(taskBytes=gate.MAX_TASK + 1), message(bundleBytes=True),
                       io.BytesIO(b"not json\n"), io.BytesIO(b"x" * 4096)):
            with self.assertRaises(gate.Refused):
                self.review(stream)
        self.assertEqual((self.seen, self.left()), ([], []))

    def test_config_that_could_be_changed_or_replaced_is_refused(self):
        self.config.chmod(0o600)
        with self.assertRaisesRegex(gate.Refused, "writable"):
            self.review(message())
        self.config.chmod(0o400)
        link = self.root / "link.json"
        link.symlink_to(self.config)
        with self.assertRaisesRegex(gate.Refused, "canonical"):
            gate.settings(str(link))
        self.root.chmod(0o770)
        with self.assertRaisesRegex(gate.Refused, "directory is not trusted"):
            self.review(message())
        self.root.chmod(0o700)
        with mock.patch.object(gate, "OWNERS", {0}):
            with self.assertRaisesRegex(gate.Refused, "not trusted"):
                self.review(message())
        self.assertEqual(self.seen, [])

    def test_malformed_config_is_a_refusal(self):
        for extra in (dict(profile="x"), dict(profile={}, maxConcurrent=0), dict(profile={}, timeout="1")):
            self.settings(**extra)
            with self.assertRaisesRegex(gate.Refused, "bad config"):
                self.review(message())
        for body in ("not json", "[]"):
            self.config.chmod(0o600)
            self.config.write_text(body)
            self.config.chmod(0o400)
            with self.assertRaisesRegex(gate.Refused, "bad config"):
                self.review(message())
        self.assertEqual(self.seen, [])

    def test_files_stay_only_when_a_seat_may_be_left(self):
        for seat, kept in ((None, 0), ("review-1", 1)):
            def refuse(*_, seat=seat):
                why = gate.Refused("no")
                why.seat = seat
                raise why

            with mock.patch.object(gate, "run", refuse), self.assertRaises(gate.Refused):
                gate.review(str(self.config), message())
            self.assertEqual(len(self.left()), kept)

    def test_kept_reviews_are_bounded(self):
        self.settings(profile={}, maxKept=1)
        (self.root / "work/review-old").mkdir()
        with self.assertRaisesRegex(gate.Refused, "too many reviews kept"):
            self.review(message())
        self.assertEqual((self.seen, len(self.left())), ([], 1))

    def test_the_count_and_the_allocation_share_a_lock(self):
        work = str(self.root / "work")
        counted = gate.room

        def room(*args):
            with open(os.path.join(work, "room.lock"), "ab") as other:
                with self.assertRaises(BlockingIOError):
                    gate.fcntl.flock(other, gate.fcntl.LOCK_EX | gate.fcntl.LOCK_NB)
            counted(*args)

        with mock.patch.object(gate, "room", room):
            self.assertTrue(gate.reserve(work, 1).is_dir())
            with self.assertRaisesRegex(gate.Refused, "too many reviews kept"):
                gate.reserve(work, 1)

    def test_callers_and_slow_input_are_limited(self):
        work = str(self.root / "work")
        with gate.slot(work, 2), gate.slot(work, 2):
            with self.assertRaisesRegex(gate.Refused, "too many"):
                self.review(message())
        read, write = os.pipe()
        self.addCleanup(os.close, write)
        with os.fdopen(read, "rb") as silent, mock.patch.object(gate, "INPUT_SECONDS", 1):
            with self.assertRaisesRegex(gate.Refused, "too long"):
                self.review(silent)
        self.assertEqual(self.left(), [])


if __name__ == "__main__":
    unittest.main()
