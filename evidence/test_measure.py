"""Tests for measure.py and benchmark.py, with made-up results and made-up engines."""
import contextlib
import hashlib
import io
import json
import shlex
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import benchmark
import measure


# How long each program takes in PocketPy, in milliseconds.
POCKETPY = {
    "hello": 3.0, "fib": 35.0, "loop": 60.0, "containers": 120.0,
    "methods": 50.0, "strings": 48.0, "churn": 80.0,
}
POCKETPY_MEGABYTES = 4.0


def run(size=400_000, times=None, megabytes=None):
    """One run in which Kringel is as fast as PocketPy and needs half the memory.

    times and megabytes replace Kringel's numbers of single programs. A time of
    None means that the program failed.
    """
    times = POCKETPY | (times or {})
    megabytes = dict.fromkeys(POCKETPY, 2.0) | (megabytes or {})
    return {
        "size": size,
        "load_average": 2.0,
        "programs": {
            program: {
                "pocketpy": {"milliseconds": pocketpy, "peak_megabytes": POCKETPY_MEGABYTES},
                "kringel": times[program]
                and {"milliseconds": times[program], "peak_megabytes": megabytes[program]},
            }
            for program, pocketpy in POCKETPY.items()
        },
    }


GOOD = run()
BAD = run(times={"fib": 70.0})
RATIOS = {name: 1.05 if name == "fib" else 1.5 for name in POCKETPY if name != "hello"}


def missed(result):
    return [check.name for check in measure.check_run(result) if not check.passed]


class Limits(unittest.TestCase):
    def test_a_run_exactly_at_every_limit_passes(self):
        times = {name: POCKETPY[name] * ratio for name, ratio in RATIOS.items()}
        at_the_limit = run(1_500_000, times | {"hello": 4.0}, dict.fromkeys(POCKETPY, 6.0))
        self.assertEqual(missed(at_the_limit), [])

    def test_the_size_limit_can_be_missed_alone(self):
        self.assertEqual(missed(run(size=1_500_001)), ["size"])

    def test_each_time_limit_can_be_missed_alone(self):
        self.assertEqual(missed(run(times={"hello": 4.01})), ["hello"])
        for name, ratio in RATIOS.items():
            with self.subTest(program=name):
                self.assertEqual(missed(run(times={name: POCKETPY[name] * ratio + 0.01})), [name])

    def test_each_memory_limit_can_be_missed_alone(self):
        for name in POCKETPY:
            with self.subTest(program=name):
                self.assertEqual(missed(run(megabytes={name: 6.01})), [f"{name} memory"])

    def test_a_program_that_fails_in_kringel_misses_its_limit(self):
        self.assertEqual(missed(run(times={"churn": None})), ["churn"])

    def test_every_benchmark_has_a_limit(self):
        self.assertEqual(list(benchmark.PROGRAMS), ["hello", *measure.MAX_RATIOS])

    def test_a_program_that_fails_in_pocketpy_is_no_measurement(self):
        result = run()
        result["programs"]["fib"]["pocketpy"] = None
        with self.assertRaises(measure.MeasurementError):
            measure.check_run(result)


class Decision(unittest.TestCase):
    def test_three_good_runs_mean_continue(self):
        self.assertEqual(measure.decide([GOOD] * 3), measure.CONTINUE)

    def test_missing_any_single_limit_three_times_means_stop(self):
        for result in [
            run(size=1_500_001),
            run(times={"hello": 4.01}),
            run(times={"strings": 72.1}),
            run(megabytes={"churn": 6.01}),
        ]:
            with self.subTest(missed=missed(result)):
                self.assertEqual(measure.decide([result] * 3), measure.STOP)

    def test_good_bad_good_good_good_means_continue(self):
        runs = [GOOD, BAD, GOOD, GOOD, GOOD]
        for count in range(5):
            self.assertEqual(measure.decide(runs[:count]), measure.UNKNOWN)
        self.assertEqual(measure.decide(runs), measure.CONTINUE)

    def test_stops_once_five_runs_cannot_contain_three_good_ones_in_a_row(self):
        self.assertEqual(measure.decide([GOOD, GOOD, BAD]), measure.STOP)
        self.assertEqual(measure.decide([BAD, BAD]), measure.UNKNOWN)
        self.assertEqual(measure.decide([BAD, BAD, GOOD, GOOD]), measure.UNKNOWN)
        self.assertEqual(measure.decide([BAD, BAD, GOOD, BAD]), measure.STOP)

    def test_runs_after_the_fifth_do_not_help(self):
        self.assertEqual(measure.decide([GOOD, GOOD, BAD, GOOD, GOOD, GOOD]), measure.STOP)


class Waiting(unittest.TestCase):
    def wait(self, results, limit):
        """Return the run, the number of tries and the seconds waited."""
        now = 0
        tries = 0

        def try_once():
            nonlocal tries
            tries += 1
            return results[min(tries, len(results)) - 1]

        def sleep(seconds):
            nonlocal now
            now += seconds

        found = measure.wait_for_run(
            try_once, limit, clock=lambda: now, sleep=sleep, say=lambda _: None
        )
        return found, tries, now

    def test_waits_until_the_machine_is_quiet(self):
        busy = {"busy": True, "load_average": 30.0, "cores": 12}
        found, tries, now = self.wait([busy, busy, GOOD], 60)
        self.assertIs(found, GOOD)
        self.assertEqual((tries, now), (3, 2 * measure.CHECK_EVERY))

    def test_a_run_that_ends_busy_does_not_count(self):
        ended_busy = GOOD | {"busy": True, "load_average_at_end": 9.0, "cores": 12}
        found, tries, _ = self.wait([ended_busy, GOOD], 60)
        self.assertIs(found, GOOD)
        self.assertEqual(tries, 2)

    def test_gives_up_when_the_time_is_over(self):
        busy = {"busy": True, "load_average": 30.0, "cores": 12}
        found, _, now = self.wait([busy], 60)
        self.assertIsNone(found)
        self.assertEqual(now, 60)


def digest(text):
    return hashlib.sha256(text.encode()).hexdigest()


HOST_PROGRAM = Path(measure.__file__).parent / "embedders/pocketpy.c"
# What build_pocketpy.sh writes for the made-up program of call_main().
RECORD = f"""\
flags: -O2 -DNDEBUG -std=c11
pocketpy.c: 195e4401002afd4ff15d8ece0632bfc6695079e9813baf26f4842b7b8ac3bdd2
pocketpy.h: 4a761b5891bcdb88a4caba735e05a830ea7db1579e5facd398c155796a0e80a4
host program: {digest(HOST_PROGRAM.read_text())}
program: {digest("pocketpy")}
"""


class Saving(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.file = self.folder / "new" / "runs.json"

    def test_a_later_call_finds_the_runs_of_its_build(self):
        saved = measure.SavedRuns(self.file, {"runner": "a"})
        self.assertEqual(saved.runs, [])
        saved.add(GOOD)
        saved.add(BAD)
        self.assertEqual(measure.SavedRuns(self.file, {"runner": "a"}).runs, [GOOD, BAD])

    def test_another_build_does_not_replace_the_first_one(self):
        measure.SavedRuns(self.file, {"runner": "a"}).add(BAD)
        other = measure.SavedRuns(self.file, {"runner": "b"})
        self.assertEqual(other.runs, [])
        other.add(GOOD)
        self.assertEqual(measure.SavedRuns(self.file, {"runner": "a"}).runs, [BAD])
        self.assertEqual(measure.SavedRuns(self.file, {"runner": "b"}).runs, [GOOD])
        self.assertEqual(len(json.loads(self.file.read_text())), 2)

    def test_a_run_that_decides_nothing_is_not_saved(self):
        unusable = run()
        unusable["programs"]["fib"]["pocketpy"] = None
        saved = measure.SavedRuns(self.file, {"runner": "a"})
        with self.assertRaises(measure.MeasurementError):
            saved.add(unusable)
        self.assertEqual(saved.runs, [])
        self.assertFalse(self.file.exists())

    def call_main(self, *more, record=RECORD, **replaced):
        """Call main() with made-up programs and return its exit code."""
        arguments = ["measure.py", "--runs", str(self.file)]
        for name in measure.BUILT:
            path = self.folder / name
            path.write_text(name)
            arguments += [f"--{name}", str(path)]
        if record is not None:
            (self.folder / "pocketpy.build").write_text(record)
        arguments += more
        with (
            mock.patch("sys.argv", arguments),
            mock.patch.multiple(measure, **replaced),
            contextlib.redirect_stdout(io.StringIO()),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            return measure.main()

    def test_the_exit_code_says_stop(self):
        run_benchmark = mock.Mock(return_value=BAD)
        self.assertEqual(self.call_main(run_benchmark=run_benchmark), 4)
        self.assertEqual(run_benchmark.call_count, 3)

    def test_the_exit_code_says_that_the_machine_was_never_quiet(self):
        busy = mock.Mock(return_value={"busy": True, "load_average": 30.0, "cores": 12})
        self.assertEqual(self.call_main("--wait", "0", run_benchmark=busy), 3)

    def test_the_size_is_that_of_the_runner(self):
        without_size = {name: value for name, value in GOOD.items() if name != "size"}
        self.call_main(run_benchmark=mock.Mock(return_value=without_size))
        [entry] = json.loads(self.file.read_text())
        self.assertEqual([saved["size"] for saved in entry["runs"]], [len("runner")] * 3)

    def test_a_build_that_changes_during_a_run_decides_nothing(self):
        for name in measure.BUILT:
            with self.subTest(changed=name):

                def change(_, name=name):
                    (self.folder / name).write_text("changed")
                    return GOOD

                with self.assertRaisesRegex(measure.MeasurementError, "changed during the run"):
                    self.call_main(run_benchmark=change)
                self.assertFalse(self.file.exists())

    def test_an_unknown_or_different_pocketpy_decides_nothing(self):
        records = {
            "missing": None,
            "empty": "",
            "without -DNDEBUG": RECORD.replace(" -DNDEBUG", ""),
            "of another program": RECORD.replace(digest("pocketpy"), digest("older")),
            "of other sources": RECORD.replace("pocketpy.c: 195e", "pocketpy.c: 0000"),
            "of another host program": RECORD.replace("host program: ", "host program: 0"),
        }
        for name, record in records.items():
            with self.subTest(record=name):
                self.assertNotEqual(record, RECORD)
                run_benchmark = mock.Mock(return_value=GOOD)
                with self.assertRaisesRegex(measure.MeasurementError, "build-pocketpy"):
                    self.call_main(record=record, run_benchmark=run_benchmark)
                run_benchmark.assert_not_called()

    def test_a_run_is_saved_before_it_is_printed(self):
        run_benchmark = mock.Mock(return_value=GOOD)
        broken = mock.Mock(side_effect=BrokenPipeError)
        with self.assertRaises(BrokenPipeError):
            self.call_main(run_benchmark=run_benchmark, print_run=broken)
        [entry] = json.loads(self.file.read_text())
        self.assertEqual(len(entry["runs"]), 1)

        # The next call needs only two more runs.
        self.assertEqual(self.call_main(run_benchmark=run_benchmark), 0)
        self.assertEqual(run_benchmark.call_count, 3)

    def test_counting_instructions_neither_waits_nor_saves(self):
        run_benchmark = mock.Mock()
        count = mock.Mock(
            return_value={
                "pocketpy": {
                    "instructions": 20_000_000,
                    "cycles": 10_000_000,
                    "peak_megabytes": 4.0,
                },
                "kringel": {
                    "instructions": 15_000_000,
                    "cycles": 5_000_000,
                    "peak_megabytes": 2.0,
                },
            }
        )
        output = io.StringIO()
        arguments = ["measure.py", "--runs", str(self.file), "--instructions"]
        for name in measure.BUILT:
            path = self.folder / name
            path.write_text(name)
            arguments += [f"--{name}", str(path)]
        (self.folder / "pocketpy.build").write_text(RECORD)
        with (
            mock.patch("sys.argv", arguments),
            mock.patch.multiple(measure, run_benchmark=run_benchmark, count_program=count),
            contextlib.redirect_stdout(output),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            status = measure.main()
        self.assertEqual(status, 0)
        self.assertEqual(count.call_count, len(POCKETPY))
        run_benchmark.assert_not_called()
        self.assertFalse(self.file.exists())
        text = output.getvalue()
        self.assertIn("million cycles", text)
        self.assertIn("0.500", text)
        self.assertIn("fairly quiet machine", text)

    def test_optional_benchmarks_cannot_replace_the_required_programs(self):
        names = ["exceptions", "generators", "with"]
        with mock.patch("sys.argv", ["benchmark.py", "python=python3.12"]):
            self.assertEqual(benchmark.parse_arguments().programs, list(POCKETPY))
        with mock.patch("sys.argv", ["benchmark.py", "--programs", ",".join(names), "p=python"]):
            self.assertEqual(benchmark.parse_arguments().programs, names)
        args = ["measure.py", "--programs", ",".join(names)]
        stderr = io.StringIO()
        with mock.patch("sys.argv", args), contextlib.redirect_stderr(stderr):
            with self.assertRaises(SystemExit) as error:
                measure.parse_arguments()
            self.assertEqual(error.exception.code, 2)
        self.assertIn("--programs requires --instructions", stderr.getvalue())
        for name in measure.BUILT:
            path = self.folder / name
            path.touch()
            args += [f"--{name}", str(path)]
        with mock.patch("sys.argv", [*args, "--instructions"]):
            options = measure.parse_arguments()
        with (
            mock.patch.object(measure, "count_program", return_value={"a": None, "b": None}) as count,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            measure.print_counts(options)
        self.assertEqual([call.args[0] for call in count.call_args_list], names)

    def test_optional_benchmarks_discard_one_warmup_and_time_seven_runs(self):
        expected = {
            "exceptions": b"1249975000\n",
            "generators": b"4999950000\n",
            "with": b"(1249975000, 50000)\n",
        }
        for program, output in expected.items():
            starts = [(100, 1, output)] + [(ms, 1, output) for ms in range(7)]
            with self.subTest(program=program), mock.patch.object(
                benchmark, "launch", side_effect=starts
            ) as launch:
                results = benchmark.measure(program, {"python": sys.executable}, self.folder)
                self.assertEqual(launch.call_count, 8)
                self.assertEqual(results["python"]["milliseconds"], 3)

    def test_the_benchmark_belongs_to_the_build(self):
        paths = {name: self.folder / name for name in measure.BUILT}
        for path in paths.values():
            path.write_text("")
        self.assertEqual(
            set(measure.fingerprints(mock.Mock(limits=None, **paths))),
            {"pocketpy", "runner", "compiler", "benchmark.py"}
            | {f"benchmarks/{program}.py" for program in POCKETPY},
        )

    def test_limits_change_the_run_key_and_only_the_runner_command(self):
        paths = {name: self.folder / name for name in measure.BUILT}
        for path in paths.values():
            path.write_text("")
        default = mock.Mock(limits=None, **paths)
        limited = mock.Mock(limits=[10, 200], **paths)
        self.assertNotEqual(measure.fingerprints(default), measure.fingerprints(limited))
        commands = measure.engine_commands(default)
        commands["kringel"] = commands["kringel"].replace("|", " --limits 10 200|")
        self.assertEqual(measure.engine_commands(limited), commands)

    def test_the_benchmark_gets_the_runner_and_refuses_a_busy_machine(self):
        paths = {name: Path(f"/a folder/{name}") for name in measure.BUILT}
        process = mock.Mock(stdout='{"busy": true}')
        with mock.patch.object(measure.subprocess, "run", return_value=process) as start:
            self.assertEqual(measure.run_benchmark(mock.Mock(limits=None, **paths)), {"busy": True})
        self.assertEqual(
            start.call_args.args[0],
            [
                sys.executable,
                str(Path(benchmark.__file__).resolve()),
                "--require-idle",
                "--json",
                "pocketpy='/a folder/pocketpy'",
                "kringel='/a folder/runner'|'/a folder/compiler' compile {source} {output}",
            ],
        )


# Stands in for `/usr/bin/time -l -o FILE COMMAND`, which only macOS has.
# The number of instructions and cycles change from start to start.
FAKE_TIME = """\
import pathlib, subprocess, sys
option, output_option, report, *command = sys.argv[1:]
assert (option, output_option) == ("-l", "-o")
status = subprocess.run(command).returncode
starts = pathlib.Path(__file__).with_suffix(".starts")
number = int(starts.read_text()) if starts.exists() else 0
starts.write_text(str(number + 1))
instructions = [90_000_000, 20_000_000, 30_000_000][number % 3]
cycles = [80_000_000, 30_000_000, 40_000_000][number % 3]
pathlib.Path(report).write_text(f'''\
        0.02 real         0.01 user         0.00 sys
             {(number % 3 + 1) * 1_000_000}  maximum resident set size
                  25  involuntary context switches
           {instructions}  instructions retired
           {cycles}  cycles elapsed
             1212776  peak memory footprint
''')
sys.exit(status)
"""


class Engines(unittest.TestCase):
    """Real processes, with Python in the role of every engine."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = folder.name

    def script(self, name, text):
        path = Path(self.folder) / name
        path.write_text(text)
        return shlex.join([sys.executable, str(path)])

    def count(self, engine, fake_time=FAKE_TIME):
        time_command = [*shlex.split(self.script("time.py", fake_time)), "-l"]
        with mock.patch.object(measure, "TIME", time_command):
            return measure.count_program("hello", {"engine": engine}, self.folder)["engine"]

    def test_counts_the_median_and_keeps_the_highest_memory(self):
        self.assertEqual(
            self.count(sys.executable),
            {"instructions": 30_000_000, "cycles": 40_000_000, "peak_megabytes": 3.0},
        )

    def test_a_wrong_result_has_no_count(self):
        self.assertIsNone(self.count(self.script("wrong.py", "print('something else')")))
        self.assertIsNone(self.count(self.script("fails.py", "print('hi'); raise SystemExit(1)")))

    def test_a_report_without_instructions_or_cycles_is_no_measurement(self):
        with self.assertRaises(measure.MeasurementError):
            self.count(sys.executable, "import sys; sys.exit(125)")
        without_cycles = FAKE_TIME.replace("           {cycles}  cycles elapsed\n", "")
        with self.assertRaisesRegex(measure.MeasurementError, "cycles elapsed"):
            self.count(sys.executable, without_cycles)

    def time_engine(self, engine):
        return benchmark.measure("hello", {"engine": engine}, self.folder)["engine"]

    def test_the_benchmark_accepts_only_the_right_result(self):
        self.assertIsNotNone(self.time_engine(sys.executable))
        self.assertIsNone(self.time_engine(self.script("wrong.py", "print('something else')")))
        right_then_fails = self.script("fails.py", "print('hi'); raise SystemExit(1)")
        self.assertIsNone(self.time_engine(right_then_fails))

    def test_a_program_that_never_ends_has_failed(self):
        endless = self.script("endless.py", "print('hi', flush=True)\nwhile True: pass")
        with mock.patch.object(benchmark, "MAX_SECONDS", 0.3):
            self.assertIsNone(self.time_engine(endless))
            silent = self.script("silent.py", "while True: pass")
            self.assertIsNone(self.time_engine(f"{sys.executable}|{silent}"))

    def test_a_program_that_does_not_compile_has_failed(self):
        compiler = self.script("compiler.py", "raise SystemExit(1)")
        engine = f"{sys.executable}|{compiler} {{source}} {{output}}"
        self.assertIsNone(self.count(engine))
        self.assertEqual(
            benchmark.measure("hello", {"engine": engine}, self.folder), {"engine": None}
        )


class Load(unittest.TestCase):
    """12 cores, so the limit is 6 at the start and 7 at the end."""

    def report(self, *loads):
        output = io.StringIO()
        with (
            mock.patch("sys.argv", ["benchmark.py", "--require-idle", "--json", "one=one"]),
            mock.patch.object(benchmark.os, "cpu_count", return_value=12),
            mock.patch.object(benchmark.os, "getloadavg", side_effect=[(n, 0, 0) for n in loads]),
            mock.patch.object(benchmark, "measure", return_value={"one": None}),
            contextlib.redirect_stdout(output),
            contextlib.suppress(SystemExit),
        ):
            benchmark.main()
        return json.loads(output.getvalue())

    def test_a_quiet_machine_may_have_the_load_of_the_benchmark_at_the_end(self):
        self.assertFalse(self.report(6.0, 7.0)["busy"])

    def test_nothing_is_measured_on_a_busy_machine(self):
        report = self.report(6.1)
        self.assertTrue(report["busy"])
        self.assertNotIn("programs", report)

    def test_a_run_that_ends_busy_says_so(self):
        report = self.report(2.0, 7.1)
        self.assertTrue(report["busy"])
        self.assertEqual(report["load_average_at_end"], 7.1)


if __name__ == "__main__":
    unittest.main()
