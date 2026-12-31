# The parts of a range.
for x in [range(5), range(1, 5), range(1, 10, 3), range(5, 0, -2), range(0), range(True, 3), range(2 ** 70, 2 ** 71, 2 ** 69)]:
    print(x, x.start, x.stop, x.step, list(x))
# ---
# Items of a range.
x = range(1, 20, 3)
print(x[0], x[-1], x[2], len(x), x[True], range(5, 0, -2)[1], range(2 ** 70)[2 ** 69], range(2 ** 70)[-1])
# ---
# Slices of a range are ranges.
x = range(0, 10, 2)
print(x[1:3], x[:], x[::-1], x[::2], x[5:1], x[-2:], x[:-2], x[9:], x[4:0:-2], x[::-2], x[3:3], x[:0])
x = range(10, 0, -3)
print(x[1:], x[::-1], x[-1:], x[::2], list(x[::-1]), x[1:9][0])
x = range(2 ** 70)
print(x[1:2 ** 69], x[::-1], x[2 ** 71:], x[-5:], x[::2 ** 80], x[-2 ** 71:3], x[-2 ** 71::-1], x[2 ** 80:-1:-1])
print(range(0)[::-1], range(0)[1:], range(5)[::2 ** 80], range(5)[::-2 ** 80], range(5)[None:None:None])
# ---
class Index:
    def __init__(self, number, name=""):
        self.number = number
        self.name = name

    def __index__(self):
        if self.name:
            print("index", self.name)
        return self.number


x = range(10)
print(x[Index(1, "a"):Index(5, "b"):Index(2, "c")], x[Index(-1)], range(Index(1, "d"), Index(9, "e"), Index(4, "f")))
# ---
# `count` and `index`.
x = range(1, 20, 3)
print(x.count(4), x.count(5), x.count(-2), x.count(22), x.count(4.0), x.count("a"), x.count(True), x.count(None))
print(x.index(1), x.index(4), x.index(19), x.index(4.0), x.index(True), range(5, 0, -2).index(1), range(2 ** 70).index(2 ** 69))
print(range(2 ** 70).count(2 ** 69), range(2 ** 70).count(2 ** 70), range(2 ** 65, 2 ** 66, 7).index(2 ** 65 + 14))
# ---
# `count` and `index` compare each item with an object of a class.
class Four:
    def __eq__(self, other):
        print("compare", other)
        return other == 4


print(range(3, 6).count(Four()), range(3, 6).index(Four()), Four() in range(3, 6))
# ---
# A subclass of `int` can compare in its own way.
# waits for: converting a value to 'int'
class Own(int):
    def __eq__(self, other):
        return other == 2

    __hash__ = None


print(range(5).index(Own(4)), range(5).count(Own(9)), Own(9) in range(5))
# ---
# `in` computes the answer.
x = range(0, 10 ** 30, 7)
print(7 * 10 ** 20 in x, 7 * 10 ** 20 + 1 in x, -7 in x, 10 ** 30 in x, True in range(2), 3 in range(5, 0, -2), 4 in range(5, 0, -2))
print(2.0 in range(3), 2.5 in range(3), "a" in range(3), None in range(3), (1,) in range(2))
# ---
# Ranges are equal if their items are.
print(range(3) == range(0, 3), range(0) == range(5, 5), range(0) == range(2, 1, 3), range(0, 3, 2) == range(0, 4, 2), range(1) == range(0, 1, 5))
print(range(3) == range(4), range(3) != range(4), range(3) == range(1, 4), range(0, 5, 2) == range(0, 5, 3), range(3) == [0, 1, 2], range(3) != 3)
print(range(2 ** 70) == range(2 ** 70), range(2 ** 70) == range(2 ** 70 + 1), range(1, 2, 2 ** 70) == range(1, 2))
# ---
# Equal ranges have the same hash, and it is that of CPython.
for x in [range(5), range(0), range(1), range(3, 4), range(0, 10, 3), range(2 ** 70), range(5, 0, -1)]:
    print(x, hash(x))
print({range(0): 1}[range(3, 3)], {range(0, 3, 2), range(0, 4, 2)}, hash(range(0, 3, 2)) == hash(range(0, 4, 2)))
# ---
# `reversed` of a range.
for x in [range(5), range(1, 10, 4), range(5, 0, -2), range(0), range(3, 0), range(2 ** 70, 2 ** 70 + 3), range(2 ** 63 - 3, 2 ** 63 - 1)]:
    print(list(reversed(x)), list(x.__reversed__()), type(reversed(x)))
i = reversed(range(2 ** 70))
print(next(i), next(i), iter(i) is i, type(i))
i = reversed(range(-2 ** 63, 2 ** 63 - 1, 2 ** 62))
print(list(i), list(reversed(range(2 ** 63 - 1, -2 ** 63, -2 ** 63))), list(reversed(range(-2 ** 63, -2 ** 63))))
for number in reversed(range(3)):
    print(number)
# ---
# Truth and length.
print(len(range(0)), len(range(5, 0)), len(range(5, 0, -1)), len(range(0, 10, 3)), len(range(2 ** 62)))
if range(0):
    print("wrong")
if range(2 ** 100):
    print("true")
# ---
# The parts of a slice.
x = slice(1, 2, 3)
print(x.start, x.stop, x.step, x, slice(5), slice(5).start, slice(None), slice("a", [1]), slice(1, None).stop)
# ---
# `indices` gives the start, the stop and the step for a length.
print(slice(1, 2, 3).indices(10), slice(None).indices(5), slice(None, None, -1).indices(5), slice(-3, -1).indices(5), slice(9, 20).indices(5))
print(slice(-9, None).indices(5), slice(3, 1).indices(5), slice(None, None, -2).indices(0), slice(4, None, -1).indices(3), slice(None, -9, -1).indices(5))
print(slice(None).indices(2 ** 70), slice(None, None, -1).indices(2 ** 70), slice(-3, None, -2 ** 70).indices(5), slice(2 ** 70, -2 ** 70, -1).indices(5))
print(slice(-1, None).indices(2 ** 70), slice(True, 3).indices(True))
# ---
class Index:
    def __init__(self, number, name=""):
        self.number = number
        self.name = name

    def __index__(self):
        if self.name:
            print("index", self.name)
        return self.number


print(slice(Index(1, "a"), Index(3, "b"), Index(2, "c")).indices(Index(5, "length")))
# ---
# Slices compare like tuples of their parts.
x = slice(1)
print(slice(1) == slice(None, 1), slice(1) == slice(2), slice(1) != slice(2), slice(1) == (None, 1, None), slice(1) != 1, x == x, x <= x, x < x)
print(slice(1, 2) < slice(1, 3), slice(1, 2) > slice(1, 3), slice(1, 2) <= slice(1, 2), slice(2, 0) >= slice(1, 9), slice([1], 2) < slice([1], 3))
# ---
# Slices have a hash in Python 3.12.
print(hash(slice(1)), hash(slice(1, 2, 3)), hash(slice(None)), hash(slice(1)) == hash(slice(None, 1)), {slice(1): "a"}[slice(1)])
# ---
# A slice can contain a list that contains it.
x = []
x.append(slice(x, 1))
print(x, x[0])
# ---
# A class can get the slice.
class Shows:
    def __getitem__(self, key):
        return key

    def __setitem__(self, key, value):
        print("set", key, value)

    def __delitem__(self, key):
        print("delete", key)


x = Shows()
print(x[1:2], x[::], x["a":], x[1:2, 3], x[...])
x[1:2] = 5
del x[::3]
# ---
# `__eq__` of the parts of a slice creates objects while the slices are compared.
class Part:
    def __init__(self, name):
        self.name = name

    def __eq__(self, other):
        for number in range(10):
            new = (number, [number], self.name + "x")
        print(self.name, other.name)
        return True


x = slice(Part("a"), Part("b"), Part("c"))
y = slice(Part("d"), Part("e"), Part("f"))
print(x == y, x != y, x < y, x >= y)
# ---
# raises: TypeError
range()
# ---
# raises: TypeError
range(1, 2, 3, 4)
# ---
# raises: TypeError
range(1.5)
# ---
# raises: TypeError
range("a")
# ---
# raises: TypeError
range(3, None)
# ---
# raises: ValueError
range(1, 2, 0)
# ---
# raises: TypeError
range(stop=3)
# ---
# raises: ValueError
range(3)[::0]
# ---
# raises: TypeError
range(3)["a":]
# ---
# raises: TypeError
range(3)[1.5]
# ---
# raises: TypeError
range(3)["a"]
# ---
# raises: IndexError
range(3)[3]
# ---
# raises: IndexError
range(3)[-4]
# ---
# raises: IndexError
range(3)[2 ** 70]
# ---
# raises: TypeError
x = range(3)
x[0:1] = [1]
# ---
# raises: TypeError
x = range(3)
x[0] = 1
# ---
# raises: TypeError
x = range(3)
del x[0]
# ---
# raises: ValueError
range(3).index(5)
# ---
# raises: ValueError
range(3).index("a")
# ---
# raises: ValueError
range(3).index(1.5)
# ---
# raises: ValueError
range(0, 9, 2).index(3)
# ---
# raises: TypeError
range(3).index()
# ---
# raises: TypeError
range(3).index(1, 0)
# ---
# raises: TypeError
range(3).count()
# ---
# raises: TypeError
range(3) < range(4)
# ---
# raises: TypeError
range(3) + range(3)
# ---
# raises: TypeError
range(3) * 2
# ---
# raises: OverflowError
len(range(2 ** 63))
# ---
# raises: TypeError
class Own(range):
    pass
# ---
# raises: TypeError
slice()
# ---
# raises: TypeError
slice(1, 2, 3, 4)
# ---
# raises: TypeError
slice(stop=1)
# ---
# raises: ValueError
slice(None).indices(-1)
# ---
# raises: TypeError
slice(None).indices("a")
# ---
# raises: TypeError
slice(None).indices()
# ---
# raises: ValueError
slice(None, None, 0).indices(5)
# ---
# raises: TypeError
slice("a").indices(5)
# ---
# raises: TypeError
slice(1.5, None).indices(5)
# ---
# raises: TypeError
slice(1) < slice(2, 3)
# ---
# raises: TypeError
slice(1) < slice("a")
# ---
# raises: TypeError
slice(1) < 1
# ---
# raises: TypeError
hash(slice([]))
# ---
# raises: TypeError
slice(1)[0]
# ---
# raises: TypeError
len(slice(1))
# ---
# raises: AttributeError
x = range(3)
x.start = 1
# ---
# raises: AttributeError
x = slice(3)
x.stop = 1
# ---
# raises: AttributeError
# type only
x = range(3)
del x.step
