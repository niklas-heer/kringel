"""Run each stored file with and without the Python compiler.

Build kringel-cli and kringel-runner in separate Cargo invocations first.
Pass the two binary paths in that order. With --embed, also build and run
the public Rust example in both configurations from the workspace root.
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


def check_embedding(compiler, folder):
    stored = folder / "greet.kringel"
    # Give both compilers the same filename for the traceback.
    subprocess.run(
        [compiler, "compile", "greet.py", stored],
        cwd="crates/kringel/examples/embed", check=True, timeout=30,
    )
    expected = """(1, "A: ADA")
(2, "empty")
(3, "A: ADA")
(1, "B: ADA")
Traceback (most recent call last):
  File "greet.py", line 13, in fail
LookupError: missing
(4, "A: ADA")
"""
    cargo = ["cargo", "run", "--locked", "--quiet", "-p", "kringel", "--example", "embed"]
    for mode in [["--features", "compiler"], ["--no-default-features", "--", stored]]:
        output = subprocess.check_output(cargo + mode, text=True, timeout=300)
        if output != expected:
            raise SystemExit(f"unexpected embedding output with {mode}: {output!r}")
    print("embedding example passed in both modes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("runner", type=Path)
    parser.add_argument("--embed", action="store_true")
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
        if options.embed:
            check_embedding(options.compiler.resolve(), folder.resolve())


if __name__ == "__main__":
    main()
