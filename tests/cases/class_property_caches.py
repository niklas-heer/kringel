# Plain class attribute reads on classes (`A.K`) and instances (`self.K`), updates,
# inheritance, shadowing, and deletion.
def read(x): return x.k
class Base:
    k = 1
class Sub(Base):
    pass
for _ in range(3):
    print(Base.k, Sub.k, read(Base), read(Sub))
Base.k = 2
for _ in range(3):
    print(Base.k, Sub.k, read(Base), read(Sub))
Sub.k = 10
for _ in range(3):
    print(Base.k, Sub.k, read(Base), read(Sub))
del Sub.k
for _ in range(3):
    print(Base.k, Sub.k, read(Base), read(Sub))
a = Sub()
print(a.k, read(a), read(Base))
a.k = 99
print(a.k, read(a), Sub.k, read(Sub))
del a.k
print(a.k, read(a), Sub.k, read(Sub))
# ---
# raises: AttributeError
# Deleting a cached plain class attribute invalidates `A.K`.
def read(x): return x.k
class A:
    k = 7
print(read(A), read(A))
del A.k
read(A)
# ---
# Replacing a plain class attribute with descriptors/functions and back, plus dynamic
# descriptor conversion on the value's own class.
def read(x): return x.k
class Box:
    pass
class A:
    k = Box()
print(type(read(A)).__name__, type(read(A)).__name__)
Box.__get__ = lambda self, obj, owner: ("got", obj is None, owner.__name__)
print(read(A), read(A))
del Box.__get__
print(type(read(A)).__name__, type(read(A)).__name__)
A.k = property(lambda self: "prop")
print(type(read(A)).__name__, read(A()))
A.k = staticmethod(lambda: "static")
print(read(A)(), read(A())())
A.k = classmethod(lambda cls: cls.__name__)
print(read(A)(), read(A())())
A.k = 123
print(read(A), read(A), read(A()))
# ---
# Built-in class attributes, `type` data descriptors, and shadowing `type.mro`.
def read_name(x): return x.__name__
def read_mro(x): return x.mro
def read_hash(x): return x.__hash__
class A: pass
class B(A): pass
class L(list): pass
print(read_name(A), read_name(B), read_name(A))
A.__name__ = "Renamed"
print(read_name(A), read_name(A))
print(read_hash(list), read_hash(L), read_hash(list))
print(read_mro(A)(), read_mro(B)())
A.mro = 55
print(read_mro(A), read_mro(B), read_mro(A))
del A.mro
print(read_mro(A)(), read_mro(B)())
# ---
# Custom metaclass attributes, data descriptors, `__getattribute__`, and `__getattr__`
# must bypass exact-`type` caches on both `GetAttr` and `LoadMethod`.
def read(x): return x.k
def call(x, v): return x.f(v)
class DataDesc:
    def __get__(self, obj, owner): return ("meta_desc", obj.__name__)
    def __set__(self, obj, value): pass
class M(type):
    k = "from_meta"
    d = DataDesc()
    def f(cls, v): return ("meta_f", cls.__name__, v)
class Plain:
    k = "plain"
    d = "plain_d"
    @staticmethod
    def f(v): return ("plain_f", v)
class Custom(metaclass=M):
    d = "hidden_by_meta_data_desc"
class CustomOwn(metaclass=M):
    k = "own_class"
    @classmethod
    def f(cls, v): return ("own_cm", cls.__name__, v)
for x in [Plain, Custom, CustomOwn, Plain, Custom, CustomOwn]:
    print(read(x), x.d, call(x, 3))
M.__getattr__ = lambda cls, name: ("meta_getattr", cls.__name__, name)
print(Custom.missing, CustomOwn.missing)
M.__getattribute__ = lambda cls, name: ("meta_getattribute", name)
print(read(Custom), read(Plain), read(CustomOwn))
del M.__getattribute__
print(read(Custom), read(CustomOwn), read(Plain))
# ---
# Class with more than 256 attributes leaves `TypeClassValue` slot byte limit cleanly.
ns = {}
for i in range(270):
    ns[f"a{i}"] = i
Big = type("Big", (), ns)
def read_late(c): return c.a265
def read_early(c): return c.a2
for _ in range(3):
    print(read_early(Big), read_late(Big))
Big.a265 = 999
print(read_late(Big), read_late(Big))
# ---
# `@property` getter and setter fast paths, inheritance, built-in subclasses, and
# preserving caller live registers.
class Box:
    def __init__(self, v):
        self._v = v
    @property
    def v(self):
        return self._v * 2
    @v.setter
    def v(self, x):
        self._v = x + 1
        return "ignored_return_value"
class SubBox(Box):
    pass
class IntBox(int):
    @property
    def twice(self):
        return self + self
def exercise(obj):
    a, b, c, d, e = 10, 20, 30, 40, 50
    r1 = obj.v
    obj.v = 7
    r2 = obj.v
    return (a, b, c, d, e, r1, r2, obj._v)
x = Box(3)
y = SubBox(4)
for _ in range(3):
    print(exercise(x), exercise(y))
n = IntBox(6)
print([n.twice for _ in range(3)], type(Box.v).__name__)
# ---
# Non-plain `@property` getters and setters: closures, `super()`, defaults, `*args`.
def make_scaled(factor):
    class Base:
        def __init__(self, v):
            self._v = v
        @property
        def val(self):
            return self._v * factor
        @val.setter
        def val(self, x):
            self._v = x + factor
    class Child(Base):
        @property
        def val(self):
            return super().val + 1
        @val.setter
        def val(self, x):
            Base.val.fset(self, x * 2)
    return Base, Child
Base, Child = make_scaled(3)
b, c = Base(2), Child(2)
for i in range(3):
    print(b.val, c.val)
    b.val = i
    c.val = i
print(b.val, c.val)

class DefaultsProp:
    def __init__(self, v):
        self._v = v
    p = property(
        lambda self, bonus=10: self._v + bonus,
        lambda self, v, mult=2: setattr(self, "_v", v * mult),
    )
    q = property(lambda *args: len(args), lambda *args: setattr(args[0], "_v", args[1] + len(args)))
dp = DefaultsProp(5)
for i in range(3):
    print(dp.p, dp.q)
    dp.p = i
    dp.q = i
print(dp._v)
# ---
# `@property` invalidation: replaced by plain value, deleted, shadowed, or mutated via
# `property.__init__`, or self-mutating inside the getter/setter.
class A:
    @property
    def x(self): return ("p1", self._v)
    @x.setter
    def x(self, v): self._v = v
def get_x(o): return o.x
def set_x(o, v): o.x = v
a = A()
set_x(a, 1)
print(get_x(a), get_x(a))
property.__init__(A.x, lambda self: ("p2", self._v), lambda self, v: setattr(self, "_v", v * 10))
set_x(a, 2)
print(get_x(a), get_x(a))
A.x = "plain_class"
print(get_x(a), get_x(a))
set_x(a, "own_inst")
print(get_x(a), get_x(a), A.x)
A.x = property(lambda self: ("p3", self.__dict__["x"]))
print(get_x(a), get_x(a))
del A.x
print(get_x(a), get_x(a))

class SelfMutate:
    @property
    def x(self):
        SelfMutate.x = 77
        return 11
m = SelfMutate()
print(m.x, m.x, m.x)
# ---
# `@property` + `__getattr__`: `AttributeError` in getter MUST fall back to `__getattr__`,
# both when `__getattr__` exists initially and when added after caching.
class WithFallback:
    def __init__(self, fail):
        self.fail = fail
    @property
    def p(self):
        if self.fail:
            return object().nope
        return "ok"
    def __getattr__(self, name):
        return ("fallback", name)
def read_p(o): return o.p
a, b = WithFallback(False), WithFallback(True)
print(read_p(a), read_p(b), read_p(a), read_p(b))

class LateFallback:
    def __init__(self, fail):
        self.fail = fail
    @property
    def p(self):
        if self.fail:
            return object().nope
        return "ok"
c, d = LateFallback(False), LateFallback(True)
print(read_p(c), read_p(c))
LateFallback.__getattr__ = lambda self, name: ("added_fallback", name)
print(read_p(c), read_p(d), read_p(d))
# ---
# Recursion through properties, with plain and other getters, far from the limit and at it.
class Chain:
    def __init__(self, next): self.next = next
    @property
    def depth(self): return 0 if self.next is None else 1 + self.next.depth
    def other(self, start=0): return start if self.next is None else 1 + self.next.other_depth
    other_depth = property(other)
chain = None
for i in range(900): chain = Chain(chain)
print(chain.depth, chain.other_depth, [chain.next.depth, chain.depth, chain.other_depth])
# ---
# raises: RecursionError
class Endless:
    @property
    def again(self): return self.again
Endless().again
# ---
# Subclass of `property`, custom `__getattribute__`/`__setattr__`, and native getter.
class MyProp(property):
    def __get__(self, obj, owner=None):
        if obj is None: return self
        return ("sub_get", super().__get__(obj, owner))
    def __set__(self, obj, value):
        super().__set__(obj, value + 100)
class C:
    def __init__(self): self._v = 0
    @MyProp
    def x(self): return self._v
    @x.setter
    def x(self, v): self._v = v
    n = property(repr)
c = C()
for i in range(3):
    c.x = i
    print(c.x, type(c.n).__name__)
C.__getattribute__ = lambda self, name: ("custom_ga", name)
print(c.x, c.x)
del C.__getattribute__
C.__setattr__ = lambda self, name, val: print("custom_sa", name, val)
c.x = 5
del C.__setattr__
c.x = 5
print(c.x)
# ---
# raises: AttributeError
# Property mutated via `property.__init__` to drop its setter must fail on assignment.
class A:
    @property
    def x(self): return 1
    @x.setter
    def x(self, v): self._v = v
a = A()
a.x = 1
a.x = 2
property.__init__(A.x, lambda self: 2)
print(a.x)
a.x = 3
# ---
# raises: ZeroDivisionError
# Error inside cached `@property` getter propagates normally.
class A:
    def __init__(self): self.n = 2
    @property
    def p(self):
        self.n -= 1
        return 10 // self.n
a = A()
print(a.p)
a.p
# ---
# raises: ValueError
# Error inside cached `@property` setter propagates normally.
class A:
    @property
    def p(self): return 0
    @p.setter
    def p(self, v):
        self._v = int(v)
a = A()
a.p = "1"
a.p = "2"
a.p = "bad"
# ---
# raises: TypeError
# Wrong-arity `@property` getter raises `TypeError`.
class A:
    p = property(lambda: 1)
A().p
# ---
# raises: TypeError
# Wrong-arity `@property` setter raises `TypeError`.
class A:
    p = property(None, lambda self: None)
A().p = 1
# ---
# raises: RecursionError
# Recursive `@property` getter hits recursion limit cleanly.
class A:
    @property
    def p(self): return self.p
A().p
# ---
# raises: RecursionError
# Recursive `@property` setter hits recursion limit cleanly.
class A:
    @property
    def p(self): return 0
    @p.setter
    def p(self, v): self.p = v
A().p = 1
# ---
# `LoadMethod` on classes: `@staticmethod`, `@classmethod`, built-in classmethods,
# `A.method(x)`, constructors, `A.mro()`, and invalidations.
class Base:
    tag = "Base"
    @staticmethod
    def sm(x): return ("sm", x)
    @classmethod
    def cm(cls, x): return ("cm", cls.tag, x)
    def m(self, x): return ("m", self.v, x)
    class Inner:
        def __init__(self, x): self.x = x
    def __init__(self, v): self.v = v
class Sub(Base):
    tag = "Sub"
def call_sm(t, x): return t.sm(x)
def call_cm(t, x): return t.cm(x)
def call_inner(t, x): return t.Inner(x).x
b, s = Base(1), Sub(2)
for i in range(3):
    print(call_sm(Base, i), call_sm(Sub, i), call_sm(b, i), call_sm(s, i))
    print(call_cm(Base, i), call_cm(Sub, i), call_cm(b, i), call_cm(s, i))
    print(Base.m(b, i), Sub.m(s, i))
    print(call_inner(Base, i), call_inner(Sub, i), call_inner(b, i))
# Plain -> plain replacement of nested constructor does not bump epoch; must see new class!
class Inner2:
    def __init__(self, x): self.x = x * 100
Base.Inner = Inner2
print(call_inner(Base, 4), call_inner(Sub, 4), call_inner(b, 4))
# In-place mutation of staticmethod and classmethod via `__init__` must invalidate!
staticmethod.__init__(Base.__dict__["sm"], lambda x: ("sm2", x))
classmethod.__init__(Base.__dict__["cm"], lambda cls, x: ("cm2", cls.tag, x))
print(call_sm(Base, 5), call_sm(b, 5), call_cm(Base, 5), call_cm(Sub, 5), call_cm(s, 5))
# Replacing method on class and shadowing staticmethod on instance.
Base.m = lambda self, x: ("m2", self.v, x)
print(Base.m(b, 6), Sub.m(s, 6))
b.sm = lambda x: ("inst_sm", x)
print(call_sm(b, 7), call_sm(s, 7), call_sm(Base, 7))
del b.sm
print(call_sm(b, 8))
# Built-in classmethods and `type.mro` / `A.mro()`.
class MyDict(dict): pass
for i in range(3):
    print(dict.fromkeys(("a",), i), type(MyDict.fromkeys(("a",), i)).__name__)
    print(int.from_bytes(b"\x01\x02", "big"))
    print(len(Base.mro()), len(type.mro(Sub)))
# ---
# raises: TypeError
# Unbound built-in classmethod descriptor placed on an unrelated class must fail on `LoadMethod`.
class Bad:
    bound_fk = dict.fromkeys
    fk = dict.__dict__["fromkeys"]
print(Bad.bound_fk(("a",), 1))
Bad.fk(("a",), 1)
# ---
# raises: TypeError
# Built-in method descriptor called through class with wrong receiver raises `TypeError`.
xs = []
for i in range(3):
    list.append(xs, i)
print(xs)
list.append(123, 4)
# ---
# raises: RuntimeError
# Uninitialized `staticmethod` on a class leaves fast path and raises `RuntimeError`.
class A:
    f = staticmethod.__new__(staticmethod)
A.f()
# ---
# raises: RuntimeError
# Uninitialized `classmethod` on a class leaves fast path and raises `RuntimeError`.
class A:
    f = classmethod.__new__(classmethod)
A.f()
# ---
# Own-attribute callables on instances (inline, overflow, `__slots__`) via `LoadMethod`
# (same pattern as Step 4 module functions), updated in place and shadowed by descriptors.
class Mod:
    def f(self, x): return ("class_method", x)
def call_f(o, x): return o.f(x)
def call_e(o, x): return o.e(x)
m = Mod()
m.f = lambda x: ("own1", x)
print(call_f(m, 1), call_f(m, 2))
m.f = lambda x: ("own2", x)
print(call_f(m, 3), call_f(m, 4))
del m.f
print(call_f(m, 5), call_f(m, 6))
# Overflow slot (5th attribute)
m2 = Mod()
m2.a = 1; m2.b = 2; m2.c = 3; m2.d = 4
m2.e = lambda x: ("ov1", x)
print(call_e(m2, 1), call_e(m2, 2))
m2.e = lambda x: ("ov2", x)
print(call_e(m2, 3), call_e(m2, 4))
# `__slots__` holding a callable
class Slotted:
    __slots__ = ("cb",)
s = Slotted()
s.cb = lambda x: ("slot1", x)
print(s.cb(1), s.cb(2))
s.cb = lambda x: ("slot2", x)
print(s.cb(3), s.cb(4))
# Data descriptor added later overrides own attribute
m.f = lambda x: ("own3", x)
print(call_f(m, 9))
Mod.f = property(lambda self: lambda x: ("prop_fn", x))
print(call_f(m, 10), call_f(m, 11))
# ---
# Direct non-plain `Function` and `BoundMethod` calls in `op_call_other`: closures,
# defaults, runtime `__defaults__` mutation, `*args`, `**kwargs`, bound methods.
def make_counter(start):
    n = start
    def step(d=1):
        nonlocal n
        n += d
        return n
    return step
c = make_counter(10)
print(c(), c(), c(5), c())
def with_defaults(a, b=2, c=3):
    return a + b + c
print(with_defaults(1), with_defaults(1, 20), with_defaults(1, 20, 300))
with_defaults.__defaults__ = (200, 300)
print(with_defaults(1), with_defaults(1, 2))
def varargs(a, *rest):
    return (a, rest)
print(varargs(1), varargs(1, 2, 3))
class Adder:
    def __init__(self, k): self.k = k
    def add(self, x, y=1): return self.k + x + y
    def multi(self, *xs): return (self.k, xs)
a = Adder(10)
bm1 = a.add
bm2 = a.multi
print(bm1(2), bm1(2, 3), bm2(), bm2(4, 5))
# Native bound method still works alongside Python bound method at the same call site.
xs = []
def invoke(fn, x): return fn(x)
for fn in [bm1, xs.append, bm1, xs.append]:
    print(invoke(fn, 7))
print(xs)
# ---
# raises: TypeError
# Wrong arity through direct `op_call_other` non-plain function / bound method path.
def f(x, y=1): return x + y
print(f(1))
f()
# ---
# raises: TypeError
# Wrong arity on bound method through direct `op_call_other` path.
class A:
    def f(self, x, y=1): return x + y
m = A().f
print(m(1))
m(1, 2, 3)
