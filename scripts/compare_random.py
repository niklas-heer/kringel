"""Run random programs in Kringel and CPython and compare the results.

Usage: python3.12 scripts/compare_random.py [--seed NUMBER] [--programs NUMBER]
                                            [--limit SECONDS] [--engine COMMAND]

The same seed always creates the same programs. The programs use loops,
conditions, functions, unset names and expressions over several lines. Output,
exception, message, traceback lines and exit code must be equal.

The engine must print the same as CPython up to a NotImplementedError. Such a
program counts as unsupported.

A program that takes longer than the limit in both engines or only in CPython is
listed, but is no error. The usual reason is a number that is squared in a loop.
If only Kringel is too slow, that is an error.

The exit status is 1 if a program differs, or if fewer than 90% of all programs
are equal, because the comparison would then say little.
"""
import argparse
import contextlib
import io
import random
import shlex
import signal
import subprocess
import sys
import tempfile
import time
import traceback
import warnings
from pathlib import Path

ENGINE = "target/release/kringel run"
FILE_NAME = "random_program.py"
MIN_EQUAL = 0.9
LOCALS = ["a", "b", "c", "d"]
GLOBALS = ["g", "h", "u"]
# A loop ends when tick() returns 0, and after 100 calls it always does.
START = """\
g = 1
t = 0
def tick():
 global t
 t += 1
 return t % 5 if t < 100 else 0
def p(x, y):
 print('p', x)
 return y"""


class Generator:
    def __init__(self, seed):
        self.random = random.Random(seed)

    def chance(self, probability):
        return self.random.random() < probability

    def name(self, in_function):
        return self.random.choice(LOCALS if in_function and self.chance(0.8) else GLOBALS)

    def value(self, in_function):
        constants = ["True", "False", "0", "0", "1", "2", "7"]
        if self.chance(0.1):
            constants += ["None", "''", "'s'"]
        constant = self.random.choice(constants)
        number = str(self.random.randint(-3, 6))
        name = self.name(in_function)
        return self.random.choice([name, name, name, number, constant])

    def expression(self, depth, in_function):
        if depth <= 0 or self.chance(0.2):
            return self.value(in_function)

        def part():
            return self.expression(depth - 1, in_function)

        space = self.random.choice([" ", " ", " ", "\n  "])
        kind = self.random.randrange(11)
        if kind < 3:
            operator = self.random.choice(["+", "-", "*", "//", "%"])
            return f"({part()}{space}{operator} {part()})"
        if kind < 5:
            operator = self.random.choice(["==", "!=", "<", "<=", ">", ">="])
            return f"({part()} {operator}{space}{part()})"
        if kind < 7:
            operator = self.random.choice([" and ", " or "])
            return "(" + operator.join(part() for _ in range(self.random.randint(2, 3))) + ")"
        if kind == 7:
            return f"({part()}{space}if {part()} else {part()})"
        if kind == 8:
            return f"(not {part()})"
        if kind == 9:
            return f"(-{part()})"
        return f"p({part()},{space}{part()})"

    def block(self, depth, in_function, in_loop, indent):
        lines = []
        for _ in range(self.random.randint(1, 4)):
            lines += self.statement(depth, in_function, in_loop, " " * indent)
        return lines

    def statement(self, depth, in_function, in_loop, indent):
        def expression(depth):
            return self.expression(depth, in_function)

        def block(in_loop):
            return self.block(depth - 1, in_function, in_loop, len(indent) + 1)

        def optional_else():
            return [f"{indent}else:", *block(in_loop)] if self.chance(0.5) else []

        kind = self.random.randrange(14)
        if kind < 6:
            name = self.name(in_function)
            operator = self.random.choice(["=", "=", "=", "=", "+=", "-=", "*="])
            lines = [f"{indent}{name} {operator} {expression(2)}"]
            # A wrong value that no one sees would not be noticed.
            return lines + [f"{indent}print('{name}', {name})"] if self.chance(0.7) else lines
        if kind == 6:
            return [f"{indent}print({expression(2)}, {expression(1)})"]
        if kind == 7:
            return [f"{indent}{expression(2)}"]
        if kind < 10 and depth > 0:
            lines = [f"{indent}if {expression(2)}:", *block(in_loop)]
            if self.chance(0.3):
                lines += [f"{indent}elif {expression(1)}:", *block(in_loop)]
            return lines + optional_else()
        if kind == 10 and depth > 0:
            tests = [f"tick() and {expression(1)}", f"{expression(1)} and tick()"]
            lines = [f"{indent}while {self.random.choice(tests)}:", *block(True)]
            return lines + optional_else()
        if kind == 11 and depth > 0:
            leave = "return" if in_function and self.chance(0.3) else "break"
            lines = [
                f"{indent}while {self.random.choice(['True', '1'])}:",
                f"{indent} if not tick(): {leave}",
            ]
            if self.chance(0.8):
                lines += block(True)
            return lines + optional_else()
        if kind == 12 and in_loop:
            return [indent + self.random.choice(["break", "continue"])]
        if kind == 13 and in_function:
            return [indent + self.random.choice(["return", f"return {expression(2)}"])]
        return [f"{indent}pass"]

    def program(self):
        lines = [START]
        lines += [f"{name} = {self.random.randint(0, 3)}" for name in "hu" if self.chance(0.97)]
        for index in range(self.random.randint(1, 2)):
            parameters = LOCALS[: self.random.randint(0, 2)]
            lines.append(f"def f{index}({', '.join(parameters)}):")
            if names := self.random.sample(GLOBALS, self.random.randint(0, 2)):
                lines.append(f" global {', '.join(names)}")
            for name in LOCALS[len(parameters) :]:
                if self.chance(0.9):
                    lines.append(f" {name} = {self.random.randint(-2, 5)}")
            lines += self.block(3, True, False, 1)
            arguments = ", ".join(self.expression(1, False) for _ in parameters)
            lines.append(f"print(f{index}({arguments}))")
        lines += self.block(2, False, False, 0)
        return "\n".join(lines) + "\n"


def run_kringel(engine, folder, limit):
    """Return output, error output and exit code, or None after the time limit."""
    try:
        result = subprocess.run(
            [*engine, FILE_NAME], cwd=folder, capture_output=True, text=True, timeout=limit
        )
    except subprocess.TimeoutExpired:
        return None
    return result.stdout, result.stderr, result.returncode


def run_cpython(source, limit):
    """Return output, error output and exit code, or None after the time limit."""
    signal.setitimer(signal.ITIMER_REAL, limit)
    try:
        return execute(source)
    except TimeoutError:
        return None
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)


def execute(source):
    output = io.StringIO()
    error_output = ""
    exit_code = 0
    try:
        code = compile(source, FILE_NAME, "exec")
        with contextlib.redirect_stdout(output):
            exec(code, {"__name__": "__main__"})
    except TimeoutError:
        raise
    except Exception as error:
        # The first entry is this function.
        frames = error.__traceback__.tb_next
        error_output = "".join(traceback.format_exception(type(error), error, frames))
        exit_code = 1
    return output.getvalue(), error_output, exit_code


def describe(result):
    output, error_output, exit_code = result
    return f"{output}{error_output}exit code: {exit_code}"


def is_slow_in_cpython(folder, limit):
    try:
        subprocess.run([sys.executable, FILE_NAME], cwd=folder, capture_output=True, timeout=limit)
    except subprocess.TimeoutExpired:
        return True
    return False


def stop(*_):
    raise TimeoutError


def parse_arguments():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--programs", type=int, default=1000)
    parser.add_argument("--limit", type=float, default=2, help="seconds for each program")
    parser.add_argument("--engine", default=ENGINE, help="command that gets the file name")
    options = parser.parse_args()
    if options.programs < 1:
        parser.error("--programs must be at least 1")
    return options


def main():
    options = parse_arguments()
    engine = shlex.split(options.engine)
    engine[0] = str(Path(engine[0]).resolve())
    generator = Generator(options.seed)
    warnings.simplefilter("ignore", SyntaxWarning)
    signal.signal(signal.SIGALRM, stop)
    start = time.monotonic()
    equal = unsupported = slow = slow_in_cpython = failed = 0
    with tempfile.TemporaryDirectory() as folder:
        for index in range(options.programs):
            source = generator.program()
            Path(folder, FILE_NAME).write_text(source)
            actual = run_kringel(engine, folder, options.limit)
            if actual is None:
                if is_slow_in_cpython(folder, options.limit):
                    slow += 1
                    print(f"program {index} is too slow in both engines")
                    continue
                failed += 1
                print(f"program {index} is too slow only in Kringel\n{source}")
                continue
            expected = run_cpython(source, options.limit)
            if expected is None:
                slow_in_cpython += 1
                print(f"program {index} is too slow only in CPython")
                continue
            output, error_output, exit_code = expected
            if "\nNotImplementedError: " in actual[1]:
                if output.startswith(actual[0]) and actual[2] == 1:
                    unsupported += 1
                    continue
            else:
                # Kringel's program format does not tell `x += y` from `x + y`.
                for operator in "+-*":
                    error_output = error_output.replace(f" for {operator}=: ", f" for {operator}: ")
            if actual == (output, error_output, exit_code):
                equal += 1
                continue
            failed += 1
            print(
                f"program {index} differs\n{source}\n"
                f"CPython:\n{describe(expected)}\nKringel:\n{describe(actual)}"
            )
    print(
        f"seed {options.seed}: {equal} equal, {failed} different, {unsupported} unsupported, "
        f"{slow} too slow in both, {slow_in_cpython} too slow in CPython, "
        f"{time.monotonic() - start:.1f} seconds"
    )
    if equal < MIN_EQUAL * options.programs:
        print(f"fewer than {MIN_EQUAL:.0%} of the programs are equal")
        return 1
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
