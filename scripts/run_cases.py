"""Runs the programs of tests/cases in one CPython process.

Usage: python3.12 -I -S scripts/run_cases.py FILE...

crates/kringel-cli/tests/cases.rs starts this and compares the results with Kringel.
One process for all of them saves the time to start hundreds.

For each program, this writes one line with four numbers: the index of the file, the line
where the program starts, and the lengths of the output and of the error in bytes. The
output and the error follow. The error is `Type: message`, or empty.

A program that runs too long ends with the error `TimeLimit`. If it does not react, the
whole script ends after twice that time and shows where the program was.
"""

import faulthandler
import io
import signal
import sys
import threading
import types

SEPARATOR = "# ---"

# In seconds. crates/kringel-cli/tests/cases.rs has the same limit.
TIME_LIMIT = 30

# Windows has no such signal. There, only the end of the whole script is left.
HAS_TIMER = hasattr(signal, "setitimer")


class TimeLimit(BaseException):
    pass


def end_program(signal_number, frame):
    raise TimeLimit


def split(source):
    """Yields the first line number and the source of each program."""
    start, lines = 1, []
    for number, line in enumerate(source.split("\n"), 1):
        if line == SEPARATOR:
            yield start, "\n".join(lines)
            start, lines = number + 1, []
        else:
            lines.append(line)
    yield start, "\n".join(lines)


def describe(error):
    # The text of a SyntaxError also names the file and the line.
    try:
        message = error.msg if isinstance(error, SyntaxError) else str(error)
    except BaseException:
        # Match CPython's uncaught exception display when a user hook fails.
        message = "<exception str() failed>"
    name = type(error).__name__
    return f"{name}: {message}" if message else name


def run(source, name):
    """Runs a program and returns its output and its error."""
    module = types.ModuleType("__main__")
    sys.modules["__main__"] = module
    output = io.StringIO()
    error = ""
    sys.stdout = output
    faulthandler.dump_traceback_later(2 * TIME_LIMIT, exit=True)
    try:
        # A program can catch the first one, so the signal comes again.
        if HAS_TIMER:
            signal.setitimer(signal.ITIMER_REAL, TIME_LIMIT, 1)
        try:
            exec(compile(source, name, "exec", dont_inherit=True), module.__dict__)
        finally:
            if HAS_TIMER:
                signal.setitimer(signal.ITIMER_REAL, 0)
    except BaseException as caught:
        error = describe(caught)
    finally:
        sys.stdout = sys.__stdout__
        faulthandler.cancel_dump_traceback_later()
    return output.getvalue(), error


def main(names):
    if HAS_TIMER:
        signal.signal(signal.SIGALRM, end_program)
    frames = 0
    frame = sys._getframe()
    while frame:
        frames += 1
        frame = frame.f_back
    # The programs have as many frames as if each was started on its own. `run` is one
    # more frame.
    sys.setrecursionlimit(sys.getrecursionlimit() + frames + 1)
    for index, name in enumerate(names):
        with open(name, encoding="utf-8", newline="\n") as file:
            source = file.read()
        for line, program in split(source):
            results = [text.encode("utf-8", "backslashreplace") for text in run(program, name)]
            lengths = " ".join(str(len(result)) for result in results)
            sys.stdout.buffer.write(f"{index} {line} {lengths}\n".encode())
            for result in results:
                sys.stdout.buffer.write(result)
            # If the next program ends the process, the reader can see which one it was.
            sys.stdout.buffer.flush()


if __name__ == "__main__":
    if HAS_TIMER:
        main(sys.argv[1:])
    else:
        # The main thread has so little stack on Windows that deep calls end CPython.
        threading.stack_size(64 << 20)
        thread = threading.Thread(target=main, args=(sys.argv[1:],))
        thread.start()
        thread.join()
