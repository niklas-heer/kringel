"""Tests for the decision that step1.py makes, with made-up results."""
import unittest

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


if __name__ == "__main__":
    unittest.main()
