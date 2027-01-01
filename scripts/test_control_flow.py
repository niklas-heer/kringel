"""Checks of the control flow comparison that do not need a Kringel build."""
import subprocess
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace

import compare_random
from compare_random import Comparison, Result, compare, create

SCRIPT = Path(compare_random.__file__).resolve()


def control_programs(*numbers):
    return create(3, numbers, ["control_flow"])


class ControlFlow(unittest.TestCase):
    def test_in_scope_features_cannot_be_skipped(self):
        expected = Result("sent 4\nfinally\n", "")
        actual = Result("", "NotImplementedError: 'yield from' is not supported yet")
        self.assertEqual(compare(expected, actual, False), "unsupported")
        self.assertEqual(compare(expected, actual, False, control_flow=True), "different")

    def test_complete_execution_counts(self):
        expected = Result("enter\nsent 4\nfinally\nexit\n", "ValueError: 2")
        for actual in [
            Result("enter\nsent 5\nfinally\nexit\n", expected.error),
            Result("enter\nsent 4\nexit\n", expected.error),
            Result("enter\nfinally\nsent 4\nexit\n", expected.error),
            Result(expected.output, ""),
        ]:
            with self.subTest(actual=actual):
                self.assertEqual(compare(expected, actual, False, control_flow=True), "different")

    def test_control_flow_is_opt_in(self):
        self.assertIn("control_flow", compare_random.KINDS)
        self.assertNotIn("control_flow", compare_random.DEFAULT_KINDS)

    def test_show_reproduces_the_program_without_repair(self):
        programs = control_programs(0, 1, 2, 3)
        output = subprocess.check_output([
            sys.executable, SCRIPT, "--kinds", "control_flow", "--seed", "3", "--show", "3",
        ], text=True)
        self.assertEqual(output, programs[3].source)
        self.assertNotEqual(output, programs[2].source)
        self.assertNotEqual(output, create(4, [3], ["control_flow"])[0].source)


class Transcripts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        python = Comparison(SimpleNamespace(runner="unused"), 2).isolated
        numbers = [3, 7, 10, 24, 30, 173]
        sources = [program.source for program in control_programs(*numbers)]
        cls.results = dict(zip(numbers, python.run(sources), strict=True))

    def test_handled_error_and_final_error(self):
        result = self.results[3]
        self.assertIn("received (-2, 1)\nfinally (2, 1)\nexit suppress True\n", result.output)
        self.assertIn("caught ('StopIteration', ((2, 1),),", result.output)
        self.assertIn("caught ('TypeError', ('guard', 2), [20, 37, 32]) "
                      "cause ('ValueError', ('equal', 2), [30]) "
                      "context ('ValueError', ('equal', 2), [30]) True\nguard 2 2\n", result.output)
        self.assertIn("The above exception was the direct cause", result.error)
        self.assertEqual(result.last_line, "TypeError: ('guard', 2)")

    def test_exit_replaces_pending_error(self):
        result = self.results[7]
        self.assertIn("caught ('RuntimeError', ('exit',), [20, 59, 55]) "
                      "cause None context ('ValueError', ('child', (1, 2)), [61]) True", result.output)
        self.assertEqual(result.error, "")

    def test_delegation_and_throw(self):
        self.assertIn("exhausted None\ndelegate finally", self.results[24].output)
        result = self.results[30]
        self.assertIn("injected ('LookupError', (2,), [65]) cause None "
                      "context ('ValueError', ('child', (0, -1)), [61]) False\n"
                      "finally (0, -1)\nexit suppress False\ndelegated (0, -1)", result.output)
        self.assertIn("result throw (0, -1)\ncall close ()\nparent finally\nresult close None", result.output)

    def test_coroutine_suspends_at_entry_body_and_exit(self):
        result = self.results[173]
        self.assertIn("pause finally entry\nentered ((0, 2), (1, -1))\nenter suppress", result.output)
        self.assertIn("pause finally body\nreceived (None, None)\nguard 1 1\nresult send exit", result.output)
        self.assertIn("pause finally exit\nleaving ((-2, -1), None)\nexit suppress True", result.output)
        self.assertIn("outer finally\ncaught ('StopIteration', ('suppressed',),", result.output)
        self.assertEqual(result.error, "")
        self.assertIn("cannot reuse already awaited coroutine", self.results[10].output)


class Reproductions(unittest.TestCase):
    def test_discarded_shrink_candidate_does_not_corrupt_the_next_result(self):
        # The shrinker can delete an explicit close. Cleanup during collection
        # then prints between two programs on the runner's protocol stream.
        source = """def work():
    try:
        yield 'ready'
    finally:
        print('late cleanup')
pending = work()
print(next(pending))
"""
        python = Comparison(SimpleNamespace(runner="unused"), 2).isolated
        self.assertEqual(python.run([source, "print('next program')"]),
                         [Result("ready\n", ""), Result("next program\n", "")])
