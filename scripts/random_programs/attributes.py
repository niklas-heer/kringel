"""Changes of classes, bases, objects and descriptors between calls of the same instructions.

The same name can be an attribute of an object, a value of a class, a property, a method, another
descriptor and a slot. Each program reads, writes, deletes and calls it with the same few
functions, for objects of several classes. So a cache that keeps an old answer shows.
"""

NAMES = ["a", "b", "c", "d", "e", "f"]

START = '''
class Missing:
    def __repr__(self): return "missing"
MISSING = Missing()
class Value:
    def __init__(self, number): self.number = number
    def __repr__(self): return f"Value({self.number})"
class Base(Value): pass
class CallValue(Base):
    def __call__(self, *args): return "value called", len(args)
class Data:
    def __init__(self, number): self.number = number
    def __get__(self, object, owner): return "data", self.number, object is None
    def __set__(self, object, value): print("  data set", self.number, show(value))
    def __delete__(self, object): print("  data delete", self.number)
class NonData:
    def __init__(self, number): self.number = number
    def __get__(self, object, owner): return "non-data", self.number, object is None
def make(number):
    def f(*args): return "function", number, len(args)
    return f
def make_property(number):
    return property(lambda self: ("property", number),
                    lambda self, value: print("  property set", number, show(value)),
                    lambda self: print("  property delete", number))
def show(value):
    if type(value) is tuple: return tuple([show(item) for item in value])
    if type(value) is int or type(value).__name__ == "str": return value
    if isinstance(value, Value) or value is MISSING: return repr(value)
    return type(value).__name__
def find(cls, name):
    for base in cls.__mro__:
        if name in base.__dict__: return base.__dict__[name]
    return MISSING
def has_special(value, name): return find(type(value), name) is not MISSING
class Meta(type): pass
def own_getattribute(self, name):
    if name == "__dict__" or name == "__class__": return object.__getattribute__(self, name)
    return "own", name
def own_setattr(self, name, value): print("  own setattr", name, show(value))
def find_missing(self, name): return MISSING
def can_read(x, name):
    if isinstance(x, type):
        return find(x, name) is not MISSING or find(type(x), name) is not MISSING
    if find(type(x), "__getattr__") is not MISSING: return True
    if find(type(x), "__getattribute__") is own_getattribute: return True
    return name in x.__dict__ or find(type(x), name) is not MISSING
'''

PER_NAME = '''
def read_@(x): return x.@
def write_@(x, value): x.@ = value
def call_@(x, *args): return x.@(*args)
def call_plain_@(x):
    first = x.@()
    second = x.@(1)
    third = x.@
    return second, first, show(third)
def delete_@(x): del x.@
def drop_@(x):
    found = find(type(x), "@")
    if type(found).__name__ == "member_descriptor":
        if x.@ is not MISSING: delete_@(x)
    elif has_special(found, "__delete__"): delete_@(x)
    elif has_special(found, "__set__"): pass
    elif "@" in x.__dict__: delete_@(x)
def check_@(x):
    if not can_read(x, "@"): return "nothing"
    first = read_@(x)
    second = read_@(x)
    called = "not callable"
    if callable(first) and type(first) is not type:
        called = call_plain_@(x) if type(first) is not Missing else called
    return show(first), show(second), called
def twice_@(x, one, two):
    x.@ = one
    if can_read(x, "@"): y = x.@
    else: y = "nothing"
    x.@ = two
    if can_read(x, "@"): z = x.@
    else: z = "nothing"
    return show(z), show(y)
'''


class Generator:
    def __init__(self, random):
        self.random = random
        self.number = 0
        self.lines = [START]
        self.lines += [PER_NAME.replace("@", name) for name in NAMES]
        self.classes()
        for _ in range(self.random.randrange(15, 40)):
            self.step()

    def add(self, line):
        self.lines.append(line)

    def value(self):
        self.number += 1
        kind = self.random.choice(["{}", "{}", "make({})", "make({})", "make({})",
                                   "Value({})", "CallValue({})", "Data({})", "NonData({})",
                                   "make_property({})", "staticmethod(make({}))",
                                   "classmethod(make({}))"])
        return kind.format(self.number)

    def own_value(self):
        self.number += 1
        return self.random.choice(["{}", "{}", "{}", "make({})", "Data({})"]).format(self.number)

    def classes(self):
        pick = self.random
        built_in = pick.choice(["", "", "", "list", "dict", "int"])
        fallback = pick.random() < 0.6
        slots = fallback and not built_in and pick.random() < 0.5
        bases = [built_in, "K0", "K0", "K1, K2", "K1", "K3"]
        if not built_in and pick.random() < 0.4:
            bases[0] = "metaclass=Meta"
        for index, base in enumerate(bases):
            body = []
            if index == 0 and fallback:
                body.append("__getattr__ = find_missing")
            if index == 1 and slots:
                names = pick.sample(NAMES, 2)
                body.append(f"__slots__ = {names[0]!r}, {names[1]!r}")
            else:
                for name in pick.sample(NAMES, pick.randrange(3)):
                    body.append(f"{name} = {self.value()}")
            self.add(f"class K{index}({base}):" + "".join(f"\n    {line}" for line in body or ["pass"]))
        self.add("classes = [K0, K1, K2, K3, K4, K5]")
        self.objects = []
        for index in range(9):
            self.objects.append(f"x{index}")
            self.add(f"x{index} = K{pick.randrange(6)}()")
            for name in pick.sample(NAMES, pick.randrange(6)):
                self.add(f"write_{name}(x{index}, {self.own_value()})")
        self.add("objects = [" + ", ".join(self.objects) + "]")

    def step(self):
        pick = self.random
        name, cls = pick.choice(NAMES), f"K{pick.randrange(6)}"
        x = pick.choice(self.objects)
        kind = pick.randrange(22)
        if kind < 4:
            self.add(f"{cls}.{name} = {self.value()}")
        elif kind < 6:
            slot = f'type(find({cls}, "{name}")).__name__ != "member_descriptor"'
            self.add(f'if "{name}" in {cls}.__dict__ and {slot}: del {cls}.{name}')
        elif kind < 10:
            self.add(f"write_{name}({x}, {self.own_value()})")
        elif kind < 12:
            self.add(f"drop_{name}({x})")
        elif kind < 14:
            self.add(f"print(twice_{name}({x}, {self.own_value()}, {self.own_value()}))")
        elif kind == 14:
            special, value = pick.choice([("__getattribute__", "own_getattribute"),
                                          ("__setattr__", "own_setattr")])
            self.toggle(cls, special, value)
        elif kind == 15:
            owner = pick.choice(["Value", "Base", "CallValue"])
            special, value = pick.choice([
                ("__get__", 'lambda self, object, owner: ("late get", self.number)'),
                ("__set__", 'lambda self, object, value: print("  late set", self.number)')])
            self.toggle(owner, special, value)
        elif kind == 16:
            self.add(f"{pick.choice(self.objects)} = {cls}()")
            self.add("objects = [" + ", ".join(self.objects) + "]")
        elif kind == 20:
            owner = "Meta"
            self.add(f"{owner}.{name} = {self.value()}")
            self.add(f"print([check_{name}(y) for y in classes])")
        elif kind == 21:
            slot = f'type(find({cls}, "{name}")).__name__ != "member_descriptor"'
            self.add(f"if {slot}: write_{name}({cls}, {self.value()})")
            self.add(f"print([check_{name}(y) for y in classes])")
        elif kind == 17:
            self.add(f"print([check_{name}(y) for y in classes])")
        elif kind == 18:
            for index in range(pick.randrange(140) if pick.random() < 0.3 else 3):
                self.add(f"{x}.other_{index} = {index}")
        else:
            self.add(f"print([(key, show(value)) for key, value in {x}.__dict__.items()])")
        self.add(f"print([check_{name}(y) for y in objects])")
        other = pick.choice(NAMES)
        self.add(f"print(check_{other}({x}), check_{other}({pick.choice(self.objects)}))")

    def toggle(self, cls, special, value):
        self.add(f'if "{special}" in {cls}.__dict__: del {cls}.{special}\n'
                 f"else: {cls}.{special} = {value}")


def create(random):
    return "\n".join(Generator(random).lines) + "\n"
