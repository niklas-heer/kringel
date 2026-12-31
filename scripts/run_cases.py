"""Runs the programs of tests/cases in one CPython process.

Usage: python3.12 -I -S scripts/run_cases.py FILE...

crates/kringel-cli/tests/cases.rs starts this and compares the results with Kringel.
One process for all of them saves the time to start hundreds.

For each program, this writes one line with four numbers: the index of the file, the line
where the program starts, and the lengths of the output and of the error in bytes. The
output and the error follow. The error is `Type: message`, or empty.
"""

import io
import sys
import types

SEPARATOR = "# ---"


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
    message = error.msg if isinstance(error, SyntaxError) else str(error)
    name = type(error).__name__
    return f"{name}: {message}" if message else name


def run(source, name):
    """Runs a program and returns its output and its error."""
    module = types.ModuleType("__main__")
    sys.modules["__main__"] = module
    output = io.StringIO()
    error = ""
    sys.stdout = output
    try:
        exec(compile(source, name, "exec", dont_inherit=True), module.__dict__)
    except BaseException as caught:
        error = describe(caught)
    finally:
        sys.stdout = sys.__stdout__
    return output.getvalue(), error


def main(names):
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


if __name__ == "__main__":
    main(sys.argv[1:])
