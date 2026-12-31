"""Decide whether step 1 passed, by comparing Kringel with PocketPy.

Usage: python3.12 evidence/step1.py [--pocketpy PATH] [--runner PATH]
                                    [--compiler PATH] [--wait SECONDS]
                                    [--runs FILE]

One run times hello, fib and loop once with benchmark.py --require-idle. The
same build must pass three runs in a row within five.

On a busy machine nothing is measured, and that does not count as a run. The
script then tries again every few seconds, for at most --wait seconds in total.

Every run is kept in the --runs file, separately for each build. A build here is
the three programs together with benchmark.py and the benchmarks. A later call
with the same build continues there, so a bad run cannot be lost by starting
again.

Exit status:
    0  continue: every limit is met
    1  something went wrong, and nothing is decided
    2  wrong arguments
    3  not yet known: the machine did not stay quiet for long enough
    4  stop: a limit is missed
"""
import argparse
import hashlib
import json
import shlex
import subprocess
import sys
import time
from pathlib import Path
from typing import NamedTuple

EVIDENCE = Path(__file__).resolve().parent
REPOSITORY = EVIDENCE.parent
# The programs that take part, by the names of their options.
BUILT = ["pocketpy", "runner", "compiler"]
CHECK_EVERY = 5
SAY_EVERY = 60

MAX_BYTES = 1_000_000
MAX_HELLO_DIFFERENCE = 1.0
MAX_RATIOS = {"fib": 1.05, "loop": 1.5}

RUNS = 5
GOOD_RUNS_IN_A_ROW = 3
CONTINUE = "continue"
STOP = "stop"
UNKNOWN = "not yet known"
# Python itself exits with 1 after an unexpected error, so 1 must not mean stop.
EXIT_CODES = {CONTINUE: 0, UNKNOWN: 3, STOP: 4}


class MeasurementError(Exception):
    """The numbers cannot be used, so they decide nothing."""


class Check(NamedTuple):
    name: str
    passed: bool
    text: str


def check_run(run):
    """Compare one run with every limit."""
    size = run["size"]
    checks = [Check("size", size <= MAX_BYTES, f"{size:,} bytes, limit {MAX_BYTES:,}")]
    for program in ["hello", *MAX_RATIOS]:
        results = run["programs"][program]
        if results["pocketpy"] is None:
            raise MeasurementError(f"{program} failed in PocketPy, so there is nothing to compare")
        if results["kringel"] is None:
            checks.append(Check(program, False, "failed in Kringel"))
            continue
        pocketpy = results["pocketpy"]["milliseconds"]
        kringel = results["kringel"]["milliseconds"]
        if program == "hello":
            difference = kringel - pocketpy
            passed = difference <= MAX_HELLO_DIFFERENCE
            compared = f"{difference:+.3f} ms, limit {MAX_HELLO_DIFFERENCE:+.3f} ms"
        else:
            limit = MAX_RATIOS[program]
            passed = kringel <= pocketpy * limit
            compared = f"{kringel / pocketpy:.3f} times as long, limit {limit:.3f}"
        memory = " and ".join(f"{result['peak_megabytes']:.1f}" for result in results.values())
        times = f"PocketPy {pocketpy:.3f} ms, Kringel {kringel:.3f} ms"
        checks.append(Check(program, passed, f"{times}: {compared} (peak memory {memory} MB)"))
    return checks


def decide(runs):
    """Turn the runs of one build into CONTINUE, STOP or UNKNOWN."""
    in_a_row = 0
    for number, run in enumerate(runs[:RUNS], start=1):
        in_a_row = in_a_row + 1 if all(check.passed for check in check_run(run)) else 0
        if in_a_row == GOOD_RUNS_IN_A_ROW:
            return CONTINUE
        if in_a_row + RUNS - number < GOOD_RUNS_IN_A_ROW:
            return STOP
    return UNKNOWN


def wait_for_run(measure, deadline, clock=time.monotonic, sleep=time.sleep, say=print):
    """Measure as soon as the machine is quiet. Return None if the time is over first."""
    lowest = None
    next_message = clock()
    while True:
        result = measure()
        if not result.get("busy"):
            return result
        load = result["load_average"]
        lowest = load if lowest is None else min(lowest, load)
        now = clock()
        if now >= deadline:
            say(f"gave up waiting: the lowest load average was {lowest:.1f}")
            return None
        if now >= next_message:
            limit = result["cores"] / 2
            say(f"waiting for a quiet machine: load average {load:.1f}, limit {limit:g}")
            next_message = now + SAY_EVERY
        sleep(min(CHECK_EVERY, deadline - now))


def run_benchmark(options):
    quoted = {name: shlex.quote(str(getattr(options, name))) for name in BUILT}
    process = subprocess.run(
        [
            sys.executable,
            str(EVIDENCE / "benchmark.py"),
            "--require-idle",
            "--json",
            "--programs",
            ",".join(["hello", *MAX_RATIOS]),
            f"pocketpy={quoted['pocketpy']}",
            f"kringel={quoted['runner']}|{quoted['compiler']} compile {{source}} {{output}}",
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    try:
        return json.loads(process.stdout)
    except json.JSONDecodeError:
        raise MeasurementError(f"benchmark.py failed:\n{process.stderr}") from None


def fingerprints(options):
    """Return the SHA-256 of every file that the numbers depend on."""
    files = {name: getattr(options, name) for name in BUILT}
    benchmarks = [f"benchmarks/{program}.py" for program in ["hello", *MAX_RATIOS]]
    files |= {name: EVIDENCE / name for name in ["benchmark.py", *benchmarks]}
    return {name: hashlib.sha256(file.read_bytes()).hexdigest() for name, file in files.items()}


class SavedRuns:
    """The runs of one build, in a file that also keeps those of other builds."""

    def __init__(self, file, build):
        self.file = file
        self.entries = json.loads(file.read_text()) if file.exists() else []
        for entry in self.entries:
            if entry["build"] == build:
                self.runs = entry["runs"]
                return
        self.runs = []
        self.entries.append({"build": build, "runs": self.runs})

    def add(self, run):
        # This fails if the run decides nothing. It must not count then.
        check_run(run)
        self.runs.append(run)
        self.file.parent.mkdir(parents=True, exist_ok=True)
        # An interrupted write must not damage the earlier runs.
        new_file = self.file.with_suffix(".new")
        new_file.write_text(json.dumps(self.entries, indent=2) + "\n")
        new_file.replace(self.file)


def print_run(number, run):
    print(f"run {number}, load average {run['load_average']:.1f}")
    for check in check_run(run):
        print(f"  {'ok    ' if check.passed else 'MISSED'} {check.name:<6} {check.text}")
    sys.stdout.flush()


def parse_arguments():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--pocketpy", type=Path, default=EVIDENCE / "build/pocketpy")
    parser.add_argument("--runner", type=Path, default=REPOSITORY / "target/release/kringel-run")
    parser.add_argument("--compiler", type=Path, default=REPOSITORY / "target/release/kringel")
    parser.add_argument("--wait", type=float, default=540)
    parser.add_argument("--runs", type=Path, default=EVIDENCE / "build/step1-runs.json")
    options = parser.parse_args()
    for name in BUILT:
        path = getattr(options, name).resolve()
        if not path.is_file():
            parser.exit(2, f"{path} does not exist; build it first\n")
        setattr(options, name, path)
    return options


def main():
    options = parse_arguments()
    build = fingerprints(options)
    size = options.runner.stat().st_size
    for name, fingerprint in build.items():
        print(f"{name:<19} SHA-256 {fingerprint}")
    saved = SavedRuns(options.runs, build)
    runs = saved.runs
    for number, run in enumerate(runs, start=1):
        print("from an earlier call: ", end="")
        print_run(number, run)

    def say(text):
        print(text, flush=True)

    deadline = time.monotonic() + options.wait
    while decide(runs) == UNKNOWN:
        run = wait_for_run(lambda: run_benchmark(options), deadline, say=say)
        if run is None:
            break
        if fingerprints(options) != build:
            raise MeasurementError("a file of this build changed during the run")
        saved.add({"size": size, **run})
        print_run(len(runs), runs[-1])

    decision = decide(runs)
    print(f"decision after {len(runs)} runs: {decision}")
    return EXIT_CODES[decision]


if __name__ == "__main__":
    try:
        sys.exit(main())
    except MeasurementError as error:
        sys.exit(f"nothing is decided: {error}")
