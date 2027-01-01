"""Objects whose special methods change what is being read, compared, sorted or printed.

Each special method of the class H calls `act`, which runs some random actions: they end,
clear, replace or fill the shared objects, change classes, or start another operation on the
same objects. `act` stops after a few calls, so that every program ends.

The program is only for memory if it uses sets, or if an action can change a dictionary while
something goes over it. The order of a set decides which special methods run. In a loop over a
dictionary, Kringel raises an error earlier than CPython, which can lose its place.

`bool(L < M)` instead of `L < M`: if `__lt__` of an item returns another object, Kringel only
returns its truth value.
"""

START = '''\
LEFT = STEPS = 0
def act(k):
    global LEFT
    if LEFT <= 0: return
    LEFT -= 1
    for index in PLAN[k % len(PLAN)]: ACTIONS[index](k)
    junk()
def junk(): return [str(i) * 5 for i in range(6)]
def start(count):
    global LEFT, STEPS
    LEFT = count
    STEPS = 0
    # Otherwise the values that contain each other could become very long.
    for x in (L, M): del x[12:]
    for x in (D, E): x.clear() if len(x) > 30 else 0
def step(value, end):
    """A value for each call, until the sequence must end."""
    global STEPS
    STEPS += 1
    return value if STEPS < 30 else next(iter(())) if end else [][0]
def first(x, number): return x
def some(values): return map(first, values, range(20))
def show(x, depth=0):
    """Shows a value without calling a method of H."""
    global LEFT
    left, LEFT = LEFT, 0
    if depth > 2: text = "..."
    elif type(x) in (list, tuple): text = f"{type(x).__name__}[{', '.join([show(y, depth + 1) for y in x[:20]])}]{len(x)}"
    elif type(x) is dict: text = "{" + ", ".join([show(k, depth + 1) + ": " + show(v, depth + 1) for k, v in x.items()]) + "}"
    elif type(x) in (set, frozenset): text = type(x).__name__ + str(sorted([show(y, depth + 1) for y in x]))
    elif type(x) in (int, str, bool, float, bytes, type(None), range, slice): text = repr(x)
    elif isinstance(x, (H, LH, DH, SH, IH, TH)): text = type(x).__name__ + str(getattr(x, "k", None))
    else: text = type(x).__name__
    LEFT = left
    return text
def p(*values): print(*[show(value) for value in values])
'''

# The names that both kinds of text below can use: L and M are lists, D and E dictionaries, S a
# set, O an object, and I an iterator. K is a small number, V a value, and B the key of D.
CHANGES = {
    "list": """
L.clear() | del L[:] | L.append(V) | L.pop() if L else 0 | L.insert(0, V) | L.reverse() | L.extend([V, V, V, V, V, V, V, V, V]) | L[:] = [V, V]
del L[K:] | L[K:K] = [V, V, V] | L = [V, V, V] | L[0:1] = [] | L *= 2 if len(L) < 20 else 1 | L.pop(0) if L else 0
L[-1:] = [V] | L = M | M.clear() | M.append(V) | M = L[:] | M[:] = L | L.extend(M[:9]) | del M[::2] | L += (V, V) | T = (V, V, V) | T = ()
""",
    "dict": """
D.clear() | D[B] = V | D.pop(B, None) | D[V] = B | D = {B: V} | D.update({B: V, 5: 6}) | D.setdefault(B, V) | D.popitem() if D else 0
for i in range(20): D[i + 100] = i | E.clear() | E[B] = V | E = D | D = {**D} | del D[list(D)[0]] | E.pop(B, None) | E = {B: V for i in range(9)}
""",
    "set": """
S.clear() | S.add(B) | S.discard(B) | S = {B, 1} | S.update([B, 7, 8, 9]) | S.pop() if S else 0 | S |= {B} | R.clear() | R.add(B) | R = S
for i in range(20): S.add(i + 100)
""",
    "other": """
O.k = K | O = H(K) | O.more = V | next(I, 0) | I = iter(L) | I = iter(D) | I = reversed(L) | I = zip(L, M) | I = enumerate(L)
I = map(H, [1, 2]) | I = filter(None, L) | I = None | O = None | O = L | J = iter([V, V, V])
next(J, 0) | list(J) | J = map(show, I) | W = b"ab" * 9 | U = "text" * 9 | U = None
""",
    "class": """
H.__eq__ = other_equal | H.__hash__ = other_hash | H.__len__ = lambda self: (act(1), 2)[1] | H.__bool__ = lambda self: (act(2), True)[1]
H.__iter__ = lambda self: iter([1, 2]) | H.__lt__ = lambda self, other: (act(3), K > 2)[1] | H.__repr__ = lambda self: "new" * 5 | H.__str__ = H.__repr__
H.__next__ = lambda self: step(next(J), 1) | H.__getitem__ = lambda self, k: step(k, 0) | H.__index__ = lambda self: K | H.__call__ = lambda *a: len(a)
H.__getattr__ = lambda self, name: name * 3 | H.extra = V | G.__eq__ = lambda self, other: NotImplemented
H.__radd__ = H.__add__ | G.__len__ = lambda self: 0
""",
    "start": """
p(L == M) | p(sorted(M, key=show)) | p(D.get(B)) | p([x for x in M]) | p(str(len(L))) | L.sort() | p(max(L, default=0, key=show)) | p(D == E)
p(list(zip(L, M))) | repr(L) | repr(D) | p(bool(L < M)) | hash((1, V)) | p(B in L) | p(list(map(show, M))) | L[:] = sorted(M, key=show) | p(M.count(V)) | p(D|E)
""",
}
STATEMENTS = {
    "list": """
p(L == M) | p(bool(L < M)) | p(bool(L >= M)) | p(V in L) | p(L.count(V)) | p(L.index(V)) | L.remove(V) | L.sort() | L.sort(key=H) | L.sort(key=lambda x: H(K), reverse=True)
p(sorted(L)) | p(sorted(L, key=call)) | p(max(L)) | p(min(L, key=call)) | p(min(H(1), H(2), H(3))) | p(sum(L, H(K))) | p(repr(L)) | p(str(L)) | p(f"{L}") | p("%s" % (L,)) | p("%s %r" % (H(1), H(2)))
p(L[H(K):]) | p(L[H(K)]) | L[H(K)] = V | L[H(1):H(2)] = V | L[H(1):H(3)] = H(K) | L[::H(1)] = L | del L[H(K)] | del L[H(0):H(9):H(2)] | L.insert(H(K), V) | p(L.pop(H(K))) | p(L * H(2)) | L *= H(2)
L.extend(H(K)) | L += H(K) | L[1:2] = H(K) | p([*H(K), *L]) | p(list(H(K))) | p(tuple(H(K))) | a, *b = H(K); p(a, b) | a, b = H(K); p(a, b) | p([x for x in H(K)]) | p([x for x in L if x])
for x in L: act(K); p(x) | for x in reversed(L): act(K); p(x) | for i, x in enumerate(L): act(i); p(i, x) | for x, y in zip(L, M): act(K); p(x, y) | p([call(x) for x in L]) | p([(x, act(K)) for x in L])
for x in L: p(x in M) | p(list(map(call, L))) | p(list(filter(call, L))) | p(list(map(call, L, M))) | p(list(zip(L, H(K)))) | p(all(L)) | p(any(L)) | p(list(enumerate(L, H(K)))) | p(dict(enumerate(L)))
p(T == (V, V, V)) | p(bool(T < T + (V,))) | p(T == tuple(L)) | p(V in T) | p(T.count(V)) | p(repr(T)) | p(show(T[H(K):])) | p(T + tuple(H(K))) | p(hash(T) == hash(T)) | p(T[H(K)]) | x = T; act(K); p(x)
p(L.copy() == L) | p([L, M] == [M, L]) | p([L] == [M]) | p(bool((L, T) < (M, T))) | p(L + [V] == L) | p(L[:] == L) | p(list(reversed(L))) | x, L[0] = V, V; p(x, L) | L[0], M[0] = H(K), V; p(L, M)
""",
    "dict": """
p(D[B]) | p(D.get(B)) | p(D.get(B, V)) | D[B] = V | del D[B] | p(D.pop(B)) | p(D.pop(B, V)) | p(D.setdefault(B, V)) | p(B in D) | p(E[B]) | E[B] = V | p({B: 1, B: 2, B: 3}) | p({B: V for i in range(3)})
x = D; x[B] = V; p(x) | p(D.get(H(K))) | D[H(K)] = H(K) | p(dict([(B, V), (B, V)])) | p(dict(H(K))) | p(dict.fromkeys([B, B, V])) | p(dict.fromkeys(H(K), V)) | p(dict(zip(L, M))) | D[B], E[B] = V, V; p(D, E)
D[B] = D[B] = V; p(D) | p(len(D)) | D[(B, 1)] = V; p(D[(B, 1)]) | p(f(**{"a": V, "b": H(K)})) | D[B] += 1 | D[H(K)] = D.get(H(K), 0) | p({**{B: 1}, B: 2}) | p(D[True]) | p(1.0 in D)
""",
    "walk": """
p(D == E) | p(D != E) | p(repr(D)) | p(str(D)) | D.update(E) | D |= E | p(D|E) | p(D == dict(D)) | p(D.items() == E.items()) | p(D.keys() & E.keys()) | p(D.keys() - E.keys()) | p(D.items()|E.items())
for k in D: act(K); p(k) | for k, v in D.items(): act(K); p(k, v) | for v in D.values(): D[B] = v; act(K) | for k in reversed(D): p(k) | p([k for k in D if k]) | p({k: v for k, v in D.items() if v == V}) | p(list(D)) | p(list(D.items()))
p(sorted(D, key=call)) | p(list(map(call, D))) | p([(k, D.pop(k, 0)) for k in list(D)]) | for k in D: p([x for x in D]) | p(V in D.values()) | p((B, V) in D.items()) | D.update(a=V) | D.update([(B, V), (B, V)]) | D.update(H(K)) | p({**D, **E}) | p(f(**D))
""",
    "sets": """
p(S|R) | p(S & R) | p(S - R) | p(S ^ R) | S |= R | S &= R | S -= R | S ^= R | p(S == R) | p(S <= R) | p(S < R) | p(S.issubset(L)) | p(S.union(L, M)) | p(S.intersection(L)) | S.update(L) | S.difference_update(L) | p(S.isdisjoint(L)) | p(set(L)) | p(set(H(K)))
for x in S: act(K); p(x) | for x in S: S.discard(x); S.add(x) | p(repr(S)) | p(frozenset(L) == S) | p(hash(frozenset(L)) == 1) | p({x for x in L}) | p(sorted(S, key=call)) | p(list(S) == L) | S.symmetric_difference_update(L) | S.intersection_update(L, M) | S.pop()
p(D.keys() == S) | p(D.keys() <= S) | p(D.keys()|L) | p(D.items() - L) | p(D.keys().isdisjoint(L)) | p(max(D, key=call)) | p(sum(D.values(), H(K))) | p(" ".join(D)) | for k in zip(D, E, S): act(K) | p([*D, *S]) | p({*D, *S}) | a, *b = D; p(a, b)
p(B in S) | S.add(B) | S.remove(B) | S.discard(B) | p(H(K) in S) | p({B, B, H(K)}) | S.add(H(K)) | p({H(1), H(2), H(1)}) | p(S in {frozenset(L)})
""",
    "text": """
p(", ".join(H(K))) | p(", ".join(map(str, L))) | p(str(H(K))) | p(repr(H(K))) | p(f"{H(K)}{H(K)!r:>9}{L!s:.5}") | p("%s|%s|%r" % (H(K), 5, H(K))) | p("%d" % H(K)) | p("%*d" % (H(K), 5)) | p("{}{!r}".format(H(K), L)) | p(format(H(K), "x"))
p("{0.k}{0[1]}".format(H(K))) | p(U[H(K)]) | p("abcdef"[H(0):H(K)]) | p("ab" * H(K)) | p("a-b-c".split("-", H(1))) | p("abcabc".find("c", H(K))) | p("x".center(H(K))) | p("aaa".replace("a", "b", H(K))) | p("%(a)s" % DH({"a": H(K)})) | print(H(K), L, sep=", ")
p(bytes(L)) | p(bytes(H(K))) | p(W[H(K)]) | p(b"abc"[H(1):]) | p(ascii(H(K))) | p(int.from_bytes(H(K), "big")) | p(b"".join(H(K))) | p("".join([H(K)])) | print(*L) | print(L, D) | p("%s %s" % tuple(L[:2])) | p("%s" % H(K)) | p(str(L) + str(M))
""",
    "call": """
p(f(*H(K))) | p(f(*L)) | p(f(*L, *M)) | p(f(**DH({"a": V}))) | p(f(V, *H(K), b=H(K))) | p(H(K)(V, V)) | p(H(K)(*L)) | p(len(H(K))) | p(bool(H(K))) | p(not H(K)) | p(H(K) and V) | p(1 if H(K) else 2) | p(int(H(K))) | p(float(H(K))) | p(abs(H(K))) | x = H(K); p(hash(x) == hash(x))
p(H(K) + H(K)) | p(H(K) + 1) | p(1 + H(K)) | p(H(K) < H(K)) | p(H(K) == H(K)) | p(H(K) != H(K)) | p(H(1) < H(2) < H(3)) | x = H(K); x += V; p(x) | p(-H(K)) | p(H(K)[V]) | p(H(K)[1:H(2)]) | x = H(K); x[V] = V | x = H(K); del x[V] | p(V in H(K)) | p(divmod(H(K), 2)) | p(pow(H(K), 2)) | p(round(H(K)))
for x in H(K): act(K); p(x) | p(next(H(K))) | p(next(I, V)) | p(next(iter(H(K)))) | p(list(I)) | for x in I: act(K); p(x) | for x in iter(call0, K): act(K); p(x) | p(list(iter(call0, H(K)))) | p(list(reversed(H(K)))) | p([x for x in zip(I, J)]) | p(list(map(next, [I, J, I])))
p(getattr(H(K), "nope", V)) | p(H(K).nope) | x = H(K); x.k = V; p(x.k) | p(O.k) | O.k = V | p(hasattr(H(K), "abc")) | p(isinstance(H(K), G)) | x = O; act(K); p(x) | p(list(range(H(0), H(K)))) | p(slice(H(1), H(2)).indices(H(5))) | p(range(H(3))[H(1)]) | p(H(K) in range(5)) | p(range(9).index(H(K)))
p(dir(H(K)) == 1) | p(max(H(1), H(2))) | p(sum([H(1), H(2)], 1)) | p(list(filter(H(K), L))) | p(list(map(H(K), L))) | p(sorted([3, 1, 2], key=H(K))) | p(chr(H(97))) | p(hex(H(K))) | p(int("12", H(8))) | p(LH(L) == L) | p(LH(H(K))) | p(DH(D) == D) | p(len(LH(L))) | p([1] + LH(L)) | p(LH(L) + [1]) | p(SH("ab") + U) | p(IH(K) + 1) | p(1 + IH(K)) | p([1, 2, 3][IH(1)]) | p(SH("a") == "a") | p("a" in {SH("a"): 1}) | D[SH("a")] = 1; p(D.get("a"))
""",
}
METHODS = {
    "__eq__(self, other)": ["True", "False", "NotImplemented", "self.k == getattr(other, 'k', other)", "self.k == getattr(other, 'k', other)", "[]", "L", "H(1)"],
    "__hash__(self)": ["1", "self.k", "1", "self.k % 2", "2**70"],
    "__lt__(self, other)": ["True", "False", "NotImplemented", "self.k < getattr(other, 'k', 3)", "self.k < getattr(other, 'k', 3)", "L", "H(2)"],
    "__gt__(self, other)": ["NotImplemented", "self.k > getattr(other, 'k', 3)"],
    "__repr__(self)": ["'repr'", "'r' + str(self.k)", "'r' * 50", "repr(L)", "SH('sub')"],
    "__str__(self)": ["'str'", "'s' + str(self.k)", "str(D)", "SH('sub')"],
    "__len__(self)": ["0", "self.k", "3", "len(L)"],
    "__bool__(self)": ["True", "False", "self.k > 1"],
    "__iter__(self)": ["some(L)", "iter([V, V])", "iter(D)", "iter(S)", "self", "some(I)", "some(J)", "iter(H(self.k - 1) if self.k > 0 else L[:9])", "map(call, some(L))", "zip(some(L), M)", "reversed(L)", "iter([('a', V), ('b', V)])"],
    "__next__(self)": ["step(next(J), 1)", "step(next(I), 1)", "step(L.pop(), 1)", "next(iter(()))", "step(V, 1)"],
    "__getitem__(self, key)": ["step(L[key], 0)", "step(V, 0)", "step(key, 0)", "D[key]", "[V, V, V][key]"],
    "__setitem__(self, key, value)": ["L.append(value)", "0"],
    "__delitem__(self, key)": ["0", "L.pop()"],
    "__contains__(self, key)": ["True", "L", "key in L"],
    "__index__(self)": ["self.k", "1", "-1", "len(L)", "True", "2**70"],
    "__int__(self)": ["self.k", "7"], "__float__(self)": ["1.5", "2"], "__abs__(self)": ["V"], "__neg__(self)": ["L"],
    "__add__(self, other)": ["V", "NotImplemented", "self", "L", "1"], "__radd__(self, other)": ["V", "NotImplemented", "self", "other"],
    "__iadd__(self, other)": ["self", "L", "NotImplemented"], "__mul__(self, other)": ["V"], "__rmul__(self, other)": ["V", "L"],
    "__call__(self, *args)": ["args", "V", "L", "self.k"], "__format__(self, spec)": ["spec", "'f' * 30", "str(L)"],
    "__getattr__(self, name)": ["V", "name", "{}[name]", "L"], "__reversed__(self)": ["reversed(L)", "some(L)", "V"],
    "keys(self)": ["[B, 1]", "L", "iter(D)", "['a', 'b']"], "__divmod__(self, other)": ["L"], "__pow__(self, other, m=None)": ["V"], "__round__(self)": ["V"],
}
RARE = ["__getattr__(self, name)", "__next__(self)", "__index__(self)", "__contains__(self, key)"]


def split(text):
    return [part.strip() for line in text.strip().split("\n") for part in line.split(" | ")]


def statements(texts):
    return {name: split(text) for name, text in texts.items()}


CHANGES, STATEMENTS = statements(CHANGES), statements(STATEMENTS)


class Generator:
    def __init__(self, random):
        self.random = random
        self.keys = random.choice([["H(1)", "H(2)"], ["1", "'a'", "H(1)"], ["H(K)", "1", "(H(1), 1)"], ["'a'", "SH('a')", "2"]])

    def pick(self, items):
        return self.random.choice(items)

    def fill(self, text):
        """Puts values into the places with a single letter."""
        result = []
        word = ""
        for letter in text + " ":
            if letter.isalnum() or letter in "_'\"":
                word += letter
                continue
            if word == "V":
                word = self.pick(["H(K)", "H(K)", "K", "'text' * 3", "L", "M", "D", "[K, H(K)]", "(H(K), K)", "O", "None", "1.5", "LH([K, H(K)])", "2**62"])
                word = word.replace("K", str(self.random.randrange(6)))
            elif word == "B":
                word = self.pick(self.keys).replace("K", str(self.random.randrange(4)))
            elif word == "K":
                word = str(self.random.randrange(5))
            result.append(word + letter)
            word = ""
        return "".join(result)[:-1]

    def hook_class(self, name, base, count):
        lines = [f"class {name}{base}:"]
        if name == "H":
            lines.append("    def __init__(self, k): self.k = k")
        chosen = self.random.sample(list(METHODS), count)
        if base in ("(list)", "(dict)", "(str)", "(int)", "(tuple)"):
            # Their own data must stay usable for `show`.
            chosen = [method for method in chosen if method.split("(")[0] not in ("__getattr__", "__next__")]
        if name == "H":
            chosen = list(dict.fromkeys([*self.random.sample(["__eq__(self, other)", "__hash__(self)", "__lt__(self, other)", "__iter__(self)", "__repr__(self)", "__index__(self)"], 4), *chosen]))
        if "__eq__(self, other)" in chosen and "__hash__(self)" not in chosen:
            chosen.append("__hash__(self)")
        for method in chosen:
            if method in RARE and name != "H":
                continue
            result = self.fill(self.pick(METHODS[method]))
            if result == "iter(S)" and not self.only_memory:
                # The order of a set is not the one of CPython.
                result = "some(M)"
            number = self.random.randrange(20)
            order = self.pick(["act({0}); return {1}", "act({0}); return {1}", "x = {1}; act({0}); return x"])
            lines.append(f"    def {method}: " + order.format(number, result))
        if len(lines) == 1:
            lines.append("    pass")
        return lines

    def program(self):
        # Which objects change while others use them.
        kinds = self.random.sample(["list", "dict", "set", "other", "class", "start"], self.random.randint(1, 4))
        self.only_memory = self.random.random() < 0.25
        if not self.only_memory:
            # The hash of such a tuple can be negative. Then, CPython compares more often.
            self.keys = [key.replace("(H(1), 1)", "H(3)") for key in self.keys]
            kinds = [kind for kind in kinds if kind not in ("dict", "set")] or ["list"]
        changes = [change for kind in kinds for change in self.random.sample(CHANGES[kind], min(6, len(CHANGES[kind])))]
        lines = [START]
        lines += self.hook_class("H", "", self.random.randint(1, 7))
        if not self.only_memory and not any("def __hash__" in line for line in lines):
            # The first hash of the keys is their address. So it would be luck if CPython still
            # finds them after the class gets its own `__hash__`.
            changes = [change for change in changes if "__hash__" not in change] or ["pass"]
        lines += self.hook_class("G", "(H)", self.random.randrange(3))
        for name, base in [("LH", "(list)"), ("DH", "(dict)"), ("SH", "(str)"), ("IH", "(int)"), ("TH", "(tuple)")]:
            lines += self.hook_class(name, base, self.pick([0, 0, 1, 2]))
        lines += [
            self.fill("def other_equal(self, other): act(K); return self is other"), self.fill("def other_hash(self): act(K); return 1"),
            self.fill("def call(x, *more): act(K); return " + self.pick(["x", "V", "True", "[x]", "more"])), self.fill("def call0(): act(K); return step(V, 1)"),
            "def f(a=0, *args, b=1, **named): return a, args, b, named",
        ]
        for index, change in enumerate(changes):
            lines += [f"def change{index}(k):", "    global L, M, D, E, S, R, O, I, J, T, U, W", "    " + self.fill(change)]
        plan = [[self.random.randrange(len(changes)) for _ in range(self.random.randint(1, 3))] for _ in range(7)]
        lines += [f"ACTIONS = [{', '.join(f'change{index}' for index in range(len(changes)))}]", f"PLAN = {plan}"]
        # If a line below fails, the plain values stay.
        lines.append("L, M, D, E, S, R = [1, 2, 3], [3, 4], {1: 2, 'a': 3}, {1: 5}, {1, 2}, {2, 3}")
        # CPython compares the keys again when it copies a dictionary that had room for more.
        sizes = [1, 2, 3, 6, 9] if self.only_memory else [1, 2, 3, 5]
        lines += [self.fill(line) for line in [
            "W, U, O, I, J, T = b'abc', 'text', H(K), iter([H(K), K]), iter([K, H(K), 'a']), (H(K), K, H(K))",
            f"L = [{', '.join('V' for _ in range(self.pick([1, 2, 3, 4, 5, 9])))}]".replace("V", self.pick(["V", "H(K)", "H(K)", "K"])), "M = [H(K), K, H(K)]",
            f"D = {{{', '.join('B: V' for _ in range(self.pick(sizes)))}}}", "E = {B: V, B: V}", "S = {B, B, K}", "R = {B, 'a'}",
        ]]
        groups = self.random.sample([name for name in STATEMENTS if name not in ("walk", "sets")], 2)
        if self.random.random() < (0.8 if self.only_memory else 0.2):
            groups = ["sets", "walk"] if self.only_memory else ["walk"]
        available = [statement for group in groups for statement in STATEMENTS[group]]
        for _ in range(self.random.randint(8, 20)):
            # A loop needs a line of its own.
            lines.append(f"start({self.pick([1, 2, 3, 8])})")
            lines.append(self.fill(self.pick(available)))
            if self.random.random() < 0.5:
                lines.append("p(L, M, D, E, T)")
        return "\n".join(lines) + "\n", self.only_memory


def create(random):
    return Generator(random).program()
