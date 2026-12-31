"""Run the tests of the engine under Miri, several at the same time.

Usage: python3.12 scripts/run_miri.py [--jobs NUMBER] [FILTER ...]

Miri is Rust's checker for invalid memory use. It runs all tests of a program on
one processor, which takes half an hour. So this script gives each of several
runs a part of the tests. With filters, only tests with one of these texts in
their name run.

The exit status is 1 if a test fails, or if not every test has run.
"""
import argparse
import os
import re
import subprocess
import sys
import tempfile

TOOLCHAIN = "+nightly-2026-09-06"
COMMAND = [
    "cargo", TOOLCHAIN, "miri", "test", "--locked", "-p", "kringel-bytecode", "-p", "kringel-vm",
]
RESULT = re.compile(r"^test result: .* (\d+) passed; (\d+) failed; (\d+) ignored", re.MULTILINE)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--jobs", type=int, default=min(4, os.cpu_count() or 1))
    parser.add_argument("filters", nargs="*")
    options = parser.parse_args()

    listed = subprocess.run(
        [*COMMAND, "--", "--list", "--format", "terse", *options.filters],
        stdout=subprocess.PIPE, text=True, check=True,
    ).stdout
    tests = [line.removesuffix(": test") for line in listed.splitlines() if line.endswith(": test")]
    if not tests:
        sys.exit("No test has such a name.")

    # Tests of one module often take equally long, so neighbors go to different runs. A name
    # that two programs have is in only one part, because the filter finds both tests.
    names = sorted(set(tests))
    parts = [names[start::options.jobs] for start in range(options.jobs)]
    runs = []
    for part in filter(None, parts):
        output = tempfile.TemporaryFile("w+")
        runs.append((output, subprocess.Popen(
            [*COMMAND, "--no-fail-fast", "--", "--exact", *part],
            stdout=output, stderr=subprocess.STDOUT,
        )))

    failed = False
    finished = 0
    for output, process in runs:
        failed |= process.wait() != 0
        output.seek(0)
        text = output.read()
        finished += sum(sum(map(int, counts)) for counts in RESULT.findall(text))
        if process.returncode != 0:
            print(text)
    print(f"{finished} of {len(tests)} tests have run, in {len(runs)} parts.")
    if failed or finished != len(tests):
        sys.exit("Miri: FAILED")
    print("Miri: ok")


if __name__ == "__main__":
    main()
