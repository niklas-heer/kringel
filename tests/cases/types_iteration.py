# Every built-in type that a loop accepts.
def show(values):
    for value in values:
        print(value)


show(range(2, 8, 3))
show(range(3, 0, -1))
show([1, "a"])
show((None, 2))
show("é中😀")
show(b"ab")
show({"k": 1, "l": 2})
show({"k": 1}.values())
show({"k": 1}.items())
show({5})
show(frozenset([6]))
# ---
# A range with large numbers.
for value in range(2 ** 64, 2 ** 64 + 5, 2):
    print(value)
for value in range(2 ** 63 - 2, 2 ** 63):
    print(value)
# ---
# An object with `__getitem__` ends with an `IndexError`.
class Squares:
    def __getitem__(self, index):
        return [0, 1, 4, 9][index]


for value in Squares():
    print(value)
print(list(Squares()), 4 in Squares())
# ---
# Another error of `__getitem__` goes through.
# raises: ZeroDivisionError
class Bad:
    def __getitem__(self, index):
        return 1 // (1 - index)


for value in Bad():
    print(value)
# ---
# An object with `__iter__` and `__next__`.
# waits for: raise
class Countdown:
    def __init__(self, start):
        self.now = start

    def __iter__(self):
        return self

    def __next__(self):
        if self.now == 0:
            raise StopIteration
        self.now -= 1
        return self.now


print(list(Countdown(3)), tuple(Countdown(2)))
# ---
# A list can grow during a loop.
x = [1, 2]
for value in x:
    print(value)
    if len(x) < 5:
        x.append(value + 2)
# ---
# A finished iterator stays finished.
x = [1]
i = iter(x)
print(next(i), next(i, "end"))
x.append(2)
print(next(i, "end"))
# ---
# raises: RuntimeError
d = {1: 1}
for key in d:
    print(key)
    d[key + 1] = 1
# ---
# raises: RuntimeError
d = {1: 1, 2: 2}
for key in d:
    print(key)
    del d[key]
# ---
# A key that goes and comes back is one more than expected.
# raises: RuntimeError
d = {1: 1, 2: 2}
for key in d:
    print(key)
    del d[key]
    d[key] = 1
# ---
# A new value for an old key is allowed.
d = {1: 1, 2: 2}
for key in d:
    d[key] = 0
print(d)
# ---
# raises: TypeError
for value in 5:
    print(value)
# ---
# An iterator is its own iterator.
i = iter([1, 2])
print(iter(i) is i, list(i), list(i))
# ---
# Two loops over one list do not disturb each other.
x = [1, 2]
for a in x:
    for b in x:
        print(a, b)
# ---
# `reversed` of a sequence.
print(list(reversed((1, 2, 3))), list(reversed("aé😀")), list(reversed(b"ab")), list(reversed("")))
i = reversed((1, 2))
print(iter(i) is i, next(i), next(i), next(i, "end"), next(i, "end"), type(i))
# ---
# `reversed` asks for `__len__` once, and then for the items from the end.
class Numbers:
    def __len__(self):
        print("len")
        return 3

    def __getitem__(self, index):
        print("get", index)
        return index * 10


for value in reversed(Numbers()):
    print(value)
# ---
# `__reversed__` goes first, and its result can be anything.
class Own:
    def __reversed__(self):
        return 5


class Table(dict):
    def __reversed__(self):
        return "table"


print(reversed(Own()), reversed(Table()))
# ---
# An `IndexError` ends the iteration.
class Short:
    def __len__(self):
        return 3

    def __getitem__(self, index):
        return ["a", "b"][index]


print(list(reversed(Short())))
# ---
# Another error goes through.
# raises: ZeroDivisionError
class Bad:
    def __len__(self):
        return 3

    def __getitem__(self, index):
        return 1 // (index - 1)


for value in reversed(Bad()):
    print(value)
# ---
# `reversed` can have subclasses.
class Backwards(reversed):
    pass


i = Backwards("ab")
print(type(i) is Backwards, next(i), list(i))
# ---
# raises: TypeError
class No:
    __reversed__ = None

    def __len__(self):
        return 1

    def __getitem__(self, index):
        return 1


reversed(No())
# ---
# raises: TypeError
class NoLength:
    def __getitem__(self, index):
        return 1


reversed(NoLength())
# ---
# raises: TypeError
reversed(5)
# ---
# raises: TypeError
reversed({1})
# ---
# raises: TypeError
reversed()
# ---
# raises: TypeError
reversed(sequence="ab")
