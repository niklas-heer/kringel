# `+` creates a new list.
a, b = [1, 2], [3]
c = a + b
c.append(4)
print(a, b, c, [] + [], a + a)
# ---
# `*` repeats, from both sides, and a negative number gives an empty list.
a = [1, "b"]
print(a * 3, 2 * a, a * 0, a * -1, [] * 5, a * True, [0] * 4, a * 1 is a)
# ---
# Repeating copies the references, not the items.
a = [[]] * 3
a[0].append(1)
print(a, a[0] is a[2])
# ---
# `+=` changes the list, so both names see it.
xs = [1]
ys = xs
xs += [2, 3]
print(xs, ys, xs is ys)
xs += (4,)
xs += "ab"
xs += range(2)
xs += {"k": 1}
xs += iter([5])
print(ys)
xs += xs
print(len(ys), xs is ys)
# ---
# `*=` changes the list too.
xs = [1, 2]
ys = xs
xs *= 3
print(ys, xs is ys)
xs *= 1
print(ys)
xs *= 0
print(ys, xs is ys)
xs *= 5
print(ys)
xs += [1]
xs *= -1
print(ys)
# ---
class Index:
    def __init__(self, number, name=""):
        self.number = number
        self.name = name

    def __index__(self):
        if self.name:
            print("index", self.name)
        return self.number


print([1] * Index(2), Index(3, "a") * [0])
xs = [1]
xs *= Index(2, "b")
print(xs)
# ---
# A subclass gives plain lists, but changes itself in place.
class Own(list):
    pass


x = Own([1, 2])
y = x
print(type(x + [3]), type(x * 2), type(2 * x), type(x[:]), type(x.copy()), type([0] + x))
x += [3]
x *= 2
print(type(x), x is y, y)
print([0] + x, x == [1, 2, 3, 1, 2, 3], x != [], x < [2])
# ---
# raises: TypeError
[1] + (2,)
# ---
# raises: TypeError
[1] + 1
# ---
# raises: TypeError
[1] * 1.5
# ---
# raises: TypeError
1.5 * [1]
# ---
# raises: TypeError
[1] * [2]
# ---
# raises: TypeError
[1] * "a"
# ---
# raises: TypeError
x = [1]
x += 5
# ---
# raises: TypeError
x = [1]
x += None
# ---
# raises: TypeError
x = [1]
x *= 1.5
# ---
# raises: TypeError
[1] - [1]
# ---
# raises: MemoryError
[0] * 2 ** 62
# ---
# raises: MemoryError
[0, 1] * 2 ** 62
# ---
# raises: OverflowError
[0] * 2 ** 63
# ---
# raises: OverflowError
[] * 2 ** 70
# ---
# raises: MemoryError
x = [0]
x *= 2 ** 62
# ---
# raises: OverflowError
x = [0]
x *= 2 ** 70
# ---
# Slices of a list.
x = [0, 1, 2, 3, 4, 5]
print(x[1:3], x[:2], x[4:], x[:], x[-2:], x[:-2], x[-3:-1], x[3:1], x[9:], x[:9], x[-9:2])
print(x[::2], x[1::2], x[::-1], x[4:1:-1], x[4:1:-2], x[::-2], x[1:4:-1], x[::9], x[::-9], x[5:0:-3])
print(x[2 ** 70:], x[-2 ** 70:2 ** 70], x[::2 ** 70], x[::-2 ** 70], x[2 ** 70:-2 ** 70:-1], x[True:None])
print(x[:] is x, [][:], [][::-1], [][1:2], x)
# ---
class Index:
    def __init__(self, number, name=""):
        self.number = number
        self.name = name

    def __index__(self):
        if self.name:
            print("index", self.name)
        return self.number


# The step comes first.
x = [0, 1, 2, 3, 4, 5]
print(x[Index(1, "a"):Index(5, "b"):Index(2, "c")], x[Index(-2)])
# ---
# `__index__` can change the list. The length after that counts.
class Clear:
    def __init__(self, number):
        self.number = number

    def __index__(self):
        x.clear()
        x.append("new")
        return self.number


x = [1, 2, 3]
print(x[Clear(0):5])
x = [1, 2, 3]
print(x[0:Clear(3)], x)
x = [1, 2, 3]
print(x[Clear(0)])
x = [1, 2, 3]
x[Clear(0):3] = [7, 8]
print(x)
x = [1, 2, 3]
del x[Clear(0):3]
print(x)
x = [1, 2, 3]
x[::Clear(2)] = [9]
print(x)
x = [1, 2, 3]
x.insert(Clear(2), 5)
print(x)
x = [1, 2, 3]
print(x.pop(Clear(0)), x)
# ---
# raises: ValueError
[1, 2][::0]
# ---
# raises: TypeError
[1, 2]["a":]
# ---
# raises: TypeError
[1, 2][:1.5]
# ---
# raises: TypeError
[1, 2][::[]]
# ---
# raises: TypeError
[1, 2][1.5]
# ---
# raises: TypeError
[1, 2][None]
# ---
# raises: TypeError
[1, 2][1, 2]
# ---
# raises: IndexError
[1, 2][2 ** 70]
# ---
# raises: IndexError
class Clear:
    def __index__(self):
        x.clear()
        return 0


x = [1, 2, 3]
x[Clear()]
# ---
# A slice can be replaced by any number of items.
x = [0, 1, 2, 3]
x[1:3] = ["a", "b", "c"]
print(x)
x[1:4] = []
print(x)
x[1:1] = (5, 6)
print(x)
x[3:1] = [7]
print(x)
x[:] = "xy"
print(x)
x[9:] = range(3)
print(x)
x[-1:] = {"k": 1}
print(x)
x[0:2:1] = iter([1])
print(x)
x[:0] = x
print(x)
x[1:2] = x
print(x)
# ---
# With a step, the number of items must stay the same.
x = [0, 1, 2, 3, 4]
x[::2] = "abc"
print(x)
x[::-1] = [1, 2, 3, 4, 5]
print(x)
x[::-1] = x
print(x)
x[3:0:2] = []
x[0:3:-1] = ()
x[-2::-2] = iter((8, 9))
print(x)
y = x
y[1::2 ** 70] = [0]
print(x)
# ---
class Index:
    def __init__(self, number, name=""):
        self.number = number
        self.name = name

    def __index__(self):
        if self.name:
            print("index", self.name)
        return self.number


class Items:
    def __iter__(self):
        print("iter")
        return iter([7, 8])


x = [1, 2, 3]
x[Index(0, "a"):Index(1, "b"):Index(1, "c")] = Items()
print(x)
# ---
# The new items can change the list while they are read.
class Items:
    def __iter__(self):
        x.clear()
        return iter([7, 8])


x = [1, 2, 3]
x[1:2] = Items()
print(x)
x = [1, 2, 3]
x[2:] = Items()
print(x)
# ---
# Deleting slices.
x = list(range(10))
del x[1:3]
print(x)
del x[::3]
print(x)
del x[::-2]
print(x)
del x[4:1]
print(x)
del x[5:]
print(x)
del x[-1:]
print(x)
y = x
del x[:]
print(x, y is x)
x = list(range(10))
del x[8:2:-3]
print(x)
del x[1::2 ** 70]
print(x)
# ---
# raises: TypeError
x = [1, 2]
x[0:1] = 5
# ---
# raises: TypeError
x = [1, 2]
x[::2] = 5
# ---
# raises: ValueError
x = [1, 2, 3]
x[::2] = [1]
# ---
# raises: ValueError
x = [1, 2, 3]
x[::2] = [1, 2, 3]
# ---
# raises: ValueError
x = [1, 2, 3]
x[3:0:2] = [1]
# ---
# raises: ValueError
x = [1, 2, 3]
x[0:3:-1] = [1]
# ---
# raises: ValueError
x = [1, 2, 3]
x[::0] = 5
# ---
# raises: ValueError
x = [1, 2, 3]
del x[::0]
# ---
# raises: TypeError
x = [1, 2, 3]
x["a":] = [1]
# ---
# raises: TypeError
x = [1, 2, 3]
del x[:"a"]
# ---
# raises: TypeError
x = [1, 2, 3]
x["a"] = 1
# ---
# raises: TypeError
x = [1, 2, 3]
del x[1.5]
# ---
# raises: IndexError
x = [1, 2, 3]
x[-4] = 1
# ---
# raises: IndexError
x = [1, 2, 3]
x[2 ** 70] = 1
# ---
# raises: ValueError
class Items:
    def __iter__(self):
        x.clear()
        return iter([7])


x = [1, 2, 3]
x[2::3] = Items()
# ---
# `extend` with all kinds of iterables.
x = [1]
print(x.extend([2]), x)
x.extend((3,))
x.extend("é")
x.extend({"k": 1})
x.extend(range(2))
x.extend([])
x.extend(x)
print(x)
# ---
# A subclass that extends itself reads all items first. Otherwise it would never end.
class Own(list):
    def __iter__(self):
        return iter(["wrong"])


x = Own([1, 2])
x.extend(x)
x += x
print(len(x), x)
y = [0]
y.extend(x)
print(y, list(x), [*x])


class Plain(list):
    pass


x = Plain([1, 2])
x.extend(x)
x += x
print(x)
# ---
# `insert` takes every position.
x = [1, 2, 3]
print(x.insert(0, "a"), x.insert(2, "b"), x.insert(-1, "c"), x.insert(100, "d"), x.insert(-100, "e"), x)
x = []
x.insert(5, 1)
x.insert(-5, 0)
x.insert(True, 2)
print(x)
# ---
# `pop` from both ends and in between.
x = [1, 2, 3, 4, 5, 6]
print(x.pop(), x.pop(0), x.pop(-2), x.pop(1), x)
print(x.pop(-2), x.pop(False), x)
# ---
# `remove` takes only the first one.
x = [1, 2, 1.0, "a", None, True]
print(x.remove(1), x)
x.remove(True)
print(x)
x.remove("a")
x.remove(None)
print(x)
# ---
# `index` and `count` compare with `==`.
x = [1, 2, 1.0, "a", True, "é", None, [1], (1,), 2 ** 70]
print(x.index(1), x.index(1, 1), x.index(1, -7), x.index(2, 0, 5), x.index("a"), x.index("é"), x.index(None))
print(x.index([1]), x.index((True,)), x.index(2 ** 70), x.index(1, -100, 100), x.index(1, 3, 2 ** 70), x.index(1, -2 ** 70))
print(x.count(1), x.count("a"), x.count("b"), x.count([1.0]), x.count(2 ** 70), [].count(1), x.count(2.0))
# ---
# `clear`, `copy` and `reverse`.
x = [1, [2], 3]
y = x.copy()
print(y, y is x, y[1] is x[1])
print(x.reverse(), x)
print(x.clear(), x, y)
x.reverse()
x.clear()
print(x, x.copy())
y.pop()
y.reverse()
print(y)
# ---
class Index:
    def __init__(self, number, name=""):
        self.number = number
        self.name = name

    def __index__(self):
        if self.name:
            print("index", self.name)
        return self.number


x = [1, 2, 3, 4]
print(x.pop(Index(1, "pop")), x.insert(Index(0, "insert"), 0), x.index(4, Index(-1, "start"), Index(9, "stop")), x)
# ---
# raises: TypeError
[1].extend(5)
# ---
# raises: TypeError
[1].extend()
# ---
# raises: TypeError
[1].extend([], [])
# ---
# raises: TypeError
[1].insert("a", 1)
# ---
# raises: TypeError
[1].insert(1)
# ---
# raises: OverflowError
[1].insert(2 ** 70, 1)
# ---
# raises: TypeError
[1].insert(None, 1)
# ---
# raises: IndexError
[].pop()
# ---
# raises: IndexError
[].pop(3)
# ---
# raises: IndexError
[1].pop(1)
# ---
# raises: IndexError
[1].pop(-2)
# ---
# raises: OverflowError
[1].pop(-2 ** 70)
# ---
# raises: TypeError
[1].pop(None)
# ---
# raises: TypeError
[1].pop("a")
# ---
# raises: TypeError
[1].pop(1, 2)
# ---
# raises: ValueError
[1].remove(2)
# ---
# raises: TypeError
[1].remove()
# ---
# raises: ValueError
[1].index(2)
# ---
# raises: ValueError
["a"].index("é\n")
# ---
# raises: ValueError
[1, 2].index(1, 1)
# ---
# raises: ValueError
[1, 2].index(2, 0, -1)
# ---
# raises: ValueError
[1].index([[]])
# ---
# raises: ValueError
[1].index(1, 2 ** 70)
# ---
# raises: TypeError
[1].index()
# ---
# raises: TypeError
[1].index(1, None)
# ---
# raises: TypeError
[1].index(1, 0, "a")
# ---
# raises: TypeError
[1].index(1, 0, 1, 2)
# ---
# raises: TypeError
[1].count()
# ---
# raises: TypeError
[1].count(1, 2)
# ---
# raises: TypeError
[1].copy(1)
# ---
# raises: TypeError
[1].clear(1)
# ---
# raises: TypeError
[1].reverse(1)
# ---
# raises: TypeError
[1].append(object=1)
# ---
# raises: TypeError
list.append(5, 1)
# ---
# raises: TypeError
list.pop()
# ---
# raises: AttributeError
[1].push(1)
# ---
# raises: TypeError
list(iterable=[1])
# ---
# `__init__` starts again.
x = [1, 2]
y = x
print(x.__init__(), y)
x.__init__("ab")
print(y)
x.__init__([3])
print(y)
# ---
# `reversed` follows a list that grows, and ends for good.
x = [1, 2, 3]
i = reversed(x)
print(iter(i) is i, next(i))
x.append(4)
print(next(i), list(i), list(i))
i = reversed(x)
x.pop()
print(list(i))
x.append(5)
print(list(i), list(reversed([])), type(i), list(x.__reversed__()))
# ---
# `reversed` of a shorter list ends.
x = [1, 2, 3, 4]
for item in reversed(x):
    print(item)
    x.pop()
    x.pop()
# ---
# Iteration through `__getitem__`, in everything that takes an iterable.
class Squares:
    def __init__(self, count):
        self.count = count

    def __getitem__(self, index):
        print("get", index)
        return [0, 1, 4, 9, 16][:self.count][index]


x = [5]
x.extend(Squares(2))
x += Squares(1)
x[1:1] = Squares(2)
print(x, list(Squares(3)), tuple(Squares(1)), sorted(Squares(3), reverse=True), 4 in Squares(4), 5 in Squares(1))
a, *b = Squares(3)
print(a, b)
# ---
# Changing a list during a loop.
x = [1, 2, 3, 4]
for item in x:
    print(item)
    x.remove(item)
print(x)
x = [1, 2]
for item in x:
    if len(x) < 6:
        x.insert(0, item)
print(x)
# ---
# A list that contains itself.
a = [1]
a.append(a)
print(a, a[1] is a, a.index(a), a.count(a), a in a, a == a, len(a[1][1]))
b = [a, a]
print(b)
t = (a,)
a.append(t)
print(a, t)
d = {"a": a}
a[0] = d
print(a, d)
a.append(slice(a))
print(a)
# ---
# raises: RecursionError
a = [1]
a.append(a)
b = [1]
b.append(b)
a == b
# ---
# raises: RecursionError
a = []
a.append(a)
a < a[:]
b = []
b.append(b)
a < b
# ---
# raises: RecursionError
a = []
b = (a,)
a.append(b)
c = []
d = (c,)
c.append(d)
b == d
# ---
# raises: RecursionError
a = []
b = []
a.append({1: a})
b.append({1: b})
a == b
# ---
# raises: RecursionError
a = []
b = []
a.append(a)
b.append(b)
a.index(b)
# ---
# raises: RecursionError
a = []
b = []
a.append(a)
b.append(b)
sorted([a, b])
# ---
# `__eq__` can change the list during a search.
class Changes:
    def __init__(self, answer, change):
        self.answer = answer
        self.change = change

    def __eq__(self, other):
        self.change()
        return self.answer


x = [1, 2, 3]
x[0] = Changes(False, lambda: x.clear())
print(9 in x, x)
x = [1, 2, 3]
x[0] = Changes(False, lambda: x.pop())
print(3 in x, len(x))
x = [1, 2, 3]
x[0] = Changes(False, lambda: x.clear())
print(x.count(9), x)
x = [1, 2, 3]
x[0] = Changes(False, lambda: x.append(9) if len(x) < 5 else None)
print(x.index(9), len(x))
x = [1, 2, 3]
x[0] = Changes(True, lambda: x.clear())
print(x.remove(9), x)
x = [1, 2, 3]
x[0] = Changes(True, lambda: x.insert(0, 0))
print(x.remove(9), len(x), x[1:])
x = [1, 2, 3]
x[0] = Changes(True, lambda: x.clear())
print(x.index(9), x)
# ---
# The item of the list is on the left.
class Left:
    def __eq__(self, other):
        print("left", type(other) is Right)
        return False


class Right:
    def __eq__(self, other):
        print("right", other)
        return other == 2


x = [1, Left(), 2]
print(x.count(Right()), Right() in x, x.index(Right()), Left() in (1, 2))
# ---
# An `__eq__` that gives something other than a boolean.
class Odd:
    def __eq__(self, other):
        return [other] if other else []


print(1 in [Odd()], 0 in [Odd()], [Odd()].index(5), [Odd()].count(0))
# ---
# raises: ValueError
class Clear:
    def __eq__(self, other):
        x.clear()
        return False


x = [Clear(), 1]
x.index(1)
# ---
# raises: ValueError
class Clear:
    def __eq__(self, other):
        x.clear()
        return False


x = [Clear(), 1]
x.remove(1)
# ---
# raises: ZeroDivisionError
class Bad:
    def __eq__(self, other):
        return 1 // 0


print([1, 2].count(2))
[Bad()].count(1)
# ---
# Searches with numbers and texts of all kinds.
x = [1, "a", 2.0, True, "é", 2 ** 70, None, b"a", 0, "", "abab"]
print(1 in x, 2 in x, 3 in x, 1.0 in x, False in x, 2 ** 70 in x, 2 ** 70 + 1 in x, -1 in x)
print("a" in x, "é" in x, "e" in x, "" in x, "ab" in x, b"a" in x, None in x, [] in x)
print("a" in ["b", "a"], "a" in ("b", "c"), 5 in (1, 2, 5), 5 in list(range(5)), 4 in list(range(5)))
# ---
# Subclasses of `int` and `str` compare with their own method.
class Number(int):
    def __eq__(self, other):
        print("number", other)
        return other == 7

    __hash__ = None


class Text(str):
    def __eq__(self, other):
        print("text", other)
        return True


print(7 in [Number(1), 7], Number(1) in [2, 7], "a" in [Text("b")], Text("a") in ["b"], [Number(1)] == [1])
# ---
# `sort` changes the list and returns nothing.
x = [3, 1, 2]
y = x
print(x.sort(), x, x is y)
x.sort(reverse=True)
print(x)
x.sort(key=None, reverse=False)
print(x, sorted(x, key=None))
x = []
x.sort()
x.sort(key=len, reverse=True)
print(x)
# ---
# Sorting all kinds of values.
print(sorted(["b", "a", "", "é", "ab", "Z", "中", "😀"]), sorted([2.5, 1, -1.5, True, 2 ** 70, -2 ** 70, 0.0]))
print(sorted([(2, "a"), (1, "b"), (1, "a"), (1,)]), sorted([[3], [1, 2], [], [1]]), sorted([b"b", b"a"]))
print(sorted([3, 1, 2 ** 65, -5, 2 ** 65 - 1]), sorted([False, True, False]), sorted("hello world"))
# ---
# Equal items keep their order, in both directions.
x = [(1, "a"), (0, "b"), (1, "c"), (0, "d"), (1, "e")]
print(sorted(x, key=lambda pair: pair[0]))
print(sorted(x, key=lambda pair: pair[0], reverse=True))
print(sorted([1.0, True, 1, 0, False, 0.0]), sorted([1.0, True, 1, 0, False, 0.0], reverse=True))
# ---
# Stability across all three sort paths (integer key, text key, Python comparison), in both directions.
class Key:
    def __init__(self, value):
        self.value = value

    def __lt__(self, other):
        return self.value < other.value


want_asc = [i for r in range(3) for i in range(r, 70, 3)]
want_desc = [i for r in (2, 1, 0) for i in range(r, 70, 3)]
for make_key in (lambda i: i % 3, lambda i: str(i % 3), lambda i: Key(i % 3)):
    a = [(make_key(i), i) for i in range(70)]
    a.sort(key=lambda p: p[0])
    b = [(make_key(i), i) for i in range(70)]
    b.sort(key=lambda p: p[0], reverse=True)
    print([p[1] for p in a] == want_asc, [p[1] for p in b] == want_desc)
# ---
# Keys of all kinds.
x = ["ccc", "a", "BB", "dddd", ""]
x.sort(key=len)
print(x)
x.sort(key=len, reverse=True)
print(x)
print(sorted([3, -1, 2, -4], key=lambda n: n * n), sorted([1, 2, 3], key=lambda n: -n / 2 if False else (n % 2, -n)))
print(sorted([5, 3, 4], key=lambda n: str(n)), sorted([3, 1, 2], key=lambda n: 0), sorted([3, 1, 2], key=lambda n: n + 0.5))
print(sorted({"b": 1, "a": 2}, key={"b": 1, "a": 2}.__getitem__))
# ---
# A key function in Rust that goes through an iterable.
xs = [[3, 1], [2], [3], [], [2, 9]]
xs.sort(key=tuple)
print(xs)
xs.sort(key=list, reverse=True)
print(xs)
print(sorted([range(3), range(1), range(2, 4)], key=list), sorted(["ba", "ab", "b"], key=tuple))
print(sorted([[2, 1], [1, 3], [3, 0]], key=sorted))
# ---
# The key is asked once for each item, in their order.
def key(item):
    print("key", item)
    return -item


print(sorted([2, 3, 1], key=key), sorted([2, 3, 1], key=key, reverse=True), sorted([5], key=key))
# ---
# `sort` uses only `<`, and in the order of CPython.
class Item:
    def __init__(self, number):
        self.number = number

    def __lt__(self, other):
        print(self.number, "<", other.number)
        return self.number < other.number


x = [Item(5), Item(1), Item(4), Item(1), Item(3), Item(9), Item(2)]
x.sort()
print([item.number for item in x])
x.sort()
x.sort(reverse=True)
print([item.number for item in x])
print([item.number for item in sorted([Item(1), Item(2)], key=lambda item: Item(-item.number))])
# ---
# Only `__gt__` is enough, because `<` asks the other side.
class Item:
    def __init__(self, number):
        self.number = number

    def __gt__(self, other):
        return self.number > other.number


print([item.number for item in sorted([Item(3), Item(1), Item(2)])])
# ---
# Wrong comparisons give some order, and no item gets lost.
class Wrong:
    count = 0

    def __init__(self, number):
        self.number = number

    def __lt__(self, other):
        Wrong.count = (Wrong.count * 7 + 3) % 101
        return Wrong.count % 3 == 0


def numbers(items):
    return sorted([item.number for item in items])


for count in [2, 3, 10, 63, 64, 65, 200, 1000]:
    x = [Wrong(number) for number in range(count)]
    x.sort()
    print(numbers(x) == list(range(count)), numbers(sorted(x, reverse=True)) == list(range(count)))


class Always(Wrong):
    def __lt__(self, other):
        return True


for count in [2, 10, 63, 64, 500]:
    x = [Always(number) for number in range(count)]
    x.sort()
    print(numbers(x) == list(range(count)))
# ---
# Long lists with runs in both directions.
def check(items):
    x = sorted(items)
    y = sorted(items, key=lambda item: (item // 3, 0))
    z = sorted(items, key=lambda item: item + 0.5, reverse=True)
    return (
        x == sorted(items, key=lambda item: (item,)),
        [item // 3 for item in y] == [item // 3 for item in x],
        z == x[::-1],
        len(x) == len(y) == len(items),
    )


number, random = 7, []
for _ in range(700):
    number = (number * 1103515245 + 12345) % 2 ** 31
    random.append(number % 1000)
print(check(random), check(list(range(300))), check(list(range(300, 0, -1))), check(list(range(90)) + list(range(200, 0, -1)) + random[:70]))
# ---
# The list is empty while it is sorted.
x = [2, 3, 1]


def key(item):
    print(x, len(x))
    return item


x.sort(key=key)
print(x)
# ---
# Changes that change nothing are allowed.
x = [2, 3, 1]
x.sort(key=lambda item: x.clear() or item)
x.sort(key=lambda item: x.reverse() or item)
x.sort(key=lambda item: x.extend([]) or item)
x.sort(key=lambda item: x.sort() or item)
x.sort(key=lambda item: x.sort(key=len) or item)
x.sort(key=lambda item: x.__init__() or item)
x.sort(key=lambda item: x.__iadd__(()) or item)
x.sort(key=lambda item: x.__imul__(3) or item)
x.sort(key=lambda item: x.__setitem__(slice(0, 0), []) or item)
x.sort(key=lambda item: x.__delitem__(slice(0, 5)) or item)
x.sort(key=lambda item: x.copy() or item)
x.sort(key=lambda item: x.extend(iter([])) or item)
x.sort(key=lambda item: x.__setitem__(slice(0, 5, 2), "") or item)
print(x)
# ---
# raises: ValueError
x = [2, 3, 1]
x.sort(key=lambda item: x.append(1) or item)
# ---
# raises: ValueError
x = [2, 3, 1]
x.sort(key=lambda item: x.insert(0, 1) or item)
# ---
# raises: ValueError
x = [2, 3, 1]
x.sort(key=lambda item: x.extend([1]) or item)
# ---
# raises: ValueError
x = [2, 3, 1]
x.sort(key=lambda item: x.__init__([1]) or item)
# ---
# raises: ValueError
x = [2, 3, 1]
x.sort(key=lambda item: x.__setitem__(slice(0, 0), [1]) or item)
# ---
# raises: ValueError
def key(item):
    x.append(1)
    x.pop()
    return item


x = [2, 3, 1]
x.sort(key=key)
# ---
# raises: ValueError
def key(item):
    x.append(1)
    x.clear()
    return item


x = [2, 3, 1]
x.sort(key=key)
# ---
# raises: ValueError
def key(item):
    x.append(1)
    del x[0]
    return item


x = [2, 3, 1]
x.sort(key=key)
# ---
# raises: ValueError
def key(item):
    x.append(1)
    x.remove(1)
    return item


x = [2, 3, 1]
x.sort(key=key)
# ---
# raises: ValueError
def key(item):
    x.append(1)
    del x[:]
    return item


x = [2, 3, 1]
x.sort(key=key)
# ---
# raises: ValueError
def key(item):
    x.append(1)
    x[:] = []
    return item


x = [2, 3, 1]
x.sort(key=key)
# ---
# raises: ValueError
def key(item):
    global x
    x.append(1)
    x *= 0
    return item


x = [2, 3, 1]
x.sort(key=key)
# ---
# raises: ValueError
class Item:
    def __lt__(self, other):
        x.append(1)
        return False


x = [Item(), Item()]
x.sort()
# ---
# raises: ZeroDivisionError
def key(item):
    x.append(1)
    1 // (item - 1)
    return item


x = [2, 3, 1]
x.sort(key=key)
# ---
# raises: TypeError
[1, "a"].sort()
# ---
# raises: TypeError
["a", 1].sort()
# ---
# raises: TypeError
[1, None].sort()
# ---
# raises: TypeError
["a", 1].sort(reverse=True)
# ---
# raises: TypeError
[{}, {}].sort()
# ---
# raises: TypeError
[(1, {}), (1, {1: 1})].sort()
# ---
# raises: TypeError
[1].sort(key=5)
# ---
# raises: TypeError
[1].sort(len)
# ---
# raises: TypeError
[1].sort(cmp=len)
# ---
# raises: TypeError
sorted([1, 2], key=len)
# ---
# raises: TypeError
sorted([1], len)
# ---
# raises: ZeroDivisionError
class No:
    def __bool__(self):
        return 1 // 0 == 0


[2, 1].sort(reverse=No())
# ---
# `reverse` can be anything that has a truth.
x = [1, 3, 2]
for reverse in [1, 0, "a", "", None, [], [0], 2 ** 70, 1.5]:
    x.sort(reverse=reverse)
    print(x)
# ---
# raises: RecursionError
def key(item):
    return sorted([1, 2], key=key)


sorted([1, 2], key=key)
# ---
# raises: RecursionError
class Item:
    def __lt__(self, other):
        return [Item(), Item()].sort()


[Item(), Item()].sort()
# ---
# raises: RecursionError
class Item:
    def __eq__(self, other):
        return [Item()].index(5)


[Item()].index(5)
# ---
# A list with `nan`, which is neither smaller nor larger.
nan = 1e400 - 1e400
print(sorted([3, nan, 1, 2.5, nan, 0]), sorted([nan, 2, 1]), sorted([2, 1, nan], reverse=True))
x = [nan, 5.5, 1.5] * 100
x.sort()
print(len(x), x.count(1.5), x.count(5.5))
# ---
# raises: TypeError
x = range(2)
x *= [1]
# ---
# raises: TypeError
x = {}
x *= [1]
# ---
# raises: TypeError
x = None
x *= [1]
# ---
# raises: TypeError
x = {1}
x *= [1]
# ---
# raises: TypeError
x = frozenset()
x *= [1]
# ---
# raises: TypeError
x = {}.keys()
x *= [1]
# ---
# raises: TypeError
x = {}.values()
x *= [1]
# ---
# raises: TypeError
x = {}.items()
x *= [1]
# ---
# raises: TypeError
x = type(1).__dict__
x *= [1]
# ---
# CPython asks for the length before it reads all items, and keeps some of its errors.
class A:
    def __init__(self, length): self.length = length
    def __iter__(self): print("iter"); return iter([1, 2])
    def __len__(self): print("len"); return self.length
def f(*items): return items
a, x = A(2), [0]
x.extend(a)
x += a
print(x, list(a), tuple(a), sorted(a), [*a], (*a,), f(*a), f(0, *a))
x[:1] = a
print(x, {*a}, set(a), list(map(str, a)), [y for y in a])
print(list(A("text")), tuple(A(1.5)), sum(a), max(a))
# ---
# raises: ValueError
class A:
    def __iter__(self): return iter([1, 2])
    def __len__(self): return -1
print([x for x in A()])
list(A())
# ---
# raises: MemoryError
class A:
    def __iter__(self): return iter([1, 2])
    def __len__(self): return 2**62
print(set(A()))
tuple(A())
# ---
# raises: OverflowError
class A:
    def __iter__(self): return iter([1, 2])
    def __len__(self): return 2**70
[*A()]
# ---
# raises: ZeroDivisionError
class A:
    def __iter__(self): print("iter"); return iter([1, 2])
    def __len__(self): return 1 // 0
sorted(A())
# ---
# An iterator over `__getitem__` asks its object, until it ends.
class A:
    def __getitem__(self, key): print("item", key); return "ab"[key]
    def __len__(self): print("len"); return 2
class B:
    def __iter__(self): return iter(A())
x = []
x[:] = A()
x[::-1] = A()
x.extend(iter(A()))
x += reversed(A())
print(x, list(iter(A())), tuple(iter(A())), sorted(iter(A())), list(B()))
print("-".join(A()), sorted({*A()}), list(map(str, A())), list(zip(A(), iter(A()))))
i = iter(A())
print(next(i), list(i), list(i))
# ---
# raises: ZeroDivisionError
class A:
    def __getitem__(self, key): print("item", key); return "ab"[key]
    def __len__(self): return 1 // 0
print([x for x in A()])
list(iter(A()))
# ---
# `__len__` changes the list that grows.
class A:
    def __iter__(self): x.append("iter"); return iter(x[:])
    def __len__(self): x.clear(); x.append("len"); return 5
x = [1]
x.extend(A())
print(x)
# ---
# The class gets its `__len__` in `__iter__`.
def add_to(x):
    class A:
        def __iter__(self):
            A.__len__ = lambda self: print("len") or 2
            return iter([1, 2])
    x += A()
    return x
print(add_to([]), add_to([3]))
# ---
# A subclass that extends itself is asked for an iterator, and not for its length.
class L(list):
    __len__ = lambda self: 1 // 0


x = L("ab")
x.extend(x)
x += x
print(list.__len__(x), list(iter(x)))


class Loud(list):
    def __iter__(self):
        print("iter")
        return iter("xyz")


y = Loud([1])
y.extend(y)
y += y
print(list.__len__(y), y)


class Silent(list):
    __iter__ = None


print(Silent([1, 2]))
# ---
# raises: TypeError
class Silent(list):
    __iter__ = None


z = Silent([1, 2])
z.extend(z)
