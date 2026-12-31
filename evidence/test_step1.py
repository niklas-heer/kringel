"""Tests for step1.py, with made-up results."""
import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import step1


def run(size=400_000, hello=3.0, fib=35.0, loop=60.0):
    """One run in which PocketPy takes 3, 35 and 60 ms."""
    times = {"hello": (3.0, hello), "fib": (35.0, fib), "loop": (60.0, loop)}
    return {
        "size": size,
        "load_average": 2.0,
        "programs": {
            program: {
                "pocketpy": {"milliseconds": pocketpy, "peak_megabytes": 4.3},
                "kringel": kringel and {"milliseconds": kringel, "peak_megabytes": 2.0},
            }
            for program, (pocketpy, kringel) in times.items()
        },
    }


GOOD = run()
BAD = run(fib=70.0)


def missed(result):
    return [check.name for check in step1.check_run(result) if not check.passed]


class Limits(unittest.TestCase):
    def test_a_run_exactly_at_every_limit_passes(self):
        self.assertEqual(missed(run(1_000_000, 4.0, 35.0 * 1.05, 90.0)), [])

    def test_each_limit_can_be_missed_alone(self):
        self.assertEqual(missed(run(size=1_000_001)), ["size"])
        self.assertEqual(missed(run(hello=4.01)), ["hello"])
        self.assertEqual(missed(run(fib=36.8)), ["fib"])
        self.assertEqual(missed(run(loop=90.1)), ["loop"])

    def test_a_program_that_fails_in_kringel_misses_its_limit(self):
        self.assertEqual(missed(run(loop=None)), ["loop"])

    def test_a_program_that_fails_in_pocketpy_is_no_measurement(self):
        result = run()
        result["programs"]["fib"]["pocketpy"] = None
        with self.assertRaises(step1.MeasurementError):
            step1.check_run(result)


class Decision(unittest.TestCase):
    def test_three_good_runs_mean_continue(self):
        self.assertEqual(step1.decide([GOOD] * 3), step1.CONTINUE)

    def test_missing_any_single_limit_three_times_means_stop(self):
        for result in [run(size=1_000_001), run(hello=4.01), run(fib=36.8), run(loop=90.1)]:
            with self.subTest(missed=missed(result)):
                self.assertEqual(step1.decide([result] * 3), step1.STOP)

    def test_good_bad_good_good_good_means_continue(self):
        runs = [GOOD, BAD, GOOD, GOOD, GOOD]
        for count in range(5):
            self.assertEqual(step1.decide(runs[:count]), step1.UNKNOWN)
        self.assertEqual(step1.decide(runs), step1.CONTINUE)

    def test_stops_once_five_runs_cannot_contain_three_good_ones_in_a_row(self):
        self.assertEqual(step1.decide([GOOD, GOOD, BAD]), step1.STOP)
        self.assertEqual(step1.decide([BAD, BAD]), step1.UNKNOWN)
        self.assertEqual(step1.decide([BAD, BAD, GOOD, GOOD]), step1.UNKNOWN)
        self.assertEqual(step1.decide([BAD, BAD, GOOD, BAD]), step1.STOP)

    def test_runs_after_the_fifth_do_not_help(self):
        self.assertEqual(step1.decide([GOOD, GOOD, BAD, GOOD, GOOD, GOOD]), step1.STOP)


class Waiting(unittest.TestCase):
    def wait(self, results, limit):
        """Return the run, the number of tries and the seconds waited."""
        now = 0
        tries = 0

        def measure():
            nonlocal tries
            tries += 1
            return results[min(tries, len(results)) - 1]

        def sleep(seconds):
            nonlocal now
            now += seconds

        found = step1.wait_for_run(
            measure, limit, clock=lambda: now, sleep=sleep, say=lambda _: None
        )
        return found, tries, now

    def test_waits_until_the_machine_is_quiet(self):
        busy = {"busy": True, "load_average": 30.0, "cores": 12}
        found, tries, now = self.wait([busy, busy, GOOD], 60)
        self.assertIs(found, GOOD)
        self.assertEqual((tries, now), (3, 2 * step1.CHECK_EVERY))

    def test_gives_up_when_the_time_is_over(self):
        busy = {"busy": True, "load_average": 30.0, "cores": 12}
        found, _, now = self.wait([busy], 60)
        self.assertIsNone(found)
        self.assertEqual(now, 60)


class Saving(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.file = self.folder / "new" / "runs.json"

    def test_a_later_call_finds_the_runs_of_its_build(self):
        saved = step1.SavedRuns(self.file, {"runner": "a"})
        self.assertEqual(saved.runs, [])
        saved.add(GOOD)
        saved.add(BAD)
        self.assertEqual(step1.SavedRuns(self.file, {"runner": "a"}).runs, [GOOD, BAD])

    def test_another_build_does_not_replace_the_first_one(self):
        step1.SavedRuns(self.file, {"runner": "a"}).add(BAD)
        other = step1.SavedRuns(self.file, {"runner": "b"})
        self.assertEqual(other.runs, [])
        other.add(GOOD)
        self.assertEqual(step1.SavedRuns(self.file, {"runner": "a"}).runs, [BAD])
        self.assertEqual(step1.SavedRuns(self.file, {"runner": "b"}).runs, [GOOD])
        self.assertEqual(len(json.loads(self.file.read_text())), 2)

    def test_a_run_that_decides_nothing_is_not_saved(self):
        unusable = run()
        unusable["programs"]["fib"]["pocketpy"] = None
        saved = step1.SavedRuns(self.file, {"runner": "a"})
        with self.assertRaises(step1.MeasurementError):
            saved.add(unusable)
        self.assertEqual(saved.runs, [])
        self.assertFalse(self.file.exists())

    def call_main(self, **replaced):
        """Call main() with made-up programs and return its exit code."""
        arguments = ["step1.py", "--runs", str(self.file)]
        for name in step1.BUILT:
            path = self.folder / name
            path.write_text(name)
            arguments += [f"--{name}", str(path)]
        with (
            mock.patch("sys.argv", arguments),
            mock.patch.multiple(step1, **replaced),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            return step1.main()

    def test_a_run_is_saved_before_it_is_printed(self):
        measure = mock.Mock(return_value=GOOD)
        broken = mock.Mock(side_effect=BrokenPipeError)
        with self.assertRaises(BrokenPipeError):
            self.call_main(run_benchmark=measure, print_run=broken)
        [entry] = json.loads(self.file.read_text())
        self.assertEqual(len(entry["runs"]), 1)

        # The next call needs only two more runs.
        self.assertEqual(self.call_main(run_benchmark=measure), 0)
        self.assertEqual(measure.call_count, 3)

    def test_the_benchmark_belongs_to_the_build(self):
        paths = {name: self.folder / name for name in step1.BUILT}
        for path in paths.values():
            path.write_text("")
        names = step1.fingerprints(mock.Mock(**paths)).keys()
        for name in ["runner", "benchmark.py", "benchmarks/hello.py", "benchmarks/fib.py"]:
            self.assertIn(name, names)


if __name__ == "__main__":
    unittest.main()
