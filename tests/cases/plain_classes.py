# The doc string of a class, and a class without one.
class A:
    "text"
    print(__doc__)
class B: f"no"
class C: b"no"
class D:
    x = 1
    "no"
print(A.__doc__, B.__doc__, C.__doc__, D.__doc__)
# ---
# Qualified names.
class A:
    class B:
        def f(self):
            def g(): pass
            class C:
                def h(self): pass
            global k, D
            def k(): return lambda: 1
            class D: pass
            return [g, C, C.h, lambda: 1, k, k(), D]
print(A.B.__qualname__, A.B.f.__qualname__)
for x in A.B().f(): print(x.__qualname__)
# ---
# Names of a class body.
class C:
    print(__module__, __qualname__)
    __qualname__ = "Other"
print(C, C.__name__, C.__module__)
# ---
# Order in a class statement: decorators, bases, keywords, body.
# waits for: a metaclass
def show(name, result):
    print(name)
    return result
class Meta(type):
    def __new__(cls, name, bases, namespace, **keywords):
        print("new", name, keywords)
        return type.__new__(cls, name, bases, namespace)
class Base: pass
@show("decorator 1", lambda c: print("call 1", c.__name__) or c)
@show("decorator 2", lambda c: print("call 2", c.__name__) or c)
class C(show("base", Base), metaclass=show("metaclass", Meta), x=show("x", 1)):
    print("body")
# ---
# Bases come before keywords, also if they are written later.
# waits for: keywords in a class statement
def show(name, result):
    print(name)
    return result
class A:
    def __init_subclass__(cls, **keywords): print(keywords)
class C(x=show("x", 1), *show("bases", [A]), **show("more", {"y": 2}), z=show("z", 3)): pass
print(C.__bases__ == (A,))
# ---
# Bases with several stars.
class A: pass
class B: pass
class D: pass
class C(A, *[B], D, *()): pass
print([c.__name__ for c in C.__mro__])
# ---
# A repeated keyword in a class statement.
# raises: TypeError
class C(x=1, **{"x": 2}): pass
# ---
# A keyword mapping that is not one.
# raises: TypeError
class C(**5): pass
# ---
# Bases that are not iterable.
# raises: TypeError
class C(*5): pass
# ---
# A class body reads its own names first, then the variables around it.
x = "global"
def f(x):
    class C:
        print(x)
        x = "class"
        print(x)
        del x
        print(x)
f("function")
# ---
# If the class assigns a name, it skips the functions around it.
x = "global"
def f():
    x = "function"
    class C:
        print(x)
        x = "class"
        def g(self): return x
    return C().g()
print(f())
# ---
# nonlocal in a class body.
# waits for: the built-in name 'hasattr'
def f():
    x = 1
    class C:
        nonlocal x
        x = 2
    return x, hasattr(C, "x")
print(f())
# ---
# Methods do not see the names of the class.
# raises: NameError
class C:
    y = 1
    def f(self): return y
C().f()
# ---
# __class__ through several levels.
class A:
    class B:
        def f(self):
            def g():
                return [lambda: __class__ for x in "a"]
            class C:
                def h(self): return __class__
            return g()[0](), C().h()
print(A.B().f())
# ---
# __class__ in a class body is not the class.
# raises: NameError
# waits for: the built-in name 'vars'
class A:
    def f(self): return __class__
    print("__classcell__" in vars())
    __class__
# ---
# super() in a method, in a lambda and in a comprehension.
# waits for: creating a 'super' object
class A:
    def f(self): return "A.f"
class B(A):
    def f(self): return super().f() + " B.f"
    g = lambda self: super().f()
    def h(self): return (lambda s: super().f())(self)
    def i(self): return [super(B, self).f() for x in "ab"]
b = B()
print(b.f(), b.g(), b.h(), b.i())
# ---
# A class without a name for its cell in the namespace.
# waits for: the attribute '__dict__' of 'type'
class A:
    def f(self): return __class__
print("__classcell__" in A.__dict__, A().f() is A)
# ---
# The variable of a class is mangled, but not its name.
class A:
    class __B: pass
    print(__B.__name__, __B.__qualname__)
print(A._A__B)
# ---
# Annotations in a class body.
class C:
    print(__annotations__)
    x: int = 1
    y: "text"
    def f(self): pass
print(C.__annotations__)
# ---
# Keywords in a class statement are not mangled.
# waits for: keywords in a class statement
class A:
    def __init_subclass__(cls, **keywords): print(keywords)
class B:
    class C(A, __x=1): pass
# ---
# A method changes the object.
class Counter:
    start = 10

    def __init__(self, step=1):
        self.value = self.start
        self.step = step

    def add(self):
        self.value += self.step
        return self


c = Counter(step=5)
print(c.add().add().value, Counter.start, c.start)
Counter.start = 0
print(c.start, Counter().value)
# ---
# A subclass finds the methods of its bases.
# waits for: calculating with a 'tuple'
class A:
    def __init__(self, x):
        self.x = x

    def show(self):
        return "A", self.x

    def call(self):
        return self.show()


class B(A):
    def show(self):
        return ("B",) + A.show(self)


class C(B): pass


print(A(1).call(), B(2).call(), C(3).call())
print(B.__mro__, C.__bases__, C.__name__)
# ---
# The order of the bases with a diamond.
class A:
    def f(self): return "A"
class B(A): pass
class C(A):
    def f(self): return "C"
class D(B, C): pass
print(D().f(), D.__mro__)
# ---
# Bases without a common order.
# raises: TypeError
class A: pass
class B(A): pass
class C(A, B): pass
# ---
# Three bases without a common order.
# raises: TypeError
class X: pass
class Y: pass
class A(X, Y): pass
class B(Y, X): pass
class C(A, B): pass
# ---
# The same base twice.
# raises: TypeError
class A: pass
class B(A, A): pass
# ---
# A base that is a type from Rust and one from the program.
class A: pass
class B(A, dict): pass
b = B()
b[1] = 2
b.name = "x"
print(b, b.name, len(b))
# ---
# Two built-in bases with different contents.
# raises: TypeError
class A(int, str): pass
# ---
# A type that cannot be a base.
# raises: TypeError
class A(bool): pass
# ---
# A function cannot be a base.
# raises: TypeError
def f(): pass
class A(type(f)): pass
# ---
# A class with __eq__ loses its hash.
# raises: TypeError
class A:
    def __eq__(self, other): return True
print(A.__hash__, A() == 1, A() != 1)
hash(A())
# ---
# A class with both keeps its hash.
class A:
    def __eq__(self, other): return True
    def __hash__(self): return 5
class B(A): pass
class C(A):
    def __eq__(self, other): return False
print(hash(A()), hash(B()), {A(): 1}[A()], C.__hash__)
# ---
# __init__ must return None.
# raises: TypeError
class A:
    def __init__(self): return 1
A()
# ---
# __init__ can change its first parameter.
class A:
    def __init__(self, x):
        self.x = x
        self = 1
print(A(5).x)
# ---
# __init__ can be a function that captures variables.
def make(value):
    class A:
        def __init__(self):
            self.value = value
            value_of = lambda: self
            self.own = value_of
    return A


a = make(3)()
print(a.value, a.own() is a)
# ---
# __init__ with keywords and stars.
class A:
    def __init__(self, a, *rest, b=1, **others):
        self.all = a, rest, b, others


print(A(1).all, A(1, 2, b=3, c=4).all, A(*[5, 6], **{"d": 7}).all)
# ---
# A missing argument for __init__.
# raises: TypeError
class A:
    def __init__(self, a): pass
A()
# ---
# Arguments for a class without __init__.
# raises: TypeError
class A: pass
A(1)
# ---
# Keywords for a class without __init__.
# raises: TypeError
class A: pass
A(x=1)
# ---
# __new__ decides which object there is.
class A:
    def __new__(cls, value):
        print("new", cls, value)
        return object.__new__(cls)

    def __init__(self, value):
        print("init", value)


print(type(A(1)) is A)
# ---
# __init__ does not run for an object of another class.
class A:
    def __new__(cls): return 5
    def __init__(self): print("never")
print(A())
# ---
# The class of the new object decides which __init__ runs.
class Shape:
    def __new__(cls, *rest):
        return object.__new__(Circle)

    def __init__(self, *rest):
        print("shape", rest)


class Circle(Shape):
    def __init__(self, *rest):
        print("circle", rest)


print(type(Shape(1, 2)) is Circle)
# ---
# An object can hide a method, but not a special one.
class A:
    def f(self): return "class"
    def __len__(self): return 1
a = A()
a.f = lambda: "object"
a.__len__ = lambda: 2
print(a.f(), len(a), a.__len__())
# ---
# A missing attribute of an object.
# raises: AttributeError
class A: pass
A().x
# ---
# A missing attribute of a class.
# raises: AttributeError
class A: pass
A.x
# ---
# Deleting an attribute that only the class has.
# raises: AttributeError
class A:
    x = 1
del A().x
# ---
# Deleting attributes.
# raises: AttributeError
class A:
    x = 1
a = A()
a.x = 2
print(a.x)
del a.x
print(a.x)
del A.x
a.x
# ---
# An integer has no attributes of its own.
# raises: AttributeError
x = 5
x.y = 1
# ---
# A missing method.
# raises: AttributeError
class A: pass
A().f(1)
# ---
# __getattr__ answers for missing attributes only.
# waits for: calculating with a 'str'
class A:
    x = 1
    def __getattr__(self, name): return name + "?"
a = A()
a.y = 2
print(a.x, a.y, a.z, a.method)
# ---
# __getattr__ can also give a method to call.
class A:
    def __getattr__(self, name):
        return lambda *rest: (name, rest)
print(A().push(1, 2), A().pop())
# ---
# A method object remembers its object.
class A:
    def __init__(self, x): self.x = x
    def get(self, y=0): return self.x, y
f = A(1).get
print(f(), f(2), f(y=3), f.__self__.x, f.__func__ is A.get, f.__name__)
print(A.get(A(4)), f == f.__self__.get, f != A(1).get)
# ---
# A function that comes later becomes a method too.
class A: pass
a = A()
A.f = lambda self, x: (self is a, x)
print(a.f(5))
a.f = lambda x: x
print(a.f(6))
# ---
# A class changes while its method runs.
class A:
    def f(self):
        A.f = lambda self: "second"
        A.g = lambda self: "new"
        return "first", self.f(), self.g()


print(A().f(), A().f())
# ---
# A method deletes itself from its class.
# raises: AttributeError
class A:
    def f(self):
        del A.f
        return "still here"


a = A()
print(a.f())
a.f()
# ---
# __get__ of a class attribute.
class D:
    def __get__(self, object, owner):
        return object is None, owner.__name__


class A:
    d = D()


a = A()
print(a.d, A.d)
a.d = 5
print(a.d, A.d)
# ---
# __get__ itself is not bound again.
class D:
    def __call__(self, *rest): return len(rest)
D.__get__ = D()
class A:
    d = D()
print(A().d, A.d)
# ---
# __set__ and __delete__ win over the object.
class D:
    def __get__(self, object, owner): return "from D"
    def __set__(self, object, value): print("set", value)
    def __delete__(self, object): print("delete")


class A:
    d = D()


a = A()
a.d = 1
del a.d
print(a.d)
# ---
# Every operator with a method on the left.
class N:
    def __add__(self, o): return "add", o
    def __sub__(self, o): return "sub", o
    def __mul__(self, o): return "mul", o
    def __truediv__(self, o): return "truediv", o
    def __floordiv__(self, o): return "floordiv", o
    def __mod__(self, o): return "mod", o
    def __pow__(self, o): return "pow", o
    def __lshift__(self, o): return "lshift", o
    def __rshift__(self, o): return "rshift", o
    def __and__(self, o): return "and", o
    def __or__(self, o): return "or", o
    def __xor__(self, o): return "xor", o
    def __matmul__(self, o): return "matmul", o
    def __neg__(self): return "neg"
    def __pos__(self): return "pos"
    def __invert__(self): return "invert"


n = N()
print(n + 1, n - 1, n * 1, n / 1, n // 1, n % 1, n ** 1)
print(n << 1, n >> 1, n & 1, n | 1, n ^ 1, n @ 1, -n, +n, ~n)
# ---
# Every operator with a method on the right.
class N:
    def __radd__(self, o): return "radd", o
    def __rsub__(self, o): return "rsub", o
    def __rmul__(self, o): return "rmul", o
    def __rtruediv__(self, o): return "rtruediv", o
    def __rfloordiv__(self, o): return "rfloordiv", o
    def __rmod__(self, o): return "rmod", o
    def __rpow__(self, o): return "rpow", o
    def __rlshift__(self, o): return "rlshift", o
    def __rrshift__(self, o): return "rrshift", o
    def __rand__(self, o): return "rand", o
    def __ror__(self, o): return "ror", o
    def __rxor__(self, o): return "rxor", o
    def __rmatmul__(self, o): return "rmatmul", o


n = N()
print(1 + n, 1 - n, 1 * n, 1 / n, 1 // n, 1 % n, 1 ** n)
print(1 << n, 1 >> n, 1 & n, 1 | n, 1 ^ n, 1 @ n)
# ---
# Every comparison, also from the other side.
class N:
    def __eq__(self, o): return "eq"
    def __ne__(self, o): return "ne"
    def __lt__(self, o): return "lt"
    def __le__(self, o): return "le"
    def __gt__(self, o): return "gt"
    def __ge__(self, o): return "ge"


n = N()
print(n == 1, n != 1, n < 1, n <= 1, n > 1, n >= 1)
print(1 == n, 1 != n, 1 < n, 1 <= n, 1 > n, 1 >= n)
# ---
# Two names share an object with __iadd__.
# waits for: changing a 'list' with an operator
class Total:
    def __init__(self): self.items = []
    def __iadd__(self, value):
        self.items.append(value)
        return self


a = b = Total()
a += 1
b += 2
print(a is b, a.items)
c = d = [1]
c += [2]
print(c is d, d)
e = f = (1,)
e += (2,)
print(e is f, f)
# ---
# Every operator in place.
class N:
    def __isub__(self, o): return "isub"
    def __imul__(self, o): return "imul"
    def __itruediv__(self, o): return "itruediv"
    def __ifloordiv__(self, o): return "ifloordiv"
    def __imod__(self, o): return "imod"
    def __ipow__(self, o): return "ipow"
    def __ilshift__(self, o): return "ilshift"
    def __irshift__(self, o): return "irshift"
    def __iand__(self, o): return "iand"
    def __ior__(self, o): return "ior"
    def __ixor__(self, o): return "ixor"
    def __imatmul__(self, o): return "imatmul"


a = b = c = d = e = f = g = h = i = j = k = l = N()
a -= 1; b *= 1; c /= 1; d //= 1; e %= 1; f **= 1
g <<= 1; h >>= 1; i &= 1; j |= 1; k ^= 1; l @= 1
print(a, b, c, d, e, f, g, h, i, j, k, l)
# ---
# An object as a container.
# raises: KeyError
class Box:
    def __init__(self): self.items = {}
    def __getitem__(self, key): return self.items[key]
    def __setitem__(self, key, value): self.items[key] = value
    def __delitem__(self, key): del self.items[key]
    def __contains__(self, key): return key in self.items
    def __len__(self): return len(self.items)
    def __iter__(self): return iter(self.items)


b = Box()
b["x"] = 1
b[1, 2] = 3
b["x"] += 5
print(b["x"], b[1, 2], len(b), "x" in b, "y" in b, list(b))
del b["x"]
print(len(b), "x" not in b)
b["x"]
# ---
# The truth of an object.
class A:
    def __bool__(self): return False
class B:
    def __len__(self): return 0
class C: pass
print(not A(), not B(), not C(), "yes" if B() else "no", A() or "or")
# ---
# __bool__ must return a bool.
# raises: TypeError
class A:
    def __bool__(self): return 1
if A(): pass
# ---
# The text of an object.
class A:
    def __repr__(self): return "<A>"
class B(A):
    def __str__(self): return "text"
print(A(), [A()], B(), [B()], str(B()), repr(B()))
# ---
# __repr__ must return a string.
# raises: TypeError
class A:
    def __repr__(self): return 1
print(A())
# ---
# An object as an index.
class A:
    def __index__(self): return 1
print([10, 20][A()], (1, 2)[A()], "ab"[A()], list(range(A())))
# ---
# A class body can fail in the middle.
# raises: NameError
class A:
    print("start")
    x = missing
# ---
# A class body has its own names.
x = "global"
class A:
    print(x)
    x = "class"
    print(x)
    del x
    print(x)
print(x)
# ---
# A name that a class body cannot delete.
# raises: NameError
class A:
    del x
# ---
# A class in a class.
class A:
    class B:
        def f(self): return A.B.x
        x = 1
print(A.B().f(), A.B.__name__, A.B.__qualname__, A.B)
# ---
# A class in a loop is a new one each time.
classes = []
for i in range(3):
    class A:
        number = i
        def get(self): return self.number
    classes.append(A)
print([c().get() for c in classes], classes[0] is classes[1])
# ---
# isinstance is what the bases say.
# waits for: changing a 'list' with an operator
class A(list): pass
a = A()
a.append(1)
a.extra = 5
a += [2]
print(a, a.extra, type(a) is A, a == [1, 2], len(a))
# ---
# A comparison of objects without methods.
# raises: TypeError
class A: pass
a = A()
print(a == a, a == A(), a != a, a is a, a in [A(), a])
a < a
# ---
# A class is an object.
# raises: AttributeError
class A: pass
A.x = [A]
print(A.x[0] is A, type(A) is type, A == A, {A: 1}[A])
del A.y
# ---
# Endless recursion through __call__.
# raises: RecursionError
class A:
    def __call__(self): return self()
A()()
# ---
# Endless recursion through an object that calls itself.
# type only
# raises: RecursionError
class A: pass
A.__call__ = A()
A()()
# ---
# Endless recursion through __eq__.
# raises: RecursionError
class A:
    def __eq__(self, other): return self == other
A() == A()
# ---
# Endless recursion through __getattr__.
# raises: RecursionError
class A:
    def __getattr__(self, name): return self.missing
A().x
# ---
# Endless recursion through the creation of classes.
# raises: RecursionError
def f():
    class A:
        f()
f()
# ---
# Endless recursion through __init__.
# raises: RecursionError
class A:
    def __init__(self): A()
A()
# ---
# Endless recursion through a constructor of lists.
# raises: RecursionError
class A:
    def __iter__(self): return iter([*self])
[*A()]
# ---
# Endless recursion through __repr__.
# raises: RecursionError
class A:
    def __repr__(self): return f"{self!r}"
print(A())
# ---
# Endless recursion through __new__.
# raises: RecursionError
class A:
    def __new__(cls): return A()
A()
# ---
# Endless recursion through __get__.
# raises: RecursionError
class D:
    def __get__(self, object, owner): return object.d
class A:
    d = D()
A().d
# ---
# Endless recursion through __hash__.
# raises: RecursionError
class A:
    def __hash__(self): return hash(self)
{A()}
# ---
# Endless recursion through __bool__.
# raises: RecursionError
class A:
    def __bool__(self): return not self
not A()
# ---
# Endless recursion through a call with stars.
# raises: RecursionError
def f(*rest, **others): f(*rest, **others)
f(1, a=2)
# ---
# Deep, but not endless.
class A:
    def __init__(self, n):
        self.next = A(n - 1) if n else None
    def __len__(self): return 1 + len(self.next) if self.next else 1
    def __bool__(self): return True
print(len(A(50)))
# ---
# __init__ calls functions and creates other objects.
class Node:
    def __init__(self, value, depth):
        self.value = value
        self.children = [Node(value * 10 + i, depth - 1) for i in range(depth)]
        self.total = self.add(*[child.total for child in self.children], start=value)
        self = None

    def add(self, *values, start):
        for value in values:
            start += value
        return start


n = Node(1, 3)
print(n.total, n.children[2].total, n.children[2].children[1].value)
# ---
# __init__ of an object that is an argument for __init__.
class A:
    def __init__(self, *rest, **others):
        self.rest = rest
        self.others = others
        self.text = repr(self)

    def __repr__(self): return repr([self.rest, self.others])


print(A(A(1), A(x=A(2, y=3)), *[A(4)], **{"z": A()}))
# ---
# __init__ fails after it called others.
# raises: ZeroDivisionError
class A:
    def __init__(self, x):
        self.x = [A(x - 1)] if x else None
        self.y = 1 // (2 - x)
A(2)
# ---
# Two built-in methods that call each other.
# type only
# raises: RecursionError
class A: pass
A.__repr__ = object.__str__
repr(A())
# ---
# Endless recursion through iter().
# raises: RecursionError
class A:
    def __iter__(self): return iter(self)
iter(A())
# ---
# Endless recursion through next().
# raises: RecursionError
class A:
    def __next__(self): return next(self)
next(A())
# ---
# Endless recursion through __index__.
# raises: RecursionError
class A:
    def __index__(self): return range(self)[0]
range(A())
# ---
# A list that contains itself.
x = []
x.append(x)
print(x, x == x)
y = [x]
x == y
# ---
# Two lists that contain each other.
# type only
# raises: RecursionError
x = []
y = []
x.append(y); y.append(x)
x == y
# ---
# Endless recursion through len().
# raises: RecursionError
class A:
    def __len__(self): return len(self)
len(A())
# ---
# Endless recursion through __contains__.
# raises: RecursionError
class A:
    def __contains__(self, x): return x in self
1 in A()
# ---
# Endless recursion through an item.
# raises: RecursionError
class A:
    def __getitem__(self, x): return self[x]
A()[1]
# ---
# Endless recursion through an operator.
# raises: RecursionError
class A:
    def __add__(self, x): return self + x
A() + 1
# ---
# Endless recursion through __set__.
# raises: RecursionError
class A:
    def __set__(self, o, v): o.x = v
class B: x = A()
B().x = 1
# ---
# Endless recursion through __format__.
# raises: RecursionError
class A:
    def __format__(self, s): return f"{self}"
f"{A()}"
# ---
# len as its own __len__.
# raises: TypeError
f = len
class A:
    __len__ = len
len(A())
# ---
# A class as __len__.
# raises: TypeError
class A: pass
A.__len__ = A
len(A())
# ---
# The name of a class cannot be deleted.
# raises: TypeError
class C: pass
del C.__name__
# ---
# The qualified name of a class cannot be deleted.
# raises: TypeError
class C: pass
del C.__qualname__
# ---
# The bases of a class cannot be deleted.
# raises: TypeError
class C: pass
del C.__bases__
# ---
# The order of the bases cannot be changed.
# raises: AttributeError
class C: pass
C.__mro__ = ()
# ---
# The order of the bases cannot be deleted.
# raises: AttributeError
class C: pass
del C.__mro__
# ---
# A name of a built-in type cannot be deleted.
# raises: TypeError
del int.__name__
# ---
# The class of an object cannot be deleted.
# raises: TypeError
class C: pass
del C().__class__
# ---
# __init__ returns text.
# raises: TypeError
class C:
    def __init__(self): return "x"
C(*[])
# ---
# __init__ is a built-in method that returns something.
# raises: TypeError
class C(list): __init__ = list.__len__
C()
# ---
# The module and the docstring of a class cannot be deleted.
# raises: TypeError
class C: "text"
del C.__module__
# ---
# The docstring of a class cannot be deleted.
# raises: TypeError
class C: "text"
del C.__doc__
# ---
# The attributes of a number cannot be changed.
# raises: AttributeError
(5).real = 5
# ---
# A bool has the attributes of int.
# raises: AttributeError
True.numerator = 3
# ---
# The methods of a number cannot be changed.
# raises: AttributeError
(5).bit_length = 5
# ---
# The parts of a range cannot be changed.
# raises: AttributeError
range(3).start = 3
# ---
# The parts of a slice cannot be deleted.
# raises: AttributeError
del slice(3).stop
# ---
# The object of a built-in function cannot be changed.
# raises: AttributeError
len.__self__ = 5
# ---
# A number has no such attribute.
# raises: AttributeError
(5).nothing = 5
