# `abs` asks the type, and a bool becomes an int.
class A:
    def __abs__(self):
        return "abs of A"


print(abs(-5), abs(5), abs(True), abs(-2.5), abs(-0.0), abs(-(2**70)), abs(A()))
print(type(abs(True)))
# ---
# `all` and `any` stop at the first answer.
class Loud:
    def __init__(self, truth):
        self.truth = truth

    def __bool__(self):
        print("asked", self.truth)
        return self.truth


print(all([]), any([]), all([1, "a", 0]), any([0, "", None, 3]))
print(all([Loud(True), Loud(False), Loud(True)]))
print(any([Loud(False), Loud(True), Loud(False)]))
items = iter([1, 0, 2, 3])
print(all(items), list(items))
print(any("ab"), all({"": 1}), any(range(1)), all(range(1, 5)))
# ---
print(ascii("aé€😀\n"), ascii(["é"]), ascii(5), ascii("plain"))
# ---
# `bin`, `oct` and `hex` accept everything with `__index__`.
class Index:
    def __index__(self):
        return -10


print(bin(0), bin(5), bin(-5), bin(True), bin(Index()), bin(2**70))
print(oct(0), oct(8), oct(-8), oct(False), oct(Index()), oct(-(2**70)))
print(hex(0), hex(255), hex(-255), hex(True), hex(Index()), hex(2**70))
# ---
print(chr(97), chr(0x20AC), chr(0x1F600), repr(chr(0)), repr(chr(0x10FFFF)), chr(True) == "\x01")
print(ord("a"), ord("€"), ord("😀"), ord(b"a"), ord(b"\xff"), ord("\0"))
# ---
# `getattr`, `setattr`, `delattr` and `hasattr` do the same as the syntax.
class C:
    x = 1

    @property
    def broken(self):
        return self.nothing

    def method(self):
        return "called"


c = C()
print(getattr(c, "x"), getattr(c, "y", "default"), getattr(c, "y", None))
print(setattr(c, "y", 2), c.y, delattr(c, "y"), hasattr(c, "y"), hasattr(c, "x"))
print(hasattr(c, "broken"), getattr(c, "broken", "default"), getattr(c, "method")())
print(hasattr("", "upper"), hasattr("", "nothing"), getattr("abc", "upper")())
setattr(C, "z", 5)
print(c.z, getattr(C, "x"), hasattr(C, "nothing"))
setattr(c, "with space", 6)
print(getattr(c, "with space"))
# ---
# raises: KeyError
# Only an `AttributeError` counts as a missing attribute.
class C:
    def __getattr__(self, name):
        print("asked for", name)
        return {}["missing"]


print(getattr(C(), "x", "default"))
# ---
# raises: ZeroDivisionError
class C:
    def __getattr__(self, name):
        return 1 // 0


hasattr(C(), "x")
# ---
class Name(str):
    pass


class C:
    pass


c = C()
setattr(c, Name("x"), 1)
print(c.x, getattr(c, Name("x")), hasattr(c, Name("x")))
# ---
# Computed attribute names pass through hooks unchanged and find lazily filled built-in methods.
class Name(str):
    pass


class Hook:
    def __getattribute__(self, name):
        print("getattribute", type(name).__name__, name)
        return object.__getattribute__(self, name)

    def __getattr__(self, name):
        print("getattr", type(name).__name__, name)
        return "made:" + name

    def __setattr__(self, name, value):
        print("setattr", type(name).__name__, name, value)

    def __delattr__(self, name):
        print("delattr", type(name).__name__, name)


h = Hook()
dyn = Name("fresh_" + "name")
print(getattr(h, dyn), hasattr(h, dyn), getattr(h, dyn, "fallback"))
setattr(h, dyn, 7)
delattr(h, dyn)
print("{0.from_format}".format(h))
print(getattr("aB", "swap" + "case")(), hasattr(b"ab", "from" + "hex"))
# ---
# Dynamic descriptors added/removed on a base or promoted to data descriptors still win in getattr/setattr.
class Base:
    pass


class Sub(Base):
    pass


s = Sub()
setattr(s, "x", 1)
print(getattr(s, "x"), hasattr(s, "x"))
Base.x = property(lambda self: 99, lambda self, v: print("set", v))
print(getattr(s, "x"), hasattr(s, "x"))
setattr(s, "x", 2)
# Recomputing flags via a special-method change must keep the descriptor flag on class and subclass.
Base.__repr__ = lambda self: "base"
print(getattr(s, "x"), hasattr(s, "x"))
del Base.__repr__
print(getattr(s, "x"), hasattr(s, "x"))
del Base.x
print(getattr(s, "x"))
setattr(s, "x", 3)
print(getattr(s, "x"))
setattr(s, "z", 10)
print(getattr(s, "z"), hasattr(s, "z"))
Sub.z = property(lambda self: 77)
Sub.__repr__ = lambda self: "sub"
print(getattr(s, "z"), hasattr(s, "z"))
del Sub.__repr__
del Sub.z
print(getattr(s, "z"))


class Desc:
    def __get__(self, obj, owner=None):
        return "desc"


class Holder:
    y = Desc()


holder = Holder()
setattr(holder, "y", "inst")
print(getattr(holder, "y"))
Desc.__set__ = lambda self, obj, value: print("desc_set", value)
print(getattr(holder, "y"))
setattr(holder, "y", "new")
# ---
# `callable`
class C:
    pass


class D:
    def __call__(self):
        pass


print(callable(C), callable(C()), callable(D()), callable(print), callable(5), callable(lambda: 1))
# ---
# `dir` of an object has its own attributes and those of its classes, sorted.
class A:
    b = 1

    def a(self):
        pass


class B(A):
    c = 2


x = B()
x.zz = 3
x.aa = 4
print([name for name in dir(x) if name[0] != "_"])
print([name for name in dir(B) if name[0] != "_"], "zz" in dir(B))
print("__init__" in dir(x), "__class__" in dir(x), "__name__" in dir(B), "mro" in dir(B))
# ---
# `dir` of built-in types also has the names that Kringel does not support yet.
print(dir([]))
print(dir(""))
print(dir(5) == dir(int), dir({}), dir(None))
print(dir(object), dir(range), dir(bool))
# ---
class C:
    def __dir__(self):
        return ("b", "c", "a")


print(dir(C()), "__dir__" in dir(C))
# ---
class C:
    __slots__ = ("x", "y")


print([name for name in dir(C()) if name[:2] != "__"])
# ---
# `divmod` asks both types.
class A:
    def __divmod__(self, other):
        return ("divmod", other)

    def __rdivmod__(self, other):
        return ("rdivmod", other)


class B:
    def __divmod__(self, other):
        return NotImplemented


print(divmod(7, 2), divmod(-7, 2), divmod(7, -2), divmod(7.5, 2), divmod(True, 1))
print(divmod(2**70, 7), divmod(A(), 1), divmod(1, A()), divmod(1.5, A()), divmod(B(), A())[0])
# ---
# A subclass on the right side goes first.
class A(int):
    def __rdivmod__(self, other):
        return "right"


print(divmod(5, A(3)), divmod(A(5), 3), divmod(A(5), A(3)))
# ---
print(list(enumerate("abc")), list(enumerate("ab", 5)), list(enumerate("a", start=-1)))
print(list(enumerate(iterable=[1], start=2)), list(enumerate([])), list(enumerate([1], True)))
print(list(enumerate("ab", 2**62)), list(enumerate("ab", 2**61 - 1)), list(enumerate("ab", -(2**70))))
for i, (a, b) in enumerate([(1, 2), (3, 4)]):
    print(i, a, b)
# ---
e = enumerate("ab")
print(type(e), isinstance(e, enumerate), iter(e) is e, next(e), next(e), next(e, "end"), next(e, "end"))
print(type(zip()), type(map(str, [])), type(filter(None, [])), type(reversed([])), type(reversed("a")))
print(isinstance(zip(), zip), isinstance(map(str, []), map), isinstance(filter(None, []), filter))
# ---
# Each tuple of `enumerate` and `zip` is a new one.
a = list(enumerate("ab"))
b = [pair for pair in zip("ab", "cd")]
print(a, b, a[0] is a[1], b[0] is b[1])
# ---
print(list(zip()), list(zip("abc")), list(zip("abc", [1, 2])), list(zip([1], "ab", range(5))))
print(list(zip("ab", "cd", strict=True)), list(zip(strict=True)), list(zip("ab", "c", strict=False)))
a = iter([1, 2, 3])
b = iter([4])
print(list(zip(a, b)), list(a))
a = iter([1, 2, 3])
print(list(zip(a, a)))
print(dict(zip("ab", [1, 2])))
# ---
# A finished iterator inside does not end `zip` for good.
class Now:
    def __init__(self):
        self.items = [1, None, 2]

    def __iter__(self):
        return self

    def __next__(self):
        item = self.items.pop(0)
        if item is None:
            return next(iter([]))
        return item


z = zip(Now())
print(next(z), next(z, "end"), next(z))
m = map(str, Now())
print(next(m), next(m, "end"), next(m))
e = enumerate(Now())
print(next(e), next(e, "end"), next(e))
f = filter(None, Now())
print(next(f), next(f, "end"), next(f))
# ---
print(list(map(str, [1, 2])), list(map(lambda a, b: a + b, [1, 2, 3], [10, 20])), list(map(len, [])))
m = map(print, ["lazy", "second"])
print("before")
print(next(m), list(m))
print(list(map(max, [1, 5], [2, 3], [3, 4])))
# ---
# raises: TypeError
# The function of `map` is not checked before the first call.
m = map(5, [1])
print("created")
next(m)
# ---
print(list(filter(None, [0, 1, "", "a", None, [], [0]])), list(filter(bool, [0, 1, 2])))
print(list(filter(lambda x: x % 2, range(10))), list(filter(str.isdigit, "a1b2")))
# ---
# Subclasses of the lazy types.
class E(enumerate):
    def first(self):
        return next(self)


class Z(zip):
    pass


class M(map):
    pass


class F(filter):
    pass


e = E("abc", 1)
e.name = "e"
print(e.first(), e.name, list(e), type(e))
print(list(Z("ab", "cd")), list(M(str, [1])), list(F(None, [0, 1])), type(Z()), isinstance(M(str, []), map))
# ---
# `reversed`
class S:
    def __len__(self):
        return 3

    def __getitem__(self, index):
        return index * 10


class R:
    def __reversed__(self):
        return "anything"


print(list(reversed([1, 2, 3])), list(reversed("abc")), list(reversed((1, 2))), list(reversed(range(3))))
print(list(reversed({"a": 1, "b": 2})), list(reversed(S())), reversed(R()))
# ---
print(format(5), format(5, "03d"), format(1.5, ".2f"), format("a", ">3"), format([1]), format(None, ""))


class F:
    def __format__(self, spec):
        return "<" + spec + ">"


print(format(F()), format(F(), "abc"))
# ---
print(hash(5), hash("a") == hash("a"), hash(1.0), hash(True), hash(2**61 - 1), hash(-1))
# ---
a = []
b = a
print(id(a) == id(b), id(a) == id([]), id(None) == id(None), type(id(a)), id("x") > 0)
print(id(1) == id(1), id(print) == id(print), id(True) == id(False), id(...) == id(NotImplemented))
# ---
# Every value has a number of its own.
values = [None, True, False, ..., NotImplemented, 0, 1, 2, 0.5, 1.5, "a", (), [], print, int]
print(len(set([id(value) for value in values])) == len(values))
# ---
# `isinstance` and `issubclass`
class A:
    pass


class B(A):
    pass


print(issubclass(B, A), issubclass(A, B), issubclass(A, A), issubclass(bool, int), issubclass(int, object))
print(issubclass(B, (int, (str, A))), issubclass(1, ()), issubclass(int, ()), issubclass(B, (A, 5)))
print(isinstance(B(), A), isinstance(1, (str, (int,))), isinstance(True, int), isinstance(1, ()))
print(isinstance(1, (int, "wrong")), isinstance(A, type), issubclass(type, object))
# ---
# A metaclass can answer.
class M(type):
    def __instancecheck__(cls, value):
        print("instance", cls.__name__, value)
        return value

    def __subclasscheck__(cls, value):
        print("subclass", cls.__name__, value)
        return []


class C(metaclass=M):
    pass


print(isinstance(5, C), isinstance(0, C), isinstance(C(), C), isinstance("a", (int, C)))
print(issubclass(5, C), issubclass(int, (C, int)), issubclass(C, C))
# ---
# `iter` with a function stops at the sentinel, and stays there.
class Counter:
    def __init__(self):
        self.count = 0

    def __call__(self):
        self.count += 1
        return self.count


counter = Counter()
it = iter(counter, 4)
print(next(it), list(it), list(it), counter.count, type(it))
for x in iter(counter, 7):
    print(x)
# ---
# The end of an iterator inside the function ends `iter` too.
inner = iter([1, 2])
it = iter(lambda: next(inner), 5)
print(list(it), list(it))
# ---
print(len("aé"), len([1]), len({}), len(range(5)), next(iter([1])), next(iter([]), None), repr("a"))
# ---
print(max(1, 3, 2), min(1, 3, 2), max([1, 3, 2]), min("bca"), max("a", "b"), max([1], [0, 5]))
print(max([], default=None), min([], default=5), max([1], default=5), max([3, -4], key=abs), min(3, -4, key=abs))
print(max(1, 1.0), max(1.0, 1), min(1, True), max([True, 1]), max(2, 1, key=None), max(iter([1, 2])))
print(max(["aa", "b"], key=len), min([], key=len, default="empty"), max(0.1, 0.2), max(2**70, 5, 2**71))
# ---
# `max` uses only `>` and `min` only `<`.
class V:
    def __init__(self, number):
        self.number = number

    def __gt__(self, other):
        print("gt", self.number, other.number)
        return self.number > other.number

    def __lt__(self, other):
        print("lt", self.number, other.number)
        return self.number < other.number


print(max(V(1), V(3), V(2)).number)
print(min([V(1), V(3), V(0)]).number)
print(max([5, 7, 6], key=V))
# ---
nan = float("nan")
print(max(nan, 1), max(1, nan), min(nan, 1), min(1, nan))
# ---
print(pow(2, 10), pow(2, -1), pow(2.0, 3), pow(3, 4, 5), pow(3, -1, 7), pow(-2, 3, -5), pow(2, 3, None))
print(pow(base=2, exp=3), pow(2, exp=5, mod=7), pow(2, mod=None, exp=1), pow(5, 0, 1), pow(True, 2))


class P:
    def __pow__(self, exp, mod="none"):
        return ("pow", exp, mod)

    def __rpow__(self, base, mod="none"):
        return ("rpow", base, mod)


print(pow(P(), 2), pow(P(), 2, 3), pow(P(), 2, None), pow(2, P()), P() ** 2)
# ---
# `print` with all keywords.
print("a", "b", sep="-", end="!\n")
print("a", "b", sep="", end="")
print()
print("a", 1, None, sep=None, end=None)
print(1, 2, 3, sep=", ", flush=True)
print(sep="x", end="end\n")
print("x", file=None)


class S(str):
    def __str__(self):
        return "other"


print("a", "b", sep=S("<>"), end=S("!\n"))
print(S("a"))
# ---
# The separator comes before the next argument runs any code.
class Loud:
    def __str__(self):
        print("[inside]", end="")
        return "loud"


print("a", Loud(), "b", sep="+")
# ---
print(repr(round(2.5)), round(3.5), round(-2.5), round(2.675, 2), round(1234, -2), round(1250, -2), round(5, 3))
print(round(1.5, None), type(round(1.5)), type(round(1.5, 0)), round(True), round(2.5, ndigits=0), round(number=1.25, ndigits=1))


class R:
    def __round__(self, *args):
        return args


print(round(R()), round(R(), None), round(R(), 5), round(R(), "x"))
# ---
print(sorted([3, 1, 2]), sorted("bca"), sorted([1, 3, 2], reverse=True), sorted(["b", "A"], key=str.lower))
print(sorted([]), sorted({3: 1, 2: 1}), sorted([1, 2], key=None, reverse=0), sorted((2, 1)))
# ---
print(sum([]), sum([1, 2, 3]), sum([1.5, 2]), sum([1, 2], 10), sum([[1], [2]], []), sum([1], start=5))
print(sum([True, True]), type(sum([True])), sum([], True), sum([(1,), (2,)], ()), sum(range(101)), sum([], None))
print(sum([2**62, 2**62, -5]), sum([2**70, 1.5]), sum([1, 2.5, 3]), sum(iter([1, 2])), sum({1: 2, 3: 4}))
# ---
# Python 3.12 adds floats with a correction, but not the integers between them.
print(sum([0.1] * 10), sum([1e16, 1.0, -1e16]), sum([1e16, 1, -1e16]), sum([1e308, 1e308, -1e308]))
print(sum([-0.0]), sum([-0.0], -0.0), sum([0.1, 0.2, 0.3]), sum([1, 0.1, 0.2], 0.3), sum([float("inf"), -1.0]))
print(sum([1e100, 1.0, -1e100, 1.0]), sum([0.1, 0.2], 1), sum([1e16, 1.0, 2**53 + 1, 1.0]))
# ---
# Other types leave the fast way.
class F(float):
    pass


class I(int):
    def __radd__(self, other):
        return "radd"


print(sum([F(0.1), F(0.2), F(0.3)]), sum([0.1, F(0.2), 0.3]), sum([1, I(2)]))
# ---
class A:
    def __add__(self, other):
        return ("add", other)

    def __radd__(self, other):
        return A()


print(sum([A(), 5]))
# ---
# `vars` is the `__dict__` of an object.
class C:
    x = 1


c = C()
c.a = 1
c.b = "two"
print(vars(c), vars(c) == c.__dict__, vars(C)["x"], "a" in vars(c), "a" in vars(C))
# ---
# Arguments with `*` and `**`.
args = [3, 1, 2]
print(max(*args), sum(*[args]), *zip(*[[1, 2], [3, 4]]), **{"sep": "|"})
print(sorted(args, **{"reverse": True}), pow(**{"base": 2, "exp": 3}))
# ---
# The functions are objects.
f = max
print(f(1, 2), print, abs, type(sum), sum.__name__, list(map(abs, [-1, 2])))
# ---
# A name of a built-in function can be replaced and comes back.
def f():
    return sum([1, 2])


print(f())
sum = len
print(f())
del sum
print(f())
# ---
# Nested lazy iterators.
data = [("a", 3), ("b", 1), ("c", 2)]
print(max(map(lambda pair: pair[1], data)), sorted(data, key=lambda pair: pair[1]))
print(list(enumerate(filter(None, map(lambda x: x % 3, range(7))))))
print(sum(map(lambda x, y: x * y, [1, 2, 3], [4, 5, 6])), list(zip(enumerate("ab"), reversed([1, 2]))))
total = 0
for i, (x, y) in enumerate(zip(range(100), map(str, range(100)))):
    total += i + x + len(y)
print(total)
# ---
# A slice needs an object with items, and a wrong key names it.
print([1, 2, 3][slice(1, None)], "abc"[slice(None, None, -1)])
# ---
class C:
    pass


class E(C):
    def __init__(self):
        self.e = 1

    def __dir__(self):
        return ["z", "e"]


print(dir(E()), [name for name in dir(C()) if name == "__dict__" or name == "__weakref__"])
# ---
# An `iterable` that changes while `sum` or `max` reads it.
items = [1, 2, 3]


class Adds:
    def __init__(self, number):
        self.number = number

    def __radd__(self, other):
        if len(items) < 6:
            items.append(10)
        return other + self.number

    def __gt__(self, other):
        return True


items.append(Adds(5))
print(sum(items), len(items))
# ---
# `isinstance` also believes what an object says about its class.
class C:
    pass


class D(C):
    pass


class Claims:
    @property
    def __class__(self):
        print("asked")
        return D


class Everything:
    def __getattribute__(self, name):
        print("get", name)
        return D


class Silent:
    @property
    def __class__(self):
        return C().missing


class Wrong:
    __class__ = 5


print(isinstance(Claims(), C), isinstance(Claims(), int), isinstance(Claims(), Claims))
print(isinstance(Everything(), D), isinstance(Everything(), Everything))
print(isinstance(Claims(), (int, (str, C), 5)), isinstance(Claims(), object))
print(isinstance(Silent(), C), isinstance(Wrong(), C), isinstance(Wrong(), int))
# ---
# Inherited, plain, descriptor and dynamic `__class__` / `__getattribute__` overrides.
class Target:
    pass


class SubTarget(Target):
    pass


class BaseProp:
    @property
    def __class__(self):
        return SubTarget


class SubProp(BaseProp):
    pass


class BackToNormal(BaseProp):
    __class__ = object.__class__


class PlainClass:
    __class__ = Target


class NonDataDesc:
    def __get__(self, obj, owner=None):
        return Target


class DataDesc:
    def __get__(self, obj, owner=None):
        return SubTarget

    def __set__(self, obj, value):
        pass


class WithNonData:
    __class__ = NonDataDesc()


class WithData:
    __class__ = DataDesc()


print(isinstance(SubProp(), Target), isinstance(SubProp(), SubTarget), isinstance(SubProp(), BaseProp))
print(isinstance(BackToNormal(), Target), isinstance(BackToNormal(), BaseProp))
print(isinstance(PlainClass(), Target), isinstance(PlainClass(), SubTarget), isinstance(PlainClass(), PlainClass))
print(isinstance(WithNonData(), Target), isinstance(WithData(), Target), isinstance(WithData(), SubTarget))
print(issubclass(SubProp, Target), issubclass(PlainClass, Target), issubclass(WithData, Target))
# ---
# Instance dictionary with `"__class__"` when the class replaces `object.__class__` with a non-data attribute.
class Target:
    pass


class PlainClass:
    __class__ = Target


class NonDataDesc:
    def __get__(self, obj, owner=None):
        return Target


class WithNonData:
    __class__ = NonDataDesc()


p = PlainClass()
p.__class__ = str
print(isinstance(p, str), isinstance(p, Target), isinstance(p, PlainClass))
del p.__class__
print(isinstance(p, str), isinstance(p, Target))

w = WithNonData()
w.__class__ = int
print(isinstance(w, int), isinstance(w, Target), isinstance(w, (str, int)))
del w.__class__
print(isinstance(w, int), isinstance(w, Target))
# ---
# `__getattribute__` added later and removed again, on a class and on a base.
class Target:
    pass


class Base:
    pass


class Child(Base):
    pass


b = Base()
ch = Child()
print(isinstance(b, Target), isinstance(ch, Target), isinstance(ch, (int, Target)))
Base.__getattribute__ = lambda self, name: Target if name == "__class__" else object.__getattribute__(self, name)
print(isinstance(b, Target), isinstance(ch, Target), isinstance(ch, (int, Target)))
Child.__getattribute__ = lambda self, name: str if name == "__class__" else object.__getattribute__(self, name)
print(isinstance(b, Target), isinstance(ch, Target), isinstance(ch, str))
del Child.__getattribute__
print(isinstance(ch, Target), isinstance(ch, str))
del Base.__getattribute__
print(isinstance(b, Target), isinstance(ch, Target), isinstance(ch, (int, Target)))
# ---
# Metaclass with custom `__class__`, metaclass with `__instancecheck__`, and shared built-in type objects.
class Target:
    pass


class ClaimingMeta(type):
    @property
    def __class__(self):
        return Target


class Claimed(metaclass=ClaimingMeta):
    pass


class CheckMeta(type):
    def __instancecheck__(cls, value):
        return isinstance(value, str)


class Checked(metaclass=CheckMeta):
    pass


class CheckedSub(Checked):
    pass


print(isinstance(Claimed, Target), isinstance(Claimed(), Target))
print(isinstance("ok", Checked), isinstance(1, Checked), isinstance(Checked(), Checked), isinstance(CheckedSub(), Checked))
print(type.__instancecheck__(type(len), [].append))
# ---
# Every object with a tuple in `__bases__` can stand for a class.
class Kind:
    def __init__(self, *bases):
        self.bases = bases

    @property
    def __bases__(self):
        return self.bases


class Thing:
    def __init__(self, kind):
        self.kind = kind

    @property
    def __class__(self):
        return self.kind


top = Kind()
middle = Kind(top)
low = Kind(Kind(), middle)
print(issubclass(low, top), issubclass(top, low), issubclass(middle, (int, top)))
print(issubclass(low, low), issubclass(int, top), issubclass(top, int))
print(issubclass(Kind(int), int), issubclass(Kind(bool), int))
print(isinstance(Thing(low), top), isinstance(Thing(top), low), isinstance(1, top))
print(isinstance(Thing(int), int), isinstance(Thing(low), int))
# ---
# raises: TypeError
class Kind:
    __bases__ = [int]


isinstance(1, Kind())
# ---
# raises: TypeError
class Kind:
    __bases__ = ()


issubclass(Kind(), 5)
# ---
# raises: ValueError
class Broken:
    @property
    def __class__(self):
        return int("no number")


isinstance(Broken(), int)
# ---
# raises: TypeError
abs()
# ---
# raises: TypeError
abs(1, 2)
# ---
# raises: TypeError
abs(x=1)
# ---
# raises: TypeError
abs("a")
# ---
# raises: TypeError
abs(None)
# ---
# raises: TypeError
all()
# ---
# raises: TypeError
all(1)
# ---
# raises: TypeError
any(1, 2)
# ---
# raises: TypeError
any(None)
# ---
# raises: TypeError
any(iterable=[1])
# ---
# raises: TypeError
ascii()
# ---
# raises: TypeError
bin("a")
# ---
# raises: TypeError
bin(1.5)
# ---
# raises: TypeError
bin()
# ---
# raises: TypeError
oct(None)
# ---
# raises: TypeError
hex(b"a")
# ---
# raises: TypeError
hex(1, 2)
# ---
# raises: ValueError
chr(-1)
# ---
# raises: ValueError
chr(0x110000)
# ---
# raises: OverflowError
chr(2**40)
# ---
# raises: OverflowError
chr(-(2**70))
# ---
# raises: TypeError
chr("a")
# ---
# raises: TypeError
chr(1.0)
# ---
# raises: TypeError
ord("ab")
# ---
# raises: TypeError
ord("")
# ---
# raises: TypeError
ord(b"ab")
# ---
# raises: TypeError
ord(5)
# ---
# raises: TypeError
ord(None)
# ---
# raises: TypeError
delattr(1)
# ---
# raises: TypeError
delattr(object(), 5)
# ---
# raises: AttributeError
delattr(object(), "x")
# ---
# raises: TypeError
setattr(1, "a")
# ---
# raises: AttributeError
setattr(1, "a", 2)
# ---
# raises: TypeError
setattr(object(), 5, 1)
# ---
# raises: TypeError
getattr(1)
# ---
# raises: TypeError
getattr(1, "a", 2, 3)
# ---
# raises: AttributeError
getattr(1, "nothing")
# ---
# raises: TypeError
getattr(1, 5)
# ---
# raises: TypeError
getattr(1, 5, "default")
# ---
# raises: TypeError
getattr(1, "a", default=1)
# ---
# raises: TypeError
hasattr(1)
# ---
# raises: TypeError
hasattr(1, 5)
# ---
# raises: TypeError
hasattr(1, "a", 2)
# ---
# raises: TypeError
callable()
# ---
# raises: TypeError
callable(1, 2)
# ---
# raises: TypeError
dir(1, 2)
# ---
# raises: TypeError
dir(object=1)
# ---
# raises: TypeError
vars(1)
# ---
# raises: TypeError
vars([])
# ---
# raises: TypeError
vars(1, 2)
# ---
# raises: TypeError
divmod(1)
# ---
# raises: TypeError
divmod(1, 2, 3)
# ---
# raises: ZeroDivisionError
divmod(1, 0)
# ---
# raises: ZeroDivisionError
divmod(1.5, 0)
# ---
# raises: TypeError
divmod(1, "a")
# ---
# raises: TypeError
divmod("a", None)
# ---
# raises: TypeError
divmod(a=1)
# ---
# raises: TypeError
enumerate()
# ---
# raises: TypeError
enumerate(5)
# ---
# raises: TypeError
enumerate(5, "c")
# ---
# raises: TypeError
enumerate([], "a")
# ---
# raises: TypeError
enumerate([], 1.5)
# ---
# raises: TypeError
enumerate([], 1, 2)
# ---
# raises: TypeError
enumerate(start=1)
# ---
# raises: TypeError
enumerate([], foo=1)
# ---
# raises: TypeError
enumerate([], 1, start=2)
# ---
# raises: TypeError
enumerate(iterable=[], start=1, foo=1)
# ---
# raises: TypeError
filter()
# ---
# raises: TypeError
filter(None)
# ---
# raises: TypeError
filter(None, 5)
# ---
# raises: TypeError
filter(None, [], 1)
# ---
# raises: TypeError
filter(None, iterable=[])
# ---
# raises: TypeError
list(filter(5, [1]))
# ---
# raises: TypeError
map()
# ---
# raises: TypeError
map(str)
# ---
# raises: TypeError
map(str, 5)
# ---
# raises: TypeError
map(str, [1], 5)
# ---
# raises: TypeError
map(str, [1], key=1)
# ---
# raises: TypeError
list(map(len, [1]))
# ---
# raises: TypeError
zip(1)
# ---
# raises: TypeError
zip([1], 2)
# ---
# raises: TypeError
zip([1], foo=1)
# ---
# raises: TypeError
zip([1], strict=True, foo=1)
# ---
# raises: ValueError
list(zip([1, 2], [1], strict=True))
# ---
# raises: ValueError
list(zip([1], [1, 2], strict=True))
# ---
# raises: ValueError
list(zip([1], [1], [1, 2], strict=True))
# ---
# raises: ValueError
list(zip([1, 2], [1, 2], [1], strict=True))
# ---
# raises: ValueError
list(zip([1], [], [1], strict=True))
# ---
# raises: TypeError
reversed()
# ---
# raises: TypeError
reversed(1)
# ---
# raises: TypeError
reversed({1})
# ---
# raises: TypeError
reversed([], 1)
# ---
# raises: TypeError
reversed(sequence=[])
# ---
# raises: TypeError
format()
# ---
# raises: TypeError
format(1, 2)
# ---
# raises: TypeError
format(1, None)
# ---
# raises: ValueError
format(1, "s")
# ---
# raises: TypeError
format([], "x")
# ---
# raises: TypeError
format(1, "", 2)
# ---
# raises: TypeError
format(value=1)
# ---
# raises: TypeError
hash([])
# ---
# raises: TypeError
hash()
# ---
# raises: TypeError
hash({})
# ---
# raises: TypeError
id()
# ---
# raises: TypeError
id(1, 2)
# ---
# raises: TypeError
id(obj=1)
# ---
# raises: TypeError
isinstance(1)
# ---
# raises: TypeError
isinstance(1, 2)
# ---
# raises: TypeError
isinstance(1, (2,))
# ---
# raises: TypeError
isinstance(1, int, 3)
# ---
# raises: TypeError
issubclass(1)
# ---
# raises: TypeError
issubclass(1, int)
# ---
# raises: TypeError
issubclass(int, 1)
# ---
# raises: TypeError
issubclass(int, (str, 5))
# ---
# raises: TypeError
issubclass(int, "a")
# ---
# raises: TypeError
iter()
# ---
# raises: TypeError
iter(5)
# ---
# raises: TypeError
iter(5, 6)
# ---
# raises: TypeError
iter(1, 2, 3)
# ---
# raises: TypeError
iter(object=[])
# ---
# raises: TypeError
len()
# ---
# raises: TypeError
len(5)
# ---
# raises: TypeError
len(1, 2)
# ---
# raises: TypeError
len(obj=1)
# ---
# raises: TypeError
next()
# ---
# raises: TypeError
next(5)
# ---
# raises: TypeError
next([])
# ---
# raises: StopIteration
next(iter([]))
# ---
# raises: TypeError
next(1, 2, 3)
# ---
# raises: TypeError
max()
# ---
# raises: TypeError
max(5)
# ---
# raises: ValueError
max([])
# ---
# raises: TypeError
max(1, 2, default=3)
# ---
# raises: TypeError
max(key=abs)
# ---
# raises: TypeError
max(1, "a")
# ---
# raises: TypeError
min("a", 1)
# ---
# raises: TypeError
min([1, None])
# ---
# raises: TypeError
max([1], foo=2)
# ---
# raises: TypeError
min([1], key=5)
# ---
# raises: TypeError
max(1, 2, key=len)
# ---
# raises: TypeError
max([1], key=1, default=2, foo=3)
# ---
# raises: TypeError
min(None)
# ---
# raises: TypeError
pow()
# ---
# raises: TypeError
pow(1)
# ---
# raises: TypeError
pow(1, 2, 3, 4)
# ---
# raises: TypeError
pow(2, base=3)
# ---
# raises: TypeError
pow(2, 3, foo=1)
# ---
# raises: TypeError
pow("a", 2)
# ---
# raises: TypeError
pow(2, "a")
# ---
# raises: TypeError
pow(2, "a", 3)
# ---
# raises: TypeError
pow("a", 2, 3)
# ---
# raises: TypeError
pow(2, 3, "a")
# ---
# raises: TypeError
pow(2.0, 3, 5)
# ---
# raises: TypeError
pow(2, 3.0, 5)
# ---
# raises: TypeError
pow(2, 3, 5.0)
# ---
# raises: ValueError
pow(2, 3, 0)
# ---
# raises: ValueError
pow(2, -1, 4)
# ---
# raises: ZeroDivisionError
pow(0, -1)
# ---
# raises: TypeError
print("a", sep=5)
# ---
# raises: TypeError
print("a", end=5)
# ---
# raises: TypeError
print(1, sep=5, end=6)
# ---
# raises: TypeError
print("a", foo=1)
# ---
# raises: TypeError
print("a", end=b"b")
# ---
# raises: AttributeError
print("a", file=5)
# ---
# raises: TypeError
round()
# ---
# raises: TypeError
round("a")
# ---
# raises: TypeError
round(None)
# ---
# raises: TypeError
round(1, 2, 3)
# ---
# raises: TypeError
round(1.5, "a")
# ---
# raises: TypeError
round(1, 1.5)
# ---
# raises: TypeError
round(foo=1)
# ---
# raises: TypeError
round(ndigits=1)
# ---
# raises: TypeError
round(1, foo=1)
# ---
# raises: ValueError
round(float("nan"))
# ---
# raises: OverflowError
round(float("inf"))
# ---
# raises: TypeError
sorted()
# ---
# raises: TypeError
sorted(5)
# ---
# raises: TypeError
sorted([1], 2)
# ---
# raises: TypeError
sorted([1], foo=1)
# ---
# raises: TypeError
sorted(5, foo=1)
# ---
# raises: TypeError
sorted([1, "a"])
# ---
# raises: TypeError
sorted([1], key=5)
# ---
# raises: TypeError
sum()
# ---
# raises: TypeError
sum(5)
# ---
# raises: TypeError
sum([], 1, 2)
# ---
# raises: TypeError
sum(["a"])
# ---
# raises: TypeError
sum(["a"], "")
# ---
# raises: TypeError
sum([], "")
# ---
# raises: TypeError
sum([b"a"], b"")
# ---
# raises: TypeError
sum([], b"")
# ---
# raises: TypeError
sum([1, 2], None)
# ---
# raises: TypeError
sum([1, 2], [])
# ---
# raises: TypeError
sum([[1]])
# ---
# raises: TypeError
sum(iterable=[1])
# ---
# raises: TypeError
sum([1], foo=1)
# ---
# raises: OverflowError
sum([0.5, 2**1100])
# ---
# raises: TypeError
sum([1.5, "a"])
# ---
# raises: TypeError
repr()
# ---
# raises: TypeError
repr(1, 2)
# ---
# raises: TypeError
"abc".find()
# ---
# raises: TypeError
b"abc".find(1, 2, 3, 4)
# ---
# raises: TypeError
"abc".startswith()
# ---
# raises: TypeError
b"abc".endswith("a", 1, 2, 3)
# ---
# raises: TypeError
(5).__round__(1, 2)
# ---
# raises: TypeError
(5).__round__(a=1)
# ---
# raises: TypeError
(1.5).__round__(1, 2)
# ---
# raises: TypeError
(5).__format__()
# ---
# raises: TypeError
(5).__setattr__("a")
# ---
# raises: TypeError
[].__setitem__(1)
# ---
# raises: TypeError
{}.__setitem__(1, 2, 3)
# ---
# raises: TypeError
(5).__add__()
# ---
# raises: TypeError
(5).__pow__()
# ---
# raises: TypeError
(5).__pow__(1, 2, 3)
# ---
# raises: TypeError
[][None]
# ---
# raises: TypeError
"abc"["a"]
# ---
# raises: TypeError
(1,)[1.5]
# ---
class M(type):
    def __instancecheck__(cls, value):
        print("instance", cls.__name__)
        return super().__instancecheck__(value)

    def __subclasscheck__(cls, derived):
        print("subclass", cls.__name__)
        return super().__subclasscheck__(derived)


class C(metaclass=M):
    pass


class D(C):
    pass


print(isinstance(1, C), isinstance(D(), C), isinstance(C(), C))
print(issubclass(D, C), issubclass(C, D), issubclass(C, C))
print(type.__instancecheck__(int, True), int.__instancecheck__("a"))
print(type.__subclasscheck__(int, bool), int.__subclasscheck__(str))
print(type.__instancecheck__)
# ---
# raises: TypeError
type.__instancecheck__(1, 1)
# ---
# raises: TypeError
type.__subclasscheck__(int, 1)
# ---
class C:
    def __dir__(self):
        return [*super().__dir__(), "added"]


print("added" in dir(C()), "__init__" in dir(C()), "added" in dir(C))
names = object.__dir__(C)
print(type(names), "mro" in names, "mro" in type.__dir__(C))
print("real" in object.__dir__(1), "real" in int.__dir__(1))
# ---
# raises: TypeError
type.__dir__(1)
# ---
# raises: TypeError
object().__dir__(1)
# ---
# raises: TypeError
object().__format__(None)
# ---
# raises: TypeError
object.__format__(1, [])
# ---
# raises: TypeError
(1).__format__(5)
# ---
class C:
    b = 1
    a = 2
    print(vars())
    print(dir())
    vars()["c"] = 3
    print(c)
    d = [len(x) for x in ("a", "bc")]
    print(sorted(vars()))

    def f(self):
        pass


print(C.c, C.d)


class Meta(type):
    @classmethod
    def __prepare__(cls, name, bases):
        return {"z": 1}


class D(metaclass=Meta):
    print(sorted(vars()), dir())
# ---
# `StopIteration` from a function ends the loop around it, but not the `map` itself.
def three():
    return [iter([1]), iter([]), iter([2])]


steps = map(next, three())
print(list(steps), list(steps), list(steps))
for item in map(next, three()):
    print(item)
print(sum(map(next, three())), max(map(next, three())), tuple(map(next, three())))
steps = map(next, three())
print(next(steps, "end"), next(steps, "end"), next(steps, "end"), next(steps, "end"))
print(list(zip(map(next, three()), "abc")), list(zip("abc", map(next, three()))))
print(list(enumerate(map(next, three()))), 2 in map(next, three()))
print(list(map(str, map(next, three()))), list(filter(None, map(next, three()))))
print(sorted(map(next, three())), set(map(next, three())), all(map(next, three())))
first, = map(next, three())
print(first, *map(next, three()), dict.fromkeys(map(next, three())))
# ---
# The same for `filter` and for `iter` with a sentinel.
class Ends:
    def __bool__(self):
        return next(iter([]))

    def __eq__(self, other):
        return next(iter([]))


items = filter(None, [1, Ends(), 2])
print(list(items), list(items))
items = filter(lambda item: next(item), [iter([1]), iter([]), iter([2])])
print(len(list(items)), len(list(items)))
print(list(iter(lambda: 1, Ends())), next(iter(lambda: 1, Ends()), "end"))
# ---
# raises: StopIteration
next(map(next, [iter([])]))
# ---
# raises: ValueError
list(zip(map(next, [iter([1]), iter([])]), [1, 2, 3], strict=True))
# ---
# Everything that reads an iterable gets new objects from a `filter` that rejects most.
def items(start=0, count=60):
    def is_wanted(text):
        garbage = [text + "!", [text]]
        return len(garbage) == 2 and text.endswith("7")

    return filter(is_wanted, map(str, range(start, start + count)))


def key(text):
    return [text + "?"]


print(list(items()), tuple(items()), sorted(items(), key=key, reverse=True))
print(next(items()), next(items(count=5), str(5) * 3), max(items(), key=key), min(items()))
print(sum(map(int, items())), sum(map(key, items()), [str(1)]), all(items()), any(items()))
print(list(map(key, items())), list(enumerate(items())))
print(list(zip(items(), items(10, 90), map(key, items(20)))))
print(list(zip(*[items(number) for number in range(6)])))
print(list(map(lambda *all: "".join(all), items(), items(100), items(200))))
print(sorted(set(items())), sorted(frozenset(items())), dict.fromkeys(items(), str(5) + "a"))
print("".join(items()), "57" in items(), "58" in items(), [*items()], {*items()} == set(items()))
known = {str(number) for number in range(30)}
print(sorted(known & set(items())), sorted(known.intersection(items(), items(5))))
print(sorted(known.difference(items()))[:4], known.issuperset(items()), known.isdisjoint(items()))
print(known.issubset(items()), len(known.union(items())), len(known.symmetric_difference(items())))
known.update(items(100))
known.difference_update(items())
known.intersection_update(items(100))
print(sorted(known))
names = dict.fromkeys(["7", "8"])
print(names.keys() & items(), names.keys().isdisjoint(items()), sorted(names.keys() | items()))
texts = [str(1)]
texts.extend(items())
texts += items(100)
texts[1:2] = items(200)
print(texts, *items())
a, b, c, d, e, f = items()
print(a, b, c, d, e, f)
print(dict(zip(items(), items(100))), dict(map(lambda text: (text, key(text)), items())))
print(bytes(map(int, items())), dict(filter(None, map(lambda text: (text, text), items()))))
# ---
# With an `__init__` of its own, a subclass can have more keywords.
class Map(map):
    def __init__(self, *arguments, **keywords):
        self.keywords = keywords


class Filter(filter):
    def __init__(self, *arguments, **keywords):
        self.keywords = keywords


class Reversed(reversed):
    def __init__(self, *arguments, **keywords):
        self.keywords = keywords


class Pair:
    def __len__(self):
        return 2

    def __getitem__(self, index):
        return index


new = Map(str, [1], more=1)
print(new.keywords, list(new))
new = Filter(None, [0, 1], more=2)
print(new.keywords, list(new))
new = Reversed(Pair(), more=3)
print(new.keywords, list(new))
print(type(Reversed([1], more=3)) is Reversed)
print(list(map(str, [1], **{})), list(filter(None, [1], **{})), list(reversed([1], **{})))
# ---
# raises: TypeError
class Map(map):
    pass


Map(str, [1], more=1)
# ---
# raises: TypeError
class Filter(filter):
    pass


Filter(None, [1], more=1)
# ---
# raises: TypeError
class Reversed(reversed):
    pass


Reversed([1], more=1)
# ---
# raises: TypeError
class Filter(filter):
    def __init__(self, *arguments, **keywords):
        pass


Filter(None, more=1)
# ---
# raises: TypeError
class Reversed(reversed):
    def __init__(self, *arguments, **keywords):
        pass


Reversed(sequence=[1])
# ---
# raises: TypeError
filter(None, more=1)
# ---
# raises: TypeError
filter(function=None, iterable=[1])
# ---
# raises: TypeError
filter(None)
# ---
# raises: TypeError
filter(None, [1], 2)
# ---
# raises: TypeError
reversed()
# ---
# raises: TypeError
reversed([1], 2)
# ---
# raises: TypeError
reversed(sequence=[1])
# ---
# raises: TypeError
map(more=1)
# ---
# With a modulus, the types of all three numbers can answer.
class Silent(int):
    def __pow__(self, *others):
        print("asked", others)
        return NotImplemented


print(pow(Silent(5), 2, 7), pow(Silent(5), Silent(2), 7), pow(5, Silent(2), 7))
print(pow(5, 2, Silent(7)), pow(5, Silent(2), Silent(7)), pow(Silent(5), 2, Silent(7)))
# ---
# raises: TypeError
class Silent(int):
    def __pow__(self, *others):
        return NotImplemented


pow(Silent(5), Silent(2), Silent(7))
# ---
# raises: TypeError
class Silent(int):
    def __pow__(self, *others):
        return NotImplemented


class Reflected(int):
    def __rpow__(self, *others):
        return "reflected"


pow(Silent(5), Reflected(2), Reflected(7))
# ---
# raises: TypeError
class Silent(int):
    def __pow__(self, *others):
        return NotImplemented


pow(Silent(5), 2.0, 7)
# ---
# raises: TypeError
class Silent(float):
    def __pow__(self, *others):
        return NotImplemented


pow(Silent(5), 2, 7)
# ---
# The first iterable of a comprehension belongs to the class body, and so does the rest.
class C:
    a = 1
    names = [name for name in sorted(vars())]
    print(names, [name for name in dir()])
    pairs = {x: [y for y in range(x)] for x in range(3)}
    print(sorted(vars()), dir())
    for _ in range(2):
        [x for x in range(2)]
        print(len(vars()))
# ---
# waits for: 'vars' without an argument
class C:
    a = 1
    print([sorted(vars()) for x in (1,)])
# ---
# waits for: 'dir' without an argument
class C:
    a = 1
    print([dir() for x in (1,)])
# ---
# waits for: 'vars' without an argument
class C:
    a = 1
    print({y for x in (1,) for y in vars()} - {"x", "__static_attributes__"} == set())
# ---
# waits for: 'vars' without an argument
class C:
    a = [1]
    print([[y for y in (1,)] and sorted(vars()) for x in (1,)])
# ---
# waits for: 'vars' without an argument
read = vars


class C:
    print([sorted(function()) for function in [read]])
# ---
# An iterator needs no `__iter__`, and nobody asks it twice.
class Numbers:
    def __init__(self): self.left = 3
    def __next__(self):
        self.left -= 1
        return self.left if self.left >= 0 else next(iter([]))
class Loud(Numbers):
    def __iter__(self):
        print("iter")
        return self
class Items:
    def __init__(self, kind): self.kind = kind
    def __iter__(self): return self.kind()
print(sum(Items(Numbers)), max(Items(Numbers)), min(Items(Numbers)), max(Items(Numbers), key=str))
print(sum(Loud()), max(Loud()), min(Loud(), key=abs), sum(Items(Loud)))
