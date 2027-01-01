# All ways to create a dictionary.
print(dict(), dict({1: 2}), dict([(1, 2), "ab", [3, 4]]), dict(a=1), dict({1: 2}, a=3))
print(dict(iter({5: 6}.items())), dict({"a": 1}, a=2))
# ---
# `self` and `iterable` are ordinary keywords.
print(dict(self=1, iterable=2))
d = {}
d.update(self=3, other=4)
print(d)
# ---
# raises: TypeError
dict(1)
# ---
# raises: TypeError
dict(1, 2)
# ---
# raises: TypeError
dict([1])
# ---
# raises: ValueError
dict([(1, 2, 3)])
# ---
# raises: ValueError
dict(["ab", "c"])
# ---
# raises: TypeError
dict([([], 1)])
# ---
# `__init__` adds to what is there.
d = {1: 2}
d.__init__({3: 4}, a=5)
print(d)
# ---
d = {"a": 1}
print(d.get("a"), d.get("b"), d.get("b", 5), d.get("a", 5), d)
# ---
# raises: TypeError
{}.get([])
# ---
# raises: TypeError
{}.get()
# ---
# raises: TypeError
{}.get(1, 2, 3)
# ---
# raises: TypeError
{}.get(key=1)
# ---
d = {"a": 1}
print(d.setdefault("a", 5), d.setdefault("b", 6), d.setdefault("c"), d)
# ---
# raises: TypeError
{}.setdefault([], 1)
# ---
# raises: TypeError
{}.setdefault()
# ---
d = {"a": 1, "b": 2}
print(d.pop("a"), d.pop("a", 7), d.pop("x", None), d)
# ---
# An empty dictionary does not ask for the hash.
print({}.pop([], 3))
# ---
# raises: KeyError
{}.pop([])
# ---
# raises: KeyError
{1: 2}.pop("a")
# ---
# raises: TypeError
{1: 2}.pop([], 3)
# ---
# raises: TypeError
{}.pop()
# ---
d = {"a": 1, "b": 2, "c": 3}
print(d.popitem(), d.popitem(), d)
d["z"] = 26
print(d.popitem(), d.popitem(), d)
# ---
# raises: KeyError
{}.popitem()
# ---
# raises: TypeError
{}.popitem(1)
# ---
d = {1: 2}
print(d.clear(), d, len(d))
d[3] = 4
print(d)
# ---
# A copy is independent, but it shares the values.
d = {1: [], 2: 3}
e = d.copy()
e[1].append(4)
e[5] = 6
del e[2]
print(d, e, {}.copy(), type(e) is dict)
# ---
# A copy of a subclass is a plain dictionary.
class D(dict):
    pass


print(type(D({1: 2}).copy()) is dict, D({1: 2}).copy())
# ---
# `copy` calls neither `__hash__` nor `__eq__`, also with gaps in the table.
class Key:
    def __init__(self, name):
        self.name = name

    def __hash__(self):
        print("hash", self.name)
        return 1

    def __eq__(self, other):
        print("eq", self.name, other.name)
        return self.name is other.name

    def __repr__(self):
        return self.name


a, b, c = Key("a"), Key("b"), Key("c")
d = {a: 1, b: 2, c: 3}
print("copy")
print(d.copy())
del d[a]
print("copy")
e = d.copy()
print(e)
print(e[c])
# ---
# Merging into an empty dictionary compares no keys either.
class Key:
    def __init__(self, name):
        self.name = name

    def __hash__(self):
        print("hash", self.name)
        return 1

    def __eq__(self, other):
        print("eq", self.name, other.name)
        return self.name is other.name

    def __repr__(self):
        return self.name


d = {Key("a"): 1, Key("b"): 2}
print("merge")
print(dict(d))
print({**d})
e = {}
e.update(d)
print(e)
print({} | d, d | {})
e |= {Key("c"): 3}
print(e)
# ---
def f(**names):
    return names


d = {"a": 1, "b": 2}
e = f(**d)
e["c"] = 3
print(d, e)
# ---
print(dict.fromkeys("aba"), dict.fromkeys([1, 2], 3), {5: 6}.fromkeys({7: 8, 9: 10}, 0))
print(dict.fromkeys(()), dict.fromkeys({4}, 5))
# ---
# raises: TypeError
dict.fromkeys(1)
# ---
# raises: TypeError
dict.fromkeys()
# ---
# raises: TypeError
dict.fromkeys([[]])
# ---
# `fromkeys` calls the class and uses its `__setitem__`.
class D(dict):
    def __init__(self):
        print("init")

    def __setitem__(self, key, value):
        dict.__setitem__(self, key, [value])


d = D.fromkeys("ab", 1)
print(d, type(d) is D)
# ---
# The class can return any object, also a filled dictionary.
class D(dict):
    def __new__(cls):
        return {"old": 1}


print(D.fromkeys("ab"))
# ---
d = {1: 2}
print(d.update(), d.update({3: 4}), d.update([(5, 6)], a=7), d.update(b=8), d)
d.update(d)
print(d)
# ---
# raises: TypeError
{}.update(1)
# ---
# raises: TypeError
{}.update({}, {})
# ---
# raises: ValueError
{}.update([(1,)])
# ---
# An object with `keys` is a mapping.
class Mapping:
    def keys(self):
        return "ab"

    def __getitem__(self, key):
        return [key]


print(dict(Mapping()), {**Mapping()}, {1: 2} | dict(Mapping()))
# ---
# raises: TypeError
class Mapping:
    def keys(self):
        return 1


dict(Mapping())
# ---
# A list from `keys` is read directly, so the loop sees its changes. Others become a list first.
class Mapping:
    def __init__(self, keys): self.names = keys
    def keys(self): return self.names
    def __getitem__(self, key):
        if "last" not in self.names: self.names.append("last")
        elif key == "a": self.names.remove("b")
        return key * 2

print(dict(Mapping(["a", "b"])), {**Mapping(["a", "last", "b", "c"])})
class L(list): pass
print(dict(Mapping(L(["a", "b"]))), (lambda **named: named)(**Mapping(["x"])))
d = {}
d.update(Mapping(["a", "b", "last"]))
print(d)
# ---
# A subclass with its own `__iter__` is read through `keys` and `__getitem__`.
class D(dict):
    def __iter__(self):
        return iter(())

    def keys(self):
        return ["k"]

    def __getitem__(self, key):
        return [key]


d = D({1: 2})
print(d.copy(), dict(d), {**d}, d | {}, {} | d)
# ---
a = {1: "a", 2: "b"}
b = {2: "c", 3: "d"}
print(a | b, b | a, a)
c = a
a |= b
print(a, c is a)
a |= [(4, "e"), "xy"]
print(a)
# ---
# raises: TypeError
{} | []
# ---
# raises: TypeError
[] | {}
# ---
# raises: TypeError
d = {}
d |= 1
# ---
print({}.__or__([]), {}.__ror__(1), {1: 2}.__ror__({3: 4}), {1: 2}.__ior__({3: 4}))
# ---
# Results of `|` are plain dictionaries.
class D(dict):
    pass


print(type(D() | {}) is dict, type({} | D()) is dict)
d = D()
d |= {1: 2}
print(type(d) is D, d)
# ---
print({1: 2} == {1.0: 2.0}, {1: 2} == {1: 3}, {1: 2} != {2: 2}, {} == {}, {} == [])
print({1: 2, 3: 4} == {3: 4, 1: 2}, {1: 2} == {1: 2, 3: 4}, {1: [2]} == {True: [2]})
# ---
# raises: TypeError
{} < {}
# ---
# raises: TypeError
hash({})
# ---
# Equal numbers of different types are one key, and the first key stays.
d = {1: "a", 0.0: "b"}
d[True] = "c"
d[False] = "d"
d[1.0] = "e"
print(d, d[1], d.get(0), d.pop(True), d.setdefault(0, "f"), d)
# ---
# -1 and -2 have the same hash.
d = {-1: "a", -2: "b"}
print(d[-1], d[-2], d.pop(-2), d, hash(-1) == hash(-2))
# ---
d = {"a": 1, "b": 2, "c": 3}
print(list(reversed(d)), list(reversed(d.keys())), list(reversed(d.values())))
print(list(reversed(d.items())), list(reversed({})), list({}.__reversed__()))
del d["c"]
del d["a"]
print(list(reversed(d)))
# ---
# raises: RuntimeError
d = {1: 1, 2: 2}
for k in reversed(d):
    d[k + 5] = 1
# ---
# A reversed iterator does not see new keys.
d = {1: 1, 2: 2, 3: 3}
for k in reversed(d):
    print(k)
    if k == 2:
        del d[1]
        d[4] = 4
# ---
# raises: RuntimeError
d = {1: 1}
for k in d:
    d[k + 1] = 1
# ---
# raises: RuntimeError
d = {1: 1}
for k in d:
    del d[k]
# ---
# The size stays, but there are more keys than at the start.
# raises: RuntimeError
d = {1: 1}
for k in d:
    del d[k]
    d[k + 1] = 1
# ---
# raises: RuntimeError
d = {1: 1}
for k, v in d.items():
    print(k)
    d.pop(k)
    d[k + 1] = 1
# ---
# raises: RuntimeError
d = {1: 1}
for v in d.values():
    d.popitem()
    d[2] = 2
    d[3] = 3
# ---
# Replacing a key that is still to come is allowed.
d = {1: 1, 2: 2, 3: 3}
for k in d:
    print(k)
    if k == 1:
        del d[3]
        d[4] = 4
# ---
# So is a new value.
d = {1: 1, 2: 2}
for k in d:
    d[k] = [k]
print(d)
# ---
# An iterator that has ended stays at its end.
d = {1: 1}
i = iter(d)
print(next(i), next(i, "end"))
d[2] = 2
print(next(i, "end"))
# ---
d = {1: "a", 2: "b"}
k, v, i = d.keys(), d.values(), d.items()
print(k, v, i, len(k), len(v), len(i))
d[3] = "c"
print(k, v, i, len(k), len(v), len(i))
print(1 in k, 5 in k, "a" in v, (1, "a") in i, (1, "b") in i, [1, "a"] in i, 1 in i)
print((1, "a", 2) in i, (9, "a") in i)
# ---
# raises: TypeError
([], 1) in {}.items()
# ---
# raises: TypeError
hash({}.keys())
# ---
# Views compare like sets.
a, b = {1: 2, 3: 4}, {3: 4, 1: 2}
print(a.keys() == b.keys(), a.items() == b.items(), a.values() == b.values())
print(a.keys() == {1, 3}, {1, 3} == a.keys(), a.keys() == [1, 3], a.keys() != {1})
print(a.keys() < {1, 3, 5}, a.keys() <= {1, 3}, a.keys() > {1}, a.keys() >= {1, 3, 5})
print({1} < a.keys(), frozenset([1, 3]) >= a.keys(), a.items() > {(1, 2)}, a.keys() < a.keys())
print(a.items() == {(1, 2), (3, 4)}, a.items() <= b.items(), a.items() != b.items())
# ---
# raises: TypeError
{}.keys() < [1]
# ---
# raises: TypeError
{}.values() < {}.values()
# ---
a, b = {1: 0, 2: 0, 3: 0}, {2: 0, 3: 0, 4: 0}
print(sorted(a.keys() & b.keys()), sorted(a.keys() | b.keys()))
print(sorted(a.keys() - b.keys()), sorted(a.keys() ^ b.keys()))
print(sorted(a.keys() & [3, 9]), sorted([3, 9] & a.keys()), sorted(a.keys() | [9]))
print(sorted([9] | a.keys()), sorted(a.keys() - [1]), sorted([1, 9] - a.keys()))
print(sorted(a.keys() ^ [1, 9]), sorted([1, 9] ^ a.keys()), sorted({3, 9} & a.keys()))
print(sorted({3, 9} - a.keys()), type(frozenset() & a.keys()) is set, type(a.keys() - []) is set)
# ---
a, b = {1: 2, 3: 4}, {1: 2, 3: 5}
print(a.items() & b.items(), a.items() - b.items(), len(a.items() | b.items()))
print(len(a.items() ^ b.items()), (3, 4) in a.items() ^ b.items(), a.items() ^ [(1, 2)])
# ---
# Equal pairs of two dictionaries need no hash.
print({1: [2]}.items() ^ {1: [2]}.items(), {1: [2]}.items() & {1: []}.items())
# ---
# raises: TypeError
{1: [2]}.items() ^ {1: [3]}.items()
# ---
# raises: TypeError
{1: [2]}.items() - {1: [2]}.items()
# ---
# raises: TypeError
{}.keys() & 1
# ---
# raises: TypeError
1 - {}.keys()
# ---
# raises: TypeError
{}.keys() | [[]]
# ---
# raises: TypeError
{}.values() | set()
# ---
# raises: TypeError
{}.keys() + {}.keys()
# ---
# `&` shows which of two equal keys it takes.
print({1: 0}.keys() & {True: 0}.keys(), {1: 0}.keys() & [True], {1: 0}.keys() & {1.0, 2})
print({1: 0, 2: 0}.keys() & {True: 0}.keys(), {1: 0}.keys() & {True: 0, 2: 0}.keys())
# ---
a = {1: 2}
print(a.keys().isdisjoint([2]), a.keys().isdisjoint({1, 2}), a.items().isdisjoint(a.items()))
print({}.keys().isdisjoint({}.keys()), a.items().isdisjoint([(1, 3)]), a.items().isdisjoint(iter([(1, 2)])))
k, e = a.keys(), {}.keys()
print(k.isdisjoint(k), e.isdisjoint(e), k.isdisjoint({}))
# ---
# A larger set searches for the items of the view, so they need a hash.
# raises: TypeError
class S(set):
    pass


{1: [2]}.items().isdisjoint(S([1, 2]))
# ---
# raises: TypeError
{}.keys().isdisjoint(1)
# ---
# raises: TypeError
{}.keys().isdisjoint()
# ---
# `keys()` of a subclass keeps its `__iter__` out of `keys()`, but not out of `-`.
class D(dict):
    def __iter__(self):
        return iter([7])


d = D({1: 2})
print(list(d.keys()), d.keys() - [], list(d), d.keys() | [], len(d.keys()))
# ---
class D(dict):
    def __missing__(self, key):
        return [key]


d = D({1: 2})
print(d[1], d[5], d, d.get(5), 5 in d, d.pop(5, None), dict.__getitem__(d, 6))
# ---
# raises: KeyError
class D(dict):
    pass


D()["a"]
# ---
# Only the class counts, and only for a subclass.
# raises: KeyError
class D(dict):
    pass


d = D()
d.__missing__ = lambda key: 1
d["a"]
# ---
# raises: ZeroDivisionError
class D(dict):
    def __missing__(self, key):
        return 1 // 0


D()[1]
# ---
# raises: TypeError
class D(dict):
    __missing__ = None


D()[1]
# ---
# A static method gets only the key.
class D(dict):
    @staticmethod
    def __missing__(key):
        return key


print(D()[3])
# ---
class Count(dict):
    def __missing__(self, key):
        self[key] = 0
        return 0


c = Count()
for x in "abca":
    c[x] += 1
print(c)
# ---
# raises: TypeError
class D(dict):
    def __missing__(self, key):
        return 1


D()[[]]
# ---
# A dictionary that contains itself.
d = {}
d[1] = d
d[2] = [d]
print(d, d.values(), d.items(), d.keys())
v = d.values()
d[3] = v
print(d)
# ---
# raises: RecursionError
a, b = {}, {}
a[1], b[1] = b, a
a == b
# ---
# raises: RecursionError
# type only
a, b = {}, {}
a[1], b[1] = [b], [a]
a.items() == b.items()
# ---
# Identical values are equal without `==`.
n = float("nan")
d = {n: n}
print(d == {n: n}, d[n], d.items() == {n: n}.items())
# ---
# The stored key is on the left side of the comparison.
class Key:
    def __init__(self, name):
        self.name = name

    def __hash__(self):
        return 1

    def __eq__(self, other):
        print(self.name, "==", other.name)
        return True


d = {Key("stored"): 1}
print(d[Key("wanted")], Key("wanted") in d, d.get(Key("wanted")), d.setdefault(Key("wanted")))
d[Key("wanted")] = 2
print(len(d), [k.name for k in d])
print({Key("left"): 1} == {Key("right"): 1})
print(d.pop(Key("wanted")), d)
# ---
# `__eq__` that clears the dictionary during a lookup.
class Key:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        print("eq")
        d.clear()
        return True


d = {Key(): 1}
print(d.get(Key(), "missing"), d)
d = {Key(): 1}
print(Key() in d, d)
d = {Key(): 1}
print(d.setdefault(Key(), 5), len(d))
d = {Key(): 1}
print(d.pop(Key(), "missing"), d)
d = {Key(): 1}
d[Key()] = 7
print(list(d.values()))
# ---
# raises: KeyError
# type only
class Key:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        d.clear()
        return True


d = {Key(): 1}
del d[Key()]
# ---
# `__eq__` that adds keys, so that the table moves.
class Key:
    def __init__(self, name):
        self.name = name
        self.more = 0

    def __hash__(self):
        return 1

    def __eq__(self, other):
        if other.more:
            other.more = 0
            for i in range(100):
                d[i + 1000] = i
        return self.name is other.name


d = {Key("a"): 1, Key("b"): 2, Key("c"): 3}
k = Key("c")
k.more = 1
print(d[k], len(d))
k = Key("x")
k.more = 1
print(k in d, len(d))
# ---
# `__eq__` that replaces a value during `==`.
class Value:
    def __eq__(self, other):
        b.clear()
        a.clear()
        return True


a, b = {1: Value(), 2: 2}, {1: 1, 2: 2}
print(a == b, a, b)
# ---
# `update` notices a change of the other dictionary.
# raises: RuntimeError
class Key:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        o[len(o) + 100] = 1
        return False


o = {1: 1, 2: 2}
{Key(): 1}.update(o)
# ---
# Also if it has the same size afterwards.
# raises: RuntimeError
class Key:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        del o[2]
        o[2] = 2
        return False


o = {1: 1, 2: 2}
{Key(): 1}.update(o)
# ---
# raises: RuntimeError
class Key:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        o.clear()
        return False


o = {1: 1, 2: 2}
{Key(): 1} | o
# ---
# A removed entry is not noticed.
class Key:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        o.pop(2, None)
        o[1] = 5
        return False


o = {1: 1, 2: 2, 3: 3}
d = {Key(): 1}
d.update(o)
print(len(d), d[1], d[3])
# ---
# A key whose hash changes is lost.
class Key:
    def __init__(self):
        self.hash = 1

    def __hash__(self):
        return self.hash


k = Key()
d = {k: 1}
k.hash = 2
print(k in d, len(d), list(d.values()), d.get(k), len(d.copy()))
# ---
# raises: TypeError
class Key:
    def __hash__(self):
        return "a"


{Key(): 1}
# ---
# raises: ZeroDivisionError
class Key:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        return 1 // 0


{Key(): 1, Key(): 2}
# ---
# Many keys, removed in different orders.
d = {}
for i in range(1000):
    d[i] = i
for i in range(0, 1000, 2):
    del d[i]
print(len(d), d.popitem(), d.pop(1), d.get(500), d.get(501))
for i in range(997, 11, -2):
    del d[i]
print(d)
d[2] = 0
print(d, list(reversed(d)))
# ---
# The dictionary that goes away is still there during the call.
print({1: [2]}.pop(1), {1: [2]}.popitem(), {1: [2]}.setdefault(1), {1: [2]}.copy())
# ---
# raises: TypeError
dict.get([], 1)
# ---
# raises: TypeError
dict.keys()
# ---
# raises: TypeError
class D(dict):
    pass


D.fromkeys(a=1)
# ---
# raises: TypeError
{}.__reversed__(1)
# ---
# raises: TypeError
{}.keys().__reversed__(a=1)
# ---
# raises: TypeError
{}.__contains__(1, 2)
# ---
# raises: TypeError
{}.__getitem__()
# ---
# The operators of `keys()` know the hashes of an exact dict. `items()` and subclasses do not.
class K:
    def __init__(self, name):
        self.name = name

    def __hash__(self):
        print("hash", self.name)
        return 1

    def __eq__(self, other):
        return self is other

class D(dict):
    pass

d = {K("a"): 1, K("b"): 2}
e = D(d)
print("keys")
print(len(d.keys() - [5]), len(d.keys() | [5]), len(d.keys() ^ [5]))
print("items")
print(len(d.items() - [5]), len(d.items() | [5]), len(d.items() ^ [5]))
print("subclass")
print(len(e.keys() - [5]), len(e.keys() | [5]), len(e.keys() ^ [5]))
print("right")
print(len({5} - d.keys()), len([5] | d.keys()), len(d.keys() - d.keys()))
# ---
# So a comparison there can change the dictionary.
class K:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        if changes:
            d[changes.pop()] = 0
        return False

changes = []
d = {K(): 1, K(): 2}
changes.append(100)
print(len(d.keys() | []) > 1, len(d))
# ---
# raises: RuntimeError
class K:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        if changes:
            d[changes.pop()] = 0
        return False

changes = []
d = {K(): 1, K(): 1}
changes.append(100)
d.items() | []
# ---
# Copying an empty subclass does not call its methods.
class I(dict):
    def __iter__(self):
        print("iter")
        return iter([1])

    def keys(self):
        print("keys")
        return [1]

    def __getitem__(self, key):
        return key

i = I()
print(i.copy(), type(i.copy()).__name__, i | {}, i | {1: 2})
print({} | i, dict(i), {**i})
i[5] = 6
print(i.copy(), i | {})
# ---
# A table drops its gaps when it needs room. Then a loop cannot go on.
# raises: RuntimeError
d = {1: 1, 2: 2, 3: 3, 4: 4, 5: 5, 6: 6}
for k in d:
    v = d.pop(k)
    d[k] = v
# ---
# raises: RuntimeError
d = dict.fromkeys(range(50))
for k, v in d.items():
    del d[k]
    d[k] = v
# ---
# raises: RuntimeError
d = dict.fromkeys(range(8))
for k in d:
    if k == 7:
        del d[k]
        d[8] = 8
# ---
# A key that comes and goes in every step moves nothing.
def visit(d, items):
    result = []
    for item in items:
        result.append(item)
        d["new"] = 0
        d.pop("new")
        d["other"] = 0
        for i in range(10):
            d["new"] = 0
            del d["new"]
        del d["other"]
    return len(d), result

for size in [1, 5, 7, 8, 9, 10, 20]:
    d = dict.fromkeys(range(size), 0)
    print(visit(d, d))
    print(visit(d, d.values()))
    print(visit(d, d.items()))
    print(visit(d, reversed(d)))
    print(visit(d, reversed(d.items())))
# ---
# A reversed loop never sees a key that comes back.
d = dict.fromkeys(range(30))
for k in reversed(d):
    print(k)
    del d[k]
    d[k] = 1
# ---
# Loops inside each other over one dictionary do not disturb each other.
for size in range(1, 13):
    d = dict.fromkeys(range(size))
    seen = []
    for a in d:
        d["x"] = 1
        for b in d:
            d["y"] = 1
            del d["y"]
        del d["x"]
        seen.append(a)
    print(len(d), seen)
# ---
# A search that adds a key, goes deeper and removes it again.
def paths(d, depth, end):
    if depth == 0:
        return 1
    n = 0
    for k in d:
        if k in [0, 3, 6] or k == 100 + depth + 1:
            d[100 + depth] = 1
            n += paths(d, depth - 1, end)
            if end:
                d.popitem()
            else:
                del d[100 + depth]
    return n

for size in [1, 4, 5, 6, 8, 12]:
    d = dict.fromkeys(range(size))
    print(paths(d, 4, True), paths(d, 4, False), len(d))
# ---
# Keys that have the same hash, in every order. In Kringel, the two strings have the hashes
# of the two large numbers.
class Same:
    def __init__(self, number):
        self.number = number

    def __hash__(self):
        return hash(self.number)

    def __eq__(self, other):
        print("eq", self.number, other)
        return self.number == other

class Int(int):
    pass

class Str(str):
    def __eq__(self, other):
        return str.__eq__(self, other)

    def __hash__(self):
        return str.__hash__(self)

groups = [
    [-1, -2, -1.0, -2.0, Int(-1)],
    [0, False, 0.0, -0.0, Int(0)],
    [1, True, 1.0, Int(1), Same(1)],
    [2, Same(2), 2.0],
    ["k75273", -22642489471783, Str("k75273"), -22642489471783.0],
    ["k177526", 82808109522084, Int(82808109522084), "k" + "177526"],
    [2**70, 2.0**70, hash(2**70), Int(2**70)],
]
for group in groups:
    for first in group:
        for second in group:
            for others in [0, 20]:
                d = {}
                for i in range(others):
                    d[i + 1000] = i
                d[first] = "a"
                print(d.get(second), d.get(second, 7), second in d)
                d[second] = "b"
                print(d[first], d[second], len(d))
                print(d.setdefault(first, "c"), d.setdefault(second, "c"))
                print(d.pop(second), d.pop(first, "gone"), len(d))
                print(d.setdefault(first, "c"), len(d))
# ---
# `get` in all the ways to call it.
class D(dict):
    def __getitem__(self, key):
        return "own"

    def __missing__(self, key):
        return "missing"

d = {1: "a", "b": None, None: 3, (1, 2): 4, 1.5: 5}
for key in [1, True, 1.0, "b", "c", None, (1, 2), 1.5, 2**70, -1]:
    print(d.get(key), d.get(key, "no"), dict.get(d, key, "no"), D(d).get(key), D(d).get(key, "no"))
get = d.get
print(get(1), get(7), get(7, 8), get(*[7, 9]), {}.get(1), {}.get("a", d) is d)
# ---
# raises: TypeError
{}.get([])
# ---
# raises: TypeError
{1: 2}.get([], 3)
# ---
# raises: TypeError
{}.get()
# ---
# raises: TypeError
{}.get(1, 2, 3)
# ---
# raises: TypeError
dict.get([1], 0)
# ---
# raises: TypeError
dict.get(5, 0, 1)
# ---
# raises: TypeError
{}.get(1, default=2)
# ---
# `__eq__` can remove keys of the other dictionary during an update, also the last ones.
class K:
    def __init__(self, number):
        self.number = number

    def __repr__(self):
        return f"K{self.number}"

    def __hash__(self):
        return 1

    def __eq__(self, other):
        global change
        if change:
            now, change = change, None
            now()
        return self.number == other.number

change = None
keys = [K(i) for i in range(5)]
def update(d, other):
    d.update(other)
    return d

def union(d, other):
    return d | other

def in_place(d, other):
    d |= other
    return d

for merge in [update, union, in_place]:
    for removed in [[4], [4, 3], [3, 4], [2], [0], [0, 1, 2, 3, 4]]:
        for start in [0, 1, 3]:
            other = dict.fromkeys(keys)
            d = {K(start): 1, K(9): 2}
            change = lambda: [other.pop(keys[i]) for i in removed]
            print(merge(d, other), other)
# ---
# raises: RuntimeError
# But `update` does not accept a new key, even if another one goes.
class K:
    def __init__(self, number):
        self.number = number

    def __repr__(self):
        return f"K{self.number}"

    def __hash__(self):
        return 1

    def __eq__(self, other):
        global change
        if change:
            now, change = change, None
            now()
        return self.number == other.number

change = None
keys = [K(i) for i in range(5)]
other = dict.fromkeys(keys)
d = {K(0): 1, K(9): 2}
change = lambda: (other.pop(keys[4]), other.pop(keys[3]), other.update({K(7): 7}))
d.update(other)
# ---
# raises: RuntimeError
# But `|` does not accept a new key, even if another one goes.
class K:
    def __init__(self, number):
        self.number = number

    def __repr__(self):
        return f"K{self.number}"

    def __hash__(self):
        return 1

    def __eq__(self, other):
        global change
        if change:
            now, change = change, None
            now()
        return self.number == other.number

change = None
keys = [K(i) for i in range(5)]
other = dict.fromkeys(keys)
d = {K(0): 1, K(9): 2}
change = lambda: (other.pop(keys[4]), other.pop(keys[3]), other.update({K(7): 7}))
d | other
# ---
# raises: RuntimeError
# But `|=` does not accept a new key, even if another one goes.
class K:
    def __init__(self, number):
        self.number = number

    def __repr__(self):
        return f"K{self.number}"

    def __hash__(self):
        return 1

    def __eq__(self, other):
        global change
        if change:
            now, change = change, None
            now()
        return self.number == other.number

change = None
keys = [K(i) for i in range(5)]
other = dict.fromkeys(keys)
d = {K(0): 1, K(9): 2}
change = lambda: (other.pop(keys[4]), other.pop(keys[3]), other.update({K(7): 7}))
d |= other
# ---
# raises: RuntimeError
# `popitem` counts as more than a removal for `update`.
class K:
    def __init__(self, number):
        self.number = number

    def __repr__(self):
        return f"K{self.number}"

    def __hash__(self):
        return 1

    def __eq__(self, other):
        global change
        if change:
            now, change = change, None
            now()
        return self.number == other.number

change = None
keys = [K(i) for i in range(5)]
other = dict.fromkeys(keys)
d = {K(0): 1, K(9): 2}
change = lambda: other.popitem()
d.update(other)
# ---
# raises: RuntimeError
# `popitem` counts as more than a removal for `|`.
class K:
    def __init__(self, number):
        self.number = number

    def __repr__(self):
        return f"K{self.number}"

    def __hash__(self):
        return 1

    def __eq__(self, other):
        global change
        if change:
            now, change = change, None
            now()
        return self.number == other.number

change = None
keys = [K(i) for i in range(5)]
other = dict.fromkeys(keys)
d = {K(0): 1, K(9): 2}
change = lambda: other.popitem()
d | other
# ---
# raises: RuntimeError
# `popitem` counts as more than a removal for `|=`.
class K:
    def __init__(self, number):
        self.number = number

    def __repr__(self):
        return f"K{self.number}"

    def __hash__(self):
        return 1

    def __eq__(self, other):
        global change
        if change:
            now, change = change, None
            now()
        return self.number == other.number

change = None
keys = [K(i) for i in range(5)]
other = dict.fromkeys(keys)
d = {K(0): 1, K(9): 2}
change = lambda: other.popitem()
d |= other
# ---
# A pair is read without its `__len__`, and so is everything that gives pairs.
class Pair:
    def __iter__(self): print("iter"); return iter("ab")
    def __len__(self): print("len"); return 2
class Pairs:
    def __iter__(self): print("pairs"); return iter([Pair(), ["c", 1], "de"])
    def __len__(self): print("len of pairs"); return 3
print(dict(Pairs()))
d = {}
d.update(Pairs())
d |= [Pair()]
print(d)
