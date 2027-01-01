"""Run the tests of the engine under Miri, several at the same time.

Usage: python3.12 scripts/run_miri.py [--jobs NUMBER] [FILTER ...]

Miri is Rust's checker for invalid memory use. It runs all tests of a program on
one processor, which takes half an hour. So this script starts several runs at
once, each with a few tests. With filters, only tests with one of these texts in
their name run. Examples in the documentation do not run.

Without filters, the tests of the heap then run again with slabs. The engine takes
small objects from them, but they hide uses of freed objects from Miri.

Miri has a clock of its own, which counts the steps of the program. So the times of
the tests are the same on every computer, and differ from real seconds.

The exit status is 1 if a test fails, or if not every test has run.
"""
import argparse
import concurrent.futures
import os
import re
import subprocess
import sys

TOOLCHAIN = "+nightly-2026-09-06"
COMMAND = [
    "cargo", TOOLCHAIN, "miri", "test", "--locked", "--tests",
    "-p", "kringel-bytecode", "-p", "kringel-vm",
]
# Each start costs a few seconds, but one with many tests can keep the others waiting at the end.
TESTS_PER_RUN = 12
RESULT = re.compile(r"^test result: .* (\d+) passed; (\d+) failed; (\d+) ignored", re.MULTILINE)
SECONDS = re.compile(r"^test (\S+) \.\.\. \w+ <([\d.]+)s>", re.MULTILINE)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--jobs", type=int, default=min(4, os.cpu_count() or 1))
    parser.add_argument("filters", nargs="*")
    options = parser.parse_args()

    run_all(options.filters, options.jobs, dict(os.environ))
    if not options.filters:
        print("The heap with slabs:")
        flags = f"{os.environ.get('RUSTFLAGS', '')} --cfg kringel_force_slabs"
        run_all(["heap::"], options.jobs, {**os.environ, "RUSTFLAGS": flags.strip()})
    print("Miri: ok")


def run_all(filters, jobs, environment):
    listed = subprocess.run(
        [*COMMAND, "--", "--list", "--format", "terse", *filters],
        stdout=subprocess.PIPE, text=True, check=True, env=environment,
    ).stdout
    tests = [line.removesuffix(": test") for line in listed.splitlines() if line.endswith(": test")]
    if not tests:
        sys.exit("No test has such a name.")

    # Tests of one module often take equally long, so neighbors go to different runs. A name
    # that two programs have is in only one part, because the filter finds both tests.
    names = sorted(set(tests))
    count = -(-len(names) // TESTS_PER_RUN)
    parts = [names[start::count] for start in range(count)]
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        runs = list(pool.map(lambda names: run(names, environment), parts))

    texts = [text for text, _ in runs]
    for text, status in runs:
        if status != 0:
            print(text)
    seconds = [(float(time), name) for text in texts for name, time in SECONDS.findall(text)]
    for time, name in sorted(seconds, reverse=True)[:10]:
        print(f"{time:7.1f} s of Miri's clock  {name}")
    finished = sum(sum(map(int, counts)) for text in texts for counts in RESULT.findall(text))
    print(f"{finished} of {len(tests)} tests have run.")
    if finished != len(tests) or any(status != 0 for _, status in runs):
        sys.exit("Miri: FAILED")


def run(names, environment):
    process = subprocess.run(
        [*COMMAND, "--no-fail-fast", "--", "-Zunstable-options", "--report-time", "--exact", *names],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        env=environment,
    )
    return process.stdout, process.returncode


if __name__ == "__main__":
    main()
