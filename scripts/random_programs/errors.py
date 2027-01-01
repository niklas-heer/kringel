"""Small programs that end with a mistake: a wrong call, operation or statement.

There is no `try` yet, so a program can check only one error. That is why these programs are tiny
and there are many of them. A few calls that work come first, and the last one fails.

A program is about one place: a method, a function, an operator or a kind of statement. The names
of methods and functions come from CPython. So a new one is checked as soon as Kringel has it,
and until then its program only says "not supported yet". The places take turns, and so do three
ways to fail: a wrong number of arguments, a wrong type, and a wrong value.

CPython runs each line while this creates the program, so no line may need much time or memory.
"""
import ast
import builtins
import io
import random as random_module
import re
import types

START = '''\
def show(x): return sorted(x, key=repr) if type(x) in (set, frozenset) else x
def f(a, b=2, *, c=3): return a, b, c
class A:
    """Text."""
    k = 1
    def m(self, a=0): return a
'''
# Everything that is not named here is generated. test_random_programs.py checks that.
LEFT_OUT = {
    # Another result in each engine or each run.
    "id", "__sizeof__", "__hash__", "__dir__", "dir", "__getstate__", "__reduce__", "__reduce_ex__",
    # They need the keyboard, files, modules or code as text.
    "input", "open", "breakpoint", "compile", "eval", "exec", "help", "exit", "quit", "copyright", "credits", "license",
    "__import__", "__build_class__", "__loader__", "__spec__",
    # They show the whole program.
    "globals", "locals", "vars", "__globals__", "__builtins__", "__dict__", "__code__", "__closure__",
    # Calls of the class itself are among the functions. The other kinds of programs use the rest.
    "__new__", "__init__", "__class__", "__init_subclass__", "__subclasshook__", "__class_getitem__", "__subclasses__",
    "__prepare__", "__doc__", "__text_signature__", "__abstractmethods__",
    # Without an argument of the right type, CPython describes its own functions.
    "__self__", "__objclass__",
}
# Statements that match one of these are left out. The first ones are in docs/differences.md.
ACCEPTED = [
    r"show\(iter\('|^x = '.*\n.*__iter__|type\('.*__iter__",  # the name of the iterator of a string
    r"^x = (?!\[|\{'a': 1\}$|\{\}$|\{1: 2\}$).*\n(del x\[2\*\*70\]|x\[2\*\*70\] =)",  # asks for `__index__` first
]
# Mistakes of Kringel that are not fixed yet. Whoever fixes one removes its line here.
OPEN = [
    r"\.mapping\b",  # `{'a': 1}.keys().mapping` is empty
    r"A\.__dict__\n.*\.__(lt|le|gt|ge|eq|ne)__\(",  # a comparison of a mappingproxy gives no error
    r"type\(.*\)\.__(lt|le|gt|ge|eq|ne)__\(",  # these do not check the object
    r"type\(.*\)\.__getattribute__\(|^x = (int|A|type)\n.*__getattribute__",  # the number of arguments comes first
    r"type\(.*\)\.__\w+__\(.*nope=1",
    r"staticmethod\(len\).*\n?.*__get__\(.*None\)",  # must be "__get__(None, None) is invalid"
    r"type\('\w*', .*\bNone\b",  # the message must say "not None"
    r"__format__\(None",
    r"show\('\w*'\(.*\*\*(5|\[)",  # the message names `__build_class__`
    r"del x\.__annotations__",
    r"x\.__(itemsize|basicsize|flags|dictoffset|weakrefoffset)__ = ",  # no error
    r"^x = \[\]\.append\n.*__(eq|ne)__",  # is `NotImplemented` if the other one is a function
    r"\.mro\(.*nope|^x = type\n.*\.mro\(",  # the message names the class
    r"x\.__isabstractmethod__( =|$)",  # two texts for an attribute that cannot be changed
    r"x\.__doc__ = ",
    r"class B\((A, )?f\)",
    r"type\((True|False)\)\.__invert__",  # the message names the class that has the method
    r"x = type\n.*__instancecheck__",
    r"(\bint|\bA) \|=? |\|=? (int|A)\b|x = (int|A)\nx \|=",  # `int | None`
]
SKIPPED = re.compile("|".join(ACCEPTED + OPEN), re.MULTILINE)
RECEIVERS = {
    str: ["'a b c d'", "'a,b,,c'", "'Hello World'", "'aXbXc'", "' pad\\t'", "''", "'12'", "'é'", "'ß'", "'x\\ny\\r\\nz'", "'½'", "'٣'", "'A\\tb'", "'{} {a}'"],
    bytes: ["b'a b c d'", "b'a,b,,c'", "b''", "b'Hello'", "b'\\xff\\x00'", "b'aXbXc'", "b'12'", "b' x\\n'"],
    int: ["5", "0", "-7", "255", "2**70", "-2**63"],
    bool: ["True", "False"],
    float: ["1.5", "0.0", "-2.0", "1e300", "0.1", "float('inf')", "float('nan')"],
    list: ["[1, 2, 3]", "[]", "['b', 'a', 'b']", "[1, 'a']", "[[1], 2.5]"],
    tuple: ["(1, 2, 1)", "()", "('a',)"],
    dict: ["{'a': 1, 'b': 2}", "{}", "{1: [2]}"],
    set: ["{1, 2, 3}", "set()", "{'a', 'b'}", "{5}"],
    frozenset: ["frozenset({1, 2})", "frozenset()", "frozenset('a')"],
    range: ["range(5)", "range(0)", "range(10, 0, -3)"],
    slice: ["slice(1, 5)", "slice(None, None, -1)", "slice('a')"],
    object: ["object()"],
    type: ["int", "A", "type"],
    type(None): ["None"],
    type({}.keys()): ["{'a': 1, 'b': 2}.keys()", "{}.keys()"],
    type({}.values()): ["{'a': 1, 'b': 2}.values()"],
    type({}.items()): ["{'a': 1, 'b': 2}.items()", "{}.items()"],
    type(iter([])): ["iter([1, 2])"],
    enumerate: ["enumerate('ab')"], zip: ["zip('ab', [1, 2])"], map: ["map(str, [1, 2])"], filter: ["filter(None, [0, 1])"], reversed: ["reversed((1, 2))"],
    type(type.__dict__): ["A.__dict__"],
    property: ["property(len)", "property()"], staticmethod: ["staticmethod(len)"], classmethod: ["classmethod(len)"],
    types.FunctionType: ["f", "(lambda: 1)"], types.MethodType: ["A().m"], types.BuiltinFunctionType: ["len", "[].append"],
}
ANY = ["None", "True", "0", "1", "-1", "7", "2**70", "1.5", "''", "'a'", "'abc'", "b'a'", "[]", "[1, 2]", "[[]]", "()", "(1, 'a')", "{}", "{'a': 1}",
       "set()", "{1}", "frozenset({2})", "range(3)", "slice(1, 2)", "len", "int", "f", "A", "A()", "iter([1, 2])", "{'a': 1}.keys()", "..."]
POOLS = {
    "any": ANY,
    # The large numbers are too large for every list and string, so nothing reserves memory.
    "int": ["1", "0", "2", "-1", "3", "1", "-2", "5", "-9", "True", "2**63", "-2**70"],
    "small": ["1", "0", "2", "-1", "3", "5", "-3", "True"],
    "splits": ["1", "1", "2", "0", "-1", "3"],
    "number": ["0", "1", "-7", "3", "2**70", "1.5", "-0.0", "float('inf')", "float('nan')", "True"],
    "str": ["'a'", "'b'", "' '", "','", "'X'", "''", "'bX'", "'é'"],
    "bytes": ["b'a'", "b' '", "b','", "b'X'", "b''", "b'bX'", "97", "300"],
    "strs": ["'a'", "'H'", "''", "('a', 'H')", "()", "('x', 1)"],
    "bytes or more": ["b'a'", "b''", "(b'a', b'H')", "()", "(b'x', 1)"],
    "char": ["'*'", "' '", "'é'", "''", "'ab'"],
    "byte": ["b'*'", "b' '", "b''", "b'ab'"],
    "bool": ["True", "False", "0", "1"],
    "texts": ["['a', 'b']", "'ab'", "[]", "['a', 1]", "('x',)", "{'k': 1}", "[b'a']"],
    "bytes list": ["[b'a', b'b']", "[]", "[b'a', 1]", "['a']", "(b'x',)"],
    "items": ["[1, 2]", "[]", "'ab'", "(3,)", "{'k': 1}", "range(3)", "iter([2, 1])", "[2, 'a']", "[[1]]", "{7}", "[1.5, 0]"],
    "pairs": ["{'a': 1}", "[(1, 2)]", "[(1, 2), (3,)]", "['ab']", "['abc']", "[1]", "[([], 1)]", "[]", "5"],
    "key": ["'a'", "1", "'b'", "5", "2.0", "None", "(1, 2)", "[1]", "{}", "(1, [])"],
    "encoding": ["'utf-8'", "'ascii'", "'latin-1'", "'nope'", "'UTF8'"],
    "errors": ["'strict'", "'ignore'", "'replace'", "'nope'"],
    "order": ["'big'", "'little'", "'nope'", "''"],
    "table": ["{97: 'b'}", "{97: None}", "{98: 99}", "{97: 1.5}", "{97: -1}", "['x'] * 99", "str.maketrans('ab', 'xy')"],
    "byte table": ["bytes(range(256))", "None", "b'abc'"],
    "spec": ["''", "'5'", "'<6'", "'x'", "'.2f'", "'d'", "'s'", "'05'", "'q'", "'10.3'", "','", "'.'", "'^9s'", "'+'", "'=5'", "'%'", "'c'", "'.-1'", "',x'", "'#b'", "'z'"],
    "name": ["'k'", "'real'", "'nope'", "'m'", "'__class__'", "''", "'a b'"],
    "class": ["int", "str", "A", "(int, str)", "()", "(int, 5)", "object", "type"],
    "function": ["len", "str", "lambda x: x", "lambda: 1", "lambda x, y: y", "int", "None", "lambda x: -x"],
    "sequence": ["[1, 2]", "'ab'", "(1,)", "range(3)", "{'a': 1}", "A()"],
    "iterator": ["iter([1])", "iter([])", "iter('a')", "zip()", "map(int, 'x')", "enumerate('a')"],
    "text number": ["'12'", "'-3'", "' 7 '", "'1_0'", "'ff'", "'z'", "''", "'1.5'", "'1e5'", "'nan'", "'0x1f'", "b'12'", "1.5", "float('inf')", "float('nan')", "2**70", "'٣'", "'1__0'"],
    "base": ["10", "16", "2", "0", "36", "1", "37", "-1", "2**70"],
    "code": ["97", "0", "233", "-1", "0x110000", "2**70", "128512", "True"],
    "letter": ["'a'", "'é'", "b'a'", "''", "'ab'", "b'ab'"],
    "for bytes": ["3", "[1, 2]", "[1, 300]", "[-1]", "'a'", "b'a'", "-1", "['a']", "range(3)", "2**70", "0"],
    "bases": ["()", "(A,)", "(int, str)", "(1,)", "(bool,)", "(A, A)"],
    "namespace": ["{}", "{'x': 1}", "{1: 2}", "None"],
    "class name": ["'B'", "''", "1"],
    "hex": ["'61'", "'61 ff'", "'6'", "'zz'", "''", "'6 1'"],
}
# The arguments in order, and those that can have a name. Most calls give only some of them.
SEARCH = ["str", "int", "int"], {}
FUNCTIONS = {
    "abs": (["number"], {}), "all": (["items"], {}), "any": (["items"], {}), "ascii": (["any"], {}), "bin": (["int"], {}), "bool": (["any"], {}),
    "bytes": (["for bytes", "encoding", "errors"], {"encoding": "encoding"}), "callable": (["any"], {}), "chr": (["code"], {}),
    "classmethod": (["any"], {}), "delattr": (["any", "name"], {}), "dict": (["pairs"], {"a": "any", "k": "any"}), "divmod": (["number", "number"], {}),
    "enumerate": (["items", "int"], {"start": "int"}), "filter": (["function", "items"], {}), "float": (["text number"], {}), "format": (["any", "spec"], {}),
    "frozenset": (["items"], {}), "getattr": (["any", "name", "any"], {}), "hasattr": (["any", "name"], {}), "hash": (["number"], {}), "hex": (["int"], {}),
    "int": (["text number", "base"], {"base": "base"}), "isinstance": (["any", "class"], {}), "issubclass": (["class", "class"], {}),
    "iter": (["sequence", "any"], {}), "len": (["sequence"], {}), "list": (["items"], {}), "map": (["function", "items", "items"], {}),
    "max": (["items"], {"key": "function", "default": "any"}), "min": (["items"], {"key": "function", "default": "any"}), "next": (["iterator", "any"], {}),
    "object": ([], {}), "oct": (["int"], {}), "ord": (["letter"], {}), "pow": (["small", "small", "small"], {"mod": "small"}),
    "print": (["any", "any"], {"sep": "str", "end": "str", "flush": "bool"}), "property": (["function"], {"fget": "any"}), "range": (["int", "int", "int"], {}),
    "repr": (["any"], {}), "reversed": (["sequence"], {}), "round": (["number", "small"], {"ndigits": "small"}), "set": (["items"], {}),
    "setattr": (["any", "name", "any"], {}), "slice": (["any", "any", "any"], {}), "sorted": (["items"], {"key": "function", "reverse": "bool"}),
    "staticmethod": (["any"], {}), "str": (["any", "encoding", "errors"], {"encoding": "encoding"}), "sum": (["items", "any"], {"start": "number"}),
    "super": (["class", "any"], {}), "tuple": (["items"], {}), "type": (["class name", "bases", "namespace"], {}), "zip": (["items", "items"], {"strict": "bool"}),
}
METHODS = {
    str: {
        "count": SEARCH, "find": SEARCH, "index": SEARCH, "rfind": SEARCH, "rindex": SEARCH, "startswith": (["strs", "int", "int"], {}), "endswith": (["strs", "int", "int"], {}),
        "split": (["str", "splits"], {"sep": "str", "maxsplit": "splits"}), "rsplit": (["str", "splits"], {"sep": "str", "maxsplit": "splits"}),
        "splitlines": (["bool"], {"keepends": "bool"}), "partition": (["str"], {}), "rpartition": (["str"], {}), "replace": (["str", "str", "small"], {}),
        "strip": (["str"], {}), "lstrip": (["str"], {}), "rstrip": (["str"], {}), "center": (["int", "char"], {}), "ljust": (["int", "char"], {}), "rjust": (["int", "char"], {}),
        "zfill": (["int"], {}), "expandtabs": (["small"], {"tabsize": "small"}), "encode": (["encoding", "errors"], {"encoding": "encoding", "errors": "errors"}),
        "format": (["any", "any"], {"a": "any"}), "format_map": (["pairs"], {}), "join": (["texts"], {}), "translate": (["table"], {}),
        "maketrans": (["str", "str", "str"], {}), "removeprefix": (["str"], {}), "removesuffix": (["str"], {}),
    },
    bytes: {
        "startswith": (["bytes or more", "int", "int"], {}), "endswith": (["bytes or more", "int", "int"], {}), "center": (["int", "byte"], {}), "ljust": (["int", "byte"], {}),
        "rjust": (["int", "byte"], {}), "decode": (["encoding", "errors"], {"encoding": "encoding", "errors": "errors"}), "hex": (["str", "small"], {"sep": "char"}),
        "fromhex": (["hex"], {}), "join": (["bytes list"], {}), "translate": (["byte table", "bytes"], {"delete": "bytes"}), "maketrans": (["bytes", "bytes"], {}),
    },
    int: {"to_bytes": (["small", "order"], {"signed": "bool"}), "from_bytes": (["for bytes", "order"], {"signed": "bool"}), "__pow__": (["small", "small"], {})},
    float: {"fromhex": (["hex"], {}), "__pow__": (["small"], {})},
    list: {"append": (["any"], {}), "extend": (["items"], {}), "insert": (["int", "any"], {}), "remove": (["key"], {}), "pop": (["int"], {}),
           "index": (["key", "int", "int"], {}), "count": (["key"], {}), "sort": ([], {"key": "function", "reverse": "bool"})},
    tuple: {"index": (["key", "int", "int"], {}), "count": (["key"], {})},
    range: {"index": (["key"], {}), "count": (["key"], {})},
    dict: {"get": (["key", "any"], {}), "pop": (["key", "any"], {}), "setdefault": (["key", "any"], {}), "update": (["pairs"], {"a": "any"}),
           "fromkeys": (["items", "any"], {}), "__getitem__": (["key"], {})},
    slice: {"indices": (["int"], {})},
    property: {"getter": (["any"], {}), "setter": (["any"], {}), "deleter": (["any"], {})},
}
for name in ("add", "remove", "discard"):
    METHODS.setdefault(set, {})[name] = ["key"], {}
METHODS[bytes].update({name: ([{"str": "bytes"}.get(kind, kind) for kind in spec[0]], {"sep": "bytes"} if "split" in name else {})
                       for name, spec in METHODS[str].items() if name not in METHODS[bytes] and hasattr(bytes, name)})
# What a method with two underscores gets. All others get nothing or any value.
SPECIAL = {
    "__getitem__": ["int"], "__setitem__": ["int", "any"], "__delitem__": ["int"], "__format__": ["spec"], "__getattribute__": ["name"],
    "__setattr__": ["name", "any"], "__delattr__": ["name"], "__round__": ["small"], "__get__": ["any", "any"], "__set__": ["any", "any"], "__delete__": ["any"],
    "__call__": ["any"], "__instancecheck__": ["any"], "__subclasscheck__": ["any"], "__lshift__": ["small"], "__rshift__": ["small"], "__mul__": ["small"],
    "__rmul__": ["small"], "__imul__": ["small"], "__set_name__": ["any", "any"], "__setstate__": ["small"],
}
BINARY = "add sub mul truediv floordiv mod divmod and or xor lshift rshift pow".split()
BINARY = {f"__{start}{name}__" for start in ("", "r", "i") for name in BINARY}
WITH_ANY = BINARY | {"__lt__", "__le__", "__gt__", "__ge__", "__eq__", "__ne__", "__contains__"}
# A large number here needs much time or memory.
GROWS = ("pow", "lshift")
SMALL = ["5", "0", "-1", "3", "1.5", "0.0", "True", "'a'", "None", "[1]", "-2.5"]


class Place:
    """Something that can fail. `make` returns a statement or several lines."""

    def __init__(self, name, make):
        self.name, self.make = name, make


def arguments(random, spec, way, receiver="0"):
    """Random arguments. `way` is how the call should fail, but the others also fail sometimes."""
    kinds, named = spec
    count = len(kinds) if random.random() < 0.4 else random.randint(0 if random.random() < 0.3 else min(1, len(kinds)), len(kinds))
    given = [random.choice(POOLS[kind]) for kind in kinds[:count]]
    if given and kinds[0] in ("str", "bytes") and receiver[0] in "'b" and random.random() < 0.6:
        # Something that is in the text, so that searching and splitting do something.
        text = ast.literal_eval(receiver)
        often = [part for part in (text[start:start + 1] for start in range(len(text))) if text.count(part) > 1]
        start = random.randrange(len(text) + 1)
        given[0] = repr(random.choice(often) if often and random.random() < 0.6 else text[start:start + random.choice([1, 2])])
    if way == "type" and given:
        given[random.randrange(len(given))] = random.choice(ANY)
    if way == "count" and random.random() < 0.6:
        given = given[:-1] if given and random.random() < 0.4 else given + [random.choice(ANY)] * random.randint(1, 3)
    texts = list(given)
    for name, kind in named.items():
        if random.random() < 0.25:
            texts.append(f"{name}={random.choice(ANY if way == 'type' and random.random() < 0.4 else POOLS[kind])}")
    if way == "count" and random.random() < 0.3:
        texts.append("nope=1")
    return ", ".join(texts)


def function_place(name):
    spec = FUNCTIONS.get(name, (["any"], {}))

    def make(random, way):
        text = f"{name}({arguments(random, spec, way)})"
        if name == "hash":
            return f"print(type({text}))"
        if name == "print":
            return text
        # Without a loop over them, these do nothing.
        if name in ("map", "filter", "zip", "enumerate", "reversed") and random.random() < 0.7:
            text = f"list({text})"
        return f"print(show({text}))"

    return Place(name, make)


def specification(owner, name):
    if found := METHODS.get(owner, {}).get(name) or METHODS.get(owner.__base__, {}).get(name):
        return found
    if name in SPECIAL:
        return SPECIAL[name], {}
    if name in WITH_ANY:
        return ["any"], {}
    if owner in (set, frozenset) and name not in ("clear", "copy", "pop"):
        return ["items"], {}
    return [], {}


def method_place(owner, name):
    spec = specification(owner, name)
    receivers = RECEIVERS[owner]
    is_method = callable(getattr(owner, name, None))
    if owner is set and name == "pop":
        # Which item it takes depends on the order.
        receivers = ["set()", "{5}", "{'a'}"]

    def make(random, way):
        # The first ones are the most useful.
        receiver = random.choice(receivers[:4] if random.random() < 0.5 else receivers)
        given = arguments(random, spec, way, receiver)
        if any(part in name for part in GROWS):
            receiver, given = random.choice(SMALL[:4] if owner is int else ["1.5", "-2.0"]), random.choice(SMALL)
        if not is_method:
            return f"x = {receiver}\n" + random.choice([f"print(x.{name})", f"x.{name} = {random.choice(ANY)}", f"del x.{name}"])
        if random.random() < (0.5 if way == "type" and not spec[0] else 0.1):
            # Through the class, often with a wrong object.
            wrong = random.choice(ANY) if random.random() < 0.7 else receiver
            if not any(part in name for part in GROWS):
                return f"print(show(type({receiver}).{name}({wrong}{', ' if given else ''}{given})))"
        return f"x = {receiver}\nprint(show(x.{name}({given})), show(x))"

    return Place(f"{owner.__name__}.{name}", make)


def operator_place(operator):
    def make(random, way):
        pool = SMALL if operator in ("**", "<<", ">>") else ANY
        left, right = random.choice(pool), random.choice(pool)
        if way == "value":
            # The same type on both sides, so that more of them work.
            values = random.choice([["5", "0", "-3", "1.5", "0.0", "True"], ["'a'", "'%d'", "'%s %s'", "''", "3", "(1, 2)"], ["[1]", "[]", "2", "[[]]"], ["{1}", "set()", "frozenset({1})"],
                                    ["{'a': 1}", "{}", "{'b': 2}"], ["(1,)", "()", "-1", "('a', 2)"], ["b'a'", "b''", "2"]])
            if pool is ANY:
                left, right = random.choice(values), random.choice(values)
        if operator.endswith("=") and operator not in ("==", "!=", "<=", ">="):
            return f"x = {left}\nx {operator} {right}\nprint(show(x))"
        if operator in ("-", "+", "~", "not ") and random.random() < 0.15:
            return f"print({operator}{left})"
        return f"print(show({left} {operator} {right}))"

    return Place(operator, make)


def unary(random, way):
    return f"print({random.choice(['-', '+', '~', 'not '])}({random.choice(ANY)}))"


def unpack(random, way):
    targets = random.choice(["a", "a, b", "a, b, c", "a, *b", "*a, b", "a, *b, c", "a, (b, c)", "[a, b]", "a, b, c, *d"])
    if random.random() < 0.25:
        return f"for {targets} in {random.choice(['[1]', '[(1, 2)]', repr(['abc', 'ab']), '{1: 2}', '5', '[(1, (2, 3))]', '[[1, 2, 3], [4]]'])}: print(a)"
    return f"{targets}{',' if targets == 'a' else ''} = {random.choice([*ANY, '(1, 2)', '[1, (2, 3)]', repr('ab'), repr('abcd'), '(1, 2, 3)'])}\nprint(a)"


def call(random, way):
    given = random.choice(["", "1", "1, 2", "1, 2, 3", "1, c=4", "b=2", "1, a=1", "1, d=5", "*[1, 2]", "*[1, 2, 3, 4]", "*5", "**{'a': 1}", "**{'a': 1, 'c': 2}", "1, **{'a': 1}", "**5",
                           "**{1: 2}", "*None", "**{'x': 1}", "1, **{'c': 1}, c=2", "*'a'", "c=1", "**[1]"])
    called = random.choice(["f", "f", "f", "A", "A()", "A().m", "A.m", "(lambda: 1)", "(lambda *x: x)", "(lambda **x: x)", "(lambda a, /, b: a)", random.choice(ANY)])
    return f"print(show({called}({given})))"


def subscript(random, way):
    value = random.choice([*ANY, "[1, 2, 3]", "'abc'", "(1, 2)", "b'ab'", "{1: 2}", "range(4)"])
    key = random.choice([*ANY[:14], "0", "1", "-3", "2", "-4", "1:", ":2", "::0", "::-1", "'a':", "1.5:2", "::2", "None:None", "5:2:-1", "2**70:", "1, 2", "(1,)"])
    action = random.choice(["print(x[{}])", "print(x[{}])", "x[{}] = 5", "x[{}] = [5]", "x[{}] = 'ab'", "del x[{}]", "x[{}] += 1"])
    return f"x = {value}\n{action.format(key)}\nprint(show(x))"


def attribute(random, way):
    name = random.choice(["k", "nope", "m", "real", "append", "__name__", "__class__", "__doc__", "__len__", "__dict__"])
    value = random.choice(ANY)
    action = random.choice([f"x.{name}", f"x.{name}", f"x.{name} = 1", f"del x.{name}", f"x.{name} += 1"])
    if name in ("__dict__", "__doc__", "__class__") or value == "...":
        return f"x = {value}\nx.{name} = 1" if name != "__dict__" else f"x = {value}\nx.nope.__dict__"
    return f"x = {value}\n{action if '=' in action or 'del' in action else f'print({action} is None)'}"


def change_in_loop(random, way):
    return random.choice([
        "x = {1: 2, 3: 4}\nfor k in x: x[k + 9] = 1", "x = {1: 2, 3: 4}\nfor k in x: del x[k]", "x = {1: 2, 3: 4}\nfor k in x.items(): x.clear()",
        "x = {1: 2}\nfor k in x.values(): x[k] = 1; print(k)", "x = {1: 2, 3: 4}\nfor k in x: x.pop(3, 0); print(k)", "x = {1: 2}\nprint([x.update({k + 1: 0}) for k in x])",
        "x = {1, 2}\nfor k in x: x.add(9)", "x = {1, 2}\nfor k in x: x.clear()", "x = {1}\nprint([x.add(5) for k in x])", "x = [1, 2]\nfor k in x: x.pop(); print(k)",
        "x = {1: 2, 3: 4}\nfor k in x: x[k] = 0\nprint(x)", "x = {1: 2}\ni = iter(x)\nx[2] = 3\nnext(i)", "x = {1}\ni = iter(x)\nx.add(2)\nprint(list(i))",
        "x = {1: 2}\ni = reversed(x)\nx[5] = 3\nprint(list(i))",
    ])


def names(random, way):
    return random.choice([
        "print(nope)", "nope += 1", "del nope", "def g(): print(u); u = 1\ng()", "def g():\n    del u\n    u = 1\ng()", "def g():\n    global u\n    u += 1\ng()",
        "def g():\n    v = 1\n    def h(): return v\n    del v\n    return h()\ng()", "class B:\n    x = nope", "print([nope for i in [1]])", "x = 1\ndel x\nprint(x)",
        "def g(a=nope): pass", "@nope\ndef g(): pass", "class B(nope): pass", "assert nope", "f.nope", "A.nope", "A().nope", "A.nope()", "del A.nope", "del A().k",
    ])


def same_instruction(random, way):
    """An instruction remembers what it has found in a class. This changes the class in between."""
    values = ["1", "2", "'v'", "property(lambda self: 3)", "lambda *x: len(x)", "len", "staticmethod(lambda *x: 5)", "classmethod(lambda c: c.__name__)", "[4]"]
    name = random.choice("kkmn")
    lines = ["class B(A):", f"    {name if random.random() < 0.8 else 'k'} = {random.choice(values)}", "class C(B): pass", "x = C()"]
    lines.append(f"def g(): return {random.choice(['x.{}', 'x.{}', 'x.{}', 'x.{}()', 'x.{}()', 'x.{}()', 'C.{}', 'B.{}', 'B().{}']).format(name)}")
    shown = "print(type(g()), g() if type(g()) in (int, str, list) else 0)"
    lines.append(shown)
    if random.random() < 0.4:
        lines += [f"del B.{name}", shown]
    for _ in range(random.randint(1, 4)):
        owner = random.choice("AABBBCCx")
        lines.append(random.choice([f"{owner}.{name} = {random.choice(values)}", f"if '{name}' in {owner}.__dict__: del {owner}.{name}", f"del {owner}.{name}"]))
        lines.append(shown)
    return "\n".join(lines)


def assertion(random, way):
    message = random.choice(["", f", {random.choice(ANY)}", ", 'text'", ", ('a', 1)"])
    return f"assert {random.choice(['False', '0', '[]', repr(''), 'None', '1', '{}', '1 < 0'])}{message}"


def text_format(random, way):
    value = random.choice(["5", "-3", "1.5", "'ab'", "True", "None", "[1]", "2**70", "float('inf')", "A", "{}", "b'a'", "(1,)"])
    kind = random.randrange(4)
    if kind == 0:
        return f"print(format({value}, {random.choice(POOLS['spec'])}))"
    if kind == 1:
        spec = random.choice(POOLS["spec"])[1:-1]
        return f"x = {value}\nprint(f'{{x{random.choice(['', '', '!r', '!s', '!a'])}:{spec}}}')"
    if kind == 2:
        text = random.choice(["%d", "%s", "%r", "%x", "%5.1f", "%c", "%", "%q", "%(a)s", "%(a)d %(b)s", "%d %d", "%%", "a", "%*d", "%-5s|", "%05d", "%i", "%e", "%o", "%.3s", "%(a", "%5", "%+d"])
        return f"x = {random.choice([value, '(1, 2)', '()', '{' + repr('a') + ': 1}', '(3, ' + value + ')', '(' + value + ',)'])}\nprint({text!r} % x)"
    text = random.choice(["{}", "{0}", "{1}", "{a}", "{} {}", "{0} {}", "{} {0}", "{", "}", "{{}}", "{0.real}", "{0.nope}", "{0[0]}", "{0[a]}", "{!r}", "{!x}", "{:>5}", "{:{}}", "{0", "{a.b}", "{!}", "{:q}", "{0[}", "{.}"])
    return f"print({text!r}.format({random.choice([value, '', value + ', 1', 'a=' + value, '*[1, 2]'])}))"


def display(random, way):
    value, other = random.choice(ANY), random.choice(ANY)
    return random.choice([
        f"print(show({{{value}}}))", f"print({{{value}: 1}})", f"print([*{value}])", f"print((*{value}, 1))", f"print({{**{value}}})", f"print(show({{*{value}}}))",
        f"print([x for x in {value}])", f"print({{x: 1 for x in {value}}})", f"print([x for x in {value} if x < {other}])", f"for x in {value}: print(x)",
        f"print(f(*{value}))", f"print(f(**{value}))", f"print(1 if {value} else 2, {value} and {other})", f"print({value} is {other}, {value} is not None)",
        f"print({value} < {other} < {value})",
    ])


def new_class(random, way):
    value = random.choice(ANY)
    return random.choice([
        f"class B({value}): pass\nprint(B)", f"class B(A, {value}): pass\nprint(B)", f"class B(metaclass={value}): pass\nprint(B)", f"class B(A, nope={value}): pass",
        f"class B:\n    __slots__ = {random.choice([value, repr('a'), repr(['a', 'b']), repr(['a', 'a b']), '[1]', repr(('__dict__',))])}\nb = B()\nb.a = 1\nprint(b.a)\nb.c = 1",
        "class B(A, object): pass\nprint(B)", "class B(object, A): pass", "class B(A, A): pass", "class B(bool): pass", "class B(int, str): pass", "class B:\n    a = 1\n    __slots__ = ['a']",
        f"class B:\n    def __init__(self, a): return a\nprint(B({value}))", f"class B:\n    def __new__(cls, *a): return a\nprint(B({value}))",
        f"class B:\n    def __len__(self): return {value}\nprint(len(B()))", f"class B:\n    def __bool__(self): return {value}\nprint(not B())",
        f"class B:\n    def __repr__(self): return {value}\nprint(repr(B()))", f"class B:\n    def __str__(self): return {value}\nprint(str(B()))",
        f"class B:\n    def __iter__(self): return {value}\nprint(list(B()))", f"class B:\n    def __index__(self): return {value}\nprint([1, 2, 3][B()])",
        f"class B:\n    def __hash__(self): return {value}\nprint(type(hash(B())))", "class B:\n    def __eq__(self, o): return True\nprint({B(): 1})", f"class B:\n    __hash__ = None\nprint(len({{B(), {value}}}))",
        f"class B:\n    def __format__(self, s): return {value}\nprint(f'{{B():5}}')", f"class B:\n    def __contains__(self, o): return {value}\nprint(1 in B())",
        f"class B:\n    def __int__(self): return {value}\nprint(int(B()))", f"class B:\n    def __float__(self): return {value}\nprint(float(B()))",
        f"class B:\n    def g(self): return super().{random.choice(['g()', 'nope', '__len__()', '__init__(1)', '__str__ is None'])}\nprint(B().g())", "class B(A):\n    def m(self, a): return super().m(a, a)\nB().m(1)",
        "class B:\n    @property\n    def p(self): return self.q\nprint(B().p)", "class B:\n    @property\n    def p(self): return 1\nB().p = 2", "class B:\n    @property\n    def p(self): return 1\ndel B().p",
        f"print(type('B', {random.choice(POOLS['bases'])}, {random.choice(POOLS['namespace'])}))",
    ])


def slices(random, way):
    target = random.choice(["[1, 2, 3]", "[]", "[1, 2, 3, 4]", "'abc'", "(1, 2)", "b'abc'", "range(5)"])
    part = ":".join(random.choice(["", "1", "-1", "0", "2", "9", "-9", "None", "'a'", "1.5", "2**70", "-2**70"]) for _ in range(random.choice([2, 2, 3])))
    return f"x = {target}\n" + random.choice([f"print(x[{part}])", f"x[{part}] = {random.choice(POOLS['items'] + ['5', 'None', 'x'])}\nprint(x)", f"del x[{part}]\nprint(x)"])


OPERATORS = "+ - * / // % @ & | ^ ** << >> == != < <= > >= in is += -= *= /= //= %= &= |= ^= ".split()
OPERATORS += ["not in", "<", "+", "|", "-", "%", "&"]
STATEMENTS = [same_instruction] * 10 + [unary, unpack, unpack, call, call, call, call, subscript, subscript, subscript, attribute, attribute, attribute, change_in_loop, change_in_loop, change_in_loop, names, names, names,
              assertion, text_format, text_format, text_format, text_format, text_format, display, display, display, new_class, new_class, new_class, new_class, new_class, slices, slices]


def function_names():
    return [name for name in dir(builtins) if callable(getattr(builtins, name)) and name not in LEFT_OUT
            and not (isinstance(getattr(builtins, name), type) and issubclass(getattr(builtins, name), BaseException))]


def method_names(owner):
    """Without the methods that are the same as those of `object`."""
    own = [name for name in dir(owner) if owner is object or name not in dir(object) or getattr(owner, name, None) is not getattr(object, name, None)]
    return [name for name in own if name not in LEFT_OUT]


def all_places():
    places = [function_place(name) for name in function_names()] + [operator_place(operator) for operator in OPERATORS]
    places += [Place(make.__name__, make) for make in STATEMENTS]
    for owner in RECEIVERS:
        special = []
        for name in method_names(owner):
            (special if name.startswith("__") or owner is bool else places).append(method_place(owner, name))
        places += [Place("/".join(place.name for place in part), one_of(part)) for part in (special[start::4] for start in range(4)) if part]
    # Neighbours are similar, and a short run must see all kinds of places.
    random_module.Random(0).shuffle(places)
    return places


def one_of(places):
    return lambda random, way: random.choice(places).make(random, way)


PLACES = all_places()
WAYS = ["value", "type", "value", "count"]
CODE = compile(START, "start", "exec")


def quiet_print(*values, **named):
    print(*values, **{"file": io.StringIO(), **named})


def error_of(source, names):
    """The class and the message without numbers, or None."""
    try:
        exec(source, names)
    except Exception as error:
        return type(error).__name__, re.sub(r"\d+|0x\w+", "", str(error))
    return None


def create(random, index):
    turn = index // len(PLACES)
    place, way = PLACES[index % len(PLACES)], WAYS[turn % len(WAYS)]
    names = {"print": quiet_print, "__name__": "__main__"}
    exec(CODE, names)
    right, wrong = [], {}
    for _ in range(40 if way == "value" else 8):
        source = place.make(random, way)
        if SKIPPED.search(source):
            continue
        error = error_of(source, names)
        if error is None:
            if source not in right and len(right) < 10:
                right.append(source)
        elif error[0] != "SyntaxError":
            wrong.setdefault(error, source)
    # Each turn takes another error. A wrong type has its own turns.
    errors = sorted(error for error in wrong if way != "value" or error[0] != "TypeError") or sorted(wrong)
    last = wrong[errors[turn // 2 % len(errors)]] if errors else "print(nope)"
    program = START + "\n".join([*right, last]) + "\n"
    # An earlier line can change something so that the last one works.
    return program if error_of(program, {"print": quiet_print, "__name__": "__main__"}) else program + "print(nope)\n"
