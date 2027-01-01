# The text of simple values.
print(1, -5, 2 ** 100, 1.0, -0.5, 1e16, 1e-5, 0.1, True, False, None)
# ---
# `repr` chooses the quotes by the content.
print(repr("a"), repr("it's"), repr('say "x"'), repr('it\'s "x"'))
# ---
# `repr` escapes characters that nobody can see.
print(repr("a\n\t\r\\\x00\x7f\xa0\xad\u200b\ue000\U0001f600é中"))
# ---
# A mark that changes the character before it is shown.
print(len(repr("e\u0301")), len(repr("\u0301")))
# ---
# `str` in a container shows the `repr` of the items.
print(["a", 1.5, None], ("b",), (), (1, 2), {"k": "v"}, {3})
# ---
# `bytes` show everything outside of ASCII as numbers.
print(b"abc\x00\xff\n\t\\", b"it's", b'say "it\'s"')
# ---
# A list inside of itself.
x = [1]
x.append(x)
print(x)
# ---
# A dictionary inside of itself.
x = {}
x[1] = x
x["list"] = [x]
print(x)
# ---
# Empty containers.
print([], (), {}, set(), frozenset(), "", b"", range(0))
# ---
# Ranges leave out a step of 1.
print(range(3), range(1, 3), range(1, 9, 2), range(1, 3, 1))
# ---
# The views of a dictionary.
d = {"a": 1, "b": [2]}
print(d.keys(), d.values(), d.items())
# ---
# A frozenset and a subclass of `set` show their class.
class Tags(set):
    pass


class Names(frozenset):
    pass


print(frozenset([1]), Tags([1]), Names(["a"]), Tags())
# ---
# Subclasses of the other containers look like their base.
class Items(list):
    pass


class Table(dict):
    pass


class Pair(tuple):
    pass


print(Items([1]), Table({1: 2}), Pair([1, 2]))
# ---
# The same inside of other collections, also with itself inside and with its own `__repr__`.
class Items(list):
    pass


class Named(Items):
    def __repr__(self):
        return f"Named{list.__repr__(self)}"


class Word(str):
    pass


items = Items([1, Word("a")])
print([items], {1: items}, (Items(),), Items([items, Named([items])]))
items[0] = items
items[1] = Named([items])
print(items, [items])
# ---
# The class can have its own `__repr__`, also inside of a list.
class Point:
    def __repr__(self):
        return "Point()"


print([Point()], (Point(),), {1: Point()}, {Point(): 1})
# ---
# An error in a `__repr__` leaves the list usable.
# raises: ZeroDivisionError
class Bad:
    def __repr__(self):
        return 1 // 0


print([1, Bad()])
# ---
# `__repr__` must return a string.
# raises: TypeError
class Bad:
    def __repr__(self):
        return 5


print([Bad()])
# ---
# An item empties its collection while it is shown. Only a list then looks empty.
x = []
class A:
    def __init__(self, inside): self.inside = inside
    def __repr__(self): self.inside.clear(); return repr(self.inside)
class L(list): pass
for x in ([], L()): x.append(A(x)); print(x, x)
d = {}
d[1] = A(d)
print(d, d)
s = set()
s.add(A(s))
print(s, s)
