"""Time several engines in turn on the same programs.

Usage: python3.12 evidence/benchmark.py [--require-idle] NAME=COMMAND ...

COMMAND receives the program's path. An engine that only runs compiled files
needs a compile command too, which is not timed:

    'kringel=./kringel-run|./kringel compile {source} {output}'

Prints the median wall time in milliseconds, including process startup, and
the peak memory in MB. --require-idle refuses to run on a busy machine.
"""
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
    parts = [part.format(source=source, output=output) for part in shlex.split(command)]
    subprocess.run(parts, check=True)
    return output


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


def main():
    arguments = sys.argv[1:]
    require_idle = "--require-idle" in arguments
    engines = dict(item.split("=", 1) for item in arguments if item != "--require-idle")
    if not engines:
        sys.exit(__doc__)
    load = os.getloadavg()[0]
    print(f"load average {load:.1f} on {os.cpu_count()} cores")
    if require_idle and load > os.cpu_count() / 2:
        sys.exit("the machine is too busy for a pass or stop measurement")
    print("program".ljust(12) + "".join(name.rjust(18) for name in engines))
    with tempfile.TemporaryDirectory() as folder:
        for program, rounds in PROGRAMS.items():
            source = Path(__file__).parent / "benchmarks" / f"{program}.py"
            commands = {}
            for name, value in engines.items():
                command, _, compiler = value.partition("|")
                path = source
                if compiler:
                    path = compile_program(compiler, source, Path(folder) / f"{name}-{program}")
                commands[name] = [*shlex.split(command), str(path)]
            expected = subprocess.run(
                [sys.executable, str(source)], capture_output=True, check=True
            ).stdout
            results = {name: [] for name in engines}
            for _ in range(rounds + 1):
                for name, command in commands.items():
                    results[name].append(launch(command))
            cells = []
            for name in engines:
                if any(text != expected for _, _, text in results[name]):
                    cells.append("failed")
                    continue
                median = statistics.median(elapsed for elapsed, _, _ in results[name][1:])
                memory = max(peak for _, peak, _ in results[name])
                cells.append(f"{median:.1f} / {memory:.1f}")
            print(program.ljust(12) + "".join(cell.rjust(18) for cell in cells), flush=True)


main()
