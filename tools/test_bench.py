"""Checks the benchmark's capacity gate, build record and interrupted-turn probe without a VM."""
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import bench_guard as guard
import bench_interrupt as interrupt


class Bench(unittest.TestCase):
    def test_capacity_keeps_more_than_15_percent_free(self):
        self.assertFalse(guard.space(100, 20, 2, 2, 1)["fits"])
        self.assertTrue(guard.space(100, 21, 2, 2, 1)["fits"])
        self.assertEqual(guard.space(100, 10, 2, 2, 1)["shortfall_bytes"], 11)
        with self.assertRaises(ValueError):
            guard.space(100, 101, 0, 0, 0)

    def test_build_record_refuses_another_commit_or_binary(self):
        with tempfile.TemporaryDirectory() as tmp, \
                patch.object(guard, "identity", return_value={"commit": "c"}):
            kit = Path(tmp)
            for name in ("pomar", "pomar-host", "launch", "guestd"):
                (kit / name).write_bytes(b"x")
            (kit / "bench-build.json").write_bytes(
                guard.encode(guard.metadata(kit, guard.identity())))
            guard.verify(kit, "c")
            with self.assertRaises(ValueError):
                guard.verify(kit, "old")
            (kit / "guestd").write_bytes(b"y")
            with self.assertRaises(ValueError):
                guard.verify(kit, "c")

    def probe(self, pid=7, reason="daemon_restart", stderr=b"pomar: unavailable", kept=True):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            venue = Mock(root=root)
            venue.daemon.pid = 7
            venue.daemon.poll.return_value = None
            turn, incarnation, seat = "t-" + "a" * 16, "i-" + "b" * 16, "b0"
            journal = root / "retained" / seat / incarnation
            journal.mkdir(parents=True)
            (journal / (turn + ".ndjson")).write_text(json.dumps(
                dict(turn_id=turn, direction="in", data=dict(method="probe/holding"))) + "\n")
            before = dict(turn="previous", venue="v", seat=seat, incarnation=incarnation)
            row = dict(turn_id=turn, incarnation=incarnation, seat=seat, status="running")
            venue.json.side_effect = [
                row, row, dict(pid=pid, active_turns=1),
                dict(row, status="failed", reason=reason), before if kept else {}]
            venue.serve.return_value = dict(pid=7, active_turns=0, incident_coverage="incomplete")
            refused = Mock(returncode=1, stderr=stderr, stdout=b"")
            with patch.object(subprocess, "run", return_value=refused):
                try:
                    return interrupt.interrupted(venue, seat, root / "hold", 4, None, before)
                finally:
                    # A daemon the benchmark did not start is never killed.
                    if pid != 7:
                        venue.kill.assert_not_called()

    def test_interrupted_turn_keeps_the_earlier_incident(self):
        self.assertTrue(self.probe()["prior_unchanged"])

    def test_probe_refuses_another_daemon(self):
        with self.assertRaises(ValueError):
            self.probe(pid=8)

    def test_probe_refuses_another_verdict(self):
        with self.assertRaises(ValueError):
            self.probe(reason="provider_error")

    def test_probe_refuses_a_transport_failure(self):
        with self.assertRaises(ValueError):
            self.probe(stderr=b"disconnected")

    def test_probe_refuses_a_lost_earlier_incident(self):
        with self.assertRaises(ValueError):
            self.probe(kept=False)


if __name__ == "__main__":
    unittest.main()
