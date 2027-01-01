# The first matching member wins, even before an invalid member.
print(list[int], (int | list[str]).__args__, isinstance(1, int | list[str]))
print(issubclass(bool, int | list[str]), isinstance(1, (str, int | list[str])))
print(issubclass(str, (int | str, list[str])), issubclass(type(None), str | None))
# ---
# raises: TypeError
isinstance(1, list[str] | int)
# ---
# raises: TypeError
issubclass(bool, list[str] | int)
# ---
# raises: TypeError
isinstance(1, str | list[int] | int)
# ---
# raises: TypeError
issubclass(int, str | list[int] | int)
# ---
# Only the metaclass checks up to and including the match run.
class Meta(type):
    def __instancecheck__(cls, obj):
        print("instance", cls.__name__, obj)
        return cls is B
    def __subclasscheck__(cls, sub):
        print("subclass", cls.__name__, sub)
        return cls is B

class A(metaclass=Meta): pass
class B(metaclass=Meta): pass
class C(metaclass=Meta): pass

kinds = A | B | C | list[int]
print(kinds, isinstance(1, kinds), issubclass(int, kinds))
print(isinstance(A(), kinds), issubclass(A, A | B))
# ---
# Nested unions keep the first occurrence of each member.
class Outer:
    class Inner: pass

part = None | int | Outer.Inner
other = str | type(None) | int | float
both = (str | part) | other
print(part, other, both, both.__args__, both.__args__ is both.__args__)
print((int | int) is int, (None | type(None)) is type(None))
print(type(both), type(both).__name__, both.__module__, both.__parameters__)
print(isinstance(Outer.Inner(), both), issubclass(Outer.Inner, both))
# ---
# Union equality and hashes ignore order. Generic aliases keep argument order.
a = tuple[int, str]
b = tuple[str, int]
c = tuple[int, str]
print(a != b, a == c, hash(a) == hash(c), hash(a) == hash(tuple) ^ hash(a.__args__))
print({a: 42}[c], (a | c) is a, (a | b | c).__args__)
first = int | a | None
second = None | c | int
print(first, second, first == second, first != second, first != a)
print(hash(first) == hash(second), hash(first) == hash(frozenset(first.__args__)))
print({first: 7}[second], len({first, second, str | int}))
# ---
# Distinct classes stay distinct even if their metaclass makes them equal.
class Meta(type):
    def __eq__(cls, other):
        print("equal")
        return True

class A(metaclass=Meta): pass
class B(metaclass=Meta): pass
print((A | B | A).__args__, A | int)
# ---
# Unhashable arguments are allowed until a hash is needed.
# raises: TypeError
alias = list[[1]]
print(alias, alias == list[[1]], (alias | list[[1]]) is alias)
hash(alias | int)
# ---
# Reflected methods get a chance when the first operand declines.
class Meta(type):
    def __ror__(cls, left):
        print("reflected", cls.__name__, left)
        return super().__ror__(left)

class C(metaclass=Meta): pass
print(int | C, None | C, C | int)
print(type.__or__(C, None), type.__ror__(C, str), type.__or__(C, 1))
print(list[int] | C, C | list[int], (int | str) | C)
# ---
class Other:
    def __ror__(self, value):
        return "other", value
    def __or__(self, value):
        return NotImplemented

print(int | Other(), list[str] | Other(), (int | str) | Other())
# ---
# Built-in subscriptions and argument tuples.
for origin in (list, tuple, dict, set, frozenset, enumerate, type, type(int.__dict__)):
    alias = origin[str, int]
    print(alias, alias.__origin__ is origin, alias.__args__, alias.__class__)
    print(alias.__name__, alias.__module__, type(alias).__module__)
print(list.__class_getitem__(int), dict.__class_getitem__((str, int)))
print(tuple[()], tuple[int, ...], list[None], list[type(None)], list["Node"])
# ---
# Aliases retain their arguments even after their creation frame ends.
def build():
    class Local: pass
    return dict[str, list[Local | None]] | tuple[Local, ...]
kinds = build()
print(kinds, kinds.__args__, kinds.__args__[0].__args__[1].__args__)
print(kinds.__args__[1].__args__[0] is kinds.__args__[0].__args__[1].__args__[0].__args__[0])
# ---
# Calls use the origin, including its metaclass, and pass through keywords.
class Meta(type):
    def __call__(cls, *args, **kwargs):
        print("call", cls.__name__, args, kwargs)
        return super().__call__(*args, **kwargs)

class Map(dict, metaclass=Meta): pass
kind = Map[str, int]
result = kind([("x", 1)], y=2)
print(result, type(result), result.__orig_class__ is kind, kind.__origin__ is Map)
print(list[int]("abc"), dict[str, int](a=1), tuple[float]([1, 2]))
print(type[int](1), list(enumerate[str]("abc", start=2)))
# ---
# The metaclass sees the resolved bases and the original aliases.
class Meta(type):
    def __new__(cls, name, bases, namespace):
        print(bases, namespace["__orig_bases__"])
        return super().__new__(cls, name, bases, namespace)

class Tag: pass
base = list[dict[str, int]]
class Rows(base, Tag, metaclass=Meta): pass
print(Rows.__bases__, Rows.__orig_bases__[0] is base, issubclass(Rows, list))
print(base.__mro_entries__((base, Tag)), Rows([{}]), Rows[int])
# ---
# A metaclass subscription takes priority over a class method.
class Meta(type):
    def __getitem__(cls, key):
        return "meta", cls.__name__, key

class Base(list):
    def __class_getitem__(cls, key):
        print("class", cls.__name__, key)
        return super().__class_getitem__(key)

class Child(Base, metaclass=Meta): pass
print(Child[int], Base[str], Child.__class_getitem__(float))
# ---
# raises: TypeError
class Disabled(list):
    __class_getitem__ = None
Disabled[int]
# ---
# raises: TypeError
list[int][str]
# ---
# raises: TypeError
(int | str)[float]
# ---
# Calls in annotations run at definition time, after defaults and class assignments.
def mark(label, value):
    print(label)
    return value

class Node:
    kind = str
    names: list[mark("class", kind)] = mark("initial", [])
    def add(self, x: mark("arg", kind) | None = mark("default", None)) -> dict[kind, mark("result", int)]:
        local: list[mark("local", int)] = []
        return local

print(Node.__annotations__, Node.add.__annotations__, Node().add())
# ---
# Alias metadata is separate from the attributes forwarded to the origin.
alias = dict[str, int]
print(alias.fromkeys(["a", "b"], 0), alias.__bases__, alias.__class__ is type(alias))
print(issubclass(alias, dict), issubclass(alias, object))
print(type(alias)(list, int), type(alias).__or__(alias, str), list[int].__or__(str))
# ---
# A subclass can reject the attribute that stores the alias.
class ReadOnly(list):
    def __setattr__(self, key, value):
        print(key, value)
        int(None)
print(ReadOnly[str]("abc"))
# ---
# Other errors while assigning the alias propagate.
# raises: ZeroDivisionError
class Broken(list):
    def __setattr__(self, key, value):
        1 / 0
Broken[int]()
# ---
# Display reads the class name through the metaclass.
class Meta(type):
    def __getattribute__(cls, name):
        print(name)
        return super().__getattribute__(name)
class Box(metaclass=Meta):
    __origin__ = None
print(list[Box], Box | None)
# ---
# raises: TypeError
(int | str) | 3
# ---
# raises: TypeError
list[int] | 3
# ---
# raises: TypeError
(int | str)()
# ---
# raises: TypeError
type(int | str)()
# ---
# raises: TypeError
type(list[int])[str]
# ---
# An explicit method lookup on the alias finds dict's operator.
# raises: TypeError
dict[str, int].__or__(str)
# ---
# waits for: unpacking a generic alias
print(tuple[*tuple[int, str]])
# ---
# An exception tuple and a union have different matching rules.
kind = ValueError | TypeError
try:
    try:
        raise ValueError(42)
    except kind:
        print("unexpected union match")
except TypeError as error:
    print(isinstance(error, kind), error.__context__.args)
try:
    raise ValueError(17)
except kind.__args__ as caught:
    print(isinstance(caught, kind), caught.args)
# ---
# A failing type check in a handler keeps the original exception.
try:
    raise KeyError("previous")
except KeyError as previous:
    print(isinstance(1, int | list[str]))
    try:
        isinstance(1, list[str] | int)
    except TypeError as error:
        print(error.__context__ is previous)
    try:
        raise
    except KeyError as same:
        print(same is previous)
# ---
# A failed annotation leaves the old function in place and runs cleanup.
events = []
def mark():
    events.append("type")
    raise LookupError("bad hint")
def original():
    return "old"
try:
    def original(arg: list[mark()]) -> int | None:
        return arg
except LookupError as error:
    events.append(error.args[0])
finally:
    events.append(original())
print(events)
# ---
# Check a custom exception after a Python callback through a built-in.
class ParseError(ValueError):
    pass
def parse(x: str | None) -> list[int]:
    try:
        return [int(x)]
    except ValueError as error:
        raise ParseError(x) from error
try:
    list(map(parse, ["1", "oops"]))
except ParseError as error:
    print(error.args, error.__cause__ is error.__context__, error.__suppress_context__)
    print(isinstance(error.__cause__, ValueError | TypeError))
    print(parse.__annotations__["return"].__origin__ is list)
