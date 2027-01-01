# `super` without arguments.
class A:
    def f(self, x): return "A", x
    @classmethod
    def g(cls): return "A.g", cls.__name__
    @staticmethod
    def h(): return "A.h"
    @property
    def p(self): return "A.p"
    value = 5
class B(A):
    def f(self, x): return "B", super().f(x + 1)
    @classmethod
    def g(cls): return "B.g", super().g()
    def h(self): return "B.h", super().h()
    @property
    def p(self): return "B.p", super().p
    def v(self): return super().value
class C(B): pass
c = C()
print(c.f(1), C.g(), c.g(), c.h(), c.p, c.v())
# ---
# `super` follows the order of the object, not of the class.
class Base:
    def f(self): return ["Base"]
class Left(Base):
    def f(self): return ["Left"] + super().f() if False else [*["Left"], *super().f()]
class Right(Base):
    def f(self): return [*["Right"], *super().f()]
class Both(Left, Right):
    def f(self): return [*["Both"], *super().f()]
print(Both().f(), Left().f(), Both.__mro__)
# ---
# `super` with arguments.
class A:
    def f(self): return "A"
    @classmethod
    def g(cls): return cls
class B(A):
    def f(self): return "B"
class C(B):
    def f(self): return "C"
c = C()
print(super(C, c).f(), super(B, c).f(), super(C, C).f(c), super(C, C).g(), super(B, C).g())
s = super(C, c)
print(s.__thisclass__, s.__self__ is c, s.__self_class__, type(s), s.__class__)
# ---
class A: pass
class B(A): pass
print(super(B, B()).__self__.__class__, super(B, B).__self__, super(B).__self__, super(B).__self_class__)
b = B.__new__(B)
print(repr(super(B)), repr(super(B, B)))
# ---
# Unbound `super` as a descriptor.
class A:
    def f(self): return "A"
class B(A):
    def f(self): return "B", self.__up.f()
B._B__up = super(B)
print(B().f(), type(B._B__up).__name__)
# ---
# raises: TypeError
class A: pass
super(A, 5)
# ---
# raises: TypeError
super(5)
# ---
# raises: TypeError
super(5, 5)
# ---
# raises: RuntimeError
super()
# ---
# raises: RuntimeError
def f(): super()
f()
# ---
# raises: RuntimeError
def f(x): super()
f(1)
# ---
# raises: RuntimeError
class A:
    def f(): super()
A.f()
# ---
# raises: RuntimeError
class A:
    def f(self):
        del self
        super()
A().f()
# ---
# raises: RuntimeError
class A:
    def f(self):
        def g(): return self
        del self
        super()
A().f()
# ---
# raises: TypeError
class A:
    def f(self): return type(super())
print(A().f())
A.f(5)
# ---
class A:
    def f(self): return [super().__repr__() == self.__repr__() for x in [1]]
print(A().f())
# ---
# raises: RuntimeError
class A:
    def f(self): return (lambda: super().f)()
A().f()
# ---
# raises: TypeError
super(1, 2, 3)
# ---
# raises: TypeError
super(x=1)
# ---
# raises: AttributeError
class A:
    def f(self): super().nothing
A().f()
# ---
# raises: AttributeError
class A:
    def f(self): super().x = 1
A().f()
# ---
# raises: AttributeError
class A: pass
class B(A):
    def f(self): del super().x
B().f()
# ---
# raises: RuntimeError
# `self` in a cell, assigned again, or with another name.
class A:
    def f(self): return "A", self.name
class B(A):
    def __init__(self, name): self.name = name
    def f(self):
        def inner(): return self
        return super().f(), inner().name
    def g(this, other):
        this = other
        return super().f()
    def h(*args): return super().f()
    def i(self, other):
        def inner(): return self
        self = other
        return super().f()
b = B("b")
print(b.f(), b.g(B("other")), b.i(B("cell")))
b.h()
# ---
# `super` in nested functions and comprehensions with arguments.
class A:
    def f(self): return "A"
class B(A):
    def f(self):
        def inner(me): return super().f()
        return inner(self), (lambda me: super().f())(self), [super(B, self).f() for x in (1, 2)]
print(B().f())
# ---
class A:
    def f(self): return "A"
class B(A):
    def f(self): return "B"
    def g(self):
        super = lambda: self
        return super().f()
print(B().g())
# ---
# `__class__` in methods.
class A:
    def f(self): return __class__
    def g(self): return __class__ is type(self)
    @staticmethod
    def h(): return lambda: __class__
class B(A): pass
print(B().f(), B().g(), A().g(), A.h()())
# ---
# raises: RuntimeError
class A:
    def f(self):
        nonlocal __class__
        __class__ = 5
        super()
A().f()
# ---
# raises: TypeError
# `super().__init__` through several levels, with keywords.
class A:
    def __init__(self, a, **rest): super().__init__(**rest); self.a = a
class B:
    def __init__(self, b, **rest): super().__init__(**rest); self.b = b
class C(A, B):
    def __init__(self, c, **rest): super().__init__(**rest); self.c = c
c = C(a=1, b=2, c=3)
print(c.__dict__)
C(a=1, b=2, c=3, d=4)
# ---
# `super().__class__` is `super`.
class A:
    def f(self): return super().__class__, super().__init__, super().__repr__() == object.__repr__(self)
r = A().f()
print(r[0], r[2])
# ---
# raises: AttributeError
# `__slots__` as a tuple, a list, a string and a dictionary.
class A: __slots__ = ("x", "y")
class B: __slots__ = ["x"]
class C: __slots__ = "word"
class D: __slots__ = {"x": "doc"}
for cls in [A, B, D]:
    a = cls()
    a.x = 1
    a.x += 1
    print(a.x, cls.x, type(cls.x), cls.__slots__)
c = C()
c.word = 5
print(c.word, C.word.__name__, C.word.__objclass__, C.word.__get__(c), C.word.__get__(None, C) is C.word)
c.w = 1
# ---
# raises: AttributeError
class A: __slots__ = "x"
A().x
# ---
# raises: AttributeError
class A: __slots__ = "x"
del A().x
# ---
# raises: AttributeError
class A: __slots__ = "x"
a = A()
a.x = 1
del a.x
print("deleted")
a.x
# ---
# raises: AttributeError
class A: __slots__ = "x"
A().__dict__
# ---
# raises: AttributeError
class A:
    __slots__ = "x"
    y = 1
print(A().y)
A().y = 1
# ---
# raises: AttributeError
class A:
    __slots__ = "x"
    y = 1
del A().y
# ---
# raises: AttributeError
class A: __slots__ = "x"
del A().z
# ---
# raises: TypeError
class A: __slots__ = 5
# ---
# raises: TypeError
class A: __slots__ = (5,)
# ---
# raises: TypeError
class A: __slots__ = ("a b",)
# ---
# raises: TypeError
class A: __slots__ = ("x", "")
# ---
# raises: TypeError
class A: __slots__ = ("__dict__", "__dict__")
# ---
# raises: TypeError
class A: __slots__ = ("__weakref__", "__weakref__")
# ---
# raises: ValueError
class A:
    __slots__ = "x"
    x = 1
# ---
# raises: TypeError
class A: pass
class B(A): __slots__ = "__dict__"
# ---
# raises: TypeError
class A: pass
class B(A): __slots__ = "__weakref__"
# ---
# `__dict__` in `__slots__`.
class A: __slots__ = ("x", "__dict__")
a = A()
a.x = 1
a.y = 2
print(a.__dict__, a.x, list(A.__dict__))
# ---
# raises: AttributeError
class A: __slots__ = ("__weakref__",)
print(A().__weakref__)
A().x = 1
# ---
# A subclass without `__slots__` has a `__dict__`.
class A: __slots__ = "x"
class B(A): pass
class C(B): __slots__ = "z"
b, c = B(), C()
b.x, b.y, c.z, c.x, c.w = 1, 2, 3, 4, 5
print(b.x, b.__dict__, c.z, c.x, c.__dict__)
# ---
# raises: AttributeError
class A: __slots__ = "x"
class B(A): __slots__ = "y"
b = B()
b.x, b.y = 1, 2
print(b.x, b.y)
b.z = 3
# ---
# raises: AttributeError
class A: __slots__ = "x"
class B(A): __slots__ = "x"
b = B()
b.x = 1
A.x.__set__(b, 2)
print(b.x, A.x.__get__(b))
A.x.__delete__(b)
print(b.x)
A.x.__get__(b)
# ---
# raises: AttributeError
class A: __slots__ = "x"
class B(A): __slots__ = ()
b = B()
b.x = 1
print(b.x)
b.y = 1
# ---
# raises: TypeError
class A: __slots__ = "x"
class B: __slots__ = "y"
class C(A, B): pass
# ---
class A: __slots__ = "x"
class B: __slots__ = ()
class C(B, A): __slots__ = ()
print(C.__base__, C.__mro__)
c = C()
c.x = 1
print(c.x)
# ---
class A: __slots__ = "x"
class B: pass
class C(A, B): pass
class D(B, A): pass
print(C.__base__, D.__base__)
d = D()
d.x = d.y = 1
print(d.__dict__)
# ---
# raises: TypeError
class A: __slots__ = "x"
class B(A): __slots__ = "y"
class C(A): __slots__ = "z"
class D(B, A): pass
print(D.__base__)
class E(B, C): pass
# ---
class A(list): __slots__ = "x"
class B(list): pass
class C(B, A): pass
print(C.__base__)
# ---
# Private names in `__slots__`.
class A:
    __slots__ = ("__x", "__y__", "_z")
    def __init__(self): self.__x = 1
    def get(self): return self.__x
a = A()
print(a.get(), a._A__x, A._A__x, [name for name in A.__dict__ if name[0] == "_" and "x" in name])
# ---
class _A: __slots__ = "__x"
print(_A._A__x.__name__)
class ___: __slots__ = "__x"
print(___.__dict__["__x"])
# ---
# raises: AttributeError
# A class attribute hides the slot of a base.
class A: __slots__ = "x"
class B(A): x = 5
b = B()
print(b.x)
b.x = 3
print(b.x, b.__dict__)
A.x.__get__(b)
# ---
# raises: AttributeError
class A: __slots__ = "x"
class B(A):
    __slots__ = ()
    x = 5
b = B()
print(b.x)
b.x = 3
# ---
# raises: TypeError
class A: __slots__ = "x"
A.x.__get__(5)
# ---
# raises: TypeError
class A: __slots__ = "x"
A.x.__set__(5, 5)
# ---
# raises: AttributeError
class A: __slots__ = "x"
A.x.__name__ = 5
# ---
# raises: AttributeError
# More slots than there is room for in the object.
class A: __slots__ = tuple("abcdefghij")
a = A()
a.j, a.a, a.e, a.f, a.b, a.c = 1, 2, 3, 4, 5, 6
print(a.a, a.b, a.c, a.e, a.f, a.j)
del a.a, a.f
print(a.b, a.c, a.e, a.j)
a.f
# ---
# raises: AttributeError
# `__slots__` that changes later has no effect.
class A: __slots__ = "x"
A.__slots__ = "y"
a = A()
a.x = 1
print(A.__slots__)
a.y = 1
# ---
class A: pass
A.__slots__ = "x"
a = A()
a.y = 5
print(a.y)
# ---
# `__slots__` from a generator is not possible yet, but from an iterator.
class A: __slots__ = iter(["x", "y"])
a = A()
a.y = 1
print(a.y, list(A.__slots__))
# ---
# raises: KeyError
# The view of an instance is live.
class A: pass
a = A()
d = a.__dict__
print(d, len(d))
a.x = 1
a.y = [1]
print(d, len(d), "x" in d, "z" in d, d["x"], [*d], list(d.keys()), list(d.values()), list(d.items()))
del a.x
print(d, d.get("x"), d.get("y"), d.get("x", 5), d == {"y": [1]})
d["z"]
# ---
class A:
    def __init__(self): self.b = 1; self.a = 2
print(A().__dict__, sorted(A().__dict__), {**A().__dict__}, dict(A().__dict__))
for key, value in A().__dict__.items(): print(key, value)
# ---
class A: pass
a = A()
a.self = a
print(len(a.__dict__), a.__dict__["self"] is a)
# ---
# The view of a class.
class A:
    x = 1
    def f(self): pass
d = A.__dict__
print(type(d), len(d), list(d), d["x"], "f" in d, type(d["f"]))
A.y = 2
del A.x
print(list(d), d.get("x", "none"))
class B(A): pass
print(list(B.__dict__), "y" in B.__dict__)
# ---
# raises: TypeError
class A: pass
A.__dict__["x"] = 1
# ---
# raises: TypeError
class A: pass
del A.__dict__["x"]
# ---
# raises: AttributeError
class A: pass
A.__dict__ = {}
# ---
# raises: KeyError
class A: pass
A.__dict__["x"]
# ---
class A: x = 1
print({k: v for k, v in A.__dict__.items() if k == "x"}, A.__dict__.copy()["x"], A.__dict__ == dict(A.__dict__))
# ---
class A: pass
print(A.__dict__["__dict__"], A.__dict__["__weakref__"], type(A.__dict__["__dict__"]))
a = A()
a.x = 1
print(A.__dict__["__dict__"].__get__(a))
# ---
print("append" in list.__dict__, "append" in object.__dict__, type(list.__dict__["append"]))
# ---
# raises: AttributeError
(5).__dict__
# ---
# raises: AttributeError
object().__dict__
# ---
# raises: AttributeError
[].__dict__
# ---
# raises: TypeError
class A: pass
{A.__dict__: 1}
# ---
# Order of the attributes and of the resolution.
class O: pass
class A(O): pass
class B(O): pass
class C(O): pass
class D(A, B): pass
class E(B, C): pass
class F(D, E): pass
print([c.__name__ for c in F.__mro__])
# ---
# raises: TypeError
class X: pass
class Y: pass
class A(X, Y): pass
class B(Y, X): pass
class C(A, B): pass
# ---
# raises: TypeError
class A: pass
class B(A): pass
class C(A, B): pass
# ---
# raises: TypeError
class A: pass
class C(A, A): pass
# ---
# raises: AttributeError
# An instruction runs before and after a change of the class.
class A:
    def f(self): return "A"
class B(A): pass
def call(x): return x.f()
b = B()
print(call(b), call(b))
A.f = lambda self: "new A"
print(call(b), call(b))
B.f = lambda self: "B"
print(call(b), call(b))
b.f = lambda: "instance"
print(call(b), call(b))
del b.f
print(call(b), call(b))
del B.f
print(call(b), call(b))
del A.f
call(b)
# ---
# raises: AttributeError
class C: x = 1
def read(o): return o.x
c = C()
print(read(c), read(c))
C.x = 2
print(read(c))
c.x = 3
print(read(c), read(c))
C.x = property(lambda self: "property")
print(read(c), read(c))
C.x = 4
print(read(c), read(c))
del c.x
print(read(c), read(c))
del C.x
read(c)
# ---
# Names that belong to one class.
class A:
    def __init__(self): self.__x = "A"
    def get(self): return self.__x
class B(A):
    def __init__(self): super().__init__(); self.__x = "B"
    def get2(self): return self.__x
b = B()
print(b.get(), b.get2(), b.__dict__)
# ---
# raises: TypeError
class A: pass
A().__class__ = 5
# ---
# raises: TypeError
class A: pass
A.__bases__ = 5
# ---
# raises: TypeError
class A: pass
class B: pass
a = A()
print(a.__class__ is A)
del a.__class__
# ---
# `object` and its methods.
o = object()
print(o.__eq__(o), o.__eq__(1), o.__ne__(1), o.__ne__(o), o.__hash__() == hash(o), o.__repr__() == repr(o), o.__str__() == str(o))
print(o.__lt__(o), o.__le__(o), o.__gt__(1), o.__ge__(1), o.__format__("") == str(o), o.__init__(), o.__class__)
print(object.__init__.__name__)
# ---
# raises: AttributeError
object().x
# ---
# raises: TypeError
object(1)
# ---
# raises: TypeError
object() < object()
# ---
# `__class_getitem__`
class A:
    def __class_getitem__(cls, item): return cls.__name__, item
class B(A): pass
print(A[1], B[1, 2])
# ---
# raises: TypeError
class A: pass
A[1]
# ---
# `__getattr__` in a class with slots.
class A:
    __slots__ = "x"
    def __getattr__(self, name): return f"no {name}"
a = A()
print(a.x, a.y)
a.x = 1
print(a.x)
# ---
# raises: TypeError
class A:
    def __eq__(self, other): return True
print(A.__hash__, A() == 1)
hash(A())
# ---
class A:
    __eq__ = object.__eq__
    __hash__ = object.__hash__
a = A()
print(a == a, a == 1, hash(a) == object.__hash__(a), {a: 1}[a])
# ---
# Nothing in the namespace holds the cell any more, but the engine still knows it.
class A:
    __classcell__ = [1, 2]
    del __classcell__
    x = [str(i) * 3 for i in range(50)]
    y = [str(i) * 3 for i in range(50)]
print(A.x[7], A.y[8])
# ---
# The namespace can lose the cell of the class around this one while its body runs.
class A:
    __classcell__ = [1, 2]
    del __classcell__
    class B:
        x = [str(i) * 3 for i in range(50)]
    y = [str(i) * 3 for i in range(50)]
print(A.B.x[7], A.y[8])
# ---
# The iterator of `__slots__` creates a class first.
class It:
    def __iter__(self):
        class Inner(int): pass
        return iter(['a'])
class C:
    __slots__ = It()
print(C.__name__)
# ---
# The iterator of `__slots__` creates a class first.
class It:
    def __iter__(self):
        class Inner(int): pass
        print(Inner.__name__)
        return iter(['a', '__dict__'])
class C:
    __slots__ = It()
c = C()
c.a = 1
c.b = 2
print(C.__name__, C.a, c.a, c.b, c.__dict__['b'], C.__mro__)
# ---
class M(type):
    def __prepare__(name, bases):
        class Helper: pass
        return {}
class C(metaclass=M):
    __slots__ = 'a',
print(C.__name__, C.a)
# ---
# raises: RuntimeError
class A:
    def f(self):
        class B:
            y = __class__
            x = super()
A().f()
# ---
# raises: RuntimeError
class A:
    x = super
    def g(self): return self.x()
A().g()
# ---
# raises: RuntimeError
class A:
  def f(self):
    class B:
      x = super()
A().f()
# ---
# raises: RuntimeError
class A:
    x = super()
# ---
# Reading an attribute can replace `__getattr__`. The old one runs then.
class A:
    def __getattr__(self, name): return "old " + name
    def __getattribute__(self, name):
        A.__getattr__ = lambda self, name: "new " + name
        return object.__getattribute__(self, name)
print(A().x, A().x)
# ---
class A:
    @property
    def p(self):
        A.__getattr__ = lambda self, name: "new " + name
        return self.nope
a = A()
print(a.p)
# ---
class A:
    def __getattr__(self, name): return "old " + name
    @property
    def p(self):
        del A.__getattr__
        [str(i) * 9 for i in range(50)]
        return object.__getattribute__(self, "nope")
a = A()
print(a.p)
# ---
# raises: AttributeError
class A:
    def __getattribute__(self, name):
        A.__getattr__ = lambda self, name: "new " + name
        return object.__getattribute__(self, name)
a = A()
a.p
# ---
# The names in `__slots__` in any order, more than once, and with a name of the class.
class A: __slots__ = ("z", "b", "__own", "a", "b", "é", "z", "B", "_", "a1", "a10", "a2")
print([name for name in A.__dict__ if name[:2] != "__"])
class B(A): __slots__ = [name + str(i) for i in (3, 1, 2) for name in "ba"]
print([name for name in B.__dict__ if name[:2] != "__"])
b = B()
b.b3 = 1; b.a1 = 2; b.b = 3; b.é = 4
print(b.b3, b.a1, b.b, b.é, b.__slots__)
class C: __slots__ = ()
print("__dict__" in C.__dict__)
