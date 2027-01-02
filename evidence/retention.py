"""Measure memory after repeated execution and collection on Linux.

Run from the root after building kringel-cli and the runner's retention
example in release mode, in separate Cargo invocations.
"""

import os
from pathlib import Path
import subprocess
import tempfile


PROGRAMS = {
    "small": "x = 1",
    "function": "def f(x): return x + 1",
    "classes": "for i in range(500):\n    class C: pass\ndel C",
    "names": "for i in range(10000):\n    hasattr(1, 'missing_' + str(i))",
    "stack": "def many(*args): pass\nmany(*range(100000))",
    "collection": "items = [str(i) for i in range(100000)]\ndel items",
}


def main():
    release = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "release"
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        for name, program in PROGRAMS.items():
            source = root / (name + ".py")
            source.write_text(program + "\n", encoding="utf-8")
            subprocess.run([release / "kringel", "compile", source, root / name], check=True)
        for mode, name in [
            ("same", "function"),
            ("distinct", "function"),
            ("handles", "function"),
            ("burst", "classes"),
            ("burst", "names"),
            ("burst", "stack"),
            ("burst", "collection"),
        ]:
            print(mode, name, flush=True)
            subprocess.run(
                [release / "examples/retention", mode, root / name, root / "small"],
                check=True,
            )


if __name__ == "__main__":
    main()
