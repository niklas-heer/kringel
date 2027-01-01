"""Runs many programs in one CPython process, for scripts/compare_random.py.

Usage: python3.12 -P -s -S -W ignore cpython.py [--repair] SECONDS

Standard input holds the programs, each after a line with its length in bytes. For each one,
standard output gets a line with the lengths of the output and of the error, and then both
texts. crates/kringel-cli/examples/run_many.rs does the same with Kringel.

With `--repair`, the output is the program without most of the statements that fail. Kinds
that catch their own errors or deliberately end with one skip repair. The error is
`TimeLimit` if the program needs too long. Then it can be another one on a slower machine.
"""
import ast
import faulthandler
import gc
import io
import re
import signal
import sys
import traceback
import zlib

FILE_NAME = "random_program.py"
# In percent, for each error of a program.
KEPT_ERRORS = 5


class TimeLimit(BaseException):
    pass


def end_program(signal_number, frame):
    raise TimeLimit


def run(source, seconds):
    output = io.StringIO()
    previous = sys.stdout
    sys.stdout = output
    error = ""
    # A single long operation does not react to the signal. This ends the process.
    faulthandler.dump_traceback_later(3 * seconds, exit=True)
    try:
        # A program could lose the first one, so the signal comes again.
        signal.setitimer(signal.ITIMER_REAL, seconds, 1)
        try:
            exec(compile(source, FILE_NAME, "exec", dont_inherit=True), {"__name__": "__main__"})
        finally:
            signal.setitimer(signal.ITIMER_REAL, 0)
    except TimeLimit:
        error = "TimeLimit"
    except SyntaxError as raised:
        error = f"SyntaxError: {raised.msg}"
    except BaseException as raised:
        # The first entry is this function. Kringel has no suggestions yet.
        frames = traceback.TracebackException(type(raised), raised, raised.__traceback__.tb_next)
        text = "".join(frames.format()).rstrip("\n")
        error = text.partition(". Did you mean: ")[0]
    finally:
        sys.stdout = previous
        faulthandler.cancel_dump_traceback_later()
    return output.getvalue(), error


def repair(source, seconds):
    """Removes statements that fail, but sometimes keeps the program as it is."""
    for _ in range(60):
        # The text decides, so that the same seed always gives the same program.
        if zlib.crc32(source.encode()) % 100 < KEPT_ERRORS:
            break
        error = run(source, seconds)[1]
        if error == "TimeLimit":
            return source, error
        found = re.search(r'File "random_program.py", line (\d+), in <module>', error)
        if not found:
            break
        line = int(found[1])
        lines = source.split("\n")
        for statement in ast.parse(source).body:
            if statement.lineno <= line <= statement.end_lineno:
                del lines[statement.lineno - 1:statement.end_lineno]
        source = "\n".join(lines)
    return source, ""


def main():
    *options, seconds = sys.argv[1:]
    seconds = float(seconds)
    work = repair if options else run
    signal.signal(signal.SIGALRM, end_program)
    # The programs have as many frames as if each was started on its own.
    sys.setrecursionlimit(sys.getrecursionlimit() + 2)
    source, results = sys.stdin.buffer, sys.stdout.buffer
    # A reduced program may have lost its explicit close. Cleanup during
    # collection or shutdown must never write into the protocol stream.
    sys.stdout = sys.stderr
    while length := source.readline():
        texts = work(source.read(int(length)).decode(), seconds)
        output, error = (text.encode("utf-8", "backslashreplace") for text in texts)
        results.write(b"%d %d\n%s%s" % (len(output), len(error), output, error))
        results.flush()
        # The next program must not call `__del__` of this one.
        gc.collect()


if __name__ == "__main__":
    main()
