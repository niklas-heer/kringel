# waits for: converting a value to 'int'
# A subclass of each built-in type.
class I(int): pass
class F(float): pass
class S(str): pass
class B(bytes): pass
class L(list): pass
class T(tuple): pass
class D(dict): pass
class E(set): pass
class Z(frozenset): pass
for value in [I(5), F(1.5), S("text"), B(b"data"), L([1, 2]), T((1, 2)), D({1: 2}), E({3}), Z({4})]:
    value.x = 1
    print(value, type(value).__name__, value.x, value.__dict__, type(value).__bases__, type(value).__mro__)
# ---
# Without a value.
class I(int): pass
class F(float): pass
class S(str): pass
class B(bytes): pass
class L(list): pass
class T(tuple): pass
class D(dict): pass
class E(set): pass
class Z(frozenset): pass
print(I(), F(), repr(S()), B(), L(), T(), D(), E(), Z())
# ---
# Methods, also those of the program, and `super`.
class Stack(list):
    def push(self, item): self.append(item); return self
    def append(self, item): print("append", item); super().append(item)
    def __len__(self): return super().__len__() * 10
    def __getitem__(self, index): return "item", super().__getitem__(index)
s = Stack([1])
s.push(2).push(3)
print(s, len(s), s[0], list.__len__(s), s == [1, 2, 3])
# ---
# waits for: '__missing__'
class Counter(dict):
    def __missing__(self, key): return 0
    def add(self, key): self[key] += 1
c = Counter()
for letter in "banana": c.add(letter)
print(c, c["z"], len(c), "a" in c)
# ---
# waits for: calculating with a 'str'
class Name(str):
    def __new__(cls, text, number): 
        self = super().__new__(cls, text + "!")
        self.number = number
        return self
    def __init__(self, text, number): print("init", self, text, number)
n = Name("abc", 5)
print(n, n.number, len(n), n == "abc!", n.upper(), type(n.upper()))
# ---
# waits for: converting a value to 'float'
class Celsius(float):
    @property
    def fahrenheit(self): return self * 1.8 + 32
    def __repr__(self): return "C(" + super().__repr__() + ")"
c = Celsius(100)
print(c, c.fahrenheit, c + 1, type(c + 1), [c])
# ---
# raises: AttributeError
class Point(tuple):
    def __new__(cls, x, y): return tuple.__new__(cls, (x, y))
    @property
    def x(self): return self[0]
    y = property(lambda self: self[1])
p = Point(3, 4)
print(p, p.x, p.y, p == (3, 4), hash(p) == hash((3, 4)), len(p))
x, y = p
print(x, y)
p.x = 5
# ---
# `__new__` and `__init__` of a list share the arguments.
class L(list):
    def __init__(self, *args): print("init", args); super().__init__(args)
print(L(1, 2), L())
# ---
# raises: TypeError
class L(list): pass
L(1, 2)
# ---
# raises: TypeError
class T(tuple):
    def __init__(self, *args): print("init", args)
print(T((1, 2)))
T(1, 2)
# ---
# waits for: converting a value to 'int'
class I(int):
    def __init__(self, *args): print("init", args)
print(I("12"), I("ff", 16), I())
# ---
# `__new__` can return something else.
class A:
    def __new__(cls): return 5
    def __init__(self): print("never")
print(A())
class B:
    def __new__(cls, x): return object.__new__(C if x else B)
    def __init__(self, x): print("B", x)
class C(B):
    def __init__(self, x): print("C", x)
print(type(B(0)), type(B(1)), type(C(0)))
# ---
# `__new__` may be any descriptor.
class A:
    @classmethod
    def __new__(cls, *args): return cls, args
print(A(1))
# ---
class D:
    def __get__(self, object, owner): return lambda *args: (object, owner, args)
class A: __new__ = D()
print(A(1))
# ---
class A: pass
A.__new__ = lambda cls: "function"
print(type(A.__dict__["__new__"]))
A()
# ---
class A: pass
A.__new__ = staticmethod(lambda cls: "static")
print(A())
del A.__new__
print(type(A()))
# ---
# `object.__new__` in a class with a built-in base.
class B(list): __new__ = object.__new__
print(B((1, 2)), type(B()))
# ---
# raises: TypeError
class B(list):
    def __new__(cls): return object.__new__(cls)
B()
# ---
# raises: TypeError
class B(int): pass
list.__new__(B)
# ---
# raises: TypeError
# waits for: converting a value to 'int'
print(list.__new__(list), int.__new__(int, 5), type(object.__new__(object)))
int.__new__(str)
# ---
# raises: TypeError
int.__new__()
# ---
# raises: TypeError
int.__new__(5)
# ---
# raises: TypeError
object.__new__(int)
# ---
# raises: TypeError
# Arguments that `object` does not want.
class A: pass
A(1)
# ---
# raises: TypeError
class A:
    def __init__(self, x): pass
object.__new__(A, 1)
print("fine")
A()
# ---
# raises: TypeError
class A:
    def __new__(cls, x): return object.__new__(cls, x)
A(1)
# ---
# raises: TypeError
class A:
    def __init__(self, x): super().__init__(x)
A(1)
# ---
class A:
    def __new__(cls, x): return super().__new__(cls)
print(type(A(1)))
A(1).__init__(1)
print("fine")
# ---
# raises: TypeError
class A:
    def __init__(self): return 5
A()
# ---
# Several bases, one of them built-in.
class Named:
    def name(self): return type(self).__name__
class L(Named, list): pass
class M(list, Named): pass
l, m = L([1]), M([2])
print(l, l.name(), m, m.name(), L.__base__, M.__base__, L.__bases__)
# ---
# raises: TypeError
class A(int, str): pass
# ---
# raises: TypeError
class A(list, dict): pass
# ---
# raises: TypeError
class A(int): pass
class B(str): pass
class C(A, B): pass
# ---
# raises: TypeError
class A(bool): pass
# ---
# raises: TypeError
class A(range): pass
# ---
# raises: TypeError
class A(slice): pass
# ---
# raises: TypeError
class A(type(None)): pass
# ---
# raises: TypeError
class A(type(lambda: 1)): pass
# ---
# raises: TypeError
class A(type(len)): pass
# ---
# waits for: converting a value to 'int'
# Subclasses of `int` calculate as `int`.
class I(int):
    def __add__(self, other): return I(int(self) + other)
i = I(5)
print(i + 1, type(i + 1), 1 + i, type(1 + i), i * 2, -i, i == 5, hash(i) == hash(5), i < 6, [1, 2, 3, 4, 5, 6][i])
# ---
# waits for: converting a value to 'int'
class R(int):
    def __radd__(self, other): return "radd"
print(1 + R(2), R(1) + R(2), R(1) + 2)
# ---
class S(str):
    def __eq__(self, other): return "eq"
    def __hash__(self): return 1
print(S("a") == "a", "a" == S("a"), hash(S("x")), {S("a"): 1})
# ---
# raises: TypeError
class S(str): __hash__ = None
{S("a"): 1}
# ---
class D(dict):
    def __getitem__(self, key): return "own"
    def __setitem__(self, key, value): super().__setitem__(key, value * 2)
    def __contains__(self, key): return True
d = D(a=1)
d["b"] = 2
print(d["zzz"], "zzz" in d, d)
# ---
class L(list):
    def __iter__(self): return iter("own")
    def __contains__(self, item): return item == 7
print([x for x in L([1])], 7 in L(), 1 in L([1]), [*L([1])])
# ---
# `__bool__` and `__len__` of a subclass.
class L(list):
    def __bool__(self): return True
class M(list):
    def __len__(self): return 0
print(bool(L()), bool(M([1])), "yes" if L() else "no")
# ---
# Subclass of a subclass.
class A(list):
    def f(self): return "A"
class B(A):
    def f(self): return "B", super().f()
b = B([1, 2])
b.append(3)
print(b, b.f(), isinstance(b, list), B.__mro__)
# ---
# Equal and different types.
class A(list): pass
class T(tuple): pass
print(A([1]) == [1], [1] == A([1]), A([1]) == A([1]), T((1,)) == (1,), A() == T(), {T((1,)): 2}[(1,)])
# ---
# raises: AttributeError
# Attributes next to the contents.
class L(list):
    kind = "class"
    def __init__(self, items, name): super().__init__(items); self.name = name
l = L([1, 2], "n")
l.append(3)
l.kind = "instance"
print(l, l.name, l.kind, L.kind, l.__dict__)
del l.kind
print(l.kind)
l.nothing
# ---
# raises: AttributeError
class L(list): __slots__ = ()
l = L([1])
print(l)
l.x = 1
# ---
# raises: AttributeError
class L(list): __slots__ = ("a", "b")
l = L([1])
l.a = 5
l.append(2)
print(l, l.a)
l.b
# ---
# raises: AttributeError
class T(tuple): __slots__ = ()
print(T((1, 2)))
T().x = 1
# ---
# raises: TypeError
class T(tuple): __slots__ = ("a",)
# ---
# raises: TypeError
class A(int): __slots__ = "x"
# ---
# waits for: the attribute 'fromkeys' of 'dict'
# Built-in class methods on a subclass.
class D(dict): pass
d = D.fromkeys("ab", 1)
print(d, type(d))
# ---
# waits for: converting a value to 'int'
# Exact types stay exact.
class I(int): pass
class S(str): pass
print(type(int(I(5))), type(str(S("a"))), type(I(5).real), type(I(3) + I(4)), type(+I(3)))
# ---
class S(str):
    def __str__(self): return "str"
    def __repr__(self): return "repr"
s = S("abc")
print(s, [s], str(s), repr(s), f"{s}")
# ---
# waits for: converting a value to 'float'
class F(float):
    def __format__(self, spec): return "<" + spec + ">"
print(f"{F(1)}", f"{F(1):abc}")
# ---
# raises: TypeError
class A(object): pass
class B(A, object): pass
print(A.__bases__, B.__mro__)
class C(object, A): pass
# ---
# Subclasses of descriptors.
class C(classmethod):
    tag = 1
class S(staticmethod):
    def __call__(self, *args): return "own", args
class A:
    f = C(lambda cls: cls.__name__)
    g = S(lambda: "static")
print(A.f(), A().f(), A.g(), A.__dict__["g"](5), A.__dict__["f"].tag)
# ---
# raises: TypeError
# `object.__new__` in a class with the parts of another type.
class A(list):
    def __new__(cls): return list.__new__(cls)
class B(A):
    __new__ = object.__new__
    def __init__(self): pass
b = B()
print(b)
# ---
# raises: TypeError
class A(tuple):
    def __new__(cls): return tuple.__new__(cls)
class B(A):
    __new__ = object.__new__
B()
# ---
# raises: TypeError
class A(int):
    def __new__(cls): return int.__new__(cls)
class B(A):
    __new__ = object.__new__
B()
# ---
# raises: TypeError
class A(str):
    def __new__(cls): return str.__new__(cls)
class B(A):
    __new__ = object.__new__
B()
# ---
# raises: TypeError
class A(dict):
    def __new__(cls): return dict.__new__(cls)
class B(A):
    __new__ = object.__new__
B()
# ---
# raises: TypeError
class A(type):
    def __new__(cls): return type.__new__(cls, 'x', (), {})
class B(A):
    __new__ = object.__new__
B()
# ---
# raises: TypeError
class A(list):
    def __new__(cls): return list.__new__(cls)
class B(A):
    __new__ = object.__new__
B(1)
# ---
# raises: TypeError
class A(list):
    def __new__(cls): return list.__new__(cls)
class B(A): pass
B.__new__ = object.__new__
B()
# ---
# raises: TypeError
class L(list): pass
object.__new__(L)
# ---
# raises: TypeError
class E(float): __slots__ = "a",
class F(E): pass
object.__new__(F)
