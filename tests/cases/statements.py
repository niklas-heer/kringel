# The value is evaluated before the targets, and the targets from left to right.
def show(name, value=None):
    print(name)
    return value
class Box: pass
b = Box()
d = {}
show("object", b).x = show("dictionary", d)[show("key", 1)] = y = show("value", 5)
print(b.x, d, y)
# ---
# A sequence is unpacked before anything is assigned, then from left to right.
a, b = 1, 2
a, b = b, a
print(a, b)
i, x = 0, [10, 20]
i, x[i] = 1, 30
print(i, x)
(a, [b, c]), d = (1, "xy"), 3
print(a, b, c, d)
# ---
# A star takes the items that are left as a list.
a, *b, c = 1, 2, 3, 4
print(a, b, c)
*a, b = "x"
print(a, b)
first, *(second, *third) = "abcd"
print(first, second, third)
# ---
# An iterable with too few items has its own message.
# raises: ValueError
a, b, *c = [1]
# ---
# An iterable with too many items has its own message.
# raises: ValueError
a, b = 1, 2, 3
# ---
# A value that is not iterable cannot be unpacked.
# raises: TypeError
a, b = 5
# ---
# A sequence that is too long assigns nothing.
# raises: ValueError
def f():
    x, y = 1, 2
    print(x, y)
    x, y = "abc"
f()
# ---
# An augmented assignment evaluates the parts of its target once.
def show(name, value=None):
    print(name)
    return value
class Box: pass
b = Box()
b.x = 1
show("object", b).x += show("value", 2)
d = {1: [0]}
show("dictionary", d)[show("key", 1)] += show("list", [5])
print(b.x, d)
# ---
# An augmented assignment changes a list itself.
a = b = [1]
a += (2,)
print(a, b, a is b)
a = a + [3]
print(a, b, a is b)
# ---
# An augmented assignment reads its target before the right side.
def f(x):
    x += (x := 10)
    print(x)
f(1)
# ---
# An augmented assignment in a tuple changes the list and then fails.
# raises: TypeError
t = ([1],)
def f():
    t[0] += [2]
print(t)
f()
# ---
# An augmented assignment needs a value to start from.
# raises: UnboundLocalError
def f():
    x += 1
f()
# ---
# A loop leaves its variable as it was if there are no items.
x = "old"
for x in []: pass
print(x)
for x in [1, 2]: pass
print(x)
# ---
# The variable of a loop without items is unset.
# raises: UnboundLocalError
def f():
    for x in []: pass
    return x
f()
# ---
# `else` runs only if the loop did not end with `break`.
for stop in [2, 9]:
    for x in 1, 2, 3:
        if x == stop: break
        if x == 1: continue
        print("x", x)
    else:
        print("no break")
print("end", x)
# ---
# A loop can assign its items to any target.
class Box: pass
b, d = Box(), {}
for b.x in 1, 2: print(b.x)
for d[b.x] in "ab": print(d)
for i, (j, *k) in [(1, "abc"), (2, "d")]: print(i, j, k)
# ---
# A loop sees items that its body adds to the list.
x = [3]
for y in x:
    if y: x.append(y - 1)
print(x)
# ---
# Changing the variable of the iterable does not change the loop.
def f(a):
    for a in a: print(a)
    return a
print(f([1, 2]))
# ---
# Only an iterable can be in a loop.
# raises: TypeError
for x in 5: pass
# ---
# `del` removes names, attributes, items and nested targets.
# raises: UnboundLocalError
class Box: pass
def f():
    b, d, x, y = Box(), {1: 2, 3: 4}, 5, 6
    b.z = 1
    del d[1], (b.z, [x])
    print(d, hasattr(b, "z"), y)
    del y
    y = 7
    print(y)
    return x
f()
# ---
# `del` of a missing global name fails.
# raises: NameError
x = 1
del x
del x
# ---
# `del` in a loop can unset a variable for the next round.
# raises: UnboundLocalError
def f():
    x = 1
    for i in 1, 2:
        print(x)
        del x
f()
# ---
# An assertion evaluates its message only if it fails.
# raises: AssertionError
def show(value):
    print("show", value)
    return value
assert show(1), show("not evaluated")
assert (show(0) or
        show("")), show("message")
# ---
# An assertion without a message has none.
# raises: AssertionError
assert []
# ---
# Annotations of simple names are stored in a module.
def show(value):
    print("show", value)
    return value
class Box: pass
b = Box()
x: show("int") = show(1)
y: show("str")
(z): show("not stored") = 3
b.x: show("not stored") = 4
print(__annotations__, x, z, b.x)
# ---
# A function does not evaluate the annotations of its variables.
def f():
    x: print("never") = 1
    y: print("never")
    return x
print(f())
# ---
# A loop over every kind of iterable.
for x in [1], (2,), "3", {4: 5}, {6}, range(7, 9), b"0", {8: 9}.items():
    for y in x:
        print(y)
# ---
# A loop with a step, also backwards and empty.
for x in range(5, 0, -2):
    print(x)
for x in range(5, 0):
    print("never")
for x in range(10**20, 10**20 + 2):
    print(x)
# ---
# A loop over an object without __iter__.
class A:
    def __getitem__(self, index):
        if index == 3:
            return [][0]
        return index * 2


for x in A():
    print(x)
# ---
# A list that shrinks during a loop.
x = [1, 2, 3, 4]
for value in x:
    print(value)
    del x[0]
# ---
# continue and break in two loops.
for x in range(4):
    if x == 1:
        continue
    for y in range(4):
        if y == x:
            break
        print(x, y)
    else:
        print("else", x)
    if x == 2:
        break
# ---
# A comprehension with captured variables inside of a loop.
functions = []
for i in range(2):
    functions += [lambda: (i, j) for j in range(2)]
print([f() for f in functions])
# ---
# A comprehension in a function in a loop keeps one variable for each run.
def f():
    result = []
    for i in range(2):
        result.append([lambda: (i, j) for j in range(i + 1)])
    return [[g() for g in group] for group in result]


print(f())
# ---
# Unpacking from objects of every kind.
class A:
    def __iter__(self): return iter((1, 2))
a, b = A()
print(a, b)
a, b = {"x": 1, "y": 2}
print(a, b)
a, b = "éa"
print(a, b)
[a, (b, *c)] = range(1), [1, 2, 3]
print(a, b, c)
*a, = "ab"
print(a)
# ---
# An object raises an error during unpacking.
# raises: ZeroDivisionError
class A:
    def __iter__(self): return self
    def __next__(self): return 1 // 0
a = 5
a, b = A()
# ---
# An endless iterable has too many items.
# raises: ValueError
class A:
    def __iter__(self): return self
    def __next__(self): return 1
a, b = A()
# ---
# Too few items after a star.
# raises: ValueError
a, *b, c = [1]
# ---
# Unpacking a variable to itself.
x = [1, [2, 3]]
x, y = x
print(x, y)
y, x = y
print(x, y)
# ---
# An augmented assignment on a closure variable and an item.
def f():
    x = [1]
    def g():
        nonlocal x
        x += [2]
        x[0] += 5
    g()
    return x


print(f())
# ---
# A name that a function assigns later is local.
# raises: UnboundLocalError
x = 1
def f():
    print(x)
    x = 2
f()
# ---
# A global name that does not exist.
# raises: NameError
print(missing)
# ---
# A global name in a function that does not exist.
# raises: NameError
def f(): return missing
f()
# ---
# A deleted item of a dictionary.
# raises: KeyError
d = {1: 2}
del d[1]
print(d)
del d[1]
# ---
# An item of an integer cannot be deleted.
# raises: TypeError
x = 5
del x[0]
# ---
# An item of an integer cannot be assigned.
# raises: TypeError
x = 5
x[0] = 1
# ---
# An integer has no items.
# raises: TypeError
x = 5
x[0]
# ---
# An assertion with a message that is an object.
# raises: AssertionError
assert [], [1, 2]
# ---
# An assertion with several objects.
# raises: AssertionError
assert 0, (1, "a")
# ---
# Unpacking does not ask for the length of what it unpacks.
class Loud:
    def __init__(self, items): self.items = items
    def __iter__(self):
        print("iter")
        return iter(self.items)
    def __len__(self):
        print("len")
        return len(self.items)
first, *rest = Loud([1, 2, 3])
print(first, rest)
*rest, last = Loud("ab")
print(rest, last)
first, second = Loud((1, 2))
print(first, second)
[*everything] = Loud([])
print(everything)
# ---
# The items before the star come first. Only then does the list ask the iterator for its length.
class Both:
    def __init__(self, count): self.count = count
    def __iter__(self):
        print("iter")
        return self
    def __len__(self):
        print("len")
        return 2
    def __next__(self):
        print("next")
        self.count -= 1
        return self.count if self.count >= 0 else next(iter([]))
first, *rest = Both(3)
print(first, rest)
first, second, *rest, last = Both(3)
print(first, second, rest, last)
# ---
# raises: AttributeError
class B:
    def __iter__(self): return self
    def __next__(self): return [].x
    def __len__(self): return {}["len"]
a, *b = B()
# ---
# raises: ValueError
a, b, *c = iter([1])
# ---
# raises: ValueError
a, *b, c, d = iter([1, 2])
