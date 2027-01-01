# Simple tuple keys in small and large dicts and sets (small ints and exact strs).
for n in (4, 24):
    d = {}
    s = set()
    for i in range(-2, n - 2):
        k = (i, "k" + str(i), "")
        d[k] = i * 10
        s.add(k)
    d[()] = "empty"
    s.add(())
    # Lookup with freshly allocated equal tuples and strings.
    hits = [d[(i, "k" + str(i), "")] for i in range(-2, n - 2)]
    gets = [d.get((i, "k" + str(i), ""), -1) for i in range(-2, n - 2)]
    ins = [(i, "k" + str(i), "") in d and (i, "k" + str(i), "") in s for i in range(-2, n - 2)]
    print(n, d[()], () in s, hits == [i * 10 for i in range(-2, n - 2)], gets == hits, all(ins))
    print(n, d.get((999, "missing"), "no"), (999, "missing") in d, (999, "missing") in s)
    print(n, d.pop((-1, "k-1", "")), (-1, "k-1", "") in d)
    del d[(-2, "k-2", "")]
    s.remove((-1, "k-1", ""))
    s.discard((-2, "k-2", ""))
    s.discard((999, "nope"))
    print(n, len(d), len(s))
# ---
# Tuple keys with -1 and -2 (same element hash) stay distinct.
d = {(-1, -1): 1, (-1, -2): 2, (-2, -1): 3, (-2, -2): 4, (-1,): 5, (-2,): 6}
print(d[(-1, -1)], d[(-1, -2)], d[(-2, -1)], d[(-2, -2)], d[(-1,)], d[(-2,)])
print(d.get((-1, -2)), (-2, -1) in d, (-2, -2, -1) in d)
# ---
# Equal dicts and set operations with simple tuple keys (exercises search::<T>).
d1 = {(i, "x" + str(i)): i for i in range(20)}
d2 = {(i, "x" + str(i)): i for i in range(20)}
d3 = {(i, "x" + str(i)): i + 1 for i in range(20)}
print(d1 == d2, d1 == d3)
s1 = {(i, "x" + str(i)) for i in range(20)}
s2 = {(i, "x" + str(i)) for i in range(10, 30)}
print(len(s1 & s2), len(s1 | s2), len(s1 - s2), len(s1 ^ s2))
# ---
# Bool and float keys inside tuples must leave the simple fast path and match CPython.
d = {(1, 2): "int", (0, "a"): "zero"}
print(d[(True, 2)], d[(1.0, 2)], d[(False, "a")], d[(0.0, "a")], d[(-0.0, "a")])
d[(True, 2)] = "updated"
print(d[(1, 2)], [(type(k[0]).__name__, k) for k in d])

d2 = {(True, 2): "bool", (1.0, "a"): "float"}
print(d2[(1, 2)], d2[(1, "a")], (1, 2) in d2, (1, "a") in d2)
d2[(1, 2)] = "updated2"
print(d2[(True, 2)], [(type(k[0]).__name__, k) for k in d2])

s = {(True, 2), (1.0, "a")}
print((1, 2) in s, (1, "a") in s)
s.add((1, 2))
s.add((1, "a"))
print(len(s), sorted([(type(k[0]).__name__, str(k)) for k in s]))
# ---
# Subclasses of int, str, and tuple must leave the fast path.
class I(int):
    pass

class S(str):
    pass

class T(tuple):
    pass

class WeirdEq(int):
    def __eq__(self, other):
        print("weird_eq", other)
        return int.__eq__(self, other)
    def __hash__(self):
        return int.__hash__(self)

d = {(1, "a"): "plain"}
print(d[(I(1), "a")], d[(1, S("a"))], d[T((1, "a"))])
d2 = {T((1, "a")): "sub_t", (I(2), S("b")): "sub_el"}
print(d2[(1, "a")], d2[(2, "b")])
d3 = {(WeirdEq(1), 2): "w"}
print(d3[(1, 2)])
# ---
# Nested tuples, big ints, and long tuples (>32 elements) leave the fast path cleanly.
big = 10 ** 30
long_k = tuple(range(40))
d = {((1, 2), ("a", "b")): "nested", (big, 1): "big", long_k: "long"}
print(d[((1, 2), ("a", "b"))], d[(10 ** 30, 1)], d[tuple(range(40))])
# ---
# raises: TypeError
{(1, 2): 3}[(1, [])]
# ---
# raises: KeyError
{(1, 2): 3}[(1, 3)]
# ---
# raises: KeyError
{(1, 2): 3}[(1.5, 2)]
# ---
# Dict subclass with __missing__ is still called for missing simple tuple keys.
class Default(dict):
    def __missing__(self, key):
        return ("missing", key)

d = Default({(1, "a"): "hit"})
print(d[(1, "a")], d[(2, "b")], d[(1.5, "c")])
# ---
# Colliding non-tuple with custom __eq__ mutating the dict during simple tuple lookup.
target = (1, "a")
h = hash(target)
log = []

class Mutator:
    def __hash__(self):
        return h
    def __eq__(self, other):
        log.append(("eq", other))
        d.clear()
        d[target] = "inserted_during_eq"
        return False

d = {Mutator(): "old"}
print(d[target], log)
# ---
# Colliding tuple with custom __eq__ before length mismatch (CPython compares items before len).
class First:
    def __init__(self, hv):
        self.hv = hv
    def __hash__(self):
        return self.hv
    def __eq__(self, other):
        print("first_eq", other)
        return False

target = (1, 2)
# Compute hv such that hash((First(hv),)) == hash((1, 2)) using CPython's xxHash tuple mixer.
P1 = 0x9E3779B185EBCA87
P2 = 0xC2B2AE3D27D4EB4F
P5 = 0x27D4EB2F165667C5
MASK = (1 << 64) - 1
INV_P1 = pow(P1, -1, 1 << 64)
INV_P2 = pow(P2, -1, 1 << 64)
th = hash(target) & MASK
acc = (th - (1 ^ P5 ^ 0x0035D373)) & MASK
acc = (acc * INV_P1) & MASK
acc = ((acc >> 31) | (acc << 33)) & MASK
hv_u = ((acc - P5) * INV_P2) & MASK
hv = hv_u - (1 << 64) if hv_u >= (1 << 63) else hv_u
f = First(hv)
assert hash((f,)) == hash(target)
d = {(f,): "short"}
print((1, 2) in d)
# ---
# Exact dict lookup with non-simple key (other_item Found::Unknown -> get_item_slow).
class K:
    def __init__(self, v):
        self.v = v
    def __hash__(self):
        return self.v
    def __eq__(self, other):
        return isinstance(other, K) and self.v == other.v

d = {K(1): "one", 1.5: "half", None: "none", True: "true"}
print(d[K(1)], d[1.5], d[None], d[True], d[1])
