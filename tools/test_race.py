"""Checks what tools/teardown_race.py counts as a hit, and its synthetic agent, without a VM."""
import json
import os
import subprocess
import tempfile
import unittest
from argparse import Namespace
from pathlib import Path
from unittest.mock import Mock, patch

import teardown_race as race

SCOPE = {"venue": "v-1", "seat": "r0", "incarnation": "i-1", "turn": "t-1"}


def snapshot(kinds):
    events = [dict(kind=k,seq=n,at_ms=None,**({"frame":2} if k=="frame" else {}))
              for n,k in enumerate(("start","frame")+tuple(kinds),1)]
    return dict(SCOPE, schema="pomar.incident/v2",events=events,cursor=len(events))


def observed(status="failed", teardown="stopped", kinds=("failed", "clean"), coverage="complete", **other):
    row = dict(seat="r0", incarnation="i-1", turn_id="t-1", status=status, reason="provider_error")
    if teardown:
        row["teardown"] = teardown
    incident = snapshot(kinds)
    incident.update(other)
    return race.judge(SCOPE, row, incident, coverage)


class Judge(unittest.TestCase):
    def test_hit(self):
        self.assertEqual(observed(), "hit")

    def test_every_other_outcome_is_a_miss(self):
        for case in (dict(status="cancelled"), dict(status="completed"), dict(teardown=None),
                     dict(teardown="uncertain", kinds=("failed", "unconfirmed")),
                     dict(kinds=("clean", "cancelled")), dict(kinds=("failed",)),
                     dict(coverage="incomplete"), dict(seat="r1")):
            with self.subTest(case=case):
                self.assertTrue(observed(**case).startswith("miss: "))


class Preflight(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        work, kit = root / "work", root / "kit"
        work.mkdir(mode=0o700)
        kit.mkdir()
        (kit / "bench-build.json").write_bytes(b"record")
        (root / "store").mkdir()
        (root / "store" / "blob").write_bytes(b"s" * 100)
        (root / "base.img").write_bytes(b"b" * 1000)
        self.profile = dict(agent="agy", allowedHosts=[], base=str(root / "base.img"), store=str(root / "store"),
                            baseSHA256=race.file_sha256(root / "base.img"))
        (root / "profile.json").write_text(json.dumps(self.profile))
        self.options = Namespace(
            kit=kit, profile=root / "profile.json", venue=work / "v", out=work / "race.json",
            attempts=2, source_commit="c" * 40,
            build_record_sha256=race.bench_guard.digest(kit / "bench-build.json"))
        self.disk = Mock(f_blocks=1 << 40, f_bavail=1 << 39, f_frsize=1)

    def preflight(self, locked="1"):
        # The scratch and build checks have their own tests; here they only pass.
        with patch.object(race.gate_parent, "validate"), \
                patch.object(race.bench_guard, "verify", return_value={}), \
                patch.object(os, "statvfs", return_value=self.disk):
            return race.preflight(self.options, {"POMAR_RACE_HOST_LOCK": locked})

    def refused(self, why, **kw):
        with self.assertRaisesRegex(ValueError, why):
            self.preflight(**kw)

    def test_passes(self):
        self.assertTrue(self.preflight()[1]["capacity"]["fits"])

    def test_refuses_another_agents_profile(self):
        for agent in ("claude", "codex", None):
            self.options.profile.write_text(json.dumps(dict(self.profile, agent=agent)))
            self.refused("for agy")

    def test_needs_the_wrapper(self):
        self.refused("teardown-race.sh", locked="")

    def test_budgets_every_retained_seat(self):
        floor = (1 << 40) * 15 // 100 + 1
        seat = 1000 + 100 + race.OTHER_BYTES
        self.disk.f_bavail = floor + race.MARGIN_BYTES + 2 * seat
        self.assertEqual(self.preflight()[1]["seat_bytes"], seat)
        self.disk.f_bavail -= 1
        self.refused("retained seat")

    def test_budget_grows_with_the_base(self):
        os.truncate(self.profile["base"], 40 << 30)
        with patch.object(race, "file_sha256", return_value=self.profile["baseSHA256"]):
            self.assertGreater(race.seat_bytes(self.profile), 40 << 30)

    def test_checks_the_disk_and_store_as_they_are_now(self):
        work = self.options.venue.parent
        with patch.object(os, "statvfs", return_value=self.disk):
            before = race.room(work, self.profile, 1)[0]
            (Path(self.profile["store"]) / "added").write_bytes(b"a" * 50)
            self.assertEqual(race.room(work, self.profile, 1)[0], before + 50)
            self.disk.f_bavail = 0
            with self.assertRaises(ValueError):
                race.room(work, self.profile, 1)

    def test_counts_files_outside_the_workspaces(self):
        work = self.options.venue.parent
        (work / "workspace.ext4").write_bytes(b"w" * 8192)
        self.assertEqual(race.other_bytes(work), 0)
        (work / "daemon.log").write_bytes(b"l" * 8192)
        self.assertGreaterEqual(race.other_bytes(work), 8192)

    def test_holds_the_run_to_its_budget_outside_the_workspaces(self):
        work = self.options.venue.parent
        base = Path(self.profile["base"]).stat().st_size
        (work / "daemon.log").write_bytes(b"l" * 8192)
        for prefix in ("synced-", "observed-"):
            (work / (prefix + "t-0123456789abcdef")).mkdir()
        used = race.other_bytes(work)
        race.within_budget(work, self.profile, base + used, 1)
        with self.assertRaisesRegex(ValueError, "outgrew"):
            race.within_budget(work, self.profile, base + used - 1, 1)

    def test_refuses_a_base_that_is_not_pinned(self):
        Path(self.profile["base"]).write_bytes(b"other")
        self.refused("pinned file")

    def test_refuses_an_unreviewed_kit_an_online_profile_and_used_scratch(self):
        pin = self.options.build_record_sha256
        self.options.build_record_sha256 = "0" * 64
        self.refused("reviewed build")
        self.options.build_record_sha256 = pin
        self.options.profile.write_text(json.dumps(dict(self.profile, allowedHosts=["example.com"])))
        self.refused("offline")
        self.options.venue.mkdir()
        self.refused("empty")


class Restart(unittest.TestCase):
    def restart(self, pids=(7, 8), second="stopped", coverage=("complete","complete")):
        venue = Mock()
        venue.daemon.pid = pids[0]
        venue.daemon.poll.return_value = None
        venue.serve.side_effect = lambda *_: setattr(venue.daemon, "pid", pids[1])
        row = dict(seat="r0", incarnation="i-1", turn_id="t-1", status="failed", reason="provider_error", teardown="stopped")
        incident = snapshot(("failed","clean"))
        def daemon(n):
            return dict(pid=pids[n],active_turns=0,incident_coverage=coverage[n])
        venue.json.side_effect = [row, incident, daemon(0), dict(row, teardown=second), incident, daemon(1)]
        return race.restarted(venue, None, SCOPE, ("read",))[0]

    def test_needs_a_new_daemon_and_the_same_status_and_incident(self):
        self.assertTrue(self.restart())
        self.assertFalse(self.restart(pids=(7, 7)))
        self.assertFalse(self.restart(second="uncertain"))


    def test_coverage_change_and_missing(self):
        for value in (None, "incomplete"):
            self.assertFalse(self.restart(coverage=("complete",value)))


class Bounds(unittest.TestCase):
    def test_reject_extra_seat(self):
        with self.assertRaisesRegex(ValueError,"1 to 2"):
            race.preflight(Namespace(attempts=3), {"POMAR_RACE_HOST_LOCK":"1"})

    def test_floor_after_attempt(self):
        disk=Mock(f_blocks=1<<40,f_bavail=(1<<40)*15//100+1+(50<<30),f_frsize=1)
        with patch.object(os,"statvfs",return_value=disk):
            race.reserve("/scratch")
            disk.f_bavail-=1
            with self.assertRaises(ValueError):
                race.reserve("/scratch")

    def test_machine_order(self):
        status=dict(turn_id="t-1",seat="r0",incarnation="i-1",status="cancelled",teardown="stopped")
        inc=snapshot(("clean","cancelled"))
        self.assertEqual(race.judge(SCOPE,status,inc,"complete","machine"),"hit")
        self.assertNotEqual(race.judge(SCOPE,status,inc,"complete"),"hit")
        self.assertNotEqual(race.judge(SCOPE,status,dict(inc,coverage="complete"),None,"machine"),"hit")
        self.assertNotEqual(race.judge(SCOPE,dict(status,incarnation="i-old"),inc,"complete","machine"),"hit")

    def test_hold(self):
        done=subprocess.run(["/bin/sh","-c",race.HOLD.decode()],input=race.PROMPT,
                            text=True,capture_output=True,check=True,timeout=5)
        row=json.dumps(dict(turn_id="t",direction="in",data=json.loads(done.stdout))).encode()+b"\n"
        self.assertTrue(race.error_seen(row,"t","machine"))
        self.assertFalse(race.error_seen(row,"t"))


class ShutDown(unittest.TestCase):
    def venue(self, answering=7):
        venue = Mock(root=Path("/scratch"))
        venue.daemon.pid = 7
        venue.daemon.poll.return_value = None
        venue.daemon.wait.return_value = 0
        venue.json.side_effect = lambda *a: (dict(pid=answering) if a[0] == "daemon"
                                             else dict(phase="stopped"))
        return venue

    def test_settles_a_busy_seat_and_goes_on_past_a_failed_one(self):
        venue, did = self.venue(), []

        def call(_, method, params):
            did.append((method, params.get("seat") or params.get("turn_id")))
            return [dict(turn_id="t-busy")] if params.get("seat") == "r0" else []

        def run(*args):
            did.append((" ".join(args[:2]), args[-1]))
            if args == ("seat", "stop", "r0"):
                raise RuntimeError("ERR_SEAT_BUSY")

        venue.run.side_effect = run
        with patch.object(race, "call", side_effect=call):
            stopped, daemon_stopped = race.shut_down(venue, ["r0", "r1"])
        self.assertEqual(stopped, {"r0": "stop RuntimeError", "r1": "stopped"})
        self.assertTrue(daemon_stopped)
        self.assertLess(did.index(("turn.cancel", "t-busy")), did.index(("seat stop", "r0")))

    def test_commands_no_daemon_but_its_own(self):
        venue = self.venue(answering=8)
        with patch.object(race, "call") as call:
            self.assertEqual(race.shut_down(venue, ["r0"]), ({}, False))
        call.assert_not_called()
        venue.run.assert_not_called()
        venue.kill.assert_called_once()


class Barrier(unittest.TestCase):
    def test_provider_handshake_and_missing_ack(self):
        for ack in [True,False]:
            with tempfile.TemporaryDirectory() as tmp:
                root=Path(tmp)/"v"
                t="t-0123456789abcdef"
                seat, inc="r0","i-1"
                j=root/"retained"/seat/inc
                j.mkdir(parents=True)
                (j/(t+".ndjson")).write_text(json.dumps(dict(direction="in",turn_id=t,data=dict(id=1,error={})))+"\n")
                (root.parent/("synced-"+t)).mkdir()
                row=dict(turn_id=t,seat=seat,incarnation=inc,status="failed",reason="provider_error",teardown="stopped")
                v=Mock(root=root)
                v.json.side_effect=[row,row,dict(snapshot(("failed","clean")),turn=t),dict(pid=7,active_turns=0,incident_coverage="complete")]
                v.daemon.pid=7
                v.daemon.poll.return_value=None
                def rpc(path,method,params):
                    self.assertEqual((path,method,params),(root,"turn.cancel",dict(turn_id=t)))
                    if ack:(root.parent/("observed-"+t)).mkdir()
                with patch.object(race,"call",side_effect=rpc):
                    if ack:self.assertEqual(race.attempt(v,"v-1",seat,"prompt","provider")[1],"hit")
                    else:
                        with self.assertRaisesRegex(ValueError,"barrier"):
                            race.attempt(v,"v-1",seat,"prompt","provider")

class Journal(unittest.TestCase):
    def test_only_a_whole_inbound_error_reply_of_this_turn_counts(self):
        def row(turn="t-1", direction="in", **data):
            return json.dumps(dict(turn_id=turn, direction=direction, data=data)).encode() + b"\n"

        self.assertTrue(race.error_seen(row(id=1, error={}), "t-1"))
        for journal in (row(id=1, error={})[:-1], row("t-2", id=1, error={}),
                        row(direction="out", id=1, error={}), row(id=1, result={}),
                        row(method="session/update")):
            self.assertFalse(race.error_seen(journal, "t-1"))


class Agent(unittest.TestCase):
    def test_answers_a_prompt_with_output_then_an_error(self):
        done = subprocess.run(["/bin/sh", "-c", race.AGENT.decode()], input=race.PROMPT,
                              capture_output=True, text=True, timeout=60, check=True)
        frames = [json.loads(line) for line in done.stdout.splitlines()]
        self.assertEqual(len(frames), race.FILLER_LINES + 1)
        self.assertEqual((frames[-1]["id"], "error" in frames[-1]), (1, True))
        self.assertLess(len(done.stdout), 1 << 20)


if __name__ == "__main__":
    unittest.main()
