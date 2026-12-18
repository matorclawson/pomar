#!/usr/bin/env python3
"""Exercise the checker without building an adapter."""

import json
from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest
from unittest.mock import patch


CHECK_PORTS = runpy.run_path(
    str(Path(__file__).with_name("check-cli-contract.py"))
)["check_ports"]


class DiagnosticCheckerTests(unittest.TestCase):
    def test_exact_stderr_accepts_and_refuses_byte_changes(self):
        check = runpy.run_path(str(Path(__file__).with_name("check-cli-contract.py")))["check_result"]
        expected = {"exit": 2, "stdout": "empty", "stderr": "text", "stderr_exact": "quoted \u00e9\n"}
        good = subprocess.CompletedProcess([], 2, b"", "quoted \u00e9\n".encode())
        check(good, expected, {})
        bad = subprocess.CompletedProcess([], 2, b"", b"quoted e\n")
        with self.assertRaisesRegex(ValueError, "stderr differs"):
            check(bad, expected, {})


class PortCheckerTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.fixture = Path(scratch.name) / "ports.json"
        self.cases = [
            {"id": "first", "operation": "ports.validate", "input": {}, "expected": {"accepted": False}},
            {"id": "second", "operation": "ports.validate", "input": {}, "expected": {"accepted": True}},
        ]

    def check(self, stdout, stderr=b""):
        self.fixture.write_text(json.dumps(self.cases), encoding="utf-8")
        result = subprocess.CompletedProcess([], 0, stdout, stderr)
        with patch.dict(CHECK_PORTS.__globals__, {"run": lambda *args: result}):
            return CHECK_PORTS(self.fixture, Path("test-adapter"))

    def test_accepts_frozen_bytes(self):
        self.assertEqual(self.check(b'{"accepted":false}\n{"accepted":true}\n'), 2)

    def test_suite_requires_all_policy_vectors(self):
        checker = runpy.run_path(str(Path(__file__).with_name("check-cli-contract.py")))["check_port_suite"]
        self.fixture.write_text(json.dumps(self.cases), encoding="utf-8")
        with patch.dict(checker.__globals__, {"CASES": self.fixture.parent}):
            with self.assertRaisesRegex(ValueError, "missing required port cases"):
                checker(Path("unused"))

    def test_refuses_wrong_operation(self):
        self.cases[0]["operation"] = "different.operation"
        with self.assertRaisesRegex(ValueError, "first: expected ports.validate"):
            self.check(b"")

    def test_refuses_additional_response_fields(self):
        self.cases[0]["expected"]["message"] = "explanation"
        with self.assertRaisesRegex(ValueError, "first: expected exactly one accepted field"):
            self.check(b"")

    def test_refuses_non_boolean_outcome(self):
        self.cases[0]["expected"]["accepted"] = 0
        with self.assertRaisesRegex(ValueError, "first: expected a boolean accepted field"):
            self.check(b"")

    def test_names_the_first_byte_mismatch(self):
        with self.assertRaisesRegex(ValueError, "second: ports reply differs"):
            self.check(b'{"accepted":false}\n{"accepted": true}\n')

    def test_reports_wrong_reply_count(self):
        with self.assertRaisesRegex(ValueError, "1 reply lines, expected 2"):
            self.check(b'{"accepted":false}\n')

    def test_reports_stderr(self):
        with self.assertRaisesRegex(ValueError, "wrote to stderr"):
            self.check(b'{"accepted":false}\n{"accepted":true}\n', b"diagnostic")


if __name__ == "__main__":
    unittest.main()
