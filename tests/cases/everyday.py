# A list of goods, with classes, properties and sorting.
class Item:
    registry = {}
    count = 0
    def __init__(self, name, price, tags=()):
        self.name, self.price, self.tags = name, price, set(tags)
        Item.count += 1
        self.registry.setdefault(name[0], []).append(self)
    def __repr__(self): return f"{type(self).__name__}({self.name!r}, {self.price:.2f})"
    def __lt__(self, other): return (self.price, self.name) < (other.price, other.name)
    def __eq__(self, other): return isinstance(other, Item) and self.name == other.name
    def __hash__(self): return hash(self.name)
    @property
    def gross(self): return round(self.price * 1.19, 2)
    @gross.setter
    def gross(self, value): self.price = value / 1.19
    @classmethod
    def parse(cls, line):
        name, price, *tags = [part.strip() for part in line.split(";")]
        return cls(name, float(price), tags)
    @staticmethod
    def total(items): return 0 if not items else sum([i.price for i in items])
class Book(Item):
    def __init__(self, *args, author="?", **kwargs):
        super().__init__(*args, **kwargs)
        self.author = author
    def __repr__(self): return super().__repr__()[:-1] + f", author={self.author!r})"
lines = """apple; 1.20; fruit; red
pear; 0.99; fruit
desk; 120; wood""".splitlines()
items = [Item.parse(line) for line in lines] + [Book("python", 29.9, ["paper"], author="Guido"), Book.parse("atlas; 45")]
print(items, Item.count, sorted(items), max(items), sorted(items, key=lambda i: -len(i.tags))[0])
items[0].gross = 11.9
print(items[0].gross, items[0].price, Item.total(items), Item.registry)
by_tag = {}
for item in items:
    for tag in sorted(item.tags):
        by_tag.setdefault(tag, []).append(item.name)
print(by_tag, {k: len(v) for k, v in by_tag.items()}, Item("apple", 3) in items, len({*items, Item("pear", 1)}))
# ---
# Functions in tables, decorators and closures.
import_like = {}
def command(name=None, **options):
    def wrap(f):
        import_like[name or f.__name__] = (f, options)
        return f
    return wrap
@command()
def add(a, b=1): return a + b
@command("mul", help="multiply")
def multiply(a, b, *more):
    for m in more: b *= m
    return a * b
table = {"up": str.upper, "len": len, "neg": lambda x: -x, "cls": dict, "deep": {"x": [max, min]}}
print(table["up"]("abc"), table["len"]([1, 2]), table["neg"](4), table["cls"](a=1), table["deep"]["x"][1](3, 2))
for name, (f, options) in import_like.items():
    print(name, f.__name__, f(*[2, 3]), options.get("help", "none"))
class Machine:
    handlers = {}
    def __init__(self): self.state, self.log = "idle", []; self.hooks = [self.log.append, print]
    def on(self, event): return getattr(self, f"on_{event}", self.unknown)(event)
    def on_start(self, e): self.state = "running"; return e
    def on_stop(self, e): self.state = "idle"; return e
    def unknown(self, e): return f"unknown {e}"
    def __call__(self, *events):
        for e in events:
            for hook in self.hooks: hook(f"{self.state}:{self.on(e)}:{self.state}")
        return self
m = Machine()
print(m("start", "jump", "stop")("start").log, m.state)
def counter(start=0):
    def step(by=1):
        nonlocal start
        start += by
        return start
    return step
c = counter(5); c(); print(c(10), counter()(3))
compose = lambda *fs: (lambda x: compose(*fs[1:])(fs[0](x)) if fs else x)
print(compose(lambda x: x + 1, lambda x: x * 2, str)(4))
# ---
# Counting words and laying out text.
text = """The quick brown fox
jumps over the lazy dog. The dog sleeps;
the fox -- of course -- doesn't!"""
words = {}
for line in text.lower().splitlines():
    for word in line.replace("--", " ").split():
        word = word.strip(".,;!")
        if word: words[word] = words.get(word, 0) + 1
for word, n in sorted(words.items(), key=lambda kv: (-kv[1], kv[0]))[:6]:
    print(f"{word:<8}|{n:>3}|{n / len(words):6.1%}|{'#' * n:^5}|")
def wrap(text, width):
    lines, line = [], ""
    for word in text.split():
        if len(line) + len(word) + bool(line) > width: lines.append(line); line = word
        else: line = f"{line} {word}".strip()
    return lines + [line]
print("\n".join([f"{i:02d} {l:.<24}" for i, l in enumerate(wrap(text, 22), start=1)]))
print(text.partition("fox")[2][:10].encode(), "a,b,,c".split(","), " x ".join("abc"), "%-5s|%05.1f|%x" % ("ab", 3.14159, 255))
print("Hello".swapcase(), "x=1;y=2".split(";")[1].split("=")[-1], "ß".upper(), "title case".title(), "abc"[::-1], "abcdef"[-4:-1:2], "é" > "z", "{0}-{1}-{0}".format("a", 2), "{:>{w}}".format("r", w=5), "{x[a]}{y.real}".format(x={"a": 1}, y=5))
caesar = lambda s, k: "".join([chr((ord(c) - 97 + k) % 26 + 97) if c.isalpha() else c for c in s])
print(caesar("hello world", 3), caesar(caesar("hello world", 3), -3))
# ---
# Small algorithms.
def primes(n):
    sieve = [True] * (n + 1); sieve[:2] = [False, False]
    for i in range(2, int(n ** 0.5) + 1):
        if sieve[i]: sieve[i * i::i] = [False] * len(sieve[i * i::i])
    return [i for i, p in enumerate(sieve) if p]
print(primes(60), sum(primes(1000)))
def bfs(graph, start):
    seen, queue = {start: 0}, [start]
    while queue:
        node = queue.pop(0)
        for other in graph.get(node, ()):
            if other not in seen: seen[other] = seen[node] + 1; queue.append(other)
    return seen
print(bfs({"a": "bc", "b": "d", "c": "de", "e": ["a"]}, "a"))
class Matrix:
    def __init__(self, rows): self.rows = [list(r) for r in rows]
    def __matmul__(self, o): return Matrix([[sum([a * b for a, b in zip(r, c)]) for c in zip(*o.rows)] for r in self.rows])
    def __getitem__(self, ij): return self.rows[ij[0]][ij[1]] if isinstance(ij, tuple) else self.rows[ij]
    def __setitem__(self, ij, v): self.rows[ij[0]][ij[1]] = v
    def __iadd__(self, n): self.rows = [[x + n for x in r] for r in self.rows]; return self
    def __str__(self): return "\n".join([" ".join(map(str, r)) for r in self.rows])
m = Matrix([[1, 2], [3, 4]]); m[0, 1] += 5; m += 1
print(m @ Matrix([(0, 1), (1, 0)]), m[1], m[0, 0], sep="\n")
def perms(xs): return [[x] + p for i, x in enumerate(xs) for p in perms(xs[:i] + xs[i + 1:])] or [[]]
print(len(perms([1, 2, 3, 4])), perms("ab".__add__("")and ["a", "b"]))
memo = {}
def fib(n): return memo[n] if n in memo else memo.setdefault(n, n if n < 2 else fib(n - 1) + fib(n - 2))
print(fib(150), 2 ** 200 % 1000007, divmod(-17, 5), -17 // 5, 7.5 // 2, 1e16 + 1, 0.1 + 0.2, 10 ** -2, hex(255), bin(5), round(2.5), round(-1.555, 2), int("ff", 16), 1_000)
a = b = [1, 2, 3]; a += [4]; b = b + [5]; a[1:3] = "xyz"; del a[0], b[-1]
print(a, b, a is b, [x for x in range(20) if x % 3 == 0 if x % 2], {x % 3 for x in range(9)}, {**{"a": 1}, "b": 2}, [*range(3), *"ab"])
for i in range(3):
    for j in range(3):
        if j == i: continue
        if i == 2: break
        print(i, j, end=" ")
    else: print("full", i)
x = 5
print("pos" if x > 0 else "neg", 1 < x < 10 != 3, not x, x and 0 or "d", (y := x * 2), y, 3 in (1, 2, 3), None is None)
# ---
# A tree, a stack, metaclasses and vectors.
class Node:
    __slots__ = ("value", "left", "right")
    def __init__(self, value, left=None, right=None): self.value = value; self.left = left; self.right = right
class Tree:
    Node = Node
    def __init__(self, values=()):
        self.root, self.size = None, 0
        for v in values: self.insert(v)
    def insert(self, value):
        self.size += 1
        if self.root is None: self.root = self.Node(value); return
        node = self.root
        while True:
            side = "left" if value < node.value else "right"
            child = getattr(node, side)
            if child is None: setattr(node, side, self.Node(value)); return
            node = child
    def walk(self, node="root"):
        node = self.root if node == "root" else node
        return [] if node is None else self.walk(node.left) + [node.value] + self.walk(node.right)
    def __len__(self): return self.size
    def __contains__(self, v): return v in self.walk()
    def __iter__(self): return iter(self.walk())
    def __bool__(self): return self.size > 0
t = Tree([5, 2, 8, 1, 9, 2])
print(list(t), len(t), 8 in t, 7 in t, bool(Tree()), sum(t), max(t), [*t][:2], sorted(t, reverse=True), dict(enumerate(t)))
class Stack(list):
    push = list.append
    @property
    def top(self): return self[-1]
    def __getattr__(self, name): return f"no {name}"
s = Stack("ab"); s.push("c"); print(s, s.top, s.pop(), len(s), s.foo, isinstance(s, list), s == ["a", "b"], type(s[:1]).__name__)
class Meta(type):
    made = []
    def __new__(mcs, name, bases, ns, **kw): cls = super().__new__(mcs, name, bases, ns); mcs.made.append((name, kw)); return cls
class Base(metaclass=Meta, tag="b"):
    def __init_subclass__(cls, **kw): cls.kw = kw
    def who(self): return "base"
class A(Base, x=1):
    def who(self): return "A>" + super().who()
class B(Base):
    def who(self): return "B>" + super().who()
class C(A, B):
    def who(self): return "C>" + super().who()
print(C().who(), [k.__name__ for k in C.__mro__], Meta.made, A.kw, C.__bases__ == (A, B), issubclass(C, B))
class Vec:
    def __init__(self, x, y): self.x, self.y = x, y
    def __add__(self, o): return self.__class__(self.x + o.x, self.y + o.y)
    def __mul__(self, k): return Vec(self.x * k, self.y * k)
    __rmul__ = __mul__
    def __neg__(self): return self * -1
    def __abs__(self): return (self.x ** 2 + self.y ** 2) ** 0.5
    def __eq__(self, o): return (self.x, self.y) == (o.x, o.y)
    def __format__(self, spec): return f"<{self.x:{spec}}, {self.y:{spec}}>"
    def __iter__(self): return iter((self.x, self.y))
v = Vec(3, 4); x, y = v
print(abs(v), f"{v + 2 * v:.1f} {-v:d}", v == Vec(3, 4), v != Vec(3, 5), (x, y), tuple(v), [*v], vars(v), hasattr(v, "z"), getattr(v, "z", None))
