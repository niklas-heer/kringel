# After `break`, the program goes on behind the loop.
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
def fail(name):
    print(name)
    return 1 // 0


print(0 and fail("not called"))
print(1 or fail("not called"))
print(0 or fail("called"))
# ---
# A large integer cannot be divided by 0.
print(2 ** 100 // (2 ** 100 - 2 ** 100))
# ---
# `break` needs a loop.
# type only
def function():
    break
# ---
# `==` accepts all types, but `<` does not.
if "a" == 1:
    print("this must not run")
if 1 < "a":
    print("this must not run")
# ---
# An error in the condition of `elif` ends the program.
def test(n):
    return n < None


if 1 > 2:
    print("this must not run")
elif test(1):
    print("this must not run")
# ---
# A program can check that it was not imported.
def helper(n):
    return 10 // n


def main():
    print(helper(5))
    print(helper(0))


if __name__ == "__main__":
    main()
# ---
# `if` needs a block.
# type only
print("this must not run")
if True:
x = 1
# ---
# Two functions that call each other reach the limit too.
def ping(n):
    return pong(n + 1)


def pong(n):
    return ping(n + 1)


ping(0)
# ---
# `-` needs a number.
print(-"text")
# ---
# `+=` names itself in the error.
total = None
total += 1
# ---
# An integer cannot be called.
value = 5
print("before")
value(1)
# ---
# 8 is no octal digit.
# type only
print("this must not run")
x = 0o8
# ---
# `+` does not convert numbers to text.
def add(a, b):
    return a + b


print(add(1, 2))
print(add(1, "2"))
# ---
# Python refuses to print more than 4300 digits.
print("before")
print("same line", 10 ** 4300)
# ---
# One call more than recursion.py makes.
def depth(n):
    return 0 if n == 0 else 1 + depth(n - 1)


print(depth(998))
print(depth(999))
# ---
# `%=` by 0 has the message of `%`.
value = 10
value %= 0
# ---
# `return` needs a function.
# type only
print("this must not run")
return 1
# ---
# A tab does not match eight spaces.
# type only
print("this must not run")
if True:
        x = 1
	y = 2
# ---
# Spaces after a line with tabs are ambiguous.
# type only
print("this must not run")
if True:
	if True:
        x = 1
# ---
# The error names the parameters without an argument.
def add(a, b):
    return a + b


add(1)
# ---
# The error counts the arguments.
def nothing():
    return None


print(nothing())
nothing(1, 2)
# ---
# `global` does not create the name.
def create():
    global created
    created += 1


create()
# ---
# An undefined name is an error only when it is read.
print("before")
print(undefined)
# ---
# A block needs a statement that starts it.
# type only
print("this must not run")
x = 1
    y = 2
# ---
# The end of a block must match an earlier line.
# type only
print("this must not run")
if True:
        x = 1
    y = 2
# ---
# `+=` makes a name local.
counter = 0


def increase():
    counter += 1


increase()
# ---
# An assignment later in the function makes a name local.
value = "global"


def read():
    print(value)
    value = "local"


read()
# ---
# A name of a loop that never ran has no value.
def last(n):
    while n > 0:
        value = n
        n -= 1
    return value


print(last(2))
print(last(0))
# ---
# A function finds other functions when it runs.
def early():
    return later()


early()


def later():
    return 1
# ---
# The condition of `while` is evaluated before each round.
n = 3
while 6 // n:
    print(n)
    n -= 1
else:
    print("this must not run")
# ---
# 0 has no negative power.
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
len(5)
# ---
# `len` needs exactly one argument.
len()
# ---
# `len` counts the arguments.
len("a", "b")
# ---
# An integer cannot be iterated.
iter(5)
# ---
# `iter` with a function calls it until a value is equal.
# waits for: iterators over functions
print(next(iter(print, 5)))
# ---
# `next` needs an iterator, and a string is none.
next("a")
# ---
# The message names the class of an object.
next(int)
# ---
# `isinstance` needs a type.
isinstance(1, 1)
# ---
# `hash` needs one argument.
hash()
# ---
# `bool` takes no more than one argument.
bool(1, 2)
# ---
# A class without a constructor cannot create objects.
type(len)()
# ---
# `type` needs one or three arguments.
type()
# ---
# `object` takes no arguments.
object(1)
# ---
# `NotImplemented` is an ordinary value here.
NotImplemented + 1
# ---
# Types have no order.
int < str
# ---
# In-place operators name themselves.
x = "a"
x -= 1
# ---
# `//=` names itself.
x = None
x //= 2
# ---
# `**=` has a shorter name than `**`.
x = None
x **= 2
# ---
# `**` has a second name.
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
"a" * "b"
# ---
# `~` needs an integer.
# waits for: the operator ~
~None
# ---
# `-` does not accept a list.
# waits for: lists
-[]
