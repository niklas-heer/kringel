# An operator uses the method for the right side if the left one gives up.
class A:
    def __add__(self, other): return NotImplemented
class B:
    def __radd__(self, other): return "B"
print(A() + B())
x = A()
x += B()
print(x)
# ---
# In-place methods come first.
class A:
    def __iadd__(self, other): return ("iadd", other)
    def __add__(self, other): return ("add", other)
x = A()
print(x + 1)
x += 1
print(x)
# ---
# A later operand can change a variable that was already read.
def f(x):
    print(x + (x := 5))
    print([x, (x := 6), x])
    print(x < (x := 7) < x + 1)
    print(f"{x}{(x := 8)}{x}")
    y = {x: (x := 9), x: (x := 10)}
    print(y, x)
f(1)
# ---
# A chain of comparisons stops at the first false one.
def show(value):
    print("show", value)
    return value
print(show(1) < show(3) < show(2) < show(9))
print(show(1) < show(2) == show(2) in [show(2)])
if show(1) > show(2) > show(3): print("never")
# ---
# The result of a comparison can be any object.
class A:
    def __lt__(self, other): return []
    def __gt__(self, other): return "yes"
a = A()
print(a < 1 < 2)
print(a > 1 < 2)
print(a > a > a)
# ---
# Identity and membership.
a = [1]
print(a is a, a is not a, [1] is a, 1 in a, 2 not in a)
print("b" in "abc", 1 in {1: 2}, 2 in {1: 2}, None is None)
# ---
# Membership needs a container.
# raises: TypeError
print(1 in 5)
# ---
# Displays evaluate their items from left to right.
def show(value):
    print("show", value)
    return value
print([show(1), *show([2, 3]), show(4)])
print((show(1), *show("ab")))
print({show(1): show(2), **show({3: 4}), show(3): show(5)})
print({*[1, 1], 1})
# ---
# A key keeps its first form and gets the last value.
print({1: "a", True: "b", 1.0: "c"})
# ---
# An unhashable key fails.
# raises: TypeError
print({[]: 1})
# ---
# Only an iterable can have a star in a list.
# raises: TypeError
print([*5])
# ---
# Only an iterable can have a star in a tuple.
# raises: TypeError
print((1, *None))
# ---
# Only a mapping can have two stars in a dictionary.
# raises: TypeError
print({**[1]})
# ---
# An index can be a slice or a tuple.
class Show:
    def __getitem__(self, index): return index
    def __setitem__(self, index, value): print("set", index, value)
    def __delitem__(self, index): print("del", index)
s = Show()
print(s[1], s[1:2], s[:], s[::3], s[1, 2], s[1:2, ...], s[*[4, 5]], s[()], s[1,])
s[:2] = 5
del s[0], s[1:]
s[None] = s["x"] = 1
# ---
# Negative indexes count from the end.
x = [1, 2, 3, 4]
print(x[-1], x[-3:-1], x[::-1], "abc"[-2], (1, 2)[-2])
x[1:3] = [7, 8, 9]
print(x)
del x[-1], x[:2]
print(x)
# ---
# An index can be out of range.
# raises: IndexError
x = [1]
print(x[
    1])
# ---
# A method call passes the object and evaluates it once.
def show(name, value=None):
    print(name)
    return value
class A:
    def f(self, *args, **kwargs):
        print(args, kwargs)
        return self
show("a", A()).f(show("b", 1)).f(x=show("c", 2)).f(*show("d", [3]), **show("e", {"y": 4}))
# ---
# An attribute can hold any callable object.
class A: pass
a = A()
a.f = lambda *args: args
print(a.f(1, 2))
print("a,b".split(","), [3, 1].index(1))
# ---
# Arguments are evaluated from left to right, stars before keywords.
def show(value):
    print("show", value)
    return value
def f(*args, **kwargs): print(args, kwargs)
f(show(1), *show([2]), show(3), k=show(4), **show({"m": 5}), n=show(6))
f(k=show(1), *show([2]))
# ---
# A keyword can appear only once in a call with stars.
# raises: TypeError
def f(**kwargs): pass
f(a=1, **{"a": 2})
# ---
# Keywords from a dictionary must be strings.
# raises: TypeError
def f(**kwargs): pass
f(**{1: 2})
# ---
# Only an iterable can have a star in a call.
# raises: TypeError
def f(*args): pass
f(*5)
# ---
# A star before an argument is checked after the keywords were evaluated.
# raises: TypeError
def show(value):
    print("show", value)
def f(*args, **kwargs): pass
f(*5, k=show(1))
# ---
# Only a mapping can have two stars in a call.
# raises: TypeError
def f(**kwargs): pass
f(**5)
# ---
# An f-string converts and formats its values.
x, name, width = 3.14159, "Kringel", 10
print(f"{x:.2f} {name!r} {name:>{width}}|{name!s:-<{width}}|{x:{width}.{3}}")
print(f"{{{name}}}" "{plain}" f'{"nested" + f"{1 + 1}"}')
print(f"{x = } {name=!s} {name = :>9} {x=:.1f} { 1+1 = }")
print(f"{'a' 'b'}{None}{True}{1, 2}{[1][0]}{ {1: 2}[1] }")
# ---
# An f-string calls `__format__`, `__str__` and `__repr__`.
class A:
    def __format__(self, spec): return f"<format {spec!r}>"
    def __str__(self): return "<str>"
    def __repr__(self): return "<repr>"
a = A()
print(f"{a} {a!s} {a!r} {a:x} {a=} {a=:x} {a!r:>8}")
# ---
# `__format__` must return a string.
# raises: TypeError
class A:
    def __format__(self, spec): return 1
print(f"{A()}")
# ---
# An assignment in an expression stores the value and gives it.
def f(items):
    if (n := len(items)) > 1: print("long", n)
    while (item := items.pop()) != 1: print(item)
    print(item, [y := 5, y ** 2], y)
f([1, 2, 3])
print((x := 1, x + 1), x)
# ---
# `and` and `or` can skip an assignment.
# raises: UnboundLocalError
def f(a):
    a and (x := 1)
    return x
print(f(1))
f(0)
# ---
# Numbers and strings keep their type and sign.
print(0.0, -0.0, 0, True, 1, 1.0, -1, 1e999, -1e999, 5e-324, 0x1_0, b"\x00a" b"'", ...)
print((1, 1.0, True), (0.0, -0.0), -5000000000, "a" 'b', 'it\'s', 1_000.5)
# ---
# Operators on integers, floats and strings.
print(7 / 2, 7 // 2, -7 // 2, -7 % 3, 2 ** 10, 7.5 // 2, 1 / 3)
print(6 & 3, 6 | 3, 6 ^ 3, 1 << 5, 40 >> 3, ~5, +5, -(-5), not 5)
print("ab" * 2, [1] * 2 + [2], (1,) + (2,), "a" + "b")
# ---
# Division by zero.
# raises: ZeroDivisionError
print(1 / 0)
# ---
# An operator without a method fails.
# raises: TypeError
print([] - 1)
# ---
# An augmented operator has its name in the message.
# raises: TypeError
x = "a"
x -= 1
# ---
# A sign needs a number.
# raises: TypeError
print(-"a")
# ---
# A choice in a condition tests only one side.
def show(value):
    print("show", value)
    return value
if show(0) if show(1) else show(2): print("yes")
else: print("no")
print("a" if show(0) else "b" if show(1) else "c")
# ---
# The error in a call over several lines has the line of the method name.
# raises: AttributeError
x = "a"
print(x
      .upper()
      .missing())
# ---
# An error in an operand over several lines has the line where the operation starts.
# raises: TypeError
x = (1 +
     2 +
     (3 +
      "a"))
# ---
# Long displays and calls.
x = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, *"ab", 32]
print(x)
def f(*args, **kwargs): print(len(args), kwargs)
f(*x, *x, *x, *x, *x, *x, *x, *x, a=1)
print({0: 0, 1: 1, 2: 2, 3: 3, 4: 4, 5: 5, 6: 6, 7: 7, 8: 8, 9: 9, 10: 10, 11: 11, 12: 12, 13: 13, 14: 14, 15: 15, 16: 16, 17: 17, 0: "last"})
# ---
# Constants of every kind, also inside of tuples.
print(1, 1.5, "a", b"b", None, True, ..., (1, (2.0, "x", b"y", None, ...)), ())
print(1e400, -1e400, 10**30, -0.0)
# ---
# Numbers of different kinds.
print(1 + 2.5, 2.5 + 1, 1.5 - 1, 3 * 1.5, 7 // 2.0, 7 % 2.5, 1 / 4, 2.0 ** 3)
print(True + 1, True * 2.5, 10**20 + 1.5, -7 // 2, -7 % 3, -7.5 // 2, -7.5 % 2)
print(1 == 1.0, 1 < 1.5, 2.5 >= 2, 10**20 == 1e20, True == 1.0, 1.0 != 1)
# ---
# Integers around the borders of their short form.
for x in (2**31, 2**47, 2**48, 2**62, 2**63, 2**64):
    print(x - 1 + 1, -x - 1 + 1, x * x, x - -x, -(-x), x // 3, -x % 7, ~x)
# ---
# Not a number.
n = 1e400 - 1e400
print(n, n == n, n != n, n < 1, n > 1, n <= n, n in [n])
# ---
# A float division by zero.
# raises: ZeroDivisionError
1.5 / 0
# ---
# A float floor division by zero.
# raises: ZeroDivisionError
1.5 // 0
# ---
# A float remainder by zero.
# raises: ZeroDivisionError
1.5 % 0.0
# ---
# An integer remainder by zero.
# raises: ZeroDivisionError
1 % 0
# ---
# An integer floor division by zero.
# raises: ZeroDivisionError
1 // 0
# ---
# Long results.
print(1 / 3, 2 / 3, 1e16, 1e15, 123456789.125, 1e-5, 0.0001, 5e-324)
# ---
# Shifts and bits.
print(1 << 70, 1 << 70 >> 69, -1 >> 5, 6 & 3, 6 | 3, 6 ^ 3, True & False, True | 2, ~5)
# ---
# A negative shift.
# raises: ValueError
1 << -1
# ---
# Text and lists with operators.
print("a" + "b", "ab" * 2, 2 * [1], [1] + [2], (1,) + (2,), "a" < "b", [1] < [1, 0], (2,) > (1, 5))
# ---
# Text and an integer.
# raises: TypeError
"a" + 1
# ---
# An integer and text.
# raises: TypeError
1 + "a"
# ---
# A list and a tuple.
# raises: TypeError
[1] + (1,)
# ---
# A comparison without an order.
# raises: TypeError
1 < "a"
# ---
# A comparison without an order in a list.
# raises: TypeError
[1, 2] < [1, "a"]
# ---
# The chain evaluates every operand once.
def f(x):
    print("f", x)
    return x


print(f(1) < f(2) < f(3), f(1) < f(0) < f(5), f(1) == f(1) in [f(1)])
# ---
# The value of `and`, `or` and `not`.
print(0 or [] or "", 1 and 2 and 3, 1 and 0 and 3, not 0, not [1], None or 5)
# ---
# Slices of everything.
x = [0, 1, 2, 3, 4]
print(x[1:3], x[::-1], x[-2:], x[:0], "abcd"[1::2], (1, 2, 3)[:2], b"abc"[1:], range(9)[2:5])
x[1:3] = ["a"]
print(x)
del x[::2]
print(x)
# ---
# Displays with stars.
print([*range(3), *"ab"], (*[1], 2), {*[1, 1], 2}, {**{1: 2}, 1: 3, **{4: 5}})
# ---
# A dictionary display with an unhashable key.
# raises: TypeError
{[]: 1}
# ---
# A set display with an unhashable item.
# raises: TypeError
{1, []}
# ---
# An item that is an unhashable key.
# raises: TypeError
{}[[]]
# ---
# A missing key.
# raises: KeyError
{1: 2}["x"]
# ---
# Text with parts.
x = 5
print(f"{x}{x!r}{x:3}|{x:<3}|{'a'!r}{x + 1}{{}}{x=}")
# ---
# Text with a format that comes from a part.
width = 6
print(f"{3.14159:{width}.2f}|{'ab':>{width}}|{255:x}|{255:#b}")
# ---
# A format that an integer does not know.
# raises: ValueError
f"{5:q}"
# ---
# A format for an object without one.
# raises: TypeError
class A: pass
f"{A():5}"
# ---
# Comprehensions of every kind.
print([x * 2 for x in range(5) if x % 2], {x % 3 for x in range(9)}, {x: x * x for x in range(3)})
print([(x, y) for x in range(3) for y in range(x)], [[y for y in range(x)] for x in range(3)])
# ---
# An error in a comprehension.
# raises: ZeroDivisionError
[1 // x for x in (1, 0)]
# ---
# An assignment in a condition of a comprehension.
print([y for x in range(5) if (y := x * x) > 3], y)
# ---
# A large display.
x = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29,
     30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55]
print(len(x), x[-1], x[30])
# ---
# Membership in everything.
print(1 in [1], 1.0 in (1,), "b" in "abc", "" in "", 5 in range(9), 1 in {1: 2}, 2 not in {1}, 97 in b"a")
# ---
# Text in a number.
# raises: TypeError
1 in "abc"
# ---
# An annotation is an expression like any other.
# waits for: the attribute '__or__' of 'type'
def area(height: float | None = None, width: "int | None" = 1):
    return (height or 2.0) * width


print(area(), area(1.5, 2))
# ---
# A union as a default value.
# waits for: the attribute '__or__' of 'type'
def check(value, kinds=int | str):
    return isinstance(value, kinds)


print(check(1), check("a"), check(1.5))
# ---
# waits for: the attribute '__or__' of 'type'
print(isinstance(1, int | str), isinstance(None, int | None), isinstance(1.5, int | str))
# ---
# `None` can also be on the left.
# waits for: the attribute '__or__' of 'type'
print(None | int)
# ---
# waits for: the attribute '__or__' of 'type'
kinds = int
kinds |= None
print(kinds)
# ---
# The classes of a program can be parts of a union too.
# waits for: the attribute '__or__' of 'type'
class A:
    pass


print(isinstance(A(), A | int), isinstance(1, A | int))
# ---
# Only types and `None` can be parts of a union.
# raises: TypeError
int | 5
# ---
# raises: TypeError
5 | int
# ---
# raises: TypeError
None | None
# ---
# A metaclass can have a `|` of its own.
class Meta(type):
    def __or__(cls, other):
        return ("or", cls.__name__, other)

    def __ror__(cls, other):
        return ("ror", cls.__name__, other)


class A(metaclass=Meta):
    pass


print(A | None, None | A, A | 5, 5 | A)
# ---
# If it refuses `None`, nobody else makes a union.
# raises: TypeError
class Meta(type):
    def __or__(cls, other):
        return NotImplemented


class A(metaclass=Meta):
    pass


A | None
# ---
# But `type` still answers for the right operand.
# waits for: the attribute '__or__' of 'type'
class Meta(type):
    def __or__(cls, other):
        return NotImplemented


class A(metaclass=Meta):
    pass


print(isinstance(1, A | int), isinstance(None, None | A))
