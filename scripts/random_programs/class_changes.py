"""Classes whose own methods change classes and drop references while they are in use.

Every `__get__`, `__set__`, `__set_name__`, `__init_subclass__`, `__slots__`, `__new__`, `__init__`,
`__getattr__`, `__prepare__` and `__mro_entries__` runs random actions. They replace or delete
attributes of classes, create classes and objects, and forget others.

Three in ten programs also read docstrings of class methods. They are only for memory: CPython
reads the docstring when it creates the method, and Kringel later. For the same reason, no other
program sets such an attribute of a class method itself.
"""

START = '''
N = [0]
LIMIT = 0
G = []
O = []
def junk(): return [str(i) * 5 for i in range(6)]
def name(x):
    if x is None: return "None"
    if isinstance(x, type): return x.__name__
    return type(x).__name__
def show(x):
    if type(x) in (int, str, bool): return x
    if type(x) in (tuple, list): return [show(y) for y in x]
    return name(x)
def act(k):
    N[0] += 1
    if N[0] > LIMIT: return
    for f in PLAN[k % len(PLAN)]:
        ACTIONS[f](k)
    junk()
class D:
    def __init__(self, k): self.k = k; self.text = "d" * 9 + str(k)
    def __get__(self, o, t):
        act(self.k)
        return (self.k, name(t), self.text)
class E(D):
    def __set__(self, o, v):
        act(self.k)
        self.text = "e" * 9 + str(show(v))
    def __delete__(self, o):
        act(self.k + 1)
        junk()
class F(D):
    def __set_name__(self, owner, name):
        act(self.k)
        self.text = name * 5 + owner.__name__
class P(property):
    def __init__(self, *a):
        act(len(a))
        super().__init__(*a)
        act(len(a) + 1)
class S:
    def __init__(self, names): self.names = names
    def __iter__(self):
        act(len(self.names))
        return iter([n * 1 for n in self.names])
class R:
    def __init__(self, base): self.base = base
    def __mro_entries__(self, bases):
        act(3)
        return (self.base,)
class M(type):
    def __prepare__(name, bases, **k):
        act(len(name))
        return {"made": "by" + name}
    def __new__(m, name, bases, space, **k):
        act(len(space))
        c = super().__new__(m, name, bases, space, **k)
        act(len(space) + 1)
        return c
    def __init__(c, name, bases, space, **k):
        act(5)
        super().__init__(name, bases, space)
    def __call__(c, *a):
        act(6)
        return super().__call__(*a)
    def __getattr__(c, n):
        act(7)
        return "meta" + n
def getter(self):
    act(8)
    return "got" + name(self)
def setter(self, v):
    act(9)
    junk()
def init(self, *a):
    act(10)
    self.made = "init" + str(show(self.made))
def new(cls, *a):
    act(11)
    x = object.__new__(cls)
    act(12)
    return x
def missing(self, n):
    act(13)
    return "no" + n + name(self)
def sub(cls, **k):
    act(14)
    cls.seen = "sub" + cls.__name__
# Two ways to read the same name must give the same. A call of an attribute has its own way.
def both(x, k):
    if k % 5 == 0: f = x.size; return show([f(), x.size()])
    if k % 5 == 1: f = x.__doc__; return show([f(), x.__doc__()])
    if k % 5 == 2: f = x.__name__; return show([f(), x.__name__()])
    if k % 5 == 3: f = x.own; return show([f(), x.own()])
    f = x.add; f(k); x.add(k); return show(x)
class CM2(classmethod):
    def __doc__(self): return "doc of the class"
    def __name__(self): return "name of the class"
    def own(self): return "own" + name(self)
    size = own
    def add(self, k): pass
class SM2(staticmethod):
    def __doc__(self): return "doc of SM2"
    def __name__(self): return "name of SM2"
    def own(self): return "own" + name(self)
    size = own
    def add(self, k): junk()
class Fn:
    def __init__(self, k):
        self.k = k
        if k % 3: self.__doc__ = lambda: "doc" + str(k)
        if k % 2: self.__name__ = lambda: "name" + str(k)
    def __call__(self): return self.k
    def __doc__(self): return "doc of Fn"
class Items(list):
    size = list.__len__
    add = list.append
    def own(self): return "items" + str(len(self))
    def __doc__(self): return "doc of Items"
    def __name__(self): return "name of Items"
class Sub(Items):
    def add(self, k): super().add(k); f = super().add; f(k)
    def own(self): return super().own() + "sub"
    def __doc__(self): return "doc of Sub" + super().__doc__()
W2 = [CM2.__new__(CM2), SM2.__new__(SM2), CM2(Fn(1)), SM2(Fn(2)), CM2(Fn(3)), SM2(Fn(6)), Items([1]), Sub()]
def one2(k): return W2[k % len(W2)]
class Root(metaclass=M):
    n = 1
    made = "root" * 3
    __getattr__ = missing
G.append(Root)
def pick(k): return G[k % len(G)]
def one(k): return O[k % len(O)] if O else pick(k)()
def a_junk(k): junk()
def a_data(k): pick(k).n = "data" * 3 + str(k)
def a_d(k): pick(k).n = D(k)
def a_e(k): pick(k).n = E(k)
def a_f(k): pick(k).n = F(k)
def a_del(k):
    c = pick(k)
    if "n" in c.__dict__: del c.n
def a_pop(k):
    if len(G) > 1: G.pop()
def a_clear(k): O.clear()
def a_make(k):
    if len(O) < 9: O.append(pick(k)())
def a_class(k):
    if len(G) < 9: G.append(M("T" + str(k), (pick(k),), {"n": F(k), "p": P(getter)}))
def a_plain(k):
    if len(G) > 9: return
    class Plain(R(pick(k))):
        n = F(k)
        __slots__ = S(["s" + str(k)])
        text = [n, junk()]
    G.append(Plain)
def a_prop(k): pick(k).p = P(getter, setter)
def a_change(k):
    c = pick(k)
    p = c.__dict__["p"] if "p" in c.__dict__ else P(getter)
    if type(p) is P: c.p = p.setter(setter)
def a_name(k):
    c = pick(k)
    if "p" in c.__dict__ and type(c.__dict__["p"]) is P: c.__dict__["p"].__set_name__(c, "name" + str(k))
def a_init(k): pick(k).__init__ = init
def a_new(k): pick(k).__new__ = new
def a_noinit(k):
    c = pick(k)
    if "__init__" in c.__dict__ and c is not Root: del c.__init__
def a_sub(k): pick(k).__init_subclass__ = classmethod(sub)
def a_static(k): pick(k).n = staticmethod(getter)
def a_class_method(k): pick(k).n = classmethod(getter)
def a_method(k): pick(k).n = getter
def a_read(k): show(one(k).n)
def a_write(k): one(k).made = "w" * 9 + str(k)
def a_again(k): one(k).__init__()
def a_missing(k): pick(k).__getattr__ = lambda self, n: "lambda" + n
def a_meta(k): M.__getattr__ = lambda c, n: "other" + n
def a_get(k): D.__get__ = lambda s, o, t: (act(k), s.text)[1]
def a_super(k): show(super(Root, one(k)).__init__)
'''
DOCS = '''
class W:
    @property
    def __doc__(self):
        act(15)
        CM.__doc__ = "c" * 9 + str(N[0])
        junk()
        return self.nope
class CM(classmethod): __doc__ = D(1)
class SM(staticmethod): __doc__ = "text" * 3
O2 = []
def a_doc(k): CM.__doc__ = D(k)
def a_doc_text(k): SM.__doc__ = "s" * 9 + str(k)
def a_again_method(k):
    if O2: O2[k % len(O2)].__init__(W())
def a_read_doc(k):
    if O2: name(O2[k % len(O2)].__doc__)
ACTIONS += [a_doc, a_doc_text, a_again_method, a_read_doc]
'''
DOC_STATEMENTS = '''
O2.append(CM(W()))
O2.append(SM(W()))
name(CM(W()).__doc__)
name(SM(W()).__doc__)
name(SM(getter).__doc__)
if O2: x = O2[-1]; O2.pop(); print(name(x.__doc__))
'''.strip().splitlines()
CALLS = '''
def a_own(k): one2(k).own = lambda: "mine" + str(k)
def a_replace(k): type(one2(k)).own = lambda self: "new" + str(k) + name(self)
def a_init2(k): one2(k % 6).__init__(Fn(k * 2 + 1))
def a_doc2(k):
    if k % 2: type(one2(k)).__doc__ = lambda self: "new doc" + str(k)
def a_new2(k):
    if k % 2: W2[k % 6] = (CM2 if k % 3 else SM2)(Fn(k))
def a_both(k): both(one2(k), k)
def a_name2(k): W2[6 + k % 2].__name__ = lambda: "my name" + str(k)
ACTIONS += [a_own, a_replace, a_init2, a_doc2, a_new2, a_both, a_name2]
'''
CALL_STATEMENTS = '''
print(both(one2(K), K))
print([both(x, K) for x in W2])
for i in range(6): print(both(one2(i + K), i))
for x in W2 + W2: print(both(x, 1))
one2(K).own = lambda: "mine"
x = one2(K); print(both(x, 1), both(x, 2)); act(K); print(both(x, 1), both(x, 2))
'''.strip().splitlines()
# The last statement of some programs: a method of a built-in type with an object of another type.
LAST = '''
class A: append = list.append
f = A().append
---
class A: append = list.append
A().append(1 // 0)
---
class A: append = list.append
class B(A):
    def f(self): return super().append(1 // 0)
B().f()
---
class A:
    size = list.__len__
    def __getattr__(self, n): act(3); return n
A().size(1 // 0)
---
Root.size = list.__len__
one(K).size(1 // 0)
---
M.append = list.append
pick(K).append(1 // 0)
---
class A: make = dict.__dict__["fromkeys"]
A().make(1 // 0)
---
class A: keys = dict.keys
x = A(); x.keys
---
class A: up = str.upper
print(A.up("a")); A().up()
---
class A: __slots__ = "a",
class B: a = A.a
B().a(1 // 0)
---
class A: name = type.__dict__["__name__"]
print(A.name is A.__dict__["name"]); A().name
'''.split('---')
ACTIONS = [line.split('(')[0][4:] for line in START.splitlines() if line.startswith('def a_')]
STATEMENTS = '''
O.append(pick(K)())
print(show(one(K).n))
print(show(one(K).made), show(one(K).p))
print(show(pick(K).n), show(pick(K).p))
one(K).n = "own" + str(K)
one(K).other = [K]
print(show(one(K).other))
pick(K).n = F(K)
pick(K).p = P(getter, setter)
pick(K).p = P(getter).setter(setter)
print([c.__name__ for c in G], len(O))
print([sorted([k for k in c.__dict__ if k[0] != "_"]) for c in G])
x = one(K); print(show(x.n), show(x.n), show(x.made))
x = pick(K); y = x(); print(show(y.n), show(x.n), show(y.p))
x = one(K); x.n = K; print(show(x.n))
x = one(K).n; junk(); print(show(x))
f = one(K).__init__; junk(); f()
f = classmethod(getter).__get__(one(K)); O.clear(); print(f())
print(show(type(one(K)).__mro__))
act(K)
act(K); act(K + 1)
class C(pick(K)): n = F(K); p = P(getter)
G.append(C)
class C(pick(K)): __slots__ = S(["a", "b"]); n = E(K)
G.append(C)
class C(R(pick(K))): x = junk(); n = D(K); text = str(x) + "t"
G.append(C); print(C.text)
class C(pick(K)): __classcell__ = junk(); del __classcell__; act(K); y = junk()
G.append(C); print(C.y)
G.append(M("N" + str(K), (pick(K),), {"n": F(K), "__init__": init, "__slots__": S(["q"])}))
G.append(type(pick(K))("K" + str(K), (pick(K),), {"n": P(getter)}))
for i in range(4): print(show(one(i + K).n))
for i in range(3): one(i).made = str(i) * 9; act(i + K); print(show(one(i).made))
'''.strip().splitlines()


def create(random):
    docs = random.random() < 0.3
    calls = not docs and random.random() < 0.6
    statements = STATEMENTS + (DOC_STATEMENTS * 3 if docs else CALL_STATEMENTS * 5 if calls else [])
    # A `class` statement needs a line of its own, and the line after it uses the class.
    lines = [START, f'LIMIT = {random.choice([12, 25, 40])}', f'ACTIONS = [{", ".join(ACTIONS)}]', DOCS if docs else CALLS if calls else '']
    plan = [[random.randrange(len(ACTIONS) + 4 * docs + 7 * calls) for _ in range(random.randrange(1, 4))] for _ in range(17)]
    lines.append(f'PLAN = {plan}')
    for _ in range(random.randrange(8, 30)):
        at = random.randrange(len(statements))
        if statements[at].startswith('G.append(C)'):
            at -= 1
        for text in statements[at:at + 2] if statements[at].startswith('class') else [statements[at]]:
            lines.append(text.replace('K)', f'{random.randrange(99)})').replace('(K ', f'({random.randrange(99)} ').replace('= K;', f'= {random.randrange(99)};').replace('[K]', '[5]').replace('+ K', '+ 1'))
        lines.append(f'N[0] = {random.choice([0, 0, 10])}')
    if random.random() < 0.3:
        lines.append(random.choice(LAST).strip().replace('K)', f'{random.randrange(99)})'))
    return '\n'.join(lines) + '\n', docs
