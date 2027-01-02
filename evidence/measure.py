"""Decide whether Kringel meets its limits, by comparing it with PocketPy.

Usage: python3.12 evidence/measure.py [--pocketpy PATH] [--runner PATH]
                                      [--compiler PATH] [--wait SECONDS]
                                      [--limits STEPS BYTES]
                                      [--runs FILE] [--instructions [--programs LIST]]

One run measures all seven programs with benchmark.py --require-idle. The same
build must pass three runs in a row within five. The limits cover the size of
the runner, and the time and the peak memory of every program.

A run on a busy machine does not count, whether the machine was busy at the start
or became busy until the end. The script then tries again every few seconds, for
at most --wait seconds in total.

PocketPy must come from build_pocketpy.sh. The script checks the record that it
leaves next to the program, and decides nothing without it.

Pass --limits STEPS BYTES to run the same binary with both engine limits enabled.
Runs with different limits are stored separately.

Every run is kept in the --runs file, separately for each build. A build here is
the three programs together with benchmark.py and the benchmarks. A later call
with the same build continues there, so a bad run cannot be lost by starting
again.

--instructions decides nothing and saves nothing. It counts the instructions,
the cycles and the peak memory of every program with `/usr/bin/time -l`, which
only macOS has. Instructions and memory hardly depend on the load, so it does
not wait for a quiet machine; cycles need a fairly quiet machine.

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
import re
import shlex
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import NamedTuple

import benchmark

EVIDENCE = Path(__file__).resolve().parent
REPOSITORY = EVIDENCE.parent
# The programs that take part, by the names of their options.
BUILT = ["pocketpy", "runner", "compiler"]
CHECK_EVERY = 5
SAY_EVERY = 60

MAX_BYTES = 1_500_000
MAX_HELLO_DIFFERENCE = 1.0
# How many times as long as PocketPy each program may take.
MAX_RATIOS = {
    "fib": 1.05, "loop": 1.5, "containers": 1.5, "methods": 1.5, "strings": 1.5, "churn": 1.5,
}
MAX_MEMORY_RATIO = 1.5

RUNS = 5
GOOD_RUNS_IN_A_ROW = 3

# What build_pocketpy.sh must have recorded. A program built without -DNDEBUG is
# slower, so comparing with it would favor Kringel.
POCKETPY_BUILD = {
    "flags": "-O2 -DNDEBUG -std=c11",
    "pocketpy.c": "195e4401002afd4ff15d8ece0632bfc6695079e9813baf26f4842b7b8ac3bdd2",
    "pocketpy.h": "4a761b5891bcdb88a4caba735e05a830ea7db1579e5facd398c155796a0e80a4",
}

TIME = ["/usr/bin/time", "-l"]
COUNTED_STARTS = 3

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
    for program in benchmark.PROGRAMS:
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
        times = f"PocketPy {pocketpy:.3f} ms, Kringel {kringel:.3f} ms"
        checks.append(Check(program, passed, f"{times}: {compared}"))
        checks.append(check_memory(program, results))
    return checks


def check_memory(program, results):
    pocketpy = results["pocketpy"]["peak_megabytes"]
    kringel = results["kringel"]["peak_megabytes"]
    return Check(
        f"{program} memory",
        kringel <= pocketpy * MAX_MEMORY_RATIO,
        f"PocketPy {pocketpy:.1f} MB, Kringel {kringel:.1f} MB: "
        f"{kringel / pocketpy:.3f} times as much, limit {MAX_MEMORY_RATIO:.3f}",
    )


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
        # The end is missing if the machine was already busy at the start.
        load = result.get("load_average_at_end", result["load_average"])
        if "load_average_at_end" in result:
            say(f"a run does not count: load average {load:.1f} at its end")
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


def engine_commands(options):
    """Return the commands of both engines in the form that benchmark.py takes."""
    quoted = {name: shlex.quote(str(getattr(options, name))) for name in BUILT}
    if options.limits:
        steps, memory = options.limits
        quoted["runner"] += f" --limits {steps} {memory}"
    return {
        "pocketpy": quoted["pocketpy"],
        "kringel": f"{quoted['runner']}|{quoted['compiler']} compile {{source}} {{output}}",
    }


def run_benchmark(options):
    process = subprocess.run(
        [
            sys.executable,
            str(EVIDENCE / "benchmark.py"),
            "--require-idle",
            "--json",
            *(f"{name}={command}" for name, command in engine_commands(options).items()),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    try:
        return json.loads(process.stdout)
    except json.JSONDecodeError:
        raise MeasurementError(f"benchmark.py failed:\n{process.stderr}") from None


def count_start(command, expected):
    """Start a program once. Return instructions, cycles and peak memory, or None if it failed."""
    with tempfile.NamedTemporaryFile("r") as report:
        process = subprocess.run(
            [*TIME, "-o", report.name, *command],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            check=False,
        )
        text = report.read()
    counts = {}
    for name in ["instructions retired", "cycles elapsed", "maximum resident set size"]:
        found = re.search(rf"^\s*(\d+)\s+{name}$", text, re.MULTILINE)
        if not found:
            raise MeasurementError(f"{shlex.join(TIME)} does not report {name!r} on this machine")
        counts[name] = int(found[1])
    if process.returncode != 0 or process.stdout != expected:
        return None
    return (
        counts["instructions retired"],
        counts["cycles elapsed"],
        counts["maximum resident set size"],
    )


def count_program(program, engines, folder):
    """Return the median instructions and cycles, and peak memory, of each engine."""
    commands, expected = benchmark.prepare(program, engines, folder)
    counted = dict.fromkeys(engines)
    for name, command in commands.items():
        if command is None:
            continue
        starts = [count_start(command, expected) for _ in range(COUNTED_STARTS)]
        if None not in starts:
            instructions, cycles, memory = zip(*starts)
            counted[name] = {
                "instructions": statistics.median(instructions),
                "cycles": statistics.median(cycles),
                "peak_megabytes": max(memory) / 1_000_000,
            }
    return counted


def print_counts(options):
    """Print one row per program: PocketPy, Kringel and how many times as much Kringel needs."""
    engines = engine_commands(options)
    print(f"{'':<12}{'million instructions':>30}{'million cycles':>30}{'peak memory in MB':>30}")
    print(f"{'program':<12}" + f"{'PocketPy':>10}{'Kringel':>10}{'ratio':>10}" * 3)
    with tempfile.TemporaryDirectory() as folder:
        for program in options.programs:
            counted = count_program(program, engines, folder)
            row = f"{program:<12}"
            for unit, scale in [
                ("instructions", 1_000_000),
                ("cycles", 1_000_000),
                ("peak_megabytes", 1),
            ]:
                values = [result and result[unit] / scale for result in counted.values()]
                row += "".join("failed".rjust(10) if v is None else f"{v:10.1f}" for v in values)
                pocketpy, kringel = values
                row += "-".rjust(10) if None in values else f"{kringel / pocketpy:10.3f}"
            print(row, flush=True)
    print("note: cycles need a fairly quiet machine", flush=True)


def sha256(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def check_pocketpy(program):
    """Raise an error unless build_pocketpy.sh built this program from the expected sources."""
    record = program.with_name(program.name + ".build")
    again = "run `mise run build-pocketpy` again"
    if not record.is_file():
        raise MeasurementError(f"{record} is missing, so the build is unknown; {again}")
    recorded = dict(line.partition(": ")[::2] for line in record.read_text().splitlines())
    expected = POCKETPY_BUILD | {
        "host program": sha256(EVIDENCE / "embedders/pocketpy.c"),
        "program": sha256(program),
    }
    for name, value in expected.items():
        if recorded.get(name) != value:
            raise MeasurementError(
                f"{record} has {recorded.get(name)!r} for {name!r}, not {value!r}; {again}"
            )


def fingerprints(options):
    """Return the SHA-256 of every file that the numbers depend on."""
    files = {name: getattr(options, name) for name in BUILT}
    benchmarks = [f"benchmarks/{program}.py" for program in benchmark.PROGRAMS]
    files |= {name: EVIDENCE / name for name in ["benchmark.py", *benchmarks]}
    build = {name: sha256(file) for name, file in files.items()}
    if options.limits:
        build["limits"] = options.limits
    return build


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
        print(f"  {'ok    ' if check.passed else 'MISSED'} {check.name:<17} {check.text}")
    sys.stdout.flush()


def parse_arguments():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--pocketpy", type=Path, default=EVIDENCE / "build/pocketpy")
    parser.add_argument("--runner", type=Path, default=REPOSITORY / "target/release/kringel-run")
    parser.add_argument("--compiler", type=Path, default=REPOSITORY / "target/release/kringel")
    parser.add_argument("--limits", nargs=2, type=int, metavar=("STEPS", "BYTES"))
    parser.add_argument("--wait", type=float, default=540)
    parser.add_argument("--runs", type=Path, default=EVIDENCE / "build/runs.json")
    parser.add_argument("--instructions", action="store_true")
    parser.add_argument("--programs", type=benchmark.program_list)
    options = parser.parse_args()
    if options.limits and any(n < 0 or n >= 2**64 for n in options.limits):
        parser.error("--limits needs two unsigned 64-bit integers")
    if options.programs is not None and not options.instructions:
        parser.error("--programs requires --instructions")
    if options.programs is None:
        options.programs = list(benchmark.PROGRAMS)
    for name in BUILT:
        path = getattr(options, name).resolve()
        if not path.is_file():
            parser.exit(2, f"{path} does not exist; build it first\n")
        setattr(options, name, path)
    return options


def main():
    options = parse_arguments()
    if options.instructions:
        try:
            check_pocketpy(options.pocketpy)
        except MeasurementError as error:
            print(f"warning: {error}", file=sys.stderr)
        print_counts(options)
        return 0
    check_pocketpy(options.pocketpy)
    build = fingerprints(options)
    size = options.runner.stat().st_size
    for name, fingerprint in build.items():
        if name == "limits":
            print(f"Kringel limits     {fingerprint[0]} steps, {fingerprint[1]} bytes")
        else:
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
