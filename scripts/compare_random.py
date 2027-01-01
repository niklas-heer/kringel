"""Run random programs in Kringel and CPython and compare the results.

Usage: python3.12 scripts/compare_random.py [--seed NUMBER] [--programs NUMBER]
           [--kinds KIND,...] [--always] [--seconds NUMBER] [--jobs NUMBER]
           [--stop-after SECONDS] [--runner PATH] [--runner-is-slow] [--show NUMBER]
           [--only NUMBER] [--shrink-seconds NUMBER]

Output, exception, message and traceback lines must be equal. The same seed always creates
the same programs, except on a machine that is so slow that CPython needs more than 2 seconds
for one of them. Then the script says so. `--show 12` prints program 12 of a seed and does not run anything.
`--only 12 --shrink-seconds 60` runs only this one and takes more time to make it shorter.

Every other block of 25 programs collects garbage at every possible place. With `--always`
all do. With a runner that has AddressSanitizer, this finds uses of freed memory.

Use --kinds control_flow to compare every event, including caught exceptions and cleanup.
This kind also counts unsupported features as differences. It is separate from the default mix.

By default, half of the programs are of the kind `errors`. Each one is tiny and ends with one mistake.

In the default mix these programs do not count as different:

- Kringel ends with "is not supported yet", and its output until then is right.
- The program takes too long in both engines or only in CPython.
- A program that is only for memory gives another result. There, CPython has no clear rule.
- Both end with a RecursionError. They count the calls inside built-in code differently, so only
  the output that both have must be equal.

Nothing compares these: source lines and `^^^^` marks in tracebacks, suggestions, the text of
a SyntaxError, warnings, and what random_programs/errors.py leaves out on purpose.

Each mismatch gets a line of JSON in a new file under the Cargo target directory.
It includes the seed, program number, kinds, collection mode and the shortest source
that still reproduced the difference within the time budget. The script prints one
example from each of the largest groups. It exits with status 1 if a program differs,
if the time limit prevents a full run, or if fewer than 80% of the programs give a useful result.
"""
import argparse
import collections
import concurrent.futures
import dataclasses
import itertools
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import threading
import time
import warnings
from pathlib import Path

from random_programs import (
    Program, attributes, callbacks, calls, class_changes, control_flow, errors, found_methods,
    sets, statements, subclasses, values,
)
from random_programs.shrink import shrink

TARGET = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
RUNNER = TARGET / "release/examples/run_many"
CPYTHON = Path(__file__).parent / "random_programs/cpython.py"
PYTHON = [sys.executable, "-P", "-s", "-S", "-W", "ignore", CPYTHON]
DEFAULT_KINDS = {
    "statements": statements.create,
    "values": values.create,
    "callbacks": callbacks.create,
    "attributes": attributes.create,
    "class_changes": class_changes.create,
    "calls": calls.create,
    "sets": sets.create,
    "subclasses": subclasses.create,
    "errors": errors.create,
    "found_methods": found_methods.create,
}
KINDS = {**DEFAULT_KINDS, "control_flow": control_flow.create}
# Each of these programs checks one error and is tiny, so there are more of them.
SHARES = {"errors": 9}
MIN_USEFUL = 0.8
PROGRAMS_PER_PROCESS = 25
# Neither macOS nor the engines limit the memory of a process. No program needs this much. A
# runner with AddressSanitizer needs more, because that surrounds each object with free space.
MAX_KILOBYTES = 700_000
MAX_KILOBYTES_WITH_SANITIZER = 1_500_000
# AddressSanitizer keeps freed memory for a while to find uses of it. By default 256 MB, and
# the true size is a multiple of that if the objects are small.
ASAN_OPTIONS = "quarantine_size_mb=64:detect_leaks=0:detect_stack_use_after_return=0"
MAX_GROUPS = 12
# A collection at every place takes longer the more objects a program has.
ALWAYS_IS_SLOWER = 4


@dataclasses.dataclass
class Result:
    output: str
    error: str

    @property
    def last_line(self):
        return self.error.rsplit("\n", 1)[-1]

    def __str__(self):
        return f"{self.output}{self.error}"


class Engine:
    """A command that reads many programs and writes the result of each."""

    running = {}

    def __init__(self, *command):
        self.command = [str(part) for part in command]

    def run(self, sources):
        """Returns a result for each program. If one ends the process, the others still run."""
        results = []
        while len(results) < len(sources):
            texts = [source.encode() for source in sources[len(results):]]
            data = b"".join(b"%d\n%s" % (len(text), text) for text in texts)
            environment = {**os.environ, "PYTHONHASHSEED": "0", "ASAN_OPTIONS": ASAN_OPTIONS}
            process = subprocess.Popen(
                self.command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                stderr=subprocess.PIPE, env=environment,
            )
            self.running[process.pid] = process
            output, problem = process.communicate(data)
            del self.running[process.pid]
            finished = list(split(output))
            results += finished
            if len(finished) < len(texts):
                results.append(Result("", describe_crash(problem.decode(errors="replace"))))
        return results


def split(data):
    position = 0
    while (end := data.find(b"\n", position)) != -1:
        lengths = [int(length) for length in data[position:end].split()]
        position = end + 1
        parts = []
        for length in lengths:
            parts.append(data[position:position + length].decode(errors="replace"))
            position += length
        if position > len(data):
            return
        yield Result(*parts)


def describe_crash(problem):
    """The first lines that say what happened and where."""
    if "AddressSanitizer" in problem:
        frames = re.findall(r"#\d+ 0x\w+ in (.*)", problem)
        frames = [frame for frame in frames if "kringel" in frame][:6]
        kind = re.search(r"AddressSanitizer: (\S+)", problem)
        problem = "\n".join([kind[1] if kind else "", *frames])
    return "Crash: " + (problem.strip()[-3000:] or "the process was stopped")


def used_memory(processes):
    """Yields each process with its memory in kilobytes."""
    if sys.platform == "linux":
        for process in processes:
            try:
                status = Path(f"/proc/{process}/status").read_text()
            except OSError:
                continue
            # A process that has just ended has no memory.
            if found := re.search(r"VmRSS:\s+(\d+)", status):
                yield process, int(found[1])
        return
    command = ["ps", "-o", "pid=,rss=", "-p", ",".join(map(str, processes))]
    for line in subprocess.run(command, capture_output=True, text=True).stdout.splitlines():
        process, kilobytes = map(int, line.split())
        yield process, kilobytes


def watch_memory(limit):
    while True:
        time.sleep(0.2)
        if not (processes := dict(Engine.running)):
            continue
        for process, kilobytes in used_memory(processes):
            if kilobytes > limit:
                print(f"process {process} needed {kilobytes // 1000} MB and was stopped", flush=True)
                processes[process].kill()


def without_addresses(result):
    clean = [re.sub(r"0x[0-9a-f]+", "0x", text) for text in (result.output, result.error)]
    if clean[1].startswith("  File ") and "SyntaxError: " in clean[1]:
        clean[1] = clean[1].rsplit("\n", 1)[-1]
    return Result(*clean)


def compare(expected, actual, only_memory, control_flow=False):
    """Returns how the results compare. Only `different`, `crash` and `slow` are mistakes."""
    if actual.error.startswith("Crash: "):
        return "crash"
    if expected.error.startswith("Crash: "):
        return "crash in CPython"
    if actual.error == "TimeLimit":
        return "slow in both" if expected.error == "TimeLimit" else "slow"
    if expected.error == "TimeLimit":
        return "slow in CPython"
    if expected.error.startswith("SyntaxError"):
        return "invalid"
    if control_flow:
        return "equal" if actual == expected else "different"
    if only_memory:
        return "only memory"
    expected, actual = without_addresses(expected), without_addresses(actual)
    if actual == expected:
        return "equal"
    if actual.error.endswith(" is not supported yet"):
        return "unsupported" if expected.output.startswith(actual.output) else "different"
    if expected.last_line.startswith("RecursionError") and actual.last_line.startswith("RecursionError"):
        length = min(len(expected.output), len(actual.output))
        return "deep in both" if expected.output[:length] == actual.output[:length] else "different"
    return "different"


RARE = ["slow in both", "slow in CPython", "crash in CPython", "invalid"]
WRONG = ["different", "crash", "slow"]


class Comparison:
    def __init__(self, options, seconds):
        self.cpython = Engine(*PYTHON, seconds)
        # The default mix needs PYTHONHASHSEED. Control flow has no unordered
        # values and can ignore all Python environment settings.
        self.isolated = Engine(sys.executable, "-I", "-S", "-W", "ignore", CPYTHON, seconds)
        runner = Path(options.runner).resolve()
        self.kringel = {False: Engine(runner, seconds), True: Engine(runner, "--always", ALWAYS_IS_SLOWER * seconds)}

    def answers(self, programs, always):
        """The results of CPython, of Kringel, and how they compare."""
        sources = [program.source for program in programs]
        python = self.isolated if programs[0].kind == "control_flow" else self.cpython
        expected, actual = python.run(sources), self.kringel[always].run(sources)
        return [
            (left, right, compare(left, right, p.only_memory, p.kind == "control_flow"))
            for left, right, p in zip(expected, actual, programs, strict=True)
        ]

    def shorten(self, program, group, seconds):
        def is_still_wrong(sources):
            candidates = [dataclasses.replace(program, source=source) for source in sources]
            answers = self.answers(candidates, program.always)
            return [group_of(*answer, program.kind) == group for answer in answers]

        try:
            return shrink(program.source, is_still_wrong, seconds)
        except RecursionError:
            return program.source


def group_of(expected, actual, kind, program_kind):
    """Differences with the same text probably have the same reason."""
    if kind == "crash":
        lines = actual.error.splitlines()
        return kind, re.sub(r"\d+|<.*?>", "", " ".join(lines[:4]))[:200]
    if kind not in WRONG:
        return (kind,)
    if program_kind == "control_flow":
        if actual.error.endswith(" is not supported yet"):
            return kind, actual.last_line
        # Keep the first divergent event when reducing. Removing statements
        # can move a traceback to different lines.
        events = itertools.zip_longest(expected.output.splitlines(), actual.output.splitlines(), fillvalue="")
        for left, right in events:
            if left != right:
                return kind, "event", *(re.sub(r"\[\d+(?:, \d+)*\]", "[]", line) for line in (left, right))
    if expected.last_line == actual.last_line:
        is_same = expected.output == actual.output
        return kind, "traceback" if is_same else "output", expected.last_line.split(":")[0]
    return kind, *(re.sub(r"\d+|'.*?'", "_", result.last_line)[:80] for result in (expected, actual))


def report(groups, options, pool, comparison, quick):
    """Reduce and replay every failure, including those omitted from the console."""
    failures = [(group, *item) for group, found in groups.items() for item in found]
    if not failures:
        return
    seconds = options.shrink_seconds * min(options.jobs, len(failures)) / len(failures)

    def reduce_failure(failure):
        group, number, program, original = failure
        source = quick.shorten(program, group, seconds) if seconds > 0 else program.source
        if len(source) >= len(program.source):
            source = program.source
        # Check the result on its own with the original time limit. A quick
        # run can time out or depend on an earlier shrink candidate.
        replay = comparison.answers([dataclasses.replace(program, source=source)], program.always)[0]
        reproduced = group_of(*replay, program.kind) == group
        if not reproduced and source != program.source:
            source = program.source
            replay = comparison.answers([program], program.always)[0]
            reproduced = group_of(*replay, program.kind) == group
        expected, actual, outcome = replay if reproduced else original
        return dict(seed=options.seed, program=number, kinds=options.kinds, kind=program.kind,
                    always=program.always, source=source, reproduced=reproduced, outcome=outcome,
                    expected=dataclasses.asdict(expected), actual=dataclasses.asdict(actual))

    TARGET.mkdir(parents=True, exist_ok=True)
    examples = {}
    with tempfile.NamedTemporaryFile("w", dir=TARGET, prefix="differences-", suffix=".jsonl", delete=False) as file:
        print(f"Saving differences to {file.name}", flush=True)
        for (group, *_), case in zip(failures, pool.map(reduce_failure, failures), strict=True):
            print(json.dumps(case), file=file, flush=True)
            if group not in examples or len(case["source"]) < len(examples[group]["source"]):
                examples[group] = case
            if not case["reproduced"]:
                print(f"program {case['program']} did not reproduce, saved the original run")

    order = sorted(groups, key=lambda group: (group[0] != "crash", -len(groups[group])))
    for group in order[:MAX_GROUPS]:
        case = examples[group]
        expected, actual = Result(**case["expected"]), Result(**case["actual"])
        print(f"{'=' * 20} {len(groups[group])} times {group[0]}, seed {options.seed}, "
              f"program {case['program']} ({case['kind']})")
        print(f"{case['source']}--- CPython:\n{str(expected)[-1500:]}\n--- Kringel:\n{str(actual)[-1500:]}", flush=True)


def in_turns(kinds):
    """The kinds in the order in which the programs use them. The many errors are spread."""
    others = [kind for kind in kinds for _ in range(SHARES.get(kind, 1)) if kind != "errors"]
    errors = ["errors"] * SHARES["errors"] * ("errors" in kinds)
    return [kind for pair in itertools.zip_longest(others, errors) for kind in pair if kind]


def create(seed, numbers, kinds):
    programs, turns = [], in_turns(kinds)
    for number in numbers:
        cycle, place = divmod(number, len(turns))
        kind, source = turns[place], random.Random(f"{seed}-{number}")
        if kind == "errors":
            # These go through all methods and functions, so each one needs its own number.
            made = errors.create(source, cycle * SHARES[kind] + turns[:place].count(kind))
        else:
            made = KINDS[kind](source)
        programs.append(Program(kind, made) if isinstance(made, str) else Program(kind, *made))
    # These two kinds deliberately let errors reach the runner.
    repairable = [program for program in programs if program.kind not in ("errors", "control_flow")]
    repaired = Engine(*PYTHON, "--repair", 2).run([program.source for program in repairable])
    for program, result in zip(repairable, repaired):
        # Nothing comes back if CPython crashes. The comparison counts that.
        program.source, program.is_slow = result.output or program.source, result.error == "TimeLimit"
    return programs


def parse_arguments():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--programs", type=int, default=5000)
    parser.add_argument("--kinds", default=",".join(DEFAULT_KINDS), help="some of: %(default)s,control_flow")
    parser.add_argument("--always", action="store_true", help="collect garbage at every place")
    parser.add_argument("--seconds", type=int, default=5, help="limit for each program")
    parser.add_argument("--stop-after", type=int, default=3600, metavar="SECONDS", help="start no more programs then")
    parser.add_argument("--jobs", type=int, default=4, help="processes at the same time")
    parser.add_argument("--runner", default=RUNNER, help="the example run_many of kringel-cli")
    parser.add_argument("--runner-is-slow", action="store_true", help="it has AddressSanitizer")
    parser.add_argument("--shrink-seconds", type=int, default=20, help="for all differences together")
    parser.add_argument("--show", type=int, metavar="NUMBER", help="only print this program")
    parser.add_argument("--only", type=int, metavar="NUMBER", help="only run this program")
    options = parser.parse_args()
    options.kinds = options.kinds.split(",")
    if unknown := set(options.kinds) - set(KINDS):
        parser.error(f"unknown kinds: {', '.join(sorted(unknown))}")
    if "control_flow" in options.kinds and (sys.implementation.name != "cpython" or sys.version_info[:2] != (3, 12)):
        parser.error("control_flow needs CPython 3.12")
    if options.programs < 1:
        parser.error("--programs must be at least 1")
    return options


def main():
    options = parse_arguments()
    if options.show is not None:
        print(create(options.seed, [options.show], options.kinds)[0].source, end="")
        return 0
    warnings.simplefilter("ignore")
    start = time.monotonic()
    comparison = Comparison(options, options.seconds)
    # Without some statements, a program often does not end.
    quick = comparison if options.runner_is_slow else Comparison(options, 1)
    limit = MAX_KILOBYTES_WITH_SANITIZER if options.runner_is_slow else MAX_KILOBYTES
    threading.Thread(target=watch_memory, args=[limit], daemon=True).start()
    counts = {kind: collections.Counter() for kind in options.kinds}
    missing, errors, groups = collections.Counter(), collections.Counter(), {}
    # Give each control flow program its own pair of processes. Only the
    # shrinker batches variants of the same program for faster feedback.
    batch = 1 if "control_flow" in options.kinds else PROGRAMS_PER_PROCESS
    starts, end = range(0, options.programs, batch), options.programs
    if options.only is not None:
        starts, end, options.programs = [options.only], options.only + 1, 1
    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:

        def compare_part(first):
            if time.monotonic() - start > options.stop_after:
                return []
            numbers = range(first, min(first + batch, end))
            part = create(options.seed, numbers, options.kinds)
            always = options.always or first // PROGRAMS_PER_PROCESS % 2 == 1
            for program in part:
                program.always = always
            answers = comparison.answers(part, always)
            return zip(numbers, part, answers, strict=True)

        parts = pool.map(compare_part, starts)
        results = [item for part in parts for item in part]
        for number, program, answer in results:
            expected, actual, kind = answer
            counts[program.kind][kind] += 1
            errors[expected.last_line.split(":")[0] or "no error"] += 1
            if program.is_slow:
                print(f"program {number} ({program.kind}): can be another one on a slower machine")
            if kind in RARE:
                print(f"program {number} ({program.kind}): {kind}")
            if kind == "unsupported":
                missing[actual.last_line.removeprefix("NotImplementedError: ")] += 1
            if kind in WRONG:
                groups.setdefault(group_of(*answer, program.kind), []).append((number, program, answer))
        print(f"{time.monotonic() - start:.0f} seconds for {len(results)} programs", flush=True)
        report(groups, options, pool, comparison, quick)

    total = collections.Counter()
    for kind, count in counts.items():
        total += count
        print(f"{kind}: " + ", ".join(f"{number} {name}" for name, number in count.most_common()))
    print("ends in CPython: " + ", ".join(f"{number} {name}" for name, number in errors.most_common()))
    if missing:
        print("not supported: " + ", ".join(f"{number} {name}" for name, number in missing.most_common(20)))
    wrong = sum(total[name] for name in WRONG)
    mode = "with a collection at every place, " if options.always else ""
    print(f"seed {options.seed}: {len(results)} programs, {mode}{wrong} wrong in {len(groups)} groups, "
          f"{time.monotonic() - start:.0f} seconds")
    if len(results) != options.programs:
        print(f"time limit reached, ran {len(results)} of {options.programs} programs")
        return 1
    if any(counts.get("control_flow", {}).get(name) for name in RARE):
        print("CPython could not run every control flow program")
        return 1
    if total["equal"] + total["only memory"] < MIN_USEFUL * options.programs:
        print(f"fewer than {MIN_USEFUL:.0%} of the programs say something")
        return 1
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
