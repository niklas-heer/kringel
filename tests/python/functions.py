def nothing():
    pass


def only_return():
    return


def add(a, b):
    return a + b


def falls_off(n):
    if n:
        return "value"


def _many(a, b, c, d, e, f, g, h):
    return a - b + c - d + e - f + g - h


print(nothing(), only_return(), add(1, 2), falls_off(1), falls_off(0))
print(add(add(1, 2), add(3, add(4, 5))), _many(1, 2, 3, 4, 5, 6, 7, 8))
add(1, 2)

# Arguments are evaluated from left to right.
print(add(print("first") == None, print("second") == None))


# A function is a value.
def twice(function, value):
    return function(function(value))


def increment(n):
    return n + 1


def choose(flag):
    return increment if flag else negate


def negate(n):
    return -n


plus = increment
print(twice(increment, 5), twice(plus, 5), plus == increment, choose(1)(5), choose(0)(5))
print(print("printed"), print)


# Parameters are local, and a later definition replaces an earlier one.
a = "global"


def change(a):
    a = a + 1
    b = a
    a = 0
    return b


print(change(1), a)


def change(a):
    return "new"


print(change(1))

if a == "global":
    def conditional():
        return "defined"
print(conditional())


def shadows_a_built_in(print):
    return print + 1


print(shadows_a_built_in(1))


def print_later():
    return defined_later()


def defined_later():
    return "found"


print(print_later())
