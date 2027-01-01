def subject():
    print("called")
    return [1, 2]

def choose():
    match subject():
        case [a, b] if a > b:
            return None
        case [1, c] as whole:
            return lambda: (a, b, c, whole)

print(choose()())
# ---
# A failed pattern leaves no captures. A false guard keeps its captures and
# can even rebind the local from which the subject was loaded.
def f(value):
    old = "old"
    match value:
        case [old, 0]:
            print("unexpected")
        case [first, second] if (value := None):
            print("unexpected")
        case [2, _]:
            print(old, first, second, value)
f([2, 4])
# ---
def classify(x):
    match x:
        case None: return "none"
        case True: return "true"
        case False: return "false"
        case 0 | 1: return "number"
        case -2.5: return "negative"
        case b"hi": return "bytes"
        case _: return "other"
for x in [None, False, True, 0, 1, -2.5, b"hi", "hi"]:
    print(classify(x))
# ---
class Truth:
    def __bool__(self):
        print("truth")
        return True
class Subject:
    def __eq__(self, value):
        print("equal", value)
        return Truth()
class Keys:
    value = 42
match Subject():
    case True | None: print("unexpected")
    case Keys.value: print("dotted")
match Subject():
    case 1: print("literal")
# ---
for value in [[1, 2, 0], [3, 4, 1], {"v": [5, 6]}]:
    match value:
        case ([a, b, 0] | [b, a, 1] | {"v": [b, a]}) as original:
            print(a, b, original is value)
# ---
def guard():
    raise ValueError("guard")
try:
    match [42]:
        case [n] if guard(): pass
        case _: print("unexpected")
except ValueError as e:
    print(n, e)
# ---
class A:
    match (3, 4):
        case (__x, y): pass
    def read(self):
        return self.__x, self.y
print(A().read())

def outer():
    x = 1
    def change():
        nonlocal x
        global y
        match [2, 3]:
            case [x, y]: pass
    change()
    print(x, y)
outer()
# ---
class Items(list):
    def __len__(self):
        print("len")
        return super().__len__()
    def __iter__(self):
        print("iter")
        return super().__iter__()
    def __getitem__(self, i):
        print("index", i)
        return super().__getitem__(i)
class More(Items): pass
len = None
x = More([10, 20])
match x:
    case [a, _]: print(a)
match x:
    case [a, *_]: print(a)
match x:
    case [_, _]: print("two")
match x:
    case [*_]: print("any")
match x:
    case [_, *_, _]: print("at least two")
match x:
    case [*_, a, b]: print(a, b)
match x:
    case [a, *middle, b]: print(a, middle, b)
match More([1, 2, 3, 4]):
    case [9, *_, end]: print("unexpected")
    case [a, *middle, b]: print(a, middle, b)
# ---
class Pairs(tuple): pass
for x in ([1, 2], Pairs([3, 4]), range(2), "hi", b"hi", iter([1, 2]), {1: 2}, []):
    match x:
        case [a, b]: print("pair", a, b)
        case []: print("empty")
        case _: print("other")
# ---
class Data(dict):
    def __missing__(self, key):
        raise AssertionError("unexpected")
    def get(self, key, default):
        print("get", key, type(default) is object)
        return super().get(key, default)
class Keys:
    @property
    def first(self):
        print("first")
        return "a"
    @property
    def second(self):
        print("second")
        return "b"
keys = Keys()
data = Data(a=None, b=2, c=3)
match data:
    case {"missing": _}: print("unexpected")
    case {keys.first: None, keys.second: v, **rest}:
        print(v, type(rest) is dict, rest)
        rest.clear()
        print(data)
match data:
    case {**all_items}: print(all_items is data, all_items == data)
# ---
class A:
    def method(self):
        return 42
match A.__dict__:
    case {"method": f}: print(f(A()))
    case _: print("missing")
# ---
class Keys:
    first = 1
    second = True
for data in [{1: 2}, {1: 2, 3: 4}, {8: 9, 10: 11}]:
    try:
        match data:
            case {Keys.first: a, Keys.second: b}: print("unexpected")
            case _: print("miss")
    except ValueError as e:
        print(e)
# ---
class Point:
    __match_args__ = ("x", "y")
    def __init__(self, x, y):
        self.x, self.y = x, y
    @property
    def total(self):
        print("total")
        return self.x + self.y
class Sub(Point): pass
match Sub(2, 3):
    case Point(0, _, total=_): print("unexpected")
    case Point(x, 3, total=s) as p: print(x, s, p.y)
try:
    match Point(1, 2):
        case Point(_, x=_): pass
except TypeError as e: print(e)
# ---
class A:
    @property
    def missing(self): raise AttributeError("missing")
    @property
    def broken(self): raise ValueError("broken")
try:
    match A():
        case A(missing=_): print("unexpected")
        case A(broken=_): print("unexpected")
except ValueError as e: print(e)
# ---
class C:
    x = 42
for args in [[], (3,), ("x", "x"), ("x",), ()]:
    C.__match_args__ = args
    try:
        match C():
            case C(_, _): print("unexpected")
    except TypeError as e: print(e)
C.__match_args__ = (3,)
try:
    match C():
        case C(_): pass
except TypeError as e: print(e)
match C():
    case C(x=x): print(x)
# ---
class Number(int): pass
for x in [True, 1, Number(2), "hi", b"abc", 3.5, [], (), {}, set(), frozenset()]:
    match x:
        case bool(y) | Number(y) | int(y) | str(y) | bytes(y) | float(y) | list(y) | tuple(y) | dict(y) | set(y) | frozenset(y):
            print(type(y).__name__, x is y)
        case _: print("miss")
try:
    match 3:
        case int(_, _): pass
except TypeError as e: print(e)
# ---
class Meta(type):
    def __instancecheck__(cls, obj):
        print("instance")
        return True
class C(metaclass=Meta): pass
class A:
    @property
    def __class__(self): return list
match A():
    case [*_]: print("unexpected")
    case list(x): print(type(x).__name__)
match 1:
    case C(): print("yes")
Invalid = (int,)
try:
    match 1:
        case Invalid(): pass
except TypeError as e: print(e)
# ---
# Match all the keys before testing any of their values. Keep their old
# values for the remainder if a nested comparison changes a dotted key.
class Keys:
    first = "a"
    second = "b"
class Change:
    def __eq__(self, value):
        print("compare", value)
        Keys.first = "c"
        return True
class Data(dict):
    def get(self, key, default):
        print("get", key)
        return super().get(key, default)
data = Data(a=Change(), b=2, c=3)
match data:
    case {Keys.first: 1, Keys.second: 2, **rest}:
        print(rest)
# ---
def f(x):
    try:
        match x:
            case [n, 1] if n > 0: return n
            case [_, 0]: return n
            case _: return "no"
    except UnboundLocalError:
        return "unbound"
    finally:
        print("done")
for x in [[1, 0], [1, 1], [-1, 1], [], None]:
    print(f(x))
# ---
class Item:
    __match_args__ = ("value",)
    @property
    def value(self): return [2, 4]
class A:
    __match_args__ = ("missing", 42)
match Item():
    case Item([2, *tail] as pair) if tail:
        print(pair, tail)
match A():
    case A(_, _): print("unexpected")
    case _: print("miss before invalid second name")
# ---
class Child(list):
    __match_args__ = ("value",)
    value = 7
match Child([1]):
    case Child(x): print(x)
# ---
class Meta(type):
    @property
    def __match_args__(cls):
        raise KeyError("metadata")
class C(metaclass=Meta):
    x = 1
try:
    match C():
        case C(_): print("unexpected")
except KeyError as e: print(e)
match C():
    case C(x=x): print(x)
# ---
# Keep the first descriptor result alive while a later lookup reenters Python.
def descend(n):
    if n:
        return descend(n - 1)
    return [2]
class Pair:
    __match_args__ = ("first", "second")
    @property
    def first(self):
        return [1]
    @property
    def second(self):
        return descend(40)
match Pair():
    case Pair([x], [y]):
        print(x, y)
# ---
# Each get creates a new value. The subject retains neither result.
class Table(dict):
    def get(self, key, missing):
        print("get", key)
        return [key]
match Table(a=1, b=2):
    case {"a": [x], "b": [y], **rest}:
        print(x, y, rest)
# ---
# Exception attributes can be matched after a callback.
def parse(value):
    raise ValueError(value)
try:
    list(map(parse, ["test"]))
except Exception as error:
    match error:
        case ValueError(args=[first]) if isinstance(first, str | bytes):
            print(first)
# ---
# A sequence pattern must leave an iterator untouched.
it = iter([1, 2])
match it:
    case [a, b]:
        print("unexpected")
    case _:
        print(next(it))
