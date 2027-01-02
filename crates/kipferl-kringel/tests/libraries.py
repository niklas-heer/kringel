"""Run this file with CPython 3.12 and with the experimental host."""
from bisect import bisect_left, bisect_right, insort_left
from contextlib import contextmanager, closing, suppress
from heapq import heapify, heappop, heappushpop, nlargest
import csv
import io
import json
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

data = {"z": [True, None, -1.25e-3], "a": "café 🍩\n\x00"}
encoded = json.dumps(data, sort_keys=True)
assert encoded.startswith('{"a": "caf\\u00e9 \\ud83c\\udf69\\n\\u0000"')
assert json.loads(encoded) == data
assert json.loads(json.dumps(data, ensure_ascii=False)) == data
assert json.loads('{"a":1,"a":2}') == {"a": 2}
for broken in ["", "01", "1e", "-.5", "[1,]", "false true", '{"a" 1}', '"\\x01"', '"\\u123g"', '"\t"']:
    expect(json.JSONDecodeError, json.loads, broken)
try:
    json.loads("[\n  !]")
except json.JSONDecodeError as error:
    assert (error.lineno, error.colno, error.pos) == (2, 3, 4)
else:
    raise AssertionError("invalid input accepted")
circular = []
circular.append(circular)
expect(ValueError, json.dumps, circular)


output = io.StringIO()
writer = csv.DictWriter(output, ["id", "name"])
writer.writeheader()
writer.writerow({"id": 1, "name": 'a,"quoted"\nlabel'})
expect(ValueError, writer.writerow, {"extra": "no"})
output.seek(0)
assert list(csv.DictReader(output)) == [{"id": "1", "name": 'a,"quoted"\nlabel'}]
assert list(csv.reader(['"a";""', "", ";"], delimiter=";")) == [["a", ""], [], ["", ""]]
expect(csv.Error, list, csv.reader(['"unfinished'], strict=True))
assert list(csv.DictReader(["a,b", "1", "2,3,4"])) == [
    {"a": "1", "b": None}, {"a": "2", "b": "3", None: ["4"]},
]
with io.BytesIO(b"abc") as buffer:
    buffer.seek(1)
    buffer.write(b"Z")
    buffer.seek(5)
    buffer.write(b"!")
    assert buffer.getvalue() == b"aZc\0\0!"
expect(ValueError, buffer.tell)

print("library checks passed")
