"""Creates random programs for scripts/compare_random.py.

Each module makes programs of one kind. A program is right if Kringel does the same as CPython.
A program that is `only_memory` can differ, because CPython itself has no clear rule there. For
these, only crashes, uses of freed memory and endless programs count.
"""
import dataclasses


@dataclasses.dataclass
class Program:
    kind: str
    source: str
    only_memory: bool = False
    # Collect garbage at every possible place.
    always: bool = False
    # CPython reached the time limit while this was created.
    is_slow: bool = False
