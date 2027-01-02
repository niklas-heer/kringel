"""Check how the compatibility report counts partial and missing results."""
from types import SimpleNamespace
import unittest

from kipferl import summarize


def row(name, baseline, passed, errors=0):
    return SimpleNamespace(
        name=name, cpython_total=baseline, cpython_failed=0, error=None,
        kipferl_compared_passed=passed, kipferl_failed=errors, kipferl_skipped=0,
    )


class Compatibility(unittest.TestCase):
    def test_require_baseline_and_clean_exit_for_complete_module(self):
        report = summarize([
            row("complete", 4, 4), row("partial", 7, 3), row("crash", 2, 2, 1),
            row("missing", 8, 0, 1), row("no_reference", 0, 0),
        ])
        self.assertEqual(report["baseline"], 21)
        self.assertEqual(report["passed"], 9)
        self.assertEqual(report["complete"], ["complete"])
        self.assertEqual(report["no_baseline"], ["no_reference"])

    def test_missing_suite_is_an_error(self):
        with self.assertRaises(RuntimeError):
            summarize([])
        missing = row("missing", 0, 0)
        missing.error = "Test file not found"
        with self.assertRaisesRegex(RuntimeError, "Test file not found"):
            summarize([missing])
