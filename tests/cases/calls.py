# Decorators are evaluated from top to bottom and called from bottom to top.
def show(name):
    print("evaluate", name)
    def decorate(function):
        print("call", name, function.__name__)
        return function
    return decorate
@show("a")
@show("b")
def f(x=print("default")) -> print("annotation"):
    return 1
print(f())
# ---
# Default values, then those of keyword-only parameters, then annotations. The annotations of parameters before / come after the others.
def show(name):
    print(name)
    return name
def f(p: show("P") = show(1), /, a: show("A") = show(2), *r: show("R"), k: show("K") = show(3), m, n=show(4), **w: show("W")) -> show("E"):
    pass
print(f.__defaults__, f.__kwdefaults__)
print(f.__annotations__)
# ---
# Decorators come before the default values.
def show(name, result=None):
    print(name)
    return result
@show("decorator", lambda f: f)
def f(a: show("annotation") = show("default")):
    pass
# ---
# Annotations of local variables are not evaluated, and those of parameters are.
def show(name):
    print(name)
def f(a: show("parameter")):
    x: show("local") = 1
    y: show("local without value")
    return x
print(f(0))
# ---
# A name with only an annotation is a local variable.
# raises: UnboundLocalError
def f():
    x: int
    return x
x = 1
f()
# ---
# Private names of parameters, default values and annotations are mangled.
_C__d = "default"
_C__t = "type"
class C:
    def __f(self, __a: __t, *, __k: __t = __d) -> __t:
        return __a, __k
    def g(self):
        return self.__f(1)
print(C().g())
print(C._C__f.__name__, C._C__f.__qualname__, C._C__f.__kwdefaults__, C._C__f.__annotations__)
# ---
# An annotation of *args with a star takes the only item.
def f(*a: *[int]): pass
print(f.__annotations__)
# ---
# An annotation of *args with a star and too many items.
# raises: ValueError
def f(*a: *[int, str]): pass
# ---
# A default value is evaluated once.
def f(a, items=[]):
    items.append(a)
    return items
f(1)
print(f(2))
# ---
# A default value reads the old value of the same name.
def f(g):
    def g(a=g):
        return a
    return g()
print(f(5))
# ---
# A variable keeps its value if its decorator fails.
# raises: ZeroDivisionError
def outer():
    x = "old"
    def show(): print(x)
    def fail(function):
        show()
        1 // 0
    @fail
    def x(): pass
outer()
# ---
# The line of a failing decorator is that of the decorator.
# raises: ZeroDivisionError
def fail(function): return 1 // 0
@fail

# comment
def f(): pass
# ---
# All kinds of parameters.
def f(a, b=2, /, c=3, *d, e, g=7, **h):
    print(a, b, c, d, e, g, h)
f(1, e=5)
f(1, 2, 3, 4, 5, e=6, g=7, x=8, a=9)
# ---
# Closures share the variable and not its value.
def f():
    x = 1
    def get(): return x
    def set(value):
        nonlocal x
        x = value
    set(5)
    print(get(), x)
    x = 6
    print(get())
f()
# ---
# Every call creates its own variables.
def counter(n):
    def step(by=1):
        nonlocal n
        n += by
        return n
    return step
a, b = counter(0), counter(10)
a(); a()
print(a(), b(5))
# ---
# A captured parameter keeps its argument. This also goes for *args, **kwargs and keyword-only ones.
def f(a, *b, c, **d):
    return lambda: (a, b, c, d)
print(f(1, 2, 3, c=4, e=5)())
# ---
# A variable goes through functions that do not use it.
def f(x):
    def g():
        def h():
            return lambda: x
        return h
    return g
print(f("deep")()()())
# ---
# Free variables in another order than in the function around.
def f(b, a, c):
    def g(): return a, b, c
    def h(): return c, b
    return g(), h()
print(f(1, 2, 3))
# ---
# A free variable without a value.
# raises: NameError
def f():
    def g(): return x
    g()
    x = 1
f()
# ---
# A function can call itself and one that comes later.
def f(n):
    def even(n): return True if n == 0 else odd(n - 1)
    def odd(n): return False if n == 0 else even(n - 1)
    return even(n)
print(f(10), f(7))
# ---
# lambda with default values and stars.
f = lambda a, /, b=2, *c, d=4, e, **g: (a, b, c, d, e, g)
print(f(1, e=5), f(1, 2, 3, d=0, e=5, x=6), f.__name__, f.__qualname__, f.__doc__)
# ---
# The default value of a lambda is evaluated before the call.
def f(x):
    x = lambda a=x: a
    return x()
print(f(3))
# ---
# A lambda in the arguments keeps the arguments before it.
def f(b, a):
    print(1, (lambda x=2: (a, b, x))(), 3)
f("b", "a")
# ---
# A lambda with a condition returns either side.
f = lambda a: "yes" if a else "no"
print(f(1), f(0))
# ---
# A string in a lambda is not a doc string.
print((lambda: "text").__doc__, (lambda: "text")())
# ---
# The doc string is the first string of the body.
def a(): "one" 'two'
def b():
    pass
    "no"
def c(): f"no"
def d(): b"no"
def e(): "a" + "b"
def f(): ("yes")
def g(): r"\n"
def h(): return "no"
print(a.__doc__, b.__doc__, c.__doc__, d.__doc__, e.__doc__, f.__doc__, g.__doc__, h.__doc__)
# ---
# A comprehension keeps its variables for itself.
x = "outside"
print([x for x in "abc"], x)
def f():
    x = 1
    y = [x for x in "ab"]
    return x, y
print(f())
# ---
# The first iterable belongs to the scope outside.
def f(x):
    return [x for x in x], {x for x in x} == set(x), {x: 1 for x in x}
print(f("ab"))
# ---
# The other iterables see the variables of the comprehension.
print([(x, y) for x in [[1, 2], [3]] for y in x])
# ---
# Several for and if.
print([(x, y, z) for x in range(6) if x % 2 if x > 1 for y in range(x) if y != 2 for z in (x, y) if z])
# ---
# A comprehension in the arguments keeps the arguments before it.
def f(a):
    print(1, [x + a for x in range(3)], 2, {x: a for x in range(2)}, 3)
f(5)
# ---
# The target of an assignment can appear in the comprehension.
def f(a):
    a = [a + x for x in range(3)]
    a = {x: a for x in a}
    return a
print(f(1))
# ---
# All functions of one run share the variable.
print([f() for f in [lambda: x for x in range(3)]])
# ---
# Every run in a loop has its own variable.
def f():
    all = []
    for i in range(3):
        all.append([lambda: x + i for x in range(i + 1)])
    return [g() for fs in all for g in fs]
print(f())
# ---
# A run inside of another comprehension has its own variable.
print([[g() for g in fs] for fs in [[lambda: (x, y) for y in range(x)] for x in range(1, 4)]])
# ---
# A lambda can capture the variables of a comprehension and of the function.
def f(n):
    return [g(1) for g in [lambda a, b=x: (a, b, x, n) for x in range(2)]]
print(f(9))
# ---
# A variable from an earlier run is not visible.
# raises: UnboundLocalError
def f():
    for i in range(2):
        print([x for y in [1] if i == 0 or x for x in [1]])
f()
# ---
# A variable of a second for that is read too early.
# raises: UnboundLocalError
def f(a):
    return [z for x in a if z for z in a]
f([1])
# ---
# An empty iterable.
print([x for x in []], {x for x in []}, {x: x for x in []})
# ---
# In a dictionary comprehension the key comes before the value, and the last value counts.
def show(x):
    print(x)
    return x
print({show(x % 2): show(x * 10) for x in range(3)})
# ---
# The value of a dictionary comprehension changes the variable that is the key.
def f():
    y = 0
    return {y: (y := x) for x in [1, 2, 3]}
print(f())
# ---
# := in a comprehension assigns a variable of the function.
def f():
    total = 0
    parts = [total := total + x for x in range(4)]
    return total, parts
print(f(), [last := x for x in "ab"], last)
# ---
# A comprehension in a class body does not see the class, except for the first iterable.
y = "global"
class C:
    y = [1, 2]
    z = [(x, y) for x in y]
print(C.z)
# ---
# A comprehension in a class body inside a function.
def f(y):
    class C:
        y = "class"
        z = [y for x in range(2)]
        g = [lambda: (x, y) for x in range(2)]
    return C.z, C.g[0]()
print(f("function"))
# ---
# Targets with several names, a star, an attribute and an item.
class A: pass
def f():
    a = A()
    items = [0]
    print([(x, y) for x, (y, *z) in [(1, "ab"), (2, "cde")]])
    print([z for x, *z in ["abc", "d"]])
    print([a.x for a.x in "ab"], a.x)
    print([items[0] for items[0] in "ab"], items)
    print([(items, b, c) for items[0], (b, *c) in [(1, "xyz"), (2, "uv")]])
f()
# ---
# The target of a comprehension with the wrong number of items.
# raises: ValueError
[x for x, y in [(1, 2),
  (3, 4, 5)]]
# ---
# An iterable that is not one.
# raises: TypeError
[x
 for x in "a" for y in
 5]
# ---
# An element of a set that cannot be hashed.
# raises: TypeError
{
    x
    for x in [[]]
}
# ---
# A comprehension leaves the variable as it is if it fails. Here it still has its old value.
# raises: ZeroDivisionError
def f():
    x = "old"
    def show(): return x
    return [1 // y for y in [1, 0]
            if print(show()) is None]
f()
# ---
# A comprehension inside a condition of a loop.
def f(n):
    while [x for x in range(n) if x > 1]:
        n -= 1
    return n
print(f(5))
# ---
# A generator expression is not a part of this step.
# waits for: a generator expression
print(sum(x for x in range(3)))
# ---
# Every kind of parameter, filled in every way.
def f(a, b=2, /, c=3, *rest, d, e=5, **others):
    print(a, b, c, rest, d, e, others)


f(1, d=4)
f(1, 20, 30, 40, 50, d=4, e=6, g=7)
f(*[1, 20], *(30,), d=4, **{"h": 8}, i=9)
f(1, d=4, a=10, b=20)
# ---
# A positional-only name can come again as a keyword.
def f(a, /, **others):
    print(a, others)


f(1, a=2)
f(1, **{"a": 3})
# ---
# One argument is missing.
# raises: TypeError
def f(a): pass
f()
# ---
# Two arguments are missing.
# raises: TypeError
def f(a, b, c): pass
f(1)
# ---
# Three arguments are missing.
# raises: TypeError
def f(a, b, c): pass
f()
# ---
# A missing argument after one that came as a keyword.
# raises: TypeError
def f(a, b, c): pass
f(1, c=3)
# ---
# A keyword-only argument is missing.
# raises: TypeError
def f(a, *, b): pass
f(1)
# ---
# Several keyword-only arguments are missing.
# raises: TypeError
def f(*, a, b=1, c, d): pass
f(b=2)
# ---
# Missing positional arguments win over keyword-only ones.
# raises: TypeError
def f(a, *, b): pass
f()
# ---
# Too many arguments for a function without parameters.
# raises: TypeError
def f(): pass
f(1)
# ---
# Too many arguments for one parameter.
# raises: TypeError
def f(a): pass
f(1, 2)
# ---
# Too many arguments for parameters with default values.
# raises: TypeError
def f(a, b=1, c=2): pass
f(1, 2, 3, 4)
# ---
# Too many arguments and a keyword-only one.
# raises: TypeError
def f(a, *, b): pass
f(1, 2, b=3)
# ---
# Too many arguments and two keyword-only ones.
# raises: TypeError
def f(a, *, b, c=1): pass
f(1, 2, 3, b=3, c=4)
# ---
# Too many arguments, and a keyword-only one is missing.
# raises: TypeError
def f(a, *, b): pass
f(1, 2)
# ---
# A keyword that no parameter has.
# raises: TypeError
def f(a): pass
f(1, b=2)
# ---
# The unknown keyword wins over the missing argument.
# raises: TypeError
def f(a): pass
f(b=2)
# ---
# A similar name is not suggested in the message itself.
# raises: TypeError
def f(value): pass
f(valeu=2)
# ---
# The same parameter twice.
# raises: TypeError
def f(a, b): pass
f(1, a=2)
# ---
# A positional-only parameter by its name.
# raises: TypeError
def f(a, /): pass
f(a=1)
# ---
# Two positional-only parameters by their names.
# raises: TypeError
def f(a, b, /, c): pass
f(b=1, a=2, c=3)
# ---
# A positional-only name next to an unknown one.
# raises: TypeError
def f(a, /): pass
f(1, a=1, b=2)
# ---
# The message has the qualified name.
# raises: TypeError
class C:
    def method(self, a): pass


C().method()
# ---
# A method without parameters.
# raises: TypeError
class C:
    def method(): pass


C().method()
# ---
# A lambda in a message.
# raises: TypeError
(lambda a: a)()
# ---
# A name inside of a function in a message.
# raises: TypeError
def outer():
    def inner(a): pass
    inner(1, 2)


outer()
# ---
# Two keywords from two mappings.
# raises: TypeError
def f(**others): pass
f(**{"a": 1}, **{"a": 2})
# ---
# A keyword and a mapping with the same name.
# raises: TypeError
def f(**others): pass
f(a=1, **{"a": 2})
# ---
# Keywords for a built-in function that takes none.
# raises: TypeError
len(object=[])
# ---
# Too many arguments for a built-in function.
# raises: TypeError
len([], [])
# ---
# A default value is shared by all calls.
def f(value, items=[]):
    items.append(value)
    return items


print(f(1), f(2), f(3, []), f(4))
# ---
# A keyword-only default value is shared too.
def f(value, *, items=[]):
    items.append(value)
    return items


print(f(1), f(2))
# ---
# Two functions share a variable.
def counter():
    count = 0

    def add():
        nonlocal count
        count += 1

    def get():
        return count

    return add, get


add, get = counter()
add()
add()
print(get())
add2, get2 = counter()
add2()
print(get(), get2())
# ---
# nonlocal goes to the closest function that has the name.
def outer():
    x = 1

    def middle():
        x = 2

        def inner():
            nonlocal x
            x = 3

        inner()
        return x

    return middle(), x


print(outer())
# ---
# A free variable that has no value yet.
# raises: NameError
def outer():
    def inner():
        return x

    inner()
    x = 1


outer()
# ---
# A free variable that was deleted.
# raises: NameError
def outer():
    x = 1

    def inner():
        return x

    del x
    inner()


outer()
# ---
# A captured variable of the function itself that has no value yet.
# raises: UnboundLocalError
def outer():
    def inner():
        return x

    print(x)
    x = 1


outer()
# ---
# A captured variable cannot be deleted twice.
# raises: UnboundLocalError
def outer():
    x = 1

    def inner():
        return x

    del x
    del x


outer()
# ---
# Stars take any iterable, and two stars any mapping.
class Mapping:
    def keys(self):
        return ["a", "b"]

    def __getitem__(self, key):
        return key + "!"


class Items:
    def __getitem__(self, index):
        return (10, 20, 30)[index]


def f(*rest, **others):
    print(rest, others)


f(*"ab", *range(2), *{1: 2}, *Items(), **Mapping())
f(**{"x": 1}, y=2, **Mapping())
# ---
# A mapping of another type can bring a name twice.
# raises: TypeError
class Mapping:
    def keys(self):
        return ["a", "a"]

    def __getitem__(self, key):
        return key


def f(**others): pass
f(**Mapping())
# ---
# The dictionary of the arguments is always a new one.
def f(**others):
    others["b"] = 2


d = {"a": 1}
f(**d)
print(d)
# ---
# A decorator with arguments.
def times(count):
    def decorate(function):
        def call(*rest, **others):
            for i in range(count):
                function(*rest, **others)
        return call
    return decorate


@times(2)
def greet(name, end="!"):
    print("hello", name, end)


greet("you")
greet(name="me", end="?")
# ---
# The result of a keyword call goes to any variable.
def f(a, b):
    return a - b


def g():
    x = f(b=1, a=5)
    y = f(5, b=x)
    return x, y, f(b=y, a=x)


print(g())
# ---
# An expression as the called object.
def f():
    return lambda *rest: rest


print(f()(1, 2), [f][0]()(3), (f if f else None)()())
# ---
# A name that a caller changes while the arguments are evaluated.
def f(a):
    return "first", a


def change():
    global f
    f = None
    return 1


print(f(change()))
# ---
# An integer cannot be called.
# raises: TypeError
5()
# ---
# None from a function cannot be called.
# raises: TypeError
def f(): pass
f()()
# ---
# An object with __call__ gets everything.
class C:
    def __call__(self, *rest, **others):
        return rest, others


c = C()
print(c(), c(1, 2), c(1, a=2), c(*[1], **{"b": 3}))
# ---
# __call__ can be an object with __call__ itself.
class Inner:
    def __call__(self, *rest):
        return "inner", rest


class C:
    __call__ = Inner()


print(C()(1, 2))
# ---
# __call__ on the object does not count.
# raises: TypeError
class C: pass
c = C()
c.__call__ = lambda: 1
c()
# ---
# A built-in name can be replaced and comes back.
print(len("abc"))
len = lambda value: "mine"
print(len("abc"))
del len
print(len("abc"))
# ---
# A built-in name that the program did not assign cannot be deleted.
# raises: NameError
del len
# ---
# A name can get the value of the built-in one.
len = len
print(len("ab"))
del len
print(len("abc"))
# ---
# A deleted built-in name cannot be deleted again.
# raises: NameError
len = 1
del len
del len
# ---
# A function can delete its own global name.
# raises: NameError
def f():
    global f
    del f
    return "done"


print(f())
f
# ---
# Functions have attributes.
def f(): "text"
f.count = 1
f.count += 1
print(f.count, f.__name__, f.__qualname__, f.__doc__, f.__defaults__)
f.__name__ = "g"
f.__defaults__ = (1,)
print(f.__name__, f.__qualname__)
# ---
# New default values count at the next call.
# raises: TypeError
def f(a, b=1, *, c=2):
    return a, b, c


f.__defaults__ = (10, 20)
f.__kwdefaults__ = {"c": 30}
print(f(), f(1), f(c=3))
f.__defaults__ = None
f()
# ---
# Many arguments and many local variables.
def f(a, b, c, d, e, g, h, i, j, k, l, m):
    n = o = p = q = r = a
    return a + b + c + d + e + g + h + i + j + k + l + m + n + o + p + q + r


print(f(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12), f(*range(12)))
# ---
# A recursion through a closure.
def outer(limit):
    def inner(n):
        return n if n >= limit else inner(n + 1)
    return inner(0)


print(outer(50))
# ---
# A keyword can be an instance of a subclass of str.
class S(str): pass
def f(a, **kw): print(a, kw)
f(**{S('a'): 5, S('b'): 6})
# ---
# Such keywords, with every other kind of parameter.
class S(str):
    def __hash__(self):
        x = [1, 2, 3]
        return str.__hash__(self)
    def __eq__(self, other):
        x, y, z = 1, 2, 3
        return str.__eq__(self, other)
def f(a, b=2, /, c=3, *rest, d, e=5, **others):
    g = [a, b, c]
    print(a, b, c, rest, d, e, others, g)
f(1, **{S('d'): 4, S('x'): 7, S('y'): 8})
f(1, 2, 3, 4, 5, **{S('x'): 7, 'e': 1, S('d'): 4, S('z'): 8})
# ---
# Such keywords for __init__ and __new__.
class S(str): pass
class A:
    def __new__(cls, *rest, **others):
        print(rest, others)
        return object.__new__(cls)
    def __init__(self, a, *rest, b=0, **others):
        self.all = a, rest, b, others
print(A(1, 2, **{S('x'): 3, S('b'): 4, S('y'): 5}).all)
# ---
# Such keywords for a function that captures variables.
class S(str): pass
def outer(p, q):
    def inner(a, *rest, **others):
        nonlocal p
        p += 1
        return p, q, a, rest, others
    return inner
f = outer(10, [20])
print(f(1, 2, **{S('x'): 3, S('y'): 4}), f(**{S('x'): 3, S('a'): 4}))
# ---
# Such keywords for a method and for an object that can be called.
class S(str): pass
class A:
    def f(self, a, **others): return self is x, a, others
    __call__ = f
x = A()
print(x.f(**{S('a'): 1, S('b'): 2}), x(**{S('b'): 1, S('a'): 2}))
# ---
# A keyword is compared with its own __eq__.
class S(str):
    def __eq__(self, other):
        print("eq", str.__str__(self), str.__str__(other))
        return str.__eq__(other, "b")
    def __hash__(self): return 1
def f(a=1, b=2, **others): return a, b, others
print(f(**{S('zzz'): 5}))
# ---
# The comparison of a keyword fails.
# raises: ZeroDivisionError
class S(str):
    def __eq__(self, other): return 1 // 0
    def __hash__(self): return 1
def f(a=1, **others): pass
f(**{S('a'): 5})
# ---
# The hash of a keyword fails while the arguments are given to the parameters.
# raises: ZeroDivisionError
class S(str):
    count = 0
    def __hash__(self):
        S.count = S.count + 1
        return 1 // (2 - S.count)
def f(a=1, **others): return others
d = {S('x'): 5}
f(**d)
# ---
# The comparison of a keyword calls the same function.
class S(str):
    def __eq__(self, other): return f(1, **{'c': 2}) == other
    def __hash__(self): return 1
def f(a, b=5, **others):
    x = [a, b]
    return x, others
print(f(**{S('q'): 5, S('r'): 6, 'a': 1}))
# ---
# An error of the iterable after a star is not replaced, and nothing else runs.
# raises: IndexError
class A:
    def __str__(self):
        print("never")
        return self.missing
class B:
    def __iter__(self): return [][0]
A()(*B())
# ---
# An error of __getitem__ after a star is not replaced either.
# raises: ZeroDivisionError
class A:
    def __str__(self): return self.missing
class B:
    def __getitem__(self, index): return 1 // 0
A()(*B())
# ---
# A TypeError of the iterable after a star is not replaced.
# raises: TypeError
class A:
    def __str__(self): return self.missing
class B:
    def __iter__(self): return None + 1
A()(*B())
# ---
# The message about a star asks the object that is called.
# raises: TypeError
class A:
    def __str__(self):
        print("asked")
        return "text"
A()(*5)
# ---
# An integer cannot be called, also with a wrong keyword.
# raises: TypeError
5(**{1: 2})
# ---
# A class without parameters counts before it looks at the keywords.
# raises: TypeError
class C: pass
C(**{1: 2})
# ---
# A class with a constructor looks at the keywords first.
# raises: TypeError
class C:
    def __init__(self): pass
C(1, **{1: 2})
# ---
# A function looks at all keywords first.
# raises: TypeError
def f(): pass
f(1, **{'x': 1, 1: 2})
# ---
# A built-in function looks at the keywords first.
# raises: TypeError
len(**{1: 2})
# ---
# An object with __call__ looks at the keywords first.
# raises: TypeError
class C:
    def __call__(self): pass
C()(1, **{1: 2})
# ---
# object without parameters and a wrong keyword.
# raises: TypeError
object(**{1: 2})
# ---
# A list and a wrong keyword.
# raises: TypeError
list(**{1: 2})
# ---
# A class with its own __new__ looks at the keywords first.
# raises: TypeError
class C:
    def __new__(cls): pass
C(1, **{1: 2})
# ---
# More default values than parameters.
# raises: TypeError
def f(a, b): pass
f.__defaults__ = (1, 2, 3)
f(1, 2, 3)
# ---
# A deleted __name__ is that of the built-in names.
print(__name__)
del __name__
print(__name__)
# ---
# The text of a keyword in a message comes from its __str__.
# raises: TypeError
class S(str):
    def __str__(self): return "other"
def f(a): pass
f(1, **{S("a"): 2})
# ---
# The message about positional parameters does not use the __str__ of the keyword.
# raises: TypeError
class S(str):
    def __str__(self): return 1 // 0
def f(a, b, /): pass
f(1, **{S("b"): 2, S("a"): 3})
# ---
# An error from the __str__ of a keyword stays.
# raises: ZeroDivisionError
class S(str):
    def __str__(self): return 1 // 0
def f(a): pass
f(1, **{S("b"): 2})
# ---
# A keyword is compared with positional parameters only for the message.
# raises: TypeError
class S(str):
    def __eq__(self, other):
        print(repr(self), repr(other))
        return str.__eq__(self, "x") and other == "a"
    def __hash__(self): return 5
def f(a, b, /, c=3): pass
f(1, 2, **{S("x"): 2})
# ---
# A keyword can be equal to a parameter with another name.
class S(str):
    def __eq__(self, other): return other == "z"
    def __hash__(self): return 5
def f(*, a, z, k=1): return a, z, k
print(f(**{S("x"): 2, "a": 6}))
# ---
# A class whose __call__ cannot be called.
# raises: TypeError
class C: __call__ = 5
C()(**{1: 2})
# ---
# A deleted __name__ can be deleted only once.
# raises: NameError
del __name__
__name__ = "own"
del __name__
print(__name__)
del __name__
# ---
# The result of a call with a star goes to its own variable, not to the next one.
def lengths():
    x = 10
    y = 20
    x = len(*[[1, 2, 3]])
    y2 = y
    return x, y, y2
print(lengths())
def nested(*items):
    first = len(*items)
    second = sorted(*items)
    third = first
    return first, second, third
print(nested([3, 1, 2]))
# ---
# Bound methods of built-in objects, called with a star.
items = [1]
print(items.__len__(*[]), 5)
print(items.__len__(*[]))
def f():
    items = []
    a = items.append(*[7])
    b = items
    return a, b
print(f())
# ---
# Classes and objects without a Python __init__, called with stars.
class Plain: pass
class New:
    def __new__(cls, *args, **keywords):
        return args, keywords
class Called:
    def __call__(self, *args): return args
def f():
    one = Plain(*[])
    two = 2
    three = New(*[1, 2], **{"k": 3})
    four = 4
    five = Called()(*(5, 6))
    six = 6
    seven = Plain(**{})
    eight = list(*[(8, 9)])
    nine = two
    return type(one) is Plain, two, three, four, five, six, type(seven) is Plain, eight, nine
print(f())
# ---
# An empty ** and a star, in places where the next instruction writes elsewhere.
def f():
    a = b = c = 0
    a = len("ab", **{})
    b = len(*["abc"], **{})
    c = dict(**{"x": 1})
    return a, b, c
print(f())
print(len(*["ab"]) + len(*["abc"]), [len(*["a"]), len(*["ab"])], (len(*[""]), 1))
# ---
# One list or tuple after `*`. The callee gets the items from before the call.
items = [1, 2, 3]
def f(*rest):
    items.clear()
    items.append([str(i) * 9 for i in range(50)])
    return rest
def g(a, b=5, *rest, k=7):
    items.append(a)
    return a, b, rest, k
print(f(*items), len(items))
items = [[1], "b"]
print(g(*items), items, g(*items, k=8), items, g(*(1,)), g(*(1, 2, 3)), g(*[1]))
class Keys:
    def keys(self): items.clear(); items.append("late"); return ["k"]
    def __getitem__(self, key): return key * 2
print(g(*items, **Keys()), items)
def late():
    items.append("argument")
    return 1
print(g(*items, k=late()), items)
# ---
class A:
    def __init__(self, *rest): self.rest = rest
    def m(self, *rest): return rest
    def __call__(self, *rest): return ("call", rest)
    @classmethod
    def c(cls, *rest): return cls.__name__, rest
    @staticmethod
    def s(*rest): return rest
for items in [], [1], [1, 2], (), (1,), list(range(300)):
    a = A(*items)
    print(a.rest == tuple(items), len(a.m(*items)), len(a(*items)[1]), len(A.c(*items)[1]), len(a.s(*items)), len(A.m(a, *items)))
print(len(*[[1, 2]]), str(*[5]), int(*["12"]), str(*(5,)), [].append(*[3]), "a-b".split(*["-"]), dict(*[[(1, 2)]]))
print([1, 2].index(*(2,)), A.m(*[A(), 1]), list.pop(*[[1, 2, 3], 0]))
# ---
class L(list):
    def __iter__(self): return iter(["own"])
class T(tuple):
    def __iter__(self): return iter(["own", "two"])
class M(list): pass
def f(*rest): return rest
print(f(*L([1, 2])), f(*T((1, 2, 3))), f(*M([1, 2])), f(*"ab"), f(*{1: 2}), f(*range(3)), f(*{5}))
# ---
# A list looks empty while it is sorted.
def f(*rest): return rest
items = [3, 1, 2]
seen = []
def key(x):
    seen.append(f(*items))
    return x
items.sort(key=key)
print(items, seen)
# ---
def f(n, *rest): return n if n == 0 else f(*[n - 1, *rest, n])
print(f(100))
def g(items): return len(items) if len(items) > 50 else g(*[items + [str(len(items))]])
print(g([]))
# ---
# raises: RecursionError
def f(*rest): return f(*rest)
f(1, 2)
# ---
# raises: RecursionError
items = [1, 2]
def f(*rest): return f(*items)
f()
# ---
# raises: TypeError
def f(a, b): pass
items = [1, 2, 3]
f(*items)
# ---
# raises: TypeError
def f(a, b): pass
f(*[1])
# ---
# raises: TypeError
items = [1]
items(*items)
# ---
# Classes that are found through an attribute.
class Outer:
    class Inner:
        def __init__(self, x=1, *rest, key=None):
            self.values = (x, rest, key)
    class Plain:
        pass
    def __init__(self, maker):
        self.maker = maker
    def make(self):
        return self.Inner(7), self.maker(8)
print(Outer.Inner(4).values, Outer.Inner().values, Outer.Inner(1, 2, 3).values)
print(Outer.Inner(key=5).values, Outer.Inner(1, key=5).values, Outer.Inner(*[1, 2]).values, Outer.Inner(**{"x": 3}).values)
outer = Outer(Outer.Inner)
print([made.values for made in outer.make()], outer.maker(9).values, outer.Inner(1).values)
print(type(Outer.Plain()).__name__, type(outer.Plain()).__name__)
Outer.Inner.again = Outer
print(type(Outer.Inner.again(3)).__name__, Outer.Inner(2).again(4).maker)
for number in range(3):
    print(Outer.Inner(Outer.Inner(number)).values[0].values)
# ---
# raises: TypeError
class Outer:
    class Inner:
        def __init__(self, x): pass
Outer.Inner()
# ---
# raises: TypeError
class Outer:
    class Inner:
        def __init__(self): return 5
Outer.Inner()
