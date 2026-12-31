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
