# Zero-arg super() in a method with outer free variables so __class__ is not free[0].
def make_hierarchy(tag, offset):
    class Base:
        def compute(self, x):
            return (tag, x + offset)

    class Mid(Base):
        def compute(self, x):
            # Captures tag, offset, and __class__; a later local is in a cell too.
            extra = x * 2
            def capture():
                return (tag, offset, extra)
            return ("mid", super().compute(x), capture())

    class Leaf(Mid):
        def compute(self, x):
            return ("leaf", super().compute(x))

    return Leaf()


print(make_hierarchy("ok", 10).compute(5))
# ---
# Zero-arg super() when self is in a cell, reassigned, and with a later param in a cell.
class Base:
    def label(self):
        return ("Base", self.name)


class Sub(Base):
    def __init__(self, name):
        self.name = name

    def with_self_cell(self, other):
        def read_self():
            return self.name
        first = super().label()
        self = other
        second = super().label()
        return first, second, read_self()

    def with_second_cell(self, other):
        def read_other():
            return other.name
        return super().label(), read_other()


a = Sub("a")
b = Sub("b")
print(a.with_self_cell(b), a.with_second_cell(b))
# ---
# Zero-arg super() inside a class body fails with "no arguments".
# raises: RuntimeError
class A:
    super()
# ---
# Zero-arg super() with deleted self in a cell fails with "arg[0] deleted".
# raises: RuntimeError
class A:
    def f(self):
        def inner():
            return self
        del self
        super()


A().f()
# ---
# Zero-arg super() with deleted self in a plain function fails with "arg[0] deleted".
# raises: RuntimeError
def f(x):
    del x
    super()


f(1)
# ---
# Zero-arg super() with deleted __class__ cell fails with "empty __class__ cell".
# raises: RuntimeError
class A:
    def f(self):
        nonlocal __class__
        del __class__
        super()


A().f()
# ---
# super() on built-in subclass and user subclass of a built-in (MRO filling check).
class MyList(list):
    def size(self):
        return super().__len__()


items = MyList([1, 2, 3])
print(items.size(), super(bool, True).__class__, super(bool, True).__abs__())
# ---
# super() with a stand-in whose __class__ is customized, plus super().__class__.
class Base:
    def kind(self):
        return "Base"


class Sub(Base):
    pass


class Proxy:
    @property
    def __class__(self):
        return Sub


p = Proxy()
s = super(Sub, p)
print(s.kind(), s.__class__ is super, s.__self__ is p, s.__self_class__ is Sub)
# ---
# dir() and vars() in a class body and inside a comprehension in a class body.
class Box:
    x = 1
    in_body = "x" in vars() and "x" in dir()
    y = 2


print(Box.in_body, Box.x, Box.y)
# ---
# Closures with 1 cell, many cells, nonlocal mutation, and GC pressure.
def make_accumulator(a, b, c, d):
    total = [a, b]

    def step(x):
        nonlocal c, d
        c = c + x
        d = d + 1
        total.append(str(c) + ":" + str(d))
        return (len(total), c, d, total[-1])

    return step


acc = make_accumulator("p", "q", 10, 0)
print(acc(1), acc(2), acc(3))
# ---
# Trailing positional defaults, including positional-only params and mutable defaults.
def combine(a, /, b=10, c=20, d=None):
    if d is None:
        d = []
    d.append(a + b + c)
    return (a, b, c, d)


print(combine(1), combine(1, 2), combine(1, 2, 3), combine(1, 2, 3, [99]))
# ---
# Closure combined with trailing positional defaults and a defaulted param in a cell.
def make_fn(prefix):
    def fmt(a, b="mid", c="end"):
        def inner():
            return b
        return (prefix, a, inner(), c)
    return fmt


f = make_fn("pre")
print(f("x"), f("x", "y"), f("x", "y", "z"))
# ---
# Runtime __defaults__ mutation: replace, oversize, tuple subclass, and shrink.
class T(tuple):
    pass


def f(a, b=1, c=2):
    return (a, b, c)


print(f(0))
f.__defaults__ = (10, 20)
print(f(0), f(0, 1))
f.__defaults__ = (100, 200, 300, 400)
print(f(), f(5), f(5, 6))
f.__defaults__ = T(("x", "y"))
print(f("a"), f("a", "b"))
# ---
# Shrinking __defaults__ makes a call with too few args leave the fast path and raise.
# raises: TypeError
def f(a, b=1, c=2):
    return (a, b, c)


f.__defaults__ = (20,)
print(f(1, 2))
f(1)
# ---
# Clearing __defaults__ to None leaves the fast path and raises.
# raises: TypeError
def f(a=1):
    return a


print(f())
f.__defaults__ = None
f()
# ---
# Bound methods of plain, closure, and default-arg functions.
def make_cls(bias):
    class Counter:
        def __init__(self, base, step=1):
            self.base = base
            self.step = step

        def add(self, x, extra=0):
            return self.base + self.step + bias + x + extra

    return Counter


C = make_cls(100)
c = C(10)
m = c.add
print(m(5), m(5, 2), C(10, 3).add(5))
# ---
# Bound method with too many args leaves the fast path and raises.
# raises: TypeError
class C:
    def f(self, a=1):
        return a


m = C().f
print(m(), m(2))
m(2, 3)
# ---
# Closures and default-arg functions called from Rust (map, filter, sort, operators).
def make_helpers(offset):
    def key(x, scale=2):
        return (x + offset) * scale

    def keep(x, limit=0):
        return x + offset > limit

    return key, keep


key, keep = make_helpers(1)
xs = [3, -2, 1, 0]
print(list(map(key, xs)), list(filter(keep, xs)))
xs.sort(key=key)
print(xs)
# ---
# RecursionError through a closure with defaults.
# raises: RecursionError
def make_rec(step):
    def rec(n, acc=0):
        return rec(n + step, acc + 1)
    return rec


make_rec(1)(0)
# ---
# Single-dict f(**kw): exact dict with exact str keys, positional/kwonly/defaults/empty.
def f(a, b=2, *, c=3):
    return (a, b, c)


d1 = {"a": 10, "c": 30}
d2 = {"a": 1, "b": 20, "c": 30}
d_empty = {}
print(f(**d1), f(**d2), f(5, **{"b": 6}), f(*[7], **{"c": 8}), f(*(9,), **{"b": 10}))
print((lambda x=1, y=2: (x, y))(**d_empty))
# ---
# Single-dict f(**kw) into **kwargs-only functions: callee gets its own dict, gaps preserved.
def collect(**kw):
    kw["added"] = 99
    return kw


def with_posonly(a, /, **kw):
    kw["seen_a"] = a
    return kw


def with_varargs(*args, **kw):
    kw["n"] = len(args)
    return args, kw


src = {"x": 1, "drop": 0, "y": 2, "z": 3}
del src["drop"]
out = collect(**src)
print(out is src, out, src)
print(with_posonly(1, **{"a": 2, "b": 3}))
print(with_varargs(10, 20, **src))
empty = {}
out_empty = collect(**empty)
print(out_empty is empty, out_empty, empty)
# ---
# Single-dict f(**kw) where callee mutates the caller's dict inside its body.
shared = {"a": 1, "b": 2}


def mutate_both(**kw):
    shared["from_caller"] = 10
    kw["from_callee"] = 20
    return kw


res = mutate_both(**shared)
print(res, shared)
# ---
# Single-dict f(**kw) on bound methods, built-ins, and classes with default __new__.
class Point:
    def __init__(self, x, y=0):
        self.x = x
        self.y = y

    def shifted(self, dx, dy=0):
        return (self.x + dx, self.y + dy)


p = Point(**{"x": 3, "y": 4})
m = p.shifted
print((p.x, p.y), p.shifted(**{"dx": 1}), m(**{"dx": 2, "dy": 5}))
print(sorted([3, 1, 2], **{"reverse": True}), dict(**{"k": 7}))
# ---
# Custom iterable in f(*it, **d) mutating d (adding valid key and invalid non-str key) must not affect kwargs.
d = {"a": 1}


class MutIter:
    def __iter__(self):
        d["b"] = 2
        d[1] = 3
        return iter([10])


def f(x, **kw):
    return (x, kw)


print(f(*MutIter(), **d), d)
# ---
# Class with custom __new__ mutating d before __init__ must not affect __init__'s kwargs.
d = {"a": 1}


class CustomNew:
    def __new__(cls, **kw):
        d["late"] = 2
        print("new", kw)
        return super().__new__(cls)

    def __init__(self, **kw):
        print("init", kw)


CustomNew(**d)
print("after", d)
# ---
# Callable object whose __call__ descriptor mutates d before calling.
d = {"a": 1}


class CallDesc:
    def __get__(self, obj, cls):
        d["late"] = 2
        garbage = [str(i) for i in range(40)]
        return lambda **kw: (kw, len(garbage))


class CallableBox:
    __call__ = CallDesc()


print(CallableBox()(**d), d)
# ---
# str subclass key whose __eq__ mutates the caller's dict during binding.
class MutStr(str):
    def __eq__(self, other):
        d["extra"] = 99
        garbage = [str(i) for i in range(30)]
        return str.__eq__(self, other) and len(garbage) == 30

    def __hash__(self):
        return str.__hash__(self)


d = {MutStr("b"): 2, "a": 1}


def f(a, b, **kw):
    return (a, b, kw)


print(f(**d), d)
# ---
# str subclass key whose __hash__ raises inside **kwargs-only function must still run __hash__.
# raises: ZeroDivisionError
class BoomStr(str):
    count = 0

    def __hash__(self):
        BoomStr.count = BoomStr.count + 1
        return 1 // (2 - BoomStr.count)


def f(**kw):
    return kw


d = {BoomStr("x"): 1}
f(**d)
# ---
# dict subclass in f(**d) leaves exact-dict fast path cleanly.
class PlainDictSub(dict):
    pass


class CustomDictSub(dict):
    def keys(self):
        return ["a", "b"]

    def __iter__(self):
        return iter(["ignored"])

    def __getitem__(self, key):
        return key + "!"


def f(**kw):
    return (type(kw) is dict, kw)


p = PlainDictSub(x=1)
print(f(**p), f(**CustomDictSub(z=9)))
# ---
# Custom mapping with duplicate key and allocating callee __str__ (tests root protection).
# raises: TypeError
class DupMap:
    def keys(self):
        return ["a" + "", "a" + ""]

    def __getitem__(self, key):
        return 1


class LoudCallee:
    def __str__(self):
        junk = [str(i) for i in range(50)]
        return "Loud" + str(len(junk))

    def __call__(self, **kw):
        return kw


LoudCallee()(**DupMap())
# ---
# CPython error order: ** non-mapping beats * non-iterable.
# raises: TypeError
def f():
    pass


f(*1, **2)
# ---
# CPython error order: * non-iterable beats non-string key inside exact dict.
# raises: TypeError
def f():
    pass


f(*1, **{1: 2})
# ---
# CPython error order: non-mapping after ** on non-callable reports mapping error.
# raises: TypeError
5(**2)
# ---
# CPython error order: bool key in **kw raises keywords must be strings.
# raises: TypeError
def f(**kw):
    pass


f(**{True: 1})
# ---
# CPython error order: float key in **kw raises keywords must be strings.
# raises: TypeError
def f(**kw):
    pass


f(**{1.0: 1})
# ---
# Exact-dict fast binding hitting an unexpected keyword after binding an earlier parameter.
# raises: TypeError
def f(a, b=2):
    return (a, b)


f(**{"a": 1, "bad": 2})
# ---
# Exact-dict fast binding hitting a duplicate argument after binding an earlier parameter.
# raises: TypeError
def f(a, b):
    return (a, b)


f(1, **{"b": 2, "a": 3})
# ---
# Exact-dict fast binding hitting a positional-only parameter passed as keyword.
# raises: TypeError
def f(a, /, b=2):
    return (a, b)


f(1, **{"b": 2, "a": 3})
# ---
# Exact-dict fast binding resuming into general loop for a str subclass key after an exact key.
class SubStr(str):
    def __eq__(self, other):
        return other == "b"

    def __hash__(self):
        return 7


def f(a, b):
    return (a, b)


print(f(**{"a": 10, SubStr("alias"): 20}))
# ---
# CPython error order: custom mapping keys() error beats custom iterable __iter__() error.
# raises: ZeroDivisionError
class BadIter:
    def __iter__(self):
        return [][0]


class BadMap:
    def keys(self):
        return 1 // 0


def f():
    pass


f(*BadIter(), **BadMap())
# ---
# CPython error order: plain class with non-mapping after ** raises mapping error.
# raises: TypeError
class C:
    pass


C(**2)
# ---
# CPython error order: plain class with non-str key in **dict raises takes no arguments.
# raises: TypeError
class C:
    pass


C(**{1: 2})
# ---
# Missing positional-only argument even when **kwargs has the same name.
# raises: TypeError
def f(a, /, **kw):
    return (a, kw)


f(**{"a": 1})
# ---
# Too many positional arguments when **kwargs-only function uses exact-dict fast clone.
# raises: TypeError
def f(**kw):
    return kw


f(1, **{"a": 2})
# ---
# Multiple spreads and mixed keyword + spread still merge and catch duplicates.
# raises: TypeError
def f(**kw):
    return kw


print(f(**{"a": 1}, **{"b": 2}), f(a=1, **{"b": 2}))
f(**{"a": 1}, **{"a": 2})
# ---
# Dict/set literals above 8 entries (pre-reserved) and comprehensions with allocating keys.
class Key:
    def __init__(self, value):
        self.value = value

    def __hash__(self):
        junk = [str(i) for i in range(10)]
        return self.value + len(junk) - 10

    def __eq__(self, other):
        junk = [str(i) for i in range(10)]
        return isinstance(other, Key) and self.value == other.value and len(junk) == 10


big_dict = {
    "a": 1, "b": 2, "c": 3, "d": 4, "e": 5, "f": 6,
    "g": 7, "h": 8, "i": 9, "j": 10, "k": 11, "l": 12,
    "a": 100,
}
big_set = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 1}
key_dict = {
    Key(0): 0, Key(1): 1, Key(2): 2, Key(3): 3, Key(4): 4,
    Key(5): 5, Key(6): 6, Key(7): 7, Key(8): 8, Key(9): 9,
}
comp_d = {Key(i % 5): i for i in range(12)}
comp_s = {Key(i % 5) for i in range(12)}
print(len(big_dict), big_dict["a"], len(big_set), len(key_dict), len(comp_d), len(comp_s))
# ---
# Zero-arg super() with None as first argument produces an unbound super object, as in CPython.
class Base:
    def label(self):
        return "Base"


class Sub(Base):
    def plain(self):
        return super()

    def in_cell(self):
        def inner():
            return self
        return super()

    def reassigned(self):
        self = None
        return super()

    def cell_reassigned(self):
        def inner():
            return self
        self = None
        return super()


for s in [Sub.plain(None), Sub.in_cell(None), Sub().reassigned(), Sub().cell_reassigned()]:
    print(repr(s), s.__thisclass__, s.__self__, s.__self_class__)


class User(Sub):
    up = Sub.plain(None)


print(User().up.label())
# ---
# Zero-arg super() with None as first argument still checks the __class__ cell.
# raises: RuntimeError
class Bad:
    def g(self):
        nonlocal __class__
        __class__ = 5
        return super()


Bad.g(None)
# ---
# Zero-arg super() with None as first argument still checks for an empty __class__ cell.
# raises: RuntimeError
class Empty:
    def g(self):
        nonlocal __class__
        del __class__
        return super()


Empty.g(None)
