# A metaclass sees and changes the class.
class M(type):
    def __new__(cls, name, bases, namespace):
        print("new", cls.__name__, name, bases, list(namespace))
        namespace["added"] = 1
        return super().__new__(cls, name, bases, namespace)
    def __init__(self, name, bases, namespace):
        print("init", self.__name__, bases, "added" in namespace)
        super().__init__(name, bases, namespace)
    def __call__(self, *args):
        print("call", args)
        return super().__call__(*args)
class A(metaclass=M):
    x = 5
    def __init__(self, y): self.y = y
class B(A): pass
b = B(3)
print(b.y, b.added, type(B), type(type(B)), isinstance(B, M), A.__class__)
# ---
# raises: AttributeError
# Attributes and methods of a metaclass are there for the class, not for its instances.
class M(type):
    kind = "meta"
    def describe(cls): return cls.__name__
    @property
    def size(cls): return 5
    @classmethod
    def make(mcs): return mcs.__name__
class A(metaclass=M): pass
print(A.kind, A.describe(), A.size, A.make(), M.describe(A))
A.size = 3
# ---
# raises: AttributeError
class M(type):
    kind = "meta"
class A(metaclass=M): pass
A().kind
# ---
# Order in which attributes of a class are found.
class Data:
    def __get__(self, object, owner): return "data", object is not None
    def __set__(self, object, value): print("set", value)
class Plain:
    def __get__(self, object, owner): return "plain", object is not None
class M(type):
    a = Data()
    b = Plain()
    c = "meta"
    d = Plain()
class A(metaclass=M):
    a = b = c = "class"
print(A.a, A.b, A.c, A.d)
A.a = 1
print(A.__dict__["a"])
# ---
# Special methods for a class come from its metaclass.
class M(type):
    def __len__(cls): return 7
    def __getitem__(cls, key): return cls.__name__, key
    def __iter__(cls): return iter([1, 2])
    def __contains__(cls, item): return item == 3
    def __repr__(cls): return f"<{cls.__name__}>"
    def __eq__(cls, other): return "eq"
    def __hash__(cls): return 1
    def __add__(cls, other): return "add", other
    def __bool__(cls): return False
class A(metaclass=M):
    def __len__(self): return 1
print(len(A), A[5], [*A], 3 in A, A, A == 5, hash(A), A + 1, bool(A), len(A()))
# ---
# The most special metaclass wins.
class M(type): pass
class N(M): pass
class A(metaclass=M): pass
class B(metaclass=N): pass
class C(A, B): pass
class D(A, metaclass=N): pass
class E(B, metaclass=M): pass
print(type(C), type(D), type(E))
# ---
# raises: TypeError
class M(type): pass
class N(type): pass
class A(metaclass=M): pass
class B(metaclass=N): pass
class C(A, B): pass
# ---
# raises: TypeError
class M(type): pass
class N(type): pass
class A(metaclass=M): pass
class B(A, metaclass=N): pass
# ---
# A metaclass may be any callable.
def make(name, bases, namespace, **keywords):
    print(name, bases, sorted(namespace), keywords)
    return "result"
class A(metaclass=make, x=1): y = 2
print(A)
# ---
class A(metaclass=lambda *args: type(*args)):
    def f(self): return __class__
print(A().f(), type(A))
# ---
# `__prepare__` gives the namespace.
class M(type):
    @classmethod
    def __prepare__(mcs, name, bases, **keywords):
        print("prepare", mcs.__name__, name, bases, keywords)
        return {"given": 5}
    def __new__(mcs, name, bases, namespace, **keywords):
        return super().__new__(mcs, name, bases, namespace)
    def __init__(cls, name, bases, namespace, **keywords): pass
class A(metaclass=M, x=1):
    print(given)
    given += 1
print(A.given)
# ---
class Log(dict):
    def __setitem__(self, key, value):
        print("set", key)
        super().__setitem__(key, value)
    def __getitem__(self, key):
        print("get", key)
        return super().__getitem__(key)
class M(type):
    def __prepare__(name, bases): return Log()
class A(metaclass=M):
    x = 1
    y = x
    print("body")
print(A.y, type(A.__dict__))
# ---
# raises: TypeError
class M(type):
    def __prepare__(name, bases): return 5
class A(metaclass=M): pass
# ---
class Make:
    def __call__(self, *args): return "called"
    def __prepare__(self, name, bases): return {"a": 1}
class A(metaclass=Make()): print(a)
print(A)
# ---
# A mapping that is no dictionary.
class Names:
    def __init__(self): self.data = {}
    def __getitem__(self, key): return self.data[key]
    def __setitem__(self, key, value): self.data[key] = value
    def __delitem__(self, key): del self.data[key]
class M(type):
    def __prepare__(name, bases): return Names()
    def __new__(mcs, name, bases, namespace): return type.__new__(mcs, name, bases, namespace.data)
class A(metaclass=M):
    x = 1
    y = x + 1
    del x
print(A.y, "x" in A.__dict__)
# ---
# raises: AttributeError
# The namespace of the metaclass is a copy.
class M(type):
    def __new__(mcs, name, bases, namespace):
        cls = super().__new__(mcs, name, bases, namespace)
        namespace["later"] = 1
        return cls
class A(metaclass=M): pass
A.later
# ---
# Metaclasses with `__setattr__`, `__delattr__`, `__getattribute__` and `__getattr__`.
class M(type):
    def __setattr__(cls, name, value):
        print("set", name)
        super().__setattr__(name, value)
    def __delattr__(cls, name):
        print("delete", name)
        super().__delattr__(name)
    def __getattribute__(cls, name):
        print("get", name)
        return super().__getattribute__(name)
    def __getattr__(cls, name): return f"default {name}"
class A(metaclass=M):
    x = 1
    def f(self): return "f"
A.x = 2
print(A.x, A.y, A().x, A.f(1), A().f())
del A.x
print(A.x)
# ---
# raises: AttributeError
class M(type):
    def __getattr__(cls, name): return f"{name}{name}"
class A(metaclass=M): pass
print(A.ab)
A().ab
# ---
# `type` with three arguments.
A = type("A", (), {"x": 1, "f": lambda self: self.x})
B = type("B", (A,), dict(y=2))
print(A, B, B().f(), B().y, B.__mro__, A.__module__, A.__qualname__, A.__doc__)
print(type("C", (list,), {})((5,)), type("D", (), {"__qualname__": "Q"}).__qualname__, type("D", (), {"__qualname__": "Q"}))
# ---
# raises: TypeError
type("A", (), {}, x=1)
# ---
# raises: TypeError
type("A", (), {}, 4)
# ---
# raises: TypeError
type(1, x=1)
# ---
# raises: TypeError
type()
# ---
# raises: TypeError
type("A", (), 5)
# ---
# raises: TypeError
type("A", [], {})
# ---
# raises: TypeError
type(5, (), {})
# ---
# raises: TypeError
type("A", (5,), {})
# ---
# raises: TypeError
type("A", (int, int), {})
# ---
# raises: TypeError
type("A", (), {"__qualname__": 5})
# ---
# raises: ValueError
type("A\0", (), {})
# ---
# raises: TypeError
class M(type): pass
print(type(M("A", (), {})), M(5))
# ---
# raises: AttributeError
class M(type): pass
type("A", (), {}).x
# ---
# `type(name, bases, namespace)` chooses the metaclass of the bases.
class M(type):
    def __new__(mcs, name, bases, namespace): print("M"); return type.__new__(mcs, name, bases, namespace)
class A(metaclass=M): pass
B = type("B", (A,), {})
print(type(B))
C = type.__new__(type, "C", (A,), {})
print(type(C))
# ---
# `type.__call__` skips `__init__` if `__new__` returned something else.
class M(type):
    def __call__(cls, *args): print("before"); result = type.__call__(cls, *args); print("after"); return result
class A(metaclass=M):
    def __new__(cls, x): return x
    def __init__(self, x): print("init")
print(A(5))
class B(metaclass=M):
    def __init__(self, x): print("init", x)
print(type(B(6)))
# ---
# A metaclass that skips `__init__` of the class.
class M(type):
    def __call__(cls): return "other"
class A(metaclass=M):
    def __init__(self): print("never")
print(A())
# ---
class Singleton(type):
    instances = {}
    def __call__(cls, *args):
        if cls not in cls.instances: cls.instances[cls] = super().__call__(*args)
        return cls.instances[cls]
class A(metaclass=Singleton):
    def __init__(self, x): self.x = x
print(A(1) is A(2), A(3).x)
# ---
# Keywords of a class statement go to `__init_subclass__`.
class A:
    def __init_subclass__(cls, /, x=0, **rest):
        super().__init_subclass__(**rest)
        print(cls.__name__, x, cls.y)
        cls.x = x
class B(A, x=5): y = 1
class C(B): y = 2
print(B.x, C.x)
# ---
# raises: TypeError
class A: pass
class B(A, x=1): pass
# ---
# raises: TypeError
class A(x=1): pass
# ---
# raises: TypeError
object.__init_subclass__(5)
# ---
# raises: TypeError
print(object.__init_subclass__(), int.__init_subclass__())
int.__init_subclass__(x=1)
# ---
# `__init_subclass__` runs after `__set_name__`, for the bases only.
class D:
    def __set_name__(self, owner, name): print("set name", name)
class A:
    def __init_subclass__(cls): print("init subclass", cls.__name__)
class B(A):
    x = D()
    def __init_subclass__(cls): print("B", cls.__name__); super().__init_subclass__()
class C(B): y = D()
# ---
# `super` and `__class__` in the methods that build the class.
class A:
    def __init_subclass__(cls, **keywords):
        print(__class__.__name__, cls.__name__)
        super().__init_subclass__(**keywords)
class B(A):
    def __init_subclass__(cls, **keywords):
        print(__class__.__name__, cls.__name__)
        super().__init_subclass__(**keywords)
class C(B): pass
# ---
class A:
    @classmethod
    def __init_subclass__(cls): print("explicit", cls)
class B(A): pass
# ---
class A:
    @staticmethod
    def __init_subclass__(): print("static")
class B(A): pass
# ---
# A registry.
class Plugin:
    registry = {}
    def __init_subclass__(cls, name, **rest):
        super().__init_subclass__(**rest)
        cls.registry[name] = cls
class One(Plugin, name="one"): pass
class Two(One, name="two"): pass
print(Plugin.registry)
# ---
# raises: TypeError
class A:
    def __init_subclass__(cls, name): pass
class B(A): pass
# ---
# raises: RuntimeError
# If a metaclass drops `__classcell__`, there is an error.
class M(type):
    def __new__(mcs, name, bases, namespace):
        return type.__new__(mcs, name, bases, {key: value for key, value in namespace.items() if key != "__classcell__"})
class A(metaclass=M):
    def f(self): return __class__
# ---
class M(type):
    def __new__(mcs, name, bases, namespace): return type.__new__(mcs, name, bases, {})
class A(metaclass=M): pass
print(A)
# ---
class M(type):
    def __new__(mcs, name, bases, namespace):
        type.__new__(mcs, "Other", bases, dict(namespace))
        return type.__new__(mcs, name, bases, namespace)
class A(metaclass=M):
    def f(self): return __class__
print(A().f())
# ---
# raises: TypeError
class M(type):
    def __new__(mcs, name, bases, namespace):
        result = type.__new__(mcs, name, bases, dict(namespace))
        type.__new__(mcs, "Other", bases, namespace)
        return result
class A(metaclass=M):
    def f(self): return __class__
# ---
# raises: TypeError
type("A", (), {"__classcell__": 5})
# ---
# raises: TypeError
class A:
    __classcell__ = 5
# ---
class A:
    def f(self): return __class__
print("__classcell__" in A.__dict__, "__class__" in A.__dict__)
# ---
# A class with an entry `__mro_entries__` as a base.
class Alias:
    def __mro_entries__(self, bases):
        print(len(bases))
        return (A, B)
class A: pass
class B: pass
class C(Alias()): pass
print(C.__bases__, C.__orig_bases__[0].__class__)
# ---
# raises: TypeError
class Alias:
    def __mro_entries__(self, bases): return [int]
class C(Alias()): pass
# ---
# raises: TypeError
class C(5): pass
# ---
# raises: TypeError
class C(len): pass
# ---
class M(type):
    def __mro_entries__(self, bases): return ()
class A(metaclass=M): pass
class B(A): pass
print(B.__bases__)
# ---
# raises: TypeError
type("A", (type("X", (), {"__mro_entries__": lambda self, bases: ()})(),), {})
# ---
# `isinstance` of metaclasses, and classes of classes.
class M(type): pass
class N(M, metaclass=M): pass
class A(metaclass=N): pass
print(type(A), type(N), type(M), isinstance(A, type), isinstance(N, M), isinstance(A, M))
# ---
# A metaclass with two bases.
class Named:
    def name(cls): return f"name {cls.__name__}"
class M(Named, type): pass
class A(metaclass=M): pass
print(A.name(), M.__mro__, M.__base__)
# ---
# raises: TypeError
class M(type, int): pass
# ---
class M(type): __slots__ = ()
class A(metaclass=M): pass
print(A.__class__)
# ---
# raises: TypeError
class M(type): __slots__ = ("x",)
# ---
# Attributes of the metaclass that classes change through `cls`.
class M(type):
    count = 0
    def __init__(cls, name, bases, namespace):
        type(cls).count += 1
        cls.number = M.count
class A(metaclass=M): pass
class B(A): pass
print(A.number, B.number, M.count, A.count)
# ---
# `mro()` and other methods of `type`.
class A: pass
class B(A): pass
class C(A): pass
class D(B, C): pass
print(D.mro(), A.__subclasses__(), D.__base__, type.mro(int))
print(object.__subclasses__ is not None, type.__subclasses__(A), int.__base__, bool.__base__, object.__base__)
# ---
# raises: AttributeError
class A: pass
class B(A): pass
B.__base__ = A
# ---
# raises: AttributeError
class A: pass
A.__mro__ = 5
# ---
class A: pass
A.__name__ = "B"
A.__module__ = "m"
print(A, A.__name__, A.__qualname__, A.__module__)
# ---
print(int.__module__, type.__module__, object.__qualname__, int.__name__)
class A: __module__ = 5
print(A.__module__, A)
# ---
class A: "doc"
print(A.__doc__, A().__doc__, type.__dict__["__doc__"].__get__(A))
A.__doc__ = "new"
print(A.__doc__)
# ---
class A:
    @property
    def __doc__(self): return "computed"
print(type(A.__doc__), A().__doc__)
# ---
class A: x: int = 5
class B(A): pass
class C: pass
print(A.__annotations__, B.__annotations__, C.__annotations__)
A.__annotations__ = {"y": 1}
print(A.__annotations__)
C.__annotations__["z"] = 1
print(C.__annotations__)
# ---
# raises: AttributeError
int.__annotations__
# ---
# raises: TypeError
int.x = 5
# ---
# raises: TypeError
del int.real
# ---
# raises: TypeError
type.x = 5
