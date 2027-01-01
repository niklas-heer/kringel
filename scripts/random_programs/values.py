"""Numbers, texts, collections, comprehensions, closures and small classes.

Each expression is built for one type, so that most of them work. A few get a value of another
type, and many operations fail for some values. Sizes stay small: `cut` shortens each value
before a variable keeps it, and repeating and padding only use small numbers.

The hash of NaN is left out: it is another number for each NaN in CPython.
"""

START = '''\
def cut(x):
    if type(x) is int and not -2**200 < x < 2**200: return x % 1000003
    if type(x) in (str, bytes, list, tuple) and len(x) > 40: return x[:40]
    return x
def show(x, depth=0):
    if depth > 2: return "..."
    # Less of the inner ones, so that no program prints megabytes.
    if type(x) in (list, tuple) and len(x) > 60 // (4 * depth + 1): return len(x), show(x[:60 // (4 * depth + 1)], depth)
    if type(x) is list: return [show(y, depth + 1) for y in x]
    if type(x) is tuple: return tuple([show(y, depth + 1) for y in x])
    if type(x) is dict: return {show(k, depth + 1): show(v, depth + 1) for k, v in x.items()}
    if type(x) in (set, frozenset): return type(x).__name__, sorted([repr(show(y, depth + 1)) for y in x])
    if type(x) in (str, bytes) and len(x) > 200: return len(x), x[:150], x[-50:]
    if type(x) in (int, float, str, bytes, bool, range, slice, type(None)): return x
    if isinstance(x, (int, float, str, bytes, list, tuple, dict, set, frozenset)): return type(x).__name__, len(vars(x))
    if isinstance(x, Box): return type(x).__name__, show(x.a, depth + 1), show(x.b, depth + 1)
    return type(x).__name__
def log(x):
    print("log", show(x))
    return x
class Box:
    total = 0
    def __init__(self, a=1, b=2):
        self.a = a
        self.b = b
'''

NUMBERS = ["0", "1", "2", "3", "(-1)", "7", "10", "(-5)", "255", "(2**31)", "(2**47 - 1)", "(2**47)", "(-2**47)", "(2**53 + 1)",
           "(2**62)", "(2**63 - 1)", "(2**63)", "(-2**63)", "(-2**63 - 1)", "(2**64)", "(2**70)", "(10**20)", "True"]
FLOATS = ["0.0", "(-0.0)", "0.5", "1.0", "(-1.5)", "2.5", "0.1", "3.14159", "1e16", "1e22", "1e-7", "(-1e300)", "5e-324",
          "123456789.125", "float('inf')", "(2.0**63)"]
TEXTS = ["''", "'a'", "'abc'", "'Hello World'", "'é'", "'straße'", "'中文'", "'a😀b'", "'aXbXc'", "' pad\\t'", "'12'", "'-3'",
         "'a,b,,c'", "'x\\ny'", "'\\'q\"'", "'{}'", "'%s'", "'ǆ'", "'ΑΣ'"]
BYTES = ["b''", "b'a'", "b'abc'", "b'\\xff\\x00'", "b'a b'"]
SPECS = ["", "5", "<6", ">7", "^9", "*^9", "05", "+", ",", "_", "x", "#x", "b", "o", ".2f", ".3", "e", "g", "%", "s", "d", "c", ".1", "08.2f", "=+8", "n"]
TYPES = ["int", "float", "str", "list", "tuple", "dict", "set", "bool", "bytes"]
HASHABLE = ["int", "str", "tuple", "bool", "float"]
SPECIAL = {
    "__add__": 2, "__radd__": 2, "__sub__": 2, "__mul__": 2, "__iadd__": 2, "__eq__": 2, "__lt__": 2, "__gt__": 2, "__le__": 2,
    "__contains__": 2, "__getitem__": 2, "__len__": 1, "__bool__": 1, "__neg__": 1, "__str__": 1, "__repr__": 1,
    "__iter__": 1, "__index__": 1, "__int__": 1, "__float__": 1, "__abs__": 1, "__reversed__": 1, "__call__": 2, "__format__": 2,
}


class Generator:
    def __init__(self, random):
        self.random = random
        self.lines = []
        self.scopes = [{}]
        self.functions = {}
        self.classes = ["Box"]
        self.names = 0
        self.in_loop = False
        self.can_name = True
        self.pending = {}

    def chance(self, probability):
        return self.random.random() < probability

    def pick(self, items):
        return self.random.choice(items)

    # Names

    def visible(self, kind):
        return [name for scope in self.scopes for name, found in scope.items() if found == kind]

    def new_name(self, kind, prefix="v"):
        own = [name for name, found in self.scopes[-1].items() if found == kind and name[0] == prefix]
        if own and self.chance(0.5):
            return self.pick(own)
        self.names += 1
        name = f"{prefix}{self.names}"
        self.pending[name] = kind
        return name

    def add_names(self):
        """The statement that sets these names is complete, so the next ones can use them."""
        self.scopes[-1].update(self.pending)
        self.pending = {}

    # Expressions

    def make(self, kind, depth):
        """An expression that usually has this type."""
        requested = kind
        if self.chance(0.012):
            kind = self.pick([kind for kind in TYPES if kind != "set"] + ["none", "box"])
        names = self.visible(kind)
        if names and self.chance(0.75 if depth <= 0 else 0.25):
            return self.pick(names)
        if depth <= 0:
            value = self.constant(kind)
            # A substituted integer may precede a dot. Keep it separate
            # from the method name so Python can parse the call.
            return f"({value})" if requested != kind and value.isdecimal() else value
        made = getattr(self, "make_" + kind)(depth - 1)
        if self.chance(0.06):
            return f"({made} if {self.make('bool', depth - 1)} else {self.make(kind, depth - 1)})"
        if self.chance(0.03):
            return f"log({made})"
        if self.can_name and self.chance(0.03):
            return f"({self.new_name(kind, 'w')} := {made})"
        if self.chance(0.02):
            return f"(lambda x: x)({made})"
        return made

    def without_names(self, kind, depth):
        """The source of a comprehension must not have `:=`."""
        could_name, self.can_name = self.can_name, False
        made = self.make(kind, depth)
        self.can_name = could_name
        return made

    def constant(self, kind):
        if kind in ("int", "float", "str", "bytes"):
            return self.pick({"int": NUMBERS, "float": FLOATS, "str": TEXTS, "bytes": BYTES}[kind])
        items = [self.pick(["0", "1", "2", "'a'", "'b'", "3.5"]) for _ in range(self.random.randrange(4))]
        if kind == "list":
            return f"[{', '.join(items)}]"
        if kind == "tuple":
            return f"({''.join(item + ', ' for item in items)})" if items else "()"
        if kind == "set":
            return f"{{{', '.join(items)}}}" if items else "set()"
        if kind == "dict":
            return f"{{{', '.join(f'{item}: {self.pick(NUMBERS)}' for item in items)}}}"
        if kind == "box":
            return f"{self.pick(self.classes)}({', '.join(items[:2])})"
        return {"bool": self.pick(["True", "False"]), "none": "None", "any": self.pick(NUMBERS + TEXTS)}[kind]

    def small(self, depth):
        return f"(({self.make('int', depth)}) % {self.random.randint(2, 6)})"

    def any(self, depth):
        return self.make(self.pick(TYPES), depth)

    def make_any(self, depth):
        return self.any(depth)

    def make_none(self, depth):
        return "None"

    def make_box(self, depth):
        return self.pick([
            lambda: f"{self.pick(self.classes)}({self.any(depth)}, {self.any(depth)})",
            lambda: f"{self.pick(self.classes)}(b={self.any(depth)})",
        ])()

    def make_int(self, d):
        m = self.make
        operators = ["+", "-", "*", "//", "%", "&", "|", "^"]
        return self.pick([
            lambda: f"({m('int', d)} {self.pick(operators)} {m('int', d)})",
            lambda: f"({m('int', d)} {self.pick(operators)} {m('int', d)})",
            lambda: f"({m('int', d)} {self.pick(['<<', '>>', '**'])} {self.small(d)})",
            lambda: f"{self.pick(['-', '~', '+'])}({m('int', d)})",
            lambda: f"len({m(self.pick(['str', 'list', 'tuple', 'dict', 'set', 'bytes']), d)})",
            lambda: f"abs({m('int', d)})",
            lambda: f"int({m(self.pick(['str', 'float', 'int', 'bool']), d)})",
            lambda: f"{self.pick(['max', 'min'])}({m('int', d)}, {m(self.pick(['int', 'float']), d)})",
            lambda: f"sum([{m('int', d)}, {m('int', d)}])",
            lambda: f"sum([x for x in {self.without_names('list', d)} if type(x) is int], {m('int', d)})",
            lambda: f"{m('str', d)}.{self.pick(['find', 'count', 'rfind', 'index', 'rindex'])}({m('str', d)})",
            lambda: f"{m(self.pick(['list', 'tuple']), d)}.{self.pick(['count', 'count', 'index'])}({self.any(d)})",
            lambda: f"round({m('float', d)})", lambda: f"round({m('int', d)}, -{self.small(d)})",
            lambda: f"divmod({m('int', d)}, {m('int', d)})[{self.pick('01')}]",
            lambda: f"pow({m('int', d)}, {self.small(d)}, {m('int', d)})",
            lambda: f"({m('int', d)}).bit_length()",
            lambda: f"hash(int({m(self.pick(['int', 'bool']), d)}))", lambda: f"hash({self.pick(FLOATS)})",
            lambda: f"ord({m('str', d)}[{self.small(d)}])",
            lambda: f"{m('dict', d)}.get({self.key(d)}, {m('int', d)})",
            lambda: f"int.from_bytes({m('bytes', d)}, 'big', signed={self.pick(['True', 'False'])})",
            lambda: f"({m('int', d)} {self.pick(['and', 'or'])} {m('int', d)})",
            lambda: self.call("int", d),
        ])()

    def make_float(self, d):
        m = self.make
        return self.pick([
            lambda: f"({m('float', d)} {self.pick(['+', '-', '*', '/', '//', '%'])} {m(self.pick(['float', 'int']), d)})",
            lambda: f"({m('int', d)} {self.pick(['+', '-', '*', '/', '//', '%'])} {m('float', d)})",
            lambda: f"({m('int', d)} / {m('int', d)})", lambda: f"-{m('float', 0)}", lambda: f"abs({m('float', d)})",
            lambda: f"float({m(self.pick(['int', 'str', 'float']), d)})",
            lambda: f"round({m('float', d)}, {self.small(d)})", lambda: f"({m('float', d)} ** {self.small(d)})",
            lambda: f"{self.pick(['max', 'min'])}({m('float', d)}, {m('int', d)})",
        ])()

    def make_str(self, d):
        m = self.make
        return self.pick([
            lambda: f"({m('str', d)} + {m('str', d)})", lambda: f"{m('str', d)} * ({self.small(d)})",
            lambda: f"{self.pick(['str', 'repr', 'ascii'])}(show({self.any(d)}))",
            lambda: f"{m('str', d)}[{self.slice(d)}]", lambda: f"{m('str', d)}[{self.small(d)}]",
            lambda: self.f_string(d), lambda: self.f_string(d),
            lambda: f"{m('str', d)}.{self.pick(['upper', 'lower', 'title', 'capitalize', 'swapcase', 'strip', 'lstrip', 'rstrip'])}()",
            lambda: f"{m('str', d)}.{self.pick(['strip', 'removeprefix', 'removesuffix'])}({m('str', d)})",
            lambda: f"{m('str', d)}.replace({m('str', d)}, {m('str', d)})",
            lambda: f"{m('str', d)}.{self.pick(['center', 'ljust', 'rjust', 'zfill'])}({self.small(d)} + 5)",
            lambda: f"{m('str', d)}.join([str(show(x)) for x in {self.without_names('list', d)}])",
            lambda: f"{m('str', d)}.join({m('str', d)}.split({m('str', d)}))",
            lambda: f"'%s|%r' % (show({self.any(d)}), show({self.any(d)}))", lambda: f"'%5d|%x' % ({m('int', d)}, {m('int', d)})",
            lambda: f"'%.3f|%e|%g' % ({m('float', d)}, {m('float', d)}, {m('float', d)})",
            lambda: f"format({m(self.pick(['int', 'float', 'str']), d)}, {self.pick(SPECS)!r})",
            lambda: f"'{{}}-{{0}}'.format({self.any(d)})" if self.chance(0.1) else f"'{{}}<{{!r}}>{{:>4}}'.format({m('int', d)}, {m('str', d)}, {m('int', d)})",
            lambda: f"chr(({m('int', d)}) % 900)", lambda: f"{self.pick(['hex', 'oct', 'bin'])}({m('int', d)})",
            lambda: f"{m('str', d)}.expandtabs({self.small(d)})", lambda: f"{m('bytes', d)}.hex()", lambda: f"{m('bytes', d)}.decode('latin-1')",
            lambda: f"{m('str', d)}.{self.pick(['partition', 'rpartition'])}({m('str', d)})[{self.pick('012')}]",
            lambda: self.call("str", d),
        ])()

    def f_string(self, d):
        parts = []
        for _ in range(self.random.randint(1, 3)):
            kind = self.pick(["int", "float", "str"])
            value = self.make(kind, d).replace("'", '"')
            if "\\" in value or '"' in value or ":=" in value or "lambda" in value or "{" in value:
                value = self.pick(self.visible(kind) or ["1"])
            conversion = self.pick(["", "", "", "!r", "!s"])
            spec = self.pick(SPECS)
            parts.append(self.pick(["", "a", "é", "{{"]) + f"{{{value}{conversion}{':' + spec if spec else ''}}}")
        return "f'" + "".join(parts) + "'"

    def make_bytes(self, d):
        m = self.make
        return self.pick([
            lambda: f"({m('bytes', d)} + {m('bytes', d)})", lambda: f"{m('str', d)}.encode()",
            lambda: f"bytes.fromhex({self.pick(['61 62', 'ff00', '', 'e9 0'])!r})", lambda: f"bytes([({m('int', d)}) % 256, 1])", lambda: f"{m('bytes', d)}[{self.slice(d)}]",
            lambda: f"({m('int', d)}).to_bytes({self.random.randint(1, 12)}, {self.pick(['big', 'little'])!r}, signed=True)",
            lambda: f"{m('bytes', d)}.replace({m('bytes', d)}, {m('bytes', d)})",
        ])()

    def make_bool(self, d):
        m = self.make
        compare = ["<", "<=", ">", ">=", "==", "!="]
        same = self.pick(["int", "str", "list", "tuple", "float", "set", "bytes"])
        return self.pick([
            lambda: f"({m('int', d)} {self.pick(compare)} {m(self.pick(['int', 'float']), d)})",
            lambda: f"({m(same, d)} {self.pick(compare)} {m(same, d)})",
            lambda: f"({m('int', d)} {self.pick(compare)} {m('int', d)} {self.pick(compare)} {m('float', d)})",
            lambda: f"({self.any(d)} {self.pick(['==', '!='])} {self.any(d)})", lambda: f"(not {self.any(d)})",
            lambda: f"({m('bool', d)} {self.pick(['and', 'or'])} {m('bool', d)})",
            lambda: f"({self.key(d)} {self.pick(['in', 'not in'])} {m(self.pick(['list', 'tuple', 'dict', 'set']), d)})",
            lambda: f"({m('str', d)} in {m('str', d)})", lambda: f"{self.pick(['all', 'any', 'bool'])}({m('list', d)})",
            lambda: f"isinstance({self.any(d)}, {self.pick(['int', 'str', '(int, list)', 'Box', 'float'])})",
            lambda: f"({self.any(d)} is {self.pick(['None', 'not None'])})",
            lambda: f"{m('str', d)}.{self.pick(['isdigit', 'isalpha', 'isalnum', 'isascii', 'isdecimal', 'isidentifier', 'islower', 'isnumeric', 'isprintable', 'isspace', 'istitle', 'isupper'])}()",
            lambda: f"({m('float', d)}).is_integer()",
            lambda: f"{m('str', d)}.{self.pick(['startswith', 'endswith'])}({m('str', d)})",
            lambda: f"{m('set', d)}.{self.pick(['isdisjoint', 'issubset', 'issuperset'])}({m(self.pick(['set', 'tuple']), d)})",
        ])()

    def slice(self, d):
        return ":".join(self.pick(["", self.make("int", d)]) for _ in range(self.random.randint(2, 3)))

    def key(self, d):
        return self.make(self.pick(HASHABLE[:3] if self.chance(0.9) else HASHABLE), d)

    def iterable(self, d):
        """An expression with items in a known order. Its items can have any type."""
        m = self.make
        return self.pick([
            lambda: m("list", d), lambda: m("list", d), lambda: m("tuple", d), lambda: m("str", d), lambda: m("dict", d),
            lambda: f"range({self.small(d)})", lambda: f"range({self.small(d)}, {self.small(d)}, {self.pick(['1', '2', '-1'])})",
            lambda: f"{m('dict', d)}.{self.pick(['items', 'keys', 'values'])}()", lambda: f"reversed({m(self.pick(['list', 'tuple', 'str', 'dict']), d)})",
            lambda: f"enumerate({self.iterable(d - 1)}, {m('int', d)})" if d > 0 else m("list", 0),
            lambda: f"zip({self.iterable(d - 1)}, {self.iterable(d - 1)})" if d > 0 else m("list", 0),
            lambda: f"map({self.function_of_one(d)}, {self.iterable(d - 1)})" if d > 0 else m("list", 0),
            lambda: f"filter({self.pick(['None', self.function_of_one(d)])}, {self.iterable(d - 1)})" if d > 0 else m("list", 0),
        ])()

    def finite(self, name, d):
        """An iterator over the list that grows would never end, and a list could double often."""
        source = self.iterable(d)
        return f"list({source})[:9]" if name in source else source

    def function_of_one(self, d):
        return self.pick(["lambda x: str(show(x))", "type", "bool", "show", f"lambda x: (x, {self.make('int', d)})", "lambda x, *y: [x, y]", "log"])

    def comprehension(self, d, make_item):
        """`make_item` creates the text of an item. It can use the variables of the loops."""
        self.scopes.append({})
        could_name, self.can_name = self.can_name, False
        clauses = ""
        for index in range(self.pick([1, 1, 1, 2])):
            source = self.iterable(d - 1) if index == 0 or self.chance(0.7) else f"range({self.random.randint(1, 3)})"
            if self.chance(0.15):
                source, kind = f"range({self.small(0)})", "int"
            else:
                kind = "any"
            self.names += 1
            name = f"c{self.names}"
            clauses += f" for {name} in {source}"
            self.scopes[-1][name] = kind
            if self.chance(0.3):
                clauses += f" if {self.pick([name, self.make('bool', d - 1)])}"
        item = make_item()
        self.scopes.pop()
        self.can_name = could_name
        return item + clauses

    def item(self, d):
        return self.pick([lambda: self.any(d), lambda: self.make("int", d), lambda: f"*{self.iterable(d - 1)}" if self.chance(0.3) else self.any(0)])()

    def loop_item(self, d):
        names = list(self.scopes[-1])
        return self.pick([self.pick(names), f"({self.pick(names)}, {self.any(d)})", self.make("int", d), f"str(show({self.pick(names)}))"])

    def make_list(self, d):
        m = self.make
        return self.pick([
            lambda: "[" + ", ".join(self.item(d) for _ in range(self.random.randrange(4))) + "]",
            lambda: f"[{self.comprehension(d, lambda: self.loop_item(d))}]",
            lambda: f"[{self.comprehension(d, lambda: self.loop_item(d))}]",
            lambda: f"list({self.iterable(d)})", lambda: f"sorted({self.iterable(d)}, key={self.pick(['lambda x: str(show(x))', 'lambda x: repr(show(x))[::-1]'])}, reverse={self.pick(['True', 'False'])})",
            lambda: f"({m('list', d)} + {m('list', d)})", lambda: f"{m('list', d)} * ({self.small(d)})", lambda: f"{m('list', d)}[{self.slice(d)}]",
            lambda: f"{m('str', d)}.split({self.pick(['', m('str', d)])})", lambda: f"{m('str', d)}.{self.pick(['split', 'rsplit'])}({self.pick(['None', m('str', d)])}, {self.small(d)} - 1)",
            lambda: f"{m('str', d)}.splitlines({self.pick(['', 'True'])})", lambda: f"{m('list', d)}.copy()",
            lambda: f"sorted([{m('int', d)}, {m('float', d)}, {m('int', d)}])", lambda: self.call("list", d),
        ])()

    def make_tuple(self, d):
        m = self.make
        return self.pick([
            lambda: "(" + "".join(self.item(d) + ", " for _ in range(self.random.randint(1, 3))) + ")",
            lambda: f"tuple({self.iterable(d)})", lambda: f"({m('tuple', d)} + {m('tuple', d)})", lambda: f"{m('tuple', d)}[{self.slice(d)}]",
            lambda: f"divmod({m('int', d)}, {m('int', d)})", lambda: f"{m('str', d)}.partition({m('str', d)})", lambda: f"({m('tuple', d)} * 2)",
        ])()

    def make_dict(self, d):
        m = self.make
        return self.pick([
            lambda: "{" + ", ".join(f"{self.key(d)}: {self.any(d)}" if self.chance(0.9) else f"**{m('dict', d)}" for _ in range(self.random.randrange(4))) + "}",
            lambda: f"{{{self.comprehension(d, lambda: f'{self.pick([self.key(d), str(self.random.randrange(3))])}: {self.loop_item(d)}')}}}",
            lambda: f"dict(zip({m('str', d)}, {self.iterable(d)}))", lambda: f"({m('dict', d)} | {m('dict', d)})", lambda: f"{m('dict', d)}.copy()",
            lambda: f"dict.fromkeys({m('str', d)}, {self.any(d)})", lambda: f"dict(a={self.any(d)}, b={self.any(d)})", lambda: f"dict(enumerate({self.iterable(d)}))",
        ])()

    def make_set(self, d):
        m = self.make
        return self.pick([
            lambda: "{" + ", ".join(self.key(d) for _ in range(self.random.randint(1, 4))) + "}", lambda: f"set({m('str', d)})",
            lambda: f"{{{self.comprehension(d, lambda: self.key(d))}}}", lambda: f"({m('set', d)} {self.pick('|&-^')} {m('set', d)})",
            lambda: f"frozenset({m('str', d)})", lambda: f"set({m('dict', d)})", lambda: f"({m('dict', d)}.keys() {self.pick('|&-^')} {m('set', d)})",
        ])()

    def call(self, kind, d):
        """Calls one of the functions above, with every kind of argument."""
        usable = [name for name, (result, _) in self.functions.items() if result == kind]
        if not usable:
            return self.constant(kind)
        name = self.pick(usable)
        needed, optional, has_rest, only_named = self.functions[name][1]
        arguments = [self.make("int", d) for _ in needed]
        named = []
        for parameter in optional:
            if self.chance(0.4):
                named.append(f"{parameter}={self.make('int', d)}")
        if has_rest and self.chance(0.4) and not named:
            arguments += [self.make("int", d) for _ in optional]
            arguments.append(f"*{self.iterable(d - 1)}")
        elif needed and self.chance(0.2):
            index = self.random.randrange(len(needed))
            named += [f"{parameter}={value}" for parameter, value in zip(needed[index:], arguments[index:])]
            arguments = arguments[:index]
        if self.chance(0.03):
            named.append("wrong=1")
        for parameter in only_named:
            named.append(f"{parameter}={self.make('int', d)}")
        self.random.shuffle(named)
        if named and self.chance(0.2):
            last = named.pop()
            named.append(f"**{{{last.partition('=')[0]!r}: {last.partition('=')[2]}}}")
        return f"{name}({', '.join(arguments + named)})"

    # Statements

    def show(self, name):
        return f"print({name!r}, show({name}))"

    def statement(self, indent, depth):
        lines = self.make_statement(indent, depth)
        self.add_names()
        return lines

    def make_statement(self, indent, depth):
        space = "    " * indent
        kind = self.random.randrange(30)
        d = self.random.randint(1, 3)
        if kind < 9:
            type_name = self.pick([*TYPES, "box"])
            value = self.make(type_name, d)
            name = self.new_name(type_name)
            lines = [f"{name} = cut({value})"]
            if self.chance(0.6):
                lines.append(self.show(name))
        elif kind < 12:
            lines = self.augmented(d)
        elif kind < 14:
            lines = [f"print(show({self.any(d)}), show({self.any(d)}))"]
        elif kind < 19:
            lines = self.change(d)
        elif kind == 19:
            targets = [self.new_name("any", "a") for _ in range(self.random.randint(1, 3))]
            if self.chance(0.6):
                targets[self.random.randrange(len(targets))] = "*" + self.new_name("list")
            lines = [f"{', '.join(targets)}, = {self.pick([self.make('tuple', d), self.iterable(d), 'log((1, 2, 3))'])}"]
            lines += [self.show(target.lstrip("*")) for target in targets]
        elif kind == 20:
            names = self.visible("list") or ["[1, 2]"]
            name = self.pick(names)
            lines = [f"{name}[{self.pick(['0', '-1', '1'])}], {self.new_name('int')} = {self.any(d)}, {self.make('int', d)}", self.show(name)]
        elif kind == 21 and self.in_loop:
            lines = [f"if {self.make('bool', 1)}: {self.pick(['break', 'continue'])}"]
        elif kind == 22 and len(self.scopes) > 1:
            lines = [f"if {self.make('bool', 1)}: return {self.make('int', d)}"]
        elif kind == 23:
            lines = [f"assert {self.make('bool', d)} or 1, {self.any(1)}"]
        elif kind == 24 and self.chance(0.3):
            lines = self.long_or_deep()
        elif kind < 27 and depth > 0:
            return self.loop(indent, depth)
        elif kind < 29 and depth > 0:
            lines = [f"{space}if {self.any(d)}:", *self.block(indent + 1, depth - 1)]
            if self.chance(0.4):
                lines += [f"{space}elif {self.make('bool', d)}:", *self.block(indent + 1, depth - 1)]
            if self.chance(0.5):
                lines += [f"{space}else:", *self.block(indent + 1, depth - 1)]
            return lines
        elif depth > 0 and indent < 3:
            return self.function(indent, depth)
        else:
            lines = ["pass"]
        return [space + line for line in lines]

    def long_or_deep(self):
        """Values that need several blocks of memory, or functions that call themselves often."""
        count = self.pick([17, 65, 100, 300, 1000, 2000])
        item = self.pick(["i", "i % 7", "-i", "str(i)", "'é' * (i % 3)", "(i, str(i))", "i * 2**60", "i / 7", "[i]"])
        size = self.pick(["long", "deep"])
        if size == "long":
            return [
                f"long = [{item} for i in range({count})]",
                self.pick(["long.sort(key=str)", "long.sort(key=lambda x: str(x)[-1:], reverse=True)", "del long[3::4]", "long[5:50] = long[::-1]", "long *= 2", "long.reverse()"]),
                "print(len(long), long[:3], long[-3:], long == long[:], long.index(long[-1]))",
                self.pick([
                    "text = ''.join([str(x) for x in long]); print(len(text), text[1000:1020], text[-5:], text.find('9é'), text.count('1'), len(text.encode()))",
                    "table = {str(x): x for x in long}; print(len(table), list(table.items())[-2:], [table.pop(k) for k in list(table)[::50]], len(table))",
                    "items = {repr(x) for x in long}; print(len(items), len(items - {repr(x) for x in long[::2]}), sorted(items)[:3])",
                    "text = repr(long); print(len(text), text[500:520], text.split(',')[-2:], text.replace('1', '').upper()[-20:])",
                ]),
            ]
        # A build without optimization and with AddressSanitizer cannot go much deeper.
        depth = self.pick([5, 50, 100])
        wrap = self.pick(["[deep]", "(deep,)", "{'k': deep}", "[deep, 1]", "Box(deep)"])
        used = self.pick([
            "deep == other", "len(repr(deep))", "len(str([deep]))", "type(hash(deep))" if wrap == "(deep,)" else "deep != other", "deep in [other]",
        ])
        if wrap == "Box(deep)":
            # Its text has an address.
            used = "deep == other"
        return [
            f"deep = other = {self.pick(['1', '()', '[]'])}", f"for i in range({depth}): deep = {wrap}",
            f"for i in range({depth}): other = {wrap.replace('deep', 'other')}", f"print({used})", "deep = other = None",
        ]

    def augmented(self, d):
        kind, operators = self.pick([
            ("int", ["+=", "-=", "*=", "//=", "%=", "|=", "^=", "&="]), ("str", ["+="]), ("list", ["+="]), ("tuple", ["+="]),
            ("float", ["+=", "*=", "/=", "-="]), ("set", ["|=", "&=", "-=", "^="]), ("dict", ["|="]),
        ])
        names = [name for name, found in self.scopes[-1].items() if found == kind and name[0] != "c"]
        if not names:
            return [f"{self.new_name(kind)} = {self.make(kind, d)}"]
        name = self.pick(names)
        return [f"{name} {self.pick(operators)} {self.make(kind, d)}", f"{name} = cut({name})", self.show(name)]

    def change(self, d):
        """Changes an object. Other names can lead to the same one."""
        kind = self.pick(["list", "list", "dict", "dict", "set", "box"])
        names = self.visible(kind)
        if not names:
            return [f"{self.new_name(kind)} = {self.make(kind, d)}"]
        name = self.pick(names)
        m = self.make
        if kind == "list":
            change = self.pick([
                lambda: f"{name}.append({self.any(d)})", lambda: f"{name}.extend({self.finite(name, d)})", lambda: f"{name}.insert({m('int', d)}, {self.any(d)})",
                lambda: f"{name}.reverse()", lambda: f"{name}.clear()", lambda: f"{name}[{self.small(d)}] = {self.any(d)}",
                lambda: f"{name}[{self.slice(d)}] = {self.finite(name, d)}", lambda: f"del {name}[{self.slice(d)}]", lambda: f"if {name}: print(show({name}.pop()))",
                lambda: f"if {name}: del {name}[-1]", lambda: f"{name}.sort(key=lambda x: repr(show(x)))", lambda: f"{name}.remove({self.any(d)})" if self.chance(0.2) else f"{name}.append({name})",
            ])()
        elif kind == "dict":
            change = self.pick([
                lambda: f"{name}[{self.key(d)}] = {self.any(d)}", lambda: f"{name}[{self.key(d)}] = {self.any(d)}", lambda: f"print(show({name}.pop({self.key(d)}, None)))",
                lambda: f"{name}.update({m('dict', d)})", lambda: f"print(show({name}.setdefault({self.key(d)}, {self.any(d)})))", lambda: f"if {name}: print(show({name}.popitem()))",
                lambda: f"for k in list({name})[:2]: del {name}[k]", lambda: f"{name}.clear()", lambda: f"print(show({name}[{self.key(d)}]))" if self.chance(0.3) else "pass",
            ])()
        elif kind == "set":
            change = self.pick([lambda: f"{name} = set({name})", lambda: f"{name} = {name} | {{{self.key(d)}}}", lambda: f"{name} = {name} - {{{self.key(d)}}}"])()
            if name not in self.scopes[-1]:
                change = f"print(len({name}))"
        else:
            change = self.pick([
                lambda: f"{name}.a = {self.any(d)}", lambda: f"{name}.b = {self.any(d)}", lambda: f"{name}.a, {name}.c = {self.any(d)}, {self.any(d)}",
                lambda: f"{self.pick(self.classes)}.total = {m('int', d)}", lambda: f"print({name}.total)", lambda: f"{name}.total += {m('int', d)}",
                lambda: f"print(show({name} {self.pick(['+', '-', '*', '<', '==', '>'])} {self.pick([m('int', d), name])}))",
                lambda: f"print(show({self.pick(['len', 'str', 'bool', 'abs', 'list', 'int', 'sum'])}({name})))" if self.chance(0.4) else f"print(bool({name}))",
            ])()
        return [change, self.show(name)]

    def loop(self, indent, depth):
        space = "    " * indent
        was_in_loop, self.in_loop = self.in_loop, True
        if self.chance(0.75):
            names = [self.new_name("any", "a")]
            source = self.iterable(1)
            if self.chance(0.2):
                names.append(self.new_name("any", "a"))
                source = f"enumerate({source})"
            lines = [f"{space}for {', '.join(names)} in {source}:"]
            # The body can add items to a list that the loop goes over.
            lines += [f"{space}    if len({name}) > 60: break" for name in self.visible("list") if name in source]
        else:
            self.names += 1
            name = f"n{self.names}"
            lines = [f"{space}{name} = 0", f"{space}while {name} < {self.random.randint(1, 4)} and {self.any(1)}:", f"{space}    {name} += 1"]
        self.add_names()
        lines += self.block(indent + 1, depth - 1)
        self.in_loop = was_in_loop
        if self.chance(0.25):
            lines += [f"{space}else:", *self.block(indent + 1, depth - 1)]
        return lines

    def block(self, indent, depth):
        self.add_names()
        # A name that only this block sets could be unset later.
        before = dict(self.scopes[-1])
        lines = []
        for _ in range(self.random.randint(1, 3)):
            lines += self.statement(indent, depth)
        self.scopes[-1] = before
        return lines

    def function(self, indent, depth):
        space = "    " * indent
        self.names += 1
        name = f"f{self.names}"
        self.add_names()
        parameters = [f"p{self.names}{letter}" for letter in "abcde"[:self.random.randrange(6)]]
        first, second = sorted(self.random.randrange(len(parameters) + 1) for _ in range(2))
        needed, optional, only_named = parameters[:first], parameters[first:second], parameters[second:]
        has_rest = self.chance(0.3)
        texts = needed + [f"{parameter}={self.make('int', 1)}" for parameter in optional]
        if has_rest:
            texts.append("*rest")
        elif only_named:
            texts.append("*")
        texts += only_named
        result = self.pick(["int", "str", "list"])
        captured = [name for name, kind in self.scopes[-1].items() if kind in ("int", "str", "list") and name[0] == "v"]
        self.scopes.append(dict.fromkeys(parameters, "int"))
        if has_rest:
            self.scopes[-1]["rest"] = "tuple"
        was_in_loop, self.in_loop = self.in_loop, False
        lines = [f"{space}def {name}({', '.join(texts)}):"]
        changed = self.pick(captured) if captured and self.chance(0.4) else None
        if changed:
            lines.append(f"{space}    {'nonlocal' if len(self.scopes) > 2 else 'global'} {changed}")
            lines.append(f"{space}    {changed} = cut({self.make(self.scopes[-2][changed], 1)})")
        for _ in range(self.random.randint(1, 3)):
            lines += self.statement(indent + 1, depth - 1)
        lines.append(f"{space}    return {self.make(result, 2)}")
        self.in_loop = was_in_loop
        self.scopes.pop()
        if indent == 0:
            self.functions[name] = result, (needed, optional, has_rest, only_named)
            return lines
        arguments = [self.make("int", 1) for _ in needed] + [f"{parameter}=1" for parameter in only_named]
        if self.chance(0.3):
            # The closures of a loop share its variables.
            lines.append(f"{space}print([show(f({', '.join(arguments)})) for f in [{name}, {name}]])")
            return lines
        return [*lines, f"{space}print(show({name}({', '.join(arguments)})))"]

    def new_class(self):
        self.names += 1
        name = f"C{self.names}"
        base = self.pick([*self.classes, "Box"])
        lines = [f"class {name}({base}):"]
        if self.chance(0.4):
            lines.append(f"    total = {self.make('int', 1)}")
        methods = {
            "__len__": "len(show(self))", "__bool__": "bool(self.a)", "__str__": "'str of ' + type(self).__name__", "__repr__": f"'<{name}>'",
            "__iter__": "iter([self.a, self.b])", "__index__": "3", "__int__": "4", "__float__": "1.5", "__abs__": "abs(self.a)",
            "__reversed__": "[self.b, self.a]", "__neg__": "-self.a", "__contains__": "other == self.a", "__getitem__": "[self.a, self.b][other]",
            "__format__": "'<' + other + '>'", "__iadd__": "self",
        }
        for special in self.random.sample(sorted(SPECIAL), self.random.randint(1, 6)):
            parameters = "self" if SPECIAL[special] == 1 else "self, other"
            default = self.pick(["(self.a, show(other))", "NotImplemented", "self.a", "type(self)(self.b, self.a)", "True"])
            lines.append(f"    def {special}({parameters}): return {methods.get(special, default)}")
        if self.chance(0.3):
            lines.append(f"    def __init__(self, *args, **named):\n        super().__init__(*args, **named)\n        self.b = {self.make('int', 1)}")
        self.classes.append(name)
        return lines

    def program(self):
        for _ in range(self.random.randrange(3)):
            self.lines += self.new_class()
        for kind in [*TYPES, "box"]:
            self.lines.append(f"{self.new_name(kind)} = {self.constant(kind)}")
            self.add_names()
        for _ in range(self.random.randint(4, 12)):
            self.lines += self.statement(0, 2)
        for kind in TYPES:
            self.lines += [self.show(name) for name in self.visible(kind)[:2]]
        return START + "\n".join(self.lines) + "\n"


def create(random):
    return Generator(random).program()
