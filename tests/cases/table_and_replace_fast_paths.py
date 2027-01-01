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
# Exact dict lookup and inserts with non-simple keys (float, object, mixed tuple, None, bool).
class K:
    def __init__(self, v):
        self.v = v
    def __hash__(self):
        return self.v
    def __eq__(self, other):
        return isinstance(other, K) and self.v == other.v

d = {K(1): "one", 1.5: "half", None: "none", True: "true", (1, "a", None): "mix"}
print(d[K(1)], d[1.5], d[None], d[True], d[1], d[(1, "a", None)])
ks = [K(i) for i in range(12)]
s_f = {i + 0.5 for i in range(12)}
s_m = set()
d_o = {k: k.v for k in ks}
d_sd_m = {}
for i in range(12):
    s_f.add(i + 0.5)
    s_m.add((i, "abc", None))
    d_sd_m.setdefault((i, "abc", None), i)
print(len(s_f), len(s_m), len(d_o), d_o[K(7)], d_sd_m[(7, "abc", None)])
# ---
# Fast insert in dict/set displays, comprehensions, set.add, and dict.setdefault.
d = {i: i * 2 for i in range(25)}
d_dup = {i % 5: i for i in range(25)}
s = {i for i in range(25)}
s_dup = {i % 5 for i in range(25)}
print(len(d), d[0], d[24], d_dup, len(s), sorted(s_dup))

d_disp = {"a": 1, "b": 2, "a": 3, (1, "x"): 4, (1, "x"): 5, -1: 6, -2: 7}
s_disp = {"a", "b", "a", (1, "x"), (1, "x"), -1, -2}
print(d_disp, len(s_disp), -1 in s_disp, -2 in s_disp, (1, "x") in s_disp)

s2 = set()
for i in range(30):
    s2.add(i % 10)
    s2.add("s" + str(i % 10))
    s2.add((i % 5, "t" + str(i % 5)))
print(len(s2))

d_sd = {}
out = []
for k in (1, 1, "a", "a", (2, "b"), (2, "b"), True, 1.0):
    out.append(d_sd.setdefault(k, ("init", k)))
out.append(d_sd.setdefault("default_none"))
print(out, d_sd)
# ---
# Displays, comprehensions, set.add, and setdefault keep the first equal key for bool/float/subclasses.
d_bool = {True: "first", 1: "second", 1.0: "third"}
print(d_bool, [type(k).__name__ for k in d_bool])
d_int = {1: "first", True: "second", 1.0: "third"}
print(d_int, [type(k).__name__ for k in d_int])
d_comp = {k: i for i, k in enumerate([True, 1, 1.0, (False, "a"), (0, "a")])}
print(d_comp, [(type(k).__name__, k) for k in d_comp])

s_bool = {True, 1, 1.0}
print([type(x).__name__ for x in s_bool])
s_int = {1, True, 1.0}
print([type(x).__name__ for x in s_int])
s_comp = {k for k in [True, 1, 1.0, (0.0, 2), (0, 2)]}
print(len(s_comp), sorted([(type(x).__name__, str(x)) for x in s_comp]))

class S(str):
    pass

s_sub = set()
s_sub.add(S("x"))
s_sub.add("x")
print(len(s_sub), [type(x).__name__ for x in s_sub])
# ---
# Subclasses of dict and set work with fast insert and setdefault.
class MyDict(dict):
    def __setitem__(self, k, v):
        print("setitem", k, v)
        super().__setitem__(k, v)

md = MyDict()
md[1] = "one"
md[(2, "a")] = "two"
print(md.setdefault(3, "three"), md.setdefault(3, "ignored"), md)

class MySet(set):
    pass

ms = MySet()
ms.add(1)
ms.add("a")
ms.add((1, "a"))
ms.add((1, "a"))
print(len(ms), (1, "a") in ms)
# ---
# __eq__ mutating dict or set during comprehension / display / set.add / setdefault.
log = []

class MutDictKey:
    def __init__(self, tag):
        self.tag = tag
    def __hash__(self):
        return 1
    def __eq__(self, other):
        log.append((self.tag, other))
        d.clear()
        return False

d = {MutDictKey("m"): "orig"}
d[1] = "new"
print(d, log)

log2 = []
class MutSetKey:
    def __init__(self, tag):
        self.tag = tag
    def __hash__(self):
        return 2
    def __eq__(self, other):
        log2.append((self.tag, other))
        s.clear()
        return False

s = {MutSetKey("m")}
s.add(2)
print(len(s), 2 in s, log2)

log3 = []
class MutSetDefaultKey:
    def __hash__(self):
        return 3
    def __eq__(self, other):
        log3.append(other)
        d3.clear()
        return False

d3 = {MutSetDefaultKey(): "orig"}
print(d3.setdefault(3, "added"), d3, log3)
# ---
# raises: TypeError
{x: x for x in [[1]]}
# ---
# raises: TypeError
{x for x in [[1]]}
# ---
# raises: TypeError
set().add([1])
# ---
# raises: TypeError
set().add(set())
# ---
# raises: TypeError
{}.setdefault([], 1)
# ---
# str.replace looks for 1,000 matches at a time in a debug build. This is around that number.
for n in (999, 1000, 1001, 2000, 2001, 70000):
    s = "a" * n
    r1 = s.replace("a", "b")
    r2 = s.replace("a", "bb")
    r3 = s.replace("a", "")
    print(n, len(r1), r1[:3], r1[-3:], len(r2), r2[:4], len(r3))
    for lim in (0, 1, 999, 1000, 1001, 2000, 2001, 68000, -1):
        rl = s.replace("a", "xy", lim)
        print(n, lim, len(rl), rl.count("xy"), rl.count("a"))
# ---
# A release build looks for 2**20 matches at a time.
s = "ab " * (2**20 + 3)
for new in ("x", "cd", "é"):
    for lim in (2**20 - 1, 2**20, 2**20 + 1, -1):
        r = s.replace("ab", new, lim)
        print(len(r), r[:6], r[-12:], r.count(new), r.count("ab"))
# ---
# str.replace with several batches: longer, overlapping and non-ASCII text.
# Overlapping non-overlapping semantics ("aa" in "a" * 140001 -> 70000 matches).
s_ov = "a" * 140001
r_ov = s_ov.replace("aa", "b")
r_ov_lim = s_ov.replace("aa", "b", 65537)
print(len(r_ov), r_ov[-2:], len(r_ov_lim), r_ov_lim.count("b"), r_ov_lim.count("a"))

# 3-byte non-overlapping (cat -> dog same length, cat -> horse growing).
s_cat = "cat " * 70000
r_dog = s_cat.replace("cat", "dog")
r_horse = s_cat.replace("cat", "horse")
r_horse_lim = s_cat.replace("cat", "horse", 65537)
print(len(r_dog), r_dog[:8], r_dog[-8:], len(r_horse), r_horse[:12], r_horse[-12:])
print(len(r_horse_lim), r_horse_lim.count("horse"), r_horse_lim.count("cat"))

# Multi-byte ASCII with gaps and with >=16 false positives (triggers Two-Way fallback).
s_fp = ("a" * 30) + ("xab" * 66000) + "z"
r_fp = s_fp.replace("ab", "XYZ")
r_fp_lim = s_fp.replace("ab", "XYZ", 65540)
print(len(r_fp), r_fp[:34], r_fp[-6:], len(r_fp_lim), r_fp_lim.count("XYZ"), r_fp_lim.count("ab"))

# Same byte length (2 -> 2) but DIFFERENT character length (1 <-> 2), and same byte+char UTF-8.
s_u = "é" * 66000
r_u_same = s_u.replace("é", "ü")
r_u_shrink = s_u.replace("é", "e")
r_u_to_ascii = s_u.replace("é", "ab")
r_u_to_ascii_lim = s_u.replace("é", "ab", 65537)
print(len(r_u_same), r_u_same[0], r_u_same[65999], r_u_same.isascii())
print(len(r_u_shrink), r_u_shrink[:4], r_u_shrink.isascii())
print(len(r_u_to_ascii), r_u_to_ascii[:4], r_u_to_ascii.isascii())
print(len(r_u_to_ascii_lim), r_u_to_ascii_lim.count("ab"), r_u_to_ascii_lim.count("é"))

# Non-ASCII lead byte with >=16 partial hits triggers Two-Way fallback on UTF-8 boundary.
s_u_fp = ("à" * 30) + ("é" * 66000)
r_u_fp = s_u_fp.replace("é", "e")
print(len(r_u_fp), r_u_fp[:32], r_u_fp[-4:])

s_a = "ab" * 66000
r_a_to_u = s_a.replace("ab", "é")
print(len(r_a_to_u), r_a_to_u[0], r_a_to_u[65999], r_a_to_u.isascii())

# ASCII lead byte followed by non-ASCII byte, with false positives.
s_mix = ("a" * 25) + ("aé" * 66000)
r_mix = s_mix.replace("aé", "!")
print(len(r_mix), r_mix[:28], r_mix[-3:], r_mix.isascii())
# ---
# str.replace streaming on str subclass and empty old string.
class SubStr(str):
    pass

sub = SubStr("a" * 66000)
r_sub = sub.replace("a", "b")
r_sub_none = sub.replace("z", "b")
r_sub_same = sub.replace("a", "a")
print(type(r_sub) is str, len(r_sub), type(r_sub_none) is str, type(r_sub_same) is str)
r_empty = ("x" * 4200).replace("", "-", 4097)
print(len(r_empty), r_empty[:6], r_empty[-6:])
# ---
# Lookup does not restart when __eq__ removes or adds an unrelated key (dict and set).
n = [0]
class RemoveOther:
    def __hash__(self):
        return 1
    def __eq__(self, other):
        n[0] += 1
        if 7 in d:
            del d[7]
        return n[0] == 1

d = {RemoveOther(): "e", 7: "seven"}
print(d.get(1), len(d), n[0])

class AddOther:
    def __hash__(self):
        return 1
    def __eq__(self, other):
        d2[len(d2) + 10] = 1
        return False

d2 = {AddOther(): "e"}
print(d2.get(1), len(d2))

class AddOtherSet:
    def __hash__(self):
        return 1
    def __eq__(self, other):
        s2.add(len(s2) + 10)
        return False

s2 = {AddOtherSet()}
print(1 in s2, len(s2))
# ---
# Lookup restarts when __eq__ removes the compared key or clears the table (dict and set).
class DropSelf:
    def __init__(self, target, clear_all):
        self.target = target
        self.clear_all = clear_all
    def __hash__(self):
        return 1
    def __eq__(self, other):
        if self.clear_all:
            self.target.clear()
        elif isinstance(self.target, dict):
            self.target.pop(self, None)
        else:
            self.target.discard(self)
        return True

for clear_all in (False, True):
    d_in = {}
    d_in[DropSelf(d_in, clear_all)] = 1
    d_get = {}
    d_get[DropSelf(d_get, clear_all)] = 1
    d_pop = {}
    d_pop[DropSelf(d_pop, clear_all)] = 1
    d_set = {}
    d_set[DropSelf(d_set, clear_all)] = 1
    d_set[1] = 99
    s_in = set()
    s_in.add(DropSelf(s_in, clear_all))
    s_add = set()
    s_add.add(DropSelf(s_add, clear_all))
    s_add.add(1)
    print(clear_all, 1 in d_in, d_get.get(1, "miss"), d_pop.pop(1, "miss"), d_set, 1 in s_in, len(s_add))
# ---
# raises: RuntimeError
# Merging a one-entry dict that __eq__ clears raises RuntimeError ({..., **d}).
class ClearOnEq:
    def __hash__(self):
        return 1
    def __eq__(self, other):
        d.clear()
        return False

d = {ClearOnEq(): 1}
print(len({1: 0, **d}))
# ---
# raises: RuntimeError
# dict.update on a one-entry dict that __eq__ clears raises RuntimeError.
class ClearOnEq:
    def __hash__(self):
        return 1
    def __eq__(self, other):
        d.clear()
        return False

d = {ClearOnEq(): 1}
target = {1: 0}
target.update(d)
# ---
# The key we need moved behind the search during 256 clears. The candidate
# stayed at index 1. The nested search while inserting it must preserve the change.
class Key:
    changed = False

    def __hash__(self):
        return 1

    def __eq__(self, other):
        if not self.changed:
            self.changed = True
            for i in range(256):
                d.clear()
                d[1] = "new"
                d[self] = "old"
                for j in range(3, 7):
                    d[j] = j
        return False


k = Key()
d = {2: "other", k: "old"}
print(d.get(1), len(d))
