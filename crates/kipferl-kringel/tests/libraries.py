"""Run this file with CPython 3.12 and with the experimental host."""
from bisect import bisect_left, bisect_right, insort_left
from contextlib import contextmanager, closing, suppress
from heapq import heapify, heappop, heappushpop, nlargest
from itertools import chain, count, islice, cycle, repeat


def expect(error, function, *args):
    try:
        function(*args)
    except error:
        return
    raise AssertionError(error)


expect(ValueError, islice, [1], 0.5)
expect(TypeError, repeat, 1, None)
rows = [(2, "a"), (2, "b"), (3, "c")]
project = lambda row: row[0]
assert bisect_left(rows, 2, key=project) == 0
assert bisect_right(rows, 2, key=project) == 2
insort_left(rows, (2, "first"), key=project)
assert rows[0] == (2, "first")
expect(ValueError, bisect_left, [], 0, -1)

heap = [7, 2, 1, 3, 5]
heapify(heap)
assert heappushpop(heap, 0) == 0
assert [heappop(heap) for _ in range(5)] == [1, 2, 3, 5, 7]
expect(IndexError, heappop, heap)
assert nlargest(2, rows, key=project) == [(3, "c"), (2, "first")]

items = count()
assert list(islice(items, 2, 8, 3)) == [2, 5]
assert next(items) == 8
assert list(islice(items, 4, 2)) == []
assert next(items) == 13
expect(ValueError, islice, [], 0, 5, 0)
assert list(chain.from_iterable([[1], [], repeat(2, 2)])) == [1, 2, 2]
assert list(islice(cycle("abc"), 5)) == list("abcab")

events = []


@contextmanager
def scope():
    try:
        yield 42
    except KeyError:
        events.append("caught")
    finally:
        events.append("closed")


with scope() as value:
    assert value == 42
    raise KeyError("inside")
with suppress(ValueError):
    with scope():
        raise ValueError("outside")
assert events == ["caught", "closed", "closed"]


class Resource:
    def close(self):
        events.append("released")


with suppress(RuntimeError):
    with closing(Resource()):
        raise RuntimeError("release me")
assert events[-1] == "released"
print("library checks passed")
