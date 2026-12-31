# `+` and `*`.
a, b = (1, 2), (3,)
print(a + b, a * 2, 2 * a, a * 0, a * -1, () * 5, a * True, () + (), (0,) * 4)
# ---
# A tuple that does not change is the same object.
a = (1, 2)
print(a[:] is a, a * 1 is a, a + () is a, () + a is a, tuple(a) is a, a[0:9] is a, a[::1] is a, a[0:1] is a)
# ---
# `+=` and `*=` create a new tuple.
a = (1,)
b = a
a += (2,)
a *= 2
print(a, b)
# ---
# A subclass gives plain tuples.
class Own(tuple):
    pass


x = Own([1, 2])
print(x, type(x), type(x + (3,)), type(x * 1), type(x[:]), type(x + ()), type(() + x), type(x * 2), x == (1, 2), hash(x) == hash((1, 2)))
print(x.count(1), x.index(2), x[1], x[::-1], len(x), 2 in x, x < (2,), {x: 1}[(1, 2)], type(tuple(x)))
x += (3,)
print(x, type(x))
# ---
class Index:
    def __init__(self, number, name=""):
        self.number = number
        self.name = name

    def __index__(self):
        if self.name:
            print("index", self.name)
        return self.number


x = (0, 1, 2, 3, 4)
print(x[Index(1, "a"):Index(5, "b"):Index(2, "c")], x[Index(-1)], (1,) * Index(2), Index(2) * (1,))
print(x.index(3, Index(-2, "start"), Index(5, "stop")))
# ---
# Slices of a tuple.
x = (0, 1, 2, 3, 4, 5)
print(x[1:3], x[:2], x[4:], x[-2:], x[:-2], x[3:1], x[9:], x[-9:2])
print(x[::2], x[1::2], x[::-1], x[4:1:-1], x[4:1:-2], x[1:4:-1], x[::9], x[::-9])
print(x[2 ** 70:], x[::2 ** 70], x[::-2 ** 70], ()[:], ()[::-1])
# ---
# `count` and `index`.
x = (1, 2, 1.0, "a", True, None, (1,))
print(x.count(1), x.count("a"), x.count("b"), x.count((1,)), x.index(1), x.index(1, 1), x.index(1, -5, -2), x.index("a", 0, 100))
print(x.index(None), x.index((1.0,)), ().count(1), x.index(2, -2 ** 70, 2 ** 70))
# ---
# The hash depends on the items and their order.
print(hash(()), hash((1,)), hash((1, 2)), hash((2, 1)), hash((1.0, True)) == hash((1, 1)), hash((None, ())))
print(hash((1, (2, (3,)))), (1, 2).__getnewargs__(), hash((-1,)), hash((2 ** 70,)))
# ---
# Comparisons.
print((1, 2) == (1, 2), (1, 2) != (1, 3), (1,) == [1], (1,) != [1], () == (), (1,) < (1, 0), () < (0,), (2,) > (1, 5))
print((1, "a") < (1, "b"), (1, 2) <= (1, 2), (1, 2) >= (1, 3), (1, [2]) == (1, [2.0]), (2, "a") > (1, 5))
# ---
# `reversed`, and tuples from all kinds of iterables.
print(list(reversed((1, 2, 3))), tuple("ab"), tuple({"k": 1}), tuple(range(3)), tuple([1, 2]))
print(tuple(iter((1, 2))), tuple(reversed([1, 2])), tuple())
# ---
# A tuple can contain itself through a list.
a = []
t = (a, 1)
a.append(t)
print(t, a, t == t, t in a, (1,), ((),), (1, (2,)))
# ---
# `__eq__` decides in `count`, `index` and `in`.
class Item:
    def __init__(self, number):
        self.number = number

    def __eq__(self, other):
        print("compare", self.number)
        return other == self.number


x = (Item(1), Item(2), Item(1))
print(x.count(1), x.index(2), 3 in x, x[0] in x)
# ---
# A part or a multiple of an empty tuple is the same object.
x = ()
print(x[:] is x, x[::2] is x, x[5:1:-1] is x, x * 3 is x, -1 * x is x)
# ---
# raises: TypeError
(1,) + [2]
# ---
# raises: TypeError
(1,) + 1
# ---
# raises: TypeError
(1,) * 1.5
# ---
# raises: TypeError
(1,) * (2,)
# ---
# raises: TypeError
x = (1,)
x += [2]
# ---
# raises: TypeError
x = (1,)
x *= 1.5
# ---
# raises: MemoryError
(0,) * 2 ** 62
# ---
# raises: OverflowError
(0,) * 2 ** 70
# ---
# raises: OverflowError
() * 2 ** 70
# ---
# raises: ValueError
(1, 2)[::0]
# ---
# raises: TypeError
(1, 2)["a":]
# ---
# raises: TypeError
(1, 2)[1.5]
# ---
# raises: IndexError
(1, 2)[-3]
# ---
# raises: IndexError
(1, 2)[2 ** 70]
# ---
# raises: TypeError
x = (1, 2)
x[0:1] = [1]
# ---
# raises: TypeError
x = (1, 2)
del x[0:1]
# ---
# raises: TypeError
x = (1, 2)
del x[0]
# ---
# raises: ValueError
(1,).index(2)
# ---
# raises: TypeError
(1,).index()
# ---
# raises: TypeError
(1,).index(1, None)
# ---
# raises: ValueError
(1, 2).index(1, 1)
# ---
# raises: TypeError
(1,).count()
# ---
# raises: TypeError
(1,).count(1, 2)
# ---
# raises: TypeError
# type only
(1,).__getnewargs__(1)
# ---
# raises: TypeError
hash(([],))
# ---
# raises: TypeError
{(1, {}): 1}
# ---
# raises: TypeError
(1,) < [1]
# ---
# raises: TypeError
(1, "a") < (1, 2)
# ---
# raises: TypeError
tuple(5)
# ---
# raises: TypeError
tuple(1, 2)
# ---
# raises: TypeError
tuple(iterable=[1])
# ---
# raises: AttributeError
(1,).append(1)
# ---
# raises: TypeError
tuple.index(5)
