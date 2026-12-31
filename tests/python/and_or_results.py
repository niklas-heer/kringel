# `and` and `or` return one of their operands, not a boolean.
print(1 and 2, 0 and 2, 1 or 2, 0 or 2)
print("" or "default", "" and "default", None or 0, None and 0, 0 or None or "", 1 and "a" and None)
print(1 and 2 and 3, 1 and 0 and 3, 0 or 0 or 3, 0 or 2 or 3)
print(1 or 0 and 0, (1 or 0) and 0, not 0 and 5, not (0 and 5), 0 and 1 or 2)


def show(name, value):
    print("evaluated", name)
    return value


# The right side only runs if it is needed.
print(show("a", 0) and show("b", 1))
print(show("a", 1) and show("b", 0))
print(show("a", 1) or show("b", 0))
print(show("a", 0) or show("b", 0) or show("c", 3) or show("d", 4))
show("a", 1) and show("b", 1)
if (show("a", 0) or show("b", 1)) and not show("c", 0):
    print("yes")
if show("a", 0) and show("b", 1) or show("c", 0):
    print("no")

# The operator must not change the variable too early.
x = 5
x = x and x + 1
x = 0 or x * 2
print(x)


def in_function(y):
    y = (y and 0) or y + 1
    y = y and (0 or y)
    return y


print(in_function(1), in_function(0), in_function(-1))
