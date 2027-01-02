"""Run each stored file with and without the Python compiler.

Build kringel-cli and kringel-runner in separate Cargo invocations first.
Pass the two binary paths in that order.
"""

import argparse
import subprocess
import tempfile
from pathlib import Path


def run(*arguments):
    return subprocess.run(arguments, text=True, capture_output=True, timeout=30, check=False)


def check(compiler, runner, folder, name, source, expected, needs_compiler):
    path = folder / f"{name}.py"
    stored = folder / f"{name}.kringel"
    path.write_text(source)
    result = run(compiler, "compile", path, stored)
    if result.returncode:
        raise SystemExit(result.stderr)
    enabled = run(compiler, "run", stored)
    if (enabled.returncode, enabled.stdout, enabled.stderr) != (0, expected, ""):
        raise SystemExit(f"{name} with compiler failed: {enabled}")
    standalone = run(runner, stored)
    if needs_compiler:
        if (
            standalone.returncode != 1
            or standalone.stdout
            or "RuntimeError: enable the 'compiler' feature" not in standalone.stderr
        ):
            raise SystemExit(f"{name} without compiler failed: {standalone}")
    elif (standalone.returncode, standalone.stdout, standalone.stderr) != (0, expected, ""):
        raise SystemExit(f"{name} without compiler failed: {standalone}")
    print(f"{name} passed in both modes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("runner", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as temporary:
        folder = Path(temporary)
        for case in [
            ("eval", "print(eval('6 * 7'))", "42\n", True),
            ("exec", "exec('n = 42')\nprint(n)", "42\n", True),
            ("compile", "print(compile('42', 'answer.py', 'eval').co_filename)", "answer.py\n", True),
            ("shadow", "eval = exec = compile = 14\nprint(eval + exec + compile)", "42\n", False),
        ]:
            check(options.compiler.resolve(), options.runner.resolve(), folder, *case)


if __name__ == "__main__":
    main()
