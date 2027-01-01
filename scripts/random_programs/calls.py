"""Everyday calls of everything that can be called, from everywhere it can be stored.

Functions, lambdas, closures, classes with and without `__init__`, nested classes, methods,
static and class methods, and objects with `__call__`. They are in variables, attributes of
classes and objects, lists and dictionaries. The calls have positional and keyword arguments and
stars, and their results are called again: `Outer.Inner(4).table["a"](1, b=2)(3)`.

The generator knows the parameters of everything, so most calls are right. Some are wrong on
purpose. Loops run the same call several times, also with another function in between, because
an instruction remembers what it has called.
"""
import dataclasses

START = '''\
def apply(f, *args, **named): return f(*args, **named)
def same(f): return f
def wrap(f):
    def inner(*args, **named): return "wrapped", f(*args, **named)
    return inner
'''
VALUES = ["0", "1", "2", "-3", "2**70", "1.5", "'s'", "'text'", "None", "True", "[1, 2]", "(3,)", "{'k': 1}", "b'x'", "len", "int"]
NAMES = "abcde"


@dataclasses.dataclass
class Signature:
    """The parameters after `self` or `cls`."""

    # Each has a name and the text of its default value, or None.
    positional: list
    only_positional: int = 0
    star: bool = False
    keywords: list = dataclasses.field(default_factory=list)
    two_stars: bool = False

    def text(self, first=""):
        parts = [first] if first else []
        for index, (name, default) in enumerate(self.positional, 1):
            parts.append(name + (f"={default}" if default else ""))
            if index == self.only_positional:
                parts.append("/")
        if self.star:
            parts.append("*args")
        elif self.keywords:
            parts.append("*")
        parts += [name + (f"={default}" if default else "") for name, default in self.keywords]
        if self.two_stars:
            parts.append("**named")
        return ", ".join(parts)

    def names(self):
        names = [name for name, _ in self.positional + self.keywords]
        return names + ["args"] * self.star + ["named"] * self.two_stars

    def bound(self):
        """Without the first parameter, which gets the object."""
        return dataclasses.replace(self, positional=self.positional[1:], only_positional=max(self.only_positional - 1, 0))


@dataclasses.dataclass
class Fixed:
    """A built-in function with some lists of arguments that it accepts."""

    choices: list

    def bound(self):
        return self


@dataclasses.dataclass
class Target:
    """Something that can be called. `text` is the expression for it."""

    text: str
    signature: object
    # What a call returns: None for any value, a Class for an object of it, or a Target.
    result: object = None
    # A function in a class becomes a method of its objects. A class or an object does not.
    is_function: bool = False

    def at(self, text):
        return dataclasses.replace(self, text=text)


@dataclasses.dataclass
class Class:
    name: str
    signature: Signature = None
    base: object = None
    # Targets in the class, and how each was defined: method, static, class, property or value.
    members: dict = dataclasses.field(default_factory=dict)
    # Targets in each object. The name is an expression such as `table["a"]`.
    stored: dict = dataclasses.field(default_factory=dict)
    call: object = None

    def all_members(self):
        return {**(self.base.all_members() if self.base else {}), **self.members}

    def target(self, text):
        return Target(text, self.signature, self)


BUILT_IN = [
    Target("len", Fixed(["'abc'", "[1, 2]", "{}"])), Target("int", Fixed(["'12'", "2.5", "'11', 2", "'z', base=36", ""])),
    Target("str", Fixed(["5", "b'a', 'ascii'", "", "object=1.5"])), Target("max", Fixed(["1, 2", "[3, 1], key=str", "[], default=4"])),
    Target("dict", Fixed(["a=1, b=2", "[(1, 2)], c=3", ""])), Target("sorted", Fixed(["[2, 1]", "'ba', reverse=True"])),
    Target("'-'.join", Fixed(["['a', 'b']", "'xyz'"])), Target("'a b'.split", Fixed(["", "' '", "sep=' ', maxsplit=1"])),
    Target("isinstance", Fixed(["1, int", "'a', (int, str)"])), Target("list", Fixed(["'ab'", ""])), Target("object", Fixed([""])),
]


class Generator:
    def __init__(self, random):
        self.random = random
        self.number = 0
        self.targets = []
        # Objects in variables, and their classes.
        self.objects = []
        self.classes = []

    def chance(self, probability):
        return self.random.random() < probability

    def new_name(self, letter):
        self.number += 1
        return f"{letter}{self.number}"

    def signature(self):
        count = self.random.choice([0, 1, 1, 1, 2, 2, 3])
        defaults = self.random.choice([0, 0, 0, 1, 2, 3])
        positional = [(name, self.random.choice(VALUES) if count - index <= defaults else None) for index, name in enumerate(NAMES[:count])]
        keywords = []
        if self.chance(0.2):
            keywords = [(name, self.random.choice([None, *VALUES])) for name in self.random.sample(["x", "y", "z"], self.random.randint(1, 2))]
        only_positional = self.random.randint(1, count) if count and self.chance(0.12) else 0
        return Signature(positional, only_positional, self.chance(0.2), keywords, self.chance(0.15))

    def value(self, depth):
        if depth > 0 and self.chance(0.15):
            return self.call(self.random.choice(self.targets + BUILT_IN), depth - 1)
        if self.loop_name and self.chance(0.3):
            return self.loop_name
        return self.random.choice(VALUES)

    loop_name = None

    def arguments(self, signature, depth=1):
        if isinstance(signature, Fixed):
            return self.random.choice(signature.choices)
        required = sum(default is None for _, default in signature.positional)
        count = self.random.randint(required, len(signature.positional))
        by_position = self.random.randint(min(signature.only_positional, count), count) if self.chance(0.4) else count
        positional = [self.value(depth) for _ in range(by_position)]
        named = [(name, self.value(depth)) for name, _ in signature.positional[by_position:count]]
        if by_position == len(signature.positional) and signature.star:
            positional += [self.value(depth) for _ in range(self.random.randrange(3))]
        named += [(name, self.value(depth)) for name, default in signature.keywords if default is None or self.chance(0.5)]
        if signature.two_stars:
            named += [(name, self.value(depth)) for name in self.random.sample(["k", "m", "n"], self.random.randrange(3))]
        if self.chance(0.03):
            # A wrong call.
            self.random.choice([
                lambda: positional.append("9"), lambda: named.append(("wrong", "9")), lambda: positional and positional.pop(),
                lambda: named and named.pop(), lambda: named.append(("a", "9")),
            ])()
        # CPython does not compile a call that has a name twice.
        named = list(dict(named).items())
        self.random.shuffle(named)
        # Some of the last ones of each kind come from a sequence or a dictionary.
        parts = positional
        if self.chance(0.15):
            start = self.random.randint(0, len(positional))
            items = ", ".join(positional[start:])
            parts = [*positional[:start], self.random.choice([f"*[{items}]", f"*({items},)" if items else "*()", f"*iter([{items}])"])]
        start = self.random.randint(0, len(named)) if self.chance(0.15) else None
        parts = parts + [f"{name}={value}" for name, value in named[:start]]
        if start is not None:
            parts.append("**{" + ", ".join(f"'{name}': {value}" for name, value in named[start:]) + "}")
        return ", ".join(parts)

    def call(self, target, depth=1):
        """A call, often followed by calls of what it returns."""
        text = f"{target.text}({self.arguments(target.signature, depth)})"
        if self.chance(0.08):
            text = f"apply({target.text}{', ' if text[len(target.text) + 1:-1] else ''}{text[len(target.text) + 1:]}"
        result = target.result
        if len(text) > 300:
            return text
        if isinstance(result, Target) and self.chance(0.8):
            return self.call(result.at(text), depth)
        if isinstance(result, Class) and self.chance(0.6) and (paths := self.paths_of_object(result, text)):
            return self.call(self.random.choice(paths), depth)
        return text

    def paths_of_class(self, owner, text, depth=0):
        """Everything that can be called through the class. A class can contain itself."""
        found = []
        for name, (how, target) in owner.all_members().items():
            if how in ("static", "class", "value"):
                found.append(target.at(f"{text}.{name}"))
            if isinstance(target.result, Class) and target.signature is target.result.signature and how == "value" and depth < 2:
                found += self.paths_of_class(target.result, f"{text}.{name}", depth + 1)
            if how == "method" and self.objects and self.chance(0.3):
                # The object is an argument here.
                of_class = [name for name, its_class in self.objects if its_class is owner]
                if of_class:
                    found.append(Target(f"{text}.{name}.__get__({self.random.choice(of_class)})", target.signature, target.result))
        return found

    def paths_of_object(self, owner, text):
        found = [target.at(f"{text}.{name}") for name, target in owner.stored.items()]
        for name, (how, target) in owner.all_members().items():
            if how == "value" and target.is_function:
                if isinstance(target.signature, Signature) and not target.signature.positional and not target.signature.star:
                    continue
                target = dataclasses.replace(target, signature=target.signature.bound())
            found.append(target.at(f"{text}.{name}"))
        if owner.call:
            found.append(owner.call.at(text))
        return found

    def any_target(self):
        """Something that can be stored."""
        pool = self.targets * 3 + BUILT_IN
        for name, its_class in self.objects:
            pool += self.paths_of_object(its_class, name)
        for its_class in self.classes:
            pool += self.paths_of_class(its_class, its_class.name)
        return self.random.choice(pool)

    def lambda_target(self):
        signature = self.signature()
        # Another default value would need brackets inside of a call.
        text = f"(lambda {signature.text()}: ({', '.join([repr(self.new_name('L')), *signature.names()])}))"
        return Target(text, signature, None, True)

    def stored_target(self):
        return self.lambda_target() if self.chance(0.2) else self.any_target()

    def body(self, name, signature, space, others=()):
        """The lines of a function, and what it returns. `others` can be called inside."""
        given = ", ".join([repr(name), *signature.names()])
        lines = [f"{space}print({given})"] if self.chance(0.2) else []
        if self.chance(0.2):
            inner = self.signature()
            inner_name = self.new_name("g")
            lines += [f"{space}def {inner_name}({inner.text()}):", f"{space}    return {', '.join([repr(inner_name), *inner.names(), *signature.names()[:1]])},", f"{space}return {inner_name}"]
            return lines, Target(inner_name, inner)
        if self.chance(0.1):
            stored = self.any_target()
            return [*lines, f"{space}return {stored.text}"], stored
        if others and self.chance(0.7):
            return [*lines, f"{space}return {self.call(self.random.choice(others), 0)}"], None
        return [*lines, f"{space}return {given},"], None

    def function(self):
        name, signature = self.new_name("f"), self.signature()
        lines, result = self.body(name, signature, "    ")
        target = Target(name, signature, result, True)
        head = []
        if self.chance(0.15):
            head = [self.random.choice(["@same", "@wrap"])]
            if head == ["@wrap"]:
                target.result = None
        self.targets.append(target)
        return [*head, f"def {name}({signature.text()}):", *lines]

    def class_lines(self, space="", outer="", depth=0):
        name = self.new_name("C")
        owner = Class(f"{outer}{name}")
        bases = [its_class for its_class in self.classes if its_class.signature is not None]
        if bases and self.chance(0.35):
            owner.base = self.random.choice(bases)
        lines = [f"{space}class {name}{f'({owner.base.name})' if owner.base else ''}:"]
        inside = space + "    "
        # Nested classes and values come first, so that the methods can use them.
        if depth < 2 and self.chance(0.45 if depth == 0 else 0.25):
            nested_lines, nested = self.class_lines(inside, f"{owner.name}.", depth + 1)
            lines += nested_lines
            owner.members[nested.name.rpartition(".")[2]] = "value", nested.target(nested.name)
        for _ in range(self.random.choice([0, 0, 1, 1, 2])):
            target, slot = self.stored_target(), self.random.choice(["maker", "helper", "kind", "act"])
            if self.chance(0.3):
                lines.append(f"{inside}{slot} = staticmethod({target.text})")
                owner.members[slot] = "static", target
            else:
                lines.append(f"{inside}{slot} = {target.text}")
                owner.members[slot] = "value", target
        lines += self.constructor(owner, inside)
        for _ in range(self.random.randint(1, 3)):
            lines += self.method(owner, inside)
        return lines, owner

    def constructor(self, owner, space):
        inherited = owner.base.signature if owner.base else Signature([])
        kind = self.random.choices(["none", "init", "new", "both"], [3, 6, 1, 1])[0]
        if kind == "none":
            owner.signature = inherited
            owner.stored = dict(owner.base.stored) if owner.base else {}
            return []
        owner.signature = self.signature()
        lines = []
        if kind in ("new", "both"):
            lines += [f"{space}def __new__(cls, {'*args, **named' if kind == 'both' else owner.signature.text()}):".replace("cls, )", "cls)"),
                      f"{space}    print('new', cls.__name__)", f"{space}    return object.__new__(cls)"]
        if kind == "new":
            # A base with `__init__` gets the same arguments.
            lines += [f"{space}def __init__(self, *args, **named): self.given = args, named"]
            return lines
        lines.append(f"{space}def __init__({owner.signature.text('self')}):")
        if owner.base and self.chance(0.7):
            lines.append(f"{space}    super().__init__({self.arguments(inherited, 0)})")
            owner.stored = dict(owner.base.stored)
        names = owner.signature.names()
        lines.append(f"{space}    self.given = {', '.join(names)}," if names else f"{space}    self.given = ()")
        if self.chance(0.4):
            target = self.stored_target()
            lines.append(f"{space}    self.maker = {target.text}")
            owner.stored["maker"] = target
        if self.chance(0.3):
            items = [self.stored_target() for _ in range(self.random.randint(1, 3))]
            lines.append(f"{space}    self.items = [{', '.join(target.text for target in items)}]")
            owner.stored = {name: target for name, target in owner.stored.items() if not name.startswith("items")}
            owner.stored.update({f"items[{index}]": target for index, target in enumerate(items)})
        if self.chance(0.3):
            items = [self.stored_target() for _ in range(self.random.randint(1, 3))]
            lines.append(f"{space}    self.table = {{{', '.join(f'{key!r}: {target.text}' for key, target in zip('abc', items))}}}")
            owner.stored = {name: target for name, target in owner.stored.items() if not name.startswith("table")}
            owner.stored.update({f"table[{key!r}]": target for key, target in zip("abc", items)})
        return lines

    def method(self, owner, space):
        how = self.random.choices(["method", "static", "class", "property", "call"], [5, 2, 2, 1, 1])[0]
        name = self.random.choice(["run", "make", "get", "of", "act"]) if self.chance(0.5) else self.new_name("m")
        if name in owner.members:
            return []
        if how == "property":
            target = self.any_target()
            owner.members[name] = "property", target
            return [f"{space}@property", f"{space}def {name}(self): return {target.text}"]
        signature = self.signature()
        first = {"static": "", "class": "cls"}.get(how, "self")
        # A method calls only what was there before, so no call is endless.
        others = {"static": [], "class": self.paths_of_class(owner, "cls")}.get(how, self.paths_of_object(owner, "self") if how != "static" else [])
        if how == "call":
            name = "__call__"
        lines, result = self.body(name, signature, space + "    ", [other for other in others if other.text not in ("self", "cls")])
        if how == "method" and self.chance(0.15):
            # Methods that return the object, for chains.
            lines, result = [f"{space}    return self"], owner
        if how == "class" and self.chance(0.3):
            lines, result = [f"{space}    return cls({self.arguments(owner.signature, 0)})"], owner
        target = Target(name, signature, result)
        if how == "call":
            owner.call = target
        else:
            owner.members[name] = how, target
        head = {"static": [f"{space}@staticmethod"], "class": [f"{space}@classmethod"]}.get(how, [])
        return [*head, f"{space}def {name}({signature.text(first)}):", *lines]

    def container(self):
        """Something callable in a variable, a list, a dictionary or both."""
        name, items = self.new_name("t"), [self.stored_target() for _ in range(self.random.randint(1, 4))]
        texts = [target.text for target in items]
        kind = self.random.randrange(5)
        if kind == 0:
            self.targets += [target.at(f"{name}[{index}]") for index, target in enumerate(items)]
            return [f"{name} = [{', '.join(texts)}]"]
        if kind == 1:
            self.targets += [target.at(f"{name}[{index - len(items)}]") for index, target in enumerate(items)]
            return [f"{name} = ({', '.join(texts)},)"]
        if kind == 2:
            self.targets += [target.at(f"{name}[{key!r}]") for key, target in zip("abcd", items)]
            return [f"{name} = {{{', '.join(f'{key!r}: {text}' for key, text in zip('abcd', texts))}}}"]
        if kind == 3:
            self.targets += [target.at(f"{name}['a'][{index}]") for index, target in enumerate(items)]
            return [f"{name} = {{'a': [{', '.join(texts)}]}}"]
        self.targets.append(items[0].at(name))
        return [f"{name} = {texts[0]}"]

    def new_object(self):
        owner, name = self.random.choice(self.classes), self.new_name("x")
        line = f"{name} = {owner.name}({self.arguments(owner.signature)})"
        self.objects.append((name, owner))
        return [line]

    def change(self):
        """Stores something else where an instruction has already found something."""
        target = self.stored_target()
        if self.objects and self.chance(0.5):
            name, _ = self.random.choice(self.objects)
            # Another object of the class keeps the old one, so the model stays as it is.
            return [f"{name}.{self.random.choice(['maker', 'helper', 'run', 'act'])} = {target.text}"]
        owner = self.random.choice(self.classes)
        slot = self.random.choice(["maker", "helper", "run", "act", "make"])
        owner.members[slot] = "value", target
        return [f"{owner.name}.{slot} = {target.text}"]

    def statement(self, can_create=True):
        kind = self.random.random()
        if can_create and kind < 0.15:
            return self.container()
        if can_create and kind < 0.35:
            return self.new_object()
        if can_create and kind < 0.45:
            return self.change()
        if kind < 0.6:
            # The same instruction calls several things.
            targets = [self.any_target() for _ in range(self.random.randint(2, 4))]
            chosen = self.random.choice(targets)
            self.loop_name = "i"
            lines = [f"for f in [{', '.join(target.text for target in targets)}]:" if self.chance(0.3) else f"for f in [{', '.join([chosen.text] * 3)}]:",
                     f"    for i in range(3): print(f({self.arguments(chosen.signature)}))"]
            self.loop_name = None
            return lines
        if kind < 0.8:
            self.loop_name = "i"
            line = f"for i in range({self.random.randint(2, 5)}): print({self.call(self.any_target())})"
            self.loop_name = None
            return [line]
        return [f"print({', '.join(self.call(self.any_target()) for _ in range(self.random.randint(1, 2)))})"]

    def in_function(self):
        """The same with local variables."""
        name = self.new_name("main")
        targets, objects = list(self.targets), list(self.objects)
        lines = [line for _ in range(self.random.randint(2, 5)) for line in self.statement()]
        self.targets, self.objects = targets, objects
        return [f"def {name}():", *["    " + line for line in lines], f"{name}()"]

    def program(self):
        lines = [START.rstrip()]
        for _ in range(self.random.randint(2, 4)):
            lines += self.function()
        for _ in range(self.random.randint(1, 4)):
            class_lines, owner = self.class_lines()
            lines += class_lines
            self.classes.append(owner)
            self.targets += [owner.target(owner.name)] * 2
        for _ in range(self.random.randint(8, 16)):
            lines += self.in_function() if self.chance(0.15) else self.statement()
        return "\n".join(lines) + "\n"


def create(random):
    return Generator(random).program()
