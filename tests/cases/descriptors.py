# A property with all three functions, through decorators.
class C:
    def __init__(self): self._x = 1
    @property
    def x(self):
        "the doc"
        return self._x
    @x.setter
    def x(self, value): self._x = value * 2
    @x.deleter
    def x(self):
        print("delete")
        self._x = 0
c = C()
print(c.x)
c.x = 5
print(c.x)
c.x += 1
print(c.x)
del c.x
print(c.x, C.x.__doc__, C.x.fget.__name__, C.x.fset.__name__, C.x.fdel.__name__)
print(type(C.x), C.x.__get__(c), C.x.__get__(None, C) is C.x)
# ---
# raises: AttributeError
# A property as a call, with keywords and a docstring.
class C:
    def get(self): return "got"
    def put(self, value): print("put", value)
    a = property(get, put, doc="text")
    b = property(fset=put)
    d = property()
    e = property(None, None, None, None)
c = C()
print(c.a, C.a.__doc__, C.b.__doc__, C.d.fget, C.d.fset, C.d.fdel, C.e.__doc__)
c.a = 1
c.b = 2
print(c.b)
# ---
# raises: AttributeError
# A property without a setter, with its name.
class C:
    @property
    def x(self): return 1
C().x = 5
# ---
# raises: AttributeError
class C:
    @property
    def x(self): return 1
del C().x
# ---
# raises: AttributeError
class C:
    x = property()
C().x
# ---
# raises: AttributeError
# The message has the name from the class statement, not the one of the access.
class C:
    @property
    def x(self): return 1
    y = x
print(C().y)
C().y = 5
# ---
# raises: AttributeError
# A property that comes later has no name.
class C: pass
C.x = property()
C().x
# ---
# raises: AttributeError
class C: pass
C.x = property(lambda self: 1)
C().x = 1
# ---
# raises: AttributeError
class C: pass
C.x = property(lambda self: 1)
del C().x
# ---
# `getter`, `setter` and `deleter` return a new property.
class C:
    def one(self): return 1
    def two(self): return 2
    p = property(one)
    q = p.getter(two)
    r = p.setter(lambda self, value: print("set", value))
    s = r.deleter(lambda self: print("del"))
c = C()
print(c.p, c.q, c.r, c.s, C.p is C.q, C.r.fget is C.p.fget, C.p.fset)
c.r = 1
c.s = 2
del c.s
# ---
# The docstring of a new getter wins if the old one came from a getter.
class C:
    def one(self): "one"
    def two(self): "two"
    p = property(one)
    q = p.getter(two)
    r = property(one, doc="own").getter(two)
print(C.p.__doc__, C.q.__doc__, C.r.__doc__)
# ---
# raises: AttributeError
# Property objects belong to no instance.
p = property(lambda self: self * 2)
print(p.__get__(4), p.__get__(4, int), p.fget(3))
p.__set__(1, 2)
# ---
p = property(lambda self: self * 2, lambda self, value: print("set", self, value), lambda self: print("del", self))
print(p.__set__(1, 2), p.__delete__(3))
# ---
# raises: AttributeError
property().fget = 1
# ---
# raises: TypeError
property(1, 2, 3, 4, 5)
# ---
# raises: TypeError
property(x=1)
# ---
# A subclass of property.
class Upper(property):
    def __get__(self, object, owner=None):
        if object is None: return self
        return super().__get__(object, owner), type(self).__name__
class C:
    @Upper
    def x(self): return "text"
print(C().x, type(C.x).__name__, isinstance(C.x, property))
# ---
class P(property):
    extra = 5
class C:
    @P
    def x(self):
        "doc"
        return 1
    @x.setter
    def x(self, value): print("set", value)
c = C()
c.x = 3
print(c.x, type(C.x), C.x.extra, C.x.__doc__)
# ---
# A class method gets the class, also through an instance and a subclass.
class A:
    @classmethod
    def f(cls, *args, **keywords): return cls.__name__, args, keywords
class B(A): pass
print(A.f(1), A().f(2), B.f(3, x=4), B().f())
f = B.f
print(f(), f.__self__, f.__func__.__name__, A.__dict__["f"].__func__ is f.__func__)
# ---
class A:
    @staticmethod
    def f(*args): return args
class B(A):
    g = staticmethod(len)
print(A.f(1), A().f(2), B.f(3), B().g("abc"), B.g("ab"))
s = staticmethod(lambda x: x + 1)
print(s(1), s.__func__(2), s.__get__(None, int)(3))
# ---
# A class method of another descriptor.
class A:
    @classmethod
    @property
    def x(cls): return cls.__name__
class B(A): pass
print(A.x, B.x, B().x)
# ---
class A:
    f = classmethod(staticmethod(lambda *args: args))
    g = staticmethod(classmethod(lambda cls: cls))
    h = classmethod(classmethod(lambda cls: cls))
print(A.f(1), A().f(2), type(A.g), A.h())
# ---
# A class method of a method: the class comes after the object of the method
class A:
    def m(*args): return [x.__name__ if isinstance(x, type) else type(x).__name__ for x in args]
    @classmethod
    def c(*args): return [x.__name__ for x in args]
o = A()
class B:
    m = classmethod(o.m)
    again = classmethod(classmethod(o.m))
    c = classmethod(A.c)
    add = classmethod([1].append)
class C(B): pass
print(B.m(), B().m(1), C.m("a", 2), C().again(), B.c(), C().c(), B.add(), C().add())
print(B.m.__self__, type(B.m.__func__), B.m.__func__ == o.m, B.__dict__["m"].__get__(None, C)())
for _ in range(3): print(B.m(1), B().m(1))
# ---
# raises: TypeError
# A class method of something that is no descriptor.
class A:
    f = classmethod(5)
print(type(A.f))
A.f()
# ---
# raises: TypeError
class A:
    f = classmethod(len)
A.f()
# ---
# raises: TypeError
# The parts and the calls of descriptors.
c = classmethod(print)
s = staticmethod(print)
print(c.__func__ is print, s.__func__ is print, callable(c), callable(s))
c.__get__(1)("from an instance", 2)
c.__get__(None, int)("from a class")
s.__get__(1)("static")
c()
# ---
def f(self, x): return self, x
print(f.__get__(1)(2), f.__get__(1, int)(3), f.__get__(None, int)(4, 5), f.__get__(None, int) is f)
g = f.__get__([])
print(type(g).__name__, g.__self__, g.__func__ is f, g(1))
# ---
# raises: TypeError
def f(self): pass
f.__get__(None)
# ---
# raises: TypeError
def f(self): pass
f.__get__(None, None)
# ---
# raises: TypeError
def f(self): pass
f.__get__()
# ---
# Methods of built-in types bind too.
a = list.append.__get__([1])
a(2)
print(a.__self__, [5].append.__self__)
b = [].append
print(type(b), type(b) is type(len), b == b, b == [].append, type(b).__name__)
# ---
# raises: TypeError
list.append.__get__(5)
# ---
print(list.append.__get__(None, int))
# ---
# Every kind of descriptor against an attribute of the instance.
class Get:
    def __get__(self, object, owner): return "from get"
class Set:
    def __set__(self, object, value): print("set", value)
class GetSet(Get, Set): pass
class Delete:
    def __delete__(self, object): print("delete")
class GetDelete(Get, Delete): pass
class C:
    get = Get()
    set = Set()
    get_set = GetSet()
    delete = Delete()
    get_delete = GetDelete()
c = C()
print(c.get, type(c.set), c.get_set, type(c.delete), c.get_delete)
d = c.__dict__
c.get = 1
print(c.get)
del c.get
print(c.get)
c.set = 2
print(type(c.set))
c.get_set = 3
print(c.get_set)
del c.delete
del c.get_delete
print(C.get, type(C.set), C.get_set)
# ---
# A data descriptor without `__get__` gives way when reading.
class Set:
    def __init__(self, place): self.place = place
    def __set__(self, object, value): object.values[self.place] = value
class C:
    x = Set("x")
    def __init__(self): self.values = {}
c = C()
print(type(c.x))
c.x = 5
print(c.values, type(c.x))
C.x = 1
c.x = 7
print(c.x)
C.x = Set("x")
c.x = 8
print(c.x, c.values)
# ---
# raises: AttributeError
class D:
    def __delete__(self, object): pass
class C: x = D()
C().x = 1
# ---
# raises: AttributeError
class D:
    def __set__(self, object, value): pass
class C: x = D()
del C().x
# ---
# What a descriptor gets.
class D:
    def __get__(self, object, owner=None): return type(object).__name__, owner
    def __set__(self, object, value): print("set", type(object).__name__, value)
    def __delete__(self, object): print("delete", type(object).__name__)
class A: x = D()
class B(A): pass
print(A.x, A().x, B.x, B().x)
B().x = 1
del B().x
A.x = 5
print(A.x, B.x)
# ---
# `__get__` in an instance of the descriptor does not count.
class D: pass
d = D()
d.__get__ = lambda *args: 1
class C: x = d
print(C().x is d, C.x is d)
# ---
# `__get__` that is no function.
class Callable:
    def __call__(self, *args): return len(args)
class D: __get__ = Callable()
class C: x = D()
print(C().x, C.x)
# ---
# `__set_name__`: order and arguments.
class D:
    def __set_name__(self, owner, name): print(owner.__name__, name, owner.last)
class C:
    b = D()
    a = D()
    last = 5
C.late = D()
# ---
class D:
    def __set_name__(self, owner, name): self.name = f"_{name}"
    def __get__(self, object, owner):
        if object is None: return self
        return object.__dict__[self.name]
    def __set__(self, object, value): object.__dict__["x"]
class C: x = D()
print(C.x.name)
# ---
# `__set_name__` can change the class.
class D:
    def __set_name__(self, owner, name):
        owner.added = name
        print(self is owner.__dict__[name])
class C: x = D()
print(C.added)
# ---
# raises: TypeError
class D:
    def __set_name__(self, owner): pass
class C: x = D()
# ---
class D: pass
d = D()
d.__set_name__ = print
class C: x = d
print("nothing")
# ---
# Validation as in many programs.
class Positive:
    def __set_name__(self, owner, name): self.name = name; self.values = {}
    def __get__(self, object, owner): return self if object is None else self.values[object]
    def __set__(self, object, value):
        if value < 0: print("negative", self.name); return
        self.values[object] = value
class Account:
    balance = Positive()
    limit = Positive()
    def __init__(self, balance): self.balance = balance; self.limit = 10
a, b = Account(5), Account(6)
a.balance = -1
a.balance += 10
print(a.balance, b.balance, a.limit, Account.limit.name)
# ---
# A cached property writes to the instance.
class cached:
    def __init__(self, function): self.function = function
    def __set_name__(self, owner, name): self.name = name
    def __get__(self, object, owner):
        value = self.function(object)
        if self.name == "area": object.area = value
        return value
class Square:
    def __init__(self, side): self.side = side
    @cached
    def area(self):
        print("compute")
        return self.side ** 2
s = Square(3)
print(s.area, s.area, s.__dict__)
del s.area
print(s.area)
# ---
# `__getattr__` runs for an AttributeError from a property.
class C:
    @property
    def x(self): return self.missing
    def __getattr__(self, name): return f"default for {name}"
print(C().x, C().y)
# ---
# raises: AttributeError
class C:
    @property
    def x(self): return self.missing
C().x
# ---
# raises: AttributeError
# `__getattribute__` sees every access.
class C:
    y = 5
    def __init__(self): self.x = 1
    def __getattribute__(self, name):
        print("get", name)
        return object.__getattribute__(self, name)
    def f(self): return "f"
c = C()
print(c.x, c.y, c.f(), type(c).__name__, c.__class__)
print(c.nothing)
# ---
class C:
    def __getattribute__(self, name):
        print("attribute", name)
        return super().__getattribute__(name)
    def __getattr__(self, name): return f"default {name}"
c = C()
c.x = 1
print(c.x, c.y, c.method)
# ---
class A:
    def __getattribute__(self, name): return f"all {name}"
class B(A):
    def f(self): pass
b = B()
b.x = 1
print(b.x, b.f, b.__class__, b.__dict__, isinstance(b, B))
A.__getattribute__ = object.__getattribute__
print(b.x, b.f())
del A.__getattribute__
print(b.x)
# ---
# raises: TypeError
# Special methods do not go through `__getattribute__`.
class C:
    def __getattribute__(self, name): print(name); return None
    def __len__(self): return 3
    def __call__(self): return "called"
c = C()
print(len(c), c())
c.x()
# ---
# raises: AttributeError
# `__setattr__` and `__delattr__`.
class C:
    def __setattr__(self, name, value):
        print("set", name, value)
        object.__setattr__(self, name, value)
    def __delattr__(self, name):
        print("delete", name)
        super().__delattr__(name)
c = C()
c.x = 1
c.x += 1
print(c.x, c.__dict__)
del c.x
print(c.__dict__)
del c.x
# ---
class A: pass
a = A()
a.x = 1
A.__setattr__ = lambda self, name, value: print("ignored", name, value)
a.x = 2
print(a.x)
del A.__setattr__
a.x = 3
print(a.x)
# ---
# Read-only objects.
class Frozen:
    def __init__(self, x): object.__setattr__(self, "x", x)
    def __setattr__(self, name, value): print("no")
    def __delattr__(self, name): print("no")
f = Frozen(5)
f.x = 6
del f.x
print(f.x)
# ---
# raises: TypeError
class C:
    def __init__(self): self.x = 1
    def __setattr__(self, name): pass
C()
# ---
# raises: AttributeError
c = type("C", (), {})()
print(object.__setattr__(c, "x", 1), object.__getattribute__(c, "x"), object.__delattr__(c, "x"))
object.__getattribute__(c, "x")
# ---
# raises: TypeError
class C: pass
object.__setattr__(C, "x", 1)
# ---
# raises: TypeError
class C: pass
object.__delattr__(C, "x")
# ---
# raises: TypeError
class C: pass
object.__getattribute__(C(), 5)
# ---
# raises: TypeError
class C: pass
object.__setattr__(C(), 5, 5)
# ---
# raises: AttributeError
class C: x = 5
print(type.__getattribute__(C, "x"))
type.__setattr__(C, "y", 6)
print(C.y)
type.__delattr__(C, "y")
C.y
# ---
# raises: AttributeError
object.__setattr__(5, "x", 1)
# ---
# raises: AttributeError
object().x = 1
# ---
# raises: TypeError
type.__setattr__(int, "x", 1)
# ---
# raises: TypeError
# Functions keep some attributes to themselves.
def f(): pass
f.__code__ = 5
# ---
# raises: AttributeError
def f(): pass
f.__globals__ = 5
# ---
# raises: AttributeError
def f(): pass
f.__builtins__ = 5
# ---
# raises: TypeError
def f(): pass
f.__type_params__ = 5
# ---
# raises: AttributeError
def f(): pass
f.__closure__ = 5
# ---
def f(): pass
f.__get__ = 5
f.__call__ = 6
print(f.__get__, f.__call__, f.__dict__, f())
# ---
# raises: AttributeError
len.__self__ = 5
# ---
# raises: AttributeError
len.__name__ = 5
# ---
# raises: AttributeError
len.x = 5
# ---
# raises: AttributeError
[].append.x = 5
# ---
# raises: AttributeError
[].append.__name__ = 5
# ---
# raises: AttributeError
class A:
    def f(self): pass
A().f.x = 5
# ---
# raises: AttributeError
class A:
    def f(self): pass
A().f.__self__ = 5
# ---
# raises: AttributeError
class A: pass
A().__weakref__ = 5
# ---
class A: pass
print(A().__weakref__)
# ---
# raises: TypeError
class A: pass
a = A()
a.__dict__ = 5
# ---
# A name in the class wins over a method of its metaclass.
class M(type):
    def f(cls): return "metaclass"
    def g(cls): return "metaclass"
    x = 1
class A(metaclass=M):
    def f(*args): return "class", len(args)
print(A.f(), A.g(), A.x)
# ---
class A:
    def mro(*args): return "class", len(args)
    __subclasses__ = lambda: "own"
print(A.mro(), A.__subclasses__())
# ---
# raises: TypeError
# `__call__` with `__get__` binds before the message about keywords.
class D:
    def __get__(self, object, owner): print("bind"); return lambda: 1
class C: __call__ = D()
C()(**{1: 2})
# ---
class D:
    def __get__(self, object, owner): print("bind"); return lambda *args: args
class C: __call__ = D()
print(C()(5), callable(C()))
# ---
# Attributes of built-in types.
f = range.start
print(f, f.__get__(range(6)), type(f), f.__name__, f.__objclass__, f.__qualname__)
g = type.__name__ and type.__dict__["__name__"]
print(g, type(g), g.__get__(int), g.__objclass__, g.__get__(None, int) is g)
# ---
# raises: TypeError
type.__dict__["__name__"].__get__("x")
# ---
# raises: AttributeError
type.__dict__["__mro__"].__set__(int, 6)
# ---
# raises: AttributeError
(5).real = 1
# ---
print(list.append.__objclass__, list.append.__name__, list.append.__qualname__)
print(type.__dict__["__name__"].__get__(int), type(type.__dict__["__mro__"]).__name__)
# ---
# The class changes while the docstring of the function is computed.
class D:
    def __get__(self, o, t): return self.n
class W:
    @property
    def __doc__(self):
        CM.__doc__ = None
        a = [str(i) * 4 for i in range(100)]
        return self.nope
class CM(classmethod):
    __doc__ = D()
CM.__dict__['__doc__'].n = 'abc'
print(CM(W()).__doc__)
# ---
# The static method gets another function while its docstring is computed.
class W:
    def __init__(self): self.count = 0
    @property
    def __doc__(self):
        if O:
            O[0].__init__(len)
            x = [str(i) * 9 for i in range(50)]
        return self.nope
    def __getattr__(self, name):
        x = [str(i) * 9 for i in range(50)]
        return type(self).__name__ + name
O = []
m = staticmethod(W())
O.append(m)
print(m.__doc__)
# ---
# raises: AttributeError
# The old property gets another name while the new one is created.
class P(property):
    def __init__(self, *a):
        super().__init__(*a)
        if O[0] is not None:
            O[0].__set_name__(int, 'other')
            x = [str(i) * 9 for i in range(100)]
O = [None]
p = P(lambda s: 1)
def nm(n): p.__set_name__(int, 'x' * n + str(n))
nm(40)
def z(a, b, c, d, e): return [a, b, c, d, e]
z(1, 2, 3, 4, 5)
O[0] = p
class C: pass
def change(): C.q = p.setter(None)
change()
O[0] = None
x = [str(i) * 9 for i in range(100)]
C().q = 3
# ---
p = property(lambda s: 1, doc='d')
print(p.__doc__, property.__dict__['__doc__'])
# ---
# waits for: deleting '__doc__' of a property
p = property(len)
del p.__doc__
print(p.__doc__)
# ---
# waits for: changing '__module__' of a built-in function
len.__module__ = 5
print(len.__module__)
# ---
# waits for: deleting '__module__' of a builtin_function_or_method
del len.__module__
print(len.__module__)
# ---
# waits for: a new attribute of a 'staticmethod' object
m = staticmethod(len)
m.foo = 3
print(m.foo)
# ---
# waits for: a new attribute of a 'classmethod' object
m = classmethod(len)
m.foo = 3
print(m.foo)
# ---
class CM(classmethod): pass
m = CM(len)
m.foo = 3
print(m.foo)
# ---
# Reading and calling give the same.
class CM(classmethod):
    def __doc__(self): return "from CM"
def f(cls): pass
f.__doc__ = lambda: "from wrapped"
cm = CM(f)
fn = cm.__doc__
print(fn(), cm.__doc__())
# ---
# raises: TypeError
class SM(staticmethod):
    def __name__(self): return "from SM"
def g(): pass
sm = SM(g)
sm.__name__()
# ---
# raises: TypeError
# A method of a built-in type works only with objects of that type.
class A: append = list.append
m = A().append
# ---
# raises: TypeError
class Base: append = list.append
class Sub(Base):
    def f(self): return super().append(1 // 0)
Sub().f()
# ---
# raises: ZeroDivisionError
class A: append = list.append
A().append(1 // 0)
# ---
# raises: TypeError
class A: append = list.append
A().append(1)
# ---
# raises: TypeError
class A:
    append = list.append
    def __getattr__(self, name): return name
A().append(1 // 0)
# ---
# raises: TypeError
class A:
    append = list.append
    def __getattribute__(self, name): return object.__getattribute__(self, name)
A().append(1 // 0)
# ---
# raises: TypeError
class M(type): append = list.append
class A(metaclass=M): pass
A.append(1 // 0)
# ---
# raises: TypeError
class M(type): append = list.append
class A(metaclass=M): pass
A.append
# ---
# raises: TypeError
class A: size = list.__len__
A().size
# ---
# raises: ZeroDivisionError
class A: size = list.__len__
A().size(1 // 0)
# ---
# raises: TypeError
class A: make = dict.__dict__["fromkeys"]
A.make
# ---
# raises: TypeError
class A: make = dict.__dict__["fromkeys"]
A().make(1 // 0)
# ---
# raises: TypeError
class A: make = dict.__dict__["fromkeys"]
A.make([1])
# ---
class D(dict): make = dict.__dict__["fromkeys"]
print(D.make([1]), type(D().make([1])))
# ---
class A: make = dict.fromkeys
print(A.make([1]), A().make([1]))
# ---
class A: new = list.__new__
print(A().new(list))
# ---
class A: real = int.__dict__["__class__"] if "__class__" in int.__dict__ else 1
print(A().real)
# ---
# raises: TypeError
class A: name = type.__dict__["__name__"]
A().name
# ---
# raises: TypeError
class A: name = type.__dict__["__mro__"]
A().name()
# ---
# raises: TypeError
class S: __slots__ = "a",
class B: a = S.a
B().a
# ---
# raises: TypeError
class S: __slots__ = "a",
class B: a = S.a
B().a()
# ---
# raises: TypeError
class S: __slots__ = "a",
class B: a = S.a
B().a = 1
# ---
class L(list): add = list.append
x = L(); x.add(1); m = x.add; m(2); print(x)
# ---
# raises: TypeError
list.append.__get__(5)
# ---
# raises: AttributeError
sm = staticmethod(len)
del sm.foo
# ---
# raises: AttributeError
cm = classmethod(len)
del cm.foo
# ---
# raises: AttributeError
class SM(staticmethod): pass
s = SM(len)
s.foo = 1
del s.foo
del s.foo
# ---
# waits for: deleting '__doc__' of a 'staticmethod' object
sm = staticmethod(len)
del sm.__doc__
print(sm.__name__)
# ---
# `__get__` of class methods that are written in C.
f = dict.__dict__["fromkeys"]
print(type(f.__get__).__name__, f.__get__.__name__)
print(f.__get__(None, dict)([1]), f.__get__({})([1]), f.__get__({}, dict)([1]), type(f.__get__(None, dict)).__name__)
class D(dict): pass
print(type(f.__get__(None, D)([1])).__name__, f.__get__(5, D)([1]), f.__get__(D())([1]))
# ---
# raises: TypeError
dict.__dict__["fromkeys"].__get__(5)
# ---
# raises: TypeError
dict.__dict__["fromkeys"].__get__(None, int)
# ---
# raises: TypeError
dict.__dict__["fromkeys"].__get__(5, 6)
# ---
# raises: TypeError
dict.__dict__["fromkeys"].__get__(None, None)
# ---
# raises: TypeError
dict.__dict__["fromkeys"].__get__(None)
# ---
# raises: TypeError
dict.__dict__["fromkeys"].__get__()
# ---
# raises: TypeError
dict.__dict__["fromkeys"].__get__(1,2,3)
# ---
# raises: AttributeError
len.__get__
# ---
# raises: AttributeError
dict.fromkeys.__get__
# ---
# raises: AttributeError
object.__new__.__get__
# ---
f = int.__dict__["from_bytes"]
print(f.__get__(True)(b"a"), f.__get__(5, bool)(b"a"))
# ---
# raises: TypeError
class A: f = dict.__dict__["fromkeys"]
print(A.__dict__["f"].__get__(None, dict)("a"))
A.f
# ---
f, g = dict.__dict__["fromkeys"], int.__dict__["from_bytes"]
print(f.__get__ == f.__get__, f.__get__ != f.__get__, f.__get__ == g.__get__, f.__get__ is f.__get__)
print(f.__get__ in {f.__get__: 1}, g.__get__ in {f.__get__: 1}, hash(f.__get__) == hash(f.__get__))
print(f.__get__(None, dict) == dict.fromkeys, [].append == [].append)
# ---
# Python finds these special methods through a `__get__` that creates garbage. The number for
# the call is only in the engine then: it is too large for a value without an object.
def junk(): return ["x" * 500 for _ in range(300)]
class Found:
    def __init__(self, function): self.function = function
    def __get__(self, owner, kind):
        junk()
        return self.function
class Sequence:
    def __len__(self): return 1 << 50
    __getitem__ = Found(lambda i: i + 1)
iterator = reversed(Sequence())
print(next(iterator), next(iterator), next(iterator))
for value in reversed(Sequence()):
    print(value)
    break
# ---
# The same for every other operation that gives a number to a special method.
N = 1 << 62
def junk(): return ["x" * 500 for _ in range(50)]
class Found:
    def __init__(self, name): self.name = name
    def __get__(self, owner, kind):
        junk()
        return Call(self.name)
class Call:
    def __init__(self, name): self.name = name
    def __call__(self, *values):
        junk()
        print(self.name, *values)
        return N + len(self.name)
class A:
    __getitem__, __setitem__, __delitem__ = Found("get"), Found("set"), Found("delete")
    __contains__, __call__, __round__ = Found("contains"), Found("call"), Found("round")
    __add__, __radd__, __iadd__ = Found("add"), Found("radd"), Found("iadd")
    __divmod__, __rdivmod__ = Found("divmod"), Found("rdivmod")
    __pow__, __rpow__, __ipow__ = Found("pow"), Found("rpow"), Found("ipow")
    __eq__, __lt__, __gt__, __hash__ = Found("eq"), Found("lt"), Found("gt"), Found("hash")
    __index__, __len__, __neg__ = Found("index"), Found("len"), Found("neg")
a = A()
print(a[N + 1], a[N + 1, N + 2])
a[N + 3] = N + 4
a[N + 5] += N + 6
del a[N + 7]
print(N + 8 in a, N + 9 not in a, a(N + 10, N + 11), round(a, N + 12))
print(a + (N + 13), (N + 14) + a, divmod(a, N + 15), divmod(N + 16, a))
print(a ** (N + 17), pow(a, N + 18, N + 19), pow(N + 20, a))
b = a
b += N + 21
c = a
c **= N + 22
print(b, c, a == N + 23, N + 24 == a, a < N + 25, N + 26 < a)
print([N + 27, N + 28].index(a), (N + 29, 1) < (a, 1), (N + 30, 1) == (a, 1))
print({N + 31: N + 32, a: N + 33}[a], hash((a, N + 34)) == hash((a, N + 34)))
print(len(a), -a, range(N * 2)[a], sorted([N + 35, N + 36], key=a), max(N + 37, N + 38, key=a))
print(list(map(a, [N + 39, N + 40])), list(filter(a, [N + 41])), sum([a, N + 42], N + 43))
# ---
# A collection while `__get__` runs also asks for the new value of an attribute, the spec of a
# format and the key of a missing entry.
N = 1 << 62
def junk(): return ["x" * 500 for _ in range(50)]
class Found:
    def __init__(self, function): self.function = function
    def __get__(self, owner, kind):
        junk()
        return self.function
def show(*values):
    junk()
    print([value for value in values if type(value) in (int, str)])
    return N + 1
class Data: __set__, __get__ = Found(show), lambda self, owner, kind: N + 2
class A:
    data = Data()
    __format__ = Found(lambda spec: spec * 2)
    __setattr__ = Found(lambda name, value: show(name, value))
class B:
    data = Data()
    __getattr__ = Found(show)
    __class_getitem__ = Found(lambda key: show(key))
class D(dict): __missing__ = Found(show)
a, b = A(), B()
a.value = N + 3
b.data = N + 4
print(a.data, b.data, b.other, B[N + 5], D()[N + 6], f"{a:{N + 7}}", format(a, str(N + 8)))
# ---
# `in` needs the item again after `__iter__`.
N = 1 << 62
def junk(): return ["x" * 500 for _ in range(50)]
class Found:
    def __get__(self, owner, kind):
        junk()
        return lambda: (iter([N + 1, N + 2]), junk())[0]
class A: __iter__ = Found()
print(N + 2 in A(), N + 3 in A(), N + 1 not in A())
# ---
# raises: TypeError
# Comparisons and operators need both values again after the first of two methods.
N = 1 << 62
def junk(): return ["x" * 500 for _ in range(50)]
class Found:
    def __init__(self, result): self.result = result
    def __get__(self, owner, kind):
        junk()
        return lambda *values: (print(values[0] - N), junk(), self.result)[2]
class A: __eq__ = __lt__ = __gt__ = __add__ = __iadd__ = __rsub__ = Found(NotImplemented)
class B(A): __eq__ = __gt__ = __radd__ = Found("B")
a = A()
print(a == N + 1, N + 2 == a, a != N + 3)
print([N + 4] == [a], (N + 5, 1) == (a, 1), slice(N + 6, a) == slice(a, N + 7))
a += N + 8
