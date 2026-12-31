# After `break`, the program goes on behind the loop.
# raises: TypeError
n = 0
while True:
    n += 1
    if n < 3:
        continue
    break
print("left the loop")
n()
# ---
# `and` and `or` evaluate the second operand only if they need it.
# raises: ZeroDivisionError
def fail(name):
    print(name)
    return 1 // 0


print(0 and fail("not called"))
print(1 or fail("not called"))
print(0 or fail("called"))
# ---
# A large integer cannot be divided by 0.
# raises: ZeroDivisionError
print(2 ** 100 // (2 ** 100 - 2 ** 100))
# ---
# `break` needs a loop.
# raises: SyntaxError
# type only
def function():
    break
# ---
# `==` accepts all types, but `<` does not.
# raises: TypeError
if "a" == 1:
    print("this must not run")
if 1 < "a":
    print("this must not run")
# ---
# An error in the condition of `elif` ends the program.
# raises: TypeError
def test(n):
    return n < None


if 1 > 2:
    print("this must not run")
elif test(1):
    print("this must not run")
# ---
# A program can check that it was not imported.
# raises: ZeroDivisionError
def helper(n):
    return 10 // n


def main():
    print(helper(5))
    print(helper(0))


if __name__ == "__main__":
    main()
# ---
# `if` needs a block.
# raises: IndentationError
# type only
print("this must not run")
if True:
x = 1
# ---
# Two functions that call each other reach the limit too.
# raises: RecursionError
def ping(n):
    return pong(n + 1)


def pong(n):
    return ping(n + 1)


ping(0)
# ---
# `-` needs a number.
# raises: TypeError
print(-"text")
# ---
# `+=` names itself in the error.
# raises: TypeError
total = None
total += 1
# ---
# An integer cannot be called.
# raises: TypeError
value = 5
print("before")
value(1)
# ---
# 8 is no octal digit.
# raises: SyntaxError
# type only
print("this must not run")
x = 0o8
# ---
# `+` does not convert numbers to text.
# raises: TypeError
def add(a, b):
    return a + b


print(add(1, 2))
print(add(1, "2"))
# ---
# Python refuses to print more than 4300 digits.
# raises: ValueError
print("before")
print("same line", 10 ** 4300)
# ---
# One call more than recursion.py makes.
# raises: RecursionError
def depth(n):
    return 0 if n == 0 else 1 + depth(n - 1)


print(depth(998))
print(depth(999))
# ---
# `%=` by 0 has the message of `%`.
# raises: ZeroDivisionError
value = 10
value %= 0
# ---
# `return` needs a function.
# raises: SyntaxError
# type only
print("this must not run")
return 1
# ---
# A tab does not match eight spaces.
# raises: TabError
# type only
print("this must not run")
if True:
        x = 1
	y = 2
# ---
# Spaces after a line with tabs are ambiguous.
# raises: TabError
# type only
print("this must not run")
if True:
	if True:
        x = 1
# ---
# The error names the parameters without an argument.
# raises: TypeError
def add(a, b):
    return a + b


add(1)
# ---
# The error counts the arguments.
# raises: TypeError
def nothing():
    return None


print(nothing())
nothing(1, 2)
# ---
# `global` does not create the name.
# raises: NameError
def create():
    global created
    created += 1


create()
# ---
# An undefined name is an error only when it is read.
# raises: NameError
print("before")
print(undefined)
# ---
# A block needs a statement that starts it.
# raises: IndentationError
# type only
print("this must not run")
x = 1
    y = 2
# ---
# The end of a block must match an earlier line.
# raises: IndentationError
# type only
print("this must not run")
if True:
        x = 1
    y = 2
# ---
# `+=` makes a name local.
# raises: UnboundLocalError
counter = 0


def increase():
    counter += 1


increase()
# ---
# An assignment later in the function makes a name local.
# raises: UnboundLocalError
value = "global"


def read():
    print(value)
    value = "local"


read()
# ---
# A name of a loop that never ran has no value.
# raises: UnboundLocalError
def last(n):
    while n > 0:
        value = n
        n -= 1
    return value


print(last(2))
print(last(0))
# ---
# A function finds other functions when it runs.
# raises: NameError
def early():
    return later()


early()


def later():
    return 1
# ---
# The condition of `while` is evaluated before each round.
# raises: ZeroDivisionError
n = 3
while 6 // n:
    print(n)
    n -= 1
else:
    print("this must not run")
# ---
# 0 has no negative power.
# raises: ZeroDivisionError
print(0 ** -1)
# ---
# The built-in functions that exist from the start.
print(len("äöü"), len(""), repr(5), repr(None), repr(True))
print(callable(len), callable(int), callable(5), callable(callable))
print(isinstance(True, int), isinstance(1, bool), isinstance("", str), isinstance(None, object))
print(hash(1) == hash(True), hash(-1), hash(2 ** 61), hash("a") == hash("a"))
# ---
# `__doc__` is None without a text at the start.
print(__doc__, __name__)
# ---
"""The text at the start."""
print(__doc__)
# ---
# Types show their names.
print(int, str, bool, object, type, NotImplemented, Ellipsis)
print(type(1), type(type), type(None), type(len), type("") == str)
# ---
# `bool` and `type` can be called already.
print(bool(), bool(0), bool(1), bool(""), bool("a"), bool(None), bool(bool))
print(type(True)(5))
# ---
# A function shows its name.
print(len, print)
# ---
# `len` needs a value with a length.
# raises: TypeError
len(5)
# ---
# `len` needs exactly one argument.
# raises: TypeError
len()
# ---
# `len` counts the arguments.
# raises: TypeError
len("a", "b")
# ---
# An integer cannot be iterated.
# raises: TypeError
iter(5)
# ---
# `iter` with a function calls it until a value is equal.
# waits for: this iterator
print(next(iter(print, 5)))
# ---
# `next` needs an iterator, and a string is none.
# raises: TypeError
next("a")
# ---
# The message names the class of an object.
# raises: TypeError
next(int)
# ---
# `isinstance` needs a type.
# raises: TypeError
isinstance(1, 1)
# ---
# `hash` needs one argument.
# raises: TypeError
hash()
# ---
# `bool` takes no more than one argument.
# raises: TypeError
bool(1, 2)
# ---
# A class without a constructor cannot create objects.
# raises: TypeError
type(len)()
# ---
# `type` needs one or three arguments.
# raises: TypeError
type()
# ---
# `object` takes no arguments.
# raises: TypeError
object(1)
# ---
# `NotImplemented` is an ordinary value here.
# raises: TypeError
NotImplemented + 1
# ---
# Types have no order.
# raises: TypeError
int < str
# ---
# In-place operators name themselves.
# raises: TypeError
x = "a"
x -= 1
# ---
# `//=` names itself.
# raises: TypeError
x = None
x //= 2
# ---
# `**=` has a shorter name than `**`.
# raises: TypeError
x = None
x **= 2
# ---
# `**` has a second name.
# raises: TypeError
None ** 2
# ---
# In-place operators work on integers of all sizes.
x = 2 ** 60
x += x
x *= 3
x -= 1
x //= 7
x %= 1000003
x **= 3
print(x)
# ---
# A string cannot be multiplied by a string.
# raises: TypeError
"a" * "b"
# ---
# `~` needs an integer.
# raises: TypeError
~None
# ---
# `-` does not accept a list.
# raises: TypeError
-[]
# ---
# `*=` calls a `__mul__` of the class before the list changes itself.
class Items(list):
    def __mul__(self, other):
        print("Items.__mul__", other)
        return "own result"


x = Items([1])
x *= 2
print(x)
# ---
# If `__mul__` has no answer, `*=` asks the right operand.
class Items(list):
    def __mul__(self, other):
        print("Items.__mul__")
        return NotImplemented


class Factor:
    def __rmul__(self, other):
        print("Factor.__rmul__")
        return "own result"


x = Items([1])
x *= Factor()
print(x)
# ---
# A `list` can still change itself with `*=` after its class had no answer.
# raises: TypeError
class Items(list):
    def __mul__(self, other):
        print("Items.__mul__")
        return NotImplemented


x = Items([1])
x *= (1,)
# ---
# Without `__imul__`, a class with only `__rmul__` creates a new list.
# waits for: calculating with a 'list'
class Items(list):
    def __rmul__(self, other):
        return "not called"


x = Items([1])
x *= 2
print(x, type(x))
# ---
# The left sequence is repeated, even if both are also integers.
# waits for: calculating with a 'str'
class Text(str):
    def __index__(self):
        print("Text.__index__")
        return 2


class Pair(tuple):
    def __index__(self):
        print("Pair.__index__")
        return 3


print(Text("a") * Pair((1,)))
# ---
# A `list` with its own `__radd__` still has the `+` of a list.
# raises: TypeError
class Items(list):
    def __radd__(self, other):
        return "not called"


Items() + 5
# ---
# That `+` raises its error before the right operand is asked.
# raises: TypeError
class Items(list):
    def __radd__(self, other):
        return "not called"


class Other:
    def __radd__(self, other):
        return "not called"


Items() + Other()
# ---
# After a class of a program, `*=` does not try the sequence on the right.
# raises: TypeError
class Count:
    def __index__(self):
        return 2


x = Count()
x *= [1]
