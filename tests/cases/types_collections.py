# Items of a list, from both ends.
x = [1, 2, 3]
print(x[0], x[-1], x[True])
x[0] = "a"
x[-1] = "c"
print(x)
del x[1]
print(x)
# ---
# raises: IndexError
[1, 2][2]
# ---
# raises: IndexError
[1, 2][-3]
# ---
# raises: IndexError
x = []
x[0] = 1
# ---
# raises: IndexError
x = []
del x[0]
# ---
# raises: TypeError
[1]["a"]
# ---
# raises: IndexError
(1,)[1]
# ---
# raises: TypeError
(1,)[None]
# ---
# raises: TypeError
x = (1,)
x[0] = 2
# ---
# Characters of a string, also outside of ASCII.
x = "aé中😀"
print(x[0], x[1], x[2], x[3], x[-1], len(x))
# ---
# raises: IndexError
"abc"[3]
# ---
# raises: TypeError
"abc"["a"]
# ---
# raises: TypeError
x = "abc"
x[0] = "d"
# ---
# Bytes have numbers as items.
print(b"abc"[0], b"abc"[-1], len(b"abc"))
# ---
# raises: IndexError
b"abc"[3]
# ---
# An index can be an object with `__index__`.
class Two:
    def __index__(self):
        return 2


print([1, 2, 3][Two()], (1, 2, 3)[Two()], "abc"[Two()], b"abc"[Two()])
# ---
# Equal numbers are the same key, and the first key stays.
d = {1: "int"}
d[1.0] = "float"
d[True] = "bool"
print(d, len(d), 1.0 in d, hash(1) == hash(1.0) == hash(True))
# ---
# A new value does not move a key, but a deleted key comes back at the end.
d = {"a": 1, "b": 2, "c": 3}
d["a"] = 4
del d["b"]
d["b"] = 5
print(d)
# ---
# raises: KeyError
{}["a"]
# ---
# raises: KeyError
{}[(1, 2)]
# ---
# raises: KeyError
d = {}
del d[1]
# ---
# raises: TypeError
{[]: 1}
# ---
# raises: TypeError
{}[{}]
# ---
# raises: TypeError
{([],)}
# ---
# A key can have its own hash and equality.
class Key:
    def __init__(self, number):
        self.number = number

    def __hash__(self):
        return 5

    def __eq__(self, other):
        print("compare", self.number, other.number)
        return self.number == other.number


a = Key(1)
d = {a: "a", Key(2): "b"}
print(d[a], d[Key(2)], Key(3) in d)
# ---
# `in` for all containers.
print(1 in [1], 2 in [1], 1.0 in (1,), "a" in {"a": 1}, 1 in {1}, 5 in range(9), 9 in range(9))
print("b" in "abc", "" in "", "ac" in "abc", b"b" in b"abc", 98 in b"abc")
# ---
# raises: TypeError
1 in "abc"
# ---
# raises: TypeError
[] in {1}
# ---
# `in` for the views of a dictionary.
d = {"a": 1}
print("a" in d.keys(), 1 in d.values(), ("a", 1) in d.items(), ("a", 2) in d.items(), "a" in d.items())
# ---
# Containers compare their items.
print([1, 2] == [1.0, 2], [1] == (1,), (1, 2) == (1, 2), [1] == [1, 2], [] != [])
print({1: 2, 3: 4} == {3: 4, 1: 2}, {1: 2} == {1: 3}, {1, 2} == {2, 1}, {1} == frozenset([1]))
print("a" == b"a", b"a" == b"a", 1 == "1", None == 0)
# ---
# The first items that differ give the order.
print([1, 2] < [1, 3], [1] < [1, 0], (2,) > (1, 5), [] <= [], "a" < "b", "Z" < "a", b"a" < b"b")
# ---
# raises: TypeError
[1] < ["a"]
# ---
# raises: TypeError
[1] < (1,)
# ---
# raises: TypeError
{} < {}
# ---
# The same object is equal to itself in a container.
class Never:
    def __eq__(self, other):
        return False


x = Never()
print([x] == [x], x in [x], x == x)
# ---
# Integers and floats compare exactly.
print(2 ** 53 + 1 == 9007199254740992.0, 2 ** 53 == 9007199254740992.0, 2 ** 100 > 1e30, 1 < 1.5, 2 > 1.5)
# ---
# What counts as false.
for value in [0, 0.0, "", b"", [], (), {}, set(), range(0), None, False, 1, 0.5, " ", [0], (0,), {0: 0}, {0}, range(1)]:
    if value:
        print("true", value)
    else:
        print("false", value)
# ---
# A range can be too long for `len`, but it is still true.
# raises: OverflowError
x = range(2 ** 100)
if x:
    print("true")
len(x)
# ---
# Every built-in type without arguments.
print(int(), float(), bool(), str(), bytes(), list(), tuple(), dict(), set(), frozenset())
# ---
# Every collection from one iterable.
print(list("ab"), tuple([1, 2]), set([1, 1]), frozenset("aa"), dict([(1, 2), [3, 4], "ab"]))
print(dict({1: 2}), list({1: 2}), list(range(3)), tuple(b"ab"))
# ---
# raises: TypeError
list(5)
# ---
# raises: TypeError
dict([1])
# ---
# raises: ValueError
dict([(1, 2, 3)])
# ---
# raises: TypeError
list(1, 2)
# ---
# A copy is a new object, but a tuple is its own copy.
x, y = [1], (1,)
print(list(x) is x, tuple(y) is y)
# ---
# Displays with stars.
x, d = [1, 2], {"a": 1}
print([0, *x, *"ab"], (*x, 3), {**d, "b": 2, **{"a": 5}}, len({*x, 1}))
# ---
# raises: TypeError
[*5]
# ---
# raises: TypeError
{**5}
# ---
# `sorted` for integers and strings.
print(sorted([3, 1, 2]), sorted("banana"), sorted({"b": 1, "a": 2}), sorted([1, 3, 2], reverse=True))
# ---
# Equal items keep their order.
print(sorted([True, 1, 0, False]), sorted([True, 1, 0, False], reverse=True))
# ---
# `append` returns nothing.
x = []
print(x.append(1), x)
# ---
# raises: TypeError
[].append()
