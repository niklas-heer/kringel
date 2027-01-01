"""Special methods that Python finds through a `__get__` which creates garbage.

Python looks up `x[i]` in the class of `x`. If `__getitem__` is not a function there but an object
with `__get__`, that method runs first, and only then the call gets `i`. All numbers here are too
large for a value without an object. So if the engine does not keep `i` while `__get__` runs, a
collection frees it.

Each class has some special methods, and most of them are such objects. The statements use every
operation that can call them, with numbers that nothing else holds.

A program with a set is only for memory, because the order of a set decides which methods run.
`bool((N, A) < (N, B))` instead of `(N, A) < (N, B)`: if `__lt__` of an item returns another object,
Kringel only returns its truth value.
"""

START = '''\
BIG = 1 << 62
STEPS = 0
def junk(): return [str(i) * 30 for i in range(40)]
class Call:
    def __init__(self, function, owner): self.function, self.owner = function, owner
    def __call__(self, *arguments):
        junk()
        return self.function(self.owner, *arguments)
class Found:
    """Creates garbage before the call, and the object for the call only then."""
    def __init__(self, function): self.function = function
    def __get__(self, owner, kind=None):
        junk()
        return Call(self.function, owner)
class CallFound(Call): __call__ = Found(lambda self, *arguments: self.function(self.owner, *arguments))
class FoundTwice(Found):
    """Here the object for the call has such a method too."""
    def __get__(self, owner, kind=None): return CallFound(self.function, owner)
class GetCalled(Found):
    """Python does not bind `__get__` itself, so this one can be any object that can be called."""
    __get__ = Call(lambda nothing, self, owner, kind=None: Call(self.function, owner), None)
class Method(Found):
    """Returns a method, which is no function either."""
    def __get__(self, owner, kind=None):
        junk()
        return Call(self.function, owner).__call__
def say(result, *values):
    print("  called with", *[show(value) for value in values])
    return result
def show(x):
    if isinstance(x, (list, tuple)): return f"{type(x).__name__}({', '.join([show(y) for y in x[:9]])})"
    if isinstance(x, (X, D)): return f"{type(x).__name__}-{x.n}"
    return repr(x)
def at(k):
    """Returns the position, and ends an iteration soon."""
    return [k][1 if isinstance(k, int) and 3 < k < 99 else 0]
def step(value):
    """Returns the value, but every fifth call ends an iteration."""
    global STEPS
    STEPS += 1
    return value if STEPS % 5 else next(iter(()))
def number(x): return x.n if isinstance(x, X) else x if isinstance(x, int) else 7
def p(*values): print(*[show(value) for value in values])
def first(items, count=4):
    iterator = iter(items)
    return [next(iterator, None) for i in range(count)]
class X:
    def __init__(self, n=0): self.n = n
class S(str):
    def __hash__(self):
        junk()
        return str.__hash__(self)
    def __eq__(self, other):
        junk()
        return str.__eq__(self, other)
class Named:
    def __set_name__(self, owner, name):
        junk()
        self.owner_name = (owner.__name__, name)
class Meta(type):
    @classmethod
    def __prepare__(mcls, name, bases, **kw):
        junk()
        return {"prepared": BIG + 7}
class MetaBase(metaclass=Meta):
    def __init_subclass__(cls, **kw):
        junk()
        cls.sub_kw = list(kw.items())
def make_sub(v):
    class Sub(MetaBase, tag=v):
        item = Named()
    return (Sub.prepared, Sub.item.owner_name, Sub.sub_kw)
class MutKey:
    def __init__(self, k, target, add_key):
        self.k, self.target, self.add_key = k, target, add_key
    def __hash__(self):
        junk()
        if isinstance(self.target, dict):
            self.target[self.add_key] = self.k
        else:
            self.target.add(self.add_key)
        return self.k
    def __eq__(self, other):
        junk()
        if isinstance(self.target, dict):
            self.target.pop("drop", None)
        else:
            self.target.discard("drop")
        return isinstance(other, MutKey) and self.k == other.k
'''

# N is a new large number.
METHODS = {
    "__getitem__": [
        "lambda self, k: say(at(k), self, k)",
        "lambda self, k: say(self.n + at(k), k)",
        "lambda self, k: say((at(k), N), k)",
    ],
    "__setitem__": ["lambda self, k, v: say(None, self, k, v)"],
    "__delitem__": ["lambda self, k: say(None, self, k)"],
    "__contains__": ["lambda self, k: say(k == N, self, k)", "lambda self, k: say(N, k)"],
    "__len__": ["lambda self: N", "lambda self: say(N + 1, self)", "lambda self: X(N)"],
    "__iter__": ["lambda self: iter([N, N, self.n])", "lambda self: iter(range(N, N + 3))", "lambda self: self"],
    "__next__": ["lambda self: say(step(self.n + N), self)"],
    "__reversed__": ["lambda self: say(iter([N, N]), self)"],
    "__call__": ["lambda self, *a: say(a, self, *a)", "lambda self, *a: N"],
    "__index__": ["lambda self: self.n", "lambda self: N", "lambda self: 3"],
    "__int__": ["lambda self: N"],
    "__float__": ["lambda self: say(1.5, self)"],
    "__bool__": ["lambda self: say(True, self)", "lambda self: self.n > N"],
    "__hash__": ["lambda self: self.n", "lambda self: N", "lambda self: 5"],
    "__repr__": ["lambda self: say('r' * 50, self)", "lambda self: f'<{self.n}>'"],
    "__str__": ["lambda self: str(N)"],
    "__format__": ["lambda self, spec: say(spec * 9, self, spec)", "lambda self, spec: str(N) + spec"],
    "__round__": ["lambda self, *a: say(N, self, *a)", "lambda self, *a: a"],
    "__bytes__": ["lambda self: b'bytes' * 30"],
    "__neg__": ["lambda self: X(-self.n)"],
    "__abs__": ["lambda self: say(N, self)"],
    "__invert__": ["lambda self: N"],
    "__get__": ["lambda self, owner, kind: say(N, self, owner)"],
    "__set__": ["lambda self, owner, value: say(None, self, owner, value)"],
    "__getattr__": ["lambda self, name: say(N, name)", "lambda self, name: name * 9"],
    "__class_getitem__": ["lambda self, k: say(N, k)"],
    "extra": ["lambda self, *a: say(N, *a)", "lambda self, *a: a"],
}
BINARY = ["add", "sub", "mul", "floordiv", "mod", "divmod", "pow", "and", "or", "xor", "lshift", "rshift", "truediv"]
for name in BINARY:
    for prefix in ("", "r", "i"):
        if name != "divmod" or prefix != "i":
            METHODS[f"__{prefix}{name}__"] = [
                "lambda self, other, *m: say(NotImplemented, self, other, *m)",
                "lambda self, other, *m: say(N, self, other, *m)",
                "lambda self, other, *m: X(number(other))",
            ]
for name, operator in {"eq": "==", "ne": "!=", "lt": "<", "gt": ">", "le": "<=", "ge": ">="}.items():
    METHODS[f"__{name}__"] = [
        f"lambda self, other: say(self.n {operator} number(other), self, other)",
        # CPython calls `__lt__` twice for this when it sorts, so nothing prints it.
        "lambda self, other: NotImplemented",
        "lambda self, other: N",
    ]

# A, B and C are objects of these classes, E is one of them or a number, N a new large number.
# F is a function or an object, and K the class of A.
STATEMENTS = """
p(first(reversed(A)))
p(next(reversed(A)))
for value in reversed(A): p(value); break
p(first(A))
p(list(A))
p(A[N], A[N])
p(A[N:N], A[E])
p(A[N, E])
A[N] = N
A[N:N] = [N, N]
A[E] += N
del A[N]
p(N in A, E in A)
p(N not in A)
p(E in [N, A, B])
p(A in (N, B, C))
p([N, A, B].index(B), (N, A, B).count(E))
L = [N, A, B, N]; L.remove(E); p(len(L))
p(len(A))
p(bool(A), not A, 1 if A else 2)
p(A OP N, N OP A)
p(A OP B)
p(A OP N OP N)
V = A; V OP= N; p(V)
V = N; V OP= A; p(V)
V = A; V OP= B; p(V)
p([N, N] + [A] * 2, [A, N] * E)
p(A == N, N == A, A != E)
p(A < N, N < A, A <= B)
p(A > B, A >= E)
p(A < B < C)
p([N, A] == [N, B], bool((N, A, N) < (N, B, N)))
p(bool([A, N] > [B, N]), {N: A} == {N: B})
p(slice(N, A) == slice(N, B), bool(slice(N, A, N) < slice(N, E, N)))
p(format(A, str(N)))
p(f"{A:{N}}", f"{N}{A}{A!r:>70}")
p(f"{A}{N}")
p(str(A), repr(A))
p(str([N, A, N]), f"{(N, A)}")
p(sorted([N, N + 1, N], key=F))
p(sorted([A, B, C]))
p(sorted([A, B, N, C], reverse=True))
p(sorted([C, A, B], key=lambda x: (N, x)))
L = [C, B, A]; L.sort(); p(L)
p(max(A, B, C), min([N, A, B]))
p(max([A, B], key=F), min(N, N, key=F))
p(max([], default=N), sum([A, B], N), sum([N, N, E]))
p(divmod(A, N), divmod(N, A))
p(divmod(A, B))
p(pow(A, N), pow(N, A))
p(pow(A, N, N))
p(pow(N, A, N))
p(round(A, N), round(A))
p(hash(A) == hash(A), hash((N, A)) == hash((N, A)))
p({A: N, B: N, C: N}[A])
M = {N: N, A: N}; M[B] = N; p(M.get(C, N), len(M), M.pop(A, N), M.setdefault(C, N))
M = {A: N}; p(A in M, N in M, B in M)
M = {A: N} | {B: N}; M.update([(C, N), (N, E)]); p(len(M))
S = {A, B, N}; p(C in S, len(S), len(S | {N, C}), len(S & {N, A}), len(S - {B}), len(S ^ {C}))
S = {A}; S.add(B); S.discard(C); p(len(S), {A, N} == {B, N}, {A} <= {A, N})
p(dict.fromkeys([N, N], A))
p(list(map(F, [N, N], [N, A, B])))
p(list(map(A, [N, N])))
p(list(filter(F, [N, A, N])), first(filter(A, [N, N])))
p(first(zip(A, [N, N], [A, B])))
p(first(enumerate(A, N)), list(enumerate([A, N], N)))
p(first(iter(A, N)))
p(first(iter(lambda: N, A)))
p(next(A), next(iter(A), N))
p(any([A, B]), all([A, N]))
p(A(N), A(N, N, E))
p(A(*[N, N]), F(N, E))
p(A.extra(N), A.extra(N, N))
p(A.missing, getattr(A, "other", N), hasattr(A, "other"))
p(getattr(A, S("missing"), N), hasattr(A, S("other")), getattr(A, S("n"), N))
A.stored = N; p(A.stored)
setattr(A, "stored", N + 1); p(getattr(A, "stored"))
del A.stored
setattr(A, S("stored"), N); p(getattr(A, S("stored"))); delattr(A, S("stored"))
p(make_sub(N))
MD = {"drop": 0}; MK = MutKey(1, MD, N); MD[MK] = N; p(MD.get(MutKey(1, MD, N + 1)), len(MD), "drop" in MD)
MS = {"drop"}; SK = MutKey(1, MS, N); MS.add(SK); p(MutKey(1, MS, N + 1) in MS, len(MS), "drop" in MS)
p(K[N], K[N, N])
p(K(N), K(N + 1).n)
p(range(N, N + 9)[E], range(A, N + 9))
p([1, 2, 3, 4, 5][A], "abcdef"[A:N], (1, 2, 3, 4)[E])
p("ab" * E, [N] * A)
p(int(A), float(A))
p(-A, ~A, abs(A))
p(bytes(A)[:9], str(N).join([str(A), str(N)]))
p(N if A else E, A and N, A or N)
p(G[N], G[E])
p(len(G), N in G, G.get(N, A))
print(A, N, B, sep=str(N), end=f"{N}\\n")
L = [*A, N]; p(L, [N, *first(A)])
V, *W = A; p(V, W)
p(tuple(A), F(*A))
p([N + number(y) for y in first(A)], {N: y for y in first(B)})
p(isinstance(A, K), isinstance(N, (int, K)), callable(A))
""".strip().split("\n")


class Generator:
    def __init__(self, random):
        self.random = random

    def chance(self, probability):
        return self.random.random() < probability

    def fill(self, text):
        """Replaces the names in capital letters."""
        words = []
        operator = self.random.choice(["+", "-", "*", "//", "%", "**", "&", "|", "^", "<<", ">>", "/"])
        if operator in ("**", "<<"):
            # With two large numbers, these would never end.
            text = text.replace("A OP N OP N", "A OP N").replace("N OP", "3 OP")
        text = text.replace("OP", operator)
        for part in split_names(text):
            if part == "N":
                part = f"(BIG + {self.random.randint(0, 9)})"
            elif part in ("A", "B", "C"):
                part = self.random.choice("abc") if self.chance(0.1) else part.lower()
            elif part == "E":
                part = self.random.choice(["a", "b", "c", f"(BIG + {self.random.randint(0, 9)})", "3"])
            elif part == "F":
                part = self.random.choice(["a", "b.extra", "show", "(lambda *v: (junk(), v)[1])", "x_class", "bool"])
            elif part == "K":
                part = "type(a)"
            words.append(part)
        return "".join(words)

    def method(self, name):
        body = self.fill(self.random.choice(METHODS[name]))
        how = self.random.choice(["", "Found", "Found", "Found", "FoundTwice", "GetCalled", "Method", "staticmethod"])
        if how == "staticmethod":
            # The function gets no object, so this needs another one.
            body = body.replace("lambda self, ", "lambda ").replace("lambda self:", "lambda:")
            return f"    {name} = staticmethod({body.replace('self.n', 'BIG').replace('self, ', '').replace('self', 'X(BIG)')})"
        return f"    {name} = {how}({body})" if how else f"    {name} = {body}"

    def class_lines(self, name, base):
        common = ["__getitem__", "__len__", "__eq__", "__lt__", "__hash__", "__contains__", "__iter__", "__call__", "extra"]
        names = self.random.sample(common, self.random.randint(1, 5))
        names += self.random.sample(list(METHODS), self.random.randint(3, 12))
        if "__eq__" in names:
            names.append("__hash__")
        if "__getitem__" in names and self.chance(0.6):
            names = [name for name in names if name not in ("__iter__", "__contains__", "__reversed__")] + ["__len__"]
        lines = [f"class {name}({base}):"]
        lines += [self.method(name) for name in dict.fromkeys(names)]
        if self.chance(0.2):
            lines.append(f"    stored = {base}(BIG)")
        if self.chance(0.15):
            lines.append("    __init__ = Found(lambda self, n: X.__init__(self, n))")
        if self.chance(0.15):
            lines.append("    __setattr__ = Found(lambda self, name, value: object.__setattr__(self, name, value))")
        return lines

    def program(self):
        lines = [START.rstrip("\n"), "class D(dict):", "    n = 0"]
        lines += [self.method("__getitem__").replace("__getitem__", "__missing__")]
        lines += self.class_lines("Y", "X")
        lines += self.class_lines("Z", self.random.choice(["X", "Y"]))
        lines += ["x_class = X", "G = D({1: 2})"]
        for name in "abc":
            number = f"BIG + {self.random.randint(0, 4)}" if self.chance(0.8) else "2"
            lines.append(f"{name} = {self.random.choice('YYZ')}({number})")
        statements = STATEMENTS if self.chance(0.1) else [text for text in STATEMENTS if "S = {" not in text]
        for statement in self.random.choices(statements, k=self.random.randint(12, 24)):
            lines.append(self.fill(statement))
        return "\n".join(lines) + "\n"


def split_names(text):
    """Splits a text into names and what is between them."""
    parts = [""]
    for letter in text:
        if parts[-1] and (is_part_of_name(letter) != is_part_of_name(parts[-1][-1])):
            parts.append("")
        parts[-1] += letter
    return parts


def is_part_of_name(letter):
    return letter.isalnum() or letter == "_"


def create(random):
    source = Generator(random).program()
    return source, "\nS = {" in source
