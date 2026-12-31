# All ways to create a set.
print(set(), set([1, 1.0, True]), set("a"), set({1: 2}), set(set()), set(frozenset([1])))
print(frozenset(), frozenset([1]), frozenset("a"), frozenset({1: 2}))
# ---
# raises: TypeError
set(1)
# ---
# raises: TypeError
set([1], [2])
# ---
# The error has the name of the subclass.
# raises: TypeError
class S(set):
    pass


S([1], [2])
# ---
# raises: TypeError
class F(frozenset):
    pass


F([1], [2])
# ---
# raises: TypeError
set(iterable=1)
# ---
# raises: TypeError
frozenset(1)
# ---
# raises: TypeError
frozenset([1], [2])
# ---
# raises: TypeError
set([[]])
# ---
# Only an exact frozenset is its own copy.
class F(frozenset):
    pass


f = frozenset([1])
print(frozenset(f) is f, f.copy() is f, type(F(f)) is F, type(frozenset(F(f))) is frozenset)
print(type(F(f).copy()) is frozenset)
# ---
# `__init__` drops the old items.
s = {1, 2}
s.__init__([3])
print(s)
s.__init__()
print(s)
# ---
s = {1}
print(s.add(2), s.add(1.0), sorted(s), len(s))
# ---
# raises: TypeError
set().add([])
# ---
# raises: TypeError
set().add()
# ---
# raises: TypeError
set().add(1, 2)
# ---
s = {1, 2}
print(s.remove(1), s, s.discard(2), s.discard(2), s)
# ---
# raises: KeyError
{1}.remove("a")
# ---
# raises: KeyError
{1}.remove({2})
# ---
# raises: TypeError
{1}.remove([])
# ---
# raises: TypeError
{1}.discard([])
# ---
# A set stands for the frozenset with the same items.
class S(set):
    pass


s = {frozenset([1]), frozenset([2]), frozenset([3])}
s.discard({1})
s.remove({2})
s.discard({9})
print(s, {3} in s, S([3]) in s, {3} in frozenset(s))
# ---
s = {1, 2, 3}
print(sorted([s.pop(), s.pop(), s.pop()]), s)
# ---
# raises: KeyError
set().pop()
# ---
# raises: AttributeError
frozenset([1]).pop()
# ---
# raises: AttributeError
frozenset().add(1)
# ---
s = {1, 2}
print(s.clear(), s, len(s))
s.add(3)
print(s)
# ---
s = {1, 2}
t = s.copy()
t.add(3)
print(sorted(s), sorted(t))
# ---
# A copy calls neither `__hash__` nor `__eq__`.
class Item:
    def __init__(self, name):
        self.name = name

    def __hash__(self):
        print("hash", self.name)
        return 1

    def __eq__(self, other):
        print("eq", self.name, other.name)
        return self.name is other.name


a, b = Item("a"), Item("b")
s = {a, b}
print("copy")
print(len(s.copy()), len(set(s)), len(frozenset(s)), len(s | s), len(s.union()))
print(len(set({a: 1})), hash(frozenset(s)) == hash(frozenset(s)))
# ---
a, b = {1, 2, 3}, {3, 4}
print(sorted(a | b), a & b, sorted(a - b), b - a, sorted(a ^ b))
print(sorted(a.union(b)), a.intersection(b), sorted(a.difference(b)))
print(sorted(a.symmetric_difference(b)), a.symmetric_difference(a), a - a, sorted(a & a))
# ---
# The methods accept every iterable, and most of them several.
a = {1, 2, 3}
print(sorted(a.union([4], (5,), {6: 7})), sorted(a.union()), a.intersection([1, 2], {2: 0}))
print(sorted(a.intersection()), a.difference([1], iter([2])), sorted(a.difference()))
print(sorted(a.difference({1: 0})), sorted(a.symmetric_difference([3, 3, 4])))
print(sorted(a.symmetric_difference({3: 0, 4: 0})), a)
# ---
# raises: TypeError
{1}.union(1)
# ---
# raises: TypeError
{1}.intersection([1], 2)
# ---
# raises: TypeError
{1}.difference(1)
# ---
# raises: TypeError
{1}.symmetric_difference(1)
# ---
# raises: TypeError
{1}.symmetric_difference()
# ---
# raises: TypeError
{1}.symmetric_difference([1], [2])
# ---
# raises: TypeError
{1}.union([[]])
# ---
# raises: TypeError
{1}.intersection([[]])
# ---
# raises: TypeError
{1}.difference([[]])
# ---
# The operators need two sets.
# raises: TypeError
{1} | [2]
# ---
# raises: TypeError
[1] & {1}
# ---
# raises: TypeError
{1} - {1: 2}
# ---
# raises: TypeError
{1} + {2}
# ---
# raises: TypeError
s = {1}
s |= [2]
# ---
# raises: TypeError
s = {1}
s ^= 5
# ---
print({1}.__or__([1]), {1}.__rand__(1), {1}.__isub__([1]), {1, 2}.__rsub__({1, 5}))
# ---
s = t = {1, 2, 3}
s |= {4}
s &= {2, 3, 4}
s -= {2}
s ^= {4, 5}
print(sorted(s), s is t)
s &= s
print(sorted(s), s is t)
s |= s
print(sorted(s))
s ^= s
print(s)
s = {1}
s -= s
print(s)
# ---
s = {1, 2, 3}
print(s.update([4], "a"), s.update(), len(s), s.difference_update(["a"], {4}), sorted(s))
print(s.intersection_update([1, 2, 9], {1, 2}), sorted(s), s.intersection_update(), sorted(s))
print(s.symmetric_difference_update([2, 3]), sorted(s), s.symmetric_difference_update({1: 5}), s)
s.symmetric_difference_update(s)
print(s)
s = {1}
s.difference_update(s)
print(s)
# ---
# raises: TypeError
{1}.update(1)
# ---
# raises: TypeError
{1}.intersection_update(1)
# ---
# raises: TypeError
{1}.symmetric_difference_update()
# ---
# A frozenset has no operators that change it.
f = g = frozenset([1])
f |= {2}
print(sorted(f), g, type(f) is frozenset)
# ---
# The left operand decides about the type, and the result is never a subclass.
class S(set):
    pass


class F(frozenset):
    pass


s, f = S([1]), F([1])
for x in [s | {2}, s & s, s - s, s ^ {1}, s.union(), s.copy(), s.intersection(), s.difference(), {1} | s, s | f]:
    print(type(x) is set)
for x in [f | {2}, f & f, f - f, f ^ {1}, f.union(), f.copy(), f.intersection(), f.difference(), f | s]:
    print(type(x) is frozenset)
s |= {5}
print(type(s) is S)
# ---
# Which of two equal items a result has.
print({1} | {True}, {1} & {True}, {1, 2} & {True}, {1} & {True, 2}, {1} ^ {True, 2.0})
print({1}.intersection([True]), {1}.union([True]), {1, 2} - {2.0}, {True}.symmetric_difference([1, 5]))
# ---
a, b = {1, 2}, {1, 2, 3}
print(a == a, a == b, a != b, a == {2, 1}, a == frozenset(a), a == [1, 2], a == {1: 0, 2: 0})
print(a < b, a <= b, a > b, a >= b, a < a, a <= a, a > a, a >= a, b > a, b >= a)
print(a < {5, 6, 7}, a <= {1, 5}, {1, 5} >= a)
# ---
# raises: TypeError
{1} < [1]
# ---
# raises: TypeError
{1} >= 1
# ---
a = {1, 2}
print(a.issubset([1, 2, 3]), a.issubset({1}), a.issubset({1: 0, 2: 0}), a.issubset(iter([1])))
print(a.issuperset([1]), a.issuperset({1, 3}), a.issuperset([]), a.issuperset({5: 0}))
print(a.isdisjoint([3]), a.isdisjoint({2, 3}), a.isdisjoint(a), set().isdisjoint(set()))
e = set()
print(e.isdisjoint(e), a.isdisjoint({2: 0}), a.isdisjoint(iter([5, 1])))
# ---
# raises: TypeError
{1}.issubset(1)
# ---
# raises: TypeError
{1}.issuperset(1)
# ---
# raises: TypeError
{1}.isdisjoint(1)
# ---
# raises: TypeError
{1}.isdisjoint([[]])
# ---
# These stop as soon as they know the answer.
class Numbers:
    def __init__(self):
        self.next = 0

    def __iter__(self):
        return self

    def __next__(self):
        self.next += 1
        print("next", self.next)
        return self.next


print(sorted({1, 2}.intersection(Numbers())))
print({1, 2}.issubset(Numbers()), {2}.issuperset(Numbers()), {2}.isdisjoint(Numbers()))
# ---
# A subclass is read directly, without its `__iter__`.
class S(set):
    def __iter__(self):
        return iter([7])


s = S([1])
print(sorted({2} | s), sorted({2}.union(s)), set(s), {1} & s, {1} - s, s == {1}, list(s), s.issuperset([1]))
# ---
# `hash` does not depend on the order, and it is that of CPython.
print(hash(frozenset()), hash(frozenset([1])), hash(frozenset([1, 2])), hash(frozenset([2, 1])))
print(hash(frozenset([-1, -2])), hash(frozenset(range(100))), hash(frozenset([frozenset([1]), 2])))
print(hash(frozenset([1.0, True, 2])) == hash(frozenset([2.0, 1])))
# ---
# Neither do gaps in the table change it.
s = set(range(20))
for i in range(10):
    s.remove(i)
print(hash(frozenset(s)) == hash(frozenset(range(19, 9, -1))), frozenset(s) == set(range(10, 20)))
# ---
# raises: TypeError
hash(set())
# ---
d = {frozenset([1, 2]): "a", frozenset(): "b"}
print(d[frozenset([2, 1])], d[frozenset()], frozenset([1]) in d)
# ---
# A deep frozenset.
f = frozenset()
for i in range(500):
    f = frozenset([f])
print(hash(f) == hash(frozenset(f)), len(f))
# ---
# raises: RuntimeError
s = {1}
for x in s:
    s.add(x + 1)
# ---
# raises: RuntimeError
s = {1, 2}
for x in s:
    s.discard(x)
# ---
# The stored item is on the left side.
class Item:
    def __init__(self, name):
        self.name = name

    def __hash__(self):
        return 1

    def __eq__(self, other):
        print(self.name, "==", other.name)
        return True


s = {Item("stored")}
print(Item("wanted") in s, s.discard(Item("wanted")), s)
print({Item("a")} == {Item("b")}, len({Item("a")} | {Item("b")}), len({Item("a")} & {Item("b")}))
print(len({Item("a")} - {Item("b")}), len({Item("a")} ^ {Item("b")}))
print({Item("a")} <= {Item("b")}, {Item("a")}.isdisjoint({Item("b")}))
# ---
# `__eq__` that clears the set.
class Item:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        s.clear()
        return True


s = {Item()}
print(Item() in s, s)
s = {Item()}
s.add(Item())
print(len(s))
s = {Item()}
s.discard(Item())
print(s)
s = {Item()}
print(len(s | {Item()}), len(s))
# ---
# raises: KeyError
# type only
class Item:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        s.clear()
        return True


s = {Item()}
s.remove(Item())
# ---
# `&=` replaces the table while a lookup runs.
class Item:
    def __init__(self, name):
        self.name = name

    def __hash__(self):
        return 1

    def __eq__(self, other):
        global s
        if s:
            s &= set()
        return self.name is other.name


s = {Item("a"), 5}
print(Item("a") in s, s)
# ---
# raises: ZeroDivisionError
class Item:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        return 1 // 0


{Item(), Item()}
# ---
# A set can hold itself through an object.
class Box(frozenset):
    pass


class Item:
    pass


i = Item()
s = {i}
i.s = s
Item.__repr__ = lambda self: repr(self.s)
print(s)
# ---
# raises: RecursionError
# type only
class Item:
    def __hash__(self):
        return 1

    def __eq__(self, other):
        return {self} == {other}


{Item()} == {Item()}
# ---
s = set(range(1000))
s -= set(range(0, 1000, 2))
s.difference_update(range(11, 1000))
print(sorted(s), len(s))
while s:
    s.pop()
s.add(1)
print(s)
# ---
# raises: TypeError
set.add([], 1)
# ---
# raises: TypeError
{1}.pop(1)
# ---
# A loop that removes an item and adds it again ends.
s = {1}
for x in s:
    print(x)
    s.remove(x)
    s.add(x)
# ---
# raises: TypeError
{1}.__contains__()
# ---
# A subclass of frozenset with its own `__init__` can have keywords.
class F(frozenset):
    def __init__(self, items, name=None):
        self.name = name

f = F([1], name="x")
print(type(f).__name__, sorted(f), f.name)
print(sorted(F([1, 2])), F([1]).name)
print(sorted(frozenset.__new__(F, [3], a=1)))

class G(F):
    pass

print(sorted(G([4], name="y")), G([4], name="y").name)
# ---
class F(frozenset):
    def __init__(self, *args, **kwargs):
        print(args, kwargs)

print(len(F(items=[1])))
# ---
# So it can with its own `__new__`, which decides what it passes on.
class F(frozenset):
    def __new__(cls, items, name=None):
        return frozenset.__new__(cls, items)

print(sorted(F([1], name="x")))

class G(frozenset):
    def __new__(cls, items, name=None):
        return frozenset.__new__(cls, items, name=name)

    def __init__(self, items, name=None):
        self.name = name

print(sorted(G([1], name="x")), G([1], name="x").name)
# ---
# raises: TypeError
class F(frozenset):
    def __new__(cls, items, name=None):
        return frozenset.__new__(cls, items, name=name)

F([1], name="x")
# ---
# raises: TypeError
class F(frozenset):
    pass

F([1], name="x")
# ---
# raises: TypeError
class F(frozenset):
    __init__ = object.__init__

F([1], name="x")
# ---
# The keywords come before the number of arguments.
# raises: TypeError
class F(frozenset):
    pass

F([1], [2], a=1)
# ---
# raises: TypeError
class F(frozenset):
    def __init__(self, *args, **kwargs):
        pass

F([1], [2], a=1)
# ---
# raises: TypeError
frozenset([1], a=1)
# ---
# raises: TypeError
frozenset.__new__(frozenset, [1], a=1)
# ---
# An item that comes and goes in every step moves nothing.
for size in [1, 5, 7, 8, 9, 10, 20]:
    s = set(range(size))
    seen = []
    for x in s:
        seen.append(x)
        s.add("new")
        s.remove("new")
        s.add("new")
        s.discard("new")
    print(sorted(seen), len(s))
# ---
# Loops inside each other over one set do not disturb each other.
def paths(s, depth):
    if depth == 0:
        return 1
    n = 0
    for k in s:
        if k in [0, 3, 6]:
            s.add(100 + depth)
            n += paths(s, depth - 1)
            s.remove(100 + depth)
    return n

for size in [1, 4, 5, 6, 8, 12]:
    s = set(range(size))
    print(paths(s, 4), sorted(s))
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
                s = set(range(1000, 1000 + others))
                s.add(first)
                print(second in s, second in frozenset(s))
                s.add(second)
                print(first in s, second in s, len(s))
                s.discard(second)
                print(first in s, len(s))
