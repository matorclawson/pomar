"""Checks the benchmark's capacity gate, build record, recovery probe and run audit without a VM."""
import copy
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import bench_audit as audit
import bench_guard as guard
import bench_interrupt as interrupt


class Direct(unittest.TestCase):
    def test_fragmented_and_bounds(self):
        from bench_socket import receive
        s=Mock()
        s.recv.side_effect=[b'x'*8192,b'\n']
        self.assertEqual(len(receive(s,float('inf'))),8193)
        for raw in [b'x'*8193,b'',b'{}\n{}\n']:
            s.recv.side_effect=[raw]
            with self.assertRaises(ValueError):receive(s,float('inf'))
        with self.assertRaises(TimeoutError):receive(s,0)
    def test_order_and_parity(self):
        from bench_socket import paired
        v=Mock(root=Path('/unused'))
        v.run.return_value=json.dumps(dict(schema='pomar.incident/v2',turn='t',venue='v',seat='s',incarnation='i'))+'\n'
        keys=[]
        def timed(samples,k,fn):
            keys.append(k)
            return fn()
        args=(v,('turn','incident','t','','v','','s','','i'),{},2,timed)
        with patch('bench_socket.direct',return_value=v.run.return_value.encode()):
            paired(*args)
        self.assertEqual(keys,['incident_read','incident_socket','incident_socket','incident_read'])
        with patch('bench_socket.direct',return_value=b'{}'):
            with self.assertRaises(ValueError):paired(*args)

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


class Audit(unittest.TestCase):
    commit = "c" * 40

    def setUp(self):
        tools = Path(__file__).resolve().parent
        self.sources = {k: (tools / v).read_bytes() for k, v in audit.SOURCES.items()}
        ids = {k: audit.digest(v) for k, v in self.sources.items()}
        plain, holding = audit.agents(self.sources["harness"])
        self.assertNotEqual(plain, holding)
        record = dict(schema="pomar.bench.build/v1", binaries={"pomar": "x"},
                      source=dict(ids, commit=self.commit))
        host = dict.fromkeys(audit.PHASES, 1.0)
        host["total_boot_to_ready"] = 15.0
        self.runs = {}
        for key in "srk":
            seats, samples = (1, 1) if key == "k" else (4, 20)
            checks = dict(
                daemon_stopped_when_asked=True, kit_processes_left=0,
                venue_reserved=dict(cpus=0, memory=0),
                final_seat_phase={f"b{n}": "stopped" for n in range(seats)},
                incident_unchanged_after_daemon_kill=[samples, samples])
            if key == "k":
                checks["interrupt"] = dict(audit.INTERRUPTED)
            self.runs[key] = copy.deepcopy(dict(
                measured=True, teardown_ok=True, seats=seats, checks=checks,
                sealed_profile=key != "r", build_record=record, kit_sha256={"pomar": "x"},
                source_commit_declared=self.commit, harness_sha256=ids["harness"],
                inputs=dict(seed="s", agent_sha256=audit.digest(holding if key == "k" else plain)),
                host=dict(model="m"), guest=dict(cpus=2),
                samples=dict(wake=[dict(ms=10.0, host=host)] * 20, turn=[dict(ms=2.0)] * 20,
                             wake_all_seats=[dict(ms=20.0)] * 5)))

    def audit(self, stale=None, extra=()):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            pins = []
            for key, run in self.runs.items():
                raw = json.dumps(run).encode()
                (folder / f"{key}.json").write_bytes(raw)
                pins.append(f"{key}.json {audit.digest(raw)}")
            if stale:
                (folder / stale).write_bytes(b"{}")
            return audit.check(folder, "\n".join([*pins, *extra]), self.commit, self.sources)

    def refused(self, message, **stale):
        with self.assertRaisesRegex(ValueError, message):
            self.audit(**stale)

    def test_accepts_the_mid_turn_agent(self):
        self.assertEqual(self.audit()["s_residual_ms"], 5.0)

    def test_refuses_the_plain_agent_in_the_mid_turn_run(self):
        self.runs["k"]["inputs"]["agent_sha256"] = self.runs["s"]["inputs"]["agent_sha256"]
        self.refused("k.json: other agent")

    def test_refuses_the_holding_agent_in_a_timed_run(self):
        self.runs["r"]["inputs"]["agent_sha256"] = self.runs["k"]["inputs"]["agent_sha256"]
        self.refused("r.json: other agent")

    def test_refuses_another_input(self):
        self.runs["k"]["inputs"]["seed"] = "other"
        self.refused("differ")

    def test_refuses_a_file_the_report_does_not_pin(self):
        self.refused("not the reported file", stale="r.json")

    def test_refuses_a_file_pinned_twice(self):
        self.refused("once each", extra=["s.json " + "0" * 64])

    def test_refuses_a_failed_teardown(self):
        self.runs["s"]["teardown_ok"] = False
        self.refused("teardown")


if __name__ == "__main__":
    unittest.main()
