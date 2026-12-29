"""Checks what tools/teardown_race.py counts as a hit, and its synthetic agent, without a VM."""
import json
import subprocess
import unittest

import teardown_race as race

SCOPE = {"venue": "v-1", "seat": "r0", "incarnation": "i-1", "turn": "t-1"}


def observed(status="failed", teardown="stopped", kinds=("failed", "clean"), **other):
    row = dict(turn_id="t-1", status=status, reason="provider_error")
    if teardown:
        row["teardown"] = teardown
    incident = dict(SCOPE, coverage="complete",
                    events=[{"kind": k} for k in ("start", "frame") + tuple(kinds)])
    incident.update(other)
    return race.judge(SCOPE, row, incident)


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
