# Objects of several classes at the same instruction.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def __init__(self): self.a = 1
class B:
    def __init__(self): self.b = 2; self.a = 3
class C: a = 4
class D(A): a = 5
for x in [A(), B(), C(), D(), A(), B(), C, D, A()] * 2: print(read(x))
# ---
# The same names in another order have other positions.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A: pass
x, y = A(), A()
x.a = 1; x.b = 2
y.b = 3; y.a = 4
print([read(z) for z in [x, x, y, x, y, y]])
for z in [x, y, x]: write(z, read(z) * 10)
print(x.a, x.b, y.a, y.b)
# ---
# An attribute that is gone, also when it comes back at another position.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A: a = "class"
x = A()
x.a = 1; x.b = 2
print(read(x), read(x))
del x.a
print(read(x), read(x), x.b)
x.a = 3
print(read(x), x.__dict__)
del x.b
print(read(x), x.__dict__)
write(x, 4)
print(read(x), x.__dict__)
# ---
# raises: AttributeError
# Deleting in a loop.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A: pass
def drop(x): del x.a
x = A()
x.b = 0
for i in range(4):
    write(x, i); print(read(x), x.__dict__)
    drop(x); print(x.__dict__)
read(x)
# ---
# An object with so many attributes that it gets a table.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Big:
    def a(self): return "method"
def fill(x):
    x.n0 = 0
    x.n1 = 1
    x.n2 = 2
    x.n3 = 3
    x.n4 = 4
    x.n5 = 5
    x.n6 = 6
    x.n7 = 7
    x.n8 = 8
    x.n9 = 9
    x.n10 = 10
    x.n11 = 11
    x.n12 = 12
    x.n13 = 13
    x.n14 = 14
    x.n15 = 15
    x.n16 = 16
    x.n17 = 17
    x.n18 = 18
    x.n19 = 19
    x.n20 = 20
    x.n21 = 21
    x.n22 = 22
    x.n23 = 23
    x.n24 = 24
    x.n25 = 25
    x.n26 = 26
    x.n27 = 27
    x.n28 = 28
    x.n29 = 29
    x.n30 = 30
    x.n31 = 31
    x.n32 = 32
    x.n33 = 33
    x.n34 = 34
    x.n35 = 35
    x.n36 = 36
    x.n37 = 37
    x.n38 = 38
    x.n39 = 39
    x.n40 = 40
    x.n41 = 41
    x.n42 = 42
    x.n43 = 43
    x.n44 = 44
    x.n45 = 45
    x.n46 = 46
    x.n47 = 47
    x.n48 = 48
    x.n49 = 49
    x.n50 = 50
    x.n51 = 51
    x.n52 = 52
    x.n53 = 53
    x.n54 = 54
    x.n55 = 55
    x.n56 = 56
    x.n57 = 57
    x.n58 = 58
    x.n59 = 59
    x.n60 = 60
    x.n61 = 61
    x.n62 = 62
    x.n63 = 63
    x.n64 = 64
    x.n65 = 65
    x.n66 = 66
    x.n67 = 67
    x.n68 = 68
    x.n69 = 69
    x.n70 = 70
    x.n71 = 71
    x.n72 = 72
    x.n73 = 73
    x.n74 = 74
    x.n75 = 75
    x.n76 = 76
    x.n77 = 77
    x.n78 = 78
    x.n79 = 79
    x.n80 = 80
    x.n81 = 81
    x.n82 = 82
    x.n83 = 83
    x.n84 = 84
    x.n85 = 85
    x.n86 = 86
    x.n87 = 87
    x.n88 = 88
    x.n89 = 89
    x.n90 = 90
    x.n91 = 91
    x.n92 = 92
    x.n93 = 93
    x.n94 = 94
    x.n95 = 95
    x.n96 = 96
    x.n97 = 97
    x.n98 = 98
    x.n99 = 99
    x.n100 = 100
    x.n101 = 101
    x.n102 = 102
    x.n103 = 103
    x.n104 = 104
    x.n105 = 105
    x.n106 = 106
    x.n107 = 107
    x.n108 = 108
    x.n109 = 109
    x.n110 = 110
    x.n111 = 111
    x.n112 = 112
    x.n113 = 113
    x.n114 = 114
    x.n115 = 115
    x.n116 = 116
    x.n117 = 117
    x.n118 = 118
    x.n119 = 119
    x.n120 = 120
    x.n121 = 121
    x.n122 = 122
    x.n123 = 123
    x.n124 = 124
    x.n125 = 125
    x.n126 = 126
    x.n127 = 127
    x.n128 = 128
    x.n129 = 129
    x.n130 = 130
    x.n131 = 131
    x.n132 = 132
    x.n133 = 133
    x.n134 = 134
    x.n135 = 135
    x.n136 = 136
    x.n137 = 137
    x.n138 = 138
    x.n139 = 139
x, y = Big(), Big()
fill(x)
print(call(y), call(x))
write(x, len)
print(call(y), read(x))
x.a = lambda: "own"
print(call(x), call(y), call(x))
del x.a
print(call(x), call(y))
# ---
# Positions after the fourth one.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def __init__(self):
        self.b = 1; self.c = 2; self.d = 3; self.e = 4; self.a = 5; self.f = 6
x, y = A(), A()
write(x, 50)
print(read(x), read(y), x.f, y.f)
write(y, 60)
print(read(x), read(y), x.__dict__)
del x.b
print(read(x), read(y), x.__dict__)
write(x, 70)
print(read(x), read(y), x.__dict__)
# ---
# The class gets a data descriptor of the same name.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A: pass
x = A()
write(x, 1); write(x, 2)
print(read(x), read(x))
A.a = property(lambda self: "property", lambda self, value: print("set", value))
print(read(x), read(x))
write(x, 3)
print(x.__dict__)
del A.a
print(read(x))
write(x, 4)
print(read(x))
# ---
# A base gets a data descriptor of the same name.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Base: pass
class A(Base): pass
x = A()
write(x, 1)
print(read(x))
Base.a = property(lambda self: "property", lambda self, value: print("set", value))
print(read(x)); write(x, 2)
A.a = 5
print(read(x)); write(x, 3)
print(read(x))
del A.a
print(read(x))
# ---
# A plain value in the class is replaced by a descriptor.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Data:
    def __get__(self, object, owner): return "data"
    def __set__(self, object, value): print("set", value)
class A: a = 0
x = A()
write(x, 1)
print(read(x))
A.a = 5
print(read(x))
A.a = Data()
print(read(x)); write(x, 2)
A.a = 6
print(read(x)); write(x, 3)
print(read(x))
# ---
# The class of a plain value starts to be a descriptor.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Value: pass
class A: a = Value()
x = A()
write(x, 1)
print(read(x))
Value.__get__ = lambda self, object, owner: "get"
print(read(x))
write(x, 2)
print(read(x))
Value.__set__ = lambda self, object, value: print("set", value)
print(read(x))
write(x, 3)
del Value.__get__
print(read(x))
write(x, 4)
del Value.__set__
write(x, 5)
print(read(x))
# ---
# A base of the class of a plain value starts to be a descriptor.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Base: pass
class Value(Base): pass
class A: a = Value()
x = A()
write(x, 1)
print(read(x))
Base.__set__ = lambda self, object, value: print("set", value)
Base.__get__ = lambda self, object, owner: "get"
print(read(x))
write(x, 2)
# ---
# A value of the class that becomes callable is no method.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Value:
    def __call__(self, *args): return "called", len(args)
class A: a = Value()
x = A()
print(call(x), call(x))
Value.__get__ = lambda self, object, owner: lambda: ("bound", type(object))
print(call(x), call(x))
# ---
# `__getattribute__` comes to the class A and goes.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Base: pass
class A(Base):
    def __init__(self): self.a = 1
x = A()
print(read(x), read(x))
A.__getattribute__ = lambda self, name: "own " f"{name}"
print(read(x), read(x))
write(x, 2)
del A.__getattribute__
print(read(x), read(x))
# ---
# `__setattr__` comes to the class A and goes.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Base: pass
class A(Base): pass
x, y, z = A(), A(), A()
write(x, 1); write(x, 2)
A.__setattr__ = lambda self, name, value: print("set", name, value)
write(x, 3); write(y, 3)
print(read(x), y.__dict__)
del A.__setattr__
write(x, 4); write(y, 4); write(z, 4)
print(read(x), y.__dict__, z.__dict__)
# ---
# `__getattribute__` comes to the class Base and goes.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Base: pass
class A(Base):
    def __init__(self): self.a = 1
x = A()
print(read(x), read(x))
Base.__getattribute__ = lambda self, name: "own " f"{name}"
print(read(x), read(x))
write(x, 2)
del Base.__getattribute__
print(read(x), read(x))
# ---
# `__setattr__` comes to the class Base and goes.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Base: pass
class A(Base): pass
x, y, z = A(), A(), A()
write(x, 1); write(x, 2)
Base.__setattr__ = lambda self, name, value: print("set", name, value)
write(x, 3); write(y, 3)
print(read(x), y.__dict__)
del Base.__setattr__
write(x, 4); write(y, 4); write(z, 4)
print(read(x), y.__dict__, z.__dict__)
# ---
# `__getattribute__` for methods.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def a(self): return "method"
x = A()
print(call(x), call(x))
A.__getattribute__ = lambda self, name: lambda: f"own {name}"
print(call(x), call(x))
A.__getattribute__ = object.__getattribute__
print(call(x), call(x))
# ---
# `__getattr__` only gets what is missing.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def __getattr__(self, name): return f"missing {name}"
x, y = A(), A()
write(x, 1)
print([read(z) for z in [x, y, x, y]])
del x.a
print(read(x))
del A.__getattr__
write(x, 2)
print(read(x))
# ---
# A method is replaced in the class, a base and the instance.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class Base:
    def a(self): return "Base"
class Middle(Base): pass
class A(Middle): pass
x, y = A(), A()
print(call(x), call(y))
Base.a = lambda self: "Base 2"
print(call(x), call(y))
Middle.a = lambda self: "Middle"
print(call(x), call(y))
A.a = lambda self: "A"
print(call(x), call(y))
x.a = lambda: "own"
print(call(x), call(y), call(x))
del A.a
print(call(x), call(y))
del x.a
print(call(x), call(y))
del Middle.a
print(call(x), call(y))
# ---
# A method becomes something else.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def a(self): return "method"
x = A()
print(call(x), call(x))
A.a = staticmethod(lambda: "static")
print(call(x), call(x))
A.a = classmethod(lambda cls: cls)
print(call(x), call(x))
A.a = property(lambda self: lambda: "property")
print(call(x), call(x))
A.a = len
A.a = lambda self: "method 2"
print(call(x), call(x))
class Callable:
    def __call__(self): return "callable"
A.a = Callable()
print(call(x), call(x))
A.a = lambda self: "method 3"
print(call(x), call(x))
# ---
# A method that replaces itself while it runs.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def a(self):
        A.a = lambda self: "second"
        return "first"
x = A()
print(call(x), call(x), call(x))
# ---
# Writing runs code that changes the class.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def __init__(self): self.b = 0
def value():
    A.a = property(lambda self: "property", lambda self, value: print("set", value))
    return 5
def run(x, get): x.a = get()
x = A()
run(x, lambda: 1)
print(x.a)
run(x, value)
print(x.a, x.__dict__)
# ---
# Constants of a class are never stale.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    a = 0
    def add(self): A.a += 1; return self.a
x = A()
print([x.add() for i in range(5)], read(x), A.a)
A.a = "text"
print(read(x))
x.a = "own"
A.a = 7
print(read(x), x.add(), A.a)
# ---
# A counter in the class keeps methods right.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    a = 0
    def f(self): return 1
def f(x): return x.f()
x = A()
for i in range(3): A.a += f(x)
print(A.a)
A.f = lambda self: 10
for i in range(3): A.a += f(x)
print(A.a)
# ---
# raises: AttributeError
# `__slots__`.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    __slots__ = "a", "b"
class B(A): pass
class C(A): __slots__ = "c",
x, y, z = A(), B(), C()
for i in range(2):
    for w in [x, y, z]: write(w, i); print(read(w))
y.d = 5
write(y, 6)
print(read(y), y.__dict__)
del x.a
x.b = 1
write(x, 2)
print(x.a, x.b)
del x.a
read(x)
# ---
# raises: AttributeError
# The descriptor of a slot is replaced and comes back.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A: __slots__ = "a", "b"
x = A()
write(x, 1); write(x, 2)
print(read(x), read(x))
slot, other = A.a, A.b
A.a = property(lambda self: "property")
print(read(x))
A.a = other
write(x, 3)
print(read(x), x.b, slot.__get__(x))
A.a = slot
print(read(x), x.b)
del A.a
print(read(x))
# ---
# A slot and an attribute of the instance with the same name.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A: __slots__ = "a",
class B(A): pass
x = B()
write(x, 1)
slot = A.a
del A.a
write(x, 2)
print(read(x), x.__dict__, slot.__get__(x))
A.a = slot
print(read(x), x.__dict__)
write(x, 3)
del A.a
print(read(x))
# ---
# Methods of built-in types and their subclasses.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class L(list): pass
class M(list):
    def append(self, value): print("append", value); super().append(value)
def add(x): x.append(1)
x, y, z = [], L(), M()
for i in range(2):
    for w in [x, y, z]: add(w)
print(x, y, z)
L.append = lambda self, value: print("replaced")
for w in [x, y, z]: add(w)
print(x, y, z)
y.append = lambda value: print("own")
add(y); add(L()); add(x)
del L.append
add(y); add(L())
del y.append
add(y)
print(x, y, z)
# ---
# Attributes of subclasses of built-in types.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class L(list): pass
class D(dict): pass
class T(tuple): pass
class S(str): pass
class I(int): pass
objects = [L([1]), D({1: 2}), T((1, 2)), S("text"), L([2])]
for round in range(3):
    for x in objects: write(x, round); print(read(x))
print(objects)
for x in objects: del x.a
for x in objects: x.b = 1; write(x, 5); print(x.__dict__)
# ---
# Methods of values without a header.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def __repr__(self): return "A"
def length(x): return x.__repr__()
print([length(x) for x in [5, A(), True, 1180591620717411303424, A(), 6]])
# ---
# Classes, functions and `super` at the same instructions.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    a = "A"
    def f(self): return self
class B(A):
    def g(self): return super()
def f(): pass
b = B()
b.a = "b"
s = b.g()
f.a = "function"
for x in [A, B, b, f, s, A, b, f, s]: print(read(x))
A.a = "A 2"; f.a = "function 2"; B.a = "B"
for x in [A, B, b, f, s]: print(read(x))
for x in [A, B, f]: write(x, 1); print(read(x))
# ---
# Calls through a class do not become methods.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    def a(*args): return len(args)
class B(A): pass
for x in [A(), A, B(), B, A(), A]: print(call(x))
A.a = staticmethod(lambda *args: ("static", len(args)))
for x in [A(), A, B(), B, A(), A]: print(call(x))
# ---
# Methods of a metaclass.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class M(type):
    def a(cls): return "meta", cls.__name__
class A(metaclass=M): pass
class B(metaclass=M):
    def a(self=None): return "B"
for x in [A, B, B(), A, B]: print(call(x))
A.a = lambda: "A"
print(call(A), call(B))
M.a = property(lambda cls: lambda: "property", lambda cls, value: print("set", value))
print(call(A), call(B))
write(A, 5)
# ---
# Many classes, one after the other.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
for i in range(300):
    class A:
        def __init__(self): self.b = i; self.a = i
        def f(self): return self.a + self.b
    x = A()
    if read(x) != i or x.f() != 2 * i: print("wrong", i)
print("done")
# ---
# Objects and functions that are gone before the next ones come.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A: pass
def make(i): return lambda self: i
total = 0
for i in range(50):
    A.a = make(i)
    total += call(A())
    del A.a
print(total)
# ---
# raises: AttributeError
# An attribute that is missing, comes, and is missing again.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A: pass
x, y = A(), A()
write(y, 1)
print(read(y), read(y))
read(x)
# ---
# raises: AttributeError
# A failed write changes nothing.
def read(x): return x.a
def write(x, value): x.a = value
def call(x): return x.a()
class A:
    __slots__ = ()
class B(A): pass
write(B(), 1); write(B(), 2)
write(A(), 1)
# ---
# A class at an instruction that knows a method of its instances.
def call(x): return x.a()
class A:
    def a(self): return "A"
class B:
    a = classmethod(lambda cls: "B")
x = A()
print([call(y) for y in [x, x, B, x, A(), B(), B, x]])
class M(type):
    def a(cls): return "M"
class C(metaclass=M): pass
print([call(y) for y in [x, x, C, x, C, x]])
# ---
# `append` in a loop, with every kind of list.
class Plain(list): pass
class Own(list):
    def append(self, item): return "own", super().append(item)
def add(x, item): return x.append(item)
x, plain, own = [], Plain(), Own()
print([add(x, i) for i in range(10)], x)
for i in range(3):
    print(add(plain, i), add(own, i), add(x, i))
print(x, plain, own)
plain.append = lambda item: ("instance", item)
print(add(plain, 5), plain)
Own.append = lambda self, item: ("replaced", item)
print(add(own, 5), own, add(x, 6))
del Own.append
print(add(own, 7), own)
del plain.append
print(add(plain, 8), plain)
# ---
# `append` as a function, as a method that is kept, and with a list inside itself.
def add(f, *args): return f(*args)
x = []
f = x.append
for i in range(6): print(f(i))
for i in range(6): list.append(x, i)
for i in range(3): print(add(f, i), add(list.append, x, i))
x.append(x)
x.append(None)
print(x, len(x))
class L(list): pass
y = L()
for i in range(6): list.append(y, i)
print(y)
# ---
# raises: TypeError
def add(x, item): return x.append(item)
class Other:
    def append(self, item): return "other"
x = []
print([add(z, 1) for z in [x, Other(), x, Other()]], x)
x.append(1, 2)
# ---
# raises: TypeError
x = [1, 2, 3]
x.append(4)
x.append()
# ---
# raises: TypeError
x = [1, 2, 3]
x.append(4)
x.append(object=4)
# ---
# raises: TypeError
x = [1, 2, 3]
for i in range(3): list.append(x, i)
list.append((1, 2), 3)
# ---
# raises: TypeError
x = [1, 2, 3]
for i in range(3): list.append(x, i)
list.append(x)
# ---
# The class changes while the loop runs.
class L(list): pass
x = L()
for i in range(8):
    print(x.append(i))
    if i == 2: L.append = lambda self, item: ("class", item)
    if i == 4: x.append = lambda item: ("instance", item)
    if i == 5: del L.append
    if i == 6: del x.append
print(x)
# ---
# raises: ValueError
def add(x, item): x.append(item)
other = []
for i in range(5): add(other, i)
x = [3, 1, 2, 5, 4]
def key(item):
    add(x, item)
    x.pop()
    return item
x.sort(key=key)
# ---
# raises: ValueError
# The list has room for more items, also while it is sorted.
x = [3, 1, 2]
class Item:
    def __init__(self, number): self.number = number
    def __lt__(self, other):
        for i in range(5): x.append(i)
        x.clear()
        return self.number < other.number
x.clear()
for i in [3, 1, 2]: x.append(Item(i))
x.sort()
# ---
# waits for: changing '__class__'
# An object whose class changes, at instructions that know its old class.
class A:
    def f(self): return "A"
class B:
    def f(self): return "B"
def read(x): return x.a, x.f()
def write(x, value): x.a = value
x, y = A(), B()
for z in [x, x, y, y, x]: write(z, 1); print(read(z))
x.__class__ = B
for z in [x, x, y, y, x]: write(z, 2); print(read(z), type(z).__name__)
# ---
# raises: TypeError
# The descriptor of a slot that another class has.
def read(x): return x.a
class A: __slots__ = "a",
class B: __slots__ = "a",
x = B()
x.a = 1
print(read(x), read(x))
B.a = A.a
print(read(x))
# ---
# raises: TypeError
def write(x, value): x.a = value
class A: __slots__ = "a",
class B: __slots__ = "a",
x = B()
write(x, 1)
write(x, 2)
print(x.a)
B.a = A.a
write(x, 3)
# ---
# A plain value hides a method of a base, and goes away again.
def call(x): return x.a()
def read(x): return x.a
class Callable:
    def __init__(self, text): self.text = text
    def __call__(self, *args): return self.text, len(args)
class Base:
    def a(self): return "method"
class Middle(Base): pass
class A(Middle): pass
x = A()
print(call(x), call(x))
Middle.a = Callable("value")
print(call(x), call(x))
Middle.a = Callable("value 2")
print(call(x), call(x))
A.a = Callable("value 3")
print(call(x), call(x))
del A.a, Middle.a
print(call(x), call(x))
Middle.a = 5
print(read(x), read(x))
# ---
# All bound methods look the same to a cache, but each shows the attributes of its function.
class A:
    def f(self): "doc of f"
    def g(self): "doc of g"
    f.tag = "tag of f"
    g.tag = "tag of g"
    f.call = lambda: "call of f"
    g.call = lambda: "call of g"
a = A()
for m in [a.f, a.g, a.f, A.f, a.g, A().g]:
    print(m.tag, m.call(), m.__name__, m.__doc__, m.__qualname__)
def change():
    A.g.tag = "new tag"
    A.g.call = lambda: "new call"
for m in [a.g, a.g, a.f, a.g]:
    print(m.tag, m.call(), m.__func__.tag)
    change()
# ---
# raises: AttributeError
class A:
    def f(self): pass
    def g(self): pass
    f.tag = 1
for m in [A().f, A().f, A().g]:
    print(m.tag)
# ---
# raises: AttributeError
class A:
    def f(self): pass
    def g(self): pass
    f.call = lambda: 1
for m in [A().f, A().f, A().g]:
    print(m.call())
# ---
for m in [[].append, "".join, [].append, {}.get, len]:
    print(m.__name__, m.__qualname__)
# ---
# Class methods show the names of their functions.
@classmethod
def f(x): "doc of f"
@classmethod
def g(x): "doc of g"
@staticmethod
def h(): "doc of h"
for m in [f, g, f, h, g, h]:
    print(m.__name__, m.__doc__, m.__func__.__name__)
# ---
class CM(classmethod):
    def names(self): return self.extra
a = CM(len); a.extra = 1
b = CM(print); b.extra = 2
for m in [a, b, a, b]:
    print(m.names(), m.extra, m.__name__)
# ---
# A static method shows the docstring of its function, whatever the class has. All of these have
# the same shape, with and without a function.
class SM(staticmethod):
    def __doc__(self): return "from SM"
    def other(self): return "other"
def g(): pass
g.__doc__ = lambda: "from g"
g.other = lambda: "g.other"
def call(x): return x.__doc__(), x.other()
empty = SM.__new__(SM)
for x in [empty, SM(g), empty, SM(g), empty]: print(call(x))
# ---
# raises: TypeError
class SM2(staticmethod):
    def __doc__(self): return "from SM2"
def h(): "hello"
def call_doc(x): return x.__doc__()
print(call_doc(SM2.__new__(SM2)), call_doc(SM2.__new__(SM2)))
call_doc(SM2(h))
# ---
# Objects of several classes at an instruction that remembers nothing for the first ones.
class A:
    k = 1
    @property
    def p(self): return "A"
class B:
    k = 2
    def __init__(self): self.p = "B"
class C:
    def __init__(self): self.k = 3; self.p = "C"
def read(x): return x.k, x.p
def write(x, value): x.k = value
for x in [A(), B(), A(), B()] * 12 + [C()] * 20 + [A(), B()] * 3: write(x, read(x)); print(read(x))
# ---
# Reading a plain value of the class many times, while everything around it changes.
class Base:
    a = "base"
    b = 1
class C(Base):
    LIMIT = 3
    def limit(self): return self.LIMIT
    def a_(self): return self.a
x, y = C(), C()
def both(): return x.limit(), y.limit(), x.a_(), y.a_()
print(both(), both())
C.LIMIT = 4
print(both())
C.LIMIT += 1
Base.a = [1]
print(both())
x.LIMIT = "own"
y.a = "own"
print(both(), both())
del x.LIMIT, y.a
print(both(), both())
C.a = "sub"
print(both(), both())
del C.a
print(both())
C.LIMIT = lambda self: 1
print(type(x.limit()).__name__, x.limit()(), type(y.limit()).__name__)
C.LIMIT = property(lambda self: "property")
print(both())
C.LIMIT = 6
print(both())
C.LIMIT = staticmethod(len)
print(x.limit() is len, x.limit() is len)
C.LIMIT = classmethod(lambda cls: cls.__name__)
print(x.limit()(), y.limit()())
C.LIMIT = None
print(both(), both())
C.LIMIT = Base
print(x.limit() is Base, y.limit() is Base)
# ---
# The class of a value becomes a descriptor, and stops being one.
class Value: pass
class C: v = Value()
def value(x): return x.v
def read(x): return type(value(x)).__name__
x = C()
print(read(x), read(x))
Value.__get__ = lambda self, object, owner: owner
print(read(x), read(x))
del Value.__get__
print(read(x), read(x))
Value.__set__ = lambda self, object, value: None
print(read(x), read(x))
x.v = 5
print(read(x), read(x))
del Value.__set__
x.v = 6
print(read(x), read(x))
# ---
# Names go and come back, so the values are at other places.
class B:
    n0 = 0; n1 = 1; n2 = 2; n3 = 3; n4 = 4; n5 = 5; n6 = 6; n7 = 7; n8 = 8; n9 = 9
x = B()
def last(x): return x.n9
def five(x): return x.n5
print(last(x), five(x), last(x), five(x))
del B.n0, B.n1, B.n2, B.n3, B.n4
print(last(x), five(x), last(x), five(x))
B.n0 = "back"; B.n10 = "new"
print(last(x), five(x), last(x), five(x))
del B.n9
B.n1 = "x"
B.n9 = "again"
print(last(x), five(x), last(x), five(x))
del B.n5
# ---
# raises: AttributeError
class B:
    n4 = 4; n5 = 5; n6 = 6
x = B()
def five(x): return x.n5
print(five(x), five(x))
del B.n5
five(x)
# ---
# One instruction and objects of several classes.
class A: k = "A"
class B(A): pass
class C(A): k = "C"
class D(A):
    def __init__(self): self.k = "own"
class E(A):
    def __getattr__(self, name): return "missing"
class F(A):
    def __getattribute__(self, name): return "always"
class G: __slots__ = "k",
class H(G): k = "H"
class I(list): k = "I"
class J:
    @property
    def k(self): return "J"
class K:
    def __getattr__(self, name): return "none"
g = G(); g.k = "slot"
h = H()
objects = [A(), B(), C(), D(), E(), F(), g, h, I(), J(), K(), A, C]
print([x.k for x in objects])
for _ in range(3): print([x.k for x in objects + [y for x in objects for y in [x, x]]])
A.k = "changed"
H.k = 1
del C.k
print([x.k for x in objects])
# ---
# Attributes that a class method takes from its function, and those of other objects.
def f(): "doc of f"
class CM(classmethod): __doc__ = "class"; other = 1
class SM(staticmethod): __doc__ = "class"; __module__ = "mine"; other = 2
def doc(x): return x.__doc__
def other(x): return x.other
def module(x): return x.__module__
for x in [CM(f), SM(f), CM(f), SM(f), CM.__new__(CM), SM.__new__(SM), CM(f)]: print(doc(x), other(x), doc(x), other(x))
print(module(SM(f)), module(SM.__new__(SM)))
class M:
    "doc of M"
    def m(self): "doc of m"
    def n(self): pass
x = M()
print([doc(y) for y in [x, x.m, x.m, x.n, x, x.n, M, M.m, f, x.m]])
print([y.__hash__ is None for y in [[], {}, [], {}, set(), []]])
# ---
# A value that only the class keeps alive.
class C: v = "x" * 9
x = C()
def read(): return x.v
for i in range(300):
    C.v = [str(i) * 9 for i in range(20)]
    last = read()[19]
    [str(i) * 5 for i in range(20)]
print(last, read()[3], len(read()))
# ---
# All kinds of values in a class, with a plain one in between.
class P:
    def __init__(self, value): self.value = value
class B: b = "base"
class C(B, list): pass
def read(x): return x.v
def show(y):
    t = type(y).__name__
    return t if t != "str" else y
x = C([1])
def f(self): return 1
s = super(C, x)
values = [list.append, list.__dict__["append"], dict.fromkeys,
    len, print, x.append, [].__len__, f, C(), C, int, None, 1.5, s, super(C), property(f), staticmethod(f), staticmethod(len),
    classmethod(f), classmethod(C), range(3), iter([1]), x.sort, "text", f.__get__(5), f.__get__, NotImplemented, ..., {}.keys(), slice(1), type, object()]
for value in values:
    C.v = value
    first = show(read(x)); second = show(read(x)); C.v = 1; third = read(x); C.v = value; fourth = show(read(x)); fifth = show(read(x))
    print(show(value), first, second, third, fourth, fifth, read(x) is value)
# ---
# Read functions through the class, including after a change in the base.
class Base:
    def f(self):
        return 1


class Child(Base):
    pass


def read(cls):
    return cls.f


for i in range(3):
    print(read(Child) is Base.__dict__["f"], read(Child)(Child()))
Base.f = lambda self: 2
print(read(Child)(Child()))
Base.f = list.append
items = []
for i in range(3):
    read(Child)(items, i)
print(items, read(Child) is list.append)
Base.f = classmethod(lambda cls: cls.__name__)
print(read(Child)())
Child.f = 42
print(read(Child))
