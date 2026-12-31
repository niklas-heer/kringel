"""Time several engines in turn on the same programs.

Usage: python3.12 evidence/benchmark.py [--require-idle] [--programs LIST]
                                        [--json] NAME=COMMAND ...

COMMAND receives the program's path. An engine that only runs compiled files
needs a compile command too, which is not timed:

    'kringel=./kringel-run|./kringel compile {source} {output}'

Prints the median wall time in milliseconds, including process startup, and
the peak memory in MB. --require-idle refuses to run on a busy machine.

--programs takes names separated by commas and leaves out all others. --json
prints one JSON object with unrounded numbers instead of the table. In it, null
means that the program did not compile, failed or printed something else than
CPython.
"""
import argparse
import json
import os
import shlex
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

PROGRAMS = {
    "hello": 31, "fib": 9, "loop": 9, "containers": 9, "methods": 9, "strings": 9, "churn": 9,
}
MEMORY_UNIT = 1 if sys.platform == "darwin" else 1024


def compile_program(command, source, output):
    """Return whether the program compiled. The compiler itself says why not."""
    parts = [part.format(source=source, output=output) for part in shlex.split(command)]
    return subprocess.run(parts, check=False).returncode == 0


def launch(command):
    with tempfile.TemporaryFile() as output:
        start = time.perf_counter()
        process = subprocess.Popen(command, stdout=output, stderr=subprocess.DEVNULL)
        _, status, usage = os.wait4(process.pid, 0)
        elapsed = (time.perf_counter() - start) * 1000
        process.returncode = os.waitstatus_to_exitcode(status)
        output.seek(0)
        text = output.read() if process.returncode == 0 else None
    return elapsed, usage.ru_maxrss * MEMORY_UNIT / 1_000_000, text


def program_list(text):
    names = text.split(",")
    for name in names:
        if name not in PROGRAMS:
            raise argparse.ArgumentTypeError(f"unknown program {name!r}")
    return names


def parse_arguments():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--require-idle", action="store_true")
    parser.add_argument("--programs", type=program_list, default=list(PROGRAMS))
    parser.add_argument("--json", action="store_true")
    parser.add_argument("engines", nargs="*")
    options = parser.parse_intermixed_args()
    if not options.engines:
        sys.exit(__doc__)
    options.engines = dict(item.split("=", 1) for item in options.engines)
    return options


def prepare(program, engines, folder):
    """Return the command of each engine and the output of CPython.

    The command is None if the program did not compile.
    """
    source = Path(__file__).parent / "benchmarks" / f"{program}.py"
    commands = {}
    for name, value in engines.items():
        command, _, compiler = value.partition("|")
        path = source
        if compiler:
            path = Path(folder) / f"{name}-{program}"
            if not compile_program(compiler, source, path):
                commands[name] = None
                continue
        commands[name] = [*shlex.split(command), str(path)]
    expected = subprocess.run([sys.executable, str(source)], capture_output=True, check=True).stdout
    return commands, expected


def measure(program, engines, folder):
    """Return the median time and peak memory of each engine, or None if it failed."""
    commands, expected = prepare(program, engines, folder)
    results = {name: [] for name, command in commands.items() if command}
    for _ in range(PROGRAMS[program] + 1):
        for name in results:
            results[name].append(launch(commands[name]))
    measured = dict.fromkeys(engines)
    for name in results:
        if any(text != expected for _, _, text in results[name]):
            continue
        measured[name] = {
            "milliseconds": statistics.median(elapsed for elapsed, _, _ in results[name][1:]),
            "peak_megabytes": max(peak for _, peak, _ in results[name]),
        }
    return measured


def table_cell(result):
    if result is None:
        return "failed"
    return f"{result['milliseconds']:.1f} / {result['peak_megabytes']:.1f}"


def main():
    options = parse_arguments()
    engines = options.engines
    load = os.getloadavg()[0]
    busy = options.require_idle and load > os.cpu_count() / 2
    report = {"load_average": load, "cores": os.cpu_count(), "busy": busy}
    if not options.json:
        print(f"load average {load:.1f} on {os.cpu_count()} cores")
    if busy:
        if options.json:
            print(json.dumps(report))
        sys.exit("the machine is too busy for a pass or stop measurement")
    if not options.json:
        print("program".ljust(12) + "".join(name.rjust(18) for name in engines))
    report["programs"] = {}
    with tempfile.TemporaryDirectory() as folder:
        for program in options.programs:
            measured = measure(program, engines, folder)
            report["programs"][program] = measured
            if not options.json:
                cells = "".join(table_cell(result).rjust(18) for result in measured.values())
                print(program.ljust(12) + cells, flush=True)
    if options.json:
        print(json.dumps(report))


if __name__ == "__main__":
    main()
